mod gui;
mod hot_loader;

use anyhow::{anyhow, Context, Result};
use clap::{Parser, Subcommand};
use hot_loader::HotViewEngine;
use roger_core::{
    AccentName, CanvasMode, Color, FocusState, PaintCommand, Size, ThemeMode, UiAction, ViewMode,
};
use roger_gpu::OffscreenRenderer;
use roger_state::{AppState, BackendClient, ConnectionStatus, DEFAULT_BACKEND_URL};
use roger_test::TestHarness;
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser, Debug)]
#[command(name = "roger-app", about = "Native Rust GPU UI for Roger")]
struct Cli {
    #[arg(long)]
    demo: bool,

    #[arg(long)]
    live: bool,

    #[arg(long)]
    backend_url: Option<String>,

    #[arg(long)]
    token: Option<String>,

    #[arg(long)]
    tokens_path: Option<PathBuf>,

    #[arg(long)]
    dylib_path: Option<PathBuf>,

    #[arg(long)]
    hot_dylib: bool,

    #[arg(long)]
    static_views: bool,

    #[arg(long)]
    dark: bool,

    #[arg(long)]
    light: bool,

    #[arg(long)]
    accent: Option<String>,

    #[arg(long)]
    quick_entry: bool,

    #[arg(long)]
    orbit: bool,

    #[arg(long)]
    bench: bool,

    #[arg(long)]
    size: Option<String>,

    #[arg(long, default_value_t = 2.0)]
    scale: f32,

    #[arg(long, default_value_t = 1.4)]
    time_sec: f32,

    #[arg(long)]
    fps: Option<f32>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    Test {
        #[command(subcommand)]
        action: TestCommand,
    },
}

#[derive(Subcommand, Debug)]
enum TestCommand {
    Tree,
    Shot {
        out: PathBuf,
    },
    Script {
        steps_json: PathBuf,
    },
}

fn parse_size(raw: Option<&str>, mode: ViewMode) -> Result<Size> {
    if let Some(s) = raw {
        let (w, h) = s
            .split_once('x')
            .or_else(|| s.split_once('X'))
            .ok_or_else(|| anyhow!("invalid --size '{s}', expected WIDTHxHEIGHT"))?;
        let width: f32 = w.trim().parse().context("invalid width in --size")?;
        let height: f32 = h.trim().parse().context("invalid height in --size")?;
        return Ok(Size::new(width.max(320.0), height.max(120.0)));
    }
    Ok(match mode {
        ViewMode::Main => Size::new(1280.0, 820.0),
        ViewMode::QuickEntry => Size::new(600.0, 172.0),
    })
}

fn default_tokens_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tokens/default.toml")
}

fn build_initial_state(cli: &Cli) -> Result<(AppState, Option<BackendClient>)> {
    let backend_url = cli
        .backend_url
        .clone()
        .or_else(|| {
            std::env::var("ROGER_PORT")
                .ok()
                .map(|p| format!("http://127.0.0.1:{p}"))
        })
        .unwrap_or_else(|| DEFAULT_BACKEND_URL.to_string());
    let auth_token = cli
        .token
        .clone()
        .or_else(|| std::env::var("ROGER_AUTH_TOKEN").ok());

    let use_live = cli.live && !cli.demo;
    let mut state = if use_live {
        let client = BackendClient::new(backend_url.clone(), auth_token.clone());
        let rt = tokio::runtime::Runtime::new()?;
        let mut live_state = AppState {
            backend_url: backend_url.clone(),
            ..Default::default()
        };
        match rt.block_on(client.fetch_orchestrator()) {
            Ok(snapshot) => {
                live_state.apply_snapshot(snapshot);
                live_state.connection = ConnectionStatus::Connected;
            }
            Err(err) => {
                live_state.connection = ConnectionStatus::Offline(err.to_string());
            }
        }
        live_state
    } else {
        AppState::demo()
    };

    if cli.light {
        state.theme = ThemeMode::Light;
    } else if cli.dark {
        state.theme = ThemeMode::Dark;
    }
    if let Some(accent_raw) = &cli.accent {
        state.accent = AccentName::parse(accent_raw).ok_or_else(|| {
            anyhow!("unknown accent '{accent_raw}', expected Indigo|Blue|Graphite|Amber")
        })?;
    }
    if cli.quick_entry {
        state.view_mode = ViewMode::QuickEntry;
    }
    if cli.orbit {
        state.canvas_mode = CanvasMode::Orbit25;
    }

    let live_client = if use_live {
        Some(BackendClient::new(backend_url, auth_token))
    } else {
        None
    };

    Ok((state, live_client))
}

fn percentile_ms(samples: &mut [f64], p: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let idx = ((samples.len() - 1) as f64 * p).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn run_benchmark(mut state: AppState, tokens: TokenStore, views: HotViewEngine, viewport: Size, scale: f32) -> Result<()> {
    let fonts = FontEngine::new();
    let mut gpu = OffscreenRenderer::new()?;
    let mut focus = FocusState::default();
    let resolved = tokens.resolve(state.theme, state.accent);

    state.canvas_mode = CanvasMode::Cards;
    let cold_start = Instant::now();
    let cold_frame = views.render_hot(
        &state,
        &resolved,
        viewport,
        ViewMode::Main,
        0.0,
        &focus,
        &fonts,
    )?;
    let cold_quads = gpu.render_gpu_only(
        &cold_frame.paint_list,
        &fonts,
        viewport,
        scale,
        resolved.bg_sidebar,
    )?;
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;

    let hover_targets = [
        Some("deck-tab-0".to_string()),
        Some("deck-tab-1".to_string()),
        Some("deck-tab-3".to_string()),
        Some("autonomous-toggle".to_string()),
        None,
    ];
    let mut cards_interactive = Vec::with_capacity(120);
    for i in 0..120usize {
        if i % 15 == 0 {
            state.apply_action(UiAction::SelectDeckIndex((i / 15) % 4));
        }
        focus.hovered_test_id = hover_targets[i % hover_targets.len()].clone();
        let t0 = Instant::now();
        let frame = views.render_hot(
            &state,
            &resolved,
            viewport,
            ViewMode::Main,
            0.0,
            &focus,
            &fonts,
        )?;
        let _ = gpu.render_gpu_synced(&frame.paint_list, &fonts, viewport, scale, resolved.bg_sidebar)?;
        cards_interactive.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    let static_frame = views.render_hot(
        &state,
        &resolved,
        viewport,
        ViewMode::Main,
        0.0,
        &focus,
        &fonts,
    )?;
    let mut cards_cached = Vec::with_capacity(120);
    for _ in 0..120 {
        let t0 = Instant::now();
        let _ = gpu.render_gpu_only(
            &static_frame.paint_list,
            &fonts,
            viewport,
            scale,
            resolved.bg_sidebar,
        )?;
        cards_cached.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    state.canvas_mode = CanvasMode::Orbit25;
    let mut orbit_frame = views.render_hot(
        &state,
        &resolved,
        viewport,
        ViewMode::Main,
        0.0,
        &focus,
        &fonts,
    )?;
    let _ = gpu.render_gpu_only(
        &orbit_frame.paint_list,
        &fonts,
        viewport,
        scale,
        resolved.bg_sidebar,
    )?;

    let mut orbit_times = Vec::with_capacity(120);
    let mut orbit_quads = 0usize;
    for i in 0..120usize {
        let t0 = Instant::now();
        let t_sec = i as f32 / 120.0;
        for cmd in &mut orbit_frame.paint_list.commands {
            if let PaintCommand::Orbit25 {
                time_sec: ref mut t,
                ..
            } = cmd
            {
                *t = t_sec;
            }
        }
        orbit_quads = gpu.render_gpu_synced(
            &orbit_frame.paint_list,
            &fonts,
            viewport,
            scale,
            Color::TRANSPARENT,
        )?;
        orbit_times.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    let ci_p50 = percentile_ms(&mut cards_interactive, 0.50);
    let ci_p95 = percentile_ms(&mut cards_interactive, 0.95);
    let ci_max = percentile_ms(&mut cards_interactive, 1.00);
    let cc_p50 = percentile_ms(&mut cards_cached, 0.50);
    let cc_p95 = percentile_ms(&mut cards_cached, 0.95);
    let ob_p50 = percentile_ms(&mut orbit_times, 0.50);
    let ob_p95 = percentile_ms(&mut orbit_times, 0.95);
    let ob_max = percentile_ms(&mut orbit_times, 1.00);

    let report = serde_json::json!({
        "viewport": format!("{}x{} @{}x", viewport.width, viewport.height, scale),
        "dylib_loaded": views.is_dylib_loaded(),
        "cards_cold_ms": (cold_ms * 100.0).round() / 100.0,
        "cards_quads": cold_quads,
        "cards_interactive_120": {
            "p50_ms": (ci_p50 * 100.0).round() / 100.0,
            "p95_ms": (ci_p95 * 100.0).round() / 100.0,
            "max_ms": (ci_max * 100.0).round() / 100.0,
            "effective_fps": (1000.0 / ci_p50.max(0.01)).round()
        },
        "cards_cached_120": {
            "p50_ms": (cc_p50 * 100.0).round() / 100.0,
            "p95_ms": (cc_p95 * 100.0).round() / 100.0,
            "effective_fps": (1000.0 / cc_p50.max(0.01)).round()
        },
        "orbit25_120": {
            "quads": orbit_quads,
            "p50_ms": (ob_p50 * 100.0).round() / 100.0,
            "p95_ms": (ob_p95 * 100.0).round() / 100.0,
            "max_ms": (ob_max * 100.0).round() / 100.0,
            "effective_fps": (1000.0 / ob_p50.max(0.01)).round()
        }
    });
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

fn normalize_cli_args() -> Vec<String> {
    let mut args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--test") {
        args[pos] = "test".to_string();
    }
    args
}

fn main() -> Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .try_init();

    let cli = Cli::parse_from(normalize_cli_args());
    let (state, live_client) = build_initial_state(&cli)?;
    let tokens_path = cli.tokens_path.clone().unwrap_or_else(default_tokens_path);
    let tokens = TokenStore::from_path_or_default(tokens_path);
    let views = if cli.static_views {
        HotViewEngine::static_only()
    } else if cli.hot_dylib || cli.dylib_path.is_some() {
        HotViewEngine::auto_discover(cli.dylib_path.clone())
    } else {
        HotViewEngine::zero_copy_with_hot_watch(None)
    };
    let viewport = parse_size(cli.size.as_deref(), state.view_mode)?;

    if cli.bench {
        return run_benchmark(state, tokens, views, viewport, cli.scale);
    }

    if let Some(Command::Test { action }) = cli.command {
        let mut harness = TestHarness::new(state, tokens, views)?;
        harness.set_viewport(viewport);
        harness.set_scale_factor(cli.scale);
        harness.set_time_sec(cli.time_sec);

        match action {
            TestCommand::Tree => {
                let tree = harness.dump_tree()?;
                print!("{tree}");
            }
            TestCommand::Shot { out } => {
                let (w, h) = harness.shot_png(&out)?;
                println!(
                    "wrote {} ({w}x{h} px, dylib_loaded={})",
                    out.display(),
                    harness.renderer().is_dylib_loaded()
                );
            }
            TestCommand::Script { steps_json } => {
                let raw = std::fs::read_to_string(&steps_json)
                    .with_context(|| format!("failed to read {}", steps_json.display()))?;
                let summary = harness.run_script_json(&raw)?;
                println!("{}", serde_json::to_string_pretty(&summary)?);
            }
        }
        return Ok(());
    }

    let fps_override = cli.fps.or_else(|| {
        std::env::var("ROGER_FPS")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
    });

    gui::run_gui(gui::GuiLaunchOptions {
        state,
        tokens,
        views,
        live_client,
        fps_override,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_viewport_size_and_defaults() {
        let s = parse_size(Some("1024x768"), ViewMode::Main).unwrap();
        assert_eq!(s, Size::new(1024.0, 768.0));
        let qe = parse_size(None, ViewMode::QuickEntry).unwrap();
        assert_eq!(qe, Size::new(600.0, 172.0));
    }

    #[test]
    fn static_hot_engine_renders_demo_tree_and_png() {
        let state = AppState::demo();
        let tokens = TokenStore::embedded();
        let views = HotViewEngine::static_only();
        let mut harness = TestHarness::new(state, tokens, views).unwrap();
        let tree = harness.dump_tree().unwrap();
        assert!(tree.contains("roger-window"));
        assert!(tree.contains("orbit-ambient"));
        assert!(tree.contains("orbit-card-strip"));
        assert!(tree.contains("launcher-pill"));
        let png = harness.shot_png_bytes().unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn dylib_hot_engine_loads_and_reloads_when_built() {
        let dylib_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/debug")
            .join(if cfg!(target_os = "macos") {
                "libroger_views.dylib"
            } else {
                "libroger_views.so"
            });
        if !dylib_path.exists() {
            return;
        }
        let mut views = HotViewEngine::auto_discover(Some(dylib_path));
        assert!(views.is_dylib_loaded());
        assert_eq!(views.generation(), 1);
        let reloaded = views.force_reload().unwrap();
        assert!(reloaded);
        assert_eq!(views.generation(), 2);

        let state = AppState::demo();
        let tokens = TokenStore::embedded();
        let mut harness = TestHarness::new(state, tokens, views).unwrap();
        let tree = harness.dump_tree().unwrap();
        assert!(tree.contains("roger-window"));
        assert!(tree.contains("orbit-ambient"));
        assert!(tree.contains("orbit-card-strip"));
        assert!(tree.contains("launcher-pill"));
    }
}
