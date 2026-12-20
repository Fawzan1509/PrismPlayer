use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::error::ApiError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExternalSubtitle {
    pub url: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamCandidate {
    pub provider_id: String,
    pub provider_name: String,
    /// "js_plugin" | "stremio" | "debrid" | "p2p" | "media_server" (legacy aliases accepted)
    pub provider_kind: String,
    pub title: String,
    #[serde(default)]
    pub name: String,
    pub url: Option<String>,
    #[serde(default)]
    pub info_hash: Option<String>,
    #[serde(default)]
    pub file_idx: Option<usize>,
    #[serde(default)]
    pub seeders: Option<u32>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub subtitles: Vec<ExternalSubtitle>,
    pub quality: String,
    pub hdr_tag: Option<String>,
    pub audio_tag: Option<String>,
    #[serde(default)]
    pub size_text: Option<String>,
    #[serde(default)]
    pub size_gb: Option<f64>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub languages: Vec<String>,
    pub is_hls: bool,
    pub resolution_rank: u8,
    pub hdr_rank: u8,
    pub audio_rank: u8,
    #[serde(default)]
    pub provider_order: i32,
}

#[derive(Debug, Clone)]
pub struct StreamQuery {
    pub media_type: String, // "movie" | "series"
    pub imdb_id: String,
    pub tmdb_id: Option<u64>,
    pub title: Option<String>,
    pub original_title: Option<String>,
    pub year: Option<u32>,
    pub titles: Vec<String>,
    pub is_anime: bool,
    pub season: Option<u32>,
    pub episode: Option<u32>,
    pub stremio_id: String, // "tt123" or "tt123:1:2"
}

impl Default for StreamQuery {
    fn default() -> Self {
        Self {
            media_type: "movie".to_string(),
            imdb_id: String::new(),
            tmdb_id: None,
            title: None,
            original_title: None,
            year: None,
            titles: Vec::new(),
            is_anime: false,
            season: None,
            episode: None,
            stremio_id: String::new(),
        }
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Unified trait implemented by Stremio addons, sandboxed JS plugin repos,
/// Debrid resolvers, and built-in sources.
#[allow(dead_code)]
pub trait StreamProvider: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn kind(&self) -> &str;
    fn resolve_streams<'a>(
        &'a self,
        query: &'a StreamQuery,
    ) -> BoxFuture<'a, Result<Vec<StreamCandidate>, ApiError>>;
}

pub fn parse_stream_tags(text: &str) -> (String, u8, Option<String>, u8, Option<String>, u8, Option<String>) {
    let lc = text.to_ascii_lowercase();

    let (quality, res_rank) = if lc.contains("2160p") || lc.contains("4k") || lc.contains("uhd") {
        ("4K", 4u8)
    } else if lc.contains("1440p") || lc.contains("2k") {
        ("1440p", 3u8)
    } else if lc.contains("1080p") || lc.contains("fhd") {
        ("1080p", 2u8)
    } else if lc.contains("720p") || lc.contains("hd") {
        ("720p", 1u8)
    } else if lc.contains("480p") {
        ("480p", 0u8)
    } else {
        ("Auto", 0u8)
    };

    let has_dv = lc.contains("dolby vision")
        || lc.contains("dovi")
        || contains_word(&lc, "dv")
        || lc.contains("dvh1");
    let has_hdr10p = lc.contains("hdr10+") || lc.contains("hdr10plus");
    let has_hdr10 = lc.contains("hdr10") || contains_word(&lc, "hdr");
    let has_hlg = contains_word(&lc, "hlg");

    let (hdr_tag, hdr_rank) = if has_dv && (has_hdr10 || has_hdr10p) {
        (Some("DV / HDR10".to_string()), 4u8)
    } else if has_dv {
        (Some("DV".to_string()), 4u8)
    } else if has_hdr10p {
        (Some("HDR10+".to_string()), 3u8)
    } else if has_hdr10 {
        (Some("HDR10".to_string()), 2u8)
    } else if has_hlg {
        (Some("HLG".to_string()), 1u8)
    } else {
        (None, 0u8)
    };

    let has_atmos = lc.contains("atmos") || contains_word(&lc, "joc");
    let has_eac3 = lc.contains("eac3") || lc.contains("e-ac-3") || lc.contains("ddp") || lc.contains("dd+");
    let has_truehd = lc.contains("truehd") || lc.contains("true-hd");
    let has_dts_hd = lc.contains("dts-hd") || lc.contains("dtshd") || lc.contains("dts:x") || lc.contains("dts-x");
    let has_dts = contains_word(&lc, "dts");
    let has_ac3 = lc.contains("ac3") || lc.contains("ac-3") || contains_word(&lc, "dd5.1");
    let has_aac = contains_word(&lc, "aac");

    let (audio_tag, audio_rank) = if has_eac3 && has_atmos {
        (Some("E-AC-3 Atmos".to_string()), 5u8)
    } else if has_truehd && has_atmos {
        (Some("TrueHD Atmos".to_string()), 4u8)
    } else if has_eac3 {
        (Some("E-AC-3".to_string()), 3u8)
    } else if has_truehd {
        (Some("TrueHD".to_string()), 3u8)
    } else if has_dts_hd {
        (Some("DTS-HD".to_string()), 2u8)
    } else if has_dts {
        (Some("DTS".to_string()), 2u8)
    } else if has_ac3 {
        (Some("AC-3".to_string()), 1u8)
    } else if has_aac {
        (Some("AAC".to_string()), 1u8)
    } else if has_atmos {
        (Some("Atmos".to_string()), 4u8)
    } else {
        (None, 0u8)
    };

    let size_text = extract_size_label(text);
    (quality.to_string(), res_rank, hdr_tag, hdr_rank, audio_tag, audio_rank, size_text)
}

pub fn parse_size_gb(size_text: Option<&str>) -> Option<f64> {
    let raw = size_text?.trim();
    let mut parts = raw.split_whitespace();
    let num: f64 = parts.next()?.parse().ok()?;
    let unit = parts.next()?.to_ascii_uppercase();
    if !num.is_finite() || num <= 0.0 {
        return None;
    }
    match unit.as_str() {
        "TB" => Some(num * 1024.0),
        "GB" => Some(num),
        "MB" => Some(num / 1024.0),
        _ => None,
    }
}

pub fn parse_languages(text: &str) -> Vec<String> {
    let lc = text.to_ascii_lowercase();
    let checks: &[(&str, &[&str])] = &[
        ("English", &["english", "eng", "🇬🇧", "🇺🇸"]),
        ("Japanese", &["japanese", "jpn", "🇯🇵"]),
        ("Arabic", &["arabic", "ara", "🇸🇦", "🇦🇪"]),
        ("Spanish", &["spanish", "spa", "latino", "castellano", "🇪🇸"]),
        ("French", &["french", "fra", "fre", "vff", "truefrench", "🇫🇷"]),
        ("German", &["german", "ger", "deu", "🇩🇪"]),
        ("Hindi", &["hindi", "hin", "🇮🇳"]),
        ("Korean", &["korean", "kor", "🇰🇷"]),
        ("Italian", &["italian", "ita", "🇮🇹"]),
        ("Portuguese", &["portuguese", "por", "pt-br", "🇧🇷", "🇵🇹"]),
        ("Russian", &["russian", "rus", "🇷🇺"]),
        ("Chinese", &["chinese", "chi", "zho", "mandarin", "🇨🇳"]),
        ("Multi", &["multi", "dual audio", "dual-audio"]),
    ];
    let mut langs = Vec::new();
    for (label, tokens) in checks {
        let matched = tokens.iter().any(|tok| {
            if tok.is_ascii() && tok.len() <= 3 {
                contains_word(&lc, tok)
            } else {
                lc.contains(tok)
            }
        });
        if matched {
            langs.push((*label).to_string());
        }
    }
    langs
}

pub fn parse_seeders(text: &str) -> Option<u32> {
    // 1. Common emoji format used by Torrentio/Comet/MediaFusion: "👤 84"
    if let Some(pos) = text.find('👤') {
        let after = &text[pos + '👤'.len_utf8()..];
        let digits: String = after
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    let lc = text.to_ascii_lowercase();
    // 2. "seeders: 80" / "seeds: 80" / "s: 80"
    for marker in ["seeders:", "seeders ", "seeds:", "s:"] {
        if let Some(pos) = lc.find(marker) {
            let after = &lc[pos + marker.len()..];
            let digits: String = after
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                return Some(n);
            }
        }
    }
    // 3. "80 seeders" / "80 seeds"
    let tokens: Vec<&str> = lc.split_whitespace().collect();
    for pair in tokens.windows(2) {
        if pair[1].starts_with("seed") {
            let cleaned: String = pair[0].chars().filter(|c| c.is_ascii_digit()).collect();
            if let Ok(n) = cleaned.parse::<u32>() {
                return Some(n);
            }
        }
    }
    None
}

/// Playability-aware score weighing video/HDR/audio quality alongside seeder-to-size ratio
/// so a well-seeded 20 GB 4K DV WEB-DL beats a poorly-seeded 80 GB remux that would stall.
pub fn playability_score(s: &StreamCandidate) -> f64 {
    let quality_pts = (s.resolution_rank as f64) * 20.0
        + (s.hdr_rank as f64) * 6.0
        + (s.audio_rank as f64) * 4.0;
    let direct_bonus = if s.url.is_some() { 15.0 } else { 0.0 };
    let p2p_bonus = match (s.url.is_some(), s.seeders) {
        (true, _) => 0.0,
        (false, Some(seeders)) => {
            let size_gb = s.size_gb.unwrap_or(15.0).max(1.0);
            let ratio = (seeders as f64) / size_gb;
            let raw_seed_pts = (seeders as f64).min(200.0).sqrt() * 2.5;
            let ratio_pts = ratio.min(10.0) * 3.0;
            let stall_penalty = if seeders < 10 && size_gb >= 35.0 {
                -35.0
            } else if seeders < 5 {
                -25.0
            } else {
                0.0
            };
            raw_seed_pts + ratio_pts + stall_penalty
        }
        (false, None) => 0.0,
    };
    quality_pts + direct_bonus + p2p_bonus
}

pub fn sort_streams(streams: &mut [StreamCandidate]) {
    streams.sort_by(|a, b| {
        let sa = playability_score(a);
        let sb = playability_score(b);
        sb.partial_cmp(&sa)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.provider_order.cmp(&b.provider_order))
    });
}

/// AIOStreams-style deduplication across Stremio addons and JS plugin repos.
/// Sorts first so the highest-ranked candidate always wins on collision.
/// Deduplicates by:
/// 1) lowercase `info_hash`
/// 2) canonical URL (without query/fragment) + rounded size
/// 3) normalized release filename (when >= 16 chars)
pub fn deduplicate_streams_with_count(mut streams: Vec<StreamCandidate>) -> (Vec<StreamCandidate>, usize) {
    sort_streams(&mut streams);

    let mut seen_hashes = HashSet::new();
    let mut seen_url_size = HashSet::new();
    let mut seen_filenames = HashSet::new();
    let mut out = Vec::with_capacity(streams.len());
    let mut hidden = 0usize;

    for stream in streams {
        let hash_key = stream
            .info_hash
            .as_deref()
            .map(|h| h.trim().to_ascii_lowercase())
            .filter(|h| !h.is_empty());

        let url_size_key = stream.url.as_deref().map(|u| {
            let base = u.split('#').next().unwrap_or(u).split('?').next().unwrap_or(u).trim().to_ascii_lowercase();
            let size_bucket = stream
                .size_gb
                .map(|gb| (gb * 10.0).round() as i64)
                .unwrap_or(-1);
            format!("{base}|{size_bucket}")
        });

        let fname_key = normalized_release_key(&stream.title);

        let is_dup = hash_key.as_ref().is_some_and(|k| seen_hashes.contains(k))
            || url_size_key.as_ref().is_some_and(|k| seen_url_size.contains(k))
            || fname_key.as_ref().is_some_and(|k| seen_filenames.contains(k));

        if is_dup {
            hidden += 1;
            continue;
        }

        if let Some(k) = hash_key {
            seen_hashes.insert(k);
        }
        if let Some(k) = url_size_key {
            seen_url_size.insert(k);
        }
        if let Some(k) = fname_key {
            seen_filenames.insert(k);
        }
        out.push(stream);
    }

    (out, hidden)
}

#[allow(dead_code)]
pub fn deduplicate_streams(streams: Vec<StreamCandidate>) -> Vec<StreamCandidate> {
    deduplicate_streams_with_count(streams).0
}

fn normalized_release_key(title: &str) -> Option<String> {
    let first_line = title.lines().next().unwrap_or(title).trim();
    let cleaned: String = first_line
        .chars()
        .filter_map(|c| {
            if c.is_ascii_alphanumeric() {
                Some(c.to_ascii_lowercase())
            } else {
                None
            }
        })
        .collect();
    if cleaned.len() >= 18 {
        Some(cleaned)
    } else {
        None
    }
}

fn contains_word(haystack_lc: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack_lc[start..].find(word) {
        let abs = start + pos;
        let before_ok = abs == 0
            || !haystack_lc[..abs]
                .chars()
                .next_back()
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false);
        let after = abs + word.len();
        let after_ok = after >= haystack_lc.len()
            || !haystack_lc[after..]
                .chars()
                .next()
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false);
        if before_ok && after_ok {
            return true;
        }
        start = after;
    }
    false
}

fn extract_size_label(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let start = i;
            let mut saw_dot = false;
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && !saw_dot)) {
                if chars[i] == '.' {
                    saw_dot = true;
                }
                i += 1;
            }
            let num_end = i;
            while i < chars.len() && chars[i] == ' ' {
                i += 1;
            }
            let rest: String = chars[i..].iter().take(2).collect();
            let unit = rest.to_ascii_uppercase();
            if matches!(unit.as_str(), "GB" | "MB" | "TB") {
                let next_ok = i + 2 >= chars.len() || !chars[i + 2].is_ascii_alphabetic();
                if next_ok {
                    let num: String = chars[start..num_end].iter().collect();
                    return Some(format!("{num} {unit}"));
                }
            }
        } else {
            i += 1;
        }
    }
    None
}
