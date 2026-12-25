use serde::Serialize;

use crate::error::ApiError;

/// Maximum accepted subtitle payload size (8 MB) to prevent unbounded RAM usage.
pub const MAX_SUBTITLE_UPLOAD_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct ConvertedSubtitle {
    pub format: String,
    pub vtt: String,
    pub cue_count: usize,
}

/// Converts raw `.srt`, `.vtt`, or `.ass`/`.ssa` subtitle text into clean WebVTT
/// strictly in RAM — zero temporary files and zero subprocess spawns.
pub fn convert_to_webvtt_in_ram(filename: &str, raw: &str) -> Result<ConvertedSubtitle, ApiError> {
    if raw.len() > MAX_SUBTITLE_UPLOAD_BYTES {
        return Err(ApiError::bad_request(
            "subtitle_too_large",
            "Subtitle payload exceeds the 8 MB RAM conversion limit.",
        ));
    }

    let cleaned = raw
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");

    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return Err(ApiError::unprocessable(
            "subtitle_empty",
            "Subtitle content is empty.",
        ));
    }

    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    let (format, vtt, cue_count) = if ext == "ass"
        || ext == "ssa"
        || trimmed.contains("[Events]")
        || trimmed.contains("\nDialogue:")
        || trimmed.starts_with("Dialogue:")
    {
        let (v, n) = convert_ass_to_vtt(&cleaned);
        ("ass", v, n)
    } else if ext == "vtt" || trimmed.starts_with("WEBVTT") {
        let (v, n) = normalize_vtt(&cleaned);
        ("vtt", v, n)
    } else {
        let (v, n) = convert_srt_to_vtt(&cleaned);
        ("srt", v, n)
    };

    if cue_count == 0 {
        return Err(ApiError::unprocessable(
            "subtitle_no_cues",
            "No valid subtitle cues found in the provided file.",
        ));
    }

    Ok(ConvertedSubtitle {
        format: format.to_string(),
        vtt,
        cue_count,
    })
}

fn normalize_vtt(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len() + 16);
    let body = if let Some(stripped) = input.trim_start().strip_prefix("WEBVTT") {
        stripped
    } else {
        input
    };
    out.push_str("WEBVTT\n\n");
    out.push_str(body.trim_start());
    if !out.ends_with('\n') {
        out.push('\n');
    }
    let cues = out.lines().filter(|l| l.contains("-->")).count();
    (out, cues)
}

fn convert_srt_to_vtt(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len() + 32);
    out.push_str("WEBVTT\n\n");
    let mut cue_count = 0usize;

    for block in input.split("\n\n") {
        let lines: Vec<&str> = block
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .collect();
        if lines.is_empty() {
            continue;
        }
        let Some(time_idx) = lines.iter().position(|l| l.contains("-->")) else {
            continue;
        };
        let timing = normalize_srt_timing_line(lines[time_idx]);
        let text_lines = &lines[time_idx + 1..];
        if text_lines.is_empty() {
            continue;
        }
        out.push_str(&timing);
        out.push('\n');
        for line in text_lines {
            out.push_str(line);
            out.push('\n');
        }
        out.push('\n');
        cue_count += 1;
    }

    (out, cue_count)
}

fn normalize_srt_timing_line(line: &str) -> String {
    let Some((start, end)) = line.split_once("-->") else {
        return line.trim().to_string();
    };
    let s = start.trim().replace(',', ".");
    let e = end.trim().replace(',', ".");
    format!("{s} --> {e}")
}

fn convert_ass_to_vtt(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len() + 32);
    out.push_str("WEBVTT\n\n");
    let mut cue_count = 0usize;
    let mut in_events = false;
    let mut start_col = 1usize;
    let mut end_col = 2usize;
    let mut text_col = 9usize;
    let mut total_cols = 10usize;

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') && line.ends_with(']') {
            in_events = line.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events && !line.starts_with("Dialogue:") {
            continue;
        }
        if let Some(fmt_spec) = line.strip_prefix("Format:") {
            let cols: Vec<&str> = fmt_spec.split(',').map(str::trim).collect();
            total_cols = cols.len().max(1);
            for (idx, col) in cols.iter().enumerate() {
                if col.eq_ignore_ascii_case("Start") {
                    start_col = idx;
                } else if col.eq_ignore_ascii_case("End") {
                    end_col = idx;
                } else if col.eq_ignore_ascii_case("Text") {
                    text_col = idx;
                }
            }
            continue;
        }
        if let Some(payload) = line.strip_prefix("Dialogue:") {
            let fields: Vec<&str> = payload.splitn(total_cols, ',').collect();
            let (Some(start_raw), Some(end_raw), Some(text_raw)) = (
                fields.get(start_col),
                fields.get(end_col),
                fields.get(text_col),
            ) else {
                continue;
            };
            let Some(start) = ass_time_to_vtt(start_raw.trim()) else {
                continue;
            };
            let Some(end) = ass_time_to_vtt(end_raw.trim()) else {
                continue;
            };
            let text = clean_ass_text(text_raw);
            if text.is_empty() {
                continue;
            }
            out.push_str(&start);
            out.push_str(" --> ");
            out.push_str(&end);
            out.push('\n');
            out.push_str(&text);
            out.push_str("\n\n");
            cue_count += 1;
        }
    }

    (out, cue_count)
}

fn ass_time_to_vtt(raw: &str) -> Option<String> {
    // ASS format: H:MM:SS.cc (centiseconds)
    let mut parts = raw.split(':');
    let h: u32 = parts.next()?.trim().parse().ok()?;
    let m: u32 = parts.next()?.trim().parse().ok()?;
    let sec_part = parts.next()?.trim();
    let (s_str, frac_str) = sec_part.split_once('.').unwrap_or((sec_part, "00"));
    let s: u32 = s_str.parse().ok()?;
    let frac_digits: String = frac_str.chars().take(3).collect();
    let ms = match frac_digits.len() {
        0 => "000".to_string(),
        1 => format!("{frac_digits}00"),
        2 => format!("{frac_digits}0"),
        _ => frac_digits,
    };
    Some(format!("{h:02}:{m:02}:{s:02}.{ms}"))
}

fn clean_ass_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' => in_tag = true,
            '}' => in_tag = false,
            '\\' if !in_tag => match chars.peek().copied() {
                Some('N') | Some('n') => {
                    chars.next();
                    out.push('\n');
                }
                Some('h') => {
                    chars.next();
                    out.push(' ');
                }
                _ => out.push(c),
            },
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}
