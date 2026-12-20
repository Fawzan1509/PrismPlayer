use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use rquickjs::{Context, Function, Runtime};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::error::ApiError;
use crate::http_client::HttpClient;
use crate::provider::{
    parse_languages, parse_size_gb, parse_stream_tags, BoxFuture, ExternalSubtitle,
    StreamCandidate, StreamProvider, StreamQuery,
};
use crate::store::{make_id, now_unix, AppStore, PluginEntry, PluginRepo};

const PLUGIN_MEMORY_LIMIT_BYTES: usize = 96 * 1024 * 1024;
const PLUGIN_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CONCURRENT_PLUGINS: usize = 6;
const VYSETV_HELPERS_JS: &str = include_str!("vysetv_helpers.js");
const VYSETV_VEGA_JS: &str = include_str!("vysetv_vega.js");
const VEGA_SKIP_PROVIDERS: &[&str] = &["torrentio", "youtube", "durbinLive", "liveTgTv"];

#[derive(Debug, Deserialize)]
struct PluginRawSubtitle {
    #[serde(default, alias = "file", alias = "link")]
    url: String,
    #[serde(default, alias = "lang")]
    language: String,
    #[serde(default)]
    label: String,
}

/// Supports VyseTV native return shape:
/// `{ url, type: 'hls'|'dash'|'mp4', quality, server, label, audio, size, headers, subtitles }`
/// plus community/scraper variations (`link`, `file`, `name`, `title`, `isHls`, `is_hls`).
#[derive(Debug, Deserialize)]
struct PluginRawResult {
    #[serde(default)]
    title: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    server: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    audio: String,
    #[serde(default)]
    size: serde_json::Value,
    #[serde(default, rename = "type")]
    stream_type: String,
    #[serde(default, alias = "link", alias = "file")]
    url: String,
    #[serde(default)]
    headers: HashMap<String, String>,
    #[serde(rename = "isHls", alias = "is_hls", default)]
    is_hls: bool,
    #[serde(default)]
    quality: Option<serde_json::Value>,
    #[serde(default)]
    subtitles: Vec<PluginRawSubtitle>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PluginDiagnostic {
    pub plugin_id: String,
    pub plugin_name: String,
    pub script_url: String,
    /// "ready" | "zero_streams" | "fetch_error" | "js_error" | "timeout" | "skipped"
    pub status: String,
    pub elapsed_ms: u64,
    pub raw_count: usize,
    pub normalized_count: usize,
    pub logs: Vec<String>,
    pub error: Option<String>,
    pub streams: Vec<StreamCandidate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RepoDiagnosticReport {
    pub repo_url: String,
    pub normalized_url: String,
    pub http_status: u16,
    pub repo_name: Option<String>,
    pub format: Option<String>,
    pub plugin_count: usize,
    pub parse_error: Option<String>,
    pub plugins: Vec<PluginDiagnostic>,
}

pub struct PluginExecutionOutput {
    pub raw_json: String,
    pub logs: Vec<String>,
}

/// Matches VyseTV `normalizeRepoUrl` in `lib/data/sources/plugins/js_plugins.dart`:
/// - `vyse://plugin?repo=...` / `vysetv://plugin?url=...`
/// - `https://github.com/owner/repo/blob/...` -> raw.githubusercontent.com
/// - `https://github.com/owner/repo` -> raw.githubusercontent.com/owner/repo/HEAD/repo.json
pub fn normalize_repo_url(input: &str) -> String {
    let mut u = input.trim().to_string();
    if let Ok(parsed) = Url::parse(&u) {
        if matches!(parsed.scheme(), "vyse" | "vysetv") && parsed.host_str() == Some("plugin") {
            if let Some((_, val)) = parsed
                .query_pairs()
                .find(|(k, _)| k == "repo" || k == "url")
            {
                let target = val.trim();
                if !target.is_empty() {
                    u = target.to_string();
                }
            }
        }
    }
    if let Ok(parsed) = Url::parse(&u) {
        if parsed.host_str() == Some("github.com") {
            let segs: Vec<&str> = parsed
                .path_segments()
                .map(|s| s.filter(|x| !x.is_empty()).collect())
                .unwrap_or_default();
            if segs.len() >= 4 && segs[2] == "blob" {
                let tail = segs[3..].join("/");
                return format!("https://raw.githubusercontent.com/{}/{}/{tail}", segs[0], segs[1]);
            }
            if segs.len() == 2 {
                let repo = segs[1].strip_suffix(".git").unwrap_or(segs[1]);
                return format!("https://raw.githubusercontent.com/{}/{repo}/HEAD/repo.json", segs[0]);
            }
        }
    }
    u
}

/// Parses VyseTV `repo.json` or scraper-list `manifest.json` without panicking on partial/bad rows.
pub fn parse_plugin_repo_json(
    repo_url: &str,
    json: &serde_json::Value,
    order: i32,
) -> Result<PluginRepo, ApiError> {
    let parsed_base = Url::parse(repo_url.trim())
        .map_err(|_| ApiError::bad_request("invalid_repo_url", "Invalid repo.json URL."))?;

    if let Some(arr) = json.as_array() {
        let is_vega_manifest = !arr.is_empty()
            && arr.iter().any(|item| item.get("value").and_then(|v| v.as_str()).is_some())
            && arr.iter().all(|item| {
                item.get("url").is_none()
                    && item.get("scriptUrl").is_none()
                    && item.get("script_url").is_none()
                    && item.get("filename").is_none()
                    && item.get("script").is_none()
            });
        if is_vega_manifest {
            return parse_vega_manifest_array(&parsed_base, arr, order);
        }
    }

    let is_scraper_manifest = json.get("scrapers").and_then(|v| v.as_array()).is_some();
    let format = if is_scraper_manifest {
        "scraper_manifest".to_string()
    } else {
        "vysetv_repo".to_string()
    };

    let repo_name = json
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Plugin Repository")
        .to_string();
    let repo_desc = json
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let repo_id = json
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .unwrap_or_else(|| make_id("repo"));

    let raw_list = if let Some(arr) = json.as_array() {
        arr.clone()
    } else if let Some(arr) = json.get("plugins").and_then(|v| v.as_array()) {
        arr.clone()
    } else if let Some(arr) = json.get("scrapers").and_then(|v| v.as_array()) {
        arr.clone()
    } else if let Some(arr) = json.get("providers").and_then(|v| v.as_array()) {
        arr.clone()
    } else {
        return Err(ApiError::unprocessable(
            "invalid_repo_schema",
            "Manifest must contain a `plugins`, `scrapers`, or `providers` array.",
        ));
    };

    let mut plugins = Vec::new();
    let mut seen_ids = HashSet::new();
    for item in raw_list {
        if !item.is_object() {
            continue;
        }
        let Some(script_raw) = item
            .get("url")
            .or_else(|| item.get("scriptUrl"))
            .or_else(|| item.get("script_url"))
            .or_else(|| item.get("filename"))
            .or_else(|| item.get("script"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        else {
            continue;
        };
        let resolved_url = match parsed_base.join(script_raw.trim()) {
            Ok(u) if matches!(u.scheme(), "http" | "https") => u.to_string(),
            _ => continue,
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Plugin")
            .to_string();
        let raw_id = item
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| make_id("plugin"));
        if !seen_ids.insert(raw_id.clone()) {
            continue;
        }
        let version = item
            .get("version")
            .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
            .unwrap_or_else(|| "1.0.0".to_string());
        let description = item
            .get("note")
            .or_else(|| item.get("description"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let media_types = item
            .get("types")
            .or_else(|| item.get("supportedTypes"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_ascii_lowercase()))
                    .collect::<Vec<_>>()
            })
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["movie".to_string(), "tv".to_string()]);
        let enabled = item.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);

        plugins.push(PluginEntry {
            id: raw_id,
            name,
            version,
            description,
            script_url: resolved_url,
            media_types,
            enabled,
            last_status: None,
            last_error: None,
            last_logs: Vec::new(),
            last_run_unix: None,
        });
    }

    Ok(PluginRepo {
        id: repo_id,
        repo_url: parsed_base.to_string(),
        name: repo_name,
        description: repo_desc,
        enabled: true,
        order,
        format,
        plugins,
        last_status: Some("ready".to_string()),
        last_error: None,
        last_refreshed_unix: Some(now_unix()),
    })
}

fn parse_vega_manifest_array(
    parsed_base: &Url,
    arr: &[serde_json::Value],
    order: i32,
) -> Result<PluginRepo, ApiError> {
    let mut plugins = Vec::new();
    let mut seen_ids = HashSet::new();

    for item in arr {
        let Some(value_raw) = item.get("value").and_then(|v| v.as_str()) else {
            continue;
        };
        let value = value_raw.trim();
        if value.is_empty()
            || value.len() > 60
            || !value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
        {
            continue;
        }
        if item.get("disabled").and_then(|v| v.as_bool()) == Some(true)
            || VEGA_SKIP_PROVIDERS.contains(&value)
        {
            continue;
        }
        let id = format!("vega-{value}");
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        let Ok(dist_url) = parsed_base.join(&format!("dist/{value}")) else {
            continue;
        };
        if !matches!(dist_url.scheme(), "http" | "https") {
            continue;
        }
        let name = item
            .get("display_name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(value)
            .to_string();
        let version = item
            .get("version")
            .map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))
            .unwrap_or_else(|| "1.0".to_string());
        let kind = item
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if kind.eq_ignore_ascii_case("comic") || kind.eq_ignore_ascii_case("manga") {
            continue;
        }
        plugins.push(PluginEntry {
            id,
            name,
            version,
            description: kind,
            script_url: dist_url.to_string(),
            media_types: vec!["movie".to_string(), "tv".to_string()],
            enabled: true,
            last_status: None,
            last_error: None,
            last_logs: Vec::new(),
            last_run_unix: None,
        });
        if plugins.len() >= 100 {
            break;
        }
    }

    Ok(PluginRepo {
        id: make_id("repo"),
        repo_url: parsed_base.to_string(),
        name: "Vega Providers".to_string(),
        description: "Multi-file Vega JS provider repository".to_string(),
        enabled: true,
        order,
        format: "vega_manifest".to_string(),
        plugins,
        last_status: Some("ready".to_string()),
        last_error: None,
        last_refreshed_unix: Some(now_unix()),
    })
}

pub async fn fetch_plugin_repo(
    http: &HttpClient,
    repo_url: &str,
    doh_enabled: bool,
    doh_url: &str,
    order: i32,
) -> Result<PluginRepo, ApiError> {
    let normalized = normalize_repo_url(repo_url);
    let parsed_base = Url::parse(normalized.trim())
        .map_err(|_| ApiError::bad_request("invalid_repo_url", "Invalid repo.json URL."))?;

    let resp = http
        .get_with_doh(
            parsed_base.as_str(),
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(12),
        )
        .await?;
    if !resp.status().is_success() {
        return Err(ApiError::bad_gateway(
            "repo_http_error",
            format!("Plugin repo returned HTTP {}", resp.status()),
        ));
    }
    let json: serde_json::Value = resp.json().await.map_err(|err| {
        ApiError::unprocessable("invalid_repo_json", format!("Invalid repo.json: {err}"))
    })?;

    parse_plugin_repo_json(parsed_base.as_str(), &json, order)
}

/// Normalizes raw plugin output JSON (array OR single object) into `(raw_count, Vec<StreamCandidate>)`.
pub fn normalize_plugin_streams(
    raw_json: &str,
    repo_id: &str,
    repo_name: &str,
    plugin_name: &str,
    provider_order: i32,
) -> Result<(usize, Vec<StreamCandidate>), ApiError> {
    let value: serde_json::Value = serde_json::from_str(raw_json).map_err(|err| {
        ApiError::unprocessable("plugin_json_error", format!("Invalid JSON returned by plugin: {err}"))
    })?;

    let arr: Vec<serde_json::Value> = if let Some(a) = value.as_array() {
        a.clone()
    } else if value.is_object() {
        vec![value]
    } else {
        Vec::new()
    };

    let raw_count = arr.len();
    let mut results = Vec::new();

    for entry in arr {
        let Ok(item) = serde_json::from_value::<PluginRawResult>(entry) else {
            continue;
        };
        let url_trimmed = item.url.trim();
        if !(url_trimmed.starts_with("http://") || url_trimmed.starts_with("https://")) {
            continue;
        }
        let quality_str = item
            .quality
            .as_ref()
            .and_then(|v| {
                v.as_str()
                    .map(String::from)
                    .or_else(|| v.as_u64().map(|n| format!("{n}p")))
            })
            .unwrap_or_default();
        let size_raw = item
            .size
            .as_str()
            .map(String::from)
            .unwrap_or_else(|| match &item.size {
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            });

        let display_title = if !item.title.is_empty() {
            item.title
        } else if !item.label.is_empty() {
            item.label
        } else if !item.server.is_empty() {
            format!("{} {quality_str}", item.server).trim().to_string()
        } else {
            plugin_name.to_string()
        };
        let display_name = if !item.server.is_empty() {
            item.server
        } else if !item.name.is_empty() {
            item.name
        } else {
            plugin_name.to_string()
        };

        let combined = format!(
            "{display_name} {display_title} {quality_str} {} {size_raw}",
            item.audio
        );
        let (quality, res_rank, hdr_tag, hdr_rank, audio_tag, audio_rank, parsed_size) =
            parse_stream_tags(&combined);
        let size_text = if !size_raw.trim().is_empty() {
            Some(size_raw.trim().to_string())
        } else {
            parsed_size
        };
        let size_gb = parse_size_gb(size_text.as_deref());
        let size_bytes = size_gb.map(|g| (g * 1_073_741_824.0) as u64);
        let mut languages = parse_languages(&combined);
        if !item.audio.trim().is_empty()
            && !languages
                .iter()
                .any(|l| l.eq_ignore_ascii_case(item.audio.trim()))
        {
            languages.insert(0, item.audio.trim().to_string());
        }

        let stype_lc = item.stream_type.to_ascii_lowercase();
        let is_hls = item.is_hls
            || stype_lc == "hls"
            || url_trimmed.to_ascii_lowercase().contains(".m3u8");

        let subtitles = item
            .subtitles
            .into_iter()
            .filter(|s| s.url.starts_with("http://") || s.url.starts_with("https://"))
            .map(|s| ExternalSubtitle {
                url: s.url,
                language: s.language,
                label: s.label,
            })
            .collect();

        results.push(StreamCandidate {
            provider_id: format!("repo:{repo_id}"),
            provider_name: format!("{repo_name} · {plugin_name}"),
            provider_kind: "js_plugin".to_string(),
            title: display_title,
            name: display_name,
            url: Some(url_trimmed.to_string()),
            info_hash: None,
            file_idx: None,
            seeders: None,
            sources: Vec::new(),
            headers: item.headers,
            subtitles,
            quality,
            hdr_tag,
            audio_tag,
            size_text,
            size_gb,
            size_bytes,
            languages,
            is_hls,
            resolution_rank: res_rank,
            hdr_rank,
            audio_rank,
            provider_order,
        });
    }

    Ok((raw_count, results))
}

async fn fetch_plugin_text(
    http: &HttpClient,
    url: &str,
    allow_local_for_test: bool,
) -> Result<(u16, String), ApiError> {
    let res = if allow_local_for_test {
        http.plugin_fetch_with_validators(
            "GET",
            url,
            &HashMap::new(),
            None,
            Duration::from_secs(8),
            |u| Url::parse(u).map_err(|_| ApiError::bad_request("invalid_url", "Invalid URL")),
            |u| Url::parse(u).map_err(|_| ApiError::bad_request("invalid_url", "Invalid URL")),
        )
        .await?
    } else {
        http.plugin_fetch("GET", url, &HashMap::new(), None, Duration::from_secs(8))
            .await?
    };
    Ok((res.0, res.1))
}

fn is_vega_entry(repo_format: &str, script_url: &str) -> bool {
    repo_format == "vega_manifest"
        || (!script_url.ends_with(".js") && script_url.contains("/dist/"))
}

async fn compose_vega_plugin_script(
    http: &HttpClient,
    dist_url: &str,
    allow_local_for_test: bool,
) -> Result<String, ApiError> {
    let trimmed = dist_url.trim_end_matches('/');
    let Some((base_url, value)) = trimmed.rsplit_once("/dist/") else {
        return Err(ApiError::unprocessable(
            "invalid_vega_dist_url",
            format!("Invalid Vega module base URL '{dist_url}'"),
        ));
    };
    let required = ["posts", "meta", "stream"];
    let optional = ["episodes", "catalog"];
    let mut all_mods = Vec::with_capacity(5);
    all_mods.extend(required.iter().map(|m| (*m, true)));
    all_mods.extend(optional.iter().map(|m| (*m, false)));

    let fetches = all_mods.iter().map(|(mod_name, is_req)| {
        let mod_url = format!("{trimmed}/{mod_name}.js");
        let mname = *mod_name;
        let req = *is_req;
        async move {
            match fetch_plugin_text(http, &mod_url, allow_local_for_test).await {
                Ok((status, body)) if (200..300).contains(&status) => Ok((mname, Some(body))),
                Ok((404, _)) if !req => Ok((mname, None)),
                Ok((status, _)) => Err(ApiError::bad_gateway(
                    "vega_module_http_error",
                    format!("Vega module '{mname}.js' returned HTTP {status}"),
                )),
                Err(_err) if !req => Ok((mname, None)),
                Err(err) => Err(err),
            }
        }
    });

    let results = futures_util::future::join_all(fetches).await;
    let mut script = String::with_capacity(16 * 1024);
    script.push_str(VYSETV_VEGA_JS);
    script.push('\n');
    let base_json = serde_json::to_string(base_url).unwrap_or_else(|_| "\"\"".to_string());
    let val_json = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
    script.push_str(&format!("__vega.source({base_json}, {val_json});\n"));

    for item in results {
        let (mod_name, code_opt) = item?;
        if let Some(code) = code_opt {
            let name_json = serde_json::to_string(mod_name).unwrap_or_else(|_| "\"\"".to_string());
            script.push_str(&format!(
                "__vega.module({name_json}, function(exports, module, require, __awaiter, providerGlobal) {{\n{code}\n}});\n"
            ));
        }
    }
    Ok(script)
}

/// Runs a single plugin with full timing, logs, and structured error diagnostics (no silent swallowing).
pub async fn run_plugin_diagnostic(
    http: &HttpClient,
    repo: &PluginRepo,
    plugin: &PluginEntry,
    query: &StreamQuery,
    allow_local_for_test: bool,
) -> PluginDiagnostic {
    let started = Instant::now();
    let is_vega = is_vega_entry(&repo.format, &plugin.script_url);
    let missing_tmdb_for_scraper = !is_vega
        && repo.format == "scraper_manifest"
        && query.tmdb_id.is_none();

    let script_res: Result<String, ApiError> = if is_vega {
        compose_vega_plugin_script(http, &plugin.script_url, allow_local_for_test).await
    } else {
        match fetch_plugin_text(http, &plugin.script_url, allow_local_for_test).await {
            Ok((status, body)) if (200..300).contains(&status) => Ok(body),
            Ok((status, _)) => Err(ApiError::bad_gateway(
                "script_fetch_error",
                format!("Script fetch returned HTTP {status}"),
            )),
            Err(err) => Err(err),
        }
    };

    let script_src = match script_res {
        Ok(body) => body,
        Err(err) => {
            return PluginDiagnostic {
                plugin_id: plugin.id.clone(),
                plugin_name: plugin.name.clone(),
                script_url: plugin.script_url.clone(),
                status: "fetch_error".to_string(),
                elapsed_ms: started.elapsed().as_millis() as u64,
                raw_count: 0,
                normalized_count: 0,
                logs: Vec::new(),
                error: Some(err.message),
                streams: Vec::new(),
            };
        }
    };

    let exec = run_sandboxed_plugin_inner(
        http.clone(),
        script_src,
        plugin.id.clone(),
        query.clone(),
        PLUGIN_TIMEOUT,
        allow_local_for_test,
    )
    .await;

    let elapsed_ms = started.elapsed().as_millis() as u64;
    let tmdb_warn = "Missing TMDB ID (add a free TMDB v3 key in Settings -> Debrid & Servers)";
    match exec {
        Ok(mut out) => {
            if missing_tmdb_for_scraper {
                out.logs.push(format!("[warn] {tmdb_warn}"));
            }
            match normalize_plugin_streams(
                &out.raw_json,
                &repo.id,
                &repo.name,
                &plugin.name,
                repo.order,
            ) {
                Ok((raw_count, streams)) => {
                    let norm_count = streams.len();
                    let status = if norm_count == 0 {
                        "zero_streams"
                    } else {
                        "ready"
                    };
                    let err_msg = if norm_count == 0 && raw_count > 0 {
                        Some("Plugin returned entries, but none had valid http(s) stream URLs.".to_string())
                    } else if norm_count == 0 && missing_tmdb_for_scraper {
                        Some(tmdb_warn.to_string())
                    } else {
                        None
                    };
                    PluginDiagnostic {
                        plugin_id: plugin.id.clone(),
                        plugin_name: plugin.name.clone(),
                        script_url: plugin.script_url.clone(),
                        status: status.to_string(),
                        elapsed_ms,
                        raw_count,
                        normalized_count: norm_count,
                        logs: out.logs,
                        error: err_msg,
                        streams,
                    }
                }
                Err(err) => PluginDiagnostic {
                    plugin_id: plugin.id.clone(),
                    plugin_name: plugin.name.clone(),
                    script_url: plugin.script_url.clone(),
                    status: "js_error".to_string(),
                    elapsed_ms,
                    raw_count: 0,
                    normalized_count: 0,
                    logs: out.logs,
                    error: Some(err.message),
                    streams: Vec::new(),
                },
            }
        }
        Err((err, mut logs)) => {
            if missing_tmdb_for_scraper {
                logs.push(format!("[warn] {tmdb_warn}"));
            }
            let status = if err.code == "plugin_timeout" {
                "timeout"
            } else {
                "js_error"
            };
            PluginDiagnostic {
                plugin_id: plugin.id.clone(),
                plugin_name: plugin.name.clone(),
                script_url: plugin.script_url.clone(),
                status: status.to_string(),
                elapsed_ms,
                raw_count: 0,
                normalized_count: 0,
                logs,
                error: Some(err.message),
                streams: Vec::new(),
            }
        }
    }
}

pub async fn diagnose_repo(
    http: &HttpClient,
    repo_url: &str,
    doh_enabled: bool,
    doh_url: &str,
    sample_query: Option<StreamQuery>,
) -> RepoDiagnosticReport {
    let normalized = normalize_repo_url(repo_url);
    let resp = match http
        .get_with_doh(
            &normalized,
            &HashMap::new(),
            doh_enabled,
            doh_url,
            Duration::from_secs(12),
        )
        .await
    {
        Ok(r) => r,
        Err(err) => {
            return RepoDiagnosticReport {
                repo_url: repo_url.to_string(),
                normalized_url: normalized,
                http_status: 0,
                repo_name: None,
                format: None,
                plugin_count: 0,
                parse_error: Some(err.message),
                plugins: Vec::new(),
            };
        }
    };

    let http_status = resp.status().as_u16();
    if !resp.status().is_success() {
        return RepoDiagnosticReport {
            repo_url: repo_url.to_string(),
            normalized_url: normalized,
            http_status,
            repo_name: None,
            format: None,
            plugin_count: 0,
            parse_error: Some(format!("HTTP {http_status} fetching repo.json")),
            plugins: Vec::new(),
        };
    }

    let json: serde_json::Value = match resp.json().await {
        Ok(j) => j,
        Err(err) => {
            return RepoDiagnosticReport {
                repo_url: repo_url.to_string(),
                normalized_url: normalized,
                http_status,
                repo_name: None,
                format: None,
                plugin_count: 0,
                parse_error: Some(format!("Invalid JSON: {err}")),
                plugins: Vec::new(),
            };
        }
    };

    let repo = match parse_plugin_repo_json(&normalized, &json, 0) {
        Ok(r) => r,
        Err(err) => {
            return RepoDiagnosticReport {
                repo_url: repo_url.to_string(),
                normalized_url: normalized,
                http_status,
                repo_name: None,
                format: None,
                plugin_count: 0,
                parse_error: Some(err.message),
                plugins: Vec::new(),
            };
        }
    };

    let mut plugins = Vec::new();
    if let Some(query) = sample_query {
        let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PLUGINS));
        let mut join_set = tokio::task::JoinSet::new();
        for p in repo.plugins.iter().filter(|p| p.enabled) {
            let permit_sem = sem.clone();
            let http_c = http.clone();
            let repo_c = repo.clone();
            let q_c = query.clone();
            let p_c = p.clone();
            join_set.spawn(async move {
                let _permit = permit_sem.acquire_owned().await;
                run_plugin_diagnostic(&http_c, &repo_c, &p_c, &q_c, false).await
            });
        }
        while let Some(res) = join_set.join_next().await {
            if let Ok(diag) = res {
                plugins.push(diag);
            }
        }
    }

    RepoDiagnosticReport {
        repo_url: repo_url.to_string(),
        normalized_url: normalized,
        http_status,
        repo_name: Some(repo.name),
        format: Some(repo.format),
        plugin_count: repo.plugins.len(),
        parse_error: None,
        plugins,
    }
}

pub async fn persist_plugin_diagnostic(store: &AppStore, repo_id: &str, diag: &PluginDiagnostic) {
    let _ = store
        .update(|s| {
            if let Some(repo) = s.plugin_repos.iter_mut().find(|r| r.id == repo_id) {
                if let Some(p) = repo.plugins.iter_mut().find(|p| p.id == diag.plugin_id) {
                    p.last_status = Some(diag.status.clone());
                    p.last_error = diag.error.clone();
                    p.last_logs = diag.logs.clone();
                    p.last_run_unix = Some(now_unix());
                }
            }
            Ok(())
        })
        .await;
}

pub struct PluginRepoProvider {
    pub repo: PluginRepo,
    pub http: HttpClient,
    pub order: i32,
    pub store: Option<AppStore>,
}

impl StreamProvider for PluginRepoProvider {
    fn id(&self) -> &str {
        &self.repo.id
    }

    fn name(&self) -> &str {
        &self.repo.name
    }

    fn kind(&self) -> &str {
        "js_plugin"
    }

    fn resolve_streams<'a>(
        &'a self,
        query: &'a StreamQuery,
    ) -> BoxFuture<'a, Result<Vec<StreamCandidate>, ApiError>> {
        Box::pin(async move {
            let mut results = Vec::new();
            let mut errors = Vec::new();
            let sem = Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PLUGINS));
            let mut join_set = tokio::task::JoinSet::new();

            for plugin in self.repo.plugins.iter().filter(|p| p.enabled).cloned() {
                let type_ok = plugin.media_types.is_empty()
                    || plugin.media_types.iter().any(|t| {
                        let lc = t.to_ascii_lowercase();
                        lc == query.media_type
                            || (query.media_type == "series" && (lc == "tv" || lc == "show"))
                            || (query.media_type == "tv" && (lc == "series" || lc == "show"))
                    });
                if !type_ok {
                    continue;
                }

                let permit_sem = sem.clone();
                let http_c = self.http.clone();
                let repo_c = self.repo.clone();
                let q_c = query.clone();
                let order = self.order;
                let store_opt = self.store.clone();
                join_set.spawn(async move {
                    let _permit = permit_sem.acquire_owned().await;
                    let mut diag = run_plugin_diagnostic(&http_c, &repo_c, &plugin, &q_c, false).await;
                    for s in &mut diag.streams {
                        s.provider_order = order;
                    }
                    if let Some(ref store) = store_opt {
                        persist_plugin_diagnostic(store, &repo_c.id, &diag).await;
                    }
                    diag
                });
            }

            while let Some(joined) = join_set.join_next().await {
                let Ok(diag) = joined else { continue };
                if let Some(err) = diag.error {
                    eprintln!(
                        "[plugin:{}] {} ({}ms): {}",
                        diag.plugin_name, diag.status, diag.elapsed_ms, err
                    );
                    errors.push(format!("{}: {err}", diag.plugin_name));
                }
                results.extend(diag.streams);
            }

            if results.is_empty() && !errors.is_empty() {
                return Err(ApiError::bad_gateway("plugin_errors", errors.join(" | ")));
            }
            Ok(results)
        })
    }
}

#[cfg(test)]
pub(crate) async fn run_sandboxed_plugin(
    http: HttpClient,
    script_src: String,
    query: StreamQuery,
    timeout: Duration,
) -> Result<PluginExecutionOutput, ApiError> {
    run_sandboxed_plugin_inner(http, script_src, "plugin".to_string(), query, timeout, false)
        .await
        .map_err(|(err, _)| err)
}

pub(crate) async fn run_sandboxed_plugin_inner(
    http: HttpClient,
    script_src: String,
    plugin_id: String,
    query: StreamQuery,
    timeout: Duration,
    allow_local_for_test: bool,
) -> Result<PluginExecutionOutput, (ApiError, Vec<String>)> {
    let handle = tokio::runtime::Handle::current();
    let deadline = Instant::now() + timeout;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let cancel_timer = cancel_flag.clone();
    let logs: Arc<StdMutex<Vec<String>>> = Arc::new(StdMutex::new(Vec::new()));
    let logs_out = logs.clone();

    let timer_task = tokio::spawn(async move {
        tokio::time::sleep(timeout).await;
        cancel_timer.store(true, Ordering::Relaxed);
    });

    let res = tokio::task::spawn_blocking(move || -> Result<String, ApiError> {
        let rt = Runtime::new()
            .map_err(|err| ApiError::internal("quickjs_init_failed", format!("{err}")))?;
        rt.set_memory_limit(PLUGIN_MEMORY_LIMIT_BYTES);

        let flag_for_int = cancel_flag.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            flag_for_int.load(Ordering::Relaxed) || Instant::now() >= deadline
        })));

        let ctx = Context::full(&rt)
            .map_err(|err| ApiError::internal("quickjs_ctx_failed", format!("{err}")))?;

        let is_tv = query.media_type == "series" || query.media_type == "tv";
        let vysetv_type = if is_tv { "tv" } else { "movie" };
        let title_val = query.title.clone().unwrap_or_default();
        let orig_title_val = query.original_title.clone().unwrap_or_else(|| title_val.clone());
        let titles_val = if query.titles.is_empty() && !title_val.is_empty() {
            vec![title_val.clone()]
        } else {
            query.titles.clone()
        };

        let query_json = serde_json::json!({
            "tmdbId": query.tmdb_id,
            "imdbId": if query.imdb_id.is_empty() { serde_json::Value::Null } else { serde_json::Value::String(query.imdb_id.clone()) },
            "type": vysetv_type,
            "isTv": is_tv,
            "title": title_val,
            "originalTitle": orig_title_val,
            "year": query.year,
            "titles": titles_val,
            "isAnime": query.is_anime,
            "season": query.season,
            "episode": query.episode,
            "stremioId": query.stremio_id,
        })
        .to_string();

        let scraper_id_json = serde_json::to_string(&plugin_id).unwrap_or_else(|_| "\"plugin\"".to_string());

        let setup_res = ctx.with(|ctx| -> Result<(), ApiError> {
            let http_clone = http.clone();
            let rt_handle = handle.clone();
            let log_sink = logs.clone();

            let console_fn = Function::new(ctx.clone(), move |level: String, msg: String| {
                if let Ok(mut guard) = log_sink.lock() {
                    if guard.len() < 80 {
                        guard.push(format!("[{level}] {msg}"));
                    }
                }
            })
            .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;
            ctx.globals()
                .set("__consoleLog", console_fn)
                .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;

            let fetch_fn = Function::new(
                ctx.clone(),
                move |method: String, url: String, headers_json: String, body: String, timeout_ms: i64| -> String {
                    let headers: HashMap<String, String> =
                        serde_json::from_str(&headers_json).unwrap_or_default();
                    let body_opt = if body.is_empty() { None } else { Some(body) };
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return serde_json::json!({ "status": 0, "url": url, "headers": {}, "text": "", "error": "timeout" }).to_string();
                    }
                    let req_cap = if timeout_ms > 0 {
                        Duration::from_millis((timeout_ms as u64).min(20_000))
                    } else {
                        Duration::from_secs(10)
                    };
                    let req_timeout = remaining.min(req_cap);
                    let fetch_result = if allow_local_for_test {
                        rt_handle.block_on(http_clone.plugin_fetch_with_validators(
                            &method,
                            &url,
                            &headers,
                            body_opt,
                            req_timeout,
                            |u| Url::parse(u).map_err(|_| ApiError::bad_request("invalid_url", "Invalid URL")),
                            |u| Url::parse(u).map_err(|_| ApiError::bad_request("invalid_url", "Invalid URL")),
                        ))
                    } else {
                        rt_handle.block_on(http_clone.plugin_fetch(
                            &method,
                            &url,
                            &headers,
                            body_opt,
                            req_timeout,
                        ))
                    };

                    match fetch_result {
                        Ok((status, text, resp_headers)) => {
                            let lower_hdrs: HashMap<String, String> = resp_headers
                                .into_iter()
                                .map(|(k, v)| (k.to_ascii_lowercase(), v))
                                .collect();
                            serde_json::json!({
                                "status": status,
                                "url": url,
                                "headers": lower_hdrs,
                                "body": text,
                                "text": text
                            })
                            .to_string()
                        }
                        Err(err) => serde_json::json!({
                            "status": 0,
                            "url": url,
                            "headers": {},
                            "body": "",
                            "text": "",
                            "error": err.message
                        })
                        .to_string(),
                    }
                },
            )
            .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;

            ctx.globals()
                .set("__httpFetch", fetch_fn)
                .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;

            let webcrypto_fn = Function::new(ctx.clone(), |req_json: String| -> String {
                crate::web_crypto::execute_subtle_json(&req_json)
            })
            .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;
            ctx.globals()
                .set("__webCrypto", webcrypto_fn)
                .map_err(|err| ApiError::internal("quickjs_bind_failed", format!("{err}")))?;

            let shim = format!(
                r#"
                var module = {{ exports: {{}} }};
                var exports = module.exports;
                var SCRAPER_ID = {scraper_id_json};
                var SCRAPER_SETTINGS = {{}};
                var __QUERY__ = {query_json};
                var __PLUGIN_DONE__ = false;
                var __PLUGIN_RESULT__ = "[]";
                var __PLUGIN_ERROR__ = "";
                var console = {{
                    log: function() {{ __consoleLog("log", Array.prototype.slice.call(arguments).map(String).join(" ")); }},
                    warn: function() {{ __consoleLog("warn", Array.prototype.slice.call(arguments).map(String).join(" ")); }},
                    error: function() {{ __consoleLog("error", Array.prototype.slice.call(arguments).map(String).join(" ")); }},
                    info: function() {{ __consoleLog("info", Array.prototype.slice.call(arguments).map(String).join(" ")); }}
                }};
                (function() {{
                    var _tid = 0;
                    globalThis.setTimeout = function(fn, ms) {{
                        var id = ++_tid;
                        Promise.resolve().then(function() {{ if (typeof fn === "function") fn(); }});
                        return id;
                    }};
                    globalThis.clearTimeout = function() {{}};
                }})();
                function URLSearchParams(init) {{
                    this._pairs = [];
                    var self = this;
                    if (typeof init === "string") {{
                        init.replace(/^\?/, "").split("&").forEach(function(p) {{
                            if (!p) return;
                            var idx = p.indexOf("=");
                            if (idx < 0) self._pairs.push([decodeURIComponent(p), ""]);
                            else self._pairs.push([decodeURIComponent(p.slice(0, idx)), decodeURIComponent(p.slice(idx + 1))]);
                        }});
                    }} else if (init && typeof init === "object") {{
                        Object.keys(init).forEach(function(k) {{ self._pairs.push([k, String(init[k])]); }});
                    }}
                }}
                URLSearchParams.prototype.get = function(k) {{
                    for (var i = 0; i < this._pairs.length; i++) if (this._pairs[i][0] === k) return this._pairs[i][1];
                    return null;
                }};
                URLSearchParams.prototype.append = function(k, v) {{ this._pairs.push([String(k), String(v)]); }};
                URLSearchParams.prototype.toString = function() {{
                    return this._pairs.map(function(p) {{ return encodeURIComponent(p[0]) + "=" + encodeURIComponent(p[1]); }}).join("&");
                }};
                function URL(input, base) {{
                    var full = String(input || "");
                    if (base && !/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(full)) {{
                        var b = String(base);
                        if (full.charAt(0) === "/") {{
                            var m = /^([a-zA-Z]+:\/\/[^\/?#]+)/.exec(b);
                            full = (m ? m[1] : b) + full;
                        }} else {{
                            full = b.replace(/[^\/]*$/, "") + full;
                        }}
                    }}
                    var parts = /^([a-zA-Z]+:)(\/\/([^\/?#]*))?([^?#]*)(\?[^#]*)?(#.*)?$/.exec(full) || [];
                    this.href = full;
                    this.protocol = parts[1] || "";
                    this.host = parts[3] || "";
                    this.origin = this.protocol && this.host ? this.protocol + "//" + this.host : "";
                    this.pathname = parts[4] || "/";
                    this.search = parts[5] || "";
                    this.hash = parts[6] || "";
                    this.searchParams = new URLSearchParams(this.search);
                }}
                URL.prototype.toString = function() {{ return this.href; }};
                function btoa(input) {{
                    var chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
                    var str = String(input);
                    var output = "";
                    for (var block = 0, charCode, i = 0, map = chars;
                         str.charAt(i | 0) || (map = "=", i % 1);
                         output += map.charAt(63 & block >> 8 - i % 1 * 8)) {{
                        charCode = str.charCodeAt(i += 3/4);
                        if (charCode > 0xFF) throw new Error("btoa failed: non-Latin1 character");
                        block = block << 8 | charCode;
                    }}
                    return output;
                }}
                function atob(input) {{
                    var chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";
                    var str = String(input).replace(/=+$/, "");
                    var output = "";
                    for (var bc = 0, bs = 0, buffer, i = 0; (buffer = str.charAt(i++)); ~buffer && (bs = bc % 4 ? bs * 64 + buffer : buffer, bc++ % 4) ? output += String.fromCharCode(255 & bs >> (-2 * bc & 6)) : 0) {{
                        buffer = chars.indexOf(buffer);
                    }}
                    return output;
                }}
                function httpGet(url, headers) {{
                    var raw = __httpFetch("GET", String(url), JSON.stringify(headers || {{}}), "", 10000);
                    return JSON.parse(raw);
                }}
                function http(url, opts) {{
                    opts = opts || {{}};
                    var method = opts.method || "GET";
                    var headers = Object.assign({{}}, opts.headers || {{}});
                    var body = "";
                    if (opts.body !== undefined && opts.body !== null) {{
                        if (typeof opts.body === "object") {{
                            body = JSON.stringify(opts.body);
                            if (!headers["Content-Type"] && !headers["content-type"]) headers["Content-Type"] = "application/json";
                        }} else {{
                            body = String(opts.body);
                        }}
                    }}
                    var timeoutMs = Number(opts.timeout || 10000);
                    return Promise.resolve().then(function() {{
                        var raw = __httpFetch(method, String(url), JSON.stringify(headers), body, timeoutMs);
                        return JSON.parse(raw);
                    }});
                }}
                function fetchSync(url, opts) {{
                    opts = opts || {{}};
                    var method = opts.method || "GET";
                    var headers = opts.headers || {{}};
                    var body = opts.body ? (typeof opts.body === "object" ? JSON.stringify(opts.body) : String(opts.body)) : "";
                    var res = JSON.parse(__httpFetch(method, String(url), JSON.stringify(headers), body, Number(opts.timeout || 10000)));
                    if (res.error) throw new Error(res.error);
                    return {{
                        status: res.status,
                        ok: res.status >= 200 && res.status < 300,
                        url: res.url || String(url),
                        headers: res.headers || {{}},
                        text: function() {{ return Promise.resolve(res.body || ""); }},
                        json: function() {{ return Promise.resolve(JSON.parse(res.body || "null")); }},
                        textSync: function() {{ return res.body || ""; }},
                        jsonSync: function() {{ return JSON.parse(res.body || "null"); }}
                    }};
                }}
                function fetch(url, opts) {{
                    return Promise.resolve().then(function() {{ return fetchSync(url, opts); }});
                }}
                if (typeof globalThis.crypto === "undefined") {{
                    globalThis.crypto = {{}};
                }}
                if (typeof globalThis.crypto.getRandomValues !== "function") {{
                    globalThis.crypto.getRandomValues = function(arr) {{
                        var u = new Uint8Array(arr.buffer, arr.byteOffset, arr.byteLength);
                        for (var i = 0; i < u.length; i++) u[i] = Math.floor(Math.random() * 256);
                        return arr;
                    }};
                }}
                if (typeof globalThis.crypto.subtle === "undefined") {{
                    (function() {{
                        function toBytes(d) {{
                            if (d == null) return new Uint8Array(0);
                            if (d instanceof ArrayBuffer) return new Uint8Array(d);
                            if (ArrayBuffer.isView(d)) return new Uint8Array(d.buffer, d.byteOffset, d.byteLength);
                            if (Array.isArray(d)) return new Uint8Array(d);
                            throw new TypeError("crypto.subtle: expected ArrayBuffer or TypedArray");
                        }}
                        function toB64(d) {{
                            var u = toBytes(d), s = "";
                            for (var i = 0; i < u.length; i += 8192) s += String.fromCharCode.apply(null, u.subarray(i, i + 8192));
                            return btoa(s);
                        }}
                        function fromB64(s) {{
                            var b = atob(s), u = new Uint8Array(b.length);
                            for (var i = 0; i < b.length; i++) u[i] = b.charCodeAt(i);
                            return u.buffer;
                        }}
                        function b64urlToB64(s) {{
                            s = String(s).replace(/-/g, "+").replace(/_/g, "/");
                            while (s.length % 4) s += "=";
                            return s;
                        }}
                        function algName(a) {{ return String(typeof a === "string" ? a : (a && a.name) || "").toUpperCase(); }}
                        function hashName(a) {{ var h = a && a.hash; return h ? algName(h) : "SHA-256"; }}
                        function makeKey(raw, alg, extractable, usages) {{
                            return {{ type: "secret", extractable: !!extractable, usages: usages || [], algorithm: typeof alg === "string" ? {{ name: alg }} : alg, __raw: raw }};
                        }}
                        function ask(payload) {{
                            return Promise.resolve().then(function() {{
                                var res = JSON.parse(__webCrypto(JSON.stringify(payload)));
                                if (!res || res.error) throw new Error((res && res.error) || "crypto.subtle failed");
                                return fromB64(res.data || "");
                            }});
                        }}
                        function cipherOp(op, alg, k, data) {{
                            if (!k || !k.__raw) return Promise.reject(new TypeError("crypto.subtle: invalid CryptoKey"));
                            var n = algName(alg);
                            var m = {{ op: op, alg: n, key: k.__raw, data: toB64(data) }};
                            if (n === "AES-GCM") {{
                                m.iv = toB64(alg.iv);
                                m.tagLength = alg.tagLength || 128;
                                if (alg.additionalData) m.aad = toB64(alg.additionalData);
                            }} else if (n === "AES-CBC") {{
                                m.iv = toB64(alg.iv);
                            }} else if (n === "AES-CTR") {{
                                m.iv = toB64(alg.counter);
                            }}
                            return ask(m);
                        }}
                        var subtle = {{
                            importKey: function(format, keyData, alg, extractable, usages) {{
                                try {{
                                    var fmt = String(format || "").toLowerCase();
                                    if (fmt === "raw") return Promise.resolve(makeKey(toB64(keyData), alg, extractable, usages));
                                    if (fmt === "jwk" && keyData && keyData.k) return Promise.resolve(makeKey(b64urlToB64(keyData.k), alg, extractable, usages));
                                    return Promise.reject(new Error("crypto.subtle.importKey: only 'raw' and 'jwk' formats supported"));
                                }} catch (e) {{
                                    return Promise.reject(e);
                                }}
                            }},
                            exportKey: function(format, k) {{
                                if (!k || !k.__raw) return Promise.reject(new TypeError("crypto.subtle: invalid CryptoKey"));
                                var fmt = String(format || "").toLowerCase();
                                if (fmt === "raw") return Promise.resolve(fromB64(k.__raw));
                                if (fmt === "jwk") return Promise.resolve({{ kty: "oct", k: k.__raw.replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""), ext: true }});
                                return Promise.reject(new Error("crypto.subtle.exportKey: only 'raw' and 'jwk' formats supported"));
                            }},
                            digest: function(alg, data) {{
                                try {{ return ask({{ op: "digest", hash: algName(alg), data: toB64(data) }}); }}
                                catch (e) {{ return Promise.reject(e); }}
                            }},
                            encrypt: function(alg, k, data) {{
                                try {{ return cipherOp("encrypt", alg, k, data); }}
                                catch (e) {{ return Promise.reject(e); }}
                            }},
                            decrypt: function(alg, k, data) {{
                                try {{ return cipherOp("decrypt", alg, k, data); }}
                                catch (e) {{ return Promise.reject(e); }}
                            }},
                            sign: function(alg, k, data) {{
                                try {{
                                    if (!k || !k.__raw) return Promise.reject(new TypeError("crypto.subtle: invalid CryptoKey"));
                                    var h = (k.algorithm && k.algorithm.hash) ? hashName(k.algorithm) : hashName(alg);
                                    return ask({{ op: "sign", hash: h, key: k.__raw, data: toB64(data) }});
                                }} catch (e) {{ return Promise.reject(e); }}
                            }},
                            verify: function(alg, k, sig, data) {{
                                return subtle.sign(alg, k, data).then(function(mac) {{
                                    var a = new Uint8Array(mac), b = toBytes(sig), diff = a.length ^ b.length;
                                    for (var i = 0; i < a.length && i < b.length; i++) diff |= a[i] ^ b[i];
                                    return diff === 0;
                                }});
                            }},
                            deriveBits: function(alg, k, length) {{
                                try {{
                                    if (algName(alg) !== "PBKDF2") return Promise.reject(new Error("crypto.subtle.deriveBits: only PBKDF2 supported"));
                                    if (!k || !k.__raw) return Promise.reject(new TypeError("crypto.subtle: invalid CryptoKey"));
                                    return ask({{ op: "pbkdf2", hash: hashName(alg), salt: toB64(alg.salt), iterations: Number(alg.iterations || 1), key: k.__raw, length: Number(length || 256) }});
                                }} catch (e) {{ return Promise.reject(e); }}
                            }},
                            deriveKey: function(alg, k, derivedAlg, extractable, usages) {{
                                var bits = (derivedAlg && derivedAlg.length) ? Number(derivedAlg.length) : 256;
                                return subtle.deriveBits(alg, k, bits).then(function(buf) {{
                                    return makeKey(toB64(buf), derivedAlg, extractable, usages);
                                }});
                            }}
                        }};
                        globalThis.crypto.subtle = subtle;
                    }})();
                }}
                if (typeof globalThis.TextEncoder === "undefined") {{
                    globalThis.TextEncoder = function TextEncoder() {{ this.encoding = "utf-8"; }};
                    globalThis.TextEncoder.prototype.encode = function(s) {{
                        var str = unescape(encodeURIComponent(String(s == null ? "" : s)));
                        var a = new Uint8Array(str.length);
                        for (var i = 0; i < str.length; i++) a[i] = str.charCodeAt(i);
                        return a;
                    }};
                }}
                if (typeof globalThis.TextDecoder === "undefined") {{
                    globalThis.TextDecoder = function TextDecoder(label) {{ this.encoding = (label || "utf-8").toLowerCase(); }};
                    globalThis.TextDecoder.prototype.decode = function(b) {{
                        if (!b) return "";
                        var a = b instanceof ArrayBuffer ? new Uint8Array(b) : new Uint8Array(b.buffer || b, b.byteOffset || 0, b.byteLength);
                        var s = "";
                        for (var i = 0; i < a.length; i++) s += String.fromCharCode(a[i]);
                        if (this.encoding === "latin1" || this.encoding === "iso-8859-1" || this.encoding === "ascii") return s;
                        try {{ return decodeURIComponent(escape(s)); }} catch (e) {{ return s; }}
                    }};
                }}
                if (typeof globalThis.AbortController === "undefined") {{
                    function AbortSignal() {{ this.aborted = false; this.reason = undefined; }}
                    globalThis.AbortSignal = AbortSignal;
                    globalThis.AbortController = function AbortController() {{ this.signal = new AbortSignal(); this.abort = function(r) {{ this.signal.aborted = true; this.signal.reason = r; }}; }};
                }}
                // Lightweight CommonJS shims for scraper-list plugins (cheerio + axios backed by parseHtml/http).
                function __makeCheerio(html) {{
                    var root = parseHtml(html);
                    function wrap(nodes) {{
                        nodes = (nodes || []).filter(Boolean);
                        var api = {{
                            length: nodes.length,
                            get: function(i) {{ return i === undefined ? nodes : nodes[i]; }},
                            eq: function(i) {{ return wrap(nodes[i] ? [nodes[i]] : []); }},
                            first: function() {{ return wrap(nodes.length ? [nodes[0]] : []); }},
                            last: function() {{ return wrap(nodes.length ? [nodes[nodes.length - 1]] : []); }},
                            text: function() {{ return nodes.map(function(n) {{ return n.text(); }}).join(" ").trim(); }},
                            html: function() {{ return nodes[0] ? nodes[0].html() : ""; }},
                            attr: function(name) {{ return nodes[0] ? (nodes[0].attr(name) || undefined) : undefined; }},
                            find: function(sel) {{
                                var found = [];
                                nodes.forEach(function(n) {{ found = found.concat(n.select(sel)); }});
                                return wrap(found);
                            }},
                            children: function(sel) {{
                                var found = [];
                                nodes.forEach(function(n) {{ found = found.concat(n.children || []); }});
                                return sel ? wrap(found).find(sel) : wrap(found);
                            }},
                            each: function(fn) {{
                                nodes.forEach(function(n, idx) {{ fn.call(n, idx, n); }});
                                return api;
                            }},
                            map: function(fn) {{
                                return nodes.map(function(n, idx) {{ return fn.call(n, idx, n); }});
                            }},
                            toArray: function() {{ return nodes.slice(); }}
                        }};
                        return api;
                    }}
                    function $(sel) {{
                        if (typeof sel === "string") return wrap(root.select(sel));
                        if (sel && typeof sel.select === "function") return wrap([sel]);
                        if (Array.isArray(sel)) return wrap(sel);
                        return wrap([]);
                    }}
                    $.html = function() {{ return root.html(); }};
                    $.root = function() {{ return wrap([root]); }};
                    return $;
                }}
                function __makeAxios(defaults) {{
                    defaults = defaults || {{}};
                    function request(cfg) {{
                        cfg = cfg || {{}};
                        var url = cfg.url || "";
                        if (defaults.baseURL && !/^https?:\/\//i.test(url)) {{
                            url = String(defaults.baseURL).replace(/\/+$/, "") + "/" + String(url).replace(/^\/+/, "");
                        }}
                        if (cfg.params && typeof cfg.params === "object") {{
                            var sp = new URLSearchParams(cfg.params).toString();
                            if (sp) url += (url.indexOf("?") >= 0 ? "&" : "?") + sp;
                        }}
                        var headers = Object.assign({{}}, defaults.headers || {{}}, cfg.headers || {{}});
                        return http(url, {{
                            method: (cfg.method || "GET").toUpperCase(),
                            headers: headers,
                            body: cfg.data,
                            timeout: cfg.timeout || defaults.timeout || 10000
                        }}).then(function(r) {{
                            var data = r.text;
                            var ct = (r.headers && r.headers["content-type"]) || "";
                            if (ct.indexOf("json") >= 0 || cfg.responseType === "json") {{
                                try {{ data = JSON.parse(r.text); }} catch (e) {{}}
                            }}
                            if (r.status === 0 || (r.status >= 400 && !cfg.validateStatus)) {{
                                var err = new Error(r.error || ("Request failed with status " + r.status));
                                err.response = {{ status: r.status, headers: r.headers, data: data }};
                                throw err;
                            }}
                            return {{ status: r.status, statusText: "", headers: r.headers || {{}}, data: data, config: cfg }};
                        }});
                    }}
                    var ax = function(u, cfg) {{
                        if (typeof u === "string") return request(Object.assign({{}}, cfg || {{}}, {{ url: u }}));
                        return request(u || {{}});
                    }};
                    ax.request = request;
                    ax.get = function(url, cfg) {{ return request(Object.assign({{}}, cfg || {{}}, {{ url: url, method: "GET" }})); }};
                    ax.post = function(url, data, cfg) {{ return request(Object.assign({{}}, cfg || {{}}, {{ url: url, data: data, method: "POST" }})); }};
                    ax.create = function(d) {{ return __makeAxios(Object.assign({{}}, defaults, d || {{}})); }};
                    return ax;
                }}
                var __cheerioMod = {{ load: __makeCheerio }};
                var __axiosMod = __makeAxios({{}});
                function require(mod) {{
                    var name = String(mod || "").toLowerCase();
                    if (name === "cheerio" || name === "cheerio-without-node-native" || name === "react-native-cheerio") return __cheerioMod;
                    if (name === "axios") return __axiosMod;
                    throw new Error("Module '" + mod + "' is not available in sandbox (supported: cheerio, axios).");
                }}
                "#
            );

            ctx.eval::<(), _>(shim)
                .map_err(|err| ApiError::unprocessable("plugin_shim_error", format!("{err}")))?;

            // Preload authentic VyseTV helpers (`parseHtml`, `unescapeHtml`, `searchBest`, `bestMatch`, `titleScore`, etc.).
            ctx.eval::<(), _>(VYSETV_HELPERS_JS)
                .map_err(|err| ApiError::unprocessable("plugin_helpers_error", format!("{err}")))?;

            ctx.eval::<(), _>(script_src).map_err(|err| {
                if cancel_flag.load(Ordering::Relaxed) {
                    ApiError::timeout("plugin_timeout", "Plugin execution timed out.")
                } else {
                    ApiError::unprocessable("plugin_eval_error", format!("{err}"))
                }
            })?;

            // Call fn directly (avoids QuickJS gc_decref_child crash on interrupted Promise.resolve().then loops).
            let invoke = r#"
                (function() {
                    var fn = null;
                    if (typeof getStreams === "function") fn = getStreams;
                    else if (module.exports && typeof module.exports.getStreams === "function") fn = module.exports.getStreams;
                    else if (module.exports && typeof module.exports.scrape === "function") fn = module.exports.scrape;
                    else if (typeof module.exports === "function") fn = module.exports;
                    if (!fn) {
                        __PLUGIN_DONE__ = true;
                        __PLUGIN_RESULT__ = "[]";
                        return;
                    }
                    try {
                        var out;
                        if (fn.length >= 2) {
                            if (__QUERY__.isTv) {
                                out = fn(__QUERY__.tmdbId || __QUERY__.imdbId, "tv", __QUERY__.season, __QUERY__.episode);
                            } else {
                                out = fn(__QUERY__.tmdbId || __QUERY__.imdbId, "movie");
                            }
                        } else {
                            out = fn(__QUERY__);
                        }
                        if (out && typeof out.then === "function") {
                            out.then(function(val) {
                                __PLUGIN_RESULT__ = JSON.stringify(val == null ? [] : (Array.isArray(val) ? val : [val]));
                                __PLUGIN_DONE__ = true;
                            }).catch(function(err) {
                                var msg = err ? String(err.message || err) : "Plugin promise rejected";
                                var stk = (err && err.stack) ? ("\n" + String(err.stack)) : "";
                                __PLUGIN_ERROR__ = msg + stk;
                                __PLUGIN_DONE__ = true;
                            });
                        } else {
                            __PLUGIN_RESULT__ = JSON.stringify(out == null ? [] : (Array.isArray(out) ? out : [out]));
                            __PLUGIN_DONE__ = true;
                        }
                    } catch (err) {
                        var msg = err ? String(err.message || err) : "Plugin threw exception";
                        var stk = (err && err.stack) ? ("\n" + String(err.stack)) : "";
                        __PLUGIN_ERROR__ = msg + stk;
                        __PLUGIN_DONE__ = true;
                    }
                })();
            "#;

            ctx.eval::<(), _>(invoke).map_err(|err| {
                if cancel_flag.load(Ordering::Relaxed) {
                    ApiError::timeout("plugin_timeout", "Plugin execution timed out.")
                } else {
                    ApiError::unprocessable("plugin_runtime_error", format!("{err}"))
                }
            })?;
            Ok(())
        });

        if let Err(err) = setup_res {
            rt.set_interrupt_handler(None);
            drop(ctx);
            drop(rt);
            return Err(err);
        }

        let drain_result = (|| -> Result<(), ApiError> {
            while rt.is_job_pending() {
                if cancel_flag.load(Ordering::Relaxed) || Instant::now() >= deadline {
                    return Err(ApiError::timeout(
                        "plugin_timeout",
                        "Async plugin execution timed out.",
                    ));
                }
                match rt.execute_pending_job() {
                    Ok(true) => continue,
                    Ok(false) => break,
                    Err(err) => {
                        return Err(ApiError::unprocessable(
                            "plugin_async_error",
                            format!("Async plugin job error: {err}"),
                        ));
                    }
                }
            }
            Ok(())
        })();

        if let Err(err) = drain_result {
            rt.set_interrupt_handler(None);
            drop(ctx);
            drop(rt);
            return Err(err);
        }

        let outcome = ctx.with(|ctx| -> Result<String, ApiError> {
            let err_str: String = ctx.globals().get("__PLUGIN_ERROR__").unwrap_or_default();
            if !err_str.is_empty() {
                return Err(ApiError::unprocessable("plugin_runtime_error", err_str));
            }
            let raw: String = ctx
                .globals()
                .get("__PLUGIN_RESULT__")
                .unwrap_or_else(|_| "[]".to_string());
            Ok(raw)
        });
        rt.set_interrupt_handler(None);
        drop(ctx);
        drop(rt);
        outcome
    })
    .await
    .map_err(|err| (ApiError::internal("plugin_join_failed", format!("{err}")), Vec::new()))?;

    timer_task.abort();
    let collected_logs = logs_out.lock().map(|g| g.clone()).unwrap_or_default();
    match res {
        Ok(raw_json) => Ok(PluginExecutionOutput {
            raw_json,
            logs: collected_logs,
        }),
        Err(err) => Err((err, collected_logs)),
    }
}
