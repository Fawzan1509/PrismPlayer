use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{watch, Mutex, Semaphore};

use crate::error::ApiError;
use crate::ffmpeg::{format_ffmpeg_headers, ToolPaths};
use crate::http_client::{build_header_map, HttpClient};
use crate::store::{make_id, now_unix, AppStore, DownloadRecord};
use crate::stremio::fetch_addon_subtitles;

/// Small concurrency cap so season/series batches do not spike RAM,
/// network use, or hit Debrid/addon rate limits.
pub const MAX_CONCURRENT_DOWNLOAD_WORKERS: usize = 1;

#[derive(Debug, Clone, Default)]
pub struct DownloadMediaHint {
    pub imdb_id: Option<String>,
    /// "movie" | "episode" | "series"
    pub media_type: Option<String>,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub series_id: Option<String>,
    pub series_title: Option<String>,
    pub poster: Option<String>,
    pub year: Option<u32>,
    pub group_id: Option<String>,
}

#[derive(Clone)]
pub struct DownloadManager {
    store: AppStore,
    http: HttpClient,
    tools: ToolPaths,
    cancels: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    worker_slots: Arc<Semaphore>,
}

impl DownloadManager {
    pub fn new(store: AppStore, http: HttpClient, tools: ToolPaths) -> Self {
        Self {
            store,
            http,
            tools,
            cancels: Arc::new(Mutex::new(HashMap::new())),
            worker_slots: Arc::new(Semaphore::new(MAX_CONCURRENT_DOWNLOAD_WORKERS)),
        }
    }

    pub async fn list(&self) -> Vec<DownloadRecord> {
        self.store.read(|s| s.downloads.clone()).await
    }

    /// Returns `(record, created)`. Duplicate movie/episode jobs return the existing
    /// record with `created = false` and never spawn another worker.
    pub async fn enqueue(
        &self,
        title: String,
        url: String,
        headers: HashMap<String, String>,
        mode: String, // "direct" | "hls" | "remux_m4v"
        media_hint: DownloadMediaHint,
    ) -> Result<(DownloadRecord, bool), ApiError> {
        if let Some(existing) = self
            .store
            .read(|s| {
                find_duplicate_download(
                    &s.downloads,
                    media_hint.imdb_id.as_deref(),
                    media_hint.season,
                    media_hint.episode,
                )
                .cloned()
            })
            .await
        {
            return Ok((existing, false));
        }

        let dl_dir = self
            .store
            .read(|s| s.settings.download_dir.clone())
            .await;
        tokio::fs::create_dir_all(&dl_dir).await.map_err(|e| {
            ApiError::internal("download_dir_failed", format!("Could not create download dir: {e}"))
        })?;

        let id = make_id("dl");
        let ext = match mode.as_str() {
            "remux_m4v" => "m4v",
            "hls" => "mp4",
            _ => guess_extension(&url),
        };
        let output_path = build_download_output_path(&dl_dir, &title, ext, &media_hint, &id);
        if let Some(parent) = output_path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                ApiError::internal(
                    "download_dir_failed",
                    format!("Could not create download folder: {e}"),
                )
            })?;
        }
        let output_path = output_path.display().to_string();

        let record = DownloadRecord {
            id: id.clone(),
            title,
            url,
            headers,
            mode,
            output_path,
            subtitle_paths: Vec::new(),
            status: "queued".to_string(),
            downloaded_bytes: 0,
            total_bytes: None,
            progress: 0.0,
            error: None,
            imdb_id: media_hint.imdb_id.clone(),
            media_type: media_hint.media_type.clone(),
            season: media_hint.season,
            episode: media_hint.episode,
            series_id: media_hint.series_id.clone(),
            series_title: media_hint.series_title.clone(),
            poster: media_hint.poster.clone(),
            year: media_hint.year,
            group_id: media_hint.group_id.clone(),
            created_at: now_unix(),
        };

        let saved = record.clone();
        self.store
            .update(|s| {
                s.downloads.insert(0, saved);
                Ok(())
            })
            .await?;

        self.spawn_worker(record.clone(), media_hint).await;
        Ok((record, true))
    }

    pub async fn resume(&self, id: &str) -> Result<DownloadRecord, ApiError> {
        let rec = self
            .store
            .read(|s| s.downloads.iter().find(|d| d.id == id).cloned())
            .await
            .ok_or_else(|| ApiError::not_found("download_not_found", "Download not found."))?;
        if rec.status == "completed" {
            return Ok(rec);
        }
        let hint = DownloadMediaHint {
            imdb_id: rec.imdb_id.clone(),
            media_type: rec.media_type.clone(),
            season: rec.season,
            episode: rec.episode,
            series_id: rec.series_id.clone(),
            series_title: rec.series_title.clone(),
            poster: rec.poster.clone(),
            year: rec.year,
            group_id: rec.group_id.clone(),
        };
        self.spawn_worker(rec.clone(), hint).await;
        Ok(rec)
    }

    pub async fn pause(&self, id: &str) -> Result<(), ApiError> {
        if let Some(tx) = self.cancels.lock().await.remove(id) {
            let _ = tx.send(true);
        }
        self.store
            .update(|s| {
                if let Some(d) = s.downloads.iter_mut().find(|d| d.id == id) {
                    if d.status == "downloading" || d.status == "queued" {
                        d.status = "paused".to_string();
                    }
                }
                Ok(())
            })
            .await
    }

    pub async fn delete(&self, id: &str, remove_file: bool) -> Result<(), ApiError> {
        if let Some(tx) = self.cancels.lock().await.remove(id) {
            let _ = tx.send(true);
        }
        let path_opt = self
            .store
            .update(|s| {
                let mut removed = None;
                s.downloads.retain(|d| {
                    if d.id == id {
                        removed = Some(d.output_path.clone());
                        false
                    } else {
                        true
                    }
                });
                Ok(removed)
            })
            .await?;

        if remove_file {
            if let Some(path) = path_opt {
                let _ = tokio::fs::remove_file(&path).await;
                let _ = tokio::fs::remove_file(format!("{path}.part")).await;
            }
        }
        Ok(())
    }

    /// Cancels active/queued workers and marks them paused for the next launch.
    pub async fn shutdown(&self) {
        let txs: Vec<watch::Sender<bool>> = {
            let mut map = self.cancels.lock().await;
            map.drain().map(|(_, tx)| tx).collect()
        };
        for tx in txs {
            let _ = tx.send(true);
        }
        let _ = self
            .store
            .update(|s| {
                for d in s.downloads.iter_mut() {
                    if d.status == "downloading" || d.status == "queued" {
                        d.status = "paused".to_string();
                    }
                }
                Ok(())
            })
            .await;
    }

    async fn spawn_worker(&self, rec: DownloadRecord, media_hint: DownloadMediaHint) {
        let (tx, mut rx) = watch::channel(false);
        {
            let mut map = self.cancels.lock().await;
            if let Some(old_tx) = map.insert(rec.id.clone(), tx) {
                let _ = old_tx.send(true);
            }
        }

        let manager = self.clone();
        tokio::spawn(async move {
            // Wait for a download slot (sequential cap) unless paused/deleted while queued.
            let permit = tokio::select! {
                biased;
                changed = rx.changed() => {
                    if changed.is_err() || *rx.borrow() {
                        None
                    } else {
                        manager.worker_slots.clone().acquire_owned().await.ok()
                    }
                }
                permit = manager.worker_slots.clone().acquire_owned() => permit.ok(),
            };

            let result = if permit.is_none() {
                Ok(false)
            } else {
                let _permit = permit;
                match rec.mode.as_str() {
                    "hls" | "remux_m4v" => manager.run_ffmpeg_download(&rec, rx.clone()).await,
                    _ => manager.run_direct_download(&rec, rx.clone()).await,
                }
            };

            let mut bundled_subs: Vec<String> = Vec::new();
            if matches!(result, Ok(true)) {
                bundled_subs = manager.bundle_subtitles_best_effort(&rec, &media_hint).await;
            }

            manager.cancels.lock().await.remove(&rec.id);

            let _ = manager
                .store
                .update(|s| {
                    if let Some(d) = s.downloads.iter_mut().find(|d| d.id == rec.id) {
                        match result {
                            Ok(true) => {
                                d.status = "completed".to_string();
                                d.progress = 1.0;
                                d.error = None;
                                if !bundled_subs.is_empty() {
                                    d.subtitle_paths = bundled_subs;
                                }
                            }
                            Ok(false) => {
                                // Paused/cancelled via watch channel.
                                if d.status == "downloading" || d.status == "queued" {
                                    d.status = "paused".to_string();
                                }
                            }
                            Err(msg) => {
                                d.status = "failed".to_string();
                                d.error = Some(msg);
                            }
                        }
                    }
                    Ok(())
                })
                .await;
        });
    }

    /// Best-effort sidecar subtitle bundling from enabled Stremio subtitle addons.
    /// Never fails the video download when no subtitle addon matches or network fails.
    pub async fn bundle_subtitles_best_effort(
        &self,
        rec: &DownloadRecord,
        hint: &DownloadMediaHint,
    ) -> Vec<String> {
        let Some(imdb_id) = hint.imdb_id.as_deref().filter(|s| !s.trim().is_empty()) else {
            return Vec::new();
        };
        let has_episode = hint.season.is_some() && hint.episode.is_some();
        let media_type = if has_episode {
            "series"
        } else {
            match hint.media_type.as_deref() {
                Some("episode") | Some("series") => "series",
                _ => "movie",
            }
        };
        let stremio_id = match (hint.season, hint.episode) {
            (Some(s), Some(e)) => format!("{imdb_id}:{s}:{e}"),
            _ => imdb_id.to_string(),
        };

        let (addons, settings) = self
            .store
            .read(|s| (s.addons.clone(), s.settings.clone()))
            .await;

        let subs = fetch_addon_subtitles(
            &self.http,
            &addons,
            media_type,
            &stremio_id,
            settings.doh_enabled,
            &settings.doh_url,
        )
        .await;
        if subs.is_empty() {
            return Vec::new();
        }

        let video_path = PathBuf::from(&rec.output_path);
        let stem = video_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("video");
        let parent = video_path
            .parent()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        // Save up to 2 best matching subtitles (prefer English, then first available).
        let mut ordered = subs;
        ordered.sort_by_key(|sub| {
            let l = sub.lang.to_ascii_lowercase();
            if l == "en" || l == "eng" || l.contains("english") {
                0
            } else {
                1
            }
        });

        let mut saved_paths = Vec::new();
        let mut seen_langs = std::collections::HashSet::new();
        for sub in ordered {
            let lang_key = sub.lang.to_ascii_lowercase();
            if lang_key.is_empty() || !seen_langs.insert(lang_key.clone()) {
                continue;
            }
            let ext = match sub.format.as_str() {
                "vtt" => "vtt",
                "ass" => "ass",
                _ => "srt",
            };
            let dest = parent.join(format!("{stem}.{lang_key}.{ext}"));
            if let Ok(resp) = self
                .http
                .get_with_doh(
                    &sub.url,
                    &HashMap::new(),
                    settings.doh_enabled,
                    &settings.doh_url,
                    Duration::from_secs(10),
                )
                .await
            {
                if resp.status().is_success() {
                    if let Ok(bytes) = resp.bytes().await {
                        if !bytes.is_empty() && tokio::fs::write(&dest, bytes).await.is_ok() {
                            saved_paths.push(dest.display().to_string());
                        }
                    }
                }
            }
            if saved_paths.len() >= 2 {
                break;
            }
        }
        saved_paths
    }

    async fn run_direct_download(
        &self,
        rec: &DownloadRecord,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<bool, String> {
        let part_path = format!("{}.part", rec.output_path);
        let existing_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);

        self.set_status(&rec.id, "downloading", existing_len, None, 0.0)
            .await;

        let mut hdrs = build_header_map(&rec.headers);
        if existing_len > 0 {
            if let Ok(val) = reqwest::header::HeaderValue::from_str(&format!("bytes={existing_len}-")) {
                hdrs.insert(reqwest::header::RANGE, val);
            }
        }

        let resp = self
            .http
            .raw()
            .get(&rec.url)
            .headers(hdrs)
            .timeout(Duration::from_secs(3600))
            .send()
            .await
            .map_err(|e| format!("Download request failed: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("Server returned HTTP {}", resp.status()));
        }

        let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
        let start_offset = if is_partial { existing_len } else { 0 };
        let total = resp.content_length().map(|len| len + start_offset);

        let mut file = if is_partial {
            tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await
                .map_err(|e| format!("Could not open .part file: {e}"))?
        } else {
            tokio::fs::File::create(&part_path)
                .await
                .map_err(|e| format!("Could not create .part file: {e}"))?
        };

        let mut downloaded = start_offset;
        let mut last_flush = tokio::time::Instant::now();
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            if *cancel_rx.borrow_and_update() {
                let _ = file.flush().await;
                let progress = total
                    .filter(|&t| t > 0)
                    .map(|t| downloaded as f64 / t as f64)
                    .unwrap_or(0.0);
                self.set_status(&rec.id, "paused", downloaded, total, progress)
                    .await;
                return Ok(false);
            }
            let chunk = chunk_res.map_err(|e| format!("Stream error: {e}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("Disk write error: {e}"))?;
            downloaded += chunk.len() as u64;

            if last_flush.elapsed() >= Duration::from_millis(500) {
                let progress = total
                    .filter(|&t| t > 0)
                    .map(|t| (downloaded as f64 / t as f64).min(1.0))
                    .unwrap_or(0.0);
                self.set_status(&rec.id, "downloading", downloaded, total, progress)
                    .await;
                last_flush = tokio::time::Instant::now();
            }
        }

        file.flush().await.map_err(|e| format!("Flush error: {e}"))?;
        drop(file);
        tokio::fs::rename(&part_path, &rec.output_path)
            .await
            .map_err(|e| format!("Finalize rename failed: {e}"))?;
        self.set_status(&rec.id, "completed", downloaded, Some(downloaded), 1.0)
            .await;
        Ok(true)
    }

    async fn run_ffmpeg_download(
        &self,
        rec: &DownloadRecord,
        mut cancel_rx: watch::Receiver<bool>,
    ) -> Result<bool, String> {
        let ffmpeg = self
            .tools
            .ffmpeg
            .as_ref()
            .ok_or_else(|| "ffmpeg not installed. Run: brew install ffmpeg".to_string())?;

        self.set_status(&rec.id, "downloading", 0, None, 0.0).await;

        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
        if let Some(hdr_str) = format_ffmpeg_headers(&rec.headers) {
            cmd.args(["-headers", &hdr_str]);
        }
        cmd.args(["-i", &rec.url]);
        if rec.mode == "remux_m4v" {
            cmd.args(["-c:v", "copy", "-tag:v", "hvc1", "-c:a", "copy", "-movflags", "+faststart"]);
        } else {
            // Let ffmpeg insert container-required bitstream filters automatically.
            // Forcing aac_adtstoasc breaks HLS streams with non-AAC audio.
            cmd.args(["-c", "copy"]);
        }
        cmd.arg(&rec.output_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn ffmpeg downloader: {e}"))?;

        loop {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        return Ok(false);
                    }
                }
                status = child.wait() => {
                    let status = status.map_err(|e| format!("ffmpeg wait failed: {e}"))?;
                    if status.success() {
                        let size = tokio::fs::metadata(&rec.output_path).await.map(|m| m.len()).unwrap_or(0);
                        self.set_status(&rec.id, "completed", size, Some(size), 1.0).await;
                        return Ok(true);
                    }
                    return Err(format!("ffmpeg exited with status {status}"));
                }
            }
        }
    }

    async fn set_status(
        &self,
        id: &str,
        status: &str,
        downloaded: u64,
        total: Option<u64>,
        progress: f64,
    ) {
        let _ = self
            .store
            .update(|s| {
                if let Some(d) = s.downloads.iter_mut().find(|d| d.id == id) {
                    d.status = status.to_string();
                    d.downloaded_bytes = downloaded;
                    if total.is_some() {
                        d.total_bytes = total;
                    }
                    d.progress = progress;
                }
                Ok(())
            })
            .await;
    }
}

/// Returns an existing queued/downloading/paused/completed job for the same
/// IMDb/TMDB id + season + episode. Failed and cancelled jobs do not block a retry.
pub fn find_duplicate_download<'a>(
    downloads: &'a [DownloadRecord],
    imdb_id: Option<&str>,
    season: Option<u32>,
    episode: Option<u32>,
) -> Option<&'a DownloadRecord> {
    let target = imdb_id.map(str::trim).filter(|s| !s.is_empty())?;
    downloads.iter().find(|d| {
        matches!(
            d.status.as_str(),
            "queued" | "downloading" | "paused" | "completed"
        ) && d.imdb_id.as_deref().map(str::trim) == Some(target)
            && d.season == season
            && d.episode == episode
    })
}

#[cfg(test)]
pub fn is_duplicate_download(
    downloads: &[DownloadRecord],
    imdb_id: Option<&str>,
    season: Option<u32>,
    episode: Option<u32>,
) -> bool {
    find_duplicate_download(downloads, imdb_id, season, episode).is_some()
}

/// Sanitizes a single macOS path component: replaces `/ : \\ * ? " < > |` and control
/// characters with `_`, collapses whitespace, and strips leading/trailing dots/spaces.
pub fn sanitize_path_component(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control()
                || matches!(
                    c,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let without_traversal = collapsed.replace("..", "_");
    let trimmed = without_traversal.trim_matches(|c: char| c == '.' || c == ' ');
    let limited: String = trimmed.chars().take(80).collect();
    let final_trim = limited.trim_matches(|c: char| c == '.' || c == ' ');
    if final_trim.is_empty() {
        "Untitled".to_string()
    } else {
        final_trim.to_string()
    }
}

/// Builds the on-disk target path:
/// - Episodes: `<Downloads>/<Series Title>/Season XX/<Series Title> - SXXEXX.<ext>`
/// - Movies:   `<Downloads>/<Title> (<year>).<ext>` (falls back to `-<id>` on collision)
pub fn build_download_output_path(
    dl_dir: &str,
    title: &str,
    ext: &str,
    hint: &DownloadMediaHint,
    id: &str,
) -> PathBuf {
    let base = PathBuf::from(dl_dir);
    if let (Some(season), Some(episode)) = (hint.season, hint.episode) {
        let raw_series = hint
            .series_title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(title);
        let series = sanitize_path_component(raw_series);
        let season_folder = format!("Season {season:02}");
        let file_name = format!("{series} - S{season:02}E{episode:02}.{ext}");
        return base.join(&series).join(&season_folder).join(file_name);
    }
    let mut stem = sanitize_path_component(title);
    if let Some(year) = hint.year {
        let year_tag = format!("({year})");
        if !stem.contains(&year_tag) {
            stem = format!("{stem} {year_tag}");
        }
    }
    let candidate = base.join(format!("{stem}.{ext}"));
    if candidate.exists() {
        base.join(format!("{stem}-{id}.{ext}"))
    } else {
        candidate
    }
}

fn guess_extension(url: &str) -> &str {
    let clean = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    for ext in ["mkv", "mp4", "m4v", "mov", "webm", "ts"] {
        if clean.ends_with(&format!(".{ext}")) {
            return ext;
        }
    }
    "mkv"
}

/// Finds a completed local offline download matching a given media item (optionally scoped by
/// season & episode), so Continue Watching and Details can play straight from disk.
#[allow(dead_code)]
pub fn find_local_download_for_media<'a>(
    downloads: &'a [DownloadRecord],
    imdb_id: &str,
    season: Option<u32>,
    episode: Option<u32>,
) -> Option<&'a DownloadRecord> {
    let target = imdb_id.trim();
    if target.is_empty() {
        return None;
    }
    downloads.iter().find(|d| {
        d.status == "completed"
            && d.imdb_id.as_deref().map(str::trim) == Some(target)
            && d.season == season
            && d.episode == episode
            && !d.output_path.is_empty()
    })
}

/// Sums total disk bytes occupied by completed/active download records.
pub fn compute_download_storage_bytes(downloads: &[DownloadRecord]) -> u64 {
    downloads
        .iter()
        .filter(|d| d.status != "failed" && d.status != "cancelled")
        .map(|d| d.downloaded_bytes)
        .sum()
}
