use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::http_client::HttpClient;
use crate::store::{now_unix, SavedItem};
use crate::stremio::{fetch_cinemeta_meta, EpisodeInfo};
use crate::sync::watched_key;

const THIRTY_DAYS_SECS: i64 = 30 * 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpNextItem {
    pub imdb_id: String,
    pub series_name: String,
    pub poster: Option<String>,
    pub season: u32,
    pub episode: u32,
    pub episode_title: String,
    pub released_at: Option<String>,
    pub released_unix: Option<i64>,
    pub is_new_unwatched: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpNextResponse {
    pub items: Vec<UpNextItem>,
    pub badges: HashMap<String, usize>,
}

/// Computes newly aired unwatched episodes for series saved in My List.
pub async fn compute_up_next(
    http: &HttpClient,
    my_list: &[SavedItem],
    watched_ids: &[String],
    doh_enabled: bool,
    doh_url: &str,
) -> UpNextResponse {
    let now = now_unix() as i64;
    let mut items = Vec::new();
    let mut badges: HashMap<String, usize> = HashMap::new();

    for saved in my_list.iter().filter(|x| x.media_type == "series") {
        let Ok(meta) = fetch_cinemeta_meta(http, "series", &saved.imdb_id, doh_enabled, doh_url).await else {
            continue;
        };
        let (new_list, count) = pick_up_next_episodes(
            &saved.imdb_id,
            &meta.name,
            saved.poster.clone().or(meta.poster),
            &meta.episodes,
            watched_ids,
            now,
        );
        if count > 0 {
            badges.insert(saved.imdb_id.clone(), count);
        }
        items.extend(new_list);
    }

    items.sort_by_key(|a| std::cmp::Reverse(a.released_unix.unwrap_or(0)));
    UpNextResponse { items, badges }
}

pub fn pick_up_next_episodes(
    imdb_id: &str,
    series_name: &str,
    poster: Option<String>,
    episodes: &[EpisodeInfo],
    watched_ids: &[String],
    now_unix_secs: i64,
) -> (Vec<UpNextItem>, usize) {
    let cutoff = now_unix_secs - THIRTY_DAYS_SECS;
    let mut newly_aired = Vec::new();

    for ep in episodes {
        if ep.season == 0 {
            continue;
        }
        let key = watched_key(imdb_id, Some(ep.season), Some(ep.episode));
        if watched_ids.contains(&key) {
            continue;
        }
        let Some(rel_raw) = ep.released.as_deref() else {
            continue;
        };
        let Some(rel_unix) = parse_iso8601_unix(rel_raw) else {
            continue;
        };
        if rel_unix <= now_unix_secs && rel_unix >= cutoff {
            newly_aired.push(UpNextItem {
                imdb_id: imdb_id.to_string(),
                series_name: series_name.to_string(),
                poster: poster.clone(),
                season: ep.season,
                episode: ep.episode,
                episode_title: ep.title.clone(),
                released_at: Some(rel_raw.to_string()),
                released_unix: Some(rel_unix),
                is_new_unwatched: true,
            });
        }
    }

    let badge_count = newly_aired.len();
    newly_aired.sort_by_key(|a| std::cmp::Reverse(a.released_unix.unwrap_or(0)));
    (newly_aired.into_iter().take(2).collect(), badge_count)
}

/// Parses ISO-8601 / RFC3339 timestamps and `YYYY-MM-DD` dates across UTC offsets
/// (`Z`, `+HH:MM`, `-HH:MM`, `+HHMM`) into Unix seconds without external date crates.
pub fn parse_iso8601_unix(input: &str) -> Option<i64> {
    let s = input.trim();
    if s.len() < 10 {
        return None;
    }
    let date_part = &s[..10];
    let mut d_iter = date_part.split('-');
    let year: i64 = d_iter.next()?.parse().ok()?;
    let month: u32 = d_iter.next()?.parse().ok()?;
    let day: u32 = d_iter.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || !(1900..=2200).contains(&year) {
        return None;
    }
    let max_day = days_in_month(year, month);
    if day > max_day {
        return None;
    }

    let (mut hour, mut min, mut sec, mut offset_secs) = (0i64, 0i64, 0i64, 0i64);

    if s.len() > 10 {
        let rest = &s[10..];
        let time_and_tz = rest.strip_prefix('T').or_else(|| rest.strip_prefix('t')).or_else(|| rest.strip_prefix(' '))?;
        let (time_part, tz_part) = split_time_and_tz(time_and_tz);
        let mut t_iter = time_part.split(':');
        hour = t_iter.next()?.parse().ok()?;
        min = t_iter.next().unwrap_or("0").parse().ok()?;
        let sec_raw = t_iter.next().unwrap_or("0");
        sec = sec_raw.split('.').next()?.parse().ok()?;
        if !(0..=23).contains(&hour) || !(0..=59).contains(&min) || !(0..=60).contains(&sec) {
            return None;
        }
        if let Some(tz) = tz_part {
            offset_secs = parse_tz_offset(tz)?;
        }
    }

    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + min * 60 + sec - offset_secs)
}

fn split_time_and_tz(s: &str) -> (&str, Option<&str>) {
    if let Some(pos) = s.find(['Z', 'z']) {
        return (&s[..pos], Some("Z"));
    }
    if let Some(pos) = s.rfind('+') {
        return (&s[..pos], Some(&s[pos..]));
    }
    if let Some(pos) = s.rfind('-') {
        return (&s[..pos], Some(&s[pos..]));
    }
    (s, None)
}

fn parse_tz_offset(tz: &str) -> Option<i64> {
    if tz.eq_ignore_ascii_case("Z") {
        return Some(0);
    }
    let sign = if tz.starts_with('-') { -1i64 } else if tz.starts_with('+') { 1i64 } else { return None };
    let digits = &tz[1..];
    let (h, m): (i64, i64) = if let Some((hs, ms)) = digits.split_once(':') {
        (hs.parse().ok()?, ms.parse().ok()?)
    } else if digits.len() == 4 {
        (digits[..2].parse().ok()?, digits[2..].parse().ok()?)
    } else if digits.len() == 2 {
        (digits.parse().ok()?, 0)
    } else {
        return None;
    };
    if h > 23 || m > 59 {
        return None;
    }
    Some(sign * (h * 3_600 + m * 60))
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Howard Hinnant's civil-to-epoch days algorithm (1970-01-01 = day 0).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let m = month as i64;
    let d = day as i64;
    let y = year - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}
