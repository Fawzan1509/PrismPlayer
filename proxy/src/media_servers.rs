use std::time::Duration;

use crate::error::ApiError;
use crate::http_client::HttpClient;

/// Clean optional connector trait for personal media servers (Jellyfin / Emby / Plex).
#[allow(dead_code)]
pub trait MediaServerConnector: Send + Sync {
    fn name(&self) -> &str;
    fn direct_stream_url(&self, item_id: &str) -> String;
}

pub struct JellyfinConnector {
    pub server_url: String,
    pub api_token: String,
}

impl MediaServerConnector for JellyfinConnector {
    fn name(&self) -> &str { "Jellyfin" }
    fn direct_stream_url(&self, item_id: &str) -> String {
        let base = self.server_url.trim().trim_end_matches('/');
        format!("{base}/Videos/{item_id}/stream?static=true&api_key={}", self.api_token.trim())
    }
}

pub struct EmbyConnector {
    pub server_url: String,
    pub api_token: String,
}

impl MediaServerConnector for EmbyConnector {
    fn name(&self) -> &str { "Emby" }
    fn direct_stream_url(&self, item_id: &str) -> String {
        let base = self.server_url.trim().trim_end_matches('/');
        format!("{base}/emby/Videos/{item_id}/stream?static=true&api_key={}", self.api_token.trim())
    }
}

pub struct PlexConnector {
    pub server_url: String,
    pub api_token: String,
}

impl MediaServerConnector for PlexConnector {
    fn name(&self) -> &str { "Plex" }
    fn direct_stream_url(&self, part_key: &str) -> String {
        let base = self.server_url.trim().trim_end_matches('/');
        let sep = if part_key.starts_with('/') { "" } else { "/" };
        format!("{base}{sep}{part_key}?X-Plex-Token={}", self.api_token.trim())
    }
}

pub async fn test_media_server(
    http: &HttpClient,
    kind: &str,
    server_url: &str,
    token: &str,
) -> Result<String, ApiError> {
    let base = server_url.trim().trim_end_matches('/');
    if base.is_empty() || token.trim().is_empty() {
        return Err(ApiError::bad_request(
            "missing_server_credentials",
            "Enter both server URL and API token.",
        ));
    }

    let (endpoint, hdr_name, hdr_val) = match kind {
        "jellyfin" | "media_server:jellyfin" => (
            format!("{base}/System/Info/Public"),
            "X-Emby-Token",
            token.trim().to_string(),
        ),
        "emby" | "media_server:emby" => (
            format!("{base}/emby/System/Info/Public"),
            "X-Emby-Token",
            token.trim().to_string(),
        ),
        "plex" | "media_server:plex" => (
            format!("{base}/identity"),
            "X-Plex-Token",
            token.trim().to_string(),
        ),
        _ => return Err(ApiError::bad_request("unknown_media_server", "Unknown media server type.")),
    };

    let resp = http
        .raw()
        .get(&endpoint)
        .header(hdr_name, hdr_val)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| ApiError::bad_gateway("media_server_unreachable", format!("{e}")))?;

    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "media_server_http_error",
            format!("Server returned HTTP {}", resp.status()),
        ));
    }
    Ok(format!("Connected to {base}"))
}
