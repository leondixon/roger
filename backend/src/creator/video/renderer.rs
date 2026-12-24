use crate::creator::video::storyboard::Storyboard;
use crate::creator::video::voice::{synthesize_voice, VoiceTrack};
use crate::creator::video::{RenderOptions, RenderedVideo};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::process::Command;

pub const INFOGRAPHIC_HTML: &str = include_str!("assets/infographic.html");
pub const CAPTURE_MJS: &str = include_str!("assets/capture.mjs");

const RENDER_TIMEOUT_SECS: u64 = 180;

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
    let pw_arg = resolve_playwright_node_modules(options.playwright_bin.as_deref())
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
        width: options.width,
        height: options.height,
        fps: options.fps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::creator::video::storyboard::{InfographicScene, SceneLayout};
    use std::sync::Arc;

    #[test]
    fn embedded_assets_are_present_and_complete() {
        assert!(!INFOGRAPHIC_HTML.trim().is_empty());
        assert!(INFOGRAPHIC_HTML.contains("__initExplainer"));
        assert!(INFOGRAPHIC_HTML.contains("__seek"));
        assert!(INFOGRAPHIC_HTML.contains("hero_overview"));
        assert!(INFOGRAPHIC_HTML.contains("architecture_flow"));
        assert!(INFOGRAPHIC_HTML.contains("before_after"));
        assert!(INFOGRAPHIC_HTML.contains("key_changes"));
        assert!(INFOGRAPHIC_HTML.contains("parallel_slices"));
        assert!(INFOGRAPHIC_HTML.contains("open_decisions"));
        assert!(INFOGRAPHIC_HTML.contains("verification_summary"));
        assert!(!CAPTURE_MJS.trim().is_empty());
        assert!(CAPTURE_MJS.contains("image2pipe"));
        assert!(CAPTURE_MJS.contains("h264_videotoolbox"));
        assert!(CAPTURE_MJS.contains("libx264"));
    }

    #[test]
    fn resolves_playwright_bin_to_node_modules() {
        let fake_bin = Path::new("/tmp/project/node_modules/.bin/playwright");
        let resolved = resolve_playwright_node_modules(Some(fake_bin));
        assert_eq!(resolved, Some(PathBuf::from("/tmp/project/node_modules")));
    }

    #[tokio::test]
    async fn render_aborts_immediately_when_cancelled() {
        let sb = Storyboard {
            title: "Cancelled".to_string(),
            subtitle: String::new(),
            accent: "#6366f1".to_string(),
            scenes: vec![InfographicScene {
                id: "s1".to_string(),
                layout: SceneLayout::HeroOverview,
                kicker: String::new(),
                headline: "Title".to_string(),
                summary: String::new(),
                narration: "Hello world.".to_string(),
                bullets: vec![],
                nodes: vec![],
                edges: vec![],
                left: None,
                right: None,
                cards: vec![],
                lanes: vec![],
                decisions: vec![],
                checks: vec![],
            }],
        };
        let cancel = Arc::new(AtomicBool::new(true));
        let mut opts = RenderOptions::new(
            PathBuf::from("/tmp/roger_cancel_test.mp4"),
            PathBuf::from("/tmp/roger_cancel_test_work"),
        );
        opts.cancel = cancel;
        let err = render_explainer_video(&sb, &opts).await.unwrap_err();
        assert!(err.to_lowercase().contains("cancel"));
    }
}
