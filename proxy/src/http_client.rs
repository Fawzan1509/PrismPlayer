use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;
use std::time::Duration;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, Response};
use serde::Deserialize;
use tokio::time::sleep;
use url::Url;

/// HTTP statuses that are usually transient and safe to retry for idempotent GETs.
pub fn is_retryable_status(status: reqwest::StatusCode) -> bool {
    matches!(status.as_u16(), 408 | 425 | 429 | 500 | 502 | 503 | 504)
}

fn is_transient_transport_error(err: &reqwest::Error) -> bool {
    err.is_timeout() || err.is_connect() || err.is_request()
}

fn error_chain_string(err: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![err.to_string()];
    let mut src = err.source();
    while let Some(cause) = src {
        parts.push(cause.to_string());
        src = cause.source();
    }
    parts.join(": ")
}

fn is_reqwest_tls_error(err: &reqwest::Error) -> bool {
    let lc = error_chain_string(err).to_ascii_lowercase();
    lc.contains("invalid peer certificate")
        || lc.contains("unknown issuer")
        || lc.contains("certificate verify failed")
        || lc.contains("bad certificate")
        || lc.contains("expired")
        || lc.contains("not valid for name")
        || lc.contains("invalidcertificate")
        || lc.contains("tls")
        || lc.contains("ssl")
}

fn retry_backoff(attempt: usize) -> Duration {
    // Short bounded backoff: 250ms, 600ms, 1200ms.
    let ms = match attempt {
        0 => 250u64,
        1 => 600u64,
        _ => 1200u64,
    };
    Duration::from_millis(ms)
}

use crate::error::ApiError;

#[derive(Clone)]
pub struct HttpClient {
    inner: Client,
    doh_client: Client,
    plugin_client: Client,
    stream_client: Client,
    insecure_stream_client: Client,
}

#[derive(Deserialize)]
struct DohResponse {
    #[serde(rename = "Answer", default)]
    answer: Vec<DohAnswer>,
}

#[derive(Deserialize)]
struct DohAnswer {
    #[serde(rename = "type")]
    record_type: u16,
    data: String,
}

impl HttpClient {
    pub fn new() -> Self {
        let inner = Client::builder()
            .user_agent("MkvPlayer/0.2 (macOS; Apple Silicon)")
            .tcp_nodelay(true)
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::limited(6))
            .build()
            .unwrap_or_else(|_| Client::new());

        let doh_client = Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(6))
            .build()
            .unwrap_or_else(|_| Client::new());

        let plugin_client = Client::builder()
            .user_agent("MkvPlayerPluginSandbox/0.2")
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(6))
            // Disable automatic redirects so a public URL cannot 302 into localhost/private IPs.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| Client::new());

        // Long-lived streaming client: no total request timeout so media playback
        // through the local byte-counting pass-through can run for hours.
        let stream_client = Client::builder()
            .user_agent("MkvPlayer/0.2 (macOS; Apple Silicon)")
            .tcp_nodelay(true)
            .pool_max_idle_per_host(16)
            .pool_idle_timeout(Duration::from_secs(90))
            .connect_timeout(Duration::from_secs(10))
            // Generous per-read timeout so a dead upstream fails cleanly without
            // cutting off long media transfers that are actively flowing.
            .read_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(6))
            .build()
            .unwrap_or_else(|_| Client::new());

        // Strictly off-by-default fallback client used ONLY when the user enables
        // `allow_insecure_tls_fallback` in Settings and strict TLS verification fails.
        let insecure_stream_client = Client::builder()
            .user_agent("MkvPlayer/0.2 (macOS; Apple Silicon)")
            .danger_accept_invalid_certs(true)
            .tcp_nodelay(true)
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(6))
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            inner,
            doh_client,
            plugin_client,
            stream_client,
            insecure_stream_client,
        }
    }

    pub fn raw(&self) -> &Client {
        &self.inner
    }

    /// Client with no total-request timeout for streaming media pass-through.
    #[allow(dead_code)]
    pub fn streaming(&self) -> &Client {
        &self.stream_client
    }

    /// Performs a GET request with optional custom headers and optional DoH fallback
    /// if the system DNS fails to resolve the target hostname.
    pub async fn get_with_doh(
        &self,
        url_str: &str,
        headers: &HashMap<String, String>,
        doh_enabled: bool,
        doh_url: &str,
        timeout: Duration,
    ) -> Result<Response, ApiError> {
        let hdrs = build_header_map(headers);
        let first = self
            .inner
            .get(url_str)
            .headers(hdrs.clone())
            .timeout(timeout)
            .send()
            .await;

        match first {
            Ok(resp) => Ok(resp),
            Err(err) => {
                if doh_enabled && (err.is_connect() || err.is_request()) {
                    if let Some(resp) = self
                        .retry_via_doh(url_str, hdrs, doh_url, timeout)
                        .await
                    {
                        return Ok(resp);
                    }
                }
                Err(ApiError::bad_gateway(
                    "upstream_fetch_failed",
                    format!("Request to '{url_str}' failed: {err}"),
                ))
            }
        }
    }

    /// Retrying GET for HLS playlists/segments: retries transient transport errors
    /// and transient 5xx/408/429 statuses with short bounded backoff, and keeps
    /// the DoH fallback for DNS failures. Returns the final response even if it
    /// is still a retryable error status so callers can map it to 503.
    pub async fn get_with_doh_resilient(
        &self,
        url_str: &str,
        headers: &HashMap<String, String>,
        doh_enabled: bool,
        doh_url: &str,
        timeout: Duration,
    ) -> Result<Response, ApiError> {
        let hdrs = build_header_map(headers);
        let mut last_detail = String::new();
        for attempt in 0..3usize {
            let sent = self
                .inner
                .get(url_str)
                .headers(hdrs.clone())
                .timeout(timeout)
                .send()
                .await;
            match sent {
                Ok(resp) => {
                    if is_retryable_status(resp.status()) && attempt < 2 {
                        last_detail = format!("HTTP {}", resp.status().as_u16());
                        eprintln!(
                            "[http] transient {last_detail} for upstream request, retry {}/3",
                            attempt + 1
                        );
                        sleep(retry_backoff(attempt)).await;
                        continue;
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    last_detail = err.to_string();
                    if attempt < 2 && is_transient_transport_error(&err) {
                        eprintln!(
                            "[http] transient error ({last_detail}) for upstream request, retry {}/3",
                            attempt + 1
                        );
                        sleep(retry_backoff(attempt)).await;
                        continue;
                    }
                    if doh_enabled && (err.is_connect() || err.is_request()) {
                        if let Some(resp) = self
                            .retry_via_doh(url_str, hdrs, doh_url, timeout)
                            .await
                        {
                            return Ok(resp);
                        }
                    }
                    return Err(ApiError::bad_gateway(
                        "upstream_fetch_failed",
                        format!("Request to '{url_str}' failed: {err}"),
                    ));
                }
            }
        }
        Err(ApiError::bad_gateway(
            "upstream_fetch_failed",
            format!("Request to '{url_str}' failed after retries: {last_detail}"),
        ))
    }

    /// Retrying streaming GET (no total-request timeout, 30s read timeout). Used for
    /// media pass-through and HLS segments so upstream 5xx/timeouts/connection
    /// resets are retried with short backoff before any body bytes are sent.
    #[allow(dead_code)]
    pub async fn get_streaming_resilient(
        &self,
        url_str: &str,
        headers: &HashMap<String, String>,
        max_attempts: usize,
    ) -> Result<Response, ApiError> {
        self.get_streaming_resilient_with_tls(url_str, headers, max_attempts, false)
            .await
    }

    /// Retrying streaming GET with strict TLS verification by default. Only falls back
    /// to `insecure_stream_client` if `allow_insecure_tls` is explicitly true AND the
    /// strict handshake fails with a certificate verification error.
    pub async fn get_streaming_resilient_with_tls(
        &self,
        url_str: &str,
        headers: &HashMap<String, String>,
        max_attempts: usize,
        allow_insecure_tls: bool,
    ) -> Result<Response, ApiError> {
        let hdrs = build_header_map(headers);
        let attempts = max_attempts.max(1);
        let mut last_detail = String::new();
        let safe_url = crate::ffmpeg::sanitize_presigned_urls(url_str);
        for attempt in 0..attempts {
            match self
                .stream_client
                .get(url_str)
                .headers(hdrs.clone())
                .send()
                .await
            {
                Ok(resp) => {
                    if is_retryable_status(resp.status()) && attempt + 1 < attempts {
                        last_detail = format!("HTTP {}", resp.status().as_u16());
                        eprintln!(
                            "[upstream] transient {last_detail}, retry {}/{attempts}",
                            attempt + 1
                        );
                        sleep(retry_backoff(attempt)).await;
                        continue;
                    }
                    return Ok(resp);
                }
                Err(err) => {
                    let err_text = crate::ffmpeg::sanitize_presigned_urls(&error_chain_string(&err));
                    last_detail = err_text.clone();
                    if is_reqwest_tls_error(&err) {
                        eprintln!(
                            "[upstream] TLS verify failed (code=tls_verify_failed) for {safe_url}: {err_text}"
                        );
                        if allow_insecure_tls {
                            eprintln!(
                                "[upstream] WARNING: retrying {safe_url} with allow_insecure_tls_fallback=true"
                            );
                            return self
                                .insecure_stream_client
                                .get(url_str)
                                .headers(hdrs)
                                .send()
                                .await
                                .map_err(|fb_err| {
                                    let fb_text = crate::ffmpeg::sanitize_presigned_urls(
                                        &error_chain_string(&fb_err),
                                    );
                                    ApiError::bad_gateway(
                                        "upstream_proxy_failed",
                                        format!("Upstream media request failed: {fb_text}"),
                                    )
                                });
                        }
                        return Err(ApiError::bad_gateway(
                            "tls_verify_failed",
                            format!(
                                "TLS certificate verification failed for {safe_url}: {err_text}. Try retrying, picking another stream, or enabling Allow insecure TLS fallback in Settings -> Debrid & Servers."
                            ),
                        ));
                    }
                    if attempt + 1 < attempts && is_transient_transport_error(&err) {
                        eprintln!(
                            "[upstream] transient error ({last_detail}), retry {}/{attempts}",
                            attempt + 1
                        );
                        sleep(retry_backoff(attempt)).await;
                        continue;
                    }
                    return Err(ApiError::bad_gateway(
                        "upstream_proxy_failed",
                        format!("Upstream media request failed: {err_text}"),
                    ));
                }
            }
        }
        Err(ApiError::bad_gateway(
            "upstream_proxy_failed",
            format!("Upstream media request failed after retries: {last_detail}"),
        ))
    }

    /// SSRF-safe outbound HTTP request used by sandboxed JavaScript plugins.
    /// Blocks localhost, private RFC1918/link-local/ULA IPs, and non-HTTP(S) schemes
    /// both before connecting and on every HTTP redirect.
    pub async fn plugin_fetch(
        &self,
        method: &str,
        url_str: &str,
        headers: &HashMap<String, String>,
        body: Option<String>,
        timeout: Duration,
    ) -> Result<(u16, String, HashMap<String, String>), ApiError> {
        self.plugin_fetch_with_validators(
            method,
            url_str,
            headers,
            body,
            timeout,
            validate_public_url,
            validate_public_url,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn plugin_fetch_with_validators(
        &self,
        method: &str,
        url_str: &str,
        headers: &HashMap<String, String>,
        body: Option<String>,
        timeout: Duration,
        initial_validator: impl Fn(&str) -> Result<Url, ApiError>,
        redirect_validator: impl Fn(&str) -> Result<Url, ApiError>,
    ) -> Result<(u16, String, HashMap<String, String>), ApiError> {
        let parsed = initial_validator(url_str)?;
        let req_method = reqwest::Method::from_str(&method.to_ascii_uppercase())
            .map_err(|_| ApiError::bad_request("invalid_http_method", "Unsupported HTTP method."))?;

        let mut current_url = parsed;
        let hdrs = build_header_map(headers);

        for _ in 0..5 {
            let mut req = self
                .plugin_client
                .request(req_method.clone(), current_url.clone())
                .timeout(timeout)
                .headers(hdrs.clone());
            if let Some(ref payload) = body {
                if !matches!(req_method, reqwest::Method::GET | reqwest::Method::HEAD) {
                    req = req.body(payload.clone());
                }
            }
            let resp = req.send().await.map_err(|err| {
                ApiError::bad_gateway("plugin_fetch_failed", format!("Plugin HTTP error: {err}"))
            })?;

            if resp.status().is_redirection() {
                if let Some(loc) = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                {
                    current_url =
                        resolve_and_validate_redirect(&current_url, loc, &redirect_validator)?;
                    continue;
                }
            }

            let status = resp.status().as_u16();
            let mut out_headers = HashMap::new();
            for (k, v) in resp.headers() {
                if let Ok(vs) = v.to_str() {
                    out_headers.insert(k.to_string(), vs.to_string());
                }
            }
            let text = resp.text().await.map_err(|err| {
                ApiError::bad_gateway("plugin_body_failed", format!("Failed reading body: {err}"))
            })?;
            return Ok((status, text, out_headers));
        }

        Err(ApiError::bad_gateway(
            "too_many_redirects",
            "Plugin fetch exceeded redirect limit.",
        ))
    }

    async fn retry_via_doh(
        &self,
        url_str: &str,
        headers: HeaderMap,
        doh_url: &str,
        timeout: Duration,
    ) -> Option<Response> {
        let parsed = Url::parse(url_str).ok()?;
        let host = parsed.host_str()?;
        if host.parse::<IpAddr>().is_ok() {
            return None;
        }
        let port = parsed.port_or_known_default()?;
        let ip = self.resolve_doh_ip(doh_url, host).await?;
        let sock = SocketAddr::new(ip, port);

        let doh_http = Client::builder()
            .user_agent("MkvPlayer/0.2 (macOS; DoH)")
            .resolve(host, sock)
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .build()
            .ok()?;

        doh_http.get(url_str).headers(headers).send().await.ok()
    }

    async fn resolve_doh_ip(&self, doh_url: &str, host: &str) -> Option<IpAddr> {
        let mut req_url = Url::parse(doh_url).ok()?;
        req_url
            .query_pairs_mut()
            .append_pair("name", host)
            .append_pair("type", "A");
        let resp = self
            .doh_client
            .get(req_url)
            .header("Accept", "application/dns-json")
            .send()
            .await
            .ok()?;
        let parsed: DohResponse = resp.json().await.ok()?;
        for ans in parsed.answer {
            if ans.record_type == 1 {
                if let Ok(ip) = ans.data.parse::<IpAddr>() {
                    if !is_private_ip(ip) {
                        return Some(ip);
                    }
                }
            }
        }
        None
    }
}

pub fn build_header_map(headers: &HashMap<String, String>) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) = (
            HeaderName::from_bytes(k.trim().as_bytes()),
            HeaderValue::from_str(v.trim()),
        ) {
            map.insert(name, val);
        }
    }
    map
}

pub fn resolve_and_validate_redirect(
    current_url: &Url,
    location: &str,
    validator: impl Fn(&str) -> Result<Url, ApiError>,
) -> Result<Url, ApiError> {
    let next = current_url
        .join(location.trim())
        .map_err(|_| ApiError::bad_request("invalid_redirect", "Invalid redirect URL."))?;
    validator(next.as_str())
}

pub fn validate_public_url(raw: &str) -> Result<Url, ApiError> {
    let url = Url::parse(raw).map_err(|_| {
        ApiError::bad_request("invalid_url", format!("Invalid plugin fetch URL: {raw}"))
    })?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ApiError::forbidden(
            "blocked_scheme",
            "Plugin sandbox only permits http:// and https:// requests.",
        ));
    }
    let host = url.host_str().ok_or_else(|| {
        ApiError::bad_request("missing_host", "URL is missing a hostname.")
    })?;
    let host_lc = host.to_ascii_lowercase();
    if host_lc == "localhost"
        || host_lc.ends_with(".local")
        || host_lc.ends_with(".localhost")
        || host_lc.ends_with(".internal")
    {
        return Err(ApiError::forbidden(
            "blocked_private_host",
            "Plugin sandbox blocks localhost and private network hosts.",
        ));
    }
    if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
        if is_private_ip(ip) {
            return Err(ApiError::forbidden(
                "blocked_private_ip",
                "Plugin sandbox blocks loopback and private IP ranges.",
            ));
        }
    } else {
        // Also resolve via OS DNS synchronously? Quick check: block numeric IP tricks.
        if let Ok(addrs) = std::net::ToSocketAddrs::to_socket_addrs(&(host, 80u16)) {
            for addr in addrs {
                if is_private_ip(addr.ip()) {
                    return Err(ApiError::forbidden(
                        "blocked_private_ip",
                        format!("Plugin host '{host}' resolves to a blocked private/local IP."),
                    ));
                }
            }
        }
    }
    Ok(url)
}

pub fn is_private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                // CGNAT 100.64.0.0/10
                || (oct[0] == 100 && (64..=127).contains(&oct[1]))
        }
        IpAddr::V6(v6) => {
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique local fc00::/7 or link-local fe80::/10
                || (seg0 & 0xfe00 == 0xfc00)
                || (seg0 & 0xffc0 == 0xfe80)
                || v6.to_ipv4_mapped().map(|v4| is_private_ip(IpAddr::V4(v4))).unwrap_or(false)
        }
    }
}
