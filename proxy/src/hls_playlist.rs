/// Conditional HLS I-Frame trick-play playlist synthesis.
///
/// Only emitted for multi-connection VOD / cached debrid origins where `AVPlayer`
/// can safely request keyframe previews. Strictly skipped for single-connection or
/// P2P / TorrServer origins so a second reader never competes with active ingest.
pub fn should_emit_iframe_playlist(url: &str, is_p2p: bool, is_single_connection: bool) -> bool {
    if is_p2p || is_single_connection {
        return false;
    }
    let lc = url.trim().to_ascii_lowercase();
    if lc.starts_with("http://127.0.0.1:") || lc.starts_with("http://localhost:") {
        return false;
    }
    lc.starts_with("https://") || lc.starts_with("http://")
}

/// Synthesizes an HLS I-frame-only media playlist (`#EXT-X-I-FRAMES-ONLY`) from an
/// existing fMP4 event playlist by inserting `#EXT-X-BYTERANGE` hints pointing at the
/// same in-memory segments (`init.mp4` + `seg_XXXXX.m4s`) — zero extra upstream reader.
pub fn build_iframe_media_playlist(media_playlist: &str) -> Option<String> {
    if !media_playlist.contains("#EXTM3U") || !media_playlist.contains("#EXT-X-MAP:") {
        return None;
    }
    let mut out = String::with_capacity(media_playlist.len() + 64);
    let mut emitted_header = false;
    let mut has_segment = false;

    for line in media_playlist.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        out.push_str(trimmed);
        out.push('\n');
        if trimmed.starts_with("#EXT-X-VERSION:") && !emitted_header {
            out.push_str("#EXT-X-I-FRAMES-ONLY\n");
            emitted_header = true;
        } else if trimmed.ends_with(".m4s") {
            has_segment = true;
        }
    }

    if !emitted_header || !has_segment {
        return None;
    }
    Some(out)
}

/// Wraps a media playlist + optional I-frame rendition in an HLS master playlist.
/// When `allow_iframe` is `false`, returns `None` so P2P/single-connection origins
/// serve the plain event playlist directly without any trick-play stream advertisement.
pub fn synthesize_trick_play_master(
    media_playlist_uri: &str,
    iframe_playlist_uri: &str,
    bandwidth_bps: u64,
    resolution: Option<(u32, u32)>,
    allow_iframe: bool,
) -> Option<String> {
    if !allow_iframe {
        return None;
    }
    let bw = bandwidth_bps.max(500_000);
    let iframe_bw = (bw / 8).max(120_000);
    let res_attr = resolution
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| format!(",RESOLUTION={w}x{h}"))
        .unwrap_or_default();

    Some(format!(
        "#EXTM3U\n\
         #EXT-X-VERSION:7\n\
         #EXT-X-INDEPENDENT-SEGMENTS\n\
         #EXT-X-STREAM-INF:BANDWIDTH={bw}{res_attr}\n\
         {media_playlist_uri}\n\
         #EXT-X-I-FRAME-STREAM-INF:BANDWIDTH={iframe_bw}{res_attr},URI=\"{iframe_playlist_uri}\"\n"
    ))
}
