use std::collections::HashMap;
use std::time::Duration;

use crate::error::ApiError;
use crate::http_client::HttpClient;
use crate::stremio::{CatalogItem, EpisodeInfo, MediaDetails};

const TMDB_BASE: &str = "https://api.themoviedb.org/3";
const TMDB_POSTER_BASE: &str = "https://image.tmdb.org/t/p/w500";
const TMDB_BACKDROP_BASE: &str = "https://image.tmdb.org/t/p/w1280";

/// Fetches trending, popular, anime, or search catalogs from TMDB v3 API.
/// Items use `tmdb:<id>` IDs so `fetch_tmdb_meta` can resolve their IMDb ID and episodes on demand.
pub async fn fetch_tmdb_catalog(
    http: &HttpClient,
    api_key: &str,
    media_type: &str,
    _catalog: &str,
    search: Option<&str>,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<Vec<CatalogItem>, ApiError> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(ApiError::bad_request(
            "tmdb_key_missing",
            "TMDB API key is not configured.",
        ));
    }

    let is_anime = media_type == "anime";
    let tmdb_type = if media_type == "movie" { "movie" } else { "tv" };
    let out_type = if media_type == "movie" { "movie" } else { "series" };

    let mut url = if let Some(q) = search.filter(|s| !s.trim().is_empty()) {
        let mut u = url::Url::parse(&format!("{TMDB_BASE}/search/{tmdb_type}")).unwrap();
        u.query_pairs_mut()
            .append_pair("api_key", key)
            .append_pair("query", q.trim())
            .append_pair("include_adult", "false");
        u
    } else if is_anime {
        let mut u = url::Url::parse(&format!("{TMDB_BASE}/discover/tv")).unwrap();
        u.query_pairs_mut()
            .append_pair("api_key", key)
            .append_pair("with_genres", "16")
            .append_pair("with_original_language", "ja")
            .append_pair("sort_by", "popularity.desc");
        u
    } else {
        let mut u = url::Url::parse(&format!("{TMDB_BASE}/trending/{tmdb_type}/week")).unwrap();
        u.query_pairs_mut().append_pair("api_key", key);
        u
    };

    url.query_pairs_mut().append_pair("language", "en-US");

    let resp = http
        .get_with_doh(
            url.as_str(),
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(12),
        )
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "tmdb_http_error",
            format!("TMDB catalog returned HTTP {}", resp.status()),
        ));
    }
    let json: serde_json::Value = resp.json().await.map_err(|e| {
        ApiError::bad_gateway("tmdb_parse_error", format!("Invalid TMDB catalog JSON: {e}"))
    })?;

    Ok(parse_tmdb_catalog_items(&json, out_type))
}

pub fn parse_tmdb_catalog_items(json: &serde_json::Value, out_type: &str) -> Vec<CatalogItem> {
    let results = json
        .get("results")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    results
        .into_iter()
        .filter_map(|item| {
            let tmdb_id = item.get("id")?.as_u64()?;
            let name = item
                .get("title")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())?
                .to_string();
            let poster = item
                .get("poster_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|p| format!("{TMDB_POSTER_BASE}{p}"));
            let background = item
                .get("backdrop_path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|p| format!("{TMDB_BACKDROP_BASE}{p}"));
            let date_str = item
                .get("release_date")
                .or_else(|| item.get("first_air_date"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let year = if date_str.len() >= 4 {
                Some(date_str[..4].to_string())
            } else {
                None
            };
            let rating = item
                .get("vote_average")
                .and_then(|v| v.as_f64())
                .filter(|&r| r > 0.0)
                .map(|r| format!("{r:.1}"));
            let description = item
                .get("overview")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(String::from);

            Some(CatalogItem {
                id: format!("tmdb:{tmdb_id}"),
                media_type: out_type.to_string(),
                name,
                poster,
                background,
                year,
                rating,
                description,
                genres: Vec::new(),
            })
        })
        .collect()
}

/// Fetches full metadata (including IMDb external_id, credits, and TV episodes) from TMDB.
/// Accepts either `tmdb:<numeric_id>` or an IMDb ID (`tt...`).
pub async fn fetch_tmdb_meta(
    http: &HttpClient,
    api_key: &str,
    media_type: &str,
    id: &str,
    doh_enabled: bool,
    doh_url: &str,
) -> Result<MediaDetails, ApiError> {
    let key = api_key.trim();
    if key.is_empty() {
        return Err(ApiError::bad_request(
            "tmdb_key_missing",
            "TMDB API key is not configured.",
        ));
    }

    let tmdb_type = if media_type == "movie" { "movie" } else { "tv" };
    let out_type = if media_type == "movie" { "movie" } else { "series" };

    let tmdb_id: u64 = if let Some(raw) = id.strip_prefix("tmdb:") {
        raw.parse::<u64>().map_err(|_| {
            ApiError::bad_request("invalid_tmdb_id", format!("Invalid TMDB ID: {id}"))
        })?
    } else if id.starts_with("tt") {
        let mut find_url = url::Url::parse(&format!("{TMDB_BASE}/find/{id}")).unwrap();
        find_url
            .query_pairs_mut()
            .append_pair("api_key", key)
            .append_pair("external_source", "imdb_id");
        let resp = http
            .get_with_doh(
                find_url.as_str(),
                &HashMap::new(),
                doh_enabled,
                doh_url,
                Duration::from_secs(10),
            )
            .await?;
        let val: serde_json::Value = resp.json().await.map_err(|e| {
            ApiError::bad_gateway("tmdb_find_error", format!("Invalid TMDB find JSON: {e}"))
        })?;
        let array_key = if tmdb_type == "movie" {
            "movie_results"
        } else {
            "tv_results"
        };
        val.get(array_key)
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("id"))
            .and_then(|v| v.as_u64())
            .ok_or_else(|| ApiError::not_found("tmdb_not_found", "Title not found on TMDB."))?
    } else {
        id.parse::<u64>().map_err(|_| {
            ApiError::bad_request("invalid_tmdb_id", format!("Unsupported TMDB ID: {id}"))
        })?
    };

    let mut detail_url = url::Url::parse(&format!("{TMDB_BASE}/{tmdb_type}/{tmdb_id}")).unwrap();
    detail_url
        .query_pairs_mut()
        .append_pair("api_key", key)
        .append_pair("append_to_response", "external_ids,credits")
        .append_pair("language", "en-US");

    let resp = http
        .get_with_doh(
            detail_url.as_str(),
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(12),
        )
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "tmdb_meta_http_error",
            format!("TMDB metadata returned HTTP {}", resp.status()),
        ));
    }
    let meta: serde_json::Value = resp.json().await.map_err(|e| {
        ApiError::bad_gateway("tmdb_meta_parse_error", format!("Invalid TMDB meta JSON: {e}"))
    })?;

    // Prefer IMDb ID so Stremio stream addons can resolve streams directly.
    let resolved_id = meta
        .pointer("/external_ids/imdb_id")
        .or_else(|| meta.get("imdb_id"))
        .and_then(|v| v.as_str())
        .filter(|s| s.starts_with("tt"))
        .map(String::from)
        .unwrap_or_else(|| format!("tmdb:{tmdb_id}"));

    let name = meta
        .get("title")
        .or_else(|| meta.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(id)
        .to_string();

    let poster = meta
        .get("poster_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|p| format!("{TMDB_POSTER_BASE}{p}"));
    let background = meta
        .get("backdrop_path")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|p| format!("{TMDB_BACKDROP_BASE}{p}"));

    let date_str = meta
        .get("release_date")
        .or_else(|| meta.get("first_air_date"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let year = if date_str.len() >= 4 {
        Some(date_str[..4].to_string())
    } else {
        None
    };

    let runtime = meta
        .get("runtime")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            meta.get("episode_run_time")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|v| v.as_u64())
        })
        .filter(|&m| m > 0)
        .map(|m| format!("{m} min"));

    let rating = meta
        .get("vote_average")
        .and_then(|v| v.as_f64())
        .filter(|&r| r > 0.0)
        .map(|r| format!("{r:.1}"));

    let description = meta
        .get("overview")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(String::from);

    let genres: Vec<String> = meta
        .get("genres")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let cast: Vec<String> = meta
        .pointer("/credits/cast")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .take(12)
                .filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let director: Vec<String> = meta
        .pointer("/credits/crew")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter(|c| c.get("job").and_then(|v| v.as_str()) == Some("Director"))
                .filter_map(|c| c.get("name").and_then(|v| v.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let mut episodes = Vec::new();
    if tmdb_type == "tv" {
        let season_nums: Vec<u32> = meta
            .get("seasons")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|s| s.get("season_number").and_then(|v| v.as_u64()).map(|n| n as u32))
                    .filter(|&n| n > 0)
                    .take(10)
                    .collect()
            })
            .unwrap_or_default();

        let mut handles = Vec::new();
        for snum in season_nums {
            let http = http.clone();
            let key = key.to_string();
            let doh_url = doh_url.to_string();
            let resolved_id = resolved_id.clone();
            handles.push(tokio::spawn(async move {
                let mut s_url =
                    url::Url::parse(&format!("{TMDB_BASE}/tv/{tmdb_id}/season/{snum}")).unwrap();
                s_url
                    .query_pairs_mut()
                    .append_pair("api_key", &key)
                    .append_pair("language", "en-US");
                let resp = http
                    .get_with_doh(
                        s_url.as_str(),
                        &HashMap::new(),
                        doh_enabled,
                        &doh_url,
                        Duration::from_secs(10),
                    )
                    .await
                    .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let sjson: serde_json::Value = resp.json().await.ok()?;
                let eps = sjson
                    .get("episodes")
                    .and_then(|v| v.as_array())?
                    .iter()
                    .filter_map(|ep| {
                        let ep_num = ep.get("episode_number")?.as_u64()? as u32;
                        let ep_title = ep
                            .get("name")
                            .and_then(|v| v.as_str())
                            .map(String::from)
                            .unwrap_or_else(|| format!("Episode {ep_num}"));
                        let thumbnail = ep
                            .get("still_path")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.is_empty())
                            .map(|p| format!("{TMDB_POSTER_BASE}{p}"));
                        Some(EpisodeInfo {
                            id: format!("{resolved_id}:{snum}:{ep_num}"),
                            title: ep_title,
                            season: snum,
                            episode: ep_num,
                            overview: ep
                                .get("overview")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.trim().is_empty())
                                .map(String::from),
                            thumbnail,
                            released: ep
                                .get("air_date")
                                .and_then(|v| v.as_str())
                                .filter(|s| !s.trim().is_empty())
                                .map(String::from),
                        })
                    })
                    .collect::<Vec<_>>();
                Some(eps)
            }));
        }
        for h in handles {
            if let Ok(Some(mut list)) = h.await {
                episodes.append(&mut list);
            }
        }
        episodes.sort_by_key(|e| (e.season, e.episode));
    }

    Ok(MediaDetails {
        id: resolved_id,
        media_type: out_type.to_string(),
        name,
        poster,
        background,
        year,
        runtime,
        rating,
        description,
        genres,
        cast,
        director,
        tmdb_id: Some(tmdb_id),
        episodes,
    })
}
