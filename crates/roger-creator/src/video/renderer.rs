use crate::video::storyboard::{SceneLayout, Storyboard};
use crate::video::voice::{synthesize_voice, VoiceTrack};
use crate::video::{RenderOptions, RenderedVideo};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const INFOGRAPHIC_HTML: &str = include_str!("assets/infographic.html");
pub const CAPTURE_MJS: &str = include_str!("assets/capture.mjs");
pub const CAPTURE_SITES_MJS: &str = include_str!("assets/capture_sites.mjs");

const RENDER_TIMEOUT_SECS: u64 = 180;
const SITE_CAPTURE_TIMEOUT_SECS: u64 = 60;
const MAX_CAPTURE_SITES: usize = 16;

#[derive(Serialize)]
struct SitesManifest {
    urls: Vec<String>,
}

#[derive(Deserialize)]
struct SiteCaptureResults {
    #[serde(default)]
    results: Vec<SiteCaptureResult>,
}

#[derive(Deserialize)]
struct SiteCaptureResult {
    url: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    ok: bool,
}

fn is_unsafe_ipv4(v4: Ipv4Addr) -> bool {
    let oct = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || oct[0] == 0
        || (oct[0] == 100 && (oct[1] & 0xC0) == 64)
}

fn is_unsafe_ipv6(v6: Ipv6Addr) -> bool {
    let seg = v6.segments();
    if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
        return true;
    }
    if (seg[0] & 0xfe00) == 0xfc00 || (seg[0] & 0xffc0) == 0xfe80 {
        return true;
    }
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_unsafe_ipv4(v4);
    }
    false
}

pub(crate) fn is_safe_public_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let lower_prefix = trimmed.get(..8).unwrap_or(trimmed).to_ascii_lowercase();
    let rest = if lower_prefix.starts_with("https://") {
        &trimmed[8..]
    } else if lower_prefix.starts_with("http://") {
        &trimmed[7..]
    } else {
        return false;
    };

    let authority_end = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return false;
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if host_port.is_empty() {
        return false;
    }

    let raw_host = if let Some(after_bracket) = host_port.strip_prefix('[') {
        let Some((ipv6_str, tail)) = after_bracket.split_once(']') else {
            return false;
        };
        if !tail.is_empty() {
            let Some(port_str) = tail.strip_prefix(':') else {
                return false;
            };
            if port_str.is_empty() || !port_str.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
        }
        if ipv6_str.is_empty() {
            return false;
        }
        let Ok(v6) = ipv6_str.parse::<Ipv6Addr>() else {
            return false;
        };
        return !is_unsafe_ipv6(v6);
    } else if let Some((h, port_str)) = host_port.rsplit_once(':') {
        if port_str.is_empty() || !port_str.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        h
    } else {
        host_port
    };

    let host = raw_host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty()
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".home.arpa")
    {
        return false;
    }

    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => !is_unsafe_ipv4(v4),
            IpAddr::V6(v6) => !is_unsafe_ipv6(v6),
        };
    }

    if !host.contains('.') {
        return false;
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        return false;
    }
    let all_numeric_labels = host.split('.').all(|label| {
        !label.is_empty()
            && (label.chars().all(|c| c.is_ascii_digit())
                || (label.starts_with("0x")
                    && label.len() > 2
                    && label[2..].chars().all(|c| c.is_ascii_hexdigit())))
    });
    !all_numeric_labels
}

fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut encoded = String::with_capacity(raw.len() + 16);
    encoded.push_str("file://");
    for byte in raw.bytes() {
        let safe = byte.is_ascii_alphanumeric()
            || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if safe {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push_str(&format!("{byte:02X}"));
        }
    }
    encoded
}

async fn capture_showcase_sites(
    storyboard: &mut Storyboard,
    options: &RenderOptions,
    node_bin: &Path,
    pw_arg: &str,
) -> Result<(usize, usize), String> {
    let mut seen = HashSet::new();
    let mut urls = Vec::new();
    for scene in &storyboard.scenes {
        if scene.layout != SceneLayout::SiteShowcase {
            continue;
        }
        for site in &scene.sites {
            if site.image_path.is_some() {
                continue;
            }
            let url = site.url.trim();
            if is_safe_public_http_url(url) && seen.insert(url.to_string()) {
                urls.push(url.to_string());
                if urls.len() >= MAX_CAPTURE_SITES {
                    break;
                }
            }
        }
        if urls.len() >= MAX_CAPTURE_SITES {
            break;
        }
    }

    if !urls.is_empty() {
        let script_path = options.work_dir.join("capture_sites.mjs");
        let manifest_path = options.work_dir.join("sites_manifest.json");
        let sites_dir = options.work_dir.join("sites");
        let results_path = sites_dir.join("results.json");

        if let Err(e) = tokio::fs::create_dir_all(&sites_dir).await {
            eprintln!("site capture skipped (mkdir failed): {e}");
        } else if let Err(e) = tokio::fs::write(&script_path, CAPTURE_SITES_MJS).await {
            eprintln!("site capture skipped (write script failed): {e}");
        } else if let Ok(manifest_json) = serde_json::to_string(&SitesManifest { urls }) {
            if let Err(e) = tokio::fs::write(&manifest_path, manifest_json).await {
                eprintln!("site capture skipped (write manifest failed): {e}");
            } else {
                let mut cmd = Command::new(node_bin);
                cmd.env("PATH", augmented_path())
                    .arg(&script_path)
                    .arg(&manifest_path)
                    .arg(&sites_dir)
                    .arg(pw_arg);

                match run_command_with_cancel(
                    &mut cmd,
                    &options.cancel,
                    Duration::from_secs(SITE_CAPTURE_TIMEOUT_SECS),
                    "site capture",
                )
                .await
                {
                    Ok(output) if output.status.success() => {
                        match tokio::fs::read_to_string(&results_path).await {
                            Ok(raw) => match serde_json::from_str::<SiteCaptureResults>(&raw) {
                                Ok(parsed) => {
                                    let mut url_to_file: HashMap<String, String> = HashMap::new();
                                    for item in parsed.results {
                                        if !item.ok {
                                            continue;
                                        }
                                        let Some(p) = item.path else {
                                            continue;
                                        };
                                        let candidate = PathBuf::from(&p);
                                        if candidate.is_file() {
                                            let canonical = std::fs::canonicalize(&candidate)
                                                .unwrap_or(candidate);
                                            url_to_file.insert(
                                                item.url.trim().to_string(),
                                                path_to_file_url(&canonical),
                                            );
                                        }
                                    }
                                    for scene in &mut storyboard.scenes {
                                        if scene.layout != SceneLayout::SiteShowcase {
                                            continue;
                                        }
                                        for site in &mut scene.sites {
                                            if site.image_path.is_none() {
                                                if let Some(file_url) =
                                                    url_to_file.get(site.url.trim())
                                                {
                                                    site.image_path = Some(file_url.clone());
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    eprintln!("site capture skipped (bad results.json): {e}");
                                }
                            },
                            Err(e) => {
                                eprintln!("site capture skipped (missing results.json): {e}");
                            }
                        }
                    }
                    Ok(output) => {
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        eprintln!(
                            "site capture skipped (exit {}): {}",
                            output.status,
                            stderr.trim()
                        );
                    }
                    Err(e) if e.to_lowercase().contains("cancel") => {
                        return Err(e);
                    }
                    Err(e) => {
                        eprintln!("site capture skipped: {e}");
                    }
                }
            }
        }
    }

    let mut captured_sites = 0usize;
    let mut fallback_sites = 0usize;
    for scene in &storyboard.scenes {
        if scene.layout != SceneLayout::SiteShowcase {
            continue;
        }
        for site in &scene.sites {
            if site.image_path.is_some() {
                captured_sites += 1;
            } else {
                fallback_sites += 1;
            }
        }
    }
    Ok((captured_sites, fallback_sites))
}

#[derive(Serialize)]
struct CapturePayload<'a> {
    storyboard: &'a Storyboard,
    timing: &'a VoiceTrack,
    width: u32,
    height: u32,
}

pub(crate) fn augmented_path() -> String {
    let mut parts: Vec<String> = vec![
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".to_string(),
    ];
    if let Some(home) = dirs::home_dir() {
        parts.push(home.join(".local/share/vite-plus/bin").to_string_lossy().to_string());
        parts.push(home.join(".cargo/bin").to_string_lossy().to_string());
    }
    if let Ok(existing) = std::env::var("PATH") {
        for p in existing.split(':').filter(|s| !s.is_empty()) {
            if !parts.iter().any(|x| x == p) {
                parts.push(p.to_string());
            }
        }
    }
    parts.join(":")
}

pub(crate) fn find_executable(name: &str) -> Option<PathBuf> {
    for dir in augmented_path().split(':') {
        let candidate = Path::new(dir).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn dir_has_playwright(dir: &Path) -> bool {
    dir.join("playwright").is_dir() || dir.join("playwright-core").is_dir()
}

pub(crate) fn resolve_playwright_node_modules(playwright_bin: Option<&Path>) -> Option<PathBuf> {
    if let Some(raw) = playwright_bin {
        let resolved = std::fs::canonicalize(raw).unwrap_or_else(|_| raw.to_path_buf());
        if dir_has_playwright(&resolved) {
            return Some(resolved);
        }
        if resolved.file_name().and_then(|s| s.to_str()) == Some("playwright")
            || resolved.file_name().and_then(|s| s.to_str()) == Some("playwright-core")
        {
            if let Some(parent) = resolved.parent() {
                if parent.file_name().and_then(|s| s.to_str()) == Some(".bin") {
                    if let Some(nm) = parent.parent() {
                        return Some(nm.to_path_buf());
                    }
                }
            }
        }
        for anc in raw.ancestors().take(4) {
            if anc.file_name().and_then(|s| s.to_str()) == Some("node_modules")
                && dir_has_playwright(anc)
            {
                return Some(anc.to_path_buf());
            }
            let nm = anc.join("node_modules");
            if dir_has_playwright(&nm) {
                return Some(nm);
            }
        }
    }
    None
}

pub(crate) async fn run_command_with_cancel(
    cmd: &mut Command,
    cancel: &AtomicBool,
    timeout: Duration,
    label: &str,
) -> Result<std::process::Output, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }

    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn {label}: {e}"))?;

    let deadline = Instant::now() + timeout;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    let wait_fut = child.wait_with_output();
    tokio::pin!(wait_fut);

    loop {
        tokio::select! {
            res = &mut wait_fut => {
                return res.map_err(|e| format!("{label} process error: {e}"));
            }
            _ = tick.tick() => {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Render cancelled".to_string());
                }
                if Instant::now() >= deadline {
                    return Err(format!("{label} timed out after {}s", timeout.as_secs()));
                }
            }
        }
    }
}

fn partial_output_path(output_path: &Path) -> PathBuf {
    let file_name = output_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("video.mp4");
    output_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".{file_name}.partial.mp4"))
}

pub async fn render_explainer_video(
    storyboard: &Storyboard,
    options: &RenderOptions,
) -> Result<RenderedVideo, String> {
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }

    let mut clean_sb = storyboard.clone();
    clean_sb.sanitize();
    clean_sb.validate()?;

    tokio::fs::create_dir_all(&options.work_dir)
        .await
        .map_err(|e| format!("Failed to create work_dir: {e}"))?;
    if let Some(parent) = options.output_path.parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| format!("Failed to create output directory: {e}"))?;
    }

    let timing = synthesize_voice(&clean_sb, options).await?;
    if options.cancel.load(Ordering::Relaxed) {
        return Err("Render cancelled".to_string());
    }

    let node_bin = find_executable("node")
        .ok_or_else(|| "node executable not found on PATH".to_string())?;
    let ffmpeg_bin = find_executable("ffmpeg");

    let html_path = options.work_dir.join("infographic.html");
    let capture_path = options.work_dir.join("capture.mjs");
    let payload_path = options.work_dir.join("payload.json");
    let partial_mp4 = partial_output_path(&options.output_path);

    let _ = tokio::fs::remove_file(&partial_mp4).await;

    let pw_arg = resolve_playwright_node_modules(options.playwright_bin.as_deref())
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let (captured_sites, fallback_sites) =
        capture_showcase_sites(&mut clean_sb, options, &node_bin, &pw_arg).await?;

    tokio::fs::write(&html_path, INFOGRAPHIC_HTML)
        .await
        .map_err(|e| format!("Failed writing infographic.html: {e}"))?;
    tokio::fs::write(&capture_path, CAPTURE_MJS)
        .await
        .map_err(|e| format!("Failed writing capture.mjs: {e}"))?;

    let payload = CapturePayload {
        storyboard: &clean_sb,
        timing: &timing,
        width: options.width,
        height: options.height,
    };
    let payload_json = serde_json::to_string(&payload)
        .map_err(|e| format!("Failed serializing capture payload: {e}"))?;
    tokio::fs::write(&payload_path, payload_json)
        .await
        .map_err(|e| format!("Failed writing payload.json: {e}"))?;

    let audio_arg = timing
        .audio_path
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut cmd = Command::new(&node_bin);
    cmd.env("PATH", augmented_path())
        .arg(&capture_path)
        .arg(&payload_path)
        .arg(&html_path)
        .arg(&partial_mp4)
        .arg(&audio_arg)
        .arg(options.fps.to_string())
        .arg(options.width.to_string())
        .arg(options.height.to_string())
        .arg(&pw_arg);

    if let Some(ffmpeg) = ffmpeg_bin {
        cmd.env("FFMPEG_BIN", ffmpeg);
    }

    let output = match run_command_with_cancel(
        &mut cmd,
        &options.cancel,
        Duration::from_secs(RENDER_TIMEOUT_SECS),
        "video capture",
    )
    .await
    {
        Ok(o) => o,
        Err(e) => {
            let _ = tokio::fs::remove_file(&partial_mp4).await;
            return Err(e);
        }
    };

    if !output.status.success() {
        let _ = tokio::fs::remove_file(&partial_mp4).await;
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            return Err(format!("video capture exited with {}", output.status));
        }
        return Err(format!("video capture failed: {detail}"));
    }

    if !partial_mp4.is_file() {
        return Err("video capture completed without producing output MP4".to_string());
    }

    tokio::fs::rename(&partial_mp4, &options.output_path)
        .await
        .map_err(|e| format!("Failed renaming output MP4: {e}"))?;

    Ok(RenderedVideo {
        output_path: options.output_path.clone(),
        duration_sec: timing.duration_sec,
        voice_source: timing.voice_source,
        voice_fallback_reason: timing.voice_fallback_reason,
        width: options.width,
        height: options.height,
        fps: options.fps,
        captured_sites,
        fallback_sites,
    })
}
