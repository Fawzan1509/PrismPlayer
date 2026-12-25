use std::collections::HashMap;
use std::time::Duration;

use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
};
use futures_util::StreamExt;
use url::Url;
use crate::error::ApiError;
use crate::http_client::HttpClient;

/// Proxies upstream HLS playlists (rewriting relative segment/key/map URIs back through
/// our 127.0.0.1 proxy) and streams segments with full HTTP `Range` / `206 Partial Content`,
/// `Content-Range`, `Content-Length`, and `Accept-Ranges` forwarding so Apple `AVPlayer`
/// handles fMP4 HLS and `#EXT-X-BYTERANGE` streams natively.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub async fn proxy_stream_url(
    http: &HttpClient,
    base_url: &str,
    target_url: &str,
    headers: &HashMap<String, String>,
    incoming_headers: &HeaderMap,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<Response, ApiError> {
    proxy_stream_url_with_tls(
        http,
        base_url,
        target_url,
        headers,
        incoming_headers,
        doh_enabled,
        doh_url,
        false,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn proxy_stream_url_with_tls(
    http: &HttpClient,
    base_url: &str,
    target_url: &str,
    headers: &HashMap<String, String>,
    incoming_headers: &HeaderMap,
    doh_enabled: bool,
    doh_url: &str,
    allow_insecure_tls: bool,
) -> Result<Response, ApiError> {
    let mut merged = headers.clone();
    // Forward byte-range and conditional headers from AVPlayer so #EXT-X-BYTERANGE
    // and fMP4 initialization probes (Range: bytes=0-1) succeed cleanly.
    for hdr_name in ["range", "if-range"] {
        if let Some(val) = incoming_headers.get(hdr_name).and_then(|v| v.to_str().ok()) {
            merged.insert(hdr_name.to_string(), val.to_string());
        }
    }

    let url_path = target_url
        .split('?')
        .next()
        .unwrap_or(target_url)
        .to_ascii_lowercase();
    let looks_like_playlist = url_path.ends_with(".m3u8") || url_path.ends_with(".m3u");

    // Playlists use a bounded total timeout with retry; media segments use the
    // long-lived streaming client (30s read timeout, no total timeout) so slow
    // but flowing segments are never cut off at 20s.
    let resp = if looks_like_playlist {
        http.get_with_doh_resilient(target_url, &merged, doh_enabled, doh_url, Duration::from_secs(20))
            .await?
    } else {
        http.get_streaming_resilient_with_tls(target_url, &merged, 3, allow_insecure_tls)
            .await?
    };

    let status = resp.status();
    if crate::http_client::is_retryable_status(status) {
        eprintln!(
            "[hls-proxy] upstream still returned {} after retries for {}",
            status.as_u16(),
            url_path
        );
        let mut out = Response::new(Body::from("upstream temporarily unavailable"));
        *out.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
        out.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
        return Ok(out);
    }
    let content_type = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from)
        .unwrap_or_else(|| guess_media_content_type(target_url).to_string());

    let is_m3u8 = looks_like_playlist
        || content_type.to_ascii_lowercase().contains("mpegurl");

    if is_m3u8 && status.is_success() {
        let raw = resp.text().await.map_err(|e| {
            ApiError::bad_gateway("hls_proxy_read_failed", format!("Could not read playlist: {e}"))
        })?;
        let rewritten = rewrite_m3u8(&raw, target_url, base_url, headers);
        let mut out = Response::new(Body::from(rewritten));
        *out.status_mut() = StatusCode::OK;
        out.headers_mut().insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.apple.mpegurl"),
        );
        out.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-store"),
        );
        return Ok(out);
    }

    let axum_status = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let upstream_hdrs = resp.headers().clone();

    let byte_stream = resp.bytes_stream().map(|res| res.map_err(std::io::Error::other));
    let mut out = Response::new(Body::from_stream(byte_stream));
    *out.status_mut() = axum_status;

    let out_hdrs = out.headers_mut();
    if let Ok(ct) = HeaderValue::from_str(&content_type) {
        out_hdrs.insert(header::CONTENT_TYPE, ct);
    }
    for key in [
        header::CONTENT_LENGTH,
        header::CONTENT_RANGE,
        header::ACCEPT_RANGES,
        header::ETAG,
        header::LAST_MODIFIED,
        header::CACHE_CONTROL,
    ] {
        if let Some(val) = upstream_hdrs.get(&key) {
            out_hdrs.insert(key, val.clone());
        }
    }
    if !out_hdrs.contains_key(header::ACCEPT_RANGES) {
        out_hdrs.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    Ok(out)
}

fn guess_media_content_type(url: &str) -> &'static str {
    let path = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if path.ends_with(".m3u8") || path.ends_with(".m3u") {
        "application/vnd.apple.mpegurl"
    } else if path.ends_with(".ts") {
        "video/mp2t"
    } else if path.ends_with(".mp4") || path.ends_with(".m4s") || path.ends_with(".m4v") {
        "video/mp4"
    } else if path.ends_with(".m4a") || path.ends_with(".ec3") || path.ends_with(".ac3") {
        "audio/mp4"
    } else if path.ends_with(".vtt") {
        "text/vtt; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

pub fn rewrite_m3u8(
    playlist: &str,
    upstream_url: &str,
    proxy_base: &str,
    headers: &HashMap<String, String>,
) -> String {
    let Ok(base) = Url::parse(upstream_url) else {
        return playlist.to_string();
    };
    let headers_json = if headers.is_empty() {
        String::new()
    } else {
        serde_json::to_string(headers).unwrap_or_default()
    };

    let wrap = |raw_uri: &str| -> String {
        let resolved = base
            .join(raw_uri.trim())
            .map(|u| u.to_string())
            .unwrap_or_else(|_| raw_uri.trim().to_string());
        let mut proxied = format!("{proxy_base}/hls-proxy?url={}", encode_query(&resolved));
        if !headers_json.is_empty() {
            proxied.push_str("&headers=");
            proxied.push_str(&encode_query(&headers_json));
        }
        proxied
    };

    let mut lines = Vec::new();
    for line in playlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            lines.push(String::new());
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(rewritten_tag) = rewrite_uri_attribute(trimmed, &wrap) {
                lines.push(rewritten_tag);
            } else {
                lines.push(trimmed.to_string());
            }
            continue;
        }
        lines.push(wrap(trimmed));
    }
    lines.join("\n")
}

fn rewrite_uri_attribute(line: &str, wrap: &impl Fn(&str) -> String) -> Option<String> {
    let marker = "URI=\"";
    let start = line.find(marker)? + marker.len();
    let end = line[start..].find('"')? + start;
    let original = &line[start..end];
    let replacement = wrap(original);
    let mut out = String::with_capacity(line.len() + replacement.len());
    out.push_str(&line[..start]);
    out.push_str(&replacement);
    out.push_str(&line[end..]);
    Some(out)
}

pub fn encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
