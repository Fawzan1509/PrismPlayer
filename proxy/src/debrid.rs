use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;

use crate::error::ApiError;
use crate::http_client::HttpClient;
use crate::provider::BoxFuture;
use crate::store::AppSettings;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedDebridLink {
    pub provider: String,
    pub url: String,
    pub filename: Option<String>,
}

/// Clean trait implemented by Real-Debrid, AllDebrid, Premiumize, Debrid-Link, and TorBox.
pub trait DebridProvider: Send + Sync {
    fn name(&self) -> &str;
    fn resolve_magnet<'a>(
        &'a self,
        http: &'a HttpClient,
        magnet: &'a str,
    ) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>>;
    fn test_connection<'a>(
        &'a self,
        http: &'a HttpClient,
    ) -> BoxFuture<'a, Result<String, ApiError>>;
}

pub struct RealDebridProvider { pub api_key: String }
pub struct AllDebridProvider { pub api_key: String }
pub struct PremiumizeProvider { pub api_key: String }
pub struct DebridLinkProvider { pub api_key: String }
pub struct TorBoxProvider { pub api_key: String }

impl DebridProvider for RealDebridProvider {
    fn name(&self) -> &str { "Real-Debrid" }
    fn resolve_magnet<'a>(&'a self, http: &'a HttpClient, magnet: &'a str) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>> {
        Box::pin(resolve_real_debrid(http, magnet, &self.api_key))
    }
    fn test_connection<'a>(&'a self, http: &'a HttpClient) -> BoxFuture<'a, Result<String, ApiError>> {
        Box::pin(async move {
            let resp = http.raw()
                .get("https://api.real-debrid.com/rest/1.0/user")
                .header("Authorization", format!("Bearer {}", self.api_key.trim()))
                .timeout(Duration::from_secs(8))
                .send().await
                .map_err(|e| ApiError::bad_gateway("rd_test_failed", format!("{e}")))?;
            if !resp.status().is_success() {
                return Err(ApiError::bad_gateway("rd_auth_failed", format!("Real-Debrid HTTP {}", resp.status())));
            }
            let json: serde_json::Value = resp.json().await.unwrap_or_default();
            let user = json.get("username").and_then(|v| v.as_str()).unwrap_or("ok");
            Ok(format!("Connected as {user}"))
        })
    }
}

impl DebridProvider for AllDebridProvider {
    fn name(&self) -> &str { "AllDebrid" }
    fn resolve_magnet<'a>(&'a self, http: &'a HttpClient, magnet: &'a str) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>> {
        Box::pin(resolve_alldebrid(http, magnet, &self.api_key))
    }
    fn test_connection<'a>(&'a self, http: &'a HttpClient) -> BoxFuture<'a, Result<String, ApiError>> {
        Box::pin(async move {
            let url = format!("https://api.alldebrid.com/v4/user?agent=PrismPlayer&apikey={}", encode_param(self.api_key.trim()));
            let resp = http.raw().get(url).timeout(Duration::from_secs(8)).send().await
                .map_err(|e| ApiError::bad_gateway("ad_test_failed", format!("{e}")))?;
            if !resp.status().is_success() {
                return Err(ApiError::bad_gateway("ad_auth_failed", format!("AllDebrid HTTP {}", resp.status())));
            }
            let json: serde_json::Value = resp.json().await.unwrap_or_default();
            if json.get("status").and_then(|v| v.as_str()) != Some("success") {
                return Err(ApiError::bad_gateway("ad_auth_failed", "AllDebrid rejected API key."));
            }
            let user = json.pointer("/data/user/username").and_then(|v| v.as_str()).unwrap_or("ok");
            Ok(format!("Connected as {user}"))
        })
    }
}

impl DebridProvider for PremiumizeProvider {
    fn name(&self) -> &str { "Premiumize" }
    fn resolve_magnet<'a>(&'a self, http: &'a HttpClient, magnet: &'a str) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>> {
        Box::pin(resolve_premiumize(http, magnet, &self.api_key))
    }
    fn test_connection<'a>(&'a self, http: &'a HttpClient) -> BoxFuture<'a, Result<String, ApiError>> {
        Box::pin(async move {
            let url = format!("https://www.premiumize.me/api/account/info?apikey={}", encode_param(self.api_key.trim()));
            let resp = http.raw().get(url).timeout(Duration::from_secs(8)).send().await
                .map_err(|e| ApiError::bad_gateway("pm_test_failed", format!("{e}")))?;
            let json: serde_json::Value = resp.json().await.unwrap_or_default();
            if json.get("status").and_then(|v| v.as_str()) != Some("success") {
                return Err(ApiError::bad_gateway("pm_auth_failed", "Premiumize rejected API key."));
            }
            let cid = json.get("customer_id").and_then(|v| v.as_i64()).map(|n| n.to_string()).unwrap_or_else(|| "ok".to_string());
            Ok(format!("Connected (ID {cid})"))
        })
    }
}

impl DebridProvider for DebridLinkProvider {
    fn name(&self) -> &str { "Debrid-Link" }
    fn resolve_magnet<'a>(&'a self, http: &'a HttpClient, magnet: &'a str) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>> {
        Box::pin(resolve_debridlink(http, magnet, &self.api_key))
    }
    fn test_connection<'a>(&'a self, http: &'a HttpClient) -> BoxFuture<'a, Result<String, ApiError>> {
        Box::pin(async move {
            let resp = http.raw()
                .get("https://debrid-link.com/api/v2/account/infos")
                .header("Authorization", format!("Bearer {}", self.api_key.trim()))
                .timeout(Duration::from_secs(8))
                .send().await
                .map_err(|e| ApiError::bad_gateway("dl_test_failed", format!("{e}")))?;
            if !resp.status().is_success() {
                return Err(ApiError::bad_gateway("dl_auth_failed", format!("Debrid-Link HTTP {}", resp.status())));
            }
            let json: serde_json::Value = resp.json().await.unwrap_or_default();
            let user = json.pointer("/value/username").and_then(|v| v.as_str()).unwrap_or("ok");
            Ok(format!("Connected as {user}"))
        })
    }
}

impl DebridProvider for TorBoxProvider {
    fn name(&self) -> &str { "TorBox" }
    fn resolve_magnet<'a>(&'a self, http: &'a HttpClient, magnet: &'a str) -> BoxFuture<'a, Result<ResolvedDebridLink, ApiError>> {
        Box::pin(resolve_torbox(http, magnet, &self.api_key))
    }
    fn test_connection<'a>(&'a self, http: &'a HttpClient) -> BoxFuture<'a, Result<String, ApiError>> {
        Box::pin(async move {
            let resp = http.raw()
                .get("https://api.torbox.app/v1/api/user/me")
                .header("Authorization", format!("Bearer {}", self.api_key.trim()))
                .timeout(Duration::from_secs(8))
                .send().await
                .map_err(|e| ApiError::bad_gateway("tb_test_failed", format!("{e}")))?;
            if !resp.status().is_success() {
                return Err(ApiError::bad_gateway("tb_auth_failed", format!("TorBox HTTP {}", resp.status())));
            }
            Ok("Connected to TorBox".to_string())
        })
    }
}

pub fn configured_debrid_providers(settings: &AppSettings) -> Vec<Box<dyn DebridProvider>> {
    let mut out: Vec<Box<dyn DebridProvider>> = Vec::new();
    if !settings.real_debrid_api_key.trim().is_empty() {
        out.push(Box::new(RealDebridProvider { api_key: settings.real_debrid_api_key.clone() }));
    }
    if !settings.alldebrid_api_key.trim().is_empty() {
        out.push(Box::new(AllDebridProvider { api_key: settings.alldebrid_api_key.clone() }));
    }
    if !settings.premiumize_api_key.trim().is_empty() {
        out.push(Box::new(PremiumizeProvider { api_key: settings.premiumize_api_key.clone() }));
    }
    if !settings.debridlink_api_key.trim().is_empty() {
        out.push(Box::new(DebridLinkProvider { api_key: settings.debridlink_api_key.clone() }));
    }
    if !settings.torbox_api_key.trim().is_empty() {
        out.push(Box::new(TorBoxProvider { api_key: settings.torbox_api_key.clone() }));
    }
    out
}

pub async fn resolve_magnet_via_settings(
    http: &HttpClient,
    magnet: &str,
    settings: &AppSettings,
) -> Result<ResolvedDebridLink, ApiError> {
    let providers = configured_debrid_providers(settings);
    if providers.is_empty() {
        return Err(ApiError::bad_request(
            "debrid_not_configured",
            "Configure a Debrid API key in Settings -> Sources & Plugins (or enable TorrServer P2P).",
        ));
    }
    let mut last_err = None;
    for provider in providers {
        match provider.resolve_magnet(http, magnet).await {
            Ok(link) => return Ok(link),
            Err(err) => last_err = Some(format!("{}: {}", provider.name(), err.message)),
        }
    }
    Err(ApiError::bad_gateway(
        "debrid_resolution_failed",
        last_err.unwrap_or_else(|| "All configured Debrid providers failed.".to_string()),
    ))
}

pub async fn test_debrid_by_id(
    http: &HttpClient,
    provider_id: &str,
    api_key: &str,
) -> Result<String, ApiError> {
    if api_key.trim().is_empty() {
        return Err(ApiError::bad_request("missing_api_key", "Enter an API key first."));
    }
    let provider: Box<dyn DebridProvider> = match provider_id {
        "real_debrid" | "debrid:real_debrid" => Box::new(RealDebridProvider { api_key: api_key.to_string() }),
        "alldebrid" | "debrid:alldebrid" => Box::new(AllDebridProvider { api_key: api_key.to_string() }),
        "premiumize" | "debrid:premiumize" => Box::new(PremiumizeProvider { api_key: api_key.to_string() }),
        "debridlink" | "debrid:debridlink" => Box::new(DebridLinkProvider { api_key: api_key.to_string() }),
        "torbox" | "debrid:torbox" => Box::new(TorBoxProvider { api_key: api_key.to_string() }),
        _ => return Err(ApiError::bad_request("unknown_debrid", "Unknown Debrid provider.")),
    };
    provider.test_connection(http).await
}

async fn resolve_real_debrid(http: &HttpClient, magnet: &str, api_key: &str) -> Result<ResolvedDebridLink, ApiError> {
    let client = http.raw();
    let auth = format!("Bearer {}", api_key.trim());

    let add_resp = client
        .post("https://api.real-debrid.com/rest/1.0/torrents/addMagnet")
        .header("Authorization", &auth)
        .form(&[("magnet", magnet)])
        .timeout(Duration::from_secs(15))
        .send().await
        .map_err(|e| ApiError::bad_gateway("rd_error", format!("Real-Debrid request failed: {e}")))?;
    if !add_resp.status().is_success() {
        return Err(ApiError::bad_gateway("rd_http_error", format!("Real-Debrid addMagnet returned HTTP {}", add_resp.status())));
    }
    let added: serde_json::Value = add_resp.json().await.map_err(|e| ApiError::bad_gateway("rd_parse_error", format!("{e}")))?;
    let torrent_id = added.get("id").and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::bad_gateway("rd_missing_id", "Real-Debrid returned no torrent ID."))?;

    let _ = client
        .post(format!("https://api.real-debrid.com/rest/1.0/torrents/selectFiles/{torrent_id}"))
        .header("Authorization", &auth)
        .form(&[("files", "all")])
        .timeout(Duration::from_secs(10))
        .send().await;

    let info: serde_json::Value = client
        .get(format!("https://api.real-debrid.com/rest/1.0/torrents/info/{torrent_id}"))
        .header("Authorization", &auth)
        .timeout(Duration::from_secs(12))
        .send().await
        .map_err(|e| ApiError::bad_gateway("rd_info_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("rd_parse_error", format!("{e}")))?;

    let link = info.get("links").and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::unprocessable("rd_not_cached", "Torrent is not instantly cached on Real-Debrid yet."))?;

    let unr: serde_json::Value = client
        .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
        .header("Authorization", &auth)
        .form(&[("link", link)])
        .timeout(Duration::from_secs(12))
        .send().await
        .map_err(|e| ApiError::bad_gateway("rd_unrestrict_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("rd_parse_error", format!("{e}")))?;

    let download = unr.get("download").and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::bad_gateway("rd_no_url", "Real-Debrid returned no download URL."))?;

    Ok(ResolvedDebridLink {
        provider: "Real-Debrid".to_string(),
        url: download.to_string(),
        filename: unr.get("filename").and_then(|v| v.as_str()).map(String::from),
    })
}

async fn resolve_alldebrid(http: &HttpClient, magnet: &str, api_key: &str) -> Result<ResolvedDebridLink, ApiError> {
    let client = http.raw();
    let up_url = format!(
        "https://api.alldebrid.com/v4/magnet/upload?agent=PrismPlayer&apikey={}&magnets[]={}",
        encode_param(api_key.trim()),
        encode_param(magnet)
    );
    let up: serde_json::Value = client.get(up_url).timeout(Duration::from_secs(12)).send().await
        .map_err(|e| ApiError::bad_gateway("ad_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("ad_parse_error", format!("{e}")))?;

    let mag_id = up.pointer("/data/magnets/0/id").and_then(|v| v.as_u64())
        .ok_or_else(|| ApiError::bad_gateway("ad_missing_id", "AllDebrid returned no magnet ID."))?;

    let st_url = format!(
        "https://api.alldebrid.com/v4/magnet/status?agent=PrismPlayer&apikey={}&id={mag_id}",
        encode_param(api_key.trim())
    );
    let st: serde_json::Value = client.get(st_url).timeout(Duration::from_secs(12)).send().await
        .map_err(|e| ApiError::bad_gateway("ad_status_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("ad_parse_error", format!("{e}")))?;

    let raw_link = st.pointer("/data/magnets/links/0/link").and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::unprocessable("ad_not_cached", "Magnet is not ready on AllDebrid yet."))?;

    let unlock_url = format!(
        "https://api.alldebrid.com/v4/link/unlock?agent=PrismPlayer&apikey={}&link={}",
        encode_param(api_key.trim()),
        encode_param(raw_link)
    );
    let unlocked: serde_json::Value = client.get(unlock_url).timeout(Duration::from_secs(12)).send().await
        .map_err(|e| ApiError::bad_gateway("ad_unlock_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("ad_parse_error", format!("{e}")))?;

    let final_url = unlocked.pointer("/data/link").and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::bad_gateway("ad_no_url", "AllDebrid returned no stream URL."))?;

    Ok(ResolvedDebridLink {
        provider: "AllDebrid".to_string(),
        url: final_url.to_string(),
        filename: unlocked.pointer("/data/filename").and_then(|v| v.as_str()).map(String::from),
    })
}

async fn resolve_premiumize(http: &HttpClient, magnet: &str, api_key: &str) -> Result<ResolvedDebridLink, ApiError> {
    let client = http.raw();
    let body: serde_json::Value = client
        .post("https://www.premiumize.me/api/transfer/directdl")
        .form(&[("apikey", api_key.trim()), ("src", magnet)])
        .timeout(Duration::from_secs(15))
        .send().await
        .map_err(|e| ApiError::bad_gateway("pm_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("pm_parse_error", format!("{e}")))?;

    let stream = body.pointer("/content/0/stream_link")
        .or_else(|| body.pointer("/content/0/link"))
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::unprocessable("pm_not_cached", "Premiumize returned no direct link for magnet."))?;

    Ok(ResolvedDebridLink {
        provider: "Premiumize".to_string(),
        url: stream.to_string(),
        filename: body.pointer("/content/0/path").and_then(|v| v.as_str()).map(String::from),
    })
}

async fn resolve_debridlink(http: &HttpClient, magnet: &str, api_key: &str) -> Result<ResolvedDebridLink, ApiError> {
    let client = http.raw();
    let auth = format!("Bearer {}", api_key.trim());
    let body: serde_json::Value = client
        .post("https://debrid-link.com/api/v2/seedbox/add")
        .header("Authorization", &auth)
        .json(&serde_json::json!({ "url": magnet, "async": false }))
        .timeout(Duration::from_secs(15))
        .send().await
        .map_err(|e| ApiError::bad_gateway("dl_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("dl_parse_error", format!("{e}")))?;

    let dl = body.pointer("/value/files/0/downloadUrl")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::unprocessable("dl_not_cached", "Debrid-Link returned no instant stream URL."))?;

    Ok(ResolvedDebridLink {
        provider: "Debrid-Link".to_string(),
        url: dl.to_string(),
        filename: body.pointer("/value/files/0/name").and_then(|v| v.as_str()).map(String::from),
    })
}

async fn resolve_torbox(http: &HttpClient, magnet: &str, api_key: &str) -> Result<ResolvedDebridLink, ApiError> {
    let client = http.raw();
    let auth = format!("Bearer {}", api_key.trim());

    let create_resp = client
        .post("https://api.torbox.app/v1/api/torrents/createtorrent")
        .header("Authorization", &auth)
        .json(&serde_json::json!({ "magnet": magnet, "seed": 1, "allow_zip": false }))
        .timeout(Duration::from_secs(15))
        .send().await
        .map_err(|e| ApiError::bad_gateway("torbox_error", format!("TorBox request failed: {e}")))?;
    if !create_resp.status().is_success() {
        return Err(ApiError::bad_gateway("torbox_http_error", format!("TorBox returned HTTP {}", create_resp.status())));
    }
    let body: serde_json::Value = create_resp.json().await.map_err(|e| ApiError::bad_gateway("torbox_parse_error", format!("{e}")))?;
    let torrent_id = body.pointer("/data/torrent_id").and_then(|v| v.as_u64())
        .ok_or_else(|| ApiError::bad_gateway("torbox_missing_id", "TorBox returned no torrent_id."))?;

    let mut req_url = url::Url::parse("https://api.torbox.app/v1/api/torrents/requestdl").unwrap();
    req_url.query_pairs_mut()
        .append_pair("token", api_key.trim())
        .append_pair("torrent_id", &torrent_id.to_string())
        .append_pair("file_id", "0")
        .append_pair("zip_link", "false");

    let dl_json: serde_json::Value = client.get(req_url).timeout(Duration::from_secs(12)).send().await
        .map_err(|e| ApiError::bad_gateway("torbox_dl_error", format!("{e}")))?
        .json().await
        .map_err(|e| ApiError::bad_gateway("torbox_parse_error", format!("{e}")))?;
    let url = dl_json.get("data").and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::unprocessable("torbox_not_ready", "TorBox stream link is not ready yet."))?;

    Ok(ResolvedDebridLink {
        provider: "TorBox".to_string(),
        url: url.to_string(),
        filename: None,
    })
}

/// P2P ramp-up defaults. Cache stays bounded (512 MB default, 1024 MB max) while
/// 95% read-ahead and 25% preload keep TorrServer fetching ahead of playback.
pub const TORRSERVER_DEFAULT_CACHE_MB: u64 = 512;
pub const TORRSERVER_READER_READAHEAD: u64 = 95;
pub const TORRSERVER_DEFAULT_PRELOAD_CACHE: u64 = 25;
pub const TORRSERVER_DEFAULT_CONNECTIONS_LIMIT: u64 = 100;
pub const TORRSERVER_MIN_CONNECTIONS_LIMIT: u64 = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrServerTuning {
    pub cache_size_bytes: u64,
    pub preload_cache: u64,
    pub connections_limit: u64,
    pub force_encrypt: bool,
}

impl Default for TorrServerTuning {
    fn default() -> Self {
        Self {
            cache_size_bytes: TORRSERVER_DEFAULT_CACHE_MB * 1024 * 1024,
            preload_cache: TORRSERVER_DEFAULT_PRELOAD_CACHE,
            connections_limit: TORRSERVER_DEFAULT_CONNECTIONS_LIMIT,
            force_encrypt: false,
        }
    }
}

impl From<&AppSettings> for TorrServerTuning {
    fn from(s: &AppSettings) -> Self {
        let cache_mb = match s.torrserver_cache_mb {
            64..=1024 => s.torrserver_cache_mb,
            _ => TORRSERVER_DEFAULT_CACHE_MB,
        };
        let preload = s.torrserver_preload_cache.clamp(5, 50);
        let conns = s
            .torrserver_connections_limit
            .clamp(TORRSERVER_MIN_CONNECTIONS_LIMIT, 300);
        Self {
            cache_size_bytes: cache_mb * 1024 * 1024,
            preload_cache: preload,
            connections_limit: conns,
            force_encrypt: s.torrserver_force_encrypt,
        }
    }
}

/// Non-destructively merges our high-throughput P2P streaming defaults into an existing
/// TorrServer `BTSets` JSON object, preserving all existing and unknown `MatriX.152` keys.
pub fn merge_torrserver_settings(
    existing: &serde_json::Value,
    tuning: &TorrServerTuning,
) -> serde_json::Value {
    let mut map = existing.as_object().cloned().unwrap_or_default();
    map.insert("CacheSize".to_string(), serde_json::json!(tuning.cache_size_bytes));
    map.insert("PreloadCache".to_string(), serde_json::json!(tuning.preload_cache));
    map.insert("ReaderReadAHead".to_string(), serde_json::json!(TORRSERVER_READER_READAHEAD));
    map.insert("ConnectionsLimit".to_string(), serde_json::json!(tuning.connections_limit));
    map.insert("UseDisk".to_string(), serde_json::json!(false));
    map.insert("RetrackersMode".to_string(), serde_json::json!(1));
    map.insert("DisableDHT".to_string(), serde_json::json!(false));
    map.insert("DisablePEX".to_string(), serde_json::json!(false));
    map.insert("DisableUPNP".to_string(), serde_json::json!(false));
    map.insert("DisableTCP".to_string(), serde_json::json!(false));
    map.insert("DisableUTP".to_string(), serde_json::json!(false));
    map.insert("DownloadRateLimit".to_string(), serde_json::json!(0));
    map.insert("ForceEncrypt".to_string(), serde_json::json!(tuning.force_encrypt));
    serde_json::Value::Object(map)
}

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct TorrentStatusRaw {
    pub download_speed: f64,
    pub upload_speed: f64,
    pub connected_seeders: u64,
    pub active_peers: u64,
    pub total_peers: u64,
    pub pending_peers: u64,
    pub preloaded_bytes: u64,
    pub preload_size: u64,
    pub torrent_size: u64,
    pub stat_string: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct P2PStatsResponse {
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_download_speed_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download_speed_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload_speed_bps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_formatted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connected_seeders: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_peers: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_peers: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_peers: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preloaded_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preload_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preload_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub torrent_size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state_string: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub health: Option<String>, // "good" | "low" | "stalled"
}

impl P2PStatsResponse {
    pub fn inactive() -> Self {
        Self {
            active: false,
            hash: None,
            raw_download_speed_bps: None,
            download_speed_bps: None,
            upload_speed_bps: None,
            speed_formatted: None,
            connected_seeders: None,
            active_peers: None,
            total_peers: None,
            pending_peers: None,
            preloaded_bytes: None,
            preload_size: None,
            preload_percent: None,
            torrent_size: None,
            state_string: None,
            health: None,
        }
    }
}

pub fn compute_preload_percent(preloaded_bytes: u64, preload_size: u64) -> f64 {
    if preload_size == 0 {
        return 100.0;
    }
    ((preloaded_bytes as f64 / preload_size as f64) * 100.0).clamp(0.0, 100.0)
}

pub fn smooth_speed_3sample(history: &mut std::collections::VecDeque<f64>, sample_bps: f64) -> f64 {
    let clean = if sample_bps.is_finite() && sample_bps >= 0.0 {
        sample_bps
    } else {
        0.0
    };
    if history.len() >= 3 {
        history.pop_front();
    }
    history.push_back(clean);
    let sum: f64 = history.iter().sum();
    sum / (history.len() as f64)
}

pub fn format_speed_bps(bps: f64) -> String {
    let mb = bps / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB/s")
    } else {
        format!("{:.0} KB/s", (bps / 1024.0).max(0.0))
    }
}

pub fn compute_p2p_health(speed_bps: f64, preload_percent: f64, is_buffering: bool) -> &'static str {
    if speed_bps <= 0.0 && (is_buffering || preload_percent < 100.0) {
        "stalled"
    } else if speed_bps < 1_048_576.0 {
        // Under 1 MB/s
        "low"
    } else {
        "good"
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TorrServerStats {
    pub hash: String,
    pub download_speed_bps: f64,
    pub active_peers: u64,
    pub total_peers: u64,
    pub preload_percent: f64,
    pub preloaded_bytes: u64,
    pub preload_size: u64,
    pub torrent_size: u64,
    pub state_string: String,
}

/// Returns true if a URL targets a local TorrServer `/stream?link=...` endpoint.
pub fn is_torrserver_stream_url(raw_url: &str) -> bool {
    let lc = raw_url.to_ascii_lowercase();
    (lc.starts_with("http://127.0.0.1:") || lc.starts_with("http://localhost:"))
        && lc.contains("/stream")
        && lc.contains("link=")
}

/// Extracts the lowercase btih info-hash from a magnet URI if present.
pub fn extract_info_hash_from_magnet(magnet: &str) -> Option<String> {
    let lc = magnet.to_ascii_lowercase();
    let idx = lc.find("urn:btih:")?;
    let rest = &magnet[idx + "urn:btih:".len()..];
    let hash: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect();
    if hash.len() >= 16 {
        Some(hash.to_ascii_lowercase())
    } else {
        None
    }
}

/// Zero-config, single-flight TorrServer sidecar manager for direct P2P magnet streaming.
#[derive(Debug, Clone, Serialize)]
pub struct TorrServerStatus {
    pub state: String, // "ready" | "starting" | "running" | "error" | "missing"
    pub running: bool,
    pub binary_found: bool,
    pub binary_path: Option<String>,
    pub binary_source: Option<String>, // "custom" | "env" | "bundled" | "homebrew"
    pub port: Option<u16>,
    pub url: Option<String>,
    pub pid: Option<u32>,
    pub active_hash: Option<String>,
    pub last_error: Option<String>,
    pub logs: Vec<String>,
}

struct ManagedTorrServer {
    pid: u32,
    port: u16,
    bin_path: String,
    bin_source: String,
    child: Child,
}

struct TorrServerInner {
    managed: Option<ManagedTorrServer>,
    active_hash: Option<String>,
    active_p2p_sessions: usize,
    last_active_at: Option<tokio::time::Instant>,
    last_preload_at: Option<tokio::time::Instant>,
    speed_history: std::collections::VecDeque<f64>,
    state: String,
    last_error: Option<String>,
    logs: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>,
    control_client: reqwest::Client,
    /// Optional isolated data folder (used by tests so parallel TorrServer
    /// instances never contend on the same bbolt `config.db`).
    data_dir: Option<std::path::PathBuf>,
}

impl Default for TorrServerInner {
    fn default() -> Self {
        let control_client = reqwest::Client::builder()
            .tcp_nodelay(true)
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Duration::from_secs(60))
            .timeout(Duration::from_secs(4))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            managed: None,
            active_hash: None,
            active_p2p_sessions: 0,
            last_active_at: None,
            last_preload_at: None,
            speed_history: std::collections::VecDeque::with_capacity(3),
            state: "ready".to_string(),
            last_error: None,
            logs: Arc::new(std::sync::Mutex::new(std::collections::VecDeque::with_capacity(80))),
            control_client,
            data_dir: None,
        }
    }
}

#[derive(Clone, Default)]
pub struct TorrServerManager {
    inner: Arc<Mutex<TorrServerInner>>,
}

impl TorrServerManager {
    /// Test-only manager with a unique TorrServer data folder.
    #[cfg(test)]
    pub fn for_test(label: &str) -> Self {
        let mgr = Self::default();
        let dir = std::env::temp_dir().join(format!(
            "prismplayer-torrserver-test-{label}-{}",
            crate::store::make_id("t")
        ));
        if let Ok(mut inner) = mgr.inner.try_lock() {
            inner.data_dir = Some(dir);
        }
        mgr
    }
}

const TORRSERVER_LOG_CAP: usize = 80;
const TORRSERVER_READY_TIMEOUT: Duration = Duration::from_secs(8);
const TORRSERVER_POLL_INTERVAL: Duration = Duration::from_millis(150);

/// Resolves TorrServer binary in exact priority order:
/// 1. Explicit user override (only when custom path mode is enabled and file exists)
/// 2. `TORRSERVER_BIN` environment variable
/// 3. Bundled binary inside `.app` (`../Resources/TorrServer` or `../Helpers/TorrServer` relative to current exe)
/// 4. Local dev fallback (`/opt/homebrew/bin/TorrServer`, `/opt/homebrew/bin/torrserver`)
pub fn resolve_torrserver_binary(
    custom_path_enabled: bool,
    custom_bin_path: &str,
) -> Option<(String, String)> {
    // 1. Explicit custom override
    if custom_path_enabled {
        let trimmed = custom_bin_path.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_file() {
            return Some((trimmed.to_string(), "custom".to_string()));
        }
    }

    // 2. Environment variable (also used by SwiftUI to pass Bundle.main.resourceURL/TorrServer)
    if let Ok(env_bin) = std::env::var("TORRSERVER_BIN") {
        let trimmed = env_bin.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_file() {
            let source = if trimmed.contains(".app/Contents/") {
                "bundled"
            } else {
                "env"
            };
            return Some((trimmed.to_string(), source.to_string()));
        }
    }

    // 3. Bundled inside .app relative to current executable
    if let Ok(exe) = std::env::current_exe() {
        if let Some(macos_dir) = exe.parent() {
            if let Some(contents_dir) = macos_dir.parent() {
                for rel in ["Resources/TorrServer", "Helpers/TorrServer"] {
                    let cand = contents_dir.join(rel);
                    if cand.is_file() {
                        return Some((cand.display().to_string(), "bundled".to_string()));
                    }
                }
            }
        }
    }

    // 4. Local dev Homebrew fallbacks
    for cand in ["/opt/homebrew/bin/TorrServer", "/opt/homebrew/bin/torrserver"] {
        if Path::new(cand).is_file() {
            return Some((cand.to_string(), "homebrew".to_string()));
        }
    }

    None
}

pub fn torrserver_data_dir() -> std::path::PathBuf {
    let dir = if let Ok(home) = std::env::var("HOME") {
        std::path::PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("MkvPlayer")
            .join("torrserver")
    } else {
        std::env::temp_dir().join("prismplayer-torrserver")
    };
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Maps Stremio 0-based `fileIdx` to TorrServer 1-based `index`.
pub fn map_stremio_file_idx(file_idx: Option<usize>) -> Option<usize> {
    file_idx.map(|i| i + 1)
}

/// Picks the 1-based ID of the largest playable video file from TorrServer `file_stats`,
/// ignoring non-video files (`.nfo`, `.txt`, `.srt`, images) and preferring non-sample files.
pub fn pick_largest_video_file_index(file_stats: &[serde_json::Value]) -> Option<usize> {
    const VIDEO_EXTS: &[&str] = &[".mkv", ".mp4", ".m2ts", ".avi", ".mov", ".webm", ".ts"];
    let mut best_regular: Option<(usize, u64)> = None;
    let mut best_sample: Option<(usize, u64)> = None;

    for (pos, entry) in file_stats.iter().enumerate() {
        let id = entry
            .get("id")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize)
            .unwrap_or(pos + 1);
        let name = entry
            .get("path")
            .or_else(|| entry.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let len = entry.get("length").and_then(|v| v.as_u64()).unwrap_or(0);

        if !VIDEO_EXTS.iter().any(|ext| name.ends_with(ext)) {
            continue;
        }
        let is_sample = name.contains("sample");
        let slot = if is_sample { &mut best_sample } else { &mut best_regular };
        if slot.map(|(_, b)| len > b).unwrap_or(true) {
            *slot = Some((id, len));
        }
    }

    best_regular.or(best_sample).map(|(id, _)| id)
}

fn push_log_line(buf: &Arc<std::sync::Mutex<std::collections::VecDeque<String>>>, line: String) {
    if let Ok(mut guard) = buf.lock() {
        if guard.len() >= TORRSERVER_LOG_CAP {
            guard.pop_front();
        }
        guard.push_back(line);
    }
}

fn snapshot_logs(buf: &Arc<std::sync::Mutex<std::collections::VecDeque<String>>>) -> Vec<String> {
    buf.lock().map(|g| g.iter().cloned().collect()).unwrap_or_default()
}

fn spawn_log_reader<R>(reader: R, label: &'static str, buf: Arc<std::sync::Mutex<std::collections::VecDeque<String>>>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    use tokio::io::{AsyncBufReadExt, BufReader};
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                push_log_line(&buf, format!("[{label}] {trimmed}"));
            }
        }
    });
}

fn choose_free_loopback_port(preferred_port: u16) -> Result<u16, ApiError> {
    if preferred_port > 0 {
        if let Ok(listener) = std::net::TcpListener::bind(("127.0.0.1", preferred_port)) {
            let port = listener.local_addr().map(|a| a.port()).unwrap_or(preferred_port);
            drop(listener);
            return Ok(port);
        }
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| ApiError::internal("torrserver_port_failed", format!("Could not allocate loopback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| ApiError::internal("torrserver_port_failed", format!("{e}")))?
        .port();
    drop(listener);
    Ok(port)
}

async fn terminate_child_gracefully(mut child: Child, pid: u32) {
    // 1. Send SIGTERM to the specific PID we spawned (never touch unrelated processes).
    let _ = Command::new("/bin/kill")
        .args(["-TERM", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;

    // 2. Wait up to 2s for graceful exit.
    if tokio::time::timeout(Duration::from_secs(2), child.wait()).await.is_ok() {
        return;
    }

    // 3. Force kill and reap to guarantee zero zombie processes.
    let _ = child.kill().await;
    let _ = child.wait().await;
}

impl TorrServerManager {
    pub async fn status(&self, custom_path_enabled: bool, custom_bin_path: &str) -> TorrServerStatus {
        let mut inner = self.inner.lock().await;
        // Detect if managed child exited unexpectedly since last call.
        let exited = inner
            .managed
            .as_mut()
            .is_some_and(|m| !matches!(m.child.try_wait(), Ok(None)));
        if exited {
            inner.managed = None;
            if inner.state == "running" {
                inner.state = "error".to_string();
                inner.last_error = Some("TorrServer exited unexpectedly. It will restart automatically on the next P2P request.".to_string());
            }
        }

        let resolved = resolve_torrserver_binary(custom_path_enabled, custom_bin_path);
        let logs = snapshot_logs(&inner.logs);

        if let Some(ref m) = inner.managed {
            return TorrServerStatus {
                state: "running".to_string(),
                running: true,
                binary_found: true,
                binary_path: Some(m.bin_path.clone()),
                binary_source: Some(m.bin_source.clone()),
                port: Some(m.port),
                url: Some(format!("http://127.0.0.1:{}", m.port)),
                pid: Some(m.pid),
                active_hash: inner.active_hash.clone(),
                last_error: None,
                logs,
            };
        }

        let (state, binary_found, binary_path, binary_source) = match resolved {
            Some((p, src)) => (inner.state.clone(), true, Some(p), Some(src)),
            None => ("missing".to_string(), false, None, None),
        };
        TorrServerStatus {
            state,
            running: false,
            binary_found,
            binary_path,
            binary_source,
            port: None,
            url: None,
            pid: None,
            active_hash: None,
            last_error: inner.last_error.clone(),
            logs,
        }
    }

    /// Single-flight lazy starter using default P2P throughput tuning.
    #[cfg(test)]
    pub async fn ensure_started(
        &self,
        custom_path_enabled: bool,
        custom_bin_path: &str,
        preferred_port: u16,
    ) -> Result<String, ApiError> {
        self.ensure_started_with_tuning(
            custom_path_enabled,
            custom_bin_path,
            preferred_port,
            &TorrServerTuning::default(),
        )
        .await
    }

    /// Single-flight lazy starter: serializes concurrent callers behind the async mutex,
    /// verifies `/echo` readiness, auto-applies non-destructive `BTSets` tuning, and fails
    /// immediately with captured stderr on early exit.
    pub async fn ensure_started_with_tuning(
        &self,
        custom_path_enabled: bool,
        custom_bin_path: &str,
        preferred_port: u16,
        tuning: &TorrServerTuning,
    ) -> Result<String, ApiError> {
        let mut inner = self.inner.lock().await;

        // Reuse live managed instance if still running.
        let alive_port = inner.managed.as_mut().and_then(|m| {
            if matches!(m.child.try_wait(), Ok(None)) {
                Some(m.port)
            } else {
                None
            }
        });
        if let Some(port) = alive_port {
            inner.last_active_at = Some(tokio::time::Instant::now());
            return Ok(format!("http://127.0.0.1:{port}"));
        }
        if inner.managed.is_some() {
            push_log_line(&inner.logs, "[manager] Previous TorrServer process exited; respawning.".to_string());
            inner.managed = None;
        }

        let (bin_path, bin_source) = resolve_torrserver_binary(custom_path_enabled, custom_bin_path)
            .ok_or_else(|| {
                inner.state = "missing".to_string();
                let msg = "TorrServer binary not found. Bundle it in the app or install via Homebrew / custom path in Settings.".to_string();
                inner.last_error = Some(msg.clone());
                ApiError::service_unavailable("torrserver_missing", msg)
            })?;

        let port = choose_free_loopback_port(preferred_port)?;
        let data_dir = inner
            .data_dir
            .clone()
            .unwrap_or_else(torrserver_data_dir);
        let _ = std::fs::create_dir_all(&data_dir);

        inner.state = "starting".to_string();
        inner.last_error = None;
        if let Ok(mut buf) = inner.logs.lock() {
            buf.clear();
        }
        push_log_line(
            &inner.logs,
            format!("[manager] Starting {bin_path} ({bin_source}) on 127.0.0.1:{port}"),
        );

        let mut child = Command::new(&bin_path)
            .args([
                "--ip",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--path",
                data_dir.to_str().unwrap_or("/tmp/prismplayer-torrserver"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                let msg = format!("Failed to spawn TorrServer at '{bin_path}': {e}");
                inner.state = "error".to_string();
                inner.last_error = Some(msg.clone());
                ApiError::internal("torrserver_spawn_failed", msg)
            })?;

        let pid = child.id().unwrap_or(0);
        if let Some(stdout) = child.stdout.take() {
            spawn_log_reader(stdout, "stdout", inner.logs.clone());
        }
        if let Some(stderr) = child.stderr.take() {
            spawn_log_reader(stderr, "stderr", inner.logs.clone());
        }

        let probe_client = inner.control_client.clone();
        let echo_url = format!("http://127.0.0.1:{port}/echo");
        let deadline = tokio::time::Instant::now() + TORRSERVER_READY_TIMEOUT;

        loop {
            // Check early exit immediately so callers never wait 8s or hit Connection refused.
            if let Ok(Some(exit_status)) = child.try_wait() {
                // Brief yield to let stderr reader task flush final lines.
                tokio::time::sleep(Duration::from_millis(60)).await;
                let logs = snapshot_logs(&inner.logs);
                let stderr_tail = logs
                    .iter()
                    .filter(|l| l.starts_with("[stderr]"))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" | ");
                let detail = if stderr_tail.is_empty() {
                    format!("TorrServer exited early with status {exit_status}.")
                } else {
                    format!("TorrServer exited early ({exit_status}): {stderr_tail}")
                };
                inner.state = "error".to_string();
                inner.last_error = Some(detail.clone());
                return Err(ApiError::service_unavailable("torrserver_exited", detail));
            }

            if let Ok(resp) = probe_client
                .get(&echo_url)
                .timeout(Duration::from_millis(800))
                .send()
                .await
            {
                if resp.status().is_success() {
                    let base_url = format!("http://127.0.0.1:{port}");
                    inner.state = "running".to_string();
                    inner.last_error = None;
                    inner.last_active_at = Some(tokio::time::Instant::now());
                    inner.managed = Some(ManagedTorrServer {
                        pid,
                        port,
                        bin_path,
                        bin_source,
                        child,
                    });
                    if let Err(err) = apply_torrserver_settings_http(&probe_client, &base_url, tuning).await {
                        push_log_line(
                            &inner.logs,
                            format!("[manager] Warning: failed to auto-tune TorrServer settings: {}", err.message),
                        );
                    } else {
                        push_log_line(
                            &inner.logs,
                            format!(
                                "[manager] Tuned BTSets: {} MB RAM, {}% preload, {} peers, encrypt={}",
                                tuning.cache_size_bytes / (1024 * 1024),
                                tuning.preload_cache,
                                tuning.connections_limit,
                                tuning.force_encrypt
                            ),
                        );
                    }
                    push_log_line(&inner.logs, format!("[manager] Ready on {base_url} (pid {pid})"));
                    return Ok(base_url);
                }
            }

            if tokio::time::Instant::now() >= deadline {
                terminate_child_gracefully(child, pid).await;
                let msg = format!("TorrServer did not become ready on 127.0.0.1:{port} within {}s.", TORRSERVER_READY_TIMEOUT.as_secs());
                inner.state = "error".to_string();
                inner.last_error = Some(msg.clone());
                return Err(ApiError::timeout("torrserver_timeout", msg));
            }

            tokio::time::sleep(TORRSERVER_POLL_INTERVAL).await;
        }
    }

    pub async fn apply_settings_if_running(&self, tuning: &TorrServerTuning) -> Result<bool, ApiError> {
        let (base_opt, client) = {
            let mut inner = self.inner.lock().await;
            let client = inner.control_client.clone();
            let base = if let Some(ref mut m) = inner.managed {
                if matches!(m.child.try_wait(), Ok(None)) {
                    Some(format!("http://127.0.0.1:{}", m.port))
                } else {
                    inner.managed = None;
                    None
                }
            } else {
                None
            };
            (base, client)
        };
        let Some(base) = base_opt else {
            return Ok(false);
        };
        apply_torrserver_settings_http(&client, &base, tuning).await?;
        Ok(true)
    }

    pub async fn restart_with_tuning(
        &self,
        custom_path_enabled: bool,
        custom_bin_path: &str,
        preferred_port: u16,
        tuning: &TorrServerTuning,
    ) -> Result<String, ApiError> {
        self.stop().await;
        self.ensure_started_with_tuning(custom_path_enabled, custom_bin_path, preferred_port, tuning)
            .await
    }

    /// Resolves a playable `/stream?link=...&index=N&play` URL using 1-based TorrServer file IDs,
    /// drops any prior active torrent hash so abandoned swarms stop using RAM/bandwidth, and
    /// selects the largest playable video file when `file_idx` is omitted.
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_url_for_magnet(
        &self,
        http: &HttpClient,
        custom_path_enabled: bool,
        custom_bin_path: &str,
        preferred_port: u16,
        tuning: &TorrServerTuning,
        magnet: &str,
        file_idx: Option<usize>,
    ) -> Result<String, ApiError> {
        let base = self
            .ensure_started_with_tuning(custom_path_enabled, custom_bin_path, preferred_port, tuning)
            .await?;

        let new_hash = extract_info_hash_from_magnet(magnet);
        if let Some(ref nh) = new_hash {
            let mut inner = self.inner.lock().await;
            if inner.active_hash.as_deref() != Some(nh.as_str()) {
                inner.speed_history.clear();
            }
        }
        let prev_hash = {
            let mut inner = self.inner.lock().await;
            let prev = inner.active_hash.clone();
            if let Some(ref nh) = new_hash {
                inner.active_hash = Some(nh.clone());
            }
            prev
        };
        if let Some(ph) = prev_hash {
            if new_hash.as_deref() != Some(ph.as_str()) {
                drop_torrent_http(http.raw(), &base, &ph).await;
            }
        }

        let resolved_index = if let Some(idx_1based) = map_stremio_file_idx(file_idx) {
            idx_1based
        } else {
            self.detect_largest_video_index(http, &base, magnet)
                .await
                .unwrap_or(1)
        };

        let stream_url = format!(
            "{base}/stream?link={}&index={resolved_index}&play",
            encode_param(magnet)
        );
        // Start TorrServer piece fetching before Swift probes/creates the ffmpeg session.
        self.kick_preload(http, &stream_url).await;
        Ok(stream_url)
    }

    /// Starts TorrServer piece fetching for a `/stream` URL immediately. Registers its hash
    /// as the active torrent, drops a different previous torrent first, and reads a small
    /// range in the background so TorrServer keeps the preload reader alive.
    pub async fn kick_preload(&self, http: &HttpClient, stream_url: &str) {
        let Some(preload_url) = build_torrserver_preload_url(stream_url) else {
            return;
        };
        let new_hash = info_hash_from_torrserver_stream_url(stream_url);
        let (drop_target, spawn_preload) = {
            let mut inner = self.inner.lock().await;
            let base = inner.managed.as_ref().map(|m| format!("http://127.0.0.1:{}", m.port));
            let mut drop_target = None;
            let mut spawn_preload = true;
            let recent_preload = inner
                .last_preload_at
                .is_some_and(|t| t.elapsed() < Duration::from_secs(3));
            if let Some(ref nh) = new_hash {
                if inner.active_hash.as_deref() != Some(nh.as_str()) {
                    inner.speed_history.clear();
                    if let Some(ref base_url) = base {
                        if let Some(prev) = inner.active_hash.clone() {
                            drop_target = Some((prev, base_url.clone()));
                        }
                    }
                } else if recent_preload {
                    spawn_preload = false;
                }
                inner.active_hash = Some(nh.clone());
                inner.last_active_at = Some(tokio::time::Instant::now());
            } else if recent_preload {
                spawn_preload = false;
            }
            if spawn_preload {
                inner.last_preload_at = Some(tokio::time::Instant::now());
            }
            (drop_target, spawn_preload)
        };
        if let Some((prev_hash, base)) = drop_target {
            drop_torrent_http(http.raw(), &base, &prev_hash).await;
        }
        if spawn_preload {
            let client = http.raw().clone();
            tokio::spawn(async move {
                drain_preload_stream(&client, &preload_url).await;
            });
        }
    }

    pub async fn drop_active_torrent(&self, http: &HttpClient) {
        let target = {
            let mut inner = self.inner.lock().await;
            let hash = inner.active_hash.take();
            inner.last_preload_at = None;
            let base = inner.managed.as_ref().map(|m| format!("http://127.0.0.1:{}", m.port));
            hash.zip(base)
        };
        if let Some((hash, base)) = target {
            drop_torrent_http(http.raw(), &base, &hash).await;
        }
    }

    pub async fn p2p_stats(
        &self,
        http: &HttpClient,
        requested_hash: Option<&str>,
        is_buffering: bool,
    ) -> P2PStatsResponse {
        let (base, hash) = {
            let inner = self.inner.lock().await;
            let Some(m) = inner.managed.as_ref() else {
                return P2PStatsResponse::inactive();
            };
            let base = format!("http://127.0.0.1:{}", m.port);
            let Some(hash) = requested_hash
                .filter(|h| !h.trim().is_empty())
                .map(|h| h.trim().to_ascii_lowercase())
                .or_else(|| inner.active_hash.clone())
            else {
                return P2PStatsResponse::inactive();
            };
            (base, hash)
        };

        // Primary: POST /torrents {"action":"get","hash":"..."}
        let mut raw_opt: Option<TorrentStatusRaw> = None;
        if let Ok(resp) = http
            .raw()
            .post(format!("{base}/torrents"))
            .json(&serde_json::json!({ "action": "get", "hash": hash }))
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            if resp.status().is_success() {
                raw_opt = resp.json::<TorrentStatusRaw>().await.ok();
            }
        }
        // Fallback: GET /stream?link=<hash>&stat
        if raw_opt.is_none() {
            if let Ok(resp) = http
                .raw()
                .get(format!("{base}/stream?link={}&stat", encode_param(&hash)))
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                if resp.status().is_success() {
                    raw_opt = resp.json::<TorrentStatusRaw>().await.ok();
                }
            }
        }

        let Some(raw) = raw_opt else {
            return P2PStatsResponse::inactive();
        };
        let preload_percent = compute_preload_percent(raw.preloaded_bytes, raw.preload_size);
        let smoothed_bps = {
            let mut inner = self.inner.lock().await;
            smooth_speed_3sample(&mut inner.speed_history, raw.download_speed)
        };
        let health = compute_p2p_health(smoothed_bps, preload_percent, is_buffering);

        P2PStatsResponse {
            active: true,
            hash: Some(hash),
            raw_download_speed_bps: Some(raw.download_speed),
            download_speed_bps: Some(smoothed_bps),
            upload_speed_bps: Some(raw.upload_speed),
            speed_formatted: Some(format_speed_bps(smoothed_bps)),
            connected_seeders: Some(raw.connected_seeders),
            active_peers: Some(raw.active_peers),
            total_peers: Some(raw.total_peers),
            pending_peers: Some(raw.pending_peers),
            preloaded_bytes: Some(raw.preloaded_bytes),
            preload_size: Some(raw.preload_size),
            preload_percent: Some(preload_percent),
            torrent_size: Some(raw.torrent_size),
            state_string: Some(raw.stat_string),
            health: Some(health.to_string()),
        }
    }

    pub async fn stats(&self, http: &HttpClient, requested_hash: Option<&str>) -> Option<TorrServerStats> {
        let p = self.p2p_stats(http, requested_hash, false).await;
        if !p.active {
            return None;
        }
        Some(TorrServerStats {
            hash: p.hash?,
            download_speed_bps: p.download_speed_bps.unwrap_or(0.0),
            active_peers: p.active_peers.unwrap_or(0),
            total_peers: p.total_peers.unwrap_or(0),
            preload_percent: p.preload_percent.unwrap_or(100.0),
            preloaded_bytes: p.preloaded_bytes.unwrap_or(0),
            preload_size: p.preload_size.unwrap_or(0),
            torrent_size: p.torrent_size.unwrap_or(0),
            state_string: p.state_string.unwrap_or_default(),
        })
    }

    async fn detect_largest_video_index(&self, http: &HttpClient, base: &str, magnet: &str) -> Option<usize> {
        let client = http.raw();
        let resp = client
            .post(format!("{base}/torrents"))
            .json(&serde_json::json!({
                "action": "add",
                "link": magnet,
                "save_to_db": false
            }))
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let body: serde_json::Value = resp.json().await.ok()?;
        if let Some(stats) = body.get("file_stats").and_then(|v| v.as_array()) {
            if let Some(best) = pick_largest_video_file_index(stats) {
                return Some(best);
            }
        }
        // Fallback: if add didn't populate file_stats immediately, try action: "get" with hash.
        if let Some(hash) = body.get("hash").and_then(|v| v.as_str()) {
            let get_resp = client
                .post(format!("{base}/torrents"))
                .json(&serde_json::json!({ "action": "get", "hash": hash }))
                .timeout(Duration::from_secs(4))
                .send()
                .await
                .ok()?;
            let info: serde_json::Value = get_resp.json().await.ok()?;
            if let Some(stats) = info.get("file_stats").and_then(|v| v.as_array()) {
                return pick_largest_video_file_index(stats);
            }
        }
        None
    }

    pub async fn sync_active_p2p_sessions(&self, count: usize) {
        let mut inner = self.inner.lock().await;
        inner.active_p2p_sessions = count;
        if count > 0 || inner.last_active_at.is_none() {
            inner.last_active_at = Some(tokio::time::Instant::now());
        }
    }

    pub async fn touch_activity(&self) {
        let mut inner = self.inner.lock().await;
        inner.last_active_at = Some(tokio::time::Instant::now());
    }

    /// Checks whether our managed `TorrServer` has been idle with zero active P2P sessions
    /// for at least `idle_timeout` and gracefully puts it to sleep (`SIGTERM` -> 2s -> `SIGKILL`).
    /// Never touches an external user-managed instance we did not spawn.
    pub async fn sleep_if_idle(&self, idle_timeout: Duration) -> bool {
        if idle_timeout.is_zero() {
            return false;
        }
        let should_sleep = {
            let mut inner = self.inner.lock().await;
            if let Some(ref mut m) = inner.managed {
                if !matches!(m.child.try_wait(), Ok(None)) {
                    inner.managed = None;
                    return false;
                }
                if inner.active_p2p_sessions > 0 {
                    return false;
                }
                inner
                    .last_active_at
                    .is_some_and(|t| t.elapsed() >= idle_timeout)
            } else {
                return false;
            }
        };
        if !should_sleep {
            return false;
        }

        let (taken, prev_hash, client) = {
            let mut inner = self.inner.lock().await;
            // Re-check under lock to avoid racing with a fresh session start.
            if inner.active_p2p_sessions > 0 {
                return false;
            }
            if !inner
                .last_active_at
                .is_some_and(|t| t.elapsed() >= idle_timeout)
            {
                return false;
            }
            inner.state = "sleeping".to_string();
            push_log_line(
                &inner.logs,
                format!(
                    "[manager] Idle for {}s with zero active P2P sessions; putting TorrServer to sleep.",
                    idle_timeout.as_secs()
                ),
            );
            (
                inner.managed.take(),
                inner.active_hash.take(),
                inner.control_client.clone(),
            )
        };
        if let Some(m) = taken {
            if let Some(hash) = prev_hash {
                let base = format!("http://127.0.0.1:{}", m.port);
                drop_torrent_http(&client, &base, &hash).await;
            }
            terminate_child_gracefully(m.child, m.pid).await;
            return true;
        }
        false
    }

    pub async fn stop(&self) {
        let (taken, prev_hash, client) = {
            let mut inner = self.inner.lock().await;
            inner.state = "ready".to_string();
            (
                inner.managed.take(),
                inner.active_hash.take(),
                inner.control_client.clone(),
            )
        };
        if let Some(m) = taken {
            if let Some(hash) = prev_hash {
                let base = format!("http://127.0.0.1:{}", m.port);
                drop_torrent_http(&client, &base, &hash).await;
            }
            terminate_child_gracefully(m.child, m.pid).await;
        }
    }
}

async fn apply_torrserver_settings_http(
    client: &reqwest::Client,
    base_url: &str,
    tuning: &TorrServerTuning,
) -> Result<(), ApiError> {
    let url = format!("{base_url}/settings");
    let get_resp = client
        .post(&url)
        .json(&serde_json::json!({ "action": "get" }))
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| ApiError::bad_gateway("torrserver_settings_get_failed", format!("{e}")))?;
    if !get_resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "torrserver_settings_get_http",
            format!("GET settings returned HTTP {}", get_resp.status()),
        ));
    }
    let existing: serde_json::Value = get_resp.json().await.unwrap_or_else(|_| serde_json::json!({}));
    let merged = merge_torrserver_settings(&existing, tuning);

    let set_resp = client
        .post(&url)
        .json(&serde_json::json!({ "action": "set", "sets": merged }))
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| ApiError::bad_gateway("torrserver_settings_set_failed", format!("{e}")))?;
    if !set_resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "torrserver_settings_set_http",
            format!("SET settings returned HTTP {}", set_resp.status()),
        ));
    }
    Ok(())
}

async fn drop_torrent_http(client: &reqwest::Client, base_url: &str, hash: &str) {
    let _ = client
        .post(format!("{base_url}/torrents"))
        .json(&serde_json::json!({ "action": "drop", "hash": hash }))
        .timeout(Duration::from_millis(800))
        .send()
        .await;
}

const FALLBACK_TRACKERS: &[&str] = &[
    "udp://tracker.opentrackr.org:1337/announce",
    "udp://open.stealth.si:80/announce",
    "udp://tracker.torrent.eu.org:451/announce",
    "udp://open.tracker.cl:1337/announce",
    "udp://explodie.org:6969/announce",
    "udp://exodus.desync.com:6969/announce",
    "http://tracker.openbittorrent.com:80/announce",
    "udp://tracker.tamersunion.org:443/announce",
    "udp://tracker.dler.org:6969/announce",
    "udp://opentracker.io:6969/announce",
    "https://tracker.gbitt.info:443/announce",
    "udp://tracker1.bt.moack.co.kr:80/announce",
];

/// Adds fallback public trackers to a magnet that already arrived as a magnet URI but has
/// fewer than three trackers, without duplicating existing `tr` entries.
pub fn enrich_magnet_with_fallback_trackers(magnet: &str) -> String {
    let trimmed = magnet.trim();
    let existing = url::Url::parse(trimmed)
        .ok()
        .map(|u| {
            u.query_pairs()
                .filter(|(k, _)| k == "tr")
                .map(|(_, v)| v.to_ascii_lowercase())
                .collect::<std::collections::HashSet<_>>()
        })
        .unwrap_or_default();
    if existing.len() >= 3 {
        return trimmed.to_string();
    }
    let mut out = trimmed.to_string();
    let separator = if out.contains('?') { '&' } else { '?' };
    for tracker in FALLBACK_TRACKERS {
        if existing.contains(&tracker.to_ascii_lowercase()) {
            continue;
        }
        if out.contains(&format!("tr={}", encode_param(tracker))) {
            continue;
        }
        out.push(separator);
        out.push_str("tr=");
        out.push_str(&encode_param(tracker));
    }
    out
}

pub(crate) fn build_torrserver_preload_url(stream_url: &str) -> Option<String> {
    if !is_torrserver_stream_url(stream_url) {
        return None;
    }
    let parsed = url::Url::parse(stream_url).ok()?;
    let link = parsed
        .query_pairs()
        .find(|(k, _)| k == "link")
        .map(|(_, v)| v.into_owned())?;
    let index = parsed
        .query_pairs()
        .find(|(k, v)| k == "index" && !v.is_empty())
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| "1".to_string());
    let base = stream_url.split('?').next()?;
    Some(format!(
        "{base}?link={}&index={}&preload",
        encode_param(&link),
        encode_param(&index)
    ))
}

fn info_hash_from_torrserver_stream_url(stream_url: &str) -> Option<String> {
    let parsed = url::Url::parse(stream_url).ok()?;
    let link = parsed
        .query_pairs()
        .find(|(k, _)| k == "link")
        .map(|(_, v)| v.into_owned())?;
    if let Some(hash) = extract_info_hash_from_magnet(&link) {
        return Some(hash);
    }
    let trimmed = link.trim().to_ascii_lowercase();
    if (trimmed.len() == 40 && trimmed.chars().all(|c| c.is_ascii_hexdigit()))
        || (trimmed.len() == 32 && trimmed.chars().all(|c| c.is_ascii_alphanumeric()))
    {
        return Some(trimmed);
    }
    None
}

async fn drain_preload_stream(client: &reqwest::Client, preload_url: &str) {
    let Ok(mut resp) = client
        .get(preload_url)
        .header(reqwest::header::RANGE, "bytes=0-262143")
        .timeout(Duration::from_secs(20))
        .send()
        .await
    else {
        return;
    };
    if !resp.status().is_success() {
        return;
    }
    // Keep reading briefly so TorrServer does not cancel the preload reader on disconnect.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), resp.chunk()).await {
            Ok(Ok(Some(_))) => continue,
            _ => break,
        }
    }
}

/// Builds an enriched magnet URI preserving Stremio `sources` tracker entries and appending
/// a deduplicated list of reliable public UDP/HTTP fallback trackers.
pub fn build_magnet_from_hash_with_sources(
    info_hash: &str,
    name: &str,
    sources: &[String],
) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut trackers: Vec<String> = Vec::new();

    for src in sources {
        let trimmed = src.trim();
        let tr = trimmed
            .strip_prefix("tracker:")
            .or_else(|| {
                if trimmed.starts_with("udp://")
                    || trimmed.starts_with("http://")
                    || trimmed.starts_with("https://")
                {
                    Some(trimmed)
                } else {
                    None
                }
            })
            .map(str::trim)
            .filter(|t| !t.is_empty());
        if let Some(t) = tr {
            if seen.insert(t.to_ascii_lowercase()) {
                trackers.push(t.to_string());
            }
        }
    }
    for fb in FALLBACK_TRACKERS {
        if seen.insert(fb.to_ascii_lowercase()) {
            trackers.push((*fb).to_string());
        }
    }

    let mut magnet = format!("magnet:?xt=urn:btih:{}&dn={}", info_hash.trim(), encode_param(name));
    for tr in trackers {
        magnet.push_str("&tr=");
        magnet.push_str(&encode_param(&tr));
    }
    magnet
}

#[allow(dead_code)]
pub fn build_magnet_from_hash(info_hash: &str, name: &str) -> String {
    build_magnet_from_hash_with_sources(info_hash, name, &[])
}

fn encode_param(input: &str) -> String {
    input
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}
