use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::http_client::HttpClient;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SkipSegment {
    /// "intro" | "recap" | "outro" | "credits" | "preview"
    pub kind: String,
    pub label: String,
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub source: String,
}

static SKIP_CACHE: OnceLock<Mutex<HashMap<String, Vec<SkipSegment>>>> = OnceLock::new();

fn skip_cache() -> &'static Mutex<HashMap<String, Vec<SkipSegment>>> {
    SKIP_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Debug, Deserialize)]
struct IntroDbResponse {
    intro: Option<IntroDbSegment>,
    recap: Option<IntroDbSegment>,
    outro: Option<IntroDbSegment>,
    post_credits: Option<IntroDbSegment>,
}

#[derive(Debug, Deserialize)]
struct IntroDbSegment {
    start_sec: Option<f64>,
    end_sec: Option<f64>,
    start_ms: Option<f64>,
    end_ms: Option<f64>,
}

impl IntroDbSegment {
    fn bounds(&self) -> Option<(f64, f64)> {
        let start = self
            .start_sec
            .or_else(|| self.start_ms.map(|v| v / 1000.0))?;
        let end = self.end_sec.or_else(|| self.end_ms.map(|v| v / 1000.0))?;
        if end > start && start >= 0.0 {
            Some((start, end))
        } else {
            None
        }
    }
}

/// Parses TheIntroDB v4 responses (`kind == "media"`) with `intro`, `recap`, and `credits`
/// `start_ms` / `end_ms` ranges (also handling nested `versions` / `episodes` / missing fields gracefully).
pub fn parse_theintrodb_v4(val: &serde_json::Value) -> Vec<SkipSegment> {
    // Only parse direct media payloads; gracefully ignore listing responses ("versions"/"episodes").
    if let Some(kind) = val.get("kind").and_then(|v| v.as_str()) {
        if kind != "media" {
            return Vec::new();
        }
    }

    let mut out = Vec::new();
    for (key, kind, label) in [
        ("recap", "recap", "Skip Recap"),
        ("intro", "intro", "Skip Intro"),
        ("credits", "credits", "Skip Credits"),
        ("outro", "outro", "Skip Credits"),
    ] {
        let Some(node) = val.get(key) else { continue };
        // v4 may return either a single object `{ start_ms, end_ms }` or an array of ranges.
        let candidates: Vec<&serde_json::Value> = if let Some(arr) = node.as_array() {
            arr.iter().collect()
        } else if node.is_object() {
            vec![node]
        } else {
            continue;
        };

        for obj in candidates {
            let start = obj
                .get("start_ms")
                .and_then(|v| v.as_f64())
                .map(|m| m / 1000.0)
                .or_else(|| obj.get("start_sec").or_else(|| obj.get("start")).and_then(|v| v.as_f64()));
            let end = obj
                .get("end_ms")
                .and_then(|v| v.as_f64())
                .map(|m| m / 1000.0)
                .or_else(|| obj.get("end_sec").or_else(|| obj.get("end")).and_then(|v| v.as_f64()));
            if let (Some(s), Some(e)) = (start, end) {
                if e > s && s >= 0.0 {
                    out.push(SkipSegment {
                        kind: kind.to_string(),
                        label: label.to_string(),
                        start_seconds: s,
                        end_seconds: e,
                        source: "TheIntroDB v4".to_string(),
                    });
                    break;
                }
            }
        }
    }
    out
}

/// Derives offline intro / recap / credits skip ranges directly from MKV chapter titles
/// (e.g. `OP`, `Opening`, `Intro`, `Recap`, `ED`, `Ending`, `Credits`) when external APIs return empty.
#[allow(dead_code)]
pub fn chapters_to_skip_segments(chapters: &[crate::probe::ChapterInfo]) -> Vec<SkipSegment> {
    let mut out = Vec::new();
    for ch in chapters {
        if ch.end_seconds <= ch.start_seconds + 2.0 {
            continue;
        }
        let lc = ch.title.trim().to_ascii_lowercase();
        let is_word = |w: &str| {
            lc == w
                || lc.starts_with(&format!("{w} "))
                || lc.starts_with(&format!("{w}:"))
                || lc.ends_with(&format!(" {w}"))
                || lc.contains(&format!(" {w} "))
        };
        let classification = if is_word("recap") || lc.contains("previously on") {
            Some(("recap", "Skip Recap"))
        } else if is_word("op") || lc.contains("opening") || lc.contains("intro") {
            Some(("intro", "Skip Intro"))
        } else if is_word("ed") || lc.contains("ending") || lc.contains("credits") || lc.contains("outro") {
            Some(("credits", "Skip Credits"))
        } else if lc.contains("preview") || lc.contains("next episode") {
            Some(("preview", "Skip Preview"))
        } else {
            None
        };
        if let Some((kind, label)) = classification {
            out.push(SkipSegment {
                kind: kind.to_string(),
                label: label.to_string(),
                start_seconds: ch.start_seconds,
                end_seconds: ch.end_seconds,
                source: "MKV Chapter".to_string(),
            });
        }
    }
    out
}

/// Queries TheIntroDB v4 (`api.theintrodb.org/v4/media`) with in-memory per-episode caching,
/// falling back to IntroDB (`api.introdb.app/segments`). Always returns `[]` on 404/offline errors.
pub async fn fetch_skip_segments(
    http: &HttpClient,
    imdb_id: &str,
    season: Option<u32>,
    episode: Option<u32>,
    is_movie: bool,
    doh_enabled: bool,
    doh_url: &str,
) -> Vec<SkipSegment> {
    let id = imdb_id.trim();
    if id.is_empty() {
        return Vec::new();
    }

    let cache_key = format!(
        "{id}:{}:{}:{}",
        if is_movie { "m" } else { "s" },
        season.unwrap_or(0),
        episode.unwrap_or(0)
    );
    if let Ok(guard) = skip_cache().lock() {
        if let Some(cached) = guard.get(&cache_key) {
            return cached.clone();
        }
    }

    // 1. Primary: TheIntroDB v4
    let mut v4_url = match url::Url::parse("https://api.theintrodb.org/v4/media") {
        Ok(u) => u,
        Err(_) => return Vec::new(),
    };
    {
        let mut q = v4_url.query_pairs_mut();
        if let Some(tmdb_num) = id.strip_prefix("tmdb:") {
            q.append_pair("tmdb_id", tmdb_num);
        } else {
            q.append_pair("imdb_id", id);
        }
        if !is_movie {
            if let (Some(s), Some(e)) = (season, episode) {
                q.append_pair("season", &s.to_string());
                q.append_pair("episode", &e.to_string());
            }
        }
    }

    if let Ok(resp) = http
        .get_with_doh(
            v4_url.as_str(),
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(5),
        )
        .await
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                let segs = parse_theintrodb_v4(&val);
                if !segs.is_empty() {
                    if let Ok(mut guard) = skip_cache().lock() {
                        guard.insert(cache_key, segs.clone());
                    }
                    return segs;
                }
            }
        }
    }

    // 2. Fallback: IntroDB (api.introdb.app/segments)
    let mut url = match url::Url::parse("https://api.introdb.app/segments") {
        Ok(u) => u,
        Err(_) => return Vec::new(),
    };
    {
        let mut q = url.query_pairs_mut();
        q.append_pair("imdb_id", id);
        if is_movie {
            q.append_pair("is_movie", "true");
        } else if let (Some(s), Some(e)) = (season, episode) {
            q.append_pair("season", &s.to_string());
            q.append_pair("episode", &e.to_string());
        }
    }

    if let Ok(resp) = http
        .get_with_doh(
            url.as_str(),
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(6),
        )
        .await
    {
        if resp.status().is_success() {
            if let Ok(parsed) = resp.json::<IntroDbResponse>().await {
                let mut segs = Vec::new();
                if let Some((s, e)) = parsed.recap.and_then(|x| x.bounds()) {
                    segs.push(SkipSegment {
                        kind: "recap".to_string(),
                        label: "Skip Recap".to_string(),
                        start_seconds: s,
                        end_seconds: e,
                        source: "IntroDB".to_string(),
                    });
                }
                if let Some((s, e)) = parsed.intro.and_then(|x| x.bounds()) {
                    segs.push(SkipSegment {
                        kind: "intro".to_string(),
                        label: "Skip Intro".to_string(),
                        start_seconds: s,
                        end_seconds: e,
                        source: "IntroDB".to_string(),
                    });
                }
                if let Some((s, e)) = parsed.outro.and_then(|x| x.bounds()) {
                    segs.push(SkipSegment {
                        kind: "outro".to_string(),
                        label: "Skip Credits".to_string(),
                        start_seconds: s,
                        end_seconds: e,
                        source: "IntroDB".to_string(),
                    });
                }
                if let Some((s, e)) = parsed.post_credits.and_then(|x| x.bounds()) {
                    segs.push(SkipSegment {
                        kind: "credits".to_string(),
                        label: "Skip Post-Credits".to_string(),
                        start_seconds: s,
                        end_seconds: e,
                        source: "IntroDB".to_string(),
                    });
                }
                if !segs.is_empty() {
                    if let Ok(mut guard) = skip_cache().lock() {
                        guard.insert(cache_key, segs.clone());
                    }
                    return segs;
                }
            }
        }
    }

    Vec::new()
}
