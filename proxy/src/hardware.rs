use serde::{Deserialize, Serialize};

use crate::provider::StreamCandidate;
use crate::store::AppSettings;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HardwareProfile {
    pub id: String,
    pub group: String,
    pub name: String,
    pub chip: String,
    pub panel_summary: String,
    pub native_width: u32,
    pub native_height: u32,
    pub refresh_hz: u32,
    pub hw_av1: bool,
    pub true_hdr_xdr: bool,
    pub max_native_tier: String, // "1080p" | "4K"
    pub allow_remux_default: bool,
    pub estimated_bandwidth_saved: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DisplayOverride {
    pub max_height: u32,
    pub hdr_capable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HiddenStream {
    pub stream: StreamCandidate,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HardwareCatalogResponse {
    pub detected: HardwareProfile,
    pub profiles: Vec<HardwareProfile>,
}

pub fn macbook_catalog() -> Vec<HardwareProfile> {
    vec![
        // MacBook Neo
        HardwareProfile {
            id: "neo_13_a18_pro".to_string(),
            group: "MacBook Neo".to_string(),
            name: "MacBook Neo 13\" (A18 Pro, 2026)".to_string(),
            chip: "A18 Pro".to_string(),
            panel_summary: "IPS SDR • 2408×1506 • 60Hz • sRGB".to_string(),
            native_width: 2408,
            native_height: 1506,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        // MacBook Air 13"
        HardwareProfile {
            id: "air_13_m1".to_string(),
            group: "MacBook Air 13\"".to_string(),
            name: "MacBook Air 13\" (M1, 2020)".to_string(),
            chip: "M1".to_string(),
            panel_summary: "IPS SDR • 2560×1600 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1600,
            refresh_hz: 60,
            hw_av1: false,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~60–80%".to_string(),
        },
        HardwareProfile {
            id: "air_13_m2".to_string(),
            group: "MacBook Air 13\"".to_string(),
            name: "MacBook Air 13\" (M2, 2022)".to_string(),
            chip: "M2".to_string(),
            panel_summary: "IPS SDR • 2560×1664 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1664,
            refresh_hz: 60,
            hw_av1: false,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~60–80%".to_string(),
        },
        HardwareProfile {
            id: "air_13_m3".to_string(),
            group: "MacBook Air 13\"".to_string(),
            name: "MacBook Air 13\" (M3, 2024)".to_string(),
            chip: "M3".to_string(),
            panel_summary: "IPS SDR • 2560×1664 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1664,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        HardwareProfile {
            id: "air_13_m4".to_string(),
            group: "MacBook Air 13\"".to_string(),
            name: "MacBook Air 13\" (M4, 2025)".to_string(),
            chip: "M4".to_string(),
            panel_summary: "IPS SDR • 2560×1664 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1664,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        HardwareProfile {
            id: "air_13_m5".to_string(),
            group: "MacBook Air 13\"".to_string(),
            name: "MacBook Air 13\" (M5, 2026)".to_string(),
            chip: "M5".to_string(),
            panel_summary: "IPS SDR • 2560×1664 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1664,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        // MacBook Air 15"
        HardwareProfile {
            id: "air_15_m2".to_string(),
            group: "MacBook Air 15\"".to_string(),
            name: "MacBook Air 15\" (M2, 2023)".to_string(),
            chip: "M2".to_string(),
            panel_summary: "IPS SDR • 2880×1864 • 60Hz • No XDR".to_string(),
            native_width: 2880,
            native_height: 1864,
            refresh_hz: 60,
            hw_av1: false,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~60–80%".to_string(),
        },
        HardwareProfile {
            id: "air_15_m3".to_string(),
            group: "MacBook Air 15\"".to_string(),
            name: "MacBook Air 15\" (M3, 2024)".to_string(),
            chip: "M3".to_string(),
            panel_summary: "IPS SDR • 2880×1864 • 60Hz • No XDR".to_string(),
            native_width: 2880,
            native_height: 1864,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        HardwareProfile {
            id: "air_15_m4".to_string(),
            group: "MacBook Air 15\"".to_string(),
            name: "MacBook Air 15\" (M4, 2025)".to_string(),
            chip: "M4".to_string(),
            panel_summary: "IPS SDR • 2880×1864 • 60Hz • No XDR".to_string(),
            native_width: 2880,
            native_height: 1864,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        HardwareProfile {
            id: "air_15_m5".to_string(),
            group: "MacBook Air 15\"".to_string(),
            name: "MacBook Air 15\" (M5, 2026)".to_string(),
            chip: "M5".to_string(),
            panel_summary: "IPS SDR • 2880×1864 • 60Hz • No XDR".to_string(),
            native_width: 2880,
            native_height: 1864,
            refresh_hz: 60,
            hw_av1: true,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~55–75%".to_string(),
        },
        // MacBook Pro 13"
        HardwareProfile {
            id: "pro_13_m1".to_string(),
            group: "MacBook Pro 13\"".to_string(),
            name: "MacBook Pro 13\" (M1, 2020)".to_string(),
            chip: "M1".to_string(),
            panel_summary: "IPS SDR • 2560×1600 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1600,
            refresh_hz: 60,
            hw_av1: false,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~60–80%".to_string(),
        },
        HardwareProfile {
            id: "pro_13_m2".to_string(),
            group: "MacBook Pro 13\"".to_string(),
            name: "MacBook Pro 13\" (M2, 2022)".to_string(),
            chip: "M2".to_string(),
            panel_summary: "IPS SDR • 2560×1600 • 60Hz • No XDR".to_string(),
            native_width: 2560,
            native_height: 1600,
            refresh_hz: 60,
            hw_av1: false,
            true_hdr_xdr: false,
            max_native_tier: "1080p".to_string(),
            allow_remux_default: false,
            estimated_bandwidth_saved: "~60–80%".to_string(),
        },
        // MacBook Pro 14" & 16" Liquid Retina XDR (Mini-LED)
        HardwareProfile {
            id: "pro_14_m1_pro".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" (M1 Pro / Max, 2021)".to_string(),
            chip: "M1 Pro / M1 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 • 120Hz • 1000/1600 nits".to_string(),
            native_width: 3024,
            native_height: 1964,
            refresh_hz: 120,
            hw_av1: false,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~15–30%".to_string(),
        },
        HardwareProfile {
            id: "pro_16_m1_pro".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 16\" (M1 Pro / Max, 2021)".to_string(),
            chip: "M1 Pro / M1 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3456×2234 • 120Hz • 1000/1600 nits".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: false,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~15–30%".to_string(),
        },
        HardwareProfile {
            id: "pro_14_16_m2_pro".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" / 16\" (M2 Pro / Max, 2023)".to_string(),
            chip: "M2 Pro / M2 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 / 3456×2234 • 120Hz".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: false,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~15–30%".to_string(),
        },
        HardwareProfile {
            id: "pro_14_16_m3".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" / 16\" (M3 / Pro / Max, 2023)".to_string(),
            chip: "M3 / M3 Pro / M3 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 / 3456×2234 • 120Hz".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: true,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~5–15%".to_string(),
        },
        HardwareProfile {
            id: "pro_14_16_m4".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" / 16\" (M4 / Pro / Max, 2024)".to_string(),
            chip: "M4 / M4 Pro / M4 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 / 3456×2234 • 120Hz".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: true,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~5–15%".to_string(),
        },
        HardwareProfile {
            id: "pro_14_16_m5".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" / 16\" (M5 / Pro / Max, 2025–2026)".to_string(),
            chip: "M5 / M5 Pro / M5 Max".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 / 3456×2234 • 120Hz".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: true,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~5–15%".to_string(),
        },
        HardwareProfile {
            id: "pro_14_m6".to_string(),
            group: "MacBook Pro 14\" / 16\" (Liquid Retina XDR)".to_string(),
            name: "MacBook Pro 14\" (M6, 2026)".to_string(),
            chip: "M6".to_string(),
            panel_summary: "Mini-LED XDR • 3024×1964 • 120Hz ProMotion".to_string(),
            native_width: 3024,
            native_height: 1964,
            refresh_hz: 120,
            hw_av1: true,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~5–15%".to_string(),
        },
        // MacBook Pro 14" & 16" PROLED XDR (Tandem OLED HDR)
        HardwareProfile {
            id: "pro_14_16_proled_m5".to_string(),
            group: "MacBook Pro 14\" / 16\" (PROLED XDR)".to_string(),
            name: "MacBook Pro 14\" / 16\" PROLED XDR (M5 Pro / Max, 2026)".to_string(),
            chip: "M5 Pro / M5 Max".to_string(),
            panel_summary: "Tandem OLED XDR • 120Hz ProMotion • True HDR".to_string(),
            native_width: 3456,
            native_height: 2234,
            refresh_hz: 120,
            hw_av1: true,
            true_hdr_xdr: true,
            max_native_tier: "4K".to_string(),
            allow_remux_default: true,
            estimated_bandwidth_saved: "~5–15%".to_string(),
        },
    ]
}

pub fn find_profile_by_id(id: &str) -> Option<HardwareProfile> {
    macbook_catalog().into_iter().find(|p| p.id == id)
}

pub fn resolve_active_profile(profile_id: &str) -> HardwareProfile {
    let trimmed = profile_id.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return detect_host_hardware_profile();
    }
    find_profile_by_id(trimmed).unwrap_or_else(detect_host_hardware_profile)
}

pub fn detect_host_hardware_profile() -> HardwareProfile {
    let model = read_sysctl("hw.model").unwrap_or_default();
    let brand = read_sysctl("machdep.cpu.brand_string").unwrap_or_default();
    match_hardware_profile(&model, &brand)
}

pub fn match_hardware_profile(hw_model: &str, cpu_brand: &str) -> HardwareProfile {
    let m = hw_model.trim();
    let b = cpu_brand.to_ascii_lowercase();

    let id = match m {
        "MacBookAir10,1" => "air_13_m1",
        "Mac14,2" => "air_13_m2",
        "Mac14,15" => "air_15_m2",
        "Mac15,12" => "air_13_m3",
        "Mac15,13" => "air_15_m3",
        "Mac16,12" => "air_13_m4",
        "Mac16,13" => "air_15_m4",
        "MacBookPro17,1" => "pro_13_m1",
        "Mac14,7" => "pro_13_m2",
        "MacBookPro18,3" | "MacBookPro18,4" => "pro_14_m1_pro",
        "MacBookPro18,1" | "MacBookPro18,2" => "pro_16_m1_pro",
        "Mac14,5" | "Mac14,6" | "Mac14,9" | "Mac14,10" => "pro_14_16_m2_pro",
        "Mac15,3" | "Mac15,6" | "Mac15,7" | "Mac15,8" | "Mac15,9" | "Mac15,10" | "Mac15,11" => {
            "pro_14_16_m3"
        }
        "Mac16,1" | "Mac16,5" | "Mac16,6" | "Mac16,7" | "Mac16,8" => "pro_14_16_m4",
        _ => {
            if b.contains("m6") {
                "pro_14_m6"
            } else if b.contains("m5") && b.contains("air") {
                "air_13_m5"
            } else if b.contains("m5") {
                "pro_14_16_m5"
            } else if b.contains("m4") {
                "pro_14_16_m4"
            } else if b.contains("m3") {
                "pro_14_16_m3"
            } else if b.contains("m2 pro") || b.contains("m2 max") {
                "pro_14_16_m2_pro"
            } else if b.contains("m2") {
                "air_13_m2"
            } else if b.contains("m1 pro") || b.contains("m1 max") {
                "pro_14_m1_pro"
            } else if b.contains("a18 pro") {
                "neo_13_a18_pro"
            } else {
                "air_13_m1"
            }
        }
    };

    find_profile_by_id(id).unwrap_or_else(|| macbook_catalog().remove(0))
}

#[cfg(target_os = "macos")]
fn read_sysctl(key: &str) -> Option<String> {
    let out = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", key])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(not(target_os = "macos"))]
fn read_sysctl(_key: &str) -> Option<String> {
    None
}

/// Applies chip + display capability filtering non-destructively, returning `(visible, hidden)`
/// where every hidden candidate includes exact human-readable reason badges.
pub fn filter_streams_for_hardware(
    streams: Vec<StreamCandidate>,
    profile: &HardwareProfile,
    settings: &AppSettings,
    display_override: Option<&DisplayOverride>,
    dovi_rpu_available: bool,
) -> (Vec<StreamCandidate>, Vec<HiddenStream>) {
    // Live window display override adjusts HDR & resolution caps while keeping chip codec rules intact.
    let (effective_hdr, effective_max_height) = match (settings.hardware_adapt_display, display_override) {
        (true, Some(ov)) => (ov.hdr_capable, ov.max_height),
        _ => {
            let max_h = if profile.max_native_tier == "4K" || settings.hardware_allow_4k_sdr {
                2160
            } else {
                1080
            };
            (profile.true_hdr_xdr, max_h)
        }
    };

    let allow_remux = if effective_hdr && effective_max_height >= 2160 {
        settings.hardware_allow_4k_remux
    } else {
        false
    };

    let mut visible = Vec::with_capacity(streams.len());
    let mut hidden = Vec::new();

    for stream in streams {
        let mut reasons = Vec::new();
        let meta = format!("{} {}", stream.title, stream.name).to_ascii_lowercase();

        // 1. Strict native gate: unsupported codecs, bit depths, and HDR profiles on this
        //    Mac chip + active display. Users can turn `hide_unsupported_streams` off in
        //    Settings -> Playback to see these streams again (ranked lower, not auto-played).
        let strict_native = settings.hide_unsupported_streams;
        if strict_native {
            if !profile.hw_av1 && has_av1_tag(&meta) {
                reasons.push("No HW AV1".to_string());
            }
            if settings.hardware_strict_codec && has_non_native_codec(&meta) {
                reasons.push("Non-Native Codec".to_string());
            }
            if has_12bit_tag(&meta) {
                reasons.push("12-Bit".to_string());
            }
            if has_h264_10bit_tag(&meta) {
                reasons.push("10-bit H.264".to_string());
            }
        }

        // 2. 8K streams hidden on all MacBook screens.
        if has_8k_tag(&meta) {
            reasons.push("8K".to_string());
        }

        // 3. HDR / Dolby Vision filtering (bandwidth saver on SDR displays + DV P7 guard).
        let is_hdr = stream.hdr_rank > 0 || has_hdr_or_dv_tag(&meta);
        if strict_native {
            if !effective_hdr && is_hdr {
                reasons.push("SDR Display".to_string());
            } else if effective_hdr && has_dv_p7_tag(&meta) && !dovi_rpu_available {
                reasons.push("DV P7".to_string());
            }
        }

        // 4. Resolution cap.
        let is_4k = stream.resolution_rank >= 4 || meta.contains("2160p") || contains_token(&meta, "4k");
        let is_1440p = stream.resolution_rank == 3 || meta.contains("1440p");
        if effective_max_height <= 1080 && (is_4k || is_1440p) && !settings.hardware_allow_4k_sdr {
            reasons.push("Above Panel Res".to_string());
        }

        // 5. Oversized 4K Remux cap (>25 GB movies).
        let is_remux = contains_token(&meta, "remux") || meta.contains("bdremux");
        let size_gb = stream.size_gb.unwrap_or(0.0);
        if !allow_remux && is_4k && is_remux && (size_gb == 0.0 || size_gb > 25.0) {
            reasons.push("4K Remux".to_string());
        }

        if reasons.is_empty() {
            visible.push(stream);
        } else {
            hidden.push(HiddenStream { stream, reasons });
        }
    }

    (visible, hidden)
}

/// Returns the index of the best stream for Smart Auto-Play / Instant Play among the
/// already hardware-filtered `streams` list, honoring preferred audio language and
/// `quality_priority` (`balanced` | `highest_fidelity` | `bandwidth_saver`).
pub fn select_autoplay_stream_index(
    streams: &[StreamCandidate],
    settings: &AppSettings,
) -> Option<usize> {
    if streams.is_empty() {
        return None;
    }

    let pref_lang = settings.preferred_audio_lang.trim().to_ascii_lowercase();
    let priority = settings.quality_priority.trim().to_ascii_lowercase();

    streams
        .iter()
        .enumerate()
        .filter(|(_, s)| s.url.is_some() || s.info_hash.is_some())
        .max_by_key(|(idx, s)| {
            let is_direct_or_debrid = if s.url.is_some() { 1i64 } else { 0i64 };
            let lang_match = matches_preferred_language(s, &pref_lang) as i64;
            let res = s.resolution_rank as i64;
            let hdr = s.hdr_rank as i64;
            let audio = s.audio_rank as i64;
            let size_gb = s.size_gb.unwrap_or(0.0).max(0.0);
            let seeders = s.seeders.unwrap_or(0) as i64;
            let cached_bonus = if is_direct_or_debrid == 1
                && (s.provider_kind == "debrid"
                    || s.title.to_ascii_lowercase().contains("cached")
                    || s.name.to_ascii_lowercase().contains("cached"))
            {
                2i64
            } else {
                is_direct_or_debrid
            };

            let score: i64 = match priority.as_str() {
                "highest_fidelity" => {
                    lang_match * 500
                        + res * 300
                        + hdr * 200
                        + audio * 120
                        + cached_bonus * 80
                        + (size_gb.min(120.0) * 2.0) as i64
                        + seeders.min(100)
                }
                "bandwidth_saver" => {
                    let compact_bonus = if size_gb > 0.0 {
                        (30.0 - size_gb.min(30.0)) * 10.0
                    } else {
                        100.0
                    } as i64;
                    let res_pref = match res {
                        2 => 260, // 1080p sweet spot
                        1 => 180, // 720p
                        3 => 160, // 1440p
                        4 => 140, // 4K allowed if compact
                        _ => 80,
                    };
                    lang_match * 500
                        + cached_bonus * 160
                        + res_pref
                        + compact_bonus
                        + hdr * 40
                        + audio * 40
                        + seeders.min(100)
                }
                _ => {
                    // "balanced"
                    let size_penalty = if size_gb > 40.0 {
                        ((size_gb - 40.0) * 4.0) as i64
                    } else {
                        0
                    };
                    lang_match * 500
                        + cached_bonus * 220
                        + res * 220
                        + hdr * 140
                        + audio * 100
                        + seeders.min(150)
                        - size_penalty
                }
            };

            // Stable tie-breaker preferring earlier provider-ordered item.
            (score, std::cmp::Reverse(*idx))
        })
        .map(|(idx, _)| idx)
}

#[allow(dead_code)]
pub fn select_autoplay_stream<'a>(
    streams: &'a [StreamCandidate],
    settings: &AppSettings,
) -> Option<&'a StreamCandidate> {
    select_autoplay_stream_index(streams, settings).and_then(|i| streams.get(i))
}

fn matches_preferred_language(stream: &StreamCandidate, pref_lang: &str) -> bool {
    if pref_lang.is_empty() || pref_lang == "any" {
        return true;
    }
    let aliases: &[&str] = match pref_lang {
        "en" | "eng" | "english" => &["en", "eng", "english"],
        "ja" | "jpn" | "japanese" => &["ja", "jpn", "japanese", "jp"],
        "es" | "spa" | "spanish" => &["es", "spa", "spanish"],
        "fr" | "fre" | "fra" | "french" => &["fr", "fre", "fra", "french"],
        "de" | "deu" | "ger" | "german" => &["de", "deu", "ger", "german"],
        "hi" | "hin" | "hindi" => &["hi", "hin", "hindi"],
        "ar" | "ara" | "arabic" => &["ar", "ara", "arabic"],
        _ => return stream
            .languages
            .iter()
            .any(|l| l.to_ascii_lowercase().contains(pref_lang)),
    };

    if stream.languages.is_empty() {
        // Untyped English releases are usually English default; treat English as soft match.
        return matches!(pref_lang, "en" | "eng" | "english");
    }

    stream.languages.iter().any(|l| {
        let lower = l.to_ascii_lowercase();
        aliases.iter().any(|a| lower == *a || contains_token(&lower, a))
    })
}

fn has_av1_tag(lc: &str) -> bool {
    contains_token(lc, "av1")
}

fn has_non_native_codec(lc: &str) -> bool {
    contains_token(lc, "vc1")
        || lc.contains("vc-1")
        || contains_token(lc, "xvid")
        || contains_token(lc, "divx")
        || lc.contains("mpeg-2")
        || lc.contains("mpeg2")
        || contains_token(lc, "vp9")
        || contains_token(lc, "vp8")
}

/// 12-bit video (HEVC/AVC Main12) is not natively decodable by AVPlayer on Apple Silicon.
fn has_12bit_tag(lc: &str) -> bool {
    contains_token(lc, "12bit")
        || lc.contains("12-bit")
        || lc.contains("12 bit")
        || contains_token(lc, "hi12p")
        || contains_token(lc, "main12")
}


fn has_h264_tag(lc: &str) -> bool {
    contains_token(lc, "h264")
        || contains_token(lc, "h.264")
        || contains_token(lc, "avc")
        || contains_token(lc, "x264")
}

/// AVPlayer only decodes 8-bit H.264 natively; Hi10P / 10-bit AVC is not supported.
fn has_h264_10bit_tag(lc: &str) -> bool {
    if !has_h264_tag(lc) {
        return false;
    }
    contains_token(lc, "10bit")
        || lc.contains("10-bit")
        || lc.contains("10 bit")
        || contains_token(lc, "hi10p")
        || contains_token(lc, "hi10")
}

fn has_8k_tag(lc: &str) -> bool {
    contains_token(lc, "8k") || lc.contains("4320p")
}

fn has_hdr_or_dv_tag(lc: &str) -> bool {
    lc.contains("hdr10")
        || contains_token(lc, "hdr")
        || contains_token(lc, "hlg")
        || lc.contains("dolby vision")
        || lc.contains("dovi")
        || contains_token(lc, "dv")
        || lc.contains("dvh1")
}

fn has_dv_p7_tag(lc: &str) -> bool {
    let mentions_dv = lc.contains("dolby vision") || lc.contains("dovi") || contains_token(lc, "dv");
    mentions_dv
        && (lc.contains("profile 7")
            || lc.contains("profile.7")
            || contains_token(lc, "p7")
            || lc.contains("dv7")
            || lc.contains("fel"))
}

fn contains_token(haystack: &str, token: &str) -> bool {
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(token) {
        let abs = start + pos;
        let before_ok = abs == 0
            || !haystack[..abs]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        let after = abs + token.len();
        let after_ok = after >= haystack.len()
            || !haystack[after..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = after;
    }
    false
}
