use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::downloads::{DownloadManager, DownloadMediaHint};
use crate::ffmpeg::{spawn_remux, RemuxConfig, RemuxProcess, ToolPaths};
use crate::http_client::HttpClient;
use crate::parental::is_adult_content;
use crate::probe::{
    AudioAction, AudioStreamInfo, DynamicRange, VideoRemuxMode, VideoRemuxStrategy, VideoStreamInfo,
};
use crate::provider::{
    deduplicate_streams, parse_languages, parse_size_gb, parse_stream_tags, StreamCandidate,
};
use crate::session::wait_for_initial_hls_ring;
use crate::store::{
    default_home_shelves, make_id, normalize_home_shelves, AppStore, AudioFallbackMode,
    DownloadRecord, HomeShelfConfig, SyncQueueItem, WatchProgress,
};
use crate::stremio::EpisodeInfo;
use crate::sync::{
    build_anilist_mutation, build_trakt_scrobble_payload, merge_watch_progress, scrobble,
    should_mark_watched, ScrobbleRequest,
};
use crate::up_next::{parse_iso8601_unix, pick_up_next_episodes};

#[allow(clippy::too_many_arguments)]
fn sample_stream(
    provider: &str,
    title: &str,
    url: Option<&str>,
    hash: Option<&str>,
    size_gb: Option<f64>,
    res_rank: u8,
    hdr_rank: u8,
    audio_rank: u8,
    order: i32,
) -> StreamCandidate {
    StreamCandidate {
        provider_id: provider.to_string(),
        provider_name: provider.to_string(),
        provider_kind: "stremio_addon".to_string(),
        title: title.to_string(),
        name: String::new(),
        url: url.map(String::from),
        info_hash: hash.map(String::from),
        file_idx: None,
        seeders: None,
        sources: Vec::new(),
        headers: HashMap::new(),
        subtitles: Vec::new(),
        quality: if res_rank >= 4 { "4K" } else { "1080p" }.to_string(),
        hdr_tag: if hdr_rank >= 4 { Some("DV".to_string()) } else { None },
        audio_tag: if audio_rank >= 5 { Some("E-AC-3 Atmos".to_string()) } else { None },
        size_text: size_gb.map(|g| format!("{g:.1} GB")),
        size_gb,
        size_bytes: size_gb.map(|g| (g * 1_073_741_824.0) as u64),
        languages: parse_languages(title),
        is_hls: false,
        resolution_rank: res_rank,
        hdr_rank,
        audio_rank,
        provider_order: order,
    }
}

fn temp_test_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mkv-player-test-{label}-{}", make_id("x")));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

// --- 1. Deduplication & Filter Tag Parsing ---

#[test]
fn test_dedup_by_info_hash_keeps_highest_ranked() {
    let low = sample_stream("addon_a", "Movie 1080p", None, Some("ABCDEF1234"), Some(4.0), 2, 0, 1, 0);
    let high = sample_stream("addon_b", "Movie 2160p DV Atmos", Some("https://cdn.example/m.mkv"), Some("abcdef1234"), Some(18.0), 4, 4, 5, 1);
    let out = deduplicate_streams(vec![low, high]);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].provider_id, "addon_b");
    assert_eq!(out[0].resolution_rank, 4);
}

#[test]
fn test_dedup_by_url_and_size_and_normalized_filename() {
    let a = sample_stream(
        "p1",
        "Dune.Part.Two.2024.2160p.WEB-DL.DDP5.1.Atmos.DV.mkv",
        Some("https://cdn.example/dune.mkv?token=111"),
        None,
        Some(22.4),
        4,
        4,
        5,
        0,
    );
    let b = sample_stream(
        "p2",
        "Dune Part Two 2024 2160p WEB-DL DDP5.1 Atmos DV.mkv",
        Some("https://other.example/dune-mirror.mkv"),
        None,
        Some(22.4),
        4,
        4,
        5,
        1,
    );
    let c = sample_stream(
        "p3",
        "Short",
        Some("https://cdn.example/dune.mkv?token=222"),
        None,
        Some(22.4),
        4,
        4,
        5,
        2,
    );
    let out = deduplicate_streams(vec![a, b, c]);
    assert_eq!(out.len(), 1, "duplicates across hash/filename/url+size should collapse to 1");
}

#[test]
fn test_parse_tags_handles_missing_and_malformed_data() {
    let (q, r, hdr, hr, aud, ar, sz) = parse_stream_tags("??? [unknown] broken title");
    assert_eq!(q, "Auto");
    assert_eq!(r, 0);
    assert_eq!(hdr, None);
    assert_eq!(hr, 0);
    assert_eq!(aud, None);
    assert_eq!(ar, 0);
    assert_eq!(sz, None);
    assert_eq!(parse_size_gb(None), None);
    assert_eq!(parse_size_gb(Some("invalid")), None);
    assert!((parse_size_gb(Some("512 MB")).unwrap() - 0.5).abs() < 0.01);
    assert!((parse_size_gb(Some("1.5 TB")).unwrap() - 1536.0).abs() < 0.01);
    assert!(parse_languages("Movie 2025 English Arabic 2160p").contains(&"English".to_string()));
    assert!(parse_languages("Movie 2025 English Arabic 2160p").contains(&"Arabic".to_string()));
}

// --- 2. Trakt & AniList Scrobble Threshold & Offline Queue ---
#[test]
fn test_pick_audio_index_prefers_language_and_keeps_manual_override() {
    use crate::probe::ProbeReport;
    let audio = |idx: usize, lang: &str, is_default: bool, is_atmos: bool| AudioStreamInfo {
        stream_index: idx,
        audio_order: idx,
        codec: "eac3".to_string(),
        profile: None,
        channels: 6,
        channel_layout: None,
        sample_rate: Some(48000),
        bit_rate: None,
        language: Some(lang.to_string()),
        title: None,
        is_default,
        is_atmos,
        action: AudioAction::Copy,
        display_name: "Audio".to_string(),
    };
    let probe = ProbeReport {
        url: "http://example.test/movie.mkv".to_string(),
        format_name: Some("matroska".to_string()),
        duration_seconds: None,
        size_bytes: None,
        bit_rate: None,
        video: None,
        audio_streams: vec![
            audio(1, "eng", true, true),
            audio(2, "jpn", false, true),
            audio(3, "eng", false, false),
        ],
        subtitle_streams: vec![],
        chapters: vec![],
        warnings: vec![],
    };
    // Preferred language wins over the English default.
    assert_eq!(crate::session::pick_audio_index(&probe, None, "jpn"), Some(2));
    assert_eq!(crate::session::pick_audio_index(&probe, None, "ja"), Some(2));
    // Within the preferred language, default + Atmos E-AC-3 is preferred.
    assert_eq!(crate::session::pick_audio_index(&probe, None, "eng"), Some(1));
    assert_eq!(crate::session::pick_audio_index(&probe, None, "any"), Some(1));
    // Manual override always wins over the preferred language.
    assert_eq!(crate::session::pick_audio_index(&probe, Some(3), "jpn"), Some(3));
    // Unavailable preferred language falls back to the normal ranking.
    assert_eq!(crate::session::pick_audio_index(&probe, None, "fra"), Some(1));
}

#[test]
fn test_scrobble_threshold_and_payloads() {
    assert!(!should_mark_watched(0.0));
    assert!(!should_mark_watched(89.99));
    assert!(should_mark_watched(90.0));
    assert!(should_mark_watched(99.5));
    assert!(!should_mark_watched(f64::NAN));

    let item = SyncQueueItem {
        id: "q1".to_string(),
        target: "trakt".to_string(),
        action: "stop".to_string(),
        media_type: "series".to_string(),
        imdb_id: "tt0903747".to_string(),
        title: "Breaking Bad".to_string(),
        season: Some(1),
        episode: Some(3),
        progress_percent: 92.0,
        anilist_id: Some(12345),
        attempts: 0,
        last_error: None,
        created_at: 1000,
    };

    let trakt = build_trakt_scrobble_payload(&item);
    assert_eq!(trakt.pointer("/show/ids/imdb").and_then(|v| v.as_str()), Some("tt0903747"));
    assert_eq!(trakt.pointer("/episode/season").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(trakt.pointer("/episode/number").and_then(|v| v.as_u64()), Some(3));

    let ani = build_anilist_mutation(&item).unwrap();
    assert_eq!(ani.pointer("/variables/status").and_then(|v| v.as_str()), Some("COMPLETED"));
    assert_eq!(ani.pointer("/variables/progress").and_then(|v| v.as_u64()), Some(3));
}

#[test]
fn test_merge_watch_progress_prefers_newest() {
    let mut local = vec![WatchProgress {
        key: "tt123".to_string(),
        imdb_id: "tt123".to_string(),
        media_type: "movie".to_string(),
        title: "Movie".to_string(),
        episode_title: None,
        poster: None,
        season: None,
        episode: None,
        position_seconds: 100.0,
        duration_seconds: 1000.0,
        stream_url: None,
        updated_at: 500,
    }];
    let remote = vec![
        WatchProgress {
            key: "tt123".to_string(),
            position_seconds: 420.0,
            updated_at: 900,
            ..local[0].clone()
        },
        WatchProgress {
            key: "tt999".to_string(),
            imdb_id: "tt999".to_string(),
            position_seconds: 50.0,
            updated_at: 400,
            ..local[0].clone()
        },
    ];
    let updated = merge_watch_progress(&mut local, remote);
    assert_eq!(updated, 2);
    assert_eq!(local[0].key, "tt123");
    assert_eq!(local[0].position_seconds, 420.0);
}

#[tokio::test]
async fn test_scrobble_marks_watched_locally_at_90_percent_and_does_not_block() {
    let dir = temp_test_dir("scrobble");
    let store = AppStore::load_from_path(dir.join("state.json"));
    store
        .update(|s| {
            s.continue_watching.push(WatchProgress {
                key: "tt0903747:1:1".to_string(),
                imdb_id: "tt0903747".to_string(),
                media_type: "series".to_string(),
                title: "Breaking Bad".to_string(),
                episode_title: None,
                poster: None,
                season: Some(1),
                episode: Some(1),
                position_seconds: 3000.0,
                duration_seconds: 3500.0,
                stream_url: None,
                updated_at: 100,
            });
            Ok(())
        })
        .await
        .unwrap();

    let http = HttpClient::new();
    let outcome = scrobble(
        &http,
        &store,
        ScrobbleRequest {
            action: "stop".to_string(),
            media_type: "series".to_string(),
            imdb_id: "tt0903747".to_string(),
            title: "Breaking Bad".to_string(),
            season: Some(1),
            episode: Some(1),
            progress_percent: 91.5,
            anilist_id: None,
        },
    )
    .await
    .unwrap();

    assert!(outcome.marked_watched_local);
    let watched = store.read(|s| s.watched_ids.clone()).await;
    assert!(watched.contains(&"tt0903747:1:1".to_string()));
    let cw = store.read(|s| s.continue_watching.clone()).await;
    assert!(cw.is_empty(), "watched episode should be cleared from Continue Watching");

    let _ = std::fs::remove_dir_all(dir);
}

// --- 3. Up Next Air-Date Parsing Across Timezones ---

#[test]
fn test_iso8601_parsing_timezones_and_invalid() {
    let utc = parse_iso8601_unix("2026-12-19T12:00:00Z").unwrap();
    let dubai = parse_iso8601_unix("2026-12-19T16:00:00+04:00").unwrap();
    let la = parse_iso8601_unix("2026-12-19T04:00:00-08:00").unwrap();
    assert_eq!(utc, dubai, "+04:00 should normalize to same UTC instant");
    assert_eq!(utc, la, "-08:00 should normalize to same UTC instant");

    assert!(parse_iso8601_unix("2024-02-29").is_some(), "leap year date valid");
    assert!(parse_iso8601_unix("2025-02-29").is_none(), "non-leap year invalid");
    assert!(parse_iso8601_unix("").is_none());
    assert!(parse_iso8601_unix("TBA").is_none());
    assert!(parse_iso8601_unix("2026-13-01T00:00:00Z").is_none());
}

#[test]
fn test_pick_up_next_episodes_filters_watched_future_and_missing() {
    let now = parse_iso8601_unix("2026-12-19T12:00:00Z").unwrap();
    let eps = vec![
        EpisodeInfo { id: "1".into(), title: "Watched".into(), season: 1, episode: 1, overview: None, thumbnail: None, released: Some("2026-12-10T00:00:00Z".into()) },
        EpisodeInfo { id: "2".into(), title: "New Unwatched".into(), season: 1, episode: 2, overview: None, thumbnail: None, released: Some("2026-12-17T08:00:00+04:00".into()) },
        EpisodeInfo { id: "3".into(), title: "Future".into(), season: 1, episode: 3, overview: None, thumbnail: None, released: Some("2026-12-26T00:00:00Z".into()) },
        EpisodeInfo { id: "4".into(), title: "Missing Date".into(), season: 1, episode: 4, overview: None, thumbnail: None, released: None },
        EpisodeInfo { id: "5".into(), title: "Old".into(), season: 1, episode: 5, overview: None, thumbnail: None, released: Some("2025-01-01T00:00:00Z".into()) },
    ];
    let watched = vec!["tt100:1:1".to_string()];
    let (items, badge) = pick_up_next_episodes("tt100", "Show", None, &eps, &watched, now);
    assert_eq!(badge, 1);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].episode, 2);
}

// --- 4. Parental Filter & Home Shelf Recovery ---

#[test]
fn test_parental_filter() {
    assert!(is_adult_content("Some Show 18+", None, &[]));
    assert!(is_adult_content("Clean Title", Some("An explicit NC-17 film"), &[]));
    assert!(is_adult_content("Anime", None, &["Action".into(), "Hentai".into()]));
    assert!(!is_adult_content("Dune: Part Two", Some("Sci-fi epic"), &["Sci-Fi".into(), "Adventure".into()]));
}

#[test]
fn test_store_recovers_from_corrupt_json_and_empty_shelves() {
    let dir = temp_test_dir("corrupt");
    let state_path = dir.join("state.json");
    std::fs::write(&state_path, "{ not valid json !!!").unwrap();

    let store = AppStore::load_from_path(state_path.clone());
    let backup = dir.join("state.json.corrupt");
    assert!(backup.exists(), "corrupt config should be backed up");

    let mut shelves = vec![HomeShelfConfig {
        id: "anime".to_string(),
        title: "Anime".to_string(),
        visible: false,
        order: 0,
    }];
    normalize_home_shelves(&mut shelves);
    assert_eq!(shelves.len(), default_home_shelves().len(), "missing default shelves should be restored");
    assert_eq!(shelves[0].id, "anime", "custom order preserved");
    assert!(!shelves[0].visible, "visibility toggle preserved");

    let mut empty = Vec::new();
    normalize_home_shelves(&mut empty);
    assert_eq!(empty.len(), default_home_shelves().len());

    drop(store);
    let _ = std::fs::remove_dir_all(dir);
}

// --- 5. Night Mode DRC Preserves Zero-Copy Video / DV ---

#[tokio::test]
async fn test_night_mode_keeps_video_copy_and_dvh1_intact() {
    let dir = temp_test_dir("nightmode");
    let tools = ToolPaths {
        ffmpeg: Some(PathBuf::from("/usr/bin/true")),
        ffprobe: Some(PathBuf::from("/usr/bin/true")),
        dovi_tool: None,
        dovi_rpu_available: true,
        ffmpeg_version: None,
    };
    let video = VideoStreamInfo {
        stream_index: 0,
        codec: "hevc".to_string(),
        profile: Some("Main 10".to_string()),
        codec_tag: Some("dvh1".to_string()),
        width: 3840,
        height: 2160,
        pix_fmt: Some("yuv420p10le".to_string()),
        frame_rate: Some("23.976".to_string()),
        color_space: None,
        color_transfer: Some("smpte2084".to_string()),
        color_primaries: Some("bt2020".to_string()),
        dynamic_range: DynamicRange::DolbyVision,
        dolby_vision: None,
        remux_strategy: VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyDvDvh1,
            tag: Some("dvh1".to_string()),
            note: "DV".to_string(),
        },
    };
    let audio = AudioStreamInfo {
        stream_index: 1,
        audio_order: 0,
        codec: "eac3".to_string(),
        profile: Some("Dolby Digital Plus + Dolby Atmos".to_string()),
        channels: 6,
        channel_layout: Some("5.1".to_string()),
        sample_rate: Some(48000),
        bit_rate: Some(768000),
        language: Some("eng".to_string()),
        title: None,
        is_default: true,
        is_atmos: true,
        action: AudioAction::Copy,
        display_name: "ENG E-AC-3 Atmos".to_string(),
    };

    // Normal mode: both video and E-AC-3 Atmos are stream-copied.
    let mut normal = spawn_remux(
        &tools,
        RemuxConfig {
            url: "https://example.com/movie.mkv",
            headers: &HashMap::new(),
            output: crate::ffmpeg::RemuxOutput::Disk(&dir),
            seek_seconds: 0.0,
            video: &video,
            audio: Some(&audio),
            audio_fallback: &AudioFallbackMode::Eac3,
            night_mode: false,
            convert_dv_p7: false,
            dovi_rpu_available: true,
            audio_offset_ms: 0,
        },
    )
    .unwrap();
    assert!(normal.command_summary.contains("-c:v copy"));
    assert!(normal.command_summary.contains("-tag:v dvh1"));
    assert!(normal.command_summary.contains("-c:a copy"));
    assert!(!normal.command_summary.contains("acompressor"));
    normal.kill_all().await;

    // Night Mode DRC: audio uses acompressor+loudnorm, video remains `-c:v copy -tag:v dvh1`!
    let mut drc = spawn_remux(
        &tools,
        RemuxConfig {
            url: "https://example.com/movie.mkv",
            headers: &HashMap::new(),
            output: crate::ffmpeg::RemuxOutput::Disk(&dir),
            seek_seconds: 0.0,
            video: &video,
            audio: Some(&audio),
            audio_fallback: &AudioFallbackMode::Eac3,
            night_mode: true,
            convert_dv_p7: false,
            dovi_rpu_available: true,
            audio_offset_ms: 0,
        },
    )
    .unwrap();
    assert!(drc.command_summary.contains("-c:v copy"));
    assert!(drc.command_summary.contains("-tag:v dvh1"));
    assert!(!drc.command_summary.contains("-vf "));
    assert!(drc.command_summary.contains("acompressor"));
    assert!(drc.command_summary.contains("-c:a eac3"));
    drc.kill_all().await;

    let _ = std::fs::remove_dir_all(dir);
}

// --- 6. Failure & Edge-Case Verification (no zombies, clean temp dirs) ---

#[tokio::test]
async fn test_remux_nonzero_exit_fails_cleanly_and_cleans_process() {
    let dir = temp_test_dir("fail-exit");
    let log_path = dir.join("ffmpeg.log");
    let mut cmd = Command::new("/bin/sh");
    cmd.args(["-c", "echo 'upstream 404 not found' >&2; exit 1"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&log_path).unwrap());
    let child = cmd.spawn().unwrap();
    let mut proc = RemuxProcess::new_for_test(child, Some(log_path), "mock-fail");
    let ring = crate::hls_ring::HlsRingBuffer::new(crate::hls_ring::RingConfig::default());

    let err = wait_for_initial_hls_ring(&ring, &mut proc, Duration::from_secs(3))
        .await
        .expect_err("non-zero exit must error");
    assert_eq!(err.code, "ffmpeg_failed");
    assert!(err.message.contains("upstream 404 not found"), "stderr tail surfaced: {}", err.message);
    proc.kill_all().await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_remux_stall_times_out_and_kills_child() {
    let dir = temp_test_dir("fail-stall");
    let log_path = dir.join("ffmpeg.log");
    let child = Command::new("/bin/sleep")
        .arg("30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let pid = child.id().expect("child has pid");
    let mut proc = RemuxProcess::new_for_test(child, Some(log_path), "mock-stall");
    let ring = crate::hls_ring::HlsRingBuffer::new(crate::hls_ring::RingConfig::default());

    let err = wait_for_initial_hls_ring(&ring, &mut proc, Duration::from_millis(350))
        .await
        .expect_err("stalled ffmpeg must time out");
    assert_eq!(err.code, "remux_startup_timeout");

    proc.kill_all().await;
    // Verify process is actually gone (no zombie/orphan left behind).
    let status = Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .unwrap();
    assert!(!status.success(), "stalled child pid {pid} should be terminated and reaped");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_offline_subtitle_bundling_fails_gracefully_keeping_video() {
    let dir = temp_test_dir("sub-bundle");
    let video_path = dir.join("sample.mkv");
    std::fs::write(&video_path, b"video-bytes").unwrap();

    let store = AppStore::load_from_path(dir.join("state.json"));
    let mgr = DownloadManager::new(
        store,
        HttpClient::new(),
        ToolPaths {
            ffmpeg: None,
            ffprobe: None,
            dovi_tool: None,
            dovi_rpu_available: false,
            ffmpeg_version: None,
        },
    );
    let rec = DownloadRecord {
        id: "dl_test".to_string(),
        title: "Sample".to_string(),
        url: "https://example.com/sample.mkv".to_string(),
        headers: HashMap::new(),
        mode: "direct".to_string(),
        output_path: video_path.display().to_string(),
        subtitle_paths: Vec::new(),
        status: "completed".to_string(),
        downloaded_bytes: 11,
        total_bytes: Some(11),
        progress: 1.0,
        error: None,
        imdb_id: None,
        media_type: None,
        season: None,
        episode: None,
        series_id: None,
        series_title: None,
        poster: None,
        year: None,
        group_id: None,
        created_at: 1000,
    };

    let bundled = mgr
        .bundle_subtitles_best_effort(
            &rec,
            &DownloadMediaHint {
                imdb_id: Some("tt0133093".to_string()),
                media_type: Some("movie".to_string()),
                season: None,
                episode: None,
                ..Default::default()
            },
        )
        .await;
    assert!(bundled.is_empty());
    assert!(video_path.exists(), "downloaded video must remain intact when no subtitle addon matches");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn test_hls_rewrite_preserves_map_and_byterange() {
    let sample = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"stream.mp4\",BYTERANGE=\"720@0\"\n#EXTINF:4.0,\n#EXT-X-BYTERANGE:1024@720\nstream.mp4\n#EXT-X-ENDLIST";
    let rewritten = crate::hls_proxy::rewrite_m3u8(
        sample,
        "https://cdn.example/atmos/playlist.m3u8",
        "http://127.0.0.1:11480",
        &HashMap::new(),
    );
    assert!(rewritten.contains("BYTERANGE=\"720@0\""));
    assert!(rewritten.contains("#EXT-X-BYTERANGE:1024@720"));
    assert!(rewritten.contains("http://127.0.0.1:11480/hls-proxy?url=https%3A%2F%2Fcdn.example%2Fatmos%2Fstream.mp4"));
    assert!(rewritten.contains("#EXT-X-ENDLIST"));
}

#[test]
fn test_hls_rewrite_all_uri_types_and_headers() {
    let sample = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"keys/enc.key\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Eng\",URI=\"audio/eng.m3u8\"\n#EXT-X-MAP:URI=\"video/init.mp4\"\n#EXTINF:4.0,\nvideo/seg0.m4s\nhttps://other.cdn/abs/seg1.m4s\n";
    let mut hdrs = HashMap::new();
    hdrs.insert("Referer".to_string(), "https://origin.example/".to_string());
    hdrs.insert("Cookie".to_string(), "sid=secret".to_string());
    let rewritten = crate::hls_proxy::rewrite_m3u8(
        sample,
        "https://cdn.example/master/playlist.m3u8",
        "http://127.0.0.1:11480",
        &hdrs,
    );
    assert!(rewritten.contains("https%3A%2F%2Fcdn.example%2Fmaster%2Fkeys%2Fenc.key"));
    assert!(rewritten.contains("https%3A%2F%2Fcdn.example%2Fmaster%2Faudio%2Feng.m3u8"));
    assert!(rewritten.contains("https%3A%2F%2Fcdn.example%2Fmaster%2Fvideo%2Finit.mp4"));
    assert!(rewritten.contains("https%3A%2F%2Fcdn.example%2Fmaster%2Fvideo%2Fseg0.m4s"));
    assert!(rewritten.contains("https%3A%2F%2Fother.cdn%2Fabs%2Fseg1.m4s"));
    assert!(rewritten.contains("&headers="));
}

#[tokio::test]
async fn test_hls_proxy_injects_custom_headers_to_upstream() {
    use axum::{extract::State, http::HeaderMap, routing::get, Router};
    let captured = std::sync::Arc::new(tokio::sync::Mutex::new(HashMap::<String, String>::new()));
    let cap_clone = captured.clone();
    let app = Router::new()
        .route(
            "/seg.m4s",
            get(|State(cap): State<std::sync::Arc<tokio::sync::Mutex<HashMap<String, String>>>>, hdrs: HeaderMap| async move {
                let mut g = cap.lock().await;
                for (k, v) in &hdrs {
                    if let Ok(vs) = v.to_str() {
                        g.insert(k.to_string(), vs.to_string());
                    }
                }
                "ok-bytes"
            }),
        )
        .with_state(cap_clone);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let mut hdrs = HashMap::new();
    hdrs.insert("Referer".to_string(), "https://ref.example/".to_string());
    hdrs.insert("User-Agent".to_string(), "PrismTestAgent/1.0".to_string());
    hdrs.insert("Cookie".to_string(), "tok=xyz".to_string());

    let resp = crate::hls_proxy::proxy_stream_url(
        &HttpClient::new(),
        "http://127.0.0.1:11480",
        &format!("http://127.0.0.1:{port}/seg.m4s"),
        &hdrs,
        &axum::http::HeaderMap::new(),
        false,
        "",
    )
    .await
    .expect("proxy_stream_url must succeed");
    assert_eq!(resp.status(), axum::http::StatusCode::OK);
    let seen = captured.lock().await;
    assert_eq!(seen.get("referer").map(String::as_str), Some("https://ref.example/"));
    assert_eq!(seen.get("user-agent").map(String::as_str), Some("PrismTestAgent/1.0"));
    assert_eq!(seen.get("cookie").map(String::as_str), Some("tok=xyz"));
    srv.abort();
}

#[test]
fn test_repo_json_valid_partial_and_malformed() {
    let valid = serde_json::json!({
        "name": "Vyse Demo Repo",
        "plugins": [
            { "id": "alpha", "name": "Alpha", "version": "1", "note": "Movies", "types": ["movie", "tv"], "url": "plugins/alpha.js" },
            { "id": "broken_no_url", "name": "Skip Me" },
            { "id": "bad_scheme", "name": "Skip JS", "url": "javascript:alert(1)" }
        ]
    });
    let repo = crate::plugins::parse_plugin_repo_json("https://example.com/repo.json", &valid, 0).unwrap();
    assert_eq!(repo.format, "vysetv_repo");
    assert_eq!(repo.plugins.len(), 1);
    assert_eq!(repo.plugins[0].script_url, "https://example.com/plugins/alpha.js");

    let scraper = serde_json::json!({
        "name": "Scrapers",
        "scrapers": [
            { "id": "s1", "name": "S1", "version": "1.0.0", "filename": "providers/s1.js", "supportedTypes": ["movie"], "enabled": false }
        ]
    });
    let srepo = crate::plugins::parse_plugin_repo_json("https://example.com/manifest.json", &scraper, 1).unwrap();
    assert_eq!(srepo.format, "scraper_manifest");
    assert_eq!(srepo.plugins.len(), 1);
    assert!(!srepo.plugins[0].enabled);

    let malformed = serde_json::json!({ "hello": "world" });
    assert!(crate::plugins::parse_plugin_repo_json("https://example.com/bad.json", &malformed, 0).is_err());
}

#[test]
fn test_ssrf_blocks_loopback_private_and_non_http() {
    for blocked in [
        "http://127.0.0.1/secret",
        "http://localhost:8080/api",
        "http://[::1]/admin",
        "http://192.168.1.1/router",
        "http://10.0.0.1/internal",
        "http://172.16.5.4/meta",
        "http://169.254.169.254/latest/meta-data",
        "file:///etc/passwd",
    ] {
        assert!(
            crate::http_client::validate_public_url(blocked).is_err(),
            "SSRF guard MUST block {blocked}"
        );
    }
    assert!(crate::http_client::validate_public_url("https://example.com/ok").is_ok());
}

#[tokio::test]
async fn test_quickjs_sandbox_blocks_ssrf() {
    let ssrf_script = r#"
        async function getStreams(q) {
            const r1 = await http("http://127.0.0.1:1/a");
            const r2 = await http("http://localhost:1/b");
            const r3 = await http("http://192.168.1.1/c");
            const r4 = await http("http://10.0.0.1/d");
            const r5 = await http("http://[::1]/e");
            const blocked = [r1, r2, r3, r4, r5].every(r => r.status === 0 && Boolean(r.error));
            return [{ title: blocked ? "ALL_BLOCKED" : "LEAKED", url: "https://cdn.example/v.mkv" }];
        }
    "#;
    let out = crate::plugins::run_sandboxed_plugin(
        HttpClient::new(),
        ssrf_script.to_string(),
        crate::provider::StreamQuery::default(),
        Duration::from_secs(3),
    )
    .await
    .expect("plugin returns blocked statuses without crashing");
    assert!(out.raw_json.contains("ALL_BLOCKED"), "SSRF failed: {}", out.raw_json);
}

#[tokio::test]
async fn test_quickjs_sandbox_aborts_infinite_loop() {
    let loop_script = "function getStreams(q) { while (true) {} return []; }";
    let err = crate::plugins::run_sandboxed_plugin(
        HttpClient::new(),
        loop_script.to_string(),
        crate::provider::StreamQuery::default(),
        Duration::from_millis(250),
    )
    .await;
    assert!(err.is_err(), "infinite loop must abort cleanly on timeout");
}

#[test]
fn test_ffmpeg_header_formatting_and_redaction() {
    let mut hdrs = HashMap::new();
    hdrs.insert("Referer".to_string(), "https://origin.example/".to_string());
    hdrs.insert("Cookie".to_string(), "session=supersecret".to_string());
    hdrs.insert("Authorization".to_string(), "Bearer tok_123".to_string());

    let formatted = crate::ffmpeg::format_ffmpeg_headers(&hdrs).unwrap();
    assert!(formatted.contains("Referer: https://origin.example/\r\n"));
    assert!(formatted.contains("Cookie: session=supersecret\r\n"));

    let redacted = crate::ffmpeg::redact_ffmpeg_headers(&formatted);
    assert!(redacted.contains("Cookie: [REDACTED]"));
    assert!(redacted.contains("Authorization: [REDACTED]"));
    assert!(!redacted.contains("supersecret"));
    assert!(!redacted.contains("tok_123"));
}

#[tokio::test]
async fn test_async_quickjs_plugin_resolves_promise() {
    let script = r#"
        async function getStreams(q) {
            console.log("Resolving", q.imdbId, q.tmdbId);
            const label = await Promise.resolve("4K DV Atmos " + q.imdbId);
            return [{ title: label, server: "AsyncMock", url: "https://cdn.example/video.mkv" }];
        }
    "#
    .to_string();
    let out = crate::plugins::run_sandboxed_plugin(
        HttpClient::new(),
        script,
        crate::provider::StreamQuery {
            media_type: "movie".to_string(),
            imdb_id: "tt15239678".to_string(),
            tmdb_id: Some(693134),
            title: Some("Dune: Part Two".to_string()),
            stremio_id: "tt15239678".to_string(),
            ..Default::default()
        },
        Duration::from_secs(3),
    )
    .await
    .expect("async plugin must resolve");
    assert!(out.raw_json.contains("4K DV Atmos tt15239678"));
    assert!(out.raw_json.contains("https://cdn.example/video.mkv"));
    assert!(out.logs.iter().any(|l| l.contains("tt15239678")));
}

#[test]
fn test_tmdb_catalog_parser_extracts_images_and_rating() {
    let sample = serde_json::json!({
        "results": [{
            "id": 693134,
            "title": "Dune: Part Two",
            "poster_path": "/1pdfLvkbY9ohJlCjQH2CZjjYVvJ.jpg",
            "backdrop_path": "/xOMo8BRK7PfcJv9JCnx7s5hj0PX.jpg",
            "release_date": "2024-02-27",
            "vote_average": 8.32,
            "overview": "Follow the mythic journey of Paul Atreides."
        }]
    });
    let items = crate::tmdb::parse_tmdb_catalog_items(&sample, "movie");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "tmdb:693134");
    assert_eq!(items[0].year.as_deref(), Some("2024"));
    assert_eq!(items[0].rating.as_deref(), Some("8.3"));
    assert!(items[0].poster.as_deref().unwrap().contains("image.tmdb.org/t/p/w500"));
}

#[test]
fn test_normalize_repo_url_vysetv_schemes() {
    assert_eq!(
        crate::plugins::normalize_repo_url("vyse://plugin?repo=https%3A%2F%2Fexample.com%2Frepo.json"),
        "https://example.com/repo.json"
    );
    assert_eq!(
        crate::plugins::normalize_repo_url("vysetv://plugin?url=https%3A%2F%2Fexample.com%2Flist.json"),
        "https://example.com/list.json"
    );
    assert_eq!(
        crate::plugins::normalize_repo_url("https://github.com/acme/plugins/blob/main/repo.json"),
        "https://raw.githubusercontent.com/acme/plugins/main/repo.json"
    );
    assert_eq!(
        crate::plugins::normalize_repo_url("https://github.com/acme/plugins"),
        "https://raw.githubusercontent.com/acme/plugins/HEAD/repo.json"
    );
}

#[tokio::test]
async fn test_ssrf_blocks_302_redirect_to_loopback() {
    use axum::{http::header, http::StatusCode, response::IntoResponse, routing::get, Router};

    let app = Router::new().route(
        "/start",
        get(|| async {
            (
                StatusCode::FOUND,
                [(header::LOCATION, "http://127.0.0.1:9/secret")],
                "",
            )
                .into_response()
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let http = HttpClient::new();
    let err = http
        .plugin_fetch_with_validators(
            "GET",
            &format!("http://127.0.0.1:{port}/start"),
            &HashMap::new(),
            None,
            Duration::from_secs(3),
            |u| url::Url::parse(u).map_err(|_| crate::error::ApiError::bad_request("invalid_url", "bad")),
            crate::http_client::validate_public_url,
        )
        .await
        .expect_err("302 redirect to 127.0.0.1 MUST be blocked by SSRF guard");
    assert_eq!(err.code, "blocked_private_ip", "unexpected error: {} ({})", err.code, err.message);
    srv.abort();
}

#[tokio::test]
async fn test_vysetv_globals_single_object_and_aliases() {
    let script = r#"
        module.exports.getStreams = async function(tmdbId, type) {
            console.log("CJS args:", tmdbId, type, arguments.length);
            const u = new URL("/watch?k=v&lang=en", "https://media.example");
            const b = atob(btoa("ok"));
            const html = "<div><a class='item' href='/p/1'>" + unescapeHtml("The Matrix &amp; Reloaded") + "</a></div>";
            const doc = parseHtml(html);
            const text = doc.selectFirst("a.item").text();
            const picked = bestMatch([
                { title: "Unrelated Film 2020" },
                { title: "The Matrix 1999" }
            ], { title: "The Matrix", year: 1999 }, x => x.title);
            const searched = await searchBest(
                { title: "The Matrix", year: 1999, isTv: false, titles: ["The Matrix"] },
                async function(qStr) { return qStr.includes("Matrix") ? [{ title: "The Matrix (1999)" }] : []; },
                x => x.title
            );
            if (u.searchParams.get("lang") !== "en" || b !== "ok" || !text.includes("&") || !picked || !searched) {
                throw new Error("VyseTV helper mismatch");
            }
            return {
                link: "https://cdn.example/matrix.mkv",
                quality: 2160,
                server: "MockCJS",
                subtitles: [{ file: "https://subs.example/en.srt", lang: "en" }]
            };
        };
    "#;
    let query = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt0133093".to_string(),
        tmdb_id: Some(603),
        title: Some("The Matrix".to_string()),
        year: Some(1999),
        titles: vec!["The Matrix".to_string()],
        stremio_id: "tt0133093".to_string(),
        ..Default::default()
    };
    let out = crate::plugins::run_sandboxed_plugin(HttpClient::new(), script.to_string(), query, Duration::from_secs(4))
        .await
        .expect("VyseTV globals script should succeed");
    let (raw, normalized) = crate::plugins::normalize_plugin_streams(&out.raw_json, "r1", "Repo", "Plugin", 0)
        .expect("normalize should accept single object and link alias");
    assert_eq!(raw, 1);
    assert_eq!(normalized.len(), 1);
    assert_eq!(normalized[0].url.as_deref(), Some("https://cdn.example/matrix.mkv"));
    assert_eq!(normalized[0].quality, "4K");
    assert_eq!(normalized[0].subtitles.len(), 1);
    assert_eq!(normalized[0].subtitles[0].language, "en");
    assert!(out.logs.iter().any(|l| l.contains("CJS args: 603 movie 2")));
}

#[tokio::test]
async fn test_plugin_diagnostic_preserves_logs_on_js_error() {
    use axum::{routing::get, Router};

    let app = Router::new().route(
        "/crash.js",
        get(|| async {
            r#"
            async function getStreams(q) {
                console.log("step-before-crash");
                throw new Error("intentional boom");
            }
            "#
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let repo = crate::store::PluginRepo {
        id: "r_crash".to_string(),
        repo_url: format!("http://127.0.0.1:{port}/repo.json"),
        name: "CrashRepo".to_string(),
        description: String::new(),
        enabled: true,
        order: 0,
        format: "vysetv_repo".to_string(),
        plugins: vec![],
        last_status: None,
        last_error: None,
        last_refreshed_unix: None,
    };
    let plugin = crate::store::PluginEntry {
        id: "p_crash".to_string(),
        name: "CrashPlugin".to_string(),
        version: "1".to_string(),
        description: String::new(),
        script_url: format!("http://127.0.0.1:{port}/crash.js"),
        media_types: vec!["movie".to_string()],
        enabled: true,
        last_status: None,
        last_error: None,
        last_logs: vec![],
        last_run_unix: None,
    };

    let diag = crate::plugins::run_plugin_diagnostic(
        &HttpClient::new(),
        &repo,
        &plugin,
        &crate::provider::StreamQuery::default(),
        true,
    )
    .await;
    assert_eq!(diag.status, "js_error");
    assert!(diag.error.as_deref().unwrap_or("").contains("intentional boom"));
    assert!(diag.logs.iter().any(|l| l.contains("step-before-crash")));
    srv.abort();
}

#[tokio::test]
async fn test_e2e_mock_vysetv_plugin_and_hls_proxy() {
    use axum::{extract::State, http::HeaderMap, http::StatusCode, response::IntoResponse, routing::get, Router};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let seen_referers: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{port}");
    let origin_for_plugin = origin.clone();

    let app = Router::new()
        .route(
            "/repo.json",
            get(|| async {
                axum::Json(serde_json::json!({
                    "name": "Mock VyseTV Repo",
                    "plugins": [{
                        "id": "mock_hls",
                        "name": "Mock HLS",
                        "version": 1,
                        "types": ["movie"],
                        "url": "scripts/mock_plugin.js"
                    }]
                }))
            }),
        )
        .route(
            "/scripts/mock_plugin.js",
            get(move || {
                let base = origin_for_plugin.clone();
                async move {
                    format!(
                        r#"
                        async function getStreams(q) {{
                            console.log("Looking up", q.title, q.imdbId);
                            const resp = await http("{base}/catalog.html");
                            const doc = parseHtml(resp.text);
                            const items = doc.select("a.movie").map(a => ({{ title: a.text(), href: a.attr("href") }}));
                            const hit = await searchBest(q, async function() {{ return items; }}, x => x.title);
                            if (!hit) return [];
                            return [{{
                                url: "{base}" + hit.href,
                                type: "hls",
                                quality: "2160p",
                                server: "MockCDN",
                                headers: {{ "Referer": "https://mock.ref/" }}
                            }}];
                        }}
                        "#
                    )
                }
            }),
        )
        .route(
            "/catalog.html",
            get(|| async {
                "<html><body><a class=\"movie\" href=\"/hls/master.m3u8\">Dune Part Two (2024)</a></body></html>"
            }),
        )
        .route(
            "/hls/master.m3u8",
            get(|State(refs): State<Arc<Mutex<Vec<String>>>>, headers: HeaderMap| async move {
                if let Some(r) = headers.get("referer").and_then(|v| v.to_str().ok()) {
                    refs.lock().await.push(r.to_string());
                }
                (
                    StatusCode::OK,
                    [("content-type", "application/vnd.apple.mpegurl")],
                    "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXT-X-KEY:METHOD=AES-128,URI=\"key.bin\"\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",NAME=\"Eng\",URI=\"audio.m3u8\"\n#EXTINF:4.0,\nseg0.m4s\n",
                )
                    .into_response()
            }),
        )
        .with_state(seen_referers.clone());

    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = HttpClient::new();

    // 1. Fetch & parse repo.json
    let repo_url = format!("{origin}/repo.json");
    let repo_json: serde_json::Value = reqwest::get(&repo_url).await.unwrap().json().await.unwrap();
    let repo = crate::plugins::parse_plugin_repo_json(&repo_url, &repo_json, 0).unwrap();
    assert_eq!(repo.format, "vysetv_repo");
    assert_eq!(repo.plugins.len(), 1);
    assert_eq!(repo.plugins[0].script_url, format!("{origin}/scripts/mock_plugin.js"));

    // 2. Execute JS plugin in rquickjs sandbox with diagnostics
    let query = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt15239678".to_string(),
        tmdb_id: Some(693134),
        title: Some("Dune: Part Two".to_string()),
        year: Some(2024),
        titles: vec!["Dune: Part Two".to_string()],
        stremio_id: "tt15239678".to_string(),
        ..Default::default()
    };
    let diag = crate::plugins::run_plugin_diagnostic(&http, &repo, &repo.plugins[0], &query, true).await;
    assert_eq!(diag.status, "ready", "plugin failed: {:?}", diag.error);
    assert_eq!(diag.raw_count, 1);
    assert_eq!(diag.normalized_count, 1);
    assert!(diag.logs.iter().any(|l| l.contains("Dune: Part Two")));
    let stream = &diag.streams[0];
    assert!(stream.is_hls);
    assert_eq!(stream.headers.get("Referer").map(String::as_str), Some("https://mock.ref/"));

    // 3. Proxy returned HLS playlist through hls_proxy and verify URI rewrites + Referer injection
    let resp = crate::hls_proxy::proxy_stream_url(
        &http,
        "http://127.0.0.1:11480",
        stream.url.as_deref().unwrap(),
        &stream.headers,
        &HeaderMap::new(),
        false,
        "",
    )
    .await
    .expect("HLS proxy must succeed");
    assert_eq!(resp.status(), StatusCode::OK);
    let body = axum::body::to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    let playlist = String::from_utf8(body.to_vec()).unwrap();
    assert!(playlist.contains("/hls-proxy?url="));
    assert!(playlist.contains("init.mp4"));
    assert!(playlist.contains("key.bin"));
    assert!(playlist.contains("audio.m3u8"));
    assert!(playlist.contains("seg0.m4s"));
    assert_eq!(
        seen_referers.lock().await.first().map(String::as_str),
        Some("https://mock.ref/")
    );
    srv.abort();
}

#[tokio::test]
async fn test_scraper_require_cheerio_axios_and_crypto_random_values() {
    use axum::{routing::get, Router};

    let app = Router::new().route(
        "/page",
        get(|| async {
            "<div class='card'><a href='https://cdn.example/cheerio.mkv'>Movie 1080p</a></div>"
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let script = format!(
        r#"
        const cheerio = require("cheerio");
        const axios = require("axios");
        module.exports.getStreams = async function(tmdbId, type) {{
            const rnd = new Uint8Array(4);
            crypto.getRandomValues(rnd);
            const res = await axios.get("http://127.0.0.1:{port}/page");
            const $ = cheerio.load(res.data);
            const link = $("div.card a").first().attr("href");
            const label = $("div.card a").first().text();
            return [{{ name: "ScraperShim", title: label, url: link, quality: "1080p" }}];
        }};
        "#
    );

    let repo = crate::store::PluginRepo {
        id: "r_shim".to_string(),
        repo_url: format!("http://127.0.0.1:{port}/manifest.json"),
        name: "ShimRepo".to_string(),
        description: String::new(),
        enabled: true,
        order: 0,
        format: "scraper_manifest".to_string(),
        plugins: vec![],
        last_status: None,
        last_error: None,
        last_refreshed_unix: None,
    };
    let app_srv = Router::new().route("/s.js", get(move || async move { script.clone() }));
    let listener2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port2 = listener2.local_addr().unwrap().port();
    let srv2 = tokio::spawn(async move { axum::serve(listener2, app_srv).await.unwrap() });

    let plugin = crate::store::PluginEntry {
        id: "p_shim".to_string(),
        name: "ShimPlugin".to_string(),
        version: "1.0.0".to_string(),
        description: String::new(),
        script_url: format!("http://127.0.0.1:{port2}/s.js"),
        media_types: vec!["movie".to_string()],
        enabled: true,
        last_status: None,
        last_error: None,
        last_logs: vec![],
        last_run_unix: None,
    };
    let q = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt0133093".to_string(),
        tmdb_id: Some(603),
        title: Some("The Matrix".to_string()),
        stremio_id: "tt0133093".to_string(),
        ..Default::default()
    };
    let diag = crate::plugins::run_plugin_diagnostic(&HttpClient::new(), &repo, &plugin, &q, true).await;
    assert_eq!(diag.status, "ready", "shim failed: {:?}", diag.error);
    assert_eq!(diag.streams.len(), 1);
    assert_eq!(diag.streams[0].url.as_deref(), Some("https://cdn.example/cheerio.mkv"));
    assert_eq!(diag.streams[0].quality, "1080p");
    srv.abort();
    srv2.abort();
}

#[test]
fn test_parse_plugin_repo_accepts_script_alias() {
    let json = serde_json::json!({
        "name": "Alias Repo",
        "plugins": [{ "id": "p1", "name": "P1", "script": "js/p1.js" }]
    });
    let repo = crate::plugins::parse_plugin_repo_json("https://example.com/repo.json", &json, 0).unwrap();
    assert_eq!(repo.plugins.len(), 1);
    assert_eq!(repo.plugins[0].script_url, "https://example.com/js/p1.js");
}

#[test]
fn test_torrserver_file_index_mapping_and_largest_video() {
    use crate::debrid::{map_stremio_file_idx, pick_largest_video_file_index};

    assert_eq!(map_stremio_file_idx(Some(0)), Some(1));
    assert_eq!(map_stremio_file_idx(Some(3)), Some(4));
    assert_eq!(map_stremio_file_idx(None), None);

    let stats = vec![
        serde_json::json!({ "id": 1, "path": "Movie/info.nfo", "length": 1_000 }),
        serde_json::json!({ "id": 2, "path": "Movie/readme.txt", "length": 500 }),
        serde_json::json!({ "id": 3, "path": "Movie/sample.mkv", "length": 50_000_000_000u64 }),
        serde_json::json!({ "id": 4, "path": "Movie/Feature.2024.2160p.DV.Atmos.mkv", "length": 18_500_000_000u64 }),
        serde_json::json!({ "id": 5, "path": "Movie/Feature.2024.1080p.mp4", "length": 4_200_000_000u64 }),
    ];
    assert_eq!(pick_largest_video_file_index(&stats), Some(4));

    let only_non_video = vec![
        serde_json::json!({ "id": 1, "path": "info.nfo", "length": 100 }),
        serde_json::json!({ "id": 2, "path": "cover.jpg", "length": 200 }),
    ];
    assert_eq!(pick_largest_video_file_index(&only_non_video), None);
}

#[tokio::test]
async fn test_torrserver_early_exit_captures_stderr() {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_test_dir("torrserver-early-exit");
    let script = dir.join("fail_torr.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'boom: bad flag' >&2\nexit 1\n").unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();

    let mgr = crate::debrid::TorrServerManager::for_test("early-exit");
    let started = std::time::Instant::now();
    let err = mgr
        .ensure_started(true, script.to_str().unwrap(), 0)
        .await
        .expect_err("failing script must return error immediately");
    let elapsed = started.elapsed();

    assert!(elapsed < Duration::from_secs(2), "must abort immediately, took {elapsed:?}");
    assert_eq!(err.code, "torrserver_exited");
    assert!(
        err.message.contains("boom: bad flag"),
        "expected captured stderr in error: {}",
        err.message
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_torrserver_real_binary_lifecycle_and_single_flight() {
    let candidates = [
        concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/TorrServer-darwin-arm64"),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../dist/PrismPlayer.app/Contents/Resources/TorrServer"),
        "/opt/homebrew/bin/TorrServer",
    ];
    let bin = candidates
        .iter()
        .copied()
        .find(|p| std::path::Path::new(p).is_file())
        .expect("TorrServer binary must exist in vendor/bin, dist/.app, or /opt/homebrew/bin for lifecycle test");

    let mgr = crate::debrid::TorrServerManager::for_test("lifecycle");
    let mut handles = Vec::new();
    for _ in 0..5 {
        let m = mgr.clone();
        handles.push(tokio::spawn(async move {
            m.ensure_started(true, bin, 0).await
        }));
    }

    let mut urls = Vec::new();
    for h in handles {
        urls.push(h.await.unwrap().expect("TorrServer start should succeed"));
    }
    assert!(urls.iter().all(|u| u == &urls[0]), "all 5 concurrent calls must share 1 instance: {urls:?}");

    let status = mgr.status(true, bin).await;
    assert!(status.running);
    let pid = status.pid.expect("running TorrServer must report PID");

    let echo = reqwest::get(format!("{}/echo", urls[0]))
        .await
        .expect("GET /echo must succeed");
    assert_eq!(echo.status(), reqwest::StatusCode::OK);
    let body = echo.text().await.unwrap();
    assert!(body.contains("MatriX"), "unexpected /echo body: {body}");

    mgr.stop().await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(!alive, "TorrServer PID {pid} must not survive stop()");
}

#[test]
fn test_torrserver_settings_merge_preserves_unknown_keys() {
    use crate::debrid::{merge_torrserver_settings, TorrServerTuning};

    let existing = serde_json::json!({
        "CustomFutureFlag": "keep-me",
        "UnknownNested": { "a": 42 },
        "CacheSize": 67108864,
        "PreloadCache": 50,
        "ConnectionsLimit": 25,
        "UseDisk": true,
        "ForceEncrypt": false
    });
    let tuning = TorrServerTuning {
        cache_size_bytes: 536_870_912,
        preload_cache: 15,
        connections_limit: 150,
        force_encrypt: true,
    };
    let merged = merge_torrserver_settings(&existing, &tuning);
    assert_eq!(merged["CustomFutureFlag"], "keep-me");
    assert_eq!(merged["UnknownNested"]["a"], 42);
    assert_eq!(merged["CacheSize"], 536_870_912);
    assert_eq!(merged["PreloadCache"], 15);
    assert_eq!(merged["ReaderReadAHead"], 95);
    assert_eq!(merged["ConnectionsLimit"], 150);
    assert_eq!(merged["UseDisk"], false);
    assert_eq!(merged["RetrackersMode"], 1);
    assert_eq!(merged["DisableDHT"], false);
    assert_eq!(merged["DisablePEX"], false);
    assert_eq!(merged["DisableUPNP"], false);
    assert_eq!(merged["DisableTCP"], false);
    assert_eq!(merged["DisableUTP"], false);
    assert_eq!(merged["DownloadRateLimit"], 0);
    assert_eq!(merged["ForceEncrypt"], true);
}

#[test]
fn test_torrserver_settings_payload_preserves_use_disk_false_and_ramp_limits() {
    use crate::debrid::{
        merge_torrserver_settings, TorrServerTuning, TORRSERVER_DEFAULT_CACHE_MB,
        TORRSERVER_DEFAULT_CONNECTIONS_LIMIT, TORRSERVER_DEFAULT_PRELOAD_CACHE,
        TORRSERVER_READER_READAHEAD,
    };

    let existing = serde_json::json!({
        "UseDisk": true,
        "ReaderReadAHead": 30,
        "PreloadCache": 5,
        "CacheSize": 67_108_864,
        "ConnectionsLimit": 25,
        "DisableDHT": true,
        "DisablePEX": true,
        "DisableUPNP": true,
        "DisableTCP": true,
        "DisableUTP": true,
        "ForceEncrypt": true
    });
    let tuning = TorrServerTuning::default();
    let merged = merge_torrserver_settings(&existing, &tuning);

    assert_eq!(merged["UseDisk"], false, "RAM-only playback must always stay enabled");
    assert_eq!(merged["ReaderReadAHead"], TORRSERVER_READER_READAHEAD);
    assert_eq!(
        merged["CacheSize"],
        TORRSERVER_DEFAULT_CACHE_MB * 1024 * 1024,
        "default RAM cache should be the bounded 512 MB Apple Silicon budget"
    );
    assert_eq!(merged["PreloadCache"], TORRSERVER_DEFAULT_PRELOAD_CACHE);
    assert_eq!(merged["ConnectionsLimit"], TORRSERVER_DEFAULT_CONNECTIONS_LIMIT);
    assert!(merged["ConnectionsLimit"].as_u64().unwrap() >= 60);
    assert_eq!(merged["DisableDHT"], false);
    assert_eq!(merged["DisablePEX"], false);
    assert_eq!(merged["DisableUPNP"], false);
    assert_eq!(merged["DisableTCP"], false);
    assert_eq!(merged["DisableUTP"], false);
    assert_eq!(merged["ForceEncrypt"], false);
    assert_eq!(merged["DownloadRateLimit"], 0);

    // Settings-derived tuning clamps unsafe values and keeps the new RAM/preload defaults.
    let settings = crate::store::AppSettings {
        torrserver_cache_mb: 9999,
        torrserver_preload_cache: 25,
        torrserver_connections_limit: 10,
        ..Default::default()
    };
    let derived = TorrServerTuning::from(&settings);
    assert_eq!(derived.cache_size_bytes, TORRSERVER_DEFAULT_CACHE_MB * 1024 * 1024);
    assert_eq!(derived.preload_cache, 25);
    assert_eq!(derived.connections_limit, 40);
    assert!(!derived.force_encrypt);
}

#[test]
fn test_magnet_enrichment_adds_fallback_trackers_when_sparse() {
    use crate::debrid::{build_torrserver_preload_url, enrich_magnet_with_fallback_trackers};

    let sparse = "magnet:?xt=urn:btih:ABCDEF1234567890ABCDEF1234567890&dn=Test";
    let enriched = enrich_magnet_with_fallback_trackers(sparse);
    assert!(enriched.contains("tr=udp%3A%2F%2Ftracker.opentrackr.org%3A1337%2Fannounce"));
    assert!(enriched.contains("tracker.tamersunion.org"));
    assert_eq!(enriched.matches("tracker.opentrackr.org").count(), 1);

    let with_three = "magnet:?xt=urn:btih:ABCDEF1234567890ABCDEF1234567890&tr=udp%3A%2F%2Fa%3A1&tr=udp%3A%2F%2Fb%3A1&tr=udp%3A%2F%2Fc%3A1";
    assert_eq!(enrich_magnet_with_fallback_trackers(with_three), with_three);

    let preload = build_torrserver_preload_url(
        "http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc&index=2&play",
    )
    .expect("TorrServer /stream URL must produce a preload URL");
    assert_eq!(
        preload,
        "http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc&index=2&preload"
    );
    assert!(build_torrserver_preload_url("https://cdn.example/movie.mkv").is_none());
}

#[test]
fn test_magnet_tracker_enrichment_dedup_and_encoding() {
    use crate::debrid::{build_magnet_from_hash_with_sources, extract_info_hash_from_magnet};

    let sources = vec![
        "tracker:udp://custom.tracker:1337/announce".to_string(),
        "tracker:UDP://custom.tracker:1337/announce".to_string(), // duplicate case-insensitive
        "tracker:udp://tracker.opentrackr.org:1337/announce".to_string(), // duplicates fallback
        "dht:ignored_entry".to_string(),
    ];
    let mag = build_magnet_from_hash_with_sources("ABCDEF1234567890ABCDEF1234567890", "Dune: Part Two", &sources);
    assert!(mag.starts_with("magnet:?xt=urn:btih:ABCDEF1234567890ABCDEF1234567890&dn=Dune%3A%20Part%20Two"));
    assert_eq!(mag.matches("custom.tracker").count(), 1, "must deduplicate custom tracker");
    assert_eq!(mag.matches("tracker.opentrackr.org").count(), 1, "must deduplicate fallback tracker");
    assert!(mag.contains("open.stealth.si"), "must append fallback trackers");
    assert!(!mag.contains("ignored_entry"), "must ignore non-tracker sources");
    assert_eq!(
        extract_info_hash_from_magnet(&mag).as_deref(),
        Some("abcdef1234567890abcdef1234567890")
    );
}

#[test]
fn test_p2p_seeder_parsing_and_playability_scoring() {
    use crate::debrid::is_torrserver_stream_url;
    use crate::provider::{parse_seeders, sort_streams};

    assert_eq!(parse_seeders("4K DV 👤 84 💾 18.4 GB"), Some(84));
    assert_eq!(parse_seeders("2160p HDR10 S: 42"), Some(42));
    assert_eq!(parse_seeders("1080p Seeders: 19"), Some(19));
    assert_eq!(parse_seeders("4K Remux 120 seeders"), Some(120));

    assert!(is_torrserver_stream_url("http://127.0.0.1:8090/stream?link=magnet&index=1&play"));
    assert!(is_torrserver_stream_url("http://localhost:12345/stream?link=abc"));
    assert!(!is_torrserver_stream_url("https://cdn.example/movie.mkv"));

    let mut slow_remux = sample_stream("p1", "Movie 2160p DV Remux", None, Some("hash_slow"), Some(80.0), 4, 4, 5, 0);
    slow_remux.seeders = Some(6);
    let mut fast_webdl = sample_stream("p2", "Movie 2160p DV WEB-DL", None, Some("hash_fast"), Some(20.0), 4, 4, 5, 1);
    fast_webdl.seeders = Some(80);

    let mut list = vec![slow_remux, fast_webdl];
    sort_streams(&mut list);
    assert_eq!(list[0].info_hash.as_deref(), Some("hash_fast"), "well-seeded 20 GB 4K DV must beat 6-seeder 80 GB remux");
}

#[tokio::test]
async fn test_torrserver_live_settings_round_trip() {
    use crate::debrid::{TorrServerManager, TorrServerTuning};

    let candidates = [
        concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/TorrServer-darwin-arm64"),
        concat!(env!("CARGO_MANIFEST_DIR"), "/../dist/PrismPlayer.app/Contents/Resources/TorrServer"),
        "/opt/homebrew/bin/TorrServer",
    ];
    let bin = candidates
        .iter()
        .copied()
        .find(|p| std::path::Path::new(p).is_file())
        .expect("TorrServer binary must exist for live settings round-trip test");

    let mgr = TorrServerManager::for_test("live-settings");
    let initial_tuning = TorrServerTuning {
        cache_size_bytes: 512 * 1024 * 1024,
        preload_cache: 25,
        connections_limit: 150,
        force_encrypt: true,
    };
    let base = mgr
        .ensure_started_with_tuning(true, bin, 0, &initial_tuning)
        .await
        .expect("TorrServer must start with tuning");

    let client = reqwest::Client::new();
    let fetched: serde_json::Value = client
        .post(format!("{base}/settings"))
        .json(&serde_json::json!({ "action": "get" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(fetched["CacheSize"], 512 * 1024 * 1024);
    assert_eq!(fetched["PreloadCache"], 25);
    assert_eq!(fetched["ConnectionsLimit"], 150);
    assert_eq!(fetched["ReaderReadAHead"], 95);
    assert_eq!(fetched["ForceEncrypt"], true);
    assert_eq!(fetched["UseDisk"], false);

    // Live-apply updated settings without restart.
    let updated_tuning = TorrServerTuning {
        cache_size_bytes: 128 * 1024 * 1024,
        preload_cache: 10,
        connections_limit: 50,
        force_encrypt: false,
    };
    let applied = mgr.apply_settings_if_running(&updated_tuning).await.unwrap();
    assert!(applied);

    let fetched2: serde_json::Value = client
        .post(format!("{base}/settings"))
        .json(&serde_json::json!({ "action": "get" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched2["CacheSize"], 128 * 1024 * 1024);
    assert_eq!(fetched2["PreloadCache"], 10);
    assert_eq!(fetched2["ConnectionsLimit"], 50);
    assert_eq!(fetched2["ForceEncrypt"], false);

    mgr.stop().await;
}

#[test]
fn test_hls_output_args_skip_sidx_and_target_duration() {
    let args = crate::ffmpeg::build_hls_output_args(
        std::path::Path::new("/tmp/out/playlist.m3u8"),
        std::path::Path::new("/tmp/out/seg_%05d.m4s"),
    );
    let pair = |flag: &str| {
        args.windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].as_str())
    };
    assert_eq!(pair("-avoid_negative_ts"), Some("make_zero"));
    assert_eq!(pair("-hls_segment_type"), Some("fmp4"));
    assert_eq!(pair("-hls_segment_options"), Some("movflags=+frag_discont+skip_sidx"));
    assert_eq!(pair("-hls_playlist_type"), Some("event"));
    assert_eq!(pair("-hls_list_size"), Some("0"));
    assert_eq!(pair("-hls_time"), Some("6"));
    let flags = pair("-hls_flags").expect("-hls_flags must be present");
    assert!(flags.contains("independent_segments"), "missing independent_segments in {flags}");
    assert!(!flags.contains("temp_file"), "temp_file must never be set: {flags}");
    assert!(!flags.contains("split_by_time"), "must never use split_by_time with -c:v copy: {flags}");
    assert!(!flags.contains("append_list"), "must not use append_list with EVENT playlist: {flags}");
}

#[tokio::test]
async fn test_hls_mime_types_apple_compliant() {
    use axum::http::{header, HeaderMap, StatusCode};

    let dir = temp_test_dir("hls-mime");
    let pl_path = dir.join("playlist.m3u8");
    let init_path = dir.join("init.mp4");
    let seg_path = dir.join("seg_00000.m4s");
    std::fs::write(&pl_path, "#EXTM3U\n#EXT-X-VERSION:7\n").unwrap();
    std::fs::write(&init_path, b"ftypmp42").unwrap();
    std::fs::write(&seg_path, b"moofmdat").unwrap();

    let pl_resp = crate::serve_hls_file(pl_path, "playlist.m3u8", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(pl_resp.status(), StatusCode::OK);
    assert_eq!(
        pl_resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );

    let init_resp = crate::serve_hls_file(init_path, "init.mp4", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(init_resp.status(), StatusCode::OK);
    assert_eq!(
        init_resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("video/mp4")
    );

    let seg_resp = crate::serve_hls_file(seg_path, "seg_00000.m4s", &HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(seg_resp.status(), StatusCode::OK);
    assert_eq!(
        seg_resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("video/mp4")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_av_sync_seek_copy_vs_transcode_args() {
    use crate::ffmpeg::{build_remux_input_and_codec_args, RemuxConfig};

    let video = VideoStreamInfo {
        stream_index: 0,
        codec: "hevc".to_string(),
        profile: Some("Main 10".to_string()),
        codec_tag: None,
        width: 3840,
        height: 2160,
        pix_fmt: Some("yuv420p10le".to_string()),
        frame_rate: Some("24000/1001".to_string()),
        color_space: Some("bt2020nc".to_string()),
        color_transfer: Some("smpte2084".to_string()),
        color_primaries: Some("bt2020".to_string()),
        dynamic_range: DynamicRange::DolbyVision,
        dolby_vision: None,
        remux_strategy: VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyDvDvh1,
            tag: Some("dvh1".to_string()),
            note: String::new(),
        },
    };
    let eac3_copy = AudioStreamInfo {
        stream_index: 1,
        audio_order: 0,
        codec: "eac3".to_string(),
        profile: None,
        channels: 6,
        channel_layout: Some("5.1".to_string()),
        sample_rate: Some(48000),
        bit_rate: Some(768_000),
        language: Some("eng".to_string()),
        title: None,
        is_default: true,
        is_atmos: true,
        action: AudioAction::Copy,
        display_name: "E-AC-3 Atmos".to_string(),
    };
    let truehd_transcode = AudioStreamInfo {
        codec: "truehd".to_string(),
        action: AudioAction::TranscodeEac3,
        ..eac3_copy.clone()
    };
    let hdrs = HashMap::new();
    let out_dir = PathBuf::from("/tmp/out");

    // 1. Seek + E-AC-3 copy passthrough: MUST have -copyts, -start_at_zero, -c:v copy, -c:a copy; NO -af, NO -r, NO -fps_mode
    let copy_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.example/movie.mkv",
        headers: &hdrs,
        output: crate::ffmpeg::RemuxOutput::Disk(&out_dir),
        seek_seconds: 120.0,
        video: &video,
        audio: Some(&eac3_copy),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(copy_args.contains(&"-copyts".to_string()));
    assert!(copy_args.contains(&"-start_at_zero".to_string()));
    assert!(copy_args.contains(&"-c:v".to_string()) && copy_args.contains(&"copy".to_string()));
    assert!(copy_args.contains(&"-c:a".to_string()) && copy_args.contains(&"dvh1".to_string()));
    assert!(!copy_args.contains(&"-af".to_string()), "passthrough copy MUST NOT apply -af");
    assert!(!copy_args.contains(&"-r".to_string()), "must not force -r with -c:v copy");
    assert!(!copy_args.contains(&"-fps_mode".to_string()), "must not force -fps_mode with -c:v copy");
    assert!(!copy_args.contains(&"+genpts".to_string()), "must not pass +genpts on well-formed MKV");

    // 2. Transcoded audio path: MUST add -af aresample=async=1:first_pts=0
    let tr_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.example/movie.mkv",
        headers: &hdrs,
        output: crate::ffmpeg::RemuxOutput::Disk(&out_dir),
        seek_seconds: 0.0,
        video: &video,
        audio: Some(&truehd_transcode),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(tr_args.contains(&"-af".to_string()));
    assert!(tr_args.contains(&"aresample=async=1:first_pts=0".to_string()));

    // 3. Manual audio offset (+250ms): MUST add -itsoffset 0.250 second input and map audio from 1:1
    let off_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.example/movie.mkv",
        headers: &hdrs,
        output: crate::ffmpeg::RemuxOutput::Disk(&out_dir),
        seek_seconds: 0.0,
        video: &video,
        audio: Some(&eac3_copy),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 250,
    });
    assert!(off_args.windows(2).any(|w| w[0] == "-itsoffset" && w[1] == "0.250"));
    assert!(off_args.windows(2).any(|w| w[0] == "-map" && w[1] == "0:0"));
    assert!(off_args.windows(2).any(|w| w[0] == "-map" && w[1] == "1:1"));
}

#[tokio::test]
async fn test_synthetic_mkv_500ms_audio_offset_preserved_in_fmp4_hls() {
    let ffmpeg = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffmpeg");
    let ffprobe = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffprobe");
    if !std::path::Path::new(ffmpeg).is_file() || !std::path::Path::new(ffprobe).is_file() {
        eprintln!("skipping synthetic MKV offset test: bundled ffmpeg/ffprobe not present");
        return;
    }

    let dir = temp_test_dir("av-sync-500ms");
    let mkv_path = dir.join("offset_500ms.mkv");
    let hls_dir = dir.join("hls");
    std::fs::create_dir_all(&hls_dir).unwrap();
    let pl_path = hls_dir.join("playlist.m3u8");
    let seg_pattern = hls_dir.join("seg_%05d.m4s");

    // Generate 4s synthetic MKV with deliberate +500ms audio offset.
    let gen_status = Command::new(ffmpeg)
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "testsrc=duration=4:size=320x180:rate=24",
            "-itsoffset", "0.5",
            "-f", "lavfi", "-i", "sine=duration=4:sample_rate=48000",
            "-c:v", "libx264", "-g", "48", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "128k",
            mkv_path.to_str().unwrap(),
        ])
        .status()
        .await
        .expect("ffmpeg synthetic generation failed");
    assert!(gen_status.success(), "ffmpeg generation exited non-zero");

    // Remux through our exact build_hls_output_args (+frag_discont+skip_sidx + avoid_negative_ts make_zero).
    let mut remux_cmd = Command::new(ffmpeg);
    remux_cmd
        .args(["-y", "-v", "error", "-i", mkv_path.to_str().unwrap(), "-map", "0:v:0", "-map", "0:a:0", "-c:v", "copy", "-c:a", "copy"])
        .args(crate::ffmpeg::build_hls_output_args(&pl_path, &seg_pattern));
    let remux_status = remux_cmd.status().await.expect("ffmpeg remux failed");
    assert!(remux_status.success(), "ffmpeg remux exited non-zero");

    // Concatenate init.mp4 + first .m4s segment to inspect actual fMP4 tfdt / start_time
    // (ffprobe's HLS demuxer reports playlist-level start_time instead of per-track tfdt).
    let combined_path = hls_dir.join("combined.mp4");
    let mut combined = std::fs::read(hls_dir.join("init.mp4")).expect("init.mp4 must exist");
    combined.extend_from_slice(&std::fs::read(hls_dir.join("seg_00000.m4s")).expect("seg_00000.m4s must exist"));
    std::fs::write(&combined_path, &combined).unwrap();

    // Probe output fMP4 start times via ffprobe.
    let probe_out = Command::new(ffprobe)
        .args([
            "-v", "error",
            "-print_format", "json",
            "-show_entries", "stream=codec_type,start_time",
            combined_path.to_str().unwrap(),
        ])
        .output()
        .await
        .expect("ffprobe failed");
    assert!(probe_out.status.success(), "ffprobe exited non-zero: {}", String::from_utf8_lossy(&probe_out.stderr));
    let json: serde_json::Value = serde_json::from_slice(&probe_out.stdout).unwrap();
    let streams = json["streams"].as_array().expect("streams array");
    let mut v_start = None;
    let mut a_start = None;
    for s in streams {
        let st = s["start_time"].as_str().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        match s["codec_type"].as_str() {
            Some("video") => v_start = Some(st),
            Some("audio") => a_start = Some(st),
            _ => {}
        }
    }
    let vs = v_start.expect("video start_time missing");
    let as_ = a_start.expect("audio start_time missing");
    let delta = as_ - vs;
    assert!(vs >= 0.0 && as_ >= 0.0, "start times must be non-negative (no negative tfdt): video={vs}, audio={as_}");
    assert!(
        (delta - 0.5).abs() <= 0.12,
        "expected ~0.500s A/V offset preserved in fMP4 HLS, got delta={delta:.3}s (video={vs:.3}s, audio={as_:.3}s)"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_torrent_status_defensive_deserialization() {
    use crate::debrid::TorrentStatusRaw;

    let empty: TorrentStatusRaw = serde_json::from_str("{}").unwrap();
    assert_eq!(empty.download_speed, 0.0);
    assert_eq!(empty.connected_seeders, 0);
    assert_eq!(empty.stat_string, "");

    let partial: TorrentStatusRaw = serde_json::from_str(r#"{"download_speed": 1048576.5, "active_peers": 12}"#).unwrap();
    assert!((partial.download_speed - 1_048_576.5).abs() < 0.1);
    assert_eq!(partial.active_peers, 12);
    assert_eq!(partial.preload_size, 0);

    let full: TorrentStatusRaw = serde_json::from_str(
        r#"{
            "download_speed": 15000000,
            "upload_speed": 250000,
            "connected_seeders": 24,
            "active_peers": 58,
            "total_peers": 200,
            "pending_peers": 14,
            "preloaded_bytes": 75000000,
            "preload_size": 100000000,
            "torrent_size": 18000000000,
            "stat_string": "Torrent working"
        }"#,
    )
    .unwrap();
    assert_eq!(full.connected_seeders, 24);
    assert_eq!(full.pending_peers, 14);
    assert_eq!(full.stat_string, "Torrent working");
}

#[test]
fn test_p2p_preload_smoothing_health_and_formatting() {
    use crate::debrid::{compute_p2p_health, compute_preload_percent, format_speed_bps, smooth_speed_3sample};
    use std::collections::VecDeque;

    assert_eq!(compute_preload_percent(0, 0), 100.0);
    assert_eq!(compute_preload_percent(150, 100), 100.0);
    assert!((compute_preload_percent(72, 100) - 72.0).abs() < 0.01);

    let mut hist = VecDeque::new();
    assert_eq!(smooth_speed_3sample(&mut hist, 0.0), 0.0);
    assert!((smooth_speed_3sample(&mut hist, 1000.0) - 500.0).abs() < 0.01);
    assert!((smooth_speed_3sample(&mut hist, 2000.0) - 1000.0).abs() < 0.01);
    // 4th sample drops oldest (0.0) -> avg(1000, 2000, 3000) = 2000
    assert!((smooth_speed_3sample(&mut hist, 3000.0) - 2000.0).abs() < 0.01);

    assert_eq!(format_speed_bps(512.0 * 1024.0), "512 KB/s");
    assert_eq!(format_speed_bps(14.2 * 1024.0 * 1024.0), "14.2 MB/s");

    assert_eq!(compute_p2p_health(0.0, 40.0, false), "stalled");
    assert_eq!(compute_p2p_health(0.0, 100.0, true), "stalled");
    assert_eq!(compute_p2p_health(500_000.0, 100.0, false), "low");
    assert_eq!(compute_p2p_health(5_000_000.0, 100.0, false), "good");
}

#[test]
fn test_theintrodb_v4_parsing_and_non_media_ignored() {
    use crate::skip_segments::parse_theintrodb_v4;

    let media_payload = serde_json::json!({
        "kind": "media",
        "recap": { "start_ms": 5000, "end_ms": 35000 },
        "intro": [{ "start_ms": 60000, "end_ms": 145000 }],
        "credits": { "start_ms": 2400000, "end_ms": 2580000 }
    });
    let segs = parse_theintrodb_v4(&media_payload);
    assert_eq!(segs.len(), 3);
    assert_eq!(segs[0].kind, "recap");
    assert!((segs[0].start_seconds - 5.0).abs() < 0.01);
    assert!((segs[0].end_seconds - 35.0).abs() < 0.01);
    assert_eq!(segs[1].kind, "intro");
    assert!((segs[1].start_seconds - 60.0).abs() < 0.01);
    assert!((segs[1].end_seconds - 145.0).abs() < 0.01);
    assert_eq!(segs[2].kind, "credits");
    assert!((segs[2].start_seconds - 2400.0).abs() < 0.01);

    // Gracefully ignores non-media listing payloads (`versions` / `episodes`).
    let versions_payload = serde_json::json!({ "kind": "versions", "versions": [] });
    assert!(parse_theintrodb_v4(&versions_payload).is_empty());
    let episodes_payload = serde_json::json!({ "kind": "episodes", "episodes": [] });
    assert!(parse_theintrodb_v4(&episodes_payload).is_empty());
}

#[tokio::test]
async fn test_continue_watching_persistence_and_90_percent_completion() {
    let dir = temp_test_dir("cw-90");
    let store = AppStore::load_from_path(dir.join("state.json"));
    let wp = WatchProgress {
        key: "tt0133093".to_string(),
        imdb_id: "tt0133093".to_string(),
        media_type: "movie".to_string(),
        title: "The Matrix".to_string(),
        episode_title: None,
        poster: None,
        season: None,
        episode: None,
        position_seconds: 1200.0,
        duration_seconds: 8000.0,
        stream_url: Some("https://cdn.example/m.mkv".to_string()),
        updated_at: 1000,
    };
    store
        .update(|s| {
            s.continue_watching.push(wp.clone());
            Ok(())
        })
        .await
        .unwrap();

    let reloaded = AppStore::load_from_path(dir.join("state.json"));
    let count = reloaded.read(|s| s.continue_watching.len()).await;
    assert_eq!(count, 1);
    assert!(should_mark_watched(90.0));
    assert!(!should_mark_watched(89.9));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_webcrypto_subtle_roundtrips_and_vectors() {
    let script = r#"
        function hex(buf) {
            return Array.from(new Uint8Array(buf))
                .map(b => b.toString(16).padStart(2, "0"))
                .join("");
        }
        async function getStreams(q) {
            const enc = new TextEncoder();
            const dec = new TextDecoder();

            // 1. SHA-256("abc") known NIST vector
            const sha = await crypto.subtle.digest("SHA-256", enc.encode("abc"));
            if (hex(sha) !== "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad") {
                throw new Error("SHA-256 vector mismatch: " + hex(sha));
            }

            // 2. HMAC-SHA256 RFC 4231 Vector 1: key = 0x0b * 20, data = "Hi There"
            const hKeyBytes = new Uint8Array(20).fill(0x0b);
            const hKey = await crypto.subtle.importKey("raw", hKeyBytes, { name: "HMAC", hash: "SHA-256" }, true, ["sign", "verify"]);
            const mac = await crypto.subtle.sign("HMAC", hKey, enc.encode("Hi There"));
            if (hex(mac) !== "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7") {
                throw new Error("HMAC-SHA256 vector mismatch: " + hex(mac));
            }
            const verified = await crypto.subtle.verify("HMAC", hKey, mac, enc.encode("Hi There"));
            if (!verified) throw new Error("HMAC verify failed");

            // 3. AES-CBC roundtrip
            const aesKeyRaw = new Uint8Array(16).fill(0x2a);
            const cbcIv = new Uint8Array(16).fill(0x11);
            const cbcKey = await crypto.subtle.importKey("raw", aesKeyRaw, "AES-CBC", false, ["encrypt", "decrypt"]);
            const cbcCt = await crypto.subtle.encrypt({ name: "AES-CBC", iv: cbcIv }, cbcKey, enc.encode("hello cbc subtle"));
            const cbcPt = await crypto.subtle.decrypt({ name: "AES-CBC", iv: cbcIv }, cbcKey, cbcCt);
            if (dec.decode(cbcPt) !== "hello cbc subtle") throw new Error("AES-CBC roundtrip failed");

            // 4. AES-GCM roundtrip with AAD
            const gcmIv = new Uint8Array(12).fill(0x33);
            const aad = enc.encode("header-auth");
            const gcmKey = await crypto.subtle.importKey("raw", new Uint8Array(32).fill(0x44), "AES-GCM", false, ["encrypt", "decrypt"]);
            const gcmCt = await crypto.subtle.encrypt({ name: "AES-GCM", iv: gcmIv, additionalData: aad, tagLength: 128 }, gcmKey, enc.encode("hello gcm subtle"));
            const gcmPt = await crypto.subtle.decrypt({ name: "AES-GCM", iv: gcmIv, additionalData: aad, tagLength: 128 }, gcmKey, gcmCt);
            if (dec.decode(gcmPt) !== "hello gcm subtle") throw new Error("AES-GCM roundtrip failed");

            // 5. PBKDF2 RFC 7914 / NIST vector ("password", "salt", iter=1, SHA-256, 32 bytes)
            const baseKey = await crypto.subtle.importKey("raw", enc.encode("password"), "PBKDF2", false, ["deriveBits", "deriveKey"]);
            const bits = await crypto.subtle.deriveBits({ name: "PBKDF2", salt: enc.encode("salt"), iterations: 1, hash: "SHA-256" }, baseKey, 256);
            if (hex(bits) !== "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b") {
                throw new Error("PBKDF2-SHA256 vector mismatch: " + hex(bits));
            }
            const derivedAes = await crypto.subtle.deriveKey(
                { name: "PBKDF2", salt: enc.encode("salt"), iterations: 1, hash: "SHA-256" },
                baseKey,
                { name: "AES-GCM", length: 256 },
                true,
                ["encrypt"]
            );
            const exported = await crypto.subtle.exportKey("raw", derivedAes);
            if (hex(exported) !== hex(bits)) throw new Error("PBKDF2 deriveKey mismatch");

            return [{ title: "WEBCRYPTO_ALL_OK", url: "https://cdn.example/crypto.m3u8" }];
        }
    "#;

    let out = crate::plugins::run_sandboxed_plugin(
        HttpClient::new(),
        script.to_string(),
        crate::provider::StreamQuery::default(),
        Duration::from_secs(4),
    )
    .await
    .expect("crypto.subtle tests must pass inside QuickJS");
    assert!(out.raw_json.contains("WEBCRYPTO_ALL_OK"), "unexpected output: {}", out.raw_json);
}

#[tokio::test]
async fn test_vega_manifest_and_stream_resolution_e2e() {
    use axum::{http::StatusCode, routing::get, Router};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let origin = format!("http://127.0.0.1:{port}");
    let origin_urls = origin.clone();
    let origin_stream = origin.clone();

    let app = Router::new()
        .route(
            "/manifest.json",
            get(|| async {
                axum::Json(serde_json::json!([
                    {
                        "display_name": "Mock Vega",
                        "value": "mockvega",
                        "version": "1.2",
                        "type": "global"
                    },
                    {
                        "display_name": "Disabled Vega",
                        "value": "disabledvega",
                        "disabled": true
                    }
                ]))
            }),
        )
        .route(
            "/urls.json",
            get(move || {
                let u = origin_urls.clone();
                async move { axum::Json(serde_json::json!({ "MockVega": { "name": "Mock", "url": u } })) }
            }),
        )
        .route(
            "/dist/mockvega/posts.js",
            get(|| async {
                r#"
                exports.getSearchPosts = function(opts) {
                    return __awaiter(this, void 0, void 0, function*() {
                        const base = yield opts.providerContext.getBaseUrl("MockVega");
                        return [{ title: "The Matrix (1999)", link: base + "/movie/matrix" }];
                    });
                };
                "#
            }),
        )
        .route(
            "/dist/mockvega/meta.js",
            get(|| async {
                r#"
                exports.getMeta = async function(opts) {
                    return {
                        title: "The Matrix",
                        imdbId: "tt0133093",
                        type: "movie",
                        linkList: [{ title: "1080p", directLinks: [{ title: "Play 1080p", link: opts.link + "/embed" }] }]
                    };
                };
                "#
            }),
        )
        .route(
            "/dist/mockvega/stream.js",
            get(move || {
                let u = origin_stream.clone();
                async move {
                    format!(
                        r#"
                        exports.getStream = async function(opts) {{
                            return [{{
                                server: "VegaMockCDN",
                                link: "{u}/hls/master.m3u8",
                                type: "m3u8",
                                headers: {{ "Referer": "https://vega.mock/" }},
                                subtitles: [{{ link: "{u}/subs/en.vtt", language: "en", label: "English" }}]
                            }}];
                        }};
                        "#
                    )
                }
            }),
        )
        .route("/dist/mockvega/episodes.js", get(|| async { StatusCode::NOT_FOUND }))
        .route("/dist/mockvega/catalog.js", get(|| async { StatusCode::NOT_FOUND }));

    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let manifest_url = format!("{origin}/manifest.json");
    let manifest_json: serde_json::Value = reqwest::get(&manifest_url).await.unwrap().json().await.unwrap();
    let repo = crate::plugins::parse_plugin_repo_json(&manifest_url, &manifest_json, 0)
        .expect("Vega manifest must parse cleanly");
    assert_eq!(repo.format, "vega_manifest");
    assert_eq!(repo.plugins.len(), 1);
    assert_eq!(repo.plugins[0].id, "vega-mockvega");
    assert_eq!(repo.plugins[0].script_url, format!("{origin}/dist/mockvega"));

    let query = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt0133093".to_string(),
        title: Some("The Matrix".to_string()),
        year: Some(1999),
        titles: vec!["The Matrix".to_string()],
        stremio_id: "tt0133093".to_string(),
        ..Default::default()
    };

    let diag = crate::plugins::run_plugin_diagnostic(&HttpClient::new(), &repo, &repo.plugins[0], &query, true).await;
    assert_eq!(diag.status, "ready", "Vega failed: {:?}", diag.error);
    assert_eq!(diag.streams.len(), 1);
    assert!(diag.streams[0].is_hls);
    assert_eq!(diag.streams[0].headers.get("Referer").map(String::as_str), Some("https://vega.mock/"));
    assert_eq!(diag.streams[0].subtitles.len(), 1);

    srv.abort();
}

#[tokio::test]
async fn test_hydrate_stream_query_moviedb_id_and_missing_tmdb_warning() {
    use axum::{routing::get, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let hits = Arc::new(AtomicUsize::new(0));
    let hits_route = hits.clone();
    let app = Router::new()
        .route(
            "/meta/movie/tt0133093.json",
            get(move || {
                hits_route.fetch_add(1, Ordering::Relaxed);
                async {
                    axum::Json(serde_json::json!({
                        "meta": {
                            "id": "tt0133093",
                            "type": "movie",
                            "name": "The Matrix",
                            "releaseInfo": "1999",
                            "moviedb_id": 603
                        }
                    }))
                }
            }),
        )
        .route(
            "/empty_scraper.js",
            get(|| async { "module.exports.getStreams = async function() { return []; };" }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base = format!("http://127.0.0.1:{port}");
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let http = HttpClient::new();
    let cache = tokio::sync::RwLock::new(HashMap::new());
    let settings = crate::store::AppSettings::default(); // tmdb_api_key is unset

    // Title already supplied (like DetailsView does), tmdb_id missing -> must fetch Cinemeta moviedb_id!
    let q = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt0133093".to_string(),
        title: Some("The Matrix".to_string()),
        stremio_id: "tt0133093".to_string(),
        ..Default::default()
    };
    let hydrated = crate::hydrate_stream_query_with_cinemeta_base(&http, &cache, &settings, &base, q.clone()).await;
    assert_eq!(hydrated.tmdb_id, Some(603));
    assert_eq!(hits.load(Ordering::Relaxed), 1);

    // Second lookup must use cache instead of refetching Cinemeta
    let hydrated2 = crate::hydrate_stream_query_with_cinemeta_base(&http, &cache, &settings, &base, q).await;
    assert_eq!(hydrated2.tmdb_id, Some(603));
    assert_eq!(hits.load(Ordering::Relaxed), 1);

    // When tmdb_id is still None for a scraper_manifest plugin, Logs must surface the TMDB warning!
    let scraper_repo = crate::store::PluginRepo {
        id: "r_scraper".to_string(),
        repo_url: format!("{base}/manifest.json"),
        name: "Scrapers".to_string(),
        description: String::new(),
        enabled: true,
        order: 0,
        format: "scraper_manifest".to_string(),
        plugins: vec![],
        last_status: None,
        last_error: None,
        last_refreshed_unix: None,
    };
    let scraper_plugin = crate::store::PluginEntry {
        id: "s1".to_string(),
        name: "NeedsTMDB".to_string(),
        version: "1.0.0".to_string(),
        description: String::new(),
        script_url: format!("{base}/empty_scraper.js"),
        media_types: vec!["movie".to_string()],
        enabled: true,
        last_status: None,
        last_error: None,
        last_logs: vec![],
        last_run_unix: None,
    };
    let no_tmdb_query = crate::provider::StreamQuery {
        media_type: "movie".to_string(),
        imdb_id: "tt9999999".to_string(),
        tmdb_id: None,
        stremio_id: "tt9999999".to_string(),
        ..Default::default()
    };
    let diag = crate::plugins::run_plugin_diagnostic(&http, &scraper_repo, &scraper_plugin, &no_tmdb_query, true).await;
    assert_eq!(diag.status, "zero_streams");
    assert!(
        diag.logs.iter().any(|l| l.contains("Missing TMDB ID")),
        "expected Missing TMDB ID warning in logs: {:?}",
        diag.logs
    );
    assert!(diag.error.as_deref().unwrap_or("").contains("Missing TMDB ID"));

    srv.abort();
}

// =============================================================================
// Phase 1 Optimization Tests
// =============================================================================

#[test]
fn test_hls_put_output_args_omits_temp_file_and_sets_method_put() {
    let args = crate::ffmpeg::build_hls_put_output_args("http://127.0.0.1:11480/internal/hls/s1/g/1/tok");
    let pair = |flag: &str| {
        args.windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].as_str())
    };
    assert_eq!(pair("-method"), Some("PUT"));
    assert_eq!(pair("-hls_playlist_type"), Some("event"));
    assert_eq!(pair("-hls_list_size"), Some("0"));
    assert_eq!(pair("-hls_segment_options"), Some("movflags=+frag_discont+skip_sidx"));
    assert_eq!(pair("-avoid_negative_ts"), Some("make_zero"));
    let flags = pair("-hls_flags").expect("-hls_flags required");
    assert!(flags.contains("independent_segments"));
    assert!(!flags.contains("temp_file"), "temp_file MUST be omitted with -method PUT");
    assert_eq!(
        pair("-hls_segment_filename"),
        Some("http://127.0.0.1:11480/internal/hls/s1/g/1/tok/seg_%05d.m4s")
    );
    assert_eq!(
        args.last().map(String::as_str),
        Some("http://127.0.0.1:11480/internal/hls/s1/g/1/tok/playlist.m3u8")
    );
}

#[tokio::test]
async fn test_hls_ring_buffer_atomic_eviction_range_and_in_buffer_seek() {
    use axum::body::Bytes;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 1024,
        rewind_percent: 5,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });

    assert!(ring.commit_file("init.mp4", Bytes::from_static(b"INIT0123")).await);
    assert!(ring.commit_file("seg_00000.m4s", Bytes::from_static(b"0123456789")).await);
    assert!(ring.commit_file("seg_00001.m4s", Bytes::from_static(b"abcdefghij")).await);
    let playlist = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\nseg_00000.m4s\n#EXTINF:6.0,\nseg_00001.m4s\n";
    assert!(ring.commit_file("playlist.m3u8", Bytes::from(playlist)).await);
    assert!(ring.is_initially_ready().await);

    // In-buffer seek check matches retained segment timestamps.
    assert!(ring.contains_timestamp(3.0, 0.0).await);
    assert!(ring.contains_timestamp(8.0, 0.0).await);
    assert!(!ring.contains_timestamp(20.0, 0.0).await);

    // HTTP Range serving directly from in-memory Bytes.
    let seg = ring.get_file("seg_00000.m4s").await.unwrap();
    let mut hdrs = HeaderMap::new();
    hdrs.insert(header::RANGE, HeaderValue::from_static("bytes=2-5"));
    let resp = crate::serve_hls_bytes(seg, "seg_00000.m4s", &hdrs);
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("video/mp4")
    );
    assert_eq!(
        resp.headers().get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()),
        Some("bytes 2-5/10")
    );
    let body = axum::body::to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"2345");

    // Playlist MIME & Cache-Control check.
    let pl_bytes = ring.get_file("playlist.m3u8").await.unwrap();
    let pl_resp = crate::serve_hls_bytes(pl_bytes, "playlist.m3u8", &HeaderMap::new());
    assert_eq!(
        pl_resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("application/vnd.apple.mpegurl")
    );
    assert_eq!(
        pl_resp.headers().get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()),
        Some("no-cache, no-store")
    );

    // Advance client request + push more segments to trigger rewind-window eviction while keeping init.mp4 pinned.
    assert!(ring.commit_file("seg_00002.m4s", Bytes::from(vec![b'x'; 60])).await);
    assert!(ring.commit_file("seg_00003.m4s", Bytes::from(vec![b'y'; 60])).await);
    let _ = ring.get_file("seg_00003.m4s").await;
    assert!(ring.get_file("init.mp4").await.is_some(), "init.mp4 must stay pinned");
    assert!(ring.get_file("seg_00000.m4s").await.is_none(), "old segment should be evicted");
    assert!(ring.stats().await.evicted_segments >= 1);
}

#[tokio::test]
async fn test_hls_ring_backpressure_pause_resume_and_cancel() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig, MIN_FORWARD_SEGMENTS};

    // 1000-byte ring with 100-byte segments: 20-byte init + 9 segments = 920 bytes,
    // which is exactly the 92% pacing threshold and still under the hard cap.
    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 1000,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });

    assert!(ring.commit_file("init.mp4", Bytes::from(vec![0u8; 20])).await);
    for i in 0..=8u64 {
        assert!(ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100])).await);
    }
    // 8 segments ahead of the player (>= forward cushion): ahead PUTs must pause.
    let r_wait = ring.clone();
    let waiter = tokio::spawn(async move {
        r_wait.wait_for_backpressure("seg_00009.m4s").await
    });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(!waiter.is_finished(), "PUT ahead should pause while RAM budget is full");

    // AVPlayer advances to seg_00008 -> remaining ahead cushion drops below the
    // minimum, so the pending PUT resumes instead of starving playback.
    assert!(ring.get_file("seg_00008.m4s").await.is_some());
    let resumed = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("backpressure waiter should resume when player reaches the segment")
        .unwrap();
    assert!(resumed);
    assert!(ring.stats().await.pacing_pauses >= 1);

    // Refill to the threshold with >= MIN_FORWARD_SEGMENTS ahead again, then check cancel.
    for i in 9..=14u64 {
        assert!(ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100])).await);
    }
    let ahead = ring
        .stats()
        .await
        .highest_committed_seg
        .unwrap_or(0)
        .saturating_sub(ring.stats().await.highest_requested_seg) as usize;
    assert!(ahead >= MIN_FORWARD_SEGMENTS, "expected forward cushion, got {ahead}");
    let r_cancel = ring.clone();
    let waiter2 = tokio::spawn(async move {
        r_cancel.wait_for_backpressure("seg_00015.m4s").await
    });
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(!waiter2.is_finished());
    ring.clear_and_cancel().await;
    let ok = tokio::time::timeout(Duration::from_secs(2), waiter2)
        .await
        .expect("cancel must unblock backpressure waiter")
        .unwrap();
    assert!(!ok);
}

#[tokio::test]
async fn test_hls_ring_wait_for_pending_segment_and_cancel() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    let ring = HlsRingBuffer::new(RingConfig::default());
    assert!(ring.commit_file("init.mp4", Bytes::from_static(b"INIT")).await);

    // A segment GET waits for ffmpeg to commit instead of failing immediately.
    let r_wait = ring.clone();
    let pending = tokio::spawn(async move {
        r_wait.get_file_wait("seg_00000.m4s", Duration::from_secs(2)).await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!pending.is_finished(), "pending segment GET must wait");
    assert!(ring.commit_file("seg_00000.m4s", Bytes::from_static(b"SEG0")).await);
    let got = tokio::time::timeout(Duration::from_secs(2), pending)
        .await
        .expect("waiting segment GET must wake when committed")
        .unwrap();
    assert_eq!(got.as_deref(), Some(&b"SEG0"[..]));

    // Unknown future segment times out cleanly instead of hanging forever.
    let missing = ring.get_file_wait("seg_09999.m4s", Duration::from_millis(80)).await;
    assert!(missing.is_none());

    // Cancellation unblocks waiters immediately (seek/session teardown).
    let r_cancel = ring.clone();
    let waiter = tokio::spawn(async move {
        r_cancel.get_file_wait("seg_00010.m4s", Duration::from_secs(5)).await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!waiter.is_finished());
    ring.clear_and_cancel().await;
    let res = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("cancel must unblock segment waiter")
        .unwrap();
    assert!(res.is_none());
}

#[tokio::test]
async fn test_loopback_nodelay_listener_enabled() {
    use axum::serve::Listener;
    let raw = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = raw.local_addr().unwrap();
    let mut wrapped = crate::NoDelayListener(raw);

    let client = tokio::spawn(async move {
        let _s = tokio::net::TcpStream::connect(addr).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });
    let (accepted, _) = wrapped.accept().await;
    assert!(accepted.nodelay().unwrap());
    client.await.unwrap();
}

#[test]
fn test_playback_mode_classifier_and_dv_p7_guard() {
    use crate::ffmpeg::{build_remux_input_and_codec_args, RemuxConfig, RemuxOutput};
    use crate::probe::{classify_playback_mode, DolbyVisionInfo, PlaybackMode};

    let make_video = |codec: &str, dv_profile: Option<u32>| VideoStreamInfo {
        stream_index: 0,
        codec: codec.to_string(),
        profile: None,
        codec_tag: None,
        width: 3840,
        height: 2160,
        pix_fmt: None,
        frame_rate: None,
        color_space: None,
        color_transfer: Some("smpte2084".to_string()),
        color_primaries: None,
        dynamic_range: if dv_profile.is_some() { DynamicRange::DolbyVision } else { DynamicRange::Hdr10 },
        dolby_vision: dv_profile.map(|p| DolbyVisionInfo {
            profile: p,
            level: Some(6),
            bl_compat_id: 1,
            rpu_present: true,
            el_present: p == 7,
            bl_present: true,
        }),
        remux_strategy: VideoRemuxStrategy {
            mode: match (codec, dv_profile) {
                ("hevc", Some(7)) => VideoRemuxMode::CopyDvP7StripHdr10,
                ("vc1", _) => VideoRemuxMode::TranscodeVideoToolbox,
                _ => VideoRemuxMode::CopyHdr10Hvc1,
            },
            tag: Some("hvc1".to_string()),
            note: String::new(),
        },
    };
    let eac3 = AudioStreamInfo {
        stream_index: 1,
        audio_order: 0,
        codec: "eac3".to_string(),
        profile: None,
        channels: 6,
        channel_layout: None,
        sample_rate: Some(48000),
        bit_rate: None,
        language: None,
        title: None,
        is_default: true,
        is_atmos: true,
        action: AudioAction::Copy,
        display_name: "E-AC-3".to_string(),
    };

    let hevc = make_video("hevc", None);
    let dv7 = make_video("hevc", Some(7));
    let vc1 = make_video("vc1", None);

    assert_eq!(classify_playback_mode("https://cdn.test/v.mp4", Some("mov,mp4"), &hevc, Some(&eac3), false, 0), PlaybackMode::Direct);
    assert_eq!(classify_playback_mode("https://cdn.test/v.mp4", Some("mov,mp4"), &hevc, Some(&eac3), true, 0), PlaybackMode::Remux);
    assert_eq!(classify_playback_mode("https://cdn.test/v.mkv", Some("matroska"), &hevc, Some(&eac3), false, 0), PlaybackMode::Remux);
    assert_eq!(classify_playback_mode("https://cdn.test/v.mp4", Some("mov,mp4"), &dv7, Some(&eac3), false, 0), PlaybackMode::Remux);
    assert_eq!(classify_playback_mode("https://cdn.test/v.mkv", Some("matroska"), &vc1, Some(&eac3), false, 0), PlaybackMode::Transcode);

    // DV P7 attaches dovi_rpu=strip=1 only when available.
    let hdrs = HashMap::new();
    let dv7_with = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.test/dv7.mkv",
        headers: &hdrs,
        output: RemuxOutput::HttpPut("http://127.0.0.1:1/internal/hls/s1/g/1/t"),
        seek_seconds: 0.0,
        video: &dv7,
        audio: Some(&eac3),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(dv7_with.windows(2).any(|w| w[0] == "-bsf:v" && w[1] == "dovi_rpu=strip=1"));

    let dv7_without = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.test/dv7.mkv",
        headers: &hdrs,
        output: RemuxOutput::HttpPut("http://127.0.0.1:1/internal/hls/s1/g/1/t"),
        seek_seconds: 0.0,
        video: &dv7,
        audio: Some(&eac3),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: false,
        audio_offset_ms: 0,
    });
    assert!(!dv7_without.contains(&"dovi_rpu=strip=1".to_string()));

    // VC-1 selects VideoToolbox hardware encoding.
    let vt_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.test/old.mkv",
        headers: &hdrs,
        output: RemuxOutput::HttpPut("http://127.0.0.1:1/internal/hls/s1/g/1/t"),
        seek_seconds: 0.0,
        video: &vc1,
        audio: Some(&eac3),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(vt_args.windows(2).any(|w| w[0] == "-c:v" && w[1] == "hevc_videotoolbox"));
    assert!(vt_args.windows(2).any(|w| w[0] == "-tag:v" && w[1] == "hvc1"));
}

#[tokio::test]
async fn test_probe_cache_canonical_key_lru_eviction_and_invalidation() {
    use crate::probe::{canonical_probe_key, ProbeCache, ProbeReport};

    let k1 = canonical_probe_key("https://cdn.example/video.mkv?token=abc&sig=123&id=42");
    let k2 = canonical_probe_key("https://cdn.example/video.mkv?id=42&expires=999");
    assert_eq!(k1, k2);
    assert_eq!(
        canonical_probe_key("http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabcdef0123456789abcdef0123456789abcdef01&index=2&play"),
        "p2p:abcdef0123456789abcdef0123456789abcdef01:2"
    );

    let dir = temp_test_dir("probe-cache");
    let cache = ProbeCache::load_from_path(dir.join("probe_cache.json"), 2, 3600);
    let make_report = |u: &str| ProbeReport {
        url: u.to_string(),
        format_name: Some("matroska".to_string()),
        duration_seconds: Some(100.0),
        size_bytes: None,
        bit_rate: None,
        video: None,
        audio_streams: vec![],
        subtitle_streams: vec![],
        chapters: vec![],
        warnings: vec![],
    };

    cache.put("https://cdn.test/a.mkv?token=1", &make_report("https://cdn.test/a.mkv?token=1")).await;
    cache.put("https://cdn.test/b.mkv", &make_report("https://cdn.test/b.mkv")).await;
    // Touch `a` so `b` becomes LRU.
    let hit = cache.get("https://cdn.test/a.mkv?token=2").await.unwrap();
    assert_eq!(hit.url, "https://cdn.test/a.mkv?token=2");

    // Adding `c` must evict `b`.
    cache.put("https://cdn.test/c.mkv", &make_report("https://cdn.test/c.mkv")).await;
    assert_eq!(cache.len().await, 2);
    assert!(cache.get("https://cdn.test/b.mkv").await.is_none());
    assert!(cache.get("https://cdn.test/a.mkv").await.is_some());

    cache.invalidate("https://cdn.test/a.mkv?sig=xyz").await;
    assert!(cache.get("https://cdn.test/a.mkv").await.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_live_ffmpeg_http_put_ring_buffer_remux() {
    let ffmpeg_bin = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffmpeg");
    if !std::path::Path::new(ffmpeg_bin).is_file() {
        return;
    }
    let dir = temp_test_dir("live-put-ring");
    let mkv_path = dir.join("clip.mkv");
    let status = Command::new(ffmpeg_bin)
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "testsrc=duration=14:size=320x180:rate=24",
            "-f", "lavfi", "-i", "sine=duration=14:sample_rate=48000",
            "-c:v", "libx264", "-g", "48", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "96k",
            mkv_path.to_str().unwrap(),
        ])
        .status()
        .await
        .unwrap();
    assert!(status.success());

    let tools = ToolPaths {
        ffmpeg: Some(PathBuf::from(ffmpeg_bin)),
        ffprobe: Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffprobe"))),
        dovi_tool: None,
        dovi_rpu_available: true,
        ffmpeg_version: None,
    };
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{port}");
    let sessions = crate::session::SessionManager::new(tools, base_url.clone(), probe_cache).unwrap();
    let (ingest_base, ingest_srv) = crate::hls_ingest::spawn_hls_ingest_server(sessions.clone()).await.unwrap();
    sessions.set_ingest_base_url(ingest_base).await;
    let store = AppStore::load_from_path(dir.join("state.json"));
    let http = HttpClient::new();
    let downloads = crate::downloads::DownloadManager::new(store.clone(), http.clone(), sessions.tools().clone());
    let state = crate::AppState {
        sessions: sessions.clone(),
        store,
        http,
        downloads,
        torrserver: crate::debrid::TorrServerManager::default(),
        imdb_tmdb_cache: std::sync::Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        recent_errors: crate::diagnostics::ErrorLogBuffer::new(),
        base_url: base_url.clone(),
    };

    let put_router = axum::Router::new()
        .route("/internal/hls/{session_id}/g/{gen}/{token}/{file}", axum::routing::put(crate::internal_hls_put_handler))
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024));
    let app = axum::Router::new()
        .route("/hls/{session_id}/g/{gen}/{file}", axum::routing::get(crate::hls_gen_file_handler))
        .merge(put_router)
        .with_state(state);
    let srv = tokio::spawn(async move { axum::serve(crate::NoDelayListener(listener), app).await.unwrap() });

    let resp = sessions
        .create_session(mkv_path.to_str().unwrap(), HashMap::new(), None, 0.0, false, AudioFallbackMode::Eac3, false, 0, true, "any")
        .await
        .expect("live HTTP PUT remux session must start");
    assert_eq!(resp.playback_mode, "remux");
    let client = reqwest::Client::new();
    let pl = client.get(&resp.playlist_url).send().await.unwrap();
    assert_eq!(pl.status(), 200);
    assert_eq!(pl.headers().get("content-type").unwrap(), "application/vnd.apple.mpegurl");
    let pl_text = pl.text().await.unwrap();
    assert!(pl_text.contains("init.mp4"));
    assert!(pl_text.contains(".m4s"));

    // Verify in-buffer instant seek avoids restarting ffmpeg (reused_buffer == true).
    let seek_resp = sessions
        .seek_or_switch_track(&resp.session_id, 2.0, None, None, None, None)
        .await
        .unwrap();
    assert!(seek_resp.reused_buffer, "seek inside ring buffer must reuse existing buffer");
    assert_eq!(seek_resp.generation, resp.generation);

    sessions.delete_session(&resp.session_id).await.unwrap();
    ingest_srv.abort();
    srv.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

// =============================================================================
// Phase 2 Optimization Tests
// =============================================================================

#[tokio::test]
async fn test_torrserver_lazy_boot_and_idle_auto_sleep() {
    let bin = "/opt/homebrew/bin/TorrServer";
    let bundled = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/TorrServer-darwin-arm64");
    let chosen = if std::path::Path::new(bundled).is_file() {
        bundled
    } else if std::path::Path::new(bin).is_file() {
        bin
    } else {
        eprintln!("skipping idle auto-sleep test: no TorrServer binary present");
        return;
    };

    // 1. Lazy boot: constructing manager does NOT spawn TorrServer.
    let mgr = crate::debrid::TorrServerManager::for_test("lazy-boot");
    let st_init = mgr.status(true, chosen).await;
    assert!(!st_init.running, "TorrServer must not boot eagerly on init");
    assert_eq!(st_init.pid, None);

    // 2. Start on demand with ephemeral port.
    let base = mgr.ensure_started(true, chosen, 0).await.unwrap();
    assert!(base.starts_with("http://127.0.0.1:"));
    let st_run = mgr.status(true, chosen).await;
    assert!(st_run.running);
    let pid = st_run.pid.expect("running TorrServer must have a pid");

    // 3. While active_p2p_sessions > 0, idle watchdog MUST NOT sleep.
    mgr.sync_active_p2p_sessions(1).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(!mgr.sleep_if_idle(Duration::from_millis(50)).await);
    assert!(mgr.status(true, chosen).await.running);

    // 4. Once active_p2p_sessions == 0 and idle timeout elapses, managed TorrServer sleeps cleanly.
    mgr.sync_active_p2p_sessions(0).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(mgr.sleep_if_idle(Duration::from_millis(60)).await);
    let st_sleep = mgr.status(true, chosen).await;
    assert!(!st_sleep.running);
    assert_eq!(st_sleep.state, "sleeping");

    // Verify PID is completely gone.
    let alive = Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await
        .unwrap();
    assert!(!alive.success(), "slept TorrServer pid {pid} should be terminated");
}

// =============================================================================
// Phase 3 Optimization Tests
// =============================================================================

#[test]
fn test_bitrate_watchdog_required_bps_and_escalation() {
    use crate::diagnostics::{estimate_required_bps, evaluate_bitrate_watchdog};
    use crate::probe::ProbeReport;

    let probe = ProbeReport {
        url: "https://cdn.test/movie.mkv".to_string(),
        format_name: Some("matroska".to_string()),
        duration_seconds: Some(3600.0),
        size_bytes: Some(18 * 1024 * 1024 * 1024), // 18 GB -> ~5.12 MB/s
        bit_rate: None,
        video: None,
        audio_streams: vec![],
        subtitle_streams: vec![],
        chapters: vec![],
        warnings: vec![],
    };
    let req = estimate_required_bps(&probe).expect("required bps");
    let req_mb = req / (1024.0 * 1024.0);
    assert!((req_mb - 5.12).abs() < 0.05, "expected ~5.12 MB/s, got {req_mb:.2}");

    // Below 1.2x for <= 5s must NOT escalate yet.
    let early = evaluate_bitrate_watchdog(req, 2.3 * 1024.0 * 1024.0, 5);
    assert!(!early.escalate_buffer);
    assert_eq!(early.recommended_buffer_secs, 20.0);

    // Below 1.2x for > 5s MUST escalate to 45s with formatted warning.
    let slow = evaluate_bitrate_watchdog(req, 2.3 * 1024.0 * 1024.0, 6);
    assert!(slow.escalate_buffer);
    assert_eq!(slow.recommended_buffer_secs, 45.0);
    assert_eq!(slow.warning.as_deref(), Some("Needs ~5.1 MB/s • Getting 2.3 MB/s"));

    // Recovery above 1.2x returns to 20s cushion.
    let fast = evaluate_bitrate_watchdog(req, 8.0 * 1024.0 * 1024.0, 12);
    assert!(!fast.escalate_buffer);
    assert_eq!(fast.recommended_buffer_secs, 20.0);
    assert!(fast.warning.is_none());

    // Fallback to ffprobe bit_rate (bits/sec -> bytes/sec) when size/duration missing.
    let probe_fallback = ProbeReport {
        size_bytes: None,
        duration_seconds: None,
        bit_rate: Some(8_000_000),
        ..probe
    };
    assert_eq!(estimate_required_bps(&probe_fallback), Some(1_000_000.0));
}

#[test]
fn test_crash_recovery_policy_bounded_retries() {
    use crate::diagnostics::CrashRecoveryPolicy;

    let mut policy = CrashRecoveryPolicy::default();
    assert_eq!(policy.next_retry_backoff_ms(), Some(800));
    assert_eq!(policy.next_retry_backoff_ms(), Some(1600));
    assert_eq!(policy.next_retry_backoff_ms(), None, "must stop after max retries (2)");
    policy.reset();
    assert_eq!(policy.next_retry_backoff_ms(), Some(800));
}

#[test]
fn test_diagnostics_secret_redaction() {
    use crate::diagnostics::redact_secrets;

    let raw = concat!(
        "Authorization: Bearer super_secret_trakt_jwt_12345\n",
        "ffmpeg -i https://cdn.example/video.mkv?token=abc999&api_key=TMDBKEY123&sig=xyz ",
        "http://127.0.0.1:11480/internal/hls/s123/g/2/deadbeefcafebabe0011223344556677/playlist.m3u8\n",
        "Cookie: session=mycookie; refresh_token=rt_secret\n",
        "monkeys=bananas\n"
    );
    let clean = redact_secrets(raw);
    assert!(!clean.contains("super_secret_trakt_jwt_12345"));
    assert!(!clean.contains("abc999"));
    assert!(!clean.contains("TMDBKEY123"));
    assert!(!clean.contains("xyz"));
    assert!(!clean.contains("deadbeefcafebabe0011223344556677"));
    assert!(!clean.contains("mycookie"));
    assert!(!clean.contains("rt_secret"));
    assert!(clean.contains("[REDACTED]"));
    assert!(clean.contains("monkeys=bananas"), "must not falsely redact unrelated words ending in sensitive key");
}

// =============================================================================
// Phase 1 Hardware Profile Filter Tests
// =============================================================================

#[test]
fn test_hardware_profile_filter_matrix() {
    use crate::hardware::{filter_streams_for_hardware, find_profile_by_id, DisplayOverride};
    use crate::provider::StreamCandidate;

    let make = |title: &str, quality: &str, res_rank: u8, hdr: Option<&str>, hdr_rank: u8, size_gb: f64| {
        StreamCandidate {
            provider_id: "p1".to_string(),
            provider_name: "Test".to_string(),
            provider_kind: "stremio".to_string(),
            title: title.to_string(),
            name: String::new(),
            url: Some("https://cdn.example/v.mkv".to_string()),
            info_hash: None,
            file_idx: None,
            seeders: Some(50),
            sources: vec![],
            headers: HashMap::new(),
            subtitles: vec![],
            quality: quality.to_string(),
            hdr_tag: hdr.map(String::from),
            audio_tag: Some("E-AC-3".to_string()),
            size_text: Some(format!("{size_gb} GB")),
            size_gb: Some(size_gb),
            size_bytes: Some((size_gb * 1024.0 * 1024.0 * 1024.0) as u64),
            languages: vec!["English".to_string()],
            is_hls: false,
            resolution_rank: res_rank,
            hdr_rank,
            audio_rank: 3,
            provider_order: 0,
        }
    };

    let sample = vec![
        make("Movie.2025.1080p.WEB-DL.H264", "1080p", 2, None, 0, 6.0),
        make("Movie.2025.1080p.AV1.WEB-DL", "1080p", 2, None, 0, 3.0),
        make("Movie.2025.2160p.HDR10.HEVC.WEB-DL", "4K", 4, Some("HDR10"), 2, 16.0),
        make("Movie.2025.2160p.DV.P8.HEVC.WEB-DL", "4K", 4, Some("DV"), 4, 18.0),
        make("Movie.2025.2160p.DV.HDR10.REMUX", "4K", 4, Some("DV / HDR10"), 4, 62.0),
        make("Movie.2025.4320p.8K.HEVC", "8K", 5, Some("HDR10"), 2, 95.0),
    ];
    let settings = crate::store::AppSettings::default();

    // 1. MacBook Air 13" (M1): hides AV1, HDR10/DV, 4K Remux, 8K.
    let m1_air = find_profile_by_id("air_13_m1").unwrap();
    let (vis, hid) = filter_streams_for_hardware(sample.clone(), &m1_air, &settings, None, true);
    assert_eq!(vis.len(), 1);
    assert!(vis[0].title.contains("H264"));
    assert!(hid.iter().any(|h| h.stream.title.contains("AV1") && h.reasons.contains(&"No HW AV1".to_string())));
    assert!(hid.iter().any(|h| h.stream.title.contains("HDR10") && h.reasons.contains(&"SDR Display".to_string())));
    assert!(hid.iter().any(|h| h.stream.title.contains("REMUX") && h.reasons.contains(&"4K Remux".to_string())));

    // 2. MacBook Air 13" (M4): allows AV1 1080p SDR, still hides HDR10/DV and 4K Remux.
    let m4_air = find_profile_by_id("air_13_m4").unwrap();
    let (vis, hid) = filter_streams_for_hardware(sample.clone(), &m4_air, &settings, None, true);
    assert_eq!(vis.len(), 2);
    assert!(vis.iter().any(|s| s.title.contains("AV1")));
    assert!(hid.iter().any(|h| h.reasons.contains(&"SDR Display".to_string())));

    // 3. MacBook Pro 14" (M1 Pro): allows 4K HDR10 / DV P8 / 4K Remux, hides AV1 and 8K.
    let m1_pro = find_profile_by_id("pro_14_m1_pro").unwrap();
    let (vis, hid) = filter_streams_for_hardware(sample.clone(), &m1_pro, &settings, None, true);
    assert!(vis.iter().any(|s| s.title.contains("HDR10.HEVC")));
    assert!(vis.iter().any(|s| s.title.contains("DV.P8")));
    assert!(hid.iter().any(|h| h.stream.title.contains("AV1") && h.reasons.contains(&"No HW AV1".to_string())));
    assert!(hid.iter().any(|h| h.stream.title.contains("8K") && h.reasons.contains(&"8K".to_string())));

    // 4. MacBook Pro 14"/16" M5 & PROLED XDR M5 Max: allow AV1 + 4K HDR10 / DV P8, hide 8K.
    for id in ["pro_14_16_m5", "pro_14_16_proled_m5"] {
        let p = find_profile_by_id(id).unwrap();
        let (vis, hid) = filter_streams_for_hardware(sample.clone(), &p, &settings, None, true);
        assert_eq!(vis.len(), 5, "profile {id} should keep everything except 8K");
        assert_eq!(hid.len(), 1);
        assert!(hid[0].reasons.contains(&"8K".to_string()));
    }

    // 5. Live external display override (1080p SDR) caps HDR/4K while keeping chip AV1 rule intact.
    let m5 = find_profile_by_id("pro_14_16_m5").unwrap();
    let ext_1080_sdr = DisplayOverride { max_height: 1080, hdr_capable: false };
    let (vis, hid) = filter_streams_for_hardware(sample, &m5, &settings, Some(&ext_1080_sdr), true);
    assert_eq!(vis.len(), 2, "M5 on 1080p SDR external should allow 1080p H264 + 1080p AV1");
    assert!(vis.iter().any(|s| s.title.contains("AV1")));
    assert!(hid.iter().any(|h| h.reasons.contains(&"SDR Display".to_string())));
    assert!(hid.iter().any(|h| h.reasons.contains(&"Above Panel Res".to_string())));
}

#[test]
fn test_strict_native_filter_excludes_unsupported_codecs_bitdepth_and_hdr() {
    use crate::hardware::{filter_streams_for_hardware, find_profile_by_id, select_autoplay_stream_index};
    use crate::provider::StreamCandidate;

    let make = |title: &str, quality: &str, res_rank: u8, hdr: Option<&str>, hdr_rank: u8| StreamCandidate {
        provider_id: "p1".to_string(),
        provider_name: "Test".to_string(),
        provider_kind: "stremio".to_string(),
        title: title.to_string(),
        name: String::new(),
        url: Some("https://cdn.example/v.mkv".to_string()),
        info_hash: None,
        file_idx: None,
        seeders: Some(50),
        sources: vec![],
        headers: HashMap::new(),
        subtitles: vec![],
        quality: quality.to_string(),
        hdr_tag: hdr.map(String::from),
        audio_tag: Some("E-AC-3".to_string()),
        size_text: Some("2.0 GB".to_string()),
        size_gb: Some(2.0),
        size_bytes: Some(2_000_000_000),
        languages: vec!["English".to_string()],
        is_hls: false,
        resolution_rank: res_rank,
        hdr_rank,
        audio_rank: 3,
        provider_order: 0,
    };

    let sample = vec![
        make("Movie.1080p.WEB-DL.H264.8bit", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.HEVC.10bit", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.H264.10bit.Hi10P", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.VP9", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.AV1.10bit", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.HDR10.HEVC", "1080p", 2, Some("HDR10"), 2),
        make("Movie.1080p.WEB-DL.HEVC.12bit", "1080p", 2, None, 0),
        make("Movie.1080p.WEB-DL.VC1", "1080p", 2, None, 0),
    ];
    let mut settings = crate::store::AppSettings::default();
    assert!(settings.hide_unsupported_streams, "strict native filter defaults ON");

    // 1. MacBook Air M1 (SDR, no HW AV1): only 8-bit H.264 and 10-bit SDR HEVC stay visible.
    let m1_air = find_profile_by_id("air_13_m1").unwrap();
    let (vis, hid) = filter_streams_for_hardware(sample.clone(), &m1_air, &settings, None, true);
    assert_eq!(vis.len(), 2, "only native 8-bit H.264 + 10-bit HEVC visible");
    assert_eq!(hid.len(), 6, "six unsupported streams hidden");
    let reason_of = |needle: &str| -> Vec<String> {
        hid.iter()
            .find(|h| h.stream.title.contains(needle))
            .map(|h| h.reasons.clone())
            .unwrap_or_default()
    };
    assert!(reason_of("Hi10P").contains(&"10-bit H.264".to_string()));
    assert!(reason_of("VP9").contains(&"Non-Native Codec".to_string()));
    assert!(reason_of("AV1").contains(&"No HW AV1".to_string()));
    assert!(reason_of("HDR10").contains(&"SDR Display".to_string()));
    assert!(reason_of("12bit").contains(&"12-Bit".to_string()));
    assert!(reason_of("VC1").contains(&"Non-Native Codec".to_string()));

    // Hidden streams are excluded from Smart Auto-Play selection.
    let pick = select_autoplay_stream_index(&vis, &settings).and_then(|i| vis.get(i));
    assert!(pick.is_some());
    assert!(!pick.unwrap().title.contains("AV1"));

    // 2. MacBook Air M3 (SDR, HW AV1): 10-bit AV1 becomes visible too.
    let m3_air = find_profile_by_id("air_13_m3").unwrap();
    let (vis_m3, hid_m3) = filter_streams_for_hardware(sample.clone(), &m3_air, &settings, None, true);
    assert_eq!(vis_m3.len(), 3);
    assert!(vis_m3.iter().any(|s| s.title.contains("AV1")));
    assert_eq!(hid_m3.len(), 5);

    // 3. Strict filter OFF: the native gate is skipped and all 1080p streams stay visible.
    settings.hide_unsupported_streams = false;
    let (vis_off, hid_off) = filter_streams_for_hardware(sample, &m1_air, &settings, None, true);
    assert_eq!(vis_off.len(), 8, "strict filter off shows every 1080p stream");
    assert_eq!(hid_off.len(), 0);
}

// =============================================================================
// Phase 2 Unified Telemetry Endpoint Tests
// =============================================================================

#[tokio::test]
async fn test_session_stats_direct_vs_unknown_404_and_pacing_labels() {
    use crate::diagnostics::{format_hdr_label, remux_pacing_state_label};
    use crate::hls_ring::RingStats;

    let dir = temp_test_dir("session-stats");
    let tools = ToolPaths {
        ffmpeg: None,
        ffprobe: None,
        dovi_tool: None,
        dovi_rpu_available: true,
        ffmpeg_version: None,
    };
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions = crate::session::SessionManager::new(tools, "http://127.0.0.1:11480".to_string(), probe_cache).unwrap();

    // Unknown session ID must return clean 404 JSON error.
    let err = sessions
        .session_stats("nonexistent-session", "MacBook Pro 14\" (M1 Pro)".to_string(), None)
        .await
        .expect_err("unknown session must return 404");
    assert_eq!(err.status, axum::http::StatusCode::NOT_FOUND);
    assert_eq!(err.code, "session_not_found");

    // Verify HDR label formatting.
    let dv8_video = VideoStreamInfo {
        stream_index: 0,
        codec: "hevc".to_string(),
        profile: Some("Main 10".to_string()),
        codec_tag: Some("dvh1".to_string()),
        width: 3840,
        height: 2160,
        pix_fmt: None,
        frame_rate: Some("23.976".to_string()),
        color_space: None,
        color_transfer: Some("smpte2084".to_string()),
        color_primaries: None,
        dynamic_range: DynamicRange::DolbyVision,
        dolby_vision: Some(crate::probe::DolbyVisionInfo {
            profile: 8,
            level: Some(6),
            bl_compat_id: 1,
            rpu_present: true,
            el_present: false,
            bl_present: true,
        }),
        remux_strategy: VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyDvDvh1,
            tag: Some("dvh1".to_string()),
            note: String::new(),
        },
    };
    assert_eq!(format_hdr_label(&dv8_video), "Dolby Vision P8");

    // Verify pacing state label math.
    let active = RingStats { highest_requested_seg: 2, highest_committed_seg: Some(6), endlist_received: false, ..Default::default() };
    assert_eq!(remux_pacing_state_label(&active), "active");
    let paused = RingStats { highest_requested_seg: 2, highest_committed_seg: Some(15), paused_ahead: true, endlist_received: false, ..Default::default() };
    assert_eq!(remux_pacing_state_label(&paused), "paused_ahead");
    let done = RingStats { highest_requested_seg: 2, highest_committed_seg: Some(4), endlist_received: true, ..Default::default() };
    assert_eq!(remux_pacing_state_label(&done), "complete");

    // Seed probe cache with direct MP4 HEVC+EAC3 and verify Direct Play session_stats has p2p=None, ring_buffer=None.
    let direct_url = "https://cdn.example/sample.mp4";
    sessions.probe_cache().put(direct_url, &crate::probe::ProbeReport {
        url: direct_url.to_string(),
        format_name: Some("mov,mp4".to_string()),
        duration_seconds: Some(1000.0),
        size_bytes: Some(2_500_000_000),
        bit_rate: None,
        video: Some(dv8_video),
        audio_streams: vec![AudioStreamInfo {
            stream_index: 1,
            audio_order: 0,
            codec: "eac3".to_string(),
            profile: None,
            channels: 6,
            channel_layout: None,
            sample_rate: Some(48000),
            bit_rate: None,
            language: Some("eng".to_string()),
            title: None,
            is_default: true,
            is_atmos: true,
            action: AudioAction::Copy,
            display_name: "E-AC-3 Atmos".to_string(),
        }],
        subtitle_streams: vec![],
        chapters: vec![],
        warnings: vec![],
    }).await;

    let created = sessions
        .create_session(direct_url, HashMap::new(), None, 0.0, false, AudioFallbackMode::Eac3, false, 0, true, "any")
        .await
        .expect("direct play bypass must succeed without ffmpeg");
    assert_eq!(created.playback_mode, "direct");

    let stats = sessions
        .session_stats(&created.session_id, "MacBook Pro 14\" (M1 Pro)".to_string(), None)
        .await
        .unwrap();
    assert_eq!(stats.playback_mode, "direct");
    assert!(stats.p2p.is_none());
    assert!(stats.ring_buffer.is_none());
    assert_eq!(stats.speed_source, "direct_player");
    assert!(stats.upstream_speed_bps.is_none());
    assert_eq!(stats.audio_mode.as_deref(), Some("passthrough"));
    assert_eq!(stats.hdr_format.as_deref(), Some("Dolby Vision P8"));
    assert!(stats.estimated_bitrate_bps.unwrap() > 2_000_000.0);

    sessions.delete_session(&created.session_id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

// =============================================================================
// Phase 3 Playback & Remux Polish Tests
// =============================================================================

#[test]
fn test_mkv_chapters_to_skip_segments_fallback() {
    use crate::probe::ChapterInfo;
    use crate::skip_segments::chapters_to_skip_segments;

    let chapters = vec![
        ChapterInfo { id: 1, title: "Previously On".to_string(), start_seconds: 0.0, end_seconds: 30.0 },
        ChapterInfo { id: 2, title: "OP - Main Theme".to_string(), start_seconds: 30.0, end_seconds: 120.0 },
        ChapterInfo { id: 3, title: "Part A".to_string(), start_seconds: 120.0, end_seconds: 720.0 },
        ChapterInfo { id: 4, title: "ED / Credits".to_string(), start_seconds: 1320.0, end_seconds: 1410.0 },
    ];
    let segs = chapters_to_skip_segments(&chapters);
    assert_eq!(segs.len(), 3);
    assert_eq!(segs[0].kind, "recap");
    assert_eq!(segs[1].kind, "intro");
    assert_eq!(segs[2].kind, "credits");
    assert_eq!(segs[1].source, "MKV Chapter");
    assert!((segs[1].start_seconds - 30.0).abs() < 0.01);
    assert!((segs[1].end_seconds - 120.0).abs() < 0.01);
}

#[test]
fn test_multi_audio_hls_master_playlist_and_var_stream_map() {
    use crate::ffmpeg::{
        build_multi_audio_hls_master_playlist, build_multi_audio_var_stream_map,
        select_compatible_audio_tracks,
    };

    let make_audio = |idx: usize, lang: &str, codec: &str, action: AudioAction| AudioStreamInfo {
        stream_index: idx,
        audio_order: idx,
        codec: codec.to_string(),
        profile: None,
        channels: 6,
        channel_layout: Some("5.1".to_string()),
        sample_rate: Some(48000),
        bit_rate: Some(640_000),
        language: Some(lang.to_string()),
        title: Some(format!("{lang} track")),
        is_default: idx == 1,
        is_atmos: codec == "eac3",
        action,
        display_name: format!("{lang} {codec}"),
    };

    let tracks = vec![
        make_audio(1, "eng", "eac3", AudioAction::Copy),
        make_audio(2, "jpn", "aac", AudioAction::Copy),
        make_audio(3, "fra", "truehd", AudioAction::TranscodeEac3), // incompatible -> skipped
        make_audio(4, "spa", "ac3", AudioAction::Copy),
        make_audio(5, "deu", "eac3", AudioAction::Copy), // 4th compatible -> capped at 3
    ];

    let selected = select_compatible_audio_tracks(&tracks, Some(2));
    assert_eq!(selected.len(), 3);
    assert_eq!(selected[0].language.as_deref(), Some("jpn"), "preferred track must be first");
    assert_eq!(selected[1].language.as_deref(), Some("eng"));
    assert_eq!(selected[2].language.as_deref(), Some("spa"));

    let master = build_multi_audio_hls_master_playlist(&selected, 18_000_000, "dvh1.08.06,ec-3", Some((3840, 2160)));
    assert!(master.contains("#EXT-X-MEDIA:TYPE=AUDIO"));
    assert!(master.contains("LANGUAGE=\"jpn\",DEFAULT=YES"));
    assert!(master.contains("LANGUAGE=\"eng\",DEFAULT=NO"));
    assert!(master.contains("LANGUAGE=\"spa\",DEFAULT=NO"));
    assert!(master.contains("RESOLUTION=3840x2160"));

    let map = build_multi_audio_var_stream_map(selected.len());
    assert_eq!(map, "v:0,agroup:audio a:0,agroup:audio,name:audio_0 a:1,agroup:audio,name:audio_1 a:2,agroup:audio,name:audio_2");
}

#[test]
fn test_smart_autoplay_selection_with_hardware_profile_and_rules() {
    use crate::hardware::{
        filter_streams_for_hardware, macbook_catalog, select_autoplay_stream,
    };
    use crate::provider::StreamCandidate;
    use crate::store::AppSettings;

    let make_candidate = |name: &str,
                          kind: &str,
                          url: Option<&str>,
                          res: u8,
                          hdr: u8,
                          audio: u8,
                          size_gb: f64,
                          langs: &[&str],
                          title: &str| StreamCandidate {
        provider_id: "p1".to_string(),
        provider_name: name.to_string(),
        provider_kind: kind.to_string(),
        title: title.to_string(),
        name: name.to_string(),
        url: url.map(|s| s.to_string()),
        info_hash: if url.is_none() {
            Some("0123456789abcdef0123456789abcdef01234567".to_string())
        } else {
            None
        },
        file_idx: Some(0),
        seeders: Some(80),
        sources: Vec::new(),
        headers: HashMap::new(),
        subtitles: Vec::new(),
        quality: if res == 4 { "4K".to_string() } else { "1080p".to_string() },
        hdr_tag: if hdr >= 2 { Some("DV".to_string()) } else { None },
        audio_tag: if audio >= 2 { Some("Atmos".to_string()) } else { Some("AAC".to_string()) },
        size_text: Some(format!("{size_gb:.1} GB")),
        size_gb: Some(size_gb),
        size_bytes: Some((size_gb * 1_000_000_000.0) as u64),
        languages: langs.iter().map(|s| s.to_string()).collect(),
        is_hls: false,
        resolution_rank: res,
        hdr_rank: hdr,
        audio_rank: audio,
        provider_order: 0,
    };

    let candidates = vec![
        make_candidate("Remux4K_AV1", "debrid", Some("https://cdn/av1.mkv"), 4, 2, 2, 65.0, &["eng"], "4K AV1 DV Atmos Remux"),
        make_candidate("Remux4K_HEVC", "debrid", Some("https://cdn/remux.mkv"), 4, 2, 2, 60.0, &["eng"], "4K HEVC DV Atmos Remux"),
        make_candidate("WebDL4K_HEVC", "debrid", Some("https://cdn/webdl.mkv"), 4, 2, 2, 18.0, &["eng"], "4K HEVC DV Atmos WEB-DL"),
        make_candidate("WebDL4K_JPN", "debrid", Some("https://cdn/jpn.mkv"), 4, 2, 2, 16.0, &["jpn"], "4K HEVC DV Atmos WEB-DL JPN"),
        make_candidate("Compact1080p", "debrid", Some("https://cdn/1080.mkv"), 2, 0, 1, 3.2, &["eng"], "1080p HEVC SDR"),
    ];

    let catalog = macbook_catalog();
    let m1_pro = catalog.iter().find(|p| p.id == "pro_14_m1_pro").expect("m1 pro profile");
    let air_m1 = catalog.iter().find(|p| p.id == "air_13_m1").expect("air m1 profile");

    // 1. M1 Pro balanced prefers 4K HEVC WEB-DL over 60 GB remux and skips AV1.
    let mut settings = AppSettings {
        preferred_audio_lang: "eng".to_string(),
        quality_priority: "balanced".to_string(),
        ..Default::default()
    };
    let (vis_pro, hidden_pro) = filter_streams_for_hardware(candidates.clone(), m1_pro, &settings, None, true);
    assert!(hidden_pro.iter().any(|h| h.stream.provider_name == "Remux4K_AV1"));
    let pick_bal = select_autoplay_stream(&vis_pro, &settings).expect("pick balanced");
    assert_eq!(pick_bal.provider_name, "WebDL4K_HEVC");

    // 2. Highest fidelity picks 60 GB 4K HEVC DV Atmos Remux (still skipping AV1).
    settings.quality_priority = "highest_fidelity".to_string();
    let pick_hi = select_autoplay_stream(&vis_pro, &settings).expect("pick highest");
    assert_eq!(pick_hi.provider_name, "Remux4K_HEVC");

    // 3. Preferred Japanese audio overrides English when matched.
    settings.preferred_audio_lang = "jpn".to_string();
    let pick_jpn = select_autoplay_stream(&vis_pro, &settings).expect("pick jpn");
    assert_eq!(pick_jpn.provider_name, "WebDL4K_JPN");

    // 4. Bandwidth saver on MacBook Air M1 (SDR, no HW AV1) picks 1080p SDR compact file.
    settings.preferred_audio_lang = "eng".to_string();
    settings.quality_priority = "bandwidth_saver".to_string();
    let (vis_air, _) = filter_streams_for_hardware(candidates, air_m1, &settings, None, true);
    assert_eq!(vis_air.len(), 1);
    let pick_air = select_autoplay_stream(&vis_air, &settings).expect("pick air");
    assert_eq!(pick_air.provider_name, "Compact1080p");
}

#[tokio::test]
async fn test_download_lifecycle_storage_and_local_resolution_override() {
    use crate::downloads::{compute_download_storage_bytes, find_local_download_for_media};
    use crate::store::{AppStore, DownloadRecord};

    let dir = temp_test_dir("downloads-lifecycle");
    let store = AppStore::load_from_path(dir.join("state.json"));
    let video_path = dir.join("Dune.Part.Two.2024.mkv");
    std::fs::write(&video_path, vec![0u8; 4096]).expect("write mock video");

    // 1. Queued
    let rec = DownloadRecord {
        id: "dl_test_1".to_string(),
        title: "Dune: Part Two".to_string(),
        url: "https://cdn.example/dune2.mkv".to_string(),
        headers: HashMap::new(),
        mode: "direct".to_string(),
        output_path: video_path.display().to_string(),
        subtitle_paths: vec![],
        status: "queued".to_string(),
        downloaded_bytes: 0,
        total_bytes: Some(4096),
        progress: 0.0,
        error: None,
        imdb_id: Some("tt15239678".to_string()),
        media_type: Some("movie".to_string()),
        season: None,
        episode: None,
        series_id: None,
        series_title: None,
        poster: None,
        year: None,
        group_id: None,
        created_at: 100,
    };
    store.update(|s| { s.downloads.push(rec.clone()); Ok(()) }).await.unwrap();
    assert!(find_local_download_for_media(&store.read(|s| s.downloads.clone()).await, "tt15239678", None, None).is_none());

    // 2. Downloading -> Paused
    store.update(|s| {
        let d = &mut s.downloads[0];
        d.status = "downloading".to_string();
        d.downloaded_bytes = 2048;
        d.progress = 0.5;
        Ok(())
    }).await.unwrap();
    assert_eq!(compute_download_storage_bytes(&store.read(|s| s.downloads.clone()).await), 2048);

    store.update(|s| { s.downloads[0].status = "paused".to_string(); Ok(()) }).await.unwrap();
    assert!(find_local_download_for_media(&store.read(|s| s.downloads.clone()).await, "tt15239678", None, None).is_none());

    // 3. Completed -> resolves locally for Continue Watching / Details!
    store.update(|s| {
        let d = &mut s.downloads[0];
        d.status = "completed".to_string();
        d.downloaded_bytes = 4096;
        d.progress = 1.0;
        Ok(())
    }).await.unwrap();

    let snapshot = store.read(|s| s.downloads.clone()).await;
    assert_eq!(compute_download_storage_bytes(&snapshot), 4096);
    let found = find_local_download_for_media(&snapshot, "tt15239678", None, None)
        .expect("completed download should resolve locally");
    assert_eq!(found.output_path, video_path.display().to_string());
    // Wrong season/episode must not match movie download.
    assert!(find_local_download_for_media(&snapshot, "tt15239678", Some(1), Some(1)).is_none());

    // 4. Deleted
    store.update(|s| { s.downloads.retain(|d| d.id != "dl_test_1"); Ok(()) }).await.unwrap();
    let after = store.read(|s| s.downloads.clone()).await;
    assert!(after.is_empty());
    assert_eq!(compute_download_storage_bytes(&after), 0);
}

#[tokio::test]
async fn test_duplicate_movie_and_episode_download_prevention() {
    use crate::downloads::{is_duplicate_download, DownloadManager, DownloadMediaHint};

    let dir = temp_test_dir("downloads-duplicate");
    let store = AppStore::load_from_path(dir.join("state.json"));
    let make_record = |id: &str,
                       imdb: &str,
                       status: &str,
                       season: Option<u32>,
                       episode: Option<u32>| DownloadRecord {
        id: id.to_string(),
        title: format!("Title {id}"),
        url: "https://example.com/video.mkv".to_string(),
        headers: HashMap::new(),
        mode: "direct".to_string(),
        output_path: dir.join(format!("{id}.mkv")).display().to_string(),
        subtitle_paths: Vec::new(),
        status: status.to_string(),
        downloaded_bytes: 0,
        total_bytes: None,
        progress: 0.0,
        error: None,
        imdb_id: Some(imdb.to_string()),
        media_type: Some((if season.is_some() { "episode" } else { "movie" }).to_string()),
        season,
        episode,
        series_id: None,
        series_title: None,
        poster: None,
        year: None,
        group_id: None,
        created_at: 10,
    };

    store
        .update(|s| {
            s.downloads
                .push(make_record("dl_movie", "tt1000001", "completed", None, None));
            s.downloads
                .push(make_record("dl_ep", "tt2000002", "queued", Some(1), Some(1)));
            Ok(())
        })
        .await
        .unwrap();

    let snapshot = store.read(|s| s.downloads.clone()).await;
    assert!(is_duplicate_download(&snapshot, Some("tt1000001"), None, None));
    assert!(!is_duplicate_download(
        &snapshot,
        Some("tt1000001"),
        Some(1),
        Some(1)
    ));
    assert!(is_duplicate_download(
        &snapshot,
        Some("tt2000002"),
        Some(1),
        Some(1)
    ));
    assert!(!is_duplicate_download(
        &snapshot,
        Some("tt2000002"),
        Some(1),
        Some(2)
    ));
    assert!(!is_duplicate_download(&snapshot, Some("tt9999999"), None, None));
    assert!(!is_duplicate_download(&snapshot, None, None, None));

    let mgr = DownloadManager::new(
        store.clone(),
        HttpClient::new(),
        ToolPaths {
            ffmpeg: None,
            ffprobe: None,
            dovi_tool: None,
            dovi_rpu_available: false,
            ffmpeg_version: None,
        },
    );
    let (movie, movie_created) = mgr
        .enqueue(
            "Movie".to_string(),
            "https://example.com/movie.mkv".to_string(),
            HashMap::new(),
            "direct".to_string(),
            DownloadMediaHint {
                imdb_id: Some("tt1000001".to_string()),
                media_type: Some("movie".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!movie_created);
    assert_eq!(movie.id, "dl_movie");

    let (episode, episode_created) = mgr
        .enqueue(
            "Episode".to_string(),
            "https://example.com/ep.mkv".to_string(),
            HashMap::new(),
            "direct".to_string(),
            DownloadMediaHint {
                imdb_id: Some("tt2000002".to_string()),
                media_type: Some("episode".to_string()),
                season: Some(1),
                episode: Some(1),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!episode_created);
    assert_eq!(episode.id, "dl_ep");
    assert_eq!(store.read(|s| s.downloads.len()).await, 2);

    // Failed or cancelled jobs must not block a retry.
    store
        .update(|s| {
            s.downloads.retain(|d| d.id != "dl_ep");
            s.downloads.push(make_record(
                "dl_failed",
                "tt3000003",
                "failed",
                Some(2),
                Some(3),
            ));
            Ok(())
        })
        .await
        .unwrap();
    let after = store.read(|s| s.downloads.clone()).await;
    assert!(!is_duplicate_download(
        &after,
        Some("tt3000003"),
        Some(2),
        Some(3)
    ));

    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn test_organized_season_folder_filename_and_macos_sanitization() {
    use crate::downloads::{build_download_output_path, sanitize_path_component, DownloadMediaHint};
    use std::path::PathBuf;

    let series = sanitize_path_component("Star Wars: A/New \"Hope\"?");
    assert!(!series.is_empty());
    assert!(!series.contains('/'));
    assert!(!series.contains(':'));
    assert!(!series.contains('\\'));
    assert!(!series.contains('"'));
    assert!(!series.contains('?'));

    let traversal = sanitize_path_component("../../etc/passwd");
    assert!(!traversal.contains('/'));
    assert!(!traversal.contains(".."));
    assert!(!traversal.starts_with('.'));

    let hint = DownloadMediaHint {
        media_type: Some("episode".to_string()),
        season: Some(1),
        episode: Some(2),
        series_title: Some("Star Wars: A/New \"Hope\"?".to_string()),
        ..Default::default()
    };
    let path = build_download_output_path(
        "/Users/test/Downloads",
        "Ignored Display Title [1080p]",
        "mkv",
        &hint,
        "dl_1",
    );
    assert_eq!(
        path,
        PathBuf::from("/Users/test/Downloads")
            .join(&series)
            .join("Season 01")
            .join(format!("{series} - S01E02.mkv"))
    );
    assert!(path.to_string_lossy().contains("/Season 01/"));

    let season9 = DownloadMediaHint {
        season: Some(9),
        episode: Some(10),
        series_title: Some("Show".to_string()),
        ..Default::default()
    };
    let p9 = build_download_output_path("/D", "Show S09E10", "mp4", &season9, "dl_2");
    assert_eq!(
        p9,
        PathBuf::from("/D/Show/Season 09/Show - S09E10.mp4")
    );

    let movie = build_download_output_path(
        "/D",
        "Dune: Part Two [1080p]",
        "mkv",
        &DownloadMediaHint {
            year: Some(2024),
            ..Default::default()
        },
        "dl_3",
    );
    assert_eq!(
        movie.file_name().and_then(|n| n.to_str()),
        Some("Dune_ Part Two [1080p] (2024).mkv")
    );
}

#[test]
fn test_download_metadata_deserializes_old_and_new_state() {
    let old_json = r#"{
        "downloads": [{
            "id": "dl_old",
            "title": "Old Movie",
            "url": "https://example.com/old.mkv",
            "mode": "direct",
            "output_path": "/tmp/Old Movie.mkv",
            "status": "completed",
            "downloaded_bytes": 123,
            "total_bytes": 123,
            "created_at": 42
        }]
    }"#;
    let old: crate::store::PersistedState =
        serde_json::from_str(old_json).expect("old state must parse");
    assert_eq!(old.downloads.len(), 1);
    let dl = &old.downloads[0];
    assert_eq!(dl.id, "dl_old");
    assert_eq!(dl.status, "completed");
    assert!(dl.headers.is_empty());
    assert!(dl.media_type.is_none());
    assert!(dl.series_id.is_none());
    assert!(dl.group_id.is_none());
    assert!(dl.series_title.is_none());
    assert!(dl.poster.is_none());
    assert!(dl.year.is_none());
    assert!(dl.season.is_none());
    assert!(dl.episode.is_none());

    let new_json = r#"{
        "downloads": [{
            "id": "dl_ep",
            "title": "Show S01E02",
            "url": "https://example.com/ep.mkv",
            "mode": "direct",
            "output_path": "/tmp/Show/Season 01/Show - S01E02.mkv",
            "status": "queued",
            "downloaded_bytes": 0,
            "total_bytes": null,
            "created_at": 7,
            "media_type": "episode",
            "series_id": "tt1234567",
            "series_title": "Show",
            "season": 1,
            "episode": 2,
            "group_id": "tt1234567:s1",
            "poster": "https://example.com/poster.jpg",
            "year": 2020
        }]
    }"#;
    let new: crate::store::PersistedState =
        serde_json::from_str(new_json).expect("new state must parse");
    let dl = &new.downloads[0];
    assert_eq!(dl.media_type.as_deref(), Some("episode"));
    assert_eq!(dl.series_id.as_deref(), Some("tt1234567"));
    assert_eq!(dl.series_title.as_deref(), Some("Show"));
    assert_eq!(dl.group_id.as_deref(), Some("tt1234567:s1"));
    assert_eq!(dl.poster.as_deref(), Some("https://example.com/poster.jpg"));
    assert_eq!(dl.year, Some(2020));
    assert_eq!(dl.season, Some(1));
    assert_eq!(dl.episode, Some(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_live_ffmpeg_to_axum_single_and_multi_audio_within_5s() {
    use crate::ffmpeg::{build_hls_put_multi_audio_output_args, build_hls_put_output_args};
    use crate::hls_ring::{HlsRingBuffer, RingConfig};
    use std::time::Instant;

    let ffmpeg_bin = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffmpeg");
    if !std::path::Path::new(ffmpeg_bin).is_file() {
        eprintln!("skipping live ffmpeg->axum integration test: vendor ffmpeg not present");
        return;
    }

    let dir = temp_test_dir("live-ffmpeg-axum-e2e");
    let mkv_single = dir.join("single.mkv");
    let mkv_multi = dir.join("multi.mkv");

    // 1. Generate real 4-second testsrc2 + 440Hz MKV (single-audio).
    let st1 = Command::new(ffmpeg_bin)
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "testsrc2=duration=4:size=640x360:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=4",
            "-c:v", "libx264", "-g", "48", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "96k",
            mkv_single.to_str().unwrap(),
        ])
        .status()
        .await
        .unwrap();
    assert!(st1.success(), "single-audio synthetic MKV generation failed");

    // 2. Generate real 4-second testsrc2 + dual-audio MKV (multi-audio var_stream_map).
    let st2 = Command::new(ffmpeg_bin)
        .args([
            "-y", "-v", "error",
            "-f", "lavfi", "-i", "testsrc2=duration=4:size=640x360:rate=24",
            "-f", "lavfi", "-i", "sine=frequency=440:duration=4",
            "-f", "lavfi", "-i", "sine=frequency=880:duration=4",
            "-map", "0:0", "-map", "1:0", "-map", "2:0",
            "-c:v", "libx264", "-g", "48", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "96k",
            "-metadata:s:a:0", "language=eng",
            "-metadata:s:a:1", "language=jpn",
            mkv_multi.to_str().unwrap(),
        ])
        .status()
        .await
        .unwrap();
    assert!(st2.success(), "multi-audio synthetic MKV generation failed");

    // Bind real axum HLS router on 127.0.0.1:0 with PUT + POST + 128MB body limit + error logger.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let base_url = format!("http://127.0.0.1:{port}");
    let ring_multi = HlsRingBuffer::new(RingConfig::default());
    let _ = &ring_multi;

    let tools = ToolPaths {
        ffmpeg: Some(PathBuf::from(ffmpeg_bin)),
        ffprobe: Some(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bin/ffprobe"))),
        dovi_tool: None,
        dovi_rpu_available: true,
        ffmpeg_version: None,
    };
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions = crate::session::SessionManager::new(tools, base_url.clone(), probe_cache).unwrap();
    let (ingest_base, ingest_srv) = crate::hls_ingest::spawn_hls_ingest_server(sessions.clone()).await.unwrap();
    sessions.set_ingest_base_url(ingest_base.clone()).await;
    let store = AppStore::load_from_path(dir.join("state.json"));
    let http = HttpClient::new();
    let downloads = crate::downloads::DownloadManager::new(store.clone(), http.clone(), sessions.tools().clone());
    let state = crate::AppState {
        sessions: sessions.clone(),
        store,
        http,
        downloads,
        torrserver: crate::debrid::TorrServerManager::default(),
        imdb_tmdb_cache: std::sync::Arc::new(tokio::sync::RwLock::new(HashMap::new())),
        recent_errors: crate::diagnostics::ErrorLogBuffer::new(),
        base_url: base_url.clone(),
    };

    let put_router = axum::Router::new()
        .route(
            "/internal/hls/{session_id}/g/{gen}/{token}/{file}",
            axum::routing::put(crate::internal_hls_put_handler)
                .post(crate::internal_hls_put_handler),
        )
        .layer(axum::extract::DefaultBodyLimit::max(128 * 1024 * 1024));

    let app = axum::Router::new()
        .route(
            "/hls/{session_id}/g/{gen}/{file}",
            axum::routing::get(crate::hls_gen_file_handler),
        )
        .merge(put_router)
        .layer(axum::middleware::from_fn(crate::log_internal_hls_errors))
        .with_state(state);

    let srv = tokio::spawn(async move {
        axum::serve(crate::NoDelayListener(listener), app).await.unwrap();
    });

    let client = reqwest::Client::new();

    // --- Mode A: Single-audio production HTTP PUT args via SessionManager ---
    let t0 = Instant::now();
    let sess = sessions
        .create_session(
            mkv_single.to_str().unwrap(),
            HashMap::new(),
            None,
            0.0,
            false,
            AudioFallbackMode::Eac3,
            false,
            0,
            true,
            "any",
        )
        .await
        .expect("single-audio live ffmpeg->ingest->axum session must succeed");
    assert!(t0.elapsed() < Duration::from_secs(5), "single-audio startup took {:?}", t0.elapsed());

    let single_args = build_hls_put_output_args("http://127.0.0.1:9999/internal/hls/s/g/1/t");
    assert!(single_args.windows(2).any(|w| w[0] == "-http_persistent" && w[1] == "0"));
    assert!(single_args.iter().any(|a| a.starts_with("http://127.0.0.1:9999/") && a.ends_with("/seg_%05d.m4s")));

    let pl_resp = client.get(&sess.playlist_url).send().await.unwrap();
    assert_eq!(pl_resp.status(), 200);
    assert_eq!(pl_resp.headers().get("content-type").unwrap(), "application/vnd.apple.mpegurl");
    let pl_text = pl_resp.text().await.unwrap();
    assert!(pl_text.contains("init.mp4"));
    assert!(pl_text.contains(".m4s"));

    let init_url = sess.playlist_url.replace("playlist.m3u8", "init.mp4");
    let init_resp = client.get(&init_url).send().await.unwrap();
    assert_eq!(init_resp.status(), 200);
    assert_eq!(init_resp.headers().get("content-type").unwrap(), "video/mp4");
    assert!(!init_resp.bytes().await.unwrap().is_empty());

    sessions.delete_session(&sess.session_id).await.unwrap();

    // --- Mode B: Multi-audio -var_stream_map via production half-close-safe ingest server ---
    let multi_sess_id = "s-multi-e2e";
    let (multi_token, multi_ring) = sessions.register_test_ring(multi_sess_id, 1).await;
    let multi_put_base = format!("{ingest_base}/internal/hls/{multi_sess_id}/g/1/{multi_token}");
    let multi_args = build_hls_put_multi_audio_output_args(
        &multi_put_base,
        "v:0,agroup:audio a:0,agroup:audio,name:audio_0 a:1,agroup:audio,name:audio_1",
    );
    let t1 = Instant::now();
    let multi_out = Command::new(ffmpeg_bin)
        .current_dir(&dir)
        .args(["-hide_banner", "-loglevel", "warning", "-nostdin"])
        .args(["-i", mkv_multi.to_str().unwrap()])
        .args(["-map", "0:0", "-map", "0:1", "-map", "0:2", "-sn", "-dn", "-c:v", "copy", "-c:a", "copy"])
        .args(&multi_args)
        .output()
        .await
        .unwrap();
    assert!(
        multi_out.status.success(),
        "multi-audio ffmpeg failed: {}",
        String::from_utf8_lossy(&multi_out.stderr)
    );
    assert!(t1.elapsed() < Duration::from_secs(5), "multi-audio startup took {:?}", t1.elapsed());
    tokio::time::timeout(Duration::from_secs(2), multi_ring.wait_until_ready())
        .await
        .expect("multi-audio ring must be ready");

    let names = multi_ring.committed_filenames().await;
    assert!(names.iter().any(|n| n == "init_0.mp4"), "missing init_0.mp4 in {names:?}");
    assert!(names.iter().any(|n| n == "init_audio_0.mp4"), "missing init_audio_0.mp4 in {names:?}");
    assert!(names.iter().any(|n| n == "seg_0_00000.m4s"), "missing seg_0_00000.m4s in {names:?}");
    assert!(names.iter().any(|n| n == "seg_audio_0_00000.m4s"), "missing seg_audio_0_00000.m4s in {names:?}");
    assert!(names.iter().any(|n| n == "master.m3u8"), "missing master.m3u8 in {names:?}");

    let master_resp = client.get(format!("{base_url}/hls/{multi_sess_id}/g/1/master.m3u8")).send().await.unwrap();
    assert_eq!(master_resp.status(), 200);
    assert_eq!(master_resp.headers().get("content-type").unwrap(), "application/vnd.apple.mpegurl");
    let seg_resp = client.get(format!("{base_url}/hls/{multi_sess_id}/g/1/seg_0_00000.m4s")).send().await.unwrap();
    assert_eq!(seg_resp.status(), 200);
    assert_eq!(seg_resp.headers().get("content-type").unwrap(), "video/mp4");

    // --- Verify half-close PUT (`shutdown(SHUT_WR)`) still commits and returns 200 OK ---
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let addr = ingest_base.strip_prefix("http://").unwrap();
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let req = format!(
            "PUT /internal/hls/{multi_sess_id}/g/1/{multi_token}/init_hc.mp4 HTTP/1.1\r\nHost: {addr}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\nTEST\r\n0\r\n\r\n"
        );
        s.write_all(req.as_bytes()).await.unwrap();
        s.shutdown().await.unwrap();
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp).await;
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "half-close PUT must return 200 OK, got {resp:?}");
        assert_eq!(multi_ring.get_file("init_hc.mp4").await.as_deref(), Some(&b"TEST"[..]));
    }

    // Confirm zero .m4s files were written to disk in the working/temp directory.
    let disk_m4s: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("m4s"))
        .collect();
    assert!(disk_m4s.is_empty(), "expected zero .m4s files on disk, found {disk_m4s:?}");

    let _ = sessions.delete_session(multi_sess_id).await;
    ingest_srv.abort();
    srv.abort();
    let _ = std::fs::remove_dir_all(&dir);
}

// =============================================================================
// Memory & RAM Buffer Tests
// =============================================================================

#[tokio::test]
async fn test_hls_ring_custom_ram_budget_low_bitrate_fill_past_22_segments() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    // ~5 Mbps stream: ~3.75 MB per 6-second fMP4 segment.
    let seg_len = 3_932_160usize;
    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 512 * 1024 * 1024,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    assert!(ring.commit_file("init.mp4", Bytes::from(vec![1u8; 1024])).await);
    let mut playlist = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n");
    for i in 0..24u64 {
        playlist.push_str(&format!("#EXTINF:6.0,\nseg_{i:05}.m4s\n"));
    }
    assert!(ring.commit_file("playlist.m3u8", Bytes::from(playlist)).await);
    for i in 0..24u64 {
        assert!(
            ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; seg_len]))
                .await
        );
    }
    // Past the old 22-segment cap: ffmpeg must keep filling the RAM budget.
    assert!(
        tokio::time::timeout(
            Duration::from_millis(500),
            ring.wait_for_backpressure("seg_00024.m4s")
        )
        .await
        .is_ok(),
        "low-bitrate stream must keep buffering past 22 segments"
    );
    let st = ring.stats().await;
    assert_eq!(st.buffered_segments, 24, "all 24 segments stay in RAM under a 512 MB budget");
    assert!(st.total_bytes >= 24 * seg_len);
    assert!(st.total_bytes < 512 * 1024 * 1024);
    assert!(
        (st.ram_buffered_seconds - 144.0).abs() < 0.01,
        "24 x 6s segments = 144s, got {}",
        st.ram_buffered_seconds
    );
    assert_eq!(st.buffer_limit_bytes, 512 * 1024 * 1024);
    assert!(!st.paused_ahead);

    // Pacing pauses ahead PUTs at >= 92% of the configured RAM budget.
    let small = HlsRingBuffer::new(RingConfig {
        max_bytes: 16 * 1024 * 1024,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    let mb = 1024 * 1024;
    assert!(small.commit_file("init.mp4", Bytes::from(vec![1u8; 4096])).await);
    for i in 0..14u64 {
        assert!(
            small
                .commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb]))
                .await
        );
    }
    assert!(
        tokio::time::timeout(Duration::from_millis(200), small.wait_for_backpressure("seg_00014.m4s"))
            .await
            .is_ok(),
        "below 92% of the RAM budget must not pause"
    );
    assert!(small.commit_file("seg_00014.m4s", Bytes::from(vec![0u8; mb])).await);
    let r_wait = small.clone();
    let waiter = tokio::spawn(async move { r_wait.wait_for_backpressure("seg_00015.m4s").await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!waiter.is_finished(), "at >= 92% of RAM budget ahead PUT must pause");
    // Raising the budget wakes the paused waiter immediately.
    small
        .update_config(RingConfig {
            max_bytes: 64 * 1024 * 1024,
            rewind_percent: 15,
            forward_buffer_sec: 90,
            prebuffer_while_paused: true,
        })
        .await;
    let resumed = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("raising the RAM budget must wake the paused PUT")
        .unwrap();
    assert!(resumed);
}

#[tokio::test]
async fn test_buffer_settings_live_hot_reload_wakes_waiter_and_trims_init_pinned() {
    use axum::body::Bytes;
    use crate::store::{AppStore, BufferSettingsUpdate};

    let dir = temp_test_dir("buffer-hot-reload");
    let store = AppStore::load_from_path(dir.join("state.json"));
    let tools = crate::ffmpeg::ToolPaths::discover();
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions = crate::session::SessionManager::new(
        tools,
        "http://127.0.0.1:11480".to_string(),
        probe_cache,
    )
    .unwrap();
    sessions
        .set_ring_config(crate::hls_ring::RingConfig {
            max_bytes: 128 * 1024 * 1024,
            rewind_percent: 15,
            forward_buffer_sec: 90,
            prebuffer_while_paused: true,
        })
        .await;
    let (token, ring) = sessions.register_test_ring("sess-hot", 1).await;
    assert!(!token.is_empty());

    // Fill the 128 MB ring to >= 92% with 2 MB segments so ahead PUTs pause.
    let mb2 = 2 * 1024 * 1024;
    assert!(ring.commit_file("init.mp4", Bytes::from(vec![1u8; 4096])).await);
    for i in 0..59u64 {
        assert!(
            ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb2]))
                .await
        );
    }
    let r_wait = ring.clone();
    let waiter = tokio::spawn(async move { r_wait.wait_for_backpressure("seg_00059.m4s").await });
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!waiter.is_finished(), "PUT must pause at 92% of the 128 MB budget");

    // Raising ram_buffer_limit_mb via the live endpoint wakes the paused PUT immediately.
    let saved = crate::apply_buffer_settings_update(
        &sessions,
        &store,
        None,
        BufferSettingsUpdate {
            ram_buffer_limit_mb: Some(512),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.ram_buffer_limit_mb, 512);
    let resumed = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("raising ram_buffer_limit_mb must wake the paused PUT")
        .unwrap();
    assert!(resumed);
    assert_eq!(ring.config().await.max_bytes, 512 * 1024 * 1024);

    // Advance playback so segments 0..57 sit behind the playhead.
    assert!(ring.get_file("seg_00058.m4s").await.is_some());
    assert!(ring.commit_file("seg_00059.m4s", Bytes::from(vec![0u8; mb2])).await);
    let before = ring.stats().await;
    assert!(before.buffered_segments > 10);

    // Lowering the limit + rewind reserve trims behind-playhead segments and pins init.mp4.
    let saved = crate::apply_buffer_settings_update(
        &sessions,
        &store,
        None,
        BufferSettingsUpdate {
            ram_buffer_limit_mb: Some(128),
            ram_rewind_percent: Some(5),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.ram_buffer_limit_mb, 128);
    assert_eq!(saved.ram_rewind_percent, 5);
    let after = ring.stats().await;
    assert!(
        after.evicted_segments > before.evicted_segments,
        "lowering the limit must evict behind-playhead segments"
    );
    assert_eq!(after.buffer_limit_bytes, 128 * 1024 * 1024);
    assert!(ring.get_file("init.mp4").await.is_some(), "init.mp4 must stay pinned");
    assert!(ring.get_file("seg_00058.m4s").await.is_some(), "active segment must stay readable");
    let names = ring.committed_filenames().await;
    let behind = names
        .iter()
        .filter(|n| n.starts_with("seg_") && n.as_str() < "seg_00058.m4s")
        .count();
    assert!(
        behind <= 3,
        "5% rewind reserve of 128 MB (~6.4 MB) must keep at most 3 x 2 MB behind segments, got {behind}"
    );

    // Settings are persisted to state.json.
    let reloaded = AppStore::load_from_path(dir.join("state.json"));
    assert_eq!(reloaded.read(|s| s.settings.ram_buffer_limit_mb).await, 128);
    assert_eq!(reloaded.read(|s| s.settings.ram_rewind_percent).await, 5);

    let _ = sessions.delete_session("sess-hot").await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_buffer_settings_validation_and_clamping() {
    use crate::store::{AppStore, BufferSettingsUpdate};

    let dir = temp_test_dir("buffer-validate");
    let store = AppStore::load_from_path(dir.join("state.json"));
    let tools = crate::ffmpeg::ToolPaths::discover();
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions = crate::session::SessionManager::new(
        tools,
        "http://127.0.0.1:11480".to_string(),
        probe_cache,
    )
    .unwrap();

    // Invalid low values (0 MB, negative rewind, tiny numeric inputs) clamp to safe minimums.
    let saved = crate::apply_buffer_settings_update(
        &sessions,
        &store,
        None,
        BufferSettingsUpdate {
            ram_buffer_limit_mb: Some(0),
            ram_rewind_percent: Some(-10),
            avplayer_forward_buffer_sec: Some(1),
            torrserver_cache_mb: Some(1),
            prebuffer_while_paused: Some(false),
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.ram_buffer_limit_mb, 128, "0 MB clamps to minimum 128 MB");
    assert_eq!(saved.ram_rewind_percent, 5, "negative rewind clamps to 5%");
    assert_eq!(saved.avplayer_forward_buffer_sec, 15);
    assert_eq!(saved.torrserver_cache_mb, 64);
    assert!(!saved.prebuffer_while_paused);

    // Oversized values clamp to maximums.
    let saved = crate::apply_buffer_settings_update(
        &sessions,
        &store,
        None,
        BufferSettingsUpdate {
            ram_buffer_limit_mb: Some(99_999),
            ram_rewind_percent: Some(99),
            avplayer_forward_buffer_sec: Some(9999),
            torrserver_cache_mb: Some(9999),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.ram_buffer_limit_mb, 4096);
    assert_eq!(saved.ram_rewind_percent, 35);
    assert_eq!(saved.avplayer_forward_buffer_sec, 180);
    assert_eq!(saved.torrserver_cache_mb, 1024);

    // Negative values clamp instead of erroring, and untouched fields persist.
    let saved = crate::apply_buffer_settings_update(
        &sessions,
        &store,
        None,
        BufferSettingsUpdate {
            ram_buffer_limit_mb: Some(-50),
            ram_rewind_percent: Some(-5),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(saved.ram_buffer_limit_mb, 128);
    assert_eq!(saved.ram_rewind_percent, 5);
    assert_eq!(saved.torrserver_cache_mb, 1024, "untouched field stays persisted");
    let cfg = sessions.ring_config_snapshot().await;
    assert_eq!(cfg.max_bytes, 128 * 1024 * 1024);
    assert_eq!(cfg.rewind_percent, 5);

    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn test_memory_pressure_pauses_ahead_buffering_and_trims_behind() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 512 * 1024 * 1024,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    let mb = 1024 * 1024;
    assert!(ring.commit_file("init.mp4", Bytes::from(vec![1u8; 4096])).await);
    for i in 0..18u64 {
        assert!(
            ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb]))
                .await
        );
    }
    // Playback at seg 10 keeps segments 0..9 behind the playhead, with 7 segments
    // (11..17) of forward cushion ahead of it.
    assert!(ring.get_file("seg_00010.m4s").await.is_some());
    let before = ring.stats().await;
    assert_eq!(before.buffered_segments, 18);

    let r_wait = ring.clone();
    let waiter = tokio::spawn(async move { r_wait.wait_for_backpressure("seg_00018.m4s").await });

    ring.set_memory_pressure(true).await;
    let st = ring.stats().await;
    assert!(st.memory_pressure);
    // Behind-playhead memory shrank to the minimum safe window.
    let names = ring.committed_filenames().await;
    let behind = names
        .iter()
        .filter(|n| n.starts_with("seg_") && n.as_str() < "seg_00010.m4s")
        .count();
    assert!(behind <= 1, "expected <= 1 behind segment under memory pressure, got {behind}");
    assert!(ring.get_file("init.mp4").await.is_some());
    // Active playback reads still work during memory pressure.
    assert!(ring.get_file("seg_00010.m4s").await.is_some());
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert!(!waiter.is_finished(), "ahead buffering must pause under memory pressure");

    // Pressure clears -> ahead PUT resumes and buffering returns to normal.
    ring.set_memory_pressure(false).await;
    let resumed = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .expect("clearing memory pressure must resume ahead buffering")
        .unwrap();
    assert!(resumed);
    assert!(!ring.stats().await.memory_pressure);
}

#[tokio::test]
async fn test_ring_dynamic_buffer_sizing_scales_and_clamps_to_user_cap() {
    use crate::hls_ring::{
        compute_dynamic_ring_target_bytes, HlsRingBuffer, RingConfig, DYNAMIC_RING_TARGET_SECONDS,
        MIN_DYNAMIC_RING_BYTES,
    };

    let mb = 1024 * 1024;
    let cap = 1024 * mb;
    let floor = MIN_DYNAMIC_RING_BYTES.min(cap);

    // ~5 Mbps 720p (625 KB/s) stays at the safe floor.
    let p720 = compute_dynamic_ring_target_bytes(Some(625_000.0), cap);
    assert_eq!(p720, floor);
    // ~12 Mbps 1080p (1.5 MB/s) scales above the floor.
    let p1080 = compute_dynamic_ring_target_bytes(Some(1_500_000.0), cap);
    assert!(p1080 > floor, "1080p target {p1080} should exceed floor {floor}");
    // ~60 Mbps 4K (7.5 MB/s) scales larger than 1080p but never above the cap.
    let p4k = compute_dynamic_ring_target_bytes(Some(7_500_000.0), cap);
    assert_eq!(p4k, (7_500_000.0 * DYNAMIC_RING_TARGET_SECONDS) as usize);
    assert!(p1080 < p4k, "4K target {p4k} should exceed 1080p target {p1080}");
    assert!(p4k <= cap);

    // Strictly clamped to the user's configured RAM cap.
    assert_eq!(compute_dynamic_ring_target_bytes(Some(100_000_000.0), 256 * mb), 256 * mb);
    // Unknown/invalid bitrate falls back to the configured cap.
    assert_eq!(compute_dynamic_ring_target_bytes(None, 512 * mb), 512 * mb);
    assert_eq!(compute_dynamic_ring_target_bytes(Some(f64::NAN), 512 * mb), 512 * mb);
    // A tiny configured cap is never exceeded by the floor.
    assert_eq!(compute_dynamic_ring_target_bytes(Some(1_000.0), 16 * mb), 16 * mb);

    // Ring integration: explicit user RAM cap is strictly honored (never shrunk to 90s of bitrate).
    let cfg = RingConfig {
        max_bytes: 512 * mb,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    };
    let ring = HlsRingBuffer::new(cfg.clone());
    ring.set_stream_bitrate(Some(1_500_000.0)).await;
    assert_eq!(ring.stats().await.buffer_limit_bytes, 512 * mb);
    ring.set_stream_bitrate(Some(100_000_000.0)).await;
    assert_eq!(ring.stats().await.buffer_limit_bytes, 512 * mb);
    let mut capped_cfg = cfg;
    capped_cfg.max_bytes = 128 * mb;
    ring.update_config(capped_cfg).await;
    assert_eq!(ring.stats().await.buffer_limit_bytes, 128 * mb);
    assert!(
        ring.stats().await.buffer_limit_bytes <= 128 * mb,
        "active target must never exceed the user's configured RAM cap"
    );
}

#[tokio::test]
async fn test_explicit_1gb_user_cap_not_shrunk_on_20mbps_stream() {
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    let one_gb = 1024 * 1024 * 1024;
    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: one_gb,
        rewind_percent: 15,
        forward_buffer_sec: 60,
        prebuffer_while_paused: true,
    });
    // 20.3 Mbps ≈ 2,537,500 bytes/sec (previously shrunk down to ~217 MiB!)
    ring.set_stream_bitrate(Some(2_537_500.0)).await;
    assert_eq!(
        ring.stats().await.buffer_limit_bytes,
        one_gb,
        "explicit 1 GB user cap must not be shrunk down to ~217 MB"
    );
}

#[tokio::test]
async fn test_eviction_trims_behind_cursor_and_never_drops_unread_forward() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    // Budget fits ~10 segments of 100 bytes each.
    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 1000,
        rewind_percent: 15,
        forward_buffer_sec: 60,
        prebuffer_while_paused: true,
    });
    assert!(ring.commit_file("init.mp4", Bytes::from(vec![0u8; 20])).await);
    for i in 0..9u64 {
        assert!(ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100])).await);
    }
    // Player advances read_cursor through segment 5.
    for i in 0..=5u64 {
        assert!(ring.get_file(&format!("seg_{i:05}.m4s")).await.is_some());
    }
    // Push more segments so total exceeds 92% threshold and 1000-byte cap.
    for i in 9..13u64 {
        assert!(ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100])).await);
    }
    let names = ring.committed_filenames().await;
    // Already-consumed segments behind read_cursor must have been evicted.
    assert!(!names.contains(&"seg_00000.m4s".to_string()), "oldest played segment must be evicted");
    assert!(!names.contains(&"seg_00001.m4s".to_string()), "played segment behind rewind window must be evicted");
    // Unread forward segments ahead of read_cursor (6..=12) MUST NOT be dropped!
    for i in 6..=12u64 {
        assert!(
            names.contains(&format!("seg_{i:05}.m4s")),
            "unread forward segment seg_{i:05}.m4s MUST never be evicted during normal playback"
        );
    }
}

#[tokio::test]
async fn test_ingest_resumes_promptly_when_read_cursor_advances() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    let ring = HlsRingBuffer::new(RingConfig {
        max_bytes: 1000,
        rewind_percent: 10,
        forward_buffer_sec: 60,
        prebuffer_while_paused: true,
    });
    assert!(ring.commit_file("init.mp4", Bytes::from(vec![0u8; 10])).await);
    // Fill 10 unread segments (total 1010 B > 92% high water, 10 ahead >= MIN_FORWARD_SEGMENTS=6).
    for i in 0..10u64 {
        assert!(ring.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100])).await);
    }
    // Waiter must pause on seg_00010 because segments 1..=9 are unread ahead of cursor 0.
    let r = ring.clone();
    let waiter = tokio::spawn(async move { r.wait_for_backpressure("seg_00010.m4s").await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(ring.stats().await.paused_ahead, "ingest must pause while ring is full of unread segments");

    // Advance read_cursor through segment 5 — freeing consumed segments drops usage below 78% resume mark.
    for i in 0..=5u64 {
        assert!(ring.get_file(&format!("seg_{i:05}.m4s")).await.is_some());
    }
    let resumed = tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("paused ingest must resume promptly once read_cursor advances")
        .expect("join ok");
    assert!(resumed);
    assert!(!ring.stats().await.paused_ahead);
}

#[tokio::test]
async fn test_ring_telemetry_counts_full_empty_and_overflow() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig};

    // full_waits: ingest PUT blocks because the ring budget is full.
    let full = HlsRingBuffer::new(RingConfig {
        max_bytes: 1000,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    assert!(full.commit_file("init.mp4", Bytes::from(vec![0u8; 20])).await);
    for i in 0..=8u64 {
        assert!(
            full.commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; 100]))
                .await
        );
    }
    let r_wait = full.clone();
    let waiter = tokio::spawn(async move { r_wait.wait_for_backpressure("seg_00009.m4s").await });
    tokio::time::sleep(Duration::from_millis(60)).await;
    let full_stats = full.stats().await;
    assert!(full_stats.full_waits >= 1, "expected full_waits >= 1, got {}", full_stats.full_waits);
    full.clear_and_cancel().await;
    let _ = tokio::time::timeout(Duration::from_secs(1), waiter).await;

    // empty_waits: reader requests a segment that is not in the ring yet.
    let empty = HlsRingBuffer::new(RingConfig::default());
    assert!(empty
        .get_file_wait("seg_00000.m4s", Duration::from_millis(40))
        .await
        .is_none());
    assert!(empty.stats().await.empty_waits >= 1);

    // overflow_evictions: segments dropped under the hard cap or memory pressure.
    let mb = 1024 * 1024;
    let capped = HlsRingBuffer::new(RingConfig {
        max_bytes: 3 * mb,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    assert!(capped.commit_file("init.mp4", Bytes::from(vec![1u8; 4096])).await);
    for i in 0..3u64 {
        assert!(
            capped
                .commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb]))
                .await
        );
    }
    // Advance read_cursor to seg_00002 so played segments 0..1 are eligible for hard-cap eviction.
    for i in 0..=2u64 {
        assert!(capped.get_file(&format!("seg_{i:05}.m4s")).await.is_some());
    }
    for i in 3..5u64 {
        assert!(
            capped
                .commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb]))
                .await
        );
    }
    let capped_stats = capped.stats().await;
    assert!(capped_stats.evicted_segments >= 1);
    assert!(
        capped_stats.overflow_evictions >= 1,
        "hard-cap drops behind read_cursor must count as overflow evictions"
    );

    let pressure = HlsRingBuffer::new(RingConfig {
        max_bytes: 512 * mb,
        rewind_percent: 15,
        forward_buffer_sec: 90,
        prebuffer_while_paused: true,
    });
    assert!(pressure.commit_file("init.mp4", Bytes::from(vec![1u8; 4096])).await);
    for i in 0..10u64 {
        assert!(
            pressure
                .commit_file(&format!("seg_{i:05}.m4s"), Bytes::from(vec![0u8; mb]))
                .await
        );
    }
    assert!(pressure.get_file("seg_00008.m4s").await.is_some());
    pressure.set_memory_pressure(true).await;
    let pressure_stats = pressure.stats().await;
    assert!(
        pressure_stats.overflow_evictions >= 1,
        "memory-pressure trimming must count as overflow evictions"
    );
}

// =============================================================================
// Real Upstream Speed Metering & AirPods Per-Output Preset Tests
// =============================================================================

#[test]
fn test_upstream_speed_moving_average_and_source_selection() {
    use std::collections::VecDeque;

    use crate::debrid::P2PStatsResponse;
    use crate::diagnostics::{
        select_speed_source, SPEED_SOURCE_DIRECT_PLAYER, SPEED_SOURCE_LOCAL_FILE,
        SPEED_SOURCE_P2P, SPEED_SOURCE_UPSTREAM_HTTP,
    };
    use crate::session::remux_input_url;
    use crate::upstream_meter::{update_speed_history, window_bps, UpstreamSpeedMeter};

    // 3-sample moving average of upstream windows.
    let mut hist = VecDeque::new();
    assert!((update_speed_history(&mut hist, 4_000_000, 2.0) - 2_000_000.0).abs() < 0.01);
    assert!((update_speed_history(&mut hist, 6_000_000, 2.0) - 2_500_000.0).abs() < 0.01);
    assert!((update_speed_history(&mut hist, 10_000_000, 2.0) - 3_333_333.333).abs() < 1.0);
    // Fourth window evicts the oldest sample: (3M + 5M + 0M) / 3.
    assert!((update_speed_history(&mut hist, 0, 2.0) - 2_666_666.666).abs() < 1.0);
    assert_eq!(hist.len(), 3);
    assert_eq!(window_bps(1000, 0.0), 0.0);

    let meter = UpstreamSpeedMeter::new();
    meter.record_bytes(2_000_000);
    std::thread::sleep(Duration::from_millis(230));
    let sample = meter.sample_bps();
    assert!(sample > 0.0 && sample <= 2_000_000.0 / 0.2 + 1.0, "sample={sample}");
    meter.reset();
    assert_eq!(meter.total_bytes(), 0);
    assert_eq!(meter.sample_bps(), 0.0);

    // speed_source selection for all four modes.
    let mut p2p = P2PStatsResponse::inactive();
    p2p.active = true;
    p2p.download_speed_bps = Some(3_500_000.0);
    let (src, bps) = select_speed_source(
        "http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc&index=1&play",
        false,
        Some(&p2p),
        Some(999.0),
    );
    assert_eq!(src, SPEED_SOURCE_P2P);
    assert_eq!(bps, Some(3_500_000.0));

    let (src, bps) = select_speed_source(
        "https://cdn.example/movie.mkv",
        false,
        None,
        Some(1_250_000.0),
    );
    assert_eq!(src, SPEED_SOURCE_UPSTREAM_HTTP);
    assert_eq!(bps, Some(1_250_000.0));

    let (src, bps) = select_speed_source(
        "file:///Users/me/Movies/local.mkv",
        false,
        None,
        Some(9.0),
    );
    assert_eq!(src, SPEED_SOURCE_LOCAL_FILE);
    assert!(bps.is_none());

    let (src, bps) = select_speed_source(
        "https://cdn.example/direct.mp4",
        true,
        None,
        Some(9.0),
    );
    assert_eq!(src, SPEED_SOURCE_DIRECT_PLAYER);
    assert!(bps.is_none());

    // Remote HTTP remux inputs are routed through the local byte-counting pass-through.
    let proxied = remux_input_url(
        "http://127.0.0.1:11480",
        "https://cdn.example/movie.mkv?token=abc&x=1",
        "s1",
        2,
        "tok",
    );
    assert!(proxied.starts_with("http://127.0.0.1:11480/internal/upstream/s1/g/2/tok?url="));
    assert!(proxied.contains("token%3Dabc%26x%3D1"));
    assert_eq!(
        remux_input_url("http://127.0.0.1:11480", "/tmp/local.mkv", "s1", 1, "tok"),
        "/tmp/local.mkv"
    );
    let p2p_url = "http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc&index=1&play";
    assert_eq!(
        remux_input_url("http://127.0.0.1:11480", p2p_url, "s1", 1, "tok"),
        p2p_url
    );
}

#[tokio::test]
async fn test_session_stats_local_file_reports_local_disk_source() {
    let dir = temp_test_dir("session-stats-local");
    let tools = ToolPaths {
        ffmpeg: None,
        ffprobe: None,
        dovi_tool: None,
        dovi_rpu_available: true,
        ffmpeg_version: None,
    };
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions =
        crate::session::SessionManager::new(tools, "http://127.0.0.1:11480".to_string(), probe_cache)
            .unwrap();
    let local_path = "/tmp/prism-local-sample.mp4";
    sessions
        .probe_cache()
        .put(
            local_path,
            &crate::probe::ProbeReport {
                url: local_path.to_string(),
                format_name: Some("mov,mp4".to_string()),
                duration_seconds: Some(120.0),
                size_bytes: Some(120_000_000),
                bit_rate: None,
                video: Some(VideoStreamInfo {
                    stream_index: 0,
                    codec: "h264".to_string(),
                    profile: Some("High".to_string()),
                    codec_tag: None,
                    width: 1920,
                    height: 1080,
                    pix_fmt: None,
                    frame_rate: Some("23.976".to_string()),
                    color_space: None,
                    color_transfer: None,
                    color_primaries: None,
                    dynamic_range: DynamicRange::Sdr,
                    dolby_vision: None,
                    remux_strategy: VideoRemuxStrategy {
                        mode: VideoRemuxMode::CopyStandard,
                        tag: None,
                        note: String::new(),
                    },
                }),
                audio_streams: vec![AudioStreamInfo {
                    stream_index: 1,
                    audio_order: 0,
                    codec: "aac".to_string(),
                    profile: None,
                    channels: 2,
                    channel_layout: None,
                    sample_rate: Some(48000),
                    bit_rate: None,
                    language: Some("eng".to_string()),
                    title: None,
                    is_default: true,
                    is_atmos: false,
                    action: AudioAction::Copy,
                    display_name: "AAC Stereo".to_string(),
                }],
                subtitle_streams: vec![],
                chapters: vec![],
                warnings: vec![],
            },
        )
        .await;

    let created = sessions
        .create_session(
            local_path,
            HashMap::new(),
            None,
            0.0,
            false,
            AudioFallbackMode::Eac3,
            false,
            0,
            true,
            "any",
        )
        .await
        .expect("local direct-play bypass must succeed without ffmpeg");
    let stats = sessions
        .session_stats(&created.session_id, "MacBook Pro 14\" (M1 Pro)".to_string(), None)
        .await
        .unwrap();
    assert_eq!(stats.speed_source, "local_file");
    assert!(stats.upstream_speed_bps.is_none());
    sessions.delete_session(&created.session_id).await.unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_audio_output_presets_persistence_and_validation() {
    use crate::store::{normalize_audio_output_settings, AppSettings, AudioOutputPreset};

    let dir = temp_test_dir("audio-presets");
    let path = dir.join("state.json");
    let store = AppStore::load_from_path(path.clone());

    let defaults = store.read(|s| s.settings.clone()).await;
    assert_eq!(defaults.spatial_audio_mode, "multichannel");
    assert!(defaults.pause_on_airpods_disconnect);
    assert!(!defaults.auto_resume_airpods);
    assert_eq!(defaults.audio_output_presets.airpods, AudioOutputPreset::default());
    assert_eq!(defaults.audio_output_presets.speakers, AudioOutputPreset::default());

    store
        .update(|s| {
            s.settings.spatial_audio_mode = "bogus".to_string();
            s.settings.auto_resume_airpods = true;
            s.settings.audio_output_presets.airpods.audio_offset_ms = 9000;
            s.settings.audio_output_presets.airpods.night_mode = true;
            s.settings.audio_output_presets.airpods.spatial_audio_mode = "all".to_string();
            s.settings.audio_output_presets.speakers.audio_offset_ms = -9000;
            s.settings.audio_output_presets.speakers.spatial_audio_mode = "nonsense".to_string();
            Ok(())
        })
        .await
        .unwrap();

    let reloaded = AppStore::load_from_path(path.clone());
    let saved = reloaded.read(|s| s.settings.clone()).await;
    assert_eq!(saved.spatial_audio_mode, "multichannel");
    assert_eq!(saved.audio_output_presets.airpods.audio_offset_ms, 500);
    assert!(saved.audio_output_presets.airpods.night_mode);
    assert_eq!(saved.audio_output_presets.airpods.spatial_audio_mode, "all");
    assert_eq!(saved.audio_output_presets.speakers.audio_offset_ms, -500);
    assert_eq!(saved.audio_output_presets.speakers.spatial_audio_mode, "multichannel");
    assert!(saved.auto_resume_airpods);

    let mut raw = AppSettings {
        spatial_audio_mode: "off".to_string(),
        ..Default::default()
    };
    raw.audio_output_presets.airpods.audio_offset_ms = 501;
    raw.audio_output_presets.speakers.audio_offset_ms = -501;
    normalize_audio_output_settings(&mut raw);
    assert_eq!(raw.spatial_audio_mode, "off");
    assert_eq!(raw.audio_output_presets.airpods.audio_offset_ms, 500);
    assert_eq!(raw.audio_output_presets.speakers.audio_offset_ms, -500);
    let _ = std::fs::remove_dir_all(&dir);
}

// =============================================================================
// Resilient Buffering & Reconnect Regression Tests
// =============================================================================

fn resilience_test_video() -> crate::probe::VideoStreamInfo {
    use crate::probe::{DynamicRange, VideoRemuxMode, VideoRemuxStrategy, VideoStreamInfo};
    VideoStreamInfo {
        stream_index: 0,
        codec: "hevc".to_string(),
        profile: Some("Main 10".to_string()),
        codec_tag: None,
        width: 1920,
        height: 1080,
        pix_fmt: Some("yuv420p10le".to_string()),
        frame_rate: Some("24000/1001".to_string()),
        color_space: None,
        color_transfer: Some("smpte2084".to_string()),
        color_primaries: None,
        dynamic_range: DynamicRange::Hdr10,
        dolby_vision: None,
        remux_strategy: VideoRemuxStrategy {
            mode: VideoRemuxMode::CopyHdr10Hvc1,
            tag: Some("hvc1".to_string()),
            note: String::new(),
        },
    }
}

fn resilience_test_audio() -> crate::probe::AudioStreamInfo {
    use crate::probe::{AudioAction, AudioStreamInfo};
    AudioStreamInfo {
        stream_index: 1,
        audio_order: 0,
        codec: "eac3".to_string(),
        profile: None,
        channels: 6,
        channel_layout: Some("5.1".to_string()),
        sample_rate: Some(48000),
        bit_rate: Some(640_000),
        language: Some("eng".to_string()),
        title: None,
        is_default: true,
        is_atmos: false,
        action: AudioAction::Copy,
        display_name: "E-AC-3".to_string(),
    }
}

#[test]
fn test_ffmpeg_http_input_reconnect_resilience_args() {
    use crate::ffmpeg::{build_remux_input_and_codec_args, RemuxConfig, RemuxOutput};
    let video = resilience_test_video();
    let audio = resilience_test_audio();
    let hdrs = HashMap::new();
    let out_dir = PathBuf::from("/tmp/out");

    let http_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "https://cdn.example/movie.mkv",
        headers: &hdrs,
        output: RemuxOutput::Disk(&out_dir),
        seek_seconds: 0.0,
        video: &video,
        audio: Some(&audio),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    let has_pair = |args: &[String], k: &str, v: &str| {
        args.windows(2).any(|w| w[0] == k && w[1] == v)
    };
    assert!(has_pair(&http_args, "-reconnect", "1"));
    assert!(has_pair(&http_args, "-reconnect_streamed", "1"));
    assert!(has_pair(&http_args, "-reconnect_on_network_error", "1"));
    assert!(has_pair(
        &http_args,
        "-reconnect_on_http_error",
        "408,429,500,502,503,504"
    ));
    assert!(has_pair(&http_args, "-reconnect_delay_max", "5"));
    assert!(has_pair(&http_args, "-reconnect_max_retries", "8"));
    assert!(has_pair(&http_args, "-rw_timeout", crate::ffmpeg::HTTP_RW_TIMEOUT_US));

    let p2p_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "http://127.0.0.1:8090/stream?link=magnet%3A%3Fxt%3Durn%3Abtih%3Aabc&index=0&play",
        headers: &hdrs,
        output: RemuxOutput::Disk(&out_dir),
        seek_seconds: 0.0,
        video: &video,
        audio: Some(&audio),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(has_pair(&p2p_args, "-reconnect_on_network_error", "1"));
    assert!(has_pair(&p2p_args, "-reconnect_delay_max", "5"));
    assert!(has_pair(&p2p_args, "-rw_timeout", crate::ffmpeg::P2P_RW_TIMEOUT_US));

    // Local files never get HTTP reconnect flags.
    let file_args = build_remux_input_and_codec_args(&RemuxConfig {
        url: "/tmp/movie.mkv",
        headers: &hdrs,
        output: RemuxOutput::Disk(&out_dir),
        seek_seconds: 0.0,
        video: &video,
        audio: Some(&audio),
        audio_fallback: &AudioFallbackMode::Eac3,
        night_mode: false,
        convert_dv_p7: false,
        dovi_rpu_available: true,
        audio_offset_ms: 0,
    });
    assert!(!file_args.iter().any(|a| a == "-reconnect"));
}

#[test]
fn test_classify_ffmpeg_failure_categories() {
    use crate::diagnostics::classify_ffmpeg_failure;
    assert_eq!(
        classify_ffmpeg_failure(Some(1), "Error opening input: Connection timed out"),
        "upstream timeout (ffmpeg exit code 1)"
    );
    assert_eq!(
        classify_ffmpeg_failure(Some(1), "Server returned 503 Service Unavailable"),
        "upstream HTTP 5xx (ffmpeg exit code 1)"
    );
    assert_eq!(
        classify_ffmpeg_failure(Some(2), "HTTP error 403 Forbidden"),
        "upstream HTTP 4xx (ffmpeg exit code 2)"
    );
    assert_eq!(
        classify_ffmpeg_failure(Some(1), "Connection reset by peer"),
        "upstream connection dropped (ffmpeg exit code 1)"
    );
    assert_eq!(
        classify_ffmpeg_failure(Some(1), "Conversion failed!"),
        "ffmpeg exit code 1"
    );
    assert_eq!(classify_ffmpeg_failure(None, ""), "ffmpeg terminated by signal");
}

#[tokio::test]
async fn test_hls_segment_get_waits_instead_of_404_when_buffering() {
    use axum::body::Bytes;
    use crate::ffmpeg::ToolPaths;

    let dir = temp_test_dir("segment-wait");
    let tools = ToolPaths {
        ffmpeg: None,
        ffprobe: None,
        dovi_tool: None,
        dovi_rpu_available: false,
        ffmpeg_version: None,
    };
    let probe_cache = crate::probe::ProbeCache::load_from_path(dir.join("cache.json"), 10, 60);
    let sessions = crate::session::SessionManager::new(
        tools,
        "http://127.0.0.1:11480".to_string(),
        probe_cache,
    )
    .unwrap();
    let (_token, ring) = sessions.register_test_ring("sess-wait", 1).await;
    assert!(ring.commit_file("init.mp4", Bytes::from_static(b"INIT")).await);

    // While the segment is still buffering, GET waits and then returns 503 (not 404).
    let err = sessions
        .get_hls_bytes_wait("sess-wait", None, "seg_00000.m4s", Duration::from_millis(60))
        .await
        .expect_err("missing segment must not return bytes");
    assert_eq!(err.status, axum::http::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err.code, "segment_not_ready");

    // A segment that arrives within the wait window is served without error.
    let r_commit = ring.clone();
    let committer = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        r_commit
            .commit_file("seg_00000.m4s", Bytes::from_static(b"SEG0"))
            .await
    });
    let bytes = sessions
        .get_hls_bytes_wait("sess-wait", None, "seg_00000.m4s", Duration::from_secs(2))
        .await
        .expect("late-arriving segment must be served");
    assert!(committer.await.unwrap());
    assert_eq!(&bytes[..], b"SEG0");

    let _ = sessions.delete_session("sess-wait").await;
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn test_hls_proxy_retries_transient_503_and_preserves_range() {
    use axum::extract::State;
    use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[derive(Clone)]
    struct MockState {
        hits: Arc<AtomicUsize>,
        saw_range: Arc<tokio::sync::Mutex<Option<String>>>,
    }

    async fn seg_handler(State(st): State<MockState>, headers: HeaderMap) -> Response {
        let n = st.hits.fetch_add(1, Ordering::SeqCst);
        if let Some(r) = headers.get("range").and_then(|v| v.to_str().ok()) {
            *st.saw_range.lock().await = Some(r.to_string());
        }
        if n == 0 {
            return (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response();
        }
        let mut resp = (StatusCode::PARTIAL_CONTENT, "0123456789").into_response();
        resp.headers_mut().insert(
            header::CONTENT_RANGE,
            HeaderValue::from_static("bytes 0-9/10"),
        );
        resp.headers_mut()
            .insert(header::CONTENT_LENGTH, HeaderValue::from_static("10"));
        resp
    }

    async fn always_503() -> Response {
        (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response()
    }

    let state = MockState {
        hits: Arc::new(AtomicUsize::new(0)),
        saw_range: Arc::new(tokio::sync::Mutex::new(None)),
    };
    let app = Router::new()
        .route("/seg.m4s", get(seg_handler))
        .route("/always503.m4s", get(always_503))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let srv = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = HttpClient::new();

    let mut incoming = HeaderMap::new();
    incoming.insert(header::RANGE, HeaderValue::from_static("bytes=0-9"));
    let resp = crate::hls_proxy::proxy_stream_url(
        &http,
        "http://127.0.0.1:11480",
        &format!("http://127.0.0.1:{port}/seg.m4s"),
        &HashMap::new(),
        &incoming,
        false,
        "",
    )
    .await
    .expect("proxy_stream_url must retry transient 503");
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(state.hits.load(Ordering::SeqCst), 2, "first 503 must be retried");
    assert_eq!(
        state.saw_range.lock().await.as_deref(),
        Some("bytes=0-9"),
        "Range header must be forwarded on retry"
    );
    let body = axum::body::to_bytes(resp.into_body(), 64).await.unwrap();
    assert_eq!(&body[..], b"0123456789");

    // When retries are exhausted the proxy returns 503 + Retry-After so AVPlayer retries.
    let exhausted = crate::hls_proxy::proxy_stream_url(
        &http,
        "http://127.0.0.1:11480",
        &format!("http://127.0.0.1:{port}/always503.m4s"),
        &HashMap::new(),
        &HeaderMap::new(),
        false,
        "",
    )
    .await
    .expect("exhausted retries must map to an HTTP 503 response");
    assert_eq!(exhausted.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        exhausted.headers().get(header::RETRY_AFTER).and_then(|v| v.to_str().ok()),
        Some("1")
    );

    srv.abort();
}

#[test]
fn test_startup_preload_percent_helper() {
    use crate::hls_ring::{compute_startup_preload_percent, STARTUP_TARGET_BUFFER_SECONDS};
    assert_eq!(
        compute_startup_preload_percent(0.0, STARTUP_TARGET_BUFFER_SECONDS),
        0.0
    );
    assert!(
        (compute_startup_preload_percent(6.0, STARTUP_TARGET_BUFFER_SECONDS) - 50.0).abs() < 0.001
    );
    assert_eq!(
        compute_startup_preload_percent(30.0, STARTUP_TARGET_BUFFER_SECONDS),
        100.0
    );
    assert_eq!(compute_startup_preload_percent(-5.0, 12.0), 0.0);
    assert_eq!(compute_startup_preload_percent(f64::NAN, 12.0), 0.0);
    assert_eq!(compute_startup_preload_percent(5.0, 0.0), 0.0);
}

#[tokio::test]
async fn test_hls_ring_startup_preload_percent_stats() {
    use axum::body::Bytes;
    use crate::hls_ring::{HlsRingBuffer, RingConfig, STARTUP_TARGET_BUFFER_SECONDS};

    let ring = HlsRingBuffer::new(RingConfig::default());
    let empty = ring.stats().await;
    assert_eq!(empty.preload_percent, 0.0);
    assert_eq!(empty.startup_target_seconds, STARTUP_TARGET_BUFFER_SECONDS);

    assert!(ring.commit_file("init.mp4", Bytes::from_static(b"INIT")).await);
    assert!(ring
        .commit_file(
            "playlist.m3u8",
            Bytes::from("#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\nseg_00000.m4s\n")
        )
        .await);
    assert!(ring.commit_file("seg_00000.m4s", Bytes::from(vec![1u8; 16])).await);
    let half = ring.stats().await;
    assert!(
        (half.preload_percent - 50.0).abs() < 0.001,
        "6s of 12s target must be 50%, got {}",
        half.preload_percent
    );

    assert!(ring
        .commit_file(
            "playlist.m3u8",
            Bytes::from("#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\nseg_00000.m4s\n#EXTINF:6.0,\nseg_00001.m4s\n")
        )
        .await);
    assert!(ring.commit_file("seg_00001.m4s", Bytes::from(vec![1u8; 16])).await);
    assert_eq!(ring.stats().await.preload_percent, 100.0);
}

#[test]
fn test_webvtt_subtitle_extraction_args_and_temp_naming() {
    use crate::ffmpeg::subtitle_extract_output_args;

    let (tmp, args) = subtitle_extract_output_args(5, &PathBuf::from("/tmp/session/sub_5.vtt"));
    assert_eq!(tmp, PathBuf::from("/tmp/session/sub_5.part.vtt"));
    assert!(
        tmp.to_string_lossy().ends_with(".part.vtt"),
        "temp file must keep the .vtt extension before the part marker"
    );
    assert!(!tmp.to_string_lossy().ends_with(".vtt.tmp"));
    let format_pos = args
        .iter()
        .position(|arg| arg == "-f")
        .expect("subtitle extraction must pass an explicit muxer format");
    assert_eq!(args[format_pos + 1], "webvtt");
    assert!(args.contains(&"0:5".to_string()));
    assert_eq!(args.last().map(String::as_str), Some("/tmp/session/sub_5.part.vtt"));

    let (srt_tmp, srt_args) = subtitle_extract_output_args(2, &PathBuf::from("/tmp/sub_2.srt"));
    assert_eq!(srt_tmp, PathBuf::from("/tmp/sub_2.part.srt"));
    let srt_format = srt_args.iter().position(|arg| arg == "-f").unwrap();
    assert_eq!(srt_args[srt_format + 1], "srt");

    let (ass_tmp, ass_args) = subtitle_extract_output_args(3, &PathBuf::from("/tmp/sub_3.ass"));
    assert_eq!(ass_tmp, PathBuf::from("/tmp/sub_3.part.ass"));
    let ass_format = ass_args.iter().position(|arg| arg == "-f").unwrap();
    assert_eq!(ass_args[ass_format + 1], "ass");
}

#[test]
fn test_tls_ca_bundle_discovery_and_ffmpeg_args() {
    use crate::ffmpeg::{
        build_tls_args, discover_ca_bundle_from, is_tls_verify_error, sanitize_presigned_urls,
    };

    let tmp_dir = std::env::temp_dir().join(format!("prism-tls-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let env_cert = tmp_dir.join("env-cert.pem");
    let fallback_cert = tmp_dir.join("fallback-cert.pem");
    let missing_cert = tmp_dir.join("missing.pem");
    std::fs::write(&env_cert, "dummy").unwrap();
    std::fs::write(&fallback_cert, "dummy").unwrap();

    // 1. Valid SSL_CERT_FILE env override wins over candidates.
    assert_eq!(
        discover_ca_bundle_from(
            Some(env_cert.to_str().unwrap()),
            &[missing_cert.as_path(), fallback_cert.as_path()]
        ),
        Some(env_cert.clone())
    );
    // 2. Non-existent env override falls through to first existing candidate.
    assert_eq!(
        discover_ca_bundle_from(
            Some(missing_cert.to_str().unwrap()),
            &[missing_cert.as_path(), fallback_cert.as_path()]
        ),
        Some(fallback_cert.clone())
    );
    // 3. Returns None when nothing exists.
    assert_eq!(
        discover_ca_bundle_from(None, &[missing_cert.as_path()]),
        None
    );

    // 4. Non-HTTPS URLs never receive TLS flags.
    assert!(build_tls_args("http://127.0.0.1:8090/stream.mkv", Some(&fallback_cert), false).is_empty());
    assert!(build_tls_args("/Users/me/movie.mkv", Some(&fallback_cert), true).is_empty());

    // 5. HTTPS defaults to strict `-tls_verify 1` with `-ca_file`.
    let strict = build_tls_args("https://example.r2.cloudflarestorage.com/movie.mkv?sig=abc", Some(&fallback_cert), false);
    assert_eq!(
        strict,
        vec![
            "-ca_file".to_string(),
            fallback_cert.to_string_lossy().into_owned(),
            "-tls_verify".to_string(),
            "1".to_string(),
        ]
    );

    // 6. Explicit opt-in switches only `-tls_verify` to `0`.
    let insecure = build_tls_args("https://example.r2.cloudflarestorage.com/movie.mkv", Some(&fallback_cert), true);
    assert_eq!(
        insecure,
        vec![
            "-ca_file".to_string(),
            fallback_cert.to_string_lossy().into_owned(),
            "-tls_verify".to_string(),
            "0".to_string(),
        ]
    );

    // 7. TLS error detection and presigned URL sanitization.
    assert!(is_tls_verify_error("error:0A000086:SSL routines::certificate verify failed"));
    assert!(is_tls_verify_error("unable to get local issuer certificate"));
    assert!(!is_tls_verify_error("HTTP error 404 Not Found"));

    let raw = "Error opening input 'https://acct.r2.cloudflarestorage.com/file.mkv?X-Amz-Signature=deadbeef&X-Amz-Expires=3600': certificate verify failed";
    let clean = sanitize_presigned_urls(raw);
    assert!(clean.contains("https://acct.r2.cloudflarestorage.com/file.mkv?[…]"));
    assert!(!clean.contains("deadbeef"));

    // 8. AppSettings defaults allow_insecure_tls_fallback to false.
    assert!(!crate::store::AppSettings::default().allow_insecure_tls_fallback);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_ffprobe_chapter_metadata_parsing() {
    let json = r#"{
        "streams": [],
        "chapters": [
            { "id": 1, "start_time": "0.000000", "end_time": "90.500000", "tags": { "title": "Opening" } },
            { "id": 2, "start_time": "90.5", "end_time": "60.0", "tags": { "TITLE": "Main" } },
            { "id": 3, "start_time": "120.0", "end_time": "180.0" },
            { "id": 4, "start_time": "not-a-number", "end_time": "200.0" },
            { "id": 5, "start_time": "-5.0", "end_time": "10.0", "tags": { "title": "  " } }
        ]
    }"#;
    let chapters = crate::probe::parse_chapters_from_json(json).expect("valid JSON");
    assert_eq!(chapters.len(), 4);
    assert_eq!(chapters[0].title, "Opening");
    assert_eq!(chapters[0].start_seconds, 0.0);
    assert_eq!(chapters[0].end_seconds, 90.5);
    assert_eq!(chapters[1].title, "Main");
    assert_eq!(chapters[1].end_seconds, 90.5, "inverted end clamps to start");
    assert_eq!(chapters[2].title, "Chapter 3");
    assert_eq!(chapters[3].start_seconds, 0.0, "negative start clamps to 0");
    assert_eq!(chapters[3].title, "Chapter 5", "blank title falls back");
}

#[tokio::test]
async fn test_parent_pid_watchdog_detects_exit() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    let checks = Arc::new(AtomicUsize::new(0));
    let checks_clone = checks.clone();
    tokio::time::timeout(
        Duration::from_secs(2),
        crate::wait_for_parent_exit(42424, Duration::from_millis(10), move |_pid| {
            let n = checks_clone.fetch_add(1, Ordering::Relaxed) + 1;
            n < 3
        }),
    )
    .await
    .expect("watchdog must return promptly when parent exits");
    assert!(checks.load(Ordering::Relaxed) >= 3);
}

#[test]
fn test_diagnostics_error_buffer_and_presigned_query_redaction() {
    let buf = crate::diagnostics::ErrorLogBuffer::new();
    for i in 0..25 {
        buf.push(format!(
            "err {i}: https://acct.r2.cloudflarestorage.com/movie.mkv?Policy=secret{i}&Key-Pair-Id=KID{i}"
        ));
    }
    let snap = buf.snapshot();
    assert_eq!(snap.len(), 20, "error buffer must remain bounded");
    assert!(snap[0].contains("err 5:"));
    assert!(snap[19].contains("err 24:"));
    for line in &snap {
        assert!(!line.contains("Policy=secret"));
        assert!(!line.contains("Key-Pair-Id=KID"));
        assert!(line.contains("?[…]"));
    }
}

#[tokio::test]
async fn test_hls_ring_zero_copy_bytes_identity() {
    let ring = crate::hls_ring::HlsRingBuffer::new(crate::hls_ring::RingConfig::default());
    let payload = axum::body::Bytes::from_static(b"fmp4-init-box-payload-for-zero-copy-check");
    let orig_ptr = payload.as_ptr();
    assert!(ring.commit_file("init.mp4", payload).await);
    let read_a = ring.get_file_wait("init.mp4", Duration::from_millis(50)).await.unwrap();
    let read_b = ring.get_file_wait("init.mp4", Duration::from_millis(50)).await.unwrap();
    assert_eq!(read_a.as_ptr(), orig_ptr, "Bytes clone must share allocation without copying");
    assert_eq!(read_b.as_ptr(), orig_ptr);
}

#[test]
fn test_adaptive_segment_duration_planner() {
    assert_eq!(crate::ffmpeg::adaptive_segment_duration_seconds(0), 2);
    assert_eq!(crate::ffmpeg::adaptive_segment_duration_seconds(1), 2);
    assert_eq!(crate::ffmpeg::adaptive_segment_duration_seconds(2), 2);
    assert_eq!(crate::ffmpeg::adaptive_segment_duration_seconds(3), 6);
    assert_eq!(crate::ffmpeg::adaptive_segment_duration_seconds(42), 6);
}

#[test]
fn test_conditional_iframe_trick_play_emission() {
    use crate::hls_playlist::{
        build_iframe_media_playlist, should_emit_iframe_playlist, synthesize_trick_play_master,
    };

    // Allowed on remote VOD/debrid multi-conn origins
    assert!(should_emit_iframe_playlist("https://cdn.debrid.example/movie.mkv", false, false));
    // Strictly skipped on P2P, single-connection, or loopback origins
    assert!(!should_emit_iframe_playlist("http://127.0.0.1:8090/stream?link=abc", true, false));
    assert!(!should_emit_iframe_playlist("https://cdn.example/live.mkv", false, true));
    assert!(!should_emit_iframe_playlist("http://127.0.0.1:8090/local.mkv", false, false));

    let skipped = synthesize_trick_play_master("playlist.m3u8", "iframes.m3u8", 20_000_000, Some((3840, 2160)), false);
    assert!(skipped.is_none());

    let master = synthesize_trick_play_master("playlist.m3u8", "iframes.m3u8", 20_000_000, Some((3840, 2160)), true).unwrap();
    assert!(master.contains("#EXT-X-I-FRAME-STREAM-INF:"));
    assert!(master.contains("RESOLUTION=3840x2160"));
    assert!(master.contains("URI=\"iframes.m3u8\""));

    let media = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\nseg_00000.m4s\n";
    let iframe_pl = build_iframe_media_playlist(media).unwrap();
    assert!(iframe_pl.contains("#EXT-X-I-FRAMES-ONLY"));
    assert!(iframe_pl.contains("seg_00000.m4s"));
}

#[test]
fn test_in_ram_srt_and_ass_to_webvtt_conversion() {
    use crate::subtitles::convert_to_webvtt_in_ram;

    let srt = "\u{feff}1\r\n00:00:01,500 --> 00:00:04,250\r\nHello world!\r\n\r\n2\r\n00:00:05,000 --> 00:00:07,000\r\nSecond line\r\n";
    let res_srt = convert_to_webvtt_in_ram("movie.srt", srt).unwrap();
    assert_eq!(res_srt.format, "srt");
    assert_eq!(res_srt.cue_count, 2);
    assert!(res_srt.vtt.starts_with("WEBVTT\n\n"));
    assert!(res_srt.vtt.contains("00:00:01.500 --> 00:00:04.250"));
    assert!(res_srt.vtt.contains("Hello world!"));

    let ass = "[Script Info]\nTitle: Test\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:10.50,0:00:13.25,Default,,0,0,0,,{\\i1}First\\NLine{\\i0}\n";
    let res_ass = convert_to_webvtt_in_ram("ep1.ass", ass).unwrap();
    assert_eq!(res_ass.format, "ass");
    assert_eq!(res_ass.cue_count, 1);
    assert!(res_ass.vtt.contains("00:00:10.500 --> 00:00:13.250"));
    assert!(res_ass.vtt.contains("First\nLine"));
    assert!(!res_ass.vtt.contains("{\\i1}"));

    assert!(convert_to_webvtt_in_ram("empty.srt", "   ").is_err());
}

