use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::http_client::HttpClient;
use crate::store::{make_id, now_unix, AppStore, SavedItem, SyncQueueItem, WatchProgress};

pub const WATCHED_THRESHOLD_PERCENT: f64 = 90.0;
const MAX_RETRY_ATTEMPTS: u32 = 12;

#[derive(Debug, Clone, Deserialize)]
pub struct ScrobbleRequest {
    /// "start" | "pause" | "stop"
    pub action: String,
    #[serde(rename = "type")]
    pub media_type: String, // "movie" | "series"
    pub imdb_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub season: Option<u32>,
    #[serde(default)]
    pub episode: Option<u32>,
    pub progress_percent: f64,
    #[serde(default)]
    pub anilist_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ScrobbleOutcome {
    pub marked_watched_local: bool,
    pub sent: Vec<String>,
    pub queued: Vec<String>,
    pub queue_length: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncStatusResponse {
    pub trakt_connected: bool,
    pub anilist_connected: bool,
    pub queued_count: usize,
    pub watched_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct TwoWaySyncResponse {
    pub pulled_watchlist: usize,
    pub pulled_progress: usize,
    pub flushed_scrobbles: usize,
    pub errors: Vec<String>,
}

pub fn should_mark_watched(progress_percent: f64) -> bool {
    progress_percent.is_finite() && progress_percent >= WATCHED_THRESHOLD_PERCENT
}

pub fn watched_key(imdb_id: &str, season: Option<u32>, episode: Option<u32>) -> String {
    match (season, episode) {
        (Some(s), Some(e)) => format!("{imdb_id}:{s}:{e}"),
        _ => imdb_id.to_string(),
    }
}

pub fn build_trakt_scrobble_payload(item: &SyncQueueItem) -> serde_json::Value {
    let progress = item.progress_percent.clamp(0.0, 100.0);
    if item.media_type == "series" {
        serde_json::json!({
            "show": { "ids": { "imdb": item.imdb_id } },
            "episode": {
                "season": item.season.unwrap_or(1),
                "number": item.episode.unwrap_or(1)
            },
            "progress": progress
        })
    } else {
        serde_json::json!({
            "movie": { "ids": { "imdb": item.imdb_id } },
            "progress": progress
        })
    }
}

pub fn build_anilist_mutation(item: &SyncQueueItem) -> Option<serde_json::Value> {
    let media_id = item.anilist_id?;
    let status = if should_mark_watched(item.progress_percent) {
        "COMPLETED"
    } else {
        "CURRENT"
    };
    let progress = item.episode.unwrap_or(1);
    Some(serde_json::json!({
        "query": "mutation ($mediaId: Int, $status: MediaListStatus, $progress: Int) { SaveMediaListEntry(mediaId: $mediaId, status: $status, progress: $progress) { id status progress } }",
        "variables": {
            "mediaId": media_id,
            "status": status,
            "progress": progress
        }
    }))
}

pub fn merge_watch_progress(local: &mut Vec<WatchProgress>, remote: Vec<WatchProgress>) -> usize {
    let mut updated = 0usize;
    for r in remote {
        if let Some(existing) = local.iter_mut().find(|l| l.key == r.key) {
            if r.updated_at > existing.updated_at {
                *existing = r;
                updated += 1;
            }
        } else {
            local.push(r);
            updated += 1;
        }
    }
    local.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
    local.truncate(60);
    updated
}

pub async fn scrobble(
    http: &HttpClient,
    store: &AppStore,
    req: ScrobbleRequest,
) -> Result<ScrobbleOutcome, ApiError> {
    let clamped = req.progress_percent.clamp(0.0, 100.0);
    let mark_watched = should_mark_watched(clamped);
    let wkey = watched_key(&req.imdb_id, req.season, req.episode);

    if mark_watched {
        store
            .update(|s| {
                if !s.watched_ids.contains(&wkey) {
                    s.watched_ids.push(wkey.clone());
                }
                // Remove from Continue Watching once >= 90% watched.
                s.continue_watching.retain(|x| x.key != wkey);
                Ok(())
            })
            .await?;
    }

    let settings = store.read(|s| s.settings.clone()).await;
    let mut sent = Vec::new();
    let mut queued = Vec::new();

    if !settings.trakt_access_token.trim().is_empty() && !settings.trakt_client_id.trim().is_empty()
    {
        let item = SyncQueueItem {
            id: make_id("trakt"),
            target: "trakt".to_string(),
            action: req.action.clone(),
            media_type: req.media_type.clone(),
            imdb_id: req.imdb_id.clone(),
            title: req.title.clone(),
            season: req.season,
            episode: req.episode,
            progress_percent: clamped,
            anilist_id: None,
            attempts: 0,
            last_error: None,
            created_at: now_unix(),
        };
        match send_trakt_scrobble(http, &settings.trakt_client_id, &settings.trakt_access_token, &item).await {
            Ok(()) => sent.push("trakt".to_string()),
            Err(err) => {
                let mut q = item;
                q.attempts = 1;
                q.last_error = Some(err);
                store
                    .update(|s| {
                        s.scrobble_queue.push(q);
                        s.scrobble_queue.truncate(200);
                        Ok(())
                    })
                    .await?;
                queued.push("trakt".to_string());
            }
        }
    }

    if !settings.anilist_access_token.trim().is_empty() {
        let resolved_anilist_id = match req.anilist_id {
            Some(id) => Some(id),
            None if !req.title.trim().is_empty() => {
                resolve_anilist_id_by_title(http, &req.title).await
            }
            None => None,
        };
        if let Some(ani_id) = resolved_anilist_id {
            let item = SyncQueueItem {
                id: make_id("ani"),
                target: "anilist".to_string(),
                action: req.action,
                media_type: req.media_type,
                imdb_id: req.imdb_id,
                title: req.title,
                season: req.season,
                episode: req.episode,
                progress_percent: clamped,
                anilist_id: Some(ani_id),
                attempts: 0,
                last_error: None,
                created_at: now_unix(),
            };
            match send_anilist_scrobble(http, &settings.anilist_access_token, &item).await {
                Ok(()) => sent.push("anilist".to_string()),
                Err(err) => {
                    let mut q = item;
                    q.attempts = 1;
                    q.last_error = Some(err);
                    store
                        .update(|s| {
                            s.scrobble_queue.push(q);
                            s.scrobble_queue.truncate(200);
                            Ok(())
                        })
                        .await?;
                    queued.push("anilist".to_string());
                }
            }
        }
    }

    let queue_length = store.read(|s| s.scrobble_queue.len()).await;
    Ok(ScrobbleOutcome {
        marked_watched_local: mark_watched,
        sent,
        queued,
        queue_length,
    })
}

pub async fn flush_scrobble_queue(http: &HttpClient, store: &AppStore) -> usize {
    let (queue, settings) = store
        .read(|s| (s.scrobble_queue.clone(), s.settings.clone()))
        .await;
    if queue.is_empty() {
        return 0;
    }

    let mut remaining = Vec::new();
    let mut flushed = 0usize;

    for mut item in queue {
        let result = match item.target.as_str() {
            "trakt" => {
                if settings.trakt_access_token.trim().is_empty()
                    || settings.trakt_client_id.trim().is_empty()
                {
                    remaining.push(item);
                    continue;
                }
                send_trakt_scrobble(http, &settings.trakt_client_id, &settings.trakt_access_token, &item).await
            }
            "anilist" => {
                if settings.anilist_access_token.trim().is_empty() {
                    remaining.push(item);
                    continue;
                }
                send_anilist_scrobble(http, &settings.anilist_access_token, &item).await
            }
            _ => Ok(()),
        };

        match result {
            Ok(()) => flushed += 1,
            Err(err) => {
                item.attempts += 1;
                item.last_error = Some(err);
                if item.attempts < MAX_RETRY_ATTEMPTS {
                    remaining.push(item);
                }
            }
        }
    }

    let _ = store
        .update(|s| {
            s.scrobble_queue = remaining;
            Ok(())
        })
        .await;

    flushed
}

pub async fn sync_two_way(http: &HttpClient, store: &AppStore) -> TwoWaySyncResponse {
    let flushed = flush_scrobble_queue(http, store).await;
    let settings = store.read(|s| s.settings.clone()).await;
    let mut pulled_watchlist = 0usize;
    let mut pulled_progress = 0usize;
    let mut errors = Vec::new();

    if !settings.trakt_access_token.trim().is_empty() && !settings.trakt_client_id.trim().is_empty()
    {
        match pull_trakt_watchlist(http, &settings.trakt_client_id, &settings.trakt_access_token).await {
            Ok(items) => {
                pulled_watchlist += items.len();
                let _ = store
                    .update(|s| {
                        for item in items {
                            if !s.my_list.iter().any(|x| x.imdb_id == item.imdb_id) {
                                s.my_list.push(item);
                            }
                        }
                        Ok(())
                    })
                    .await;
            }
            Err(e) => errors.push(format!("Trakt watchlist: {e}")),
        }

        match pull_trakt_playback(http, &settings.trakt_client_id, &settings.trakt_access_token).await {
            Ok(remote_prog) => {
                let _ = store
                    .update(|s| {
                        pulled_progress += merge_watch_progress(&mut s.continue_watching, remote_prog);
                        Ok(())
                    })
                    .await;
            }
            Err(e) => errors.push(format!("Trakt playback: {e}")),
        }
    }

    if !settings.anilist_access_token.trim().is_empty() {
        match pull_anilist_lists(http, &settings.anilist_access_token).await {
            Ok((saved_items, remote_prog)) => {
                pulled_watchlist += saved_items.len();
                let _ = store
                    .update(|s| {
                        for item in saved_items {
                            if !s.my_list.iter().any(|x| x.imdb_id == item.imdb_id) {
                                s.my_list.push(item);
                            }
                        }
                        pulled_progress += merge_watch_progress(&mut s.continue_watching, remote_prog);
                        Ok(())
                    })
                    .await;
            }
            Err(e) => errors.push(format!("AniList sync: {e}")),
        }
    }

    TwoWaySyncResponse {
        pulled_watchlist,
        pulled_progress,
        flushed_scrobbles: flushed,
        errors,
    }
}

async fn send_trakt_scrobble(
    http: &HttpClient,
    client_id: &str,
    access_token: &str,
    item: &SyncQueueItem,
) -> Result<(), String> {
    let action = match item.action.as_str() {
        "start" | "pause" | "stop" => item.action.as_str(),
        _ => "stop",
    };
    let url = format!("https://api.trakt.tv/scrobble/{action}");
    let payload = build_trakt_scrobble_payload(item);
    let resp = http
        .raw()
        .post(&url)
        .header("Content-Type", "application/json")
        .header("trakt-api-version", "2")
        .header("trakt-api-key", client_id.trim())
        .header("Authorization", format!("Bearer {}", access_token.trim()))
        .json(&payload)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;

    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("Trakt HTTP {}", resp.status()))
    }
}

async fn send_anilist_scrobble(
    http: &HttpClient,
    access_token: &str,
    item: &SyncQueueItem,
) -> Result<(), String> {
    let Some(payload) = build_anilist_mutation(item) else {
        return Ok(());
    };
    let resp = http
        .raw()
        .post("https://graphql.anilist.co")
        .header("Content-Type", "application/json")
        .header("Authorization", format!("Bearer {}", access_token.trim()))
        .json(&payload)
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;

    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!("AniList HTTP {}", resp.status()))
    }
}

async fn pull_trakt_watchlist(
    http: &HttpClient,
    client_id: &str,
    access_token: &str,
) -> Result<Vec<SavedItem>, String> {
    let resp = http
        .raw()
        .get("https://api.trakt.tv/sync/watchlist")
        .header("trakt-api-version", "2")
        .header("trakt-api-key", client_id.trim())
        .header("Authorization", format!("Bearer {}", access_token.trim()))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let arr: Vec<serde_json::Value> = resp.json().await.map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    for entry in arr {
        let is_show = entry.get("show").is_some();
        let node = entry.get("show").or_else(|| entry.get("movie"));
        let Some(node) = node else { continue };
        let Some(imdb) = node.pointer("/ids/imdb").and_then(|v| v.as_str()) else { continue };
        let name = node.get("title").and_then(|v| v.as_str()).unwrap_or(imdb).to_string();
        let year = node.get("year").and_then(|v| v.as_u64()).map(|y| y.to_string());
        out.push(SavedItem {
            imdb_id: imdb.to_string(),
            media_type: if is_show { "series" } else { "movie" }.to_string(),
            name,
            poster: None,
            background: None,
            year,
            added_at: now_unix(),
        });
    }
    Ok(out)
}

async fn pull_trakt_playback(
    http: &HttpClient,
    client_id: &str,
    access_token: &str,
) -> Result<Vec<WatchProgress>, String> {
    let resp = http
        .raw()
        .get("https://api.trakt.tv/sync/playback")
        .header("trakt-api-version", "2")
        .header("trakt-api-key", client_id.trim())
        .header("Authorization", format!("Bearer {}", access_token.trim()))
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let arr: Vec<serde_json::Value> = resp.json().await.map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    for entry in arr {
        let pct = entry.get("progress").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if pct <= 1.0 || pct >= WATCHED_THRESHOLD_PERCENT {
            continue;
        }
        if let Some(show) = entry.get("show") {
            let Some(imdb) = show.pointer("/ids/imdb").and_then(|v| v.as_str()) else { continue };
            let season = entry.pointer("/episode/season").and_then(|v| v.as_u64()).map(|x| x as u32);
            let episode = entry.pointer("/episode/number").and_then(|v| v.as_u64()).map(|x| x as u32);
            let ep_title = entry.pointer("/episode/title").and_then(|v| v.as_str()).map(String::from);
            let title = show.get("title").and_then(|v| v.as_str()).unwrap_or(imdb).to_string();
            let updated_at = entry
                .get("paused_at")
                .and_then(|v| v.as_str())
                .and_then(crate::up_next::parse_iso8601_unix)
                .map(|t| t.max(0) as u64)
                .unwrap_or_else(now_unix);
            out.push(WatchProgress {
                key: watched_key(imdb, season, episode),
                imdb_id: imdb.to_string(),
                media_type: "series".to_string(),
                title,
                episode_title: ep_title,
                poster: None,
                season,
                episode,
                position_seconds: pct, // Normalized ratio when exact duration unknown
                duration_seconds: 100.0,
                stream_url: None,
                updated_at,
            });
        } else if let Some(movie) = entry.get("movie") {
            let Some(imdb) = movie.pointer("/ids/imdb").and_then(|v| v.as_str()) else { continue };
            let title = movie.get("title").and_then(|v| v.as_str()).unwrap_or(imdb).to_string();
            let updated_at = entry
                .get("paused_at")
                .and_then(|v| v.as_str())
                .and_then(crate::up_next::parse_iso8601_unix)
                .map(|t| t.max(0) as u64)
                .unwrap_or_else(now_unix);
            out.push(WatchProgress {
                key: imdb.to_string(),
                imdb_id: imdb.to_string(),
                media_type: "movie".to_string(),
                title,
                episode_title: None,
                poster: None,
                season: None,
                episode: None,
                position_seconds: pct,
                duration_seconds: 100.0,
                stream_url: None,
                updated_at,
            });
        }
    }
    Ok(out)
}

async fn resolve_anilist_id_by_title(http: &HttpClient, title: &str) -> Option<u64> {
    let payload = serde_json::json!({
        "query": "query ($search: String) { Page(perPage: 1) { media(search: $search, type: ANIME) { id } } }",
        "variables": { "search": title.trim() }
    });
    let resp = http
        .raw()
        .post("https://graphql.anilist.co")
        .header("Content-Type", "application/json")
        .json(&payload)
        .timeout(Duration::from_secs(6))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let val: serde_json::Value = resp.json().await.ok()?;
    val.pointer("/data/Page/media/0/id").and_then(|v| v.as_u64())
}

async fn pull_anilist_lists(
    http: &HttpClient,
    access_token: &str,
) -> Result<(Vec<SavedItem>, Vec<WatchProgress>), String> {
    let auth = format!("Bearer {}", access_token.trim());

    let viewer_resp = http
        .raw()
        .post("https://graphql.anilist.co")
        .header("Content-Type", "application/json")
        .header("Authorization", &auth)
        .json(&serde_json::json!({ "query": "query { Viewer { id } }" }))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;
    if !viewer_resp.status().is_success() {
        return Err(format!("Viewer HTTP {}", viewer_resp.status()));
    }
    let viewer_json: serde_json::Value = viewer_resp.json().await.map_err(|e| format!("{e}"))?;
    let user_id = viewer_json
        .pointer("/data/Viewer/id")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| "AniList Viewer ID not returned".to_string())?;

    let list_query = serde_json::json!({
        "query": "query ($userId: Int) { MediaListCollection(userId: $userId, type: ANIME) { lists { status entries { progress updatedAt media { id episodes seasonYear title { english romaji } coverImage { large } bannerImage } } } } }",
        "variables": { "userId": user_id }
    });

    let list_resp = http
        .raw()
        .post("https://graphql.anilist.co")
        .header("Content-Type", "application/json")
        .header("Authorization", &auth)
        .json(&list_query)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| format!("{e}"))?;
    if !list_resp.status().is_success() {
        return Err(format!("MediaListCollection HTTP {}", list_resp.status()));
    }
    let list_json: serde_json::Value = list_resp.json().await.map_err(|e| format!("{e}"))?;

    let mut saved = Vec::new();
    let mut progress = Vec::new();

    if let Some(lists) = list_json
        .pointer("/data/MediaListCollection/lists")
        .and_then(|v| v.as_array())
    {
        for list in lists {
            let status = list.get("status").and_then(|v| v.as_str()).unwrap_or("");
            if !matches!(status, "CURRENT" | "PLANNING") {
                continue;
            }
            let Some(entries) = list.get("entries").and_then(|v| v.as_array()) else {
                continue;
            };
            for entry in entries {
                let Some(media) = entry.get("media") else { continue };
                let Some(ani_id) = media.get("id").and_then(|v| v.as_u64()) else { continue };
                let title = media
                    .pointer("/title/english")
                    .and_then(|v| v.as_str())
                    .or_else(|| media.pointer("/title/romaji").and_then(|v| v.as_str()))
                    .unwrap_or("Anime")
                    .to_string();
                let poster = media
                    .pointer("/coverImage/large")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let background = media
                    .get("bannerImage")
                    .and_then(|v| v.as_str())
                    .map(String::from);
                let year = media
                    .get("seasonYear")
                    .and_then(|v| v.as_u64())
                    .map(|y| y.to_string());
                let updated_at = entry
                    .get("updatedAt")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_else(now_unix);
                let id_key = format!("anilist:{ani_id}");

                saved.push(SavedItem {
                    imdb_id: id_key.clone(),
                    media_type: "series".to_string(),
                    name: title.clone(),
                    poster: poster.clone(),
                    background,
                    year,
                    added_at: updated_at,
                });

                if status == "CURRENT" {
                    let ep = entry.get("progress").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    let total_eps = media.get("episodes").and_then(|v| v.as_u64()).unwrap_or(12).max(1) as f64;
                    if ep > 0 {
                        progress.push(WatchProgress {
                            key: format!("{id_key}:1:{ep}"),
                            imdb_id: id_key,
                            media_type: "series".to_string(),
                            title,
                            episode_title: Some(format!("Episode {ep}")),
                            poster,
                            season: Some(1),
                            episode: Some(ep),
                            position_seconds: (ep as f64).min(total_eps),
                            duration_seconds: total_eps,
                            stream_url: None,
                            updated_at,
                        });
                    }
                }
            }
        }
    }

    Ok((saved, progress))
}
