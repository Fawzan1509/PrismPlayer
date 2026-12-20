use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::http_client::HttpClient;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IptvChannel {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
}

pub async fn fetch_and_parse_m3u(
    http: &HttpClient,
    playlist_url: &str,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<Vec<IptvChannel>, ApiError> {
    let text = if playlist_url.starts_with('/') || playlist_url.starts_with("file://") {
        let path = playlist_url.strip_prefix("file://").unwrap_or(playlist_url);
        tokio::fs::read_to_string(path).await.map_err(|e| {
            ApiError::bad_request("m3u_read_failed", format!("Could not read M3U file: {e}"))
        })?
    } else {
        let resp = http
            .get_with_doh(
                playlist_url,
                &HashMap::new(),
                doh_enabled,
                doh_url,
                Duration::from_secs(15),
            )
            .await?;
        if !resp.status().is_success() {
            return Err(ApiError::bad_gateway(
                "m3u_http_error",
                format!("M3U playlist returned HTTP {}", resp.status()),
            ));
        }
        resp.text().await.map_err(|e| {
            ApiError::bad_gateway("m3u_body_error", format!("Failed reading M3U: {e}"))
        })?
    };

    Ok(parse_m3u_text(&text))
}

pub fn parse_m3u_text(content: &str) -> Vec<IptvChannel> {
    let mut channels = Vec::new();
    let mut pending_name: Option<String> = None;
    let mut pending_group = "General".to_string();
    let mut pending_logo: Option<String> = None;
    let mut pending_headers: HashMap<String, String> = HashMap::new();
    let mut counter = 1usize;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            pending_logo = extract_attr(rest, "tvg-logo");
            pending_group = extract_attr(rest, "group-title")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "General".to_string());
            let name = rest
                .rsplit_once(',')
                .map(|(_, n)| n.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Channel {counter}"));
            pending_name = Some(name);
            continue;
        }
        if let Some(vlc_opt) = line.strip_prefix("#EXTVLCOPT:") {
            if let Some(ua) = vlc_opt.strip_prefix("http-user-agent=") {
                pending_headers.insert("User-Agent".to_string(), ua.trim().to_string());
            } else if let Some(ref_val) = vlc_opt.strip_prefix("http-referrer=") {
                pending_headers.insert("Referer".to_string(), ref_val.trim().to_string());
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }

        if line.starts_with("http://") || line.starts_with("https://") {
            let name = pending_name
                .take()
                .unwrap_or_else(|| format!("Channel {counter}"));
            channels.push(IptvChannel {
                id: format!("ch_{counter}"),
                name,
                url: line.to_string(),
                group: std::mem::replace(&mut pending_group, "General".to_string()),
                logo: pending_logo.take(),
                headers: std::mem::take(&mut pending_headers),
            });
            counter += 1;
        }
    }

    channels
}

fn extract_attr(line: &str, key: &str) -> Option<String> {
    let needle = format!("{key}=\"");
    let start = line.find(&needle)? + needle.len();
    let end = line[start..].find('"')? + start;
    let val = line[start..end].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}
