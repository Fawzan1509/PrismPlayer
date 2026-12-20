use std::collections::HashMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::http_client::HttpClient;
use crate::provider::{parse_languages, parse_size_gb, parse_stream_tags, BoxFuture, StreamCandidate, StreamProvider, StreamQuery};
use crate::store::StremioAddon;

const CINEMETA_BASE: &str = "https://v3-cinemeta.strem.io";

#[derive(Debug, Deserialize)]
struct ManifestJson {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    resources: Vec<serde_json::Value>,
    #[serde(default)]
    types: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct StremioStreamResponse {
    #[serde(default)]
    streams: Vec<StremioRawStream>,
}

#[derive(Debug, Deserialize)]
struct StremioRawStream {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(rename = "infoHash", default)]
    info_hash: Option<String>,
    #[serde(rename = "fileIdx", default)]
    file_idx: Option<usize>,
    #[serde(default)]
    sources: Vec<String>,
    #[serde(rename = "behaviorHints", default)]
    behavior_hints: Option<StremioBehaviorHints>,
}

#[derive(Debug, Deserialize)]
struct StremioBehaviorHints {
    #[serde(rename = "proxyHeaders", default)]
    proxy_headers: Option<StremioProxyHeaders>,
}

#[derive(Debug, Deserialize)]
struct StremioProxyHeaders {
    #[serde(default)]
    request: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AddonSubtitle {
    pub id: String,
    pub addon_name: String,
    pub lang: String,
    pub url: String,
    #[serde(default)]
    pub format: String,
}

#[derive(Debug, Deserialize)]
struct StremioSubResponse {
    #[serde(default)]
    subtitles: Vec<StremioRawSub>,
}

#[derive(Debug, Deserialize)]
struct StremioRawSub {
    #[serde(default)]
    id: String,
    #[serde(default)]
    lang: String,
    url: String,
}

// Catalog / Metadata response types sent to the SwiftUI frontend.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogItem {
    pub id: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EpisodeInfo {
    pub id: String,
    pub title: String,
    pub season: u32,
    pub episode: u32,
    #[serde(default)]
    pub overview: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub released: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaDetails {
    pub id: String,
    #[serde(rename = "type")]
    pub media_type: String,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub rating: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub cast: Vec<String>,
    #[serde(default)]
    pub director: Vec<String>,
    #[serde(default)]
    pub tmdb_id: Option<u64>,
    #[serde(default)]
    pub episodes: Vec<EpisodeInfo>,
}

pub async fn fetch_addon_manifest(
    http: &HttpClient,
    manifest_url: &str,
    doh_enabled: bool,
    doh_url: &str,
    order: i32,
) -> Result<StremioAddon, ApiError> {
    let trimmed = manifest_url.trim();
    let scheme_fixed = if let Some(rest) = trimmed.strip_prefix("stremio://") {
        format!("https://{rest}")
    } else {
        trimmed.to_string()
    };
    let normalized = if scheme_fixed.ends_with("/manifest.json") {
        scheme_fixed
    } else if scheme_fixed.ends_with('/') {
        format!("{scheme_fixed}manifest.json")
    } else {
        format!("{scheme_fixed}/manifest.json")
    };
    let base_url = normalized
        .strip_suffix("/manifest.json")
        .unwrap_or(&normalized)
        .to_string();

    let resp = http
        .get_with_doh(&normalized, &HashMap::new(), doh_enabled, doh_url, Duration::from_secs(12))
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "addon_manifest_http_error",
            format!("Addon manifest returned HTTP {}", resp.status()),
        ));
    }
    let manifest: ManifestJson = resp.json().await.map_err(|err| {
        ApiError::unprocessable("invalid_addon_manifest", format!("Invalid manifest.json: {err}"))
    })?;

    let resources: Vec<String> = manifest
        .resources
        .into_iter()
        .filter_map(|v| {
            if let Some(s) = v.as_str() {
                Some(s.to_string())
            } else {
                v.get("name").and_then(|n| n.as_str()).map(|s| s.to_string())
            }
        })
        .collect();

    let id = if manifest.id.trim().is_empty() {
        crate::store::make_id("addon")
    } else {
        manifest.id.trim().to_string()
    };

    Ok(StremioAddon {
        id,
        manifest_url: normalized,
        base_url,
        name: manifest.name,
        description: manifest.description,
        version: manifest.version,
        resources,
        types: manifest.types,
        enabled: true,
        order,
    })
}

pub struct StremioAddonProvider {
    pub addon: StremioAddon,
    pub http: HttpClient,
    pub doh_enabled: bool,
    pub doh_url: String,
    pub order: i32,
}

impl StreamProvider for StremioAddonProvider {
    fn id(&self) -> &str {
        &self.addon.id
    }

    fn name(&self) -> &str {
        &self.addon.name
    }

    fn kind(&self) -> &str {
        "stremio_addon"
    }

    fn resolve_streams<'a>(
        &'a self,
        query: &'a StreamQuery,
    ) -> BoxFuture<'a, Result<Vec<StreamCandidate>, ApiError>> {
        Box::pin(async move {
            let supports_stream = self.addon.resources.is_empty()
                || self.addon.resources.iter().any(|r| r == "stream");
            let supports_type = self.addon.types.is_empty()
                || self.addon.types.iter().any(|t| t == &query.media_type);
            if !supports_stream || !supports_type {
                return Ok(Vec::new());
            }

            let endpoint = format!(
                "{}/stream/{}/{}.json",
                self.addon.base_url, query.media_type, query.stremio_id
            );
            let resp = self
                .http
                .get_with_doh(
                    &endpoint,
                    &HashMap::new(),
                    self.doh_enabled,
                    &self.doh_url,
                    Duration::from_secs(12),
                )
                .await?;
            if !resp.status().is_success() {
                return Err(ApiError::bad_gateway(
                    "addon_stream_error",
                    format!("Addon '{}' returned HTTP {}", self.addon.name, resp.status()),
                ));
            }
            let payload: StremioStreamResponse = resp.json().await.map_err(|err| {
                ApiError::bad_gateway(
                    "addon_parse_error",
                    format!("Invalid stream JSON from '{}': {err}", self.addon.name),
                )
            })?;

            let mut out = Vec::with_capacity(payload.streams.len());
            for s in payload.streams {
                let name = s.name.unwrap_or_default();
                let title = s.title.or(s.description).unwrap_or_else(|| name.clone());
                let combined = format!("{name} {title}");
                let (quality, res_rank, hdr_tag, hdr_rank, audio_tag, audio_rank, size_text) =
                    parse_stream_tags(&combined);
                let size_gb = parse_size_gb(size_text.as_deref());
                let languages = parse_languages(&combined);
                let headers = s
                    .behavior_hints
                    .and_then(|h| h.proxy_headers)
                    .map(|p| p.request)
                    .unwrap_or_default();
                let is_hls = s
                    .url
                    .as_deref()
                    .map(|u| u.to_ascii_lowercase().contains(".m3u8"))
                    .unwrap_or(false);

                let size_bytes = size_gb.map(|g| (g * 1_073_741_824.0) as u64);
                out.push(StreamCandidate {
                    provider_id: format!("addon:{}", self.addon.id),
                    provider_name: self.addon.name.clone(),
                    provider_kind: "stremio".to_string(),
                    title,
                    name,
                    url: s.url,
                    info_hash: s.info_hash,
                    file_idx: s.file_idx,
                    seeders: crate::provider::parse_seeders(&combined),
                    sources: s.sources,
                    headers,
                    subtitles: Vec::new(),
                    quality,
                    hdr_tag,
                    audio_tag,
                    size_text,
                    size_gb,
                    size_bytes,
                    languages,
                    is_hls,
                    resolution_rank: res_rank,
                    hdr_rank,
                    audio_rank,
                    provider_order: self.order,
                });
            }
            Ok(out)
        })
    }
}

pub async fn fetch_addon_subtitles(
    http: &HttpClient,
    addons: &[StremioAddon],
    media_type: &str,
    stremio_id: &str,
    doh_enabled: bool,
    doh_url: &str,
) -> Vec<AddonSubtitle> {
    let mut handles = Vec::new();
    for addon in addons.iter().filter(|a| a.enabled) {
        let supports_sub = addon.resources.iter().any(|r| r == "subtitles");
        if !supports_sub {
            continue;
        }
        let endpoint = format!("{}/subtitles/{}/{}.json", addon.base_url, media_type, stremio_id);
        let http = http.clone();
        let addon_name = addon.name.clone();
        let doh_url = doh_url.to_string();
        handles.push(tokio::spawn(async move {
            let resp = http
                .get_with_doh(&endpoint, &HashMap::new(), doh_enabled, &doh_url, Duration::from_secs(10))
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let parsed: StremioSubResponse = resp.json().await.ok()?;
            let items: Vec<AddonSubtitle> = parsed
                .subtitles
                .into_iter()
                .map(|sub| {
                    let lc = sub.url.to_ascii_lowercase();
                    let format = if lc.contains(".vtt") {
                        "vtt"
                    } else if lc.contains(".ass") || lc.contains(".ssa") {
                        "ass"
                    } else {
                        "srt"
                    };
                    AddonSubtitle {
                        id: if sub.id.is_empty() {
                            crate::store::make_id("sub")
                        } else {
                            sub.id
                        },
                        addon_name: addon_name.clone(),
                        lang: sub.lang,
                        url: sub.url,
                        format: format.to_string(),
                    }
                })
                .collect();
            Some(items)
        }));
    }

    let mut out = Vec::new();
    for h in handles {
        if let Ok(Some(mut list)) = h.await {
            out.append(&mut list);
        }
    }
    out
}

pub async fn fetch_cinemeta_catalog(
    http: &HttpClient,
    media_type: &str,
    catalog: &str,
    search: Option<&str>,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<Vec<CatalogItem>, ApiError> {
    let url = match search {
        Some(q) if !q.trim().is_empty() => {
            let encoded = encode_path_segment(q.trim());
            format!("{CINEMETA_BASE}/catalog/{media_type}/top/search={encoded}.json")
        }
        _ => format!("{CINEMETA_BASE}/catalog/{media_type}/{catalog}.json"),
    };

    let resp = http
        .get_with_doh(&url, &HashMap::new(), doh_enabled, doh_url, Duration::from_secs(12))
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "catalog_http_error",
            format!("Cinemeta catalog returned HTTP {}", resp.status()),
        ));
    }

    let json: serde_json::Value = resp.json().await.map_err(|err| {
        ApiError::bad_gateway("catalog_parse_error", format!("Invalid catalog JSON: {err}"))
    })?;

    let metas = json
        .get("metas")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let items = metas
        .into_iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_string();
            let name = m.get("name")?.as_str()?.to_string();
            let mtype = m
                .get("type")
                .and_then(|v| v.as_str())
                .unwrap_or(media_type)
                .to_string();
            let year = m
                .get("releaseInfo")
                .and_then(|v| v.as_str())
                .or_else(|| m.get("year").and_then(|v| v.as_str()))
                .map(|s| s.to_string());
            let genres: Vec<String> = m
                .get("genres")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            Some(CatalogItem {
                id,
                media_type: mtype,
                name,
                poster: m.get("poster").and_then(|v| v.as_str()).map(String::from),
                background: m.get("background").and_then(|v| v.as_str()).map(String::from),
                year,
                rating: m.get("imdbRating").and_then(|v| v.as_str()).map(String::from),
                description: m.get("description").and_then(|v| v.as_str()).map(String::from),
                genres,
            })
        })
        .collect();
    Ok(items)
}

pub async fn fetch_cinemeta_meta(
    http: &HttpClient,
    media_type: &str,
    imdb_id: &str,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<MediaDetails, ApiError> {
    fetch_cinemeta_meta_from_base(http, CINEMETA_BASE, media_type, imdb_id, doh_enabled, doh_url).await
}

pub async fn fetch_cinemeta_meta_from_base(
    http: &HttpClient,
    base_url: &str,
    media_type: &str,
    imdb_id: &str,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<MediaDetails, ApiError> {
    let base = base_url.trim_end_matches('/');
    let mtype = if media_type == "tv" { "series" } else { media_type };
    let url = format!("{base}/meta/{mtype}/{imdb_id}.json");
    let resp = http
        .get_with_doh(&url, &HashMap::new(), doh_enabled, doh_url, Duration::from_secs(12))
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "meta_http_error",
            format!("Cinemeta metadata returned HTTP {}", resp.status()),
        ));
    }
    let json: serde_json::Value = resp.json().await.map_err(|err| {
        ApiError::bad_gateway("meta_parse_error", format!("Invalid meta JSON: {err}"))
    })?;
    let meta = json
        .get("meta")
        .ok_or_else(|| ApiError::not_found("meta_not_found", "Title metadata not found."))?;

    let str_list = |key: &str| -> Vec<String> {
        meta.get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut episodes: Vec<EpisodeInfo> = meta
        .get("videos")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|ep| {
                    let season = ep.get("season").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    let episode = ep
                        .get("episode")
                        .or_else(|| ep.get("number"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32;
                    if season == 0 && episode == 0 {
                        return None;
                    }
                    let id = ep
                        .get("id")
                        .and_then(|v| v.as_str())
                        .map(String::from)
                        .unwrap_or_else(|| format!("{imdb_id}:{season}:{episode}"));
                    let title = ep
                        .get("title")
                        .or_else(|| ep.get("name"))
                        .and_then(|v| v.as_str())
                        .map(String::from)
                        .unwrap_or_else(|| format!("Episode {episode}"));
                    Some(EpisodeInfo {
                        id,
                        title,
                        season,
                        episode,
                        overview: ep.get("overview").and_then(|v| v.as_str()).map(String::from),
                        thumbnail: ep.get("thumbnail").and_then(|v| v.as_str()).map(String::from),
                        released: ep.get("released").and_then(|v| v.as_str()).map(String::from),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    episodes.sort_by_key(|e| (e.season, e.episode));

    Ok(MediaDetails {
        id: meta
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or(imdb_id)
            .to_string(),
        media_type: meta
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or(media_type)
            .to_string(),
        name: meta
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or(imdb_id)
            .to_string(),
        poster: meta.get("poster").and_then(|v| v.as_str()).map(String::from),
        background: meta.get("background").and_then(|v| v.as_str()).map(String::from),
        year: meta
            .get("releaseInfo")
            .and_then(|v| v.as_str())
            .or_else(|| meta.get("year").and_then(|v| v.as_str()))
            .map(String::from),
        runtime: meta.get("runtime").and_then(|v| v.as_str()).map(String::from),
        rating: meta.get("imdbRating").and_then(|v| v.as_str()).map(String::from),
        description: meta.get("description").and_then(|v| v.as_str()).map(String::from),
        genres: str_list("genres"),
        cast: str_list("cast"),
        director: str_list("director"),
        tmdb_id: meta
            .get("moviedb_id")
            .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))),
        episodes,
    })
}

fn encode_path_segment(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}
