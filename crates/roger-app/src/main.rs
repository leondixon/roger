mod backend;
mod gui;
mod hot_loader;
mod input;
mod instance;

use anyhow::{anyhow, bail, Context, Result};
use backend::{BackendHandle, BackendOptions};
use clap::{Parser, Subcommand};
use hot_loader::HotViewEngine;
use roger_core::{
    AccentName, CanvasMode, CanvasStyle, Color, PaintCommand, Size, ThemeMode, UiAction, ViewMode,
};
use roger_gpu::OffscreenRenderer;
use roger_kit::Interaction;
use roger_protocol::StateSnapshotBundle;
use roger_state::{
    discover_runtime_manifest, AppState, BackendClient, ConnectionStatus, DEFAULT_BACKEND_URL,
};
use roger_test::TestHarness;
use roger_text::FontEngine;
use roger_tokens::TokenStore;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

const DEFAULT_BACKEND_PORT: u16 = 47821;

#[derive(Parser, Debug)]
#[command(name = "roger-app", about = "Native Rust GPU UI for Roger")]
struct Cli {
    #[arg(long)]
    demo: bool,

    #[arg(long)]
    live: bool,

    #[arg(long)]
    read_only: bool,

    #[arg(long)]
    writable: bool,

    #[arg(long)]
    backend_url: Option<String>,

    #[arg(long)]
    port: Option<u16>,

    #[arg(long)]
    token: Option<String>,

    #[arg(long)]
    token_file: Option<PathBuf>,

    #[arg(long)]
    runtime_manifest: Option<PathBuf>,

    #[arg(long)]
    snapshot: Option<PathBuf>,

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

    #[arg(
        long,
        conflicts_with = "show",
        help = "Runs the whole app without a window, a Dock icon or anything else on the desktop. This is the default inside an agent session"
    )]
    headless: bool,

    #[arg(long, help = "Opens a window even inside an agent session")]
    show: bool,

    #[arg(
        long,
        help = "Reads test steps from stdin while the headless app runs, one JSON object a line. It quits at the end of the input. Send the next step only once a restarted app is up again"
    )]
    stdin_steps: bool,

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
    Snapshot {
        #[command(subcommand)]
        action: SnapshotCommand,
    },
}

#[derive(Subcommand, Debug)]
enum SnapshotCommand {
    Export {
        #[arg(long)]
        out: PathBuf,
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

fn default_tokens_path(exe: &Path, resources: Option<&Path>) -> PathBuf {
    resources
        .map(Path::to_path_buf)
        .or_else(|| backend::repo_root(exe))
        .unwrap_or_default()
        .join("tokens/default.toml")
}

const AGENT_SESSION_VARS: [&str; 5] = [
    "ROGER_SESSION_TOKEN",
    "CLAUDECODE",
    "CODEX_SANDBOX",
    "CURSOR_AGENT",
    "GEMINI_CLI",
];

/// why: windows opened by an agent would keep interrupting the person at this computer.
fn is_headless(cli: &Cli, env: impl Fn(&str) -> Option<String>) -> bool {
    cli.headless
        || (!cli.show
            && (env("ROGER_HEADLESS").as_deref() == Some("1")
                || AGENT_SESSION_VARS.iter().any(|name| env(name).is_some())))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LaunchMode {
    Demo,
    Snapshot,
    /// why: someone else runs this backend.
    Attach,
    /// why: this app's own backend, which it starts when it is not running yet.
    Supervised,
}

fn launch_mode(cli: &Cli) -> LaunchMode {
    launch_mode_with_env(
        cli,
        env_non_empty("ROGER_BACKEND_URL"),
        env_non_empty("ROGER_SESSION_TOKEN"),
        env_non_empty("ROGER_DATA_DIR"),
    )
}

fn launch_mode_with_env(
    cli: &Cli,
    env_backend_url: Option<String>,
    env_agent_session: Option<String>,
    env_data_dir: Option<String>,
) -> LaunchMode {
    if cli.snapshot.is_some() {
        LaunchMode::Snapshot
    } else if cli.demo {
        LaunchMode::Demo
    } else if cli.live {
        LaunchMode::Attach
    } else if cli.bench || cli.command.is_some() {
        LaunchMode::Demo
    } else if cli.backend_url.is_some()
        || cli.runtime_manifest.is_some()
        || env_backend_url.is_some()
    {
        LaunchMode::Attach
    } else if env_agent_session.is_some() && env_data_dir.is_none() {
        // why: an agent trying out its changes must not run unfinished code on the user's data.
        LaunchMode::Demo
    } else {
        LaunchMode::Supervised
    }
}

fn env_non_empty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn resolve_connection(cli: &Cli) -> Result<(String, Option<String>)> {
    resolve_connection_with_env(
        cli,
        env_non_empty("ROGER_BACKEND_URL"),
        env_non_empty("ROGER_PORT"),
        env_non_empty("ROGER_AUTH_TOKEN"),
    )
}

fn resolve_connection_with_env(
    cli: &Cli,
    env_backend_url: Option<String>,
    env_port: Option<String>,
    env_token: Option<String>,
) -> Result<(String, Option<String>)> {
    let manifest = discover_runtime_manifest(cli.runtime_manifest.as_deref());

    let backend_url = cli
        .backend_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| cli.port.map(|p| format!("http://127.0.0.1:{p}")))
        .or(env_backend_url)
        .or_else(|| env_port.map(|p| format!("http://127.0.0.1:{p}")))
        .or_else(|| {
            manifest.as_ref().and_then(|m| {
                let u = m.url.trim();
                if !u.is_empty() {
                    Some(u.to_string())
                } else if m.port > 0 {
                    Some(format!("http://127.0.0.1:{}", m.port))
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| DEFAULT_BACKEND_URL.to_string());

    let auth_token = match explicit_token(cli)? {
        Some(token) => Some(token),
        None if cli.token_file.is_some() => None,
        None => env_token.or_else(|| {
            manifest
                .and_then(|m| m.token)
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        }),
    };

    Ok((backend_url, auth_token))
}

fn explicit_token(cli: &Cli) -> Result<Option<String>> {
    let token_from_cli = cli
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if token_from_cli.is_some() {
        return Ok(token_from_cli);
    }
    let Some(path) = &cli.token_file else {
        return Ok(None);
    };
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read --token-file {}", path.display()))?;
    Ok(Some(raw.trim().to_string()).filter(|token| !token.is_empty()))
}

fn supervised_backend_options(
    cli: &Cli,
    exe: &Path,
    env_port: Option<String>,
    env_token: Option<String>,
    env_dev: Option<String>,
) -> Result<BackendOptions> {
    let port = match (cli.port, env_port) {
        (Some(port), _) => port,
        (None, Some(raw)) => raw
            .parse()
            .with_context(|| format!("invalid ROGER_PORT '{raw}'"))?,
        (None, None) => DEFAULT_BACKEND_PORT,
    };
    let dev_root = (env_dev.as_deref() == Some("1") && backend::bundle_resources_dir(exe).is_none())
        .then(|| {
            backend::repo_root(exe)
                .context("ROGER_DEV needs the checkout this app was built from")
        })
        .transpose()?;
    Ok(BackendOptions {
        port,
        token: explicit_token(cli)?.or(env_token),
        binaries: backend::backend_binary_candidates(exe, dev_root.as_deref()),
        dev_root,
    })
}

fn start_backend(cli: &Cli, exe: &Path) -> Result<BackendHandle> {
    let options = supervised_backend_options(
        cli,
        exe,
        env_non_empty("ROGER_PORT"),
        env_non_empty("ROGER_AUTH_TOKEN"),
        env_non_empty("ROGER_DEV"),
    )?;
    BackendHandle::start(options).context("failed to start the Roger backend")
}

/// why: an app opened from Finder has no terminal to print its startup error to.
fn show_startup_error(error: &anyhow::Error) -> Result<()> {
    std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display alert \"Roger Startup Error\" message (item 1 of argv) as critical",
            "-e",
            "end run",
        ])
        .arg(format!("{error:#}"))
        .status()
        .context("failed to show the startup error")?;
    Ok(())
}

fn export_snapshot(cli: &Cli, out: &PathBuf) -> Result<()> {
    let (backend_url, auth_token) = resolve_connection(cli)?;
    let client = BackendClient::new(backend_url, auth_token).with_read_only(true);
    let rt = tokio::runtime::Runtime::new()?;
    let bundle = rt.block_on(client.fetch_bootstrap())?;
    let sanitized = bundle.sanitized();
    if let Some(parent) = out.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
    }
    let json = serde_json::to_string_pretty(&sanitized)?;
    std::fs::write(out, json)
        .with_context(|| format!("failed to write snapshot {}", out.display()))?;
    println!(
        "exported snapshot to {} (projects={}, tasks={}, decisions={}, artifacts={})",
        out.display(),
        sanitized.projects.len(),
        sanitized.orchestrator.tasks.len(),
        sanitized.orchestrator.decisions.len(),
        sanitized.orchestrator.artifacts.len(),
    );
    Ok(())
}

fn build_initial_state(
    cli: &Cli,
    mode: LaunchMode,
    backend: Option<&BackendHandle>,
) -> Result<(AppState, Option<BackendClient>)> {
    let (mut state, live_client) = if let Some(snapshot_path) = &cli.snapshot {
        let raw = std::fs::read_to_string(snapshot_path)
            .with_context(|| format!("failed to read snapshot {}", snapshot_path.display()))?;
        let bundle: StateSnapshotBundle = serde_json::from_str(&raw)
            .with_context(|| format!("failed to parse snapshot {}", snapshot_path.display()))?;
        let source_label = snapshot_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| snapshot_path.display().to_string());
        (AppState::from_snapshot_bundle(bundle, source_label), None)
    } else if matches!(mode, LaunchMode::Attach | LaunchMode::Supervised) {
        let read_only = cli.read_only || (cli.live && !cli.writable);
        let (backend_url, auth_token) = match backend {
            Some(backend) => (
                backend.url().to_string(),
                Some(backend.token().to_string()),
            ),
            None => resolve_connection(cli)?,
        };
        let client = BackendClient::new(backend_url.clone(), auth_token).with_read_only(read_only);
        let mut live_state = AppState::empty_live(backend_url, read_only);
        // why: GUI launch owns the single Tokio runtime and runs async bootstrap immediately; headless bench/test modes hydrate synchronously here.
        let needs_sync_hydrate = (cli.bench && !cli.stdin_steps) || cli.command.is_some();
        if needs_sync_hydrate {
            let rt = tokio::runtime::Runtime::new()?;
            match rt.block_on(client.fetch_bootstrap()) {
                Ok(bundle) => {
                    live_state.apply_bootstrap(bundle);
                    live_state.connection = ConnectionStatus::Connected;
                }
                Err(err) => {
                    live_state.load_failed(&err.to_string());
                }
            }
        }
        (live_state, Some(client))
    } else {
        let mut demo_state = AppState::demo();
        if cli.read_only {
            demo_state.read_only = true;
        }
        (demo_state, None)
    };

    if cli.light {
        state.theme = ThemeMode::Light;
        state.theme_system = false;
        state.theme_override = Some(ThemeMode::Light);
    } else if cli.dark {
        state.theme = ThemeMode::Dark;
        state.theme_system = false;
        state.theme_override = Some(ThemeMode::Dark);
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
        state.canvas_style = CanvasStyle::Orbit25;
    }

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
    let mut ui = Interaction::default();
    let resolved = tokens.resolve(state.theme, state.accent);

    state.canvas_mode = CanvasMode::Cards;
    let cold_start = Instant::now();
    let cold_frame = views.render_hot(
        &state,
        &resolved,
        viewport,
        ViewMode::Main,
        0.0,
        &ui,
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
        ui.focus.hovered_test_id = hover_targets[i % hover_targets.len()].clone();
        let t0 = Instant::now();
        let frame = views.render_hot(
            &state,
            &resolved,
            viewport,
            ViewMode::Main,
            0.0,
            &ui,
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
        &ui,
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
        &ui,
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
    if let Some(Command::Snapshot { action }) = &cli.command {
        match action {
            SnapshotCommand::Export { out } => return export_snapshot(&cli, out),
        }
    }

    let exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .context("failed to locate the running app")?;
    let resources = backend::bundle_resources_dir(&exe);
    let mode = launch_mode(&cli);
    let headless = is_headless(&cli, env_non_empty);
    if cli.stdin_steps && !headless {
        bail!("--stdin-steps needs --headless");
    }
    // why: only this app's own backend makes it the owner of the data folder.
    let mut lock = None;
    if mode == LaunchMode::Supervised {
        let data_dir = roger_shell::files::user_data_dir()?;
        match instance::claim(&data_dir)? {
            instance::Claim::Claimed(claimed) => lock = Some(claimed),
            instance::Claim::HeldByRoger if !headless => {
                eprintln!("Roger is already running on {}.", data_dir.display());
                return instance::ask_to_show(&data_dir);
            }
            instance::Claim::HeldByRoger => {
                bail!("Roger is already running on {}.", data_dir.display())
            }
            instance::Claim::HeldByElectron => {
                let error = anyhow!(
                    "The Electron Roger app is already running on {}. Quit it first, then open this one.",
                    data_dir.display()
                );
                if resources.is_some() && !headless {
                    show_startup_error(&error)?;
                }
                return Err(error);
            }
        }
    }
    let backend = match mode {
        LaunchMode::Supervised => Some(start_backend(&cli, &exe)),
        _ => None,
    };
    if let (Some(Err(error)), Some(_), false) = (&backend, &resources, headless) {
        show_startup_error(error)?;
    }
    let backend = backend.transpose()?;

    let (mut state, live_client) = build_initial_state(&cli, mode, backend.as_ref())?;
    state.dev_mode = env_non_empty("ROGER_DEV").as_deref() == Some("1")
        || backend.as_ref().is_some_and(BackendHandle::is_dev);
    let tokens_path = cli
        .tokens_path
        .clone()
        .unwrap_or_else(|| default_tokens_path(&exe, resources.as_deref()));
    let (static_views, is_bundled) = (cli.static_views, resources.is_some());
    let finds_dylib = cli.hot_dylib || cli.dylib_path.is_some();
    let dylib_path = cli.dylib_path.clone();
    let dev_dylib = backend
        .as_ref()
        .and_then(BackendHandle::views_dylib)
        .filter(|_| dylib_path.is_none())
        .map(Path::to_path_buf);
    let open_views = move || {
        let views = if static_views {
            HotViewEngine::static_only()
        } else if dev_dylib.is_some() {
            HotViewEngine::zero_copy_with_hot_watch(dev_dylib.clone())
        } else if finds_dylib {
            HotViewEngine::auto_discover(dylib_path.clone())
        } else if is_bundled {
            HotViewEngine::static_only()
        } else {
            HotViewEngine::zero_copy_with_hot_watch(None)
        };
        (TokenStore::from_path_or_default(tokens_path.clone()), views)
    };
    let (tokens, views) = open_views();
    let viewport = parse_size(cli.size.as_deref(), state.view_mode)?;

    if cli.bench && !cli.stdin_steps {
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

    let read_only = state.read_only;
    // why: a demo must not read or change the settings of the real app.
    let data_dir = matches!(mode, LaunchMode::Attach | LaunchMode::Supervised)
        .then(roger_shell::files::user_data_dir)
        .transpose()?;
    gui::run_gui(
        gui::GuiLaunchOptions {
            state,
            tokens,
            views,
            live_client,
            backend: backend.map(Rc::new),
            read_only,
            fps_override,
        },
        gui::NativeOptions {
            data_dir,
            instance: lock,
            open_views: Box::new(open_views),
            headless: headless.then_some(gui::HeadlessOptions {
                viewport,
                scale: cli.scale,
                reads_steps: cli.stdin_steps,
                bench_frames: cli.bench,
            }),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{OrchTask, OrchTaskStatus, OrchestratorSnapshot, Project};

    #[test]
    fn parses_viewport_size_and_defaults() {
        let s = parse_size(Some("1024x768"), ViewMode::Main).unwrap();
        assert_eq!(s, Size::new(1024.0, 768.0));
        let qe = parse_size(None, ViewMode::QuickEntry).unwrap();
        assert_eq!(qe, Size::new(600.0, 172.0));
    }

    #[test]
    fn parses_live_snapshot_and_export_cli_flags() {
        let live_ro = Cli::parse_from(["roger-app", "--live", "--port", "48123"]);
        assert!(live_ro.live);
        assert!(!live_ro.read_only);
        assert!(!live_ro.writable);
        assert_eq!(live_ro.port, Some(48123));
        let (live_state, live_client) = build_initial_state(&live_ro, launch_mode_with_env(&live_ro, None, None, None), None).unwrap();
        assert!(live_state.read_only);
        assert_eq!(live_state.backend_url, "http://127.0.0.1:48123");
        assert_eq!(live_state.connection, ConnectionStatus::Connecting);
        let client = live_client.expect("live client constructed");
        assert!(client.is_read_only());
        assert_eq!(client.base_url(), "http://127.0.0.1:48123");

        let live_rw = Cli::parse_from(["roger-app", "--live", "--writable", "--port", "48124"]);
        let (rw_state, rw_client) = build_initial_state(&live_rw, launch_mode_with_env(&live_rw, None, None, None), None).unwrap();
        assert!(!rw_state.read_only);
        assert!(!rw_client.unwrap().is_read_only());

        let forced_ro = Cli::parse_from([
            "roger-app",
            "--live",
            "--writable",
            "--read-only",
            "--port",
            "48125",
        ]);
        let (forced_state, forced_client) = build_initial_state(&forced_ro, launch_mode_with_env(&forced_ro, None, None, None), None).unwrap();
        assert!(forced_state.read_only);
        assert!(forced_client.unwrap().is_read_only());

        let snap_cli = Cli::parse_from(["roger-app", "--snapshot", "/tmp/sample-snap.json"]);
        assert_eq!(
            snap_cli.snapshot.as_deref(),
            Some(std::path::Path::new("/tmp/sample-snap.json"))
        );

        let export_cli = Cli::parse_from([
            "roger-app",
            "--port",
            "49001",
            "snapshot",
            "export",
            "--out",
            "/tmp/exported.json",
        ]);
        assert_eq!(export_cli.port, Some(49001));
        match export_cli.command {
            Some(Command::Snapshot {
                action: SnapshotCommand::Export { out },
            }) => assert_eq!(out, PathBuf::from("/tmp/exported.json")),
            other => panic!("expected Snapshot::Export, got {other:?}"),
        }
    }

    #[test]
    fn only_a_plain_launch_starts_a_backend() {
        let mode = |args: &[&str]| {
            let cli = Cli::parse_from([&["roger-app"], args].concat());
            launch_mode_with_env(&cli, None, None, None)
        };
        for args in [
            &[] as &[&str],
            &["--read-only"],
            &["--port", "48200"],
            &["--quick-entry"],
        ] {
            assert_eq!(mode(args), LaunchMode::Supervised, "{args:?}");
        }
        for args in [
            &["--demo"] as &[&str],
            &["--bench"],
            &["test", "tree"],
            &["--port", "48200", "test", "shot", "/tmp/x.png"],
            &["--demo", "--live"],
        ] {
            assert_eq!(mode(args), LaunchMode::Demo, "{args:?}");
        }
        for args in [
            &["--live"] as &[&str],
            &["--live", "--bench"],
            &["--live", "test", "tree"],
            &["--backend-url", "http://127.0.0.1:48200"],
        ] {
            assert_eq!(mode(args), LaunchMode::Attach, "{args:?}");
        }
        assert_eq!(mode(&["--snapshot", "/tmp/s.json"]), LaunchMode::Snapshot);

        let plain = Cli::parse_from(["roger-app"]);
        let set = || Some("set".to_string());
        assert_eq!(launch_mode_with_env(&plain, set(), None, None), LaunchMode::Attach);
        assert_eq!(launch_mode_with_env(&plain, None, set(), None), LaunchMode::Demo);
        assert_eq!(launch_mode_with_env(&plain, None, set(), set()), LaunchMode::Supervised);
    }

    #[test]
    fn only_people_and_show_open_a_window() {
        let cli = |args: &[&str]| Cli::parse_from([&["roger-app"], args].concat());
        let env = |set: &'static str| move |name: &str| (name == set).then(|| "1".to_string());
        assert!(!is_headless(&cli(&[]), env("")));
        assert!(is_headless(&cli(&["--headless"]), env("")));
        for name in ["ROGER_HEADLESS", "ROGER_SESSION_TOKEN", "CLAUDECODE"] {
            assert!(is_headless(&cli(&[]), env(name)));
            assert!(!is_headless(&cli(&["--show"]), env(name)));
        }
        assert!(Cli::try_parse_from(["roger-app", "--show", "--headless"]).is_err());
    }

    #[test]
    fn a_plain_launch_is_live_and_writable() {
        for (args, read_only) in [
            (&["roger-app", "--port", "48126"] as &[&str], false),
            (&["roger-app", "--port", "48126", "--read-only"], true),
        ] {
            let cli = Cli::parse_from(args);
            let (state, client) = build_initial_state(&cli, LaunchMode::Supervised, None).unwrap();
            assert_eq!(state.connection, ConnectionStatus::Connecting);
            assert_eq!(state.read_only, read_only);
            assert_eq!(client.unwrap().is_read_only(), read_only);
        }
    }

    #[test]
    fn the_supervised_backend_takes_its_port_token_and_dev_mode_from_flags_then_env() {
        let exe = Path::new("/src/target/debug/roger-app");
        let env = |value: &str| Some(value.to_string());
        let plain = Cli::parse_from(["roger-app"]);
        let options = supervised_backend_options(&plain, exe, None, None, None).unwrap();
        assert_eq!(options.port, 47821);
        assert_eq!(options.token, None);
        assert_eq!(options.dev_root, None);

        let options =
            supervised_backend_options(&plain, exe, env("48300"), env("env"), env("1")).unwrap();
        assert_eq!(options.port, 48300);
        assert_eq!(options.token.as_deref(), Some("env"));
        assert!(options.dev_root.unwrap().join("crates/roger-backend").is_dir());

        let flags = Cli::parse_from(["roger-app", "--port", "48301", "--token", "cli"]);
        let options =
            supervised_backend_options(&flags, exe, env("48300"), env("env"), None).unwrap();
        assert_eq!(options.port, 48301);
        assert_eq!(options.token.as_deref(), Some("cli"));

        let bundled = Path::new("/Applications/Roger.app/Contents/MacOS/roger-app");
        let options = supervised_backend_options(&plain, bundled, None, None, env("1")).unwrap();
        assert_eq!(options.dev_root, None);
        assert!(supervised_backend_options(&plain, exe, env("many"), None, None).is_err());
    }

    #[test]
    fn a_bundle_reads_the_tokens_it_ships_with() {
        assert!(default_tokens_path(&std::env::current_exe().unwrap(), None).is_file());
        assert_eq!(
            default_tokens_path(Path::new("/"), Some(Path::new("/Applications/Roger.app/Contents/Resources"))),
            Path::new("/Applications/Roger.app/Contents/Resources/tokens/default.toml")
        );
    }

    #[test]
    fn offline_snapshot_hydrates_state_from_bundle_file() {
        let mut bundle = StateSnapshotBundle {
            source_url: Some("http://127.0.0.1:47821".to_string()),
            projects: vec![Project {
                id: "proj_1".to_string(),
                name: "Roger Rust".to_string(),
                path: "/tmp/roger-rust".to_string(),
                ..Default::default()
            }],
            orchestrator: OrchestratorSnapshot {
                tasks: vec![OrchTask {
                    id: "task_snap_1".to_string(),
                    ticket_number: 42,
                    title: "Verify snapshot hydration".to_string(),
                    status: OrchTaskStatus::Running,
                    project_id: Some("proj_1".to_string()),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        bundle.captured_at = "unix:1700000000".to_string();

        let temp_path = std::env::temp_dir().join(format!(
            "roger_app_snapshot_test_{}.json",
            std::process::id()
        ));
        std::fs::write(&temp_path, serde_json::to_string_pretty(&bundle).unwrap()).unwrap();

        let cli = Cli::parse_from([
            "roger-app",
            "--snapshot",
            temp_path.to_str().unwrap(),
        ]);
        let (state, live_client) = build_initial_state(&cli, launch_mode_with_env(&cli, None, None, None), None).unwrap();
        let _ = std::fs::remove_file(&temp_path);

        assert!(live_client.is_none());
        assert!(state.read_only);
        assert!(state.connection.is_snapshot());
        assert_eq!(state.projects.len(), 1);
        assert_eq!(state.projects[0].name, "Roger Rust");
        assert_eq!(state.tasks.len(), 1);
        assert_eq!(state.tasks[0].id, "task_snap_1");
        assert_eq!(state.tasks[0].ticket_number, 42);
    }

    #[test]
    fn resolve_connection_respects_cli_token_file_and_runtime_manifest_precedence() {
        let pid = std::process::id();
        let manifest_path = std::env::temp_dir().join(format!("roger_app_manifest_{pid}.json"));
        let token_path = std::env::temp_dir().join(format!("roger_app_token_{pid}.txt"));

        std::fs::write(
            &manifest_path,
            r#"{"url":"http://127.0.0.1:47999","port":47999,"token":"manifest-secret"}"#,
        )
        .unwrap();
        std::fs::write(&token_path, "  file-secret \n").unwrap();

        let from_manifest = Cli::parse_from([
            "roger-app",
            "--live",
            "--runtime-manifest",
            manifest_path.to_str().unwrap(),
        ]);
        let (url, token) = resolve_connection_with_env(&from_manifest, None, None, None).unwrap();
        assert_eq!(url, "http://127.0.0.1:47999");
        assert_eq!(token.as_deref(), Some("manifest-secret"));

        let (url, token) = resolve_connection_with_env(
            &from_manifest,
            None,
            Some("48000".to_string()),
            Some("env-secret".to_string()),
        )
        .unwrap();
        assert_eq!(url, "http://127.0.0.1:48000");
        assert_eq!(token.as_deref(), Some("env-secret"));

        let from_port_and_token_file = Cli::parse_from([
            "roger-app",
            "--live",
            "--port",
            "48001",
            "--token-file",
            token_path.to_str().unwrap(),
            "--runtime-manifest",
            manifest_path.to_str().unwrap(),
        ]);
        let (url, token) = resolve_connection_with_env(
            &from_port_and_token_file,
            Some("http://127.0.0.1:48999".to_string()),
            Some("48000".to_string()),
            Some("env-secret".to_string()),
        )
        .unwrap();
        assert_eq!(url, "http://127.0.0.1:48001");
        assert_eq!(token.as_deref(), Some("file-secret"));

        let from_explicit_url_and_token = Cli::parse_from([
            "roger-app",
            "--live",
            "--backend-url",
            "http://127.0.0.1:48002",
            "--port",
            "48001",
            "--token",
            "cli-secret",
            "--token-file",
            token_path.to_str().unwrap(),
            "--runtime-manifest",
            manifest_path.to_str().unwrap(),
        ]);
        let (url, token) = resolve_connection_with_env(
            &from_explicit_url_and_token,
            Some("http://127.0.0.1:48999".to_string()),
            Some("48000".to_string()),
            Some("env-secret".to_string()),
        )
        .unwrap();
        assert_eq!(url, "http://127.0.0.1:48002");
        assert_eq!(token.as_deref(), Some("cli-secret"));

        let _ = std::fs::remove_file(&manifest_path);
        let _ = std::fs::remove_file(&token_path);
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
        let mut views = HotViewEngine::auto_discover(Some(dylib_path.clone()));
        assert!(views.is_dylib_loaded());
        assert_eq!(views.generation(), 1);
        let reloaded = views.force_reload().unwrap();
        assert!(reloaded);
        assert_eq!(views.generation(), 2);

        let mut state = AppState::demo();
        state.now_ms = 360_000;
        state.features.canvas.orbit_turn = 0.75;
        state.features.canvas.orbit_parallax = [0.25, -0.15];
        state.features.canvas.orbit_events.nod = Some(3);
        let tokens = TokenStore::embedded();
        let mut harness = TestHarness::new(state, tokens, views).unwrap();
        let first_frame = harness.render_frame().unwrap();
        let tree = harness.dump_tree().unwrap();
        assert!(tree.contains("roger-window"));
        assert!(tree.contains("orbit-ambient"));
        assert!(tree.contains("orbit-card-strip"));
        assert!(tree.contains("launcher-pill"));
        assert!(first_frame
            .interaction
            .motions
            .iter()
            .any(|m| m.key == "orbit-fx-3"));
        let first_orbit = first_frame
            .paint_list
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::Orbit25 { scene, .. } => Some(scene),
                _ => None,
            })
            .expect("orbit command present");
        assert!((first_orbit.turn - 0.75).abs() < 1e-4);
        assert_eq!(first_orbit.parallax, [0.25, -0.15]);
        assert_eq!(first_orbit.beat_tick, 2000);

        harness.set_time_sec(1.5);
        harness.state_mut().now_ms = 360_720;
        harness.state_mut().features.canvas.orbit_parallax = [-0.2, 0.3];
        let cached_frame = harness.render_frame().unwrap();
        let cached_orbit = cached_frame
            .paint_list
            .commands
            .iter()
            .find_map(|c| match c {
                PaintCommand::Orbit25 { scene, .. } => Some(scene),
                _ => None,
            })
            .expect("cached orbit command present");
        assert!((cached_orbit.turn - 0.75).abs() < 1e-4);
        assert_eq!(cached_orbit.parallax, [-0.2, 0.3]);
        assert_eq!(cached_orbit.beat_tick, 2004);
        let cached_tree = harness.dump_tree().unwrap();
        assert!(cached_tree.contains("roger-window"));
        assert!(cached_tree.contains("launcher-pill"));

        let temp_dylib = std::env::temp_dir().join(format!(
            "roger_test_async_views_{}.{}",
            std::process::id(),
            if cfg!(target_os = "macos") { "dylib" } else { "so" }
        ));
        let _ = std::fs::remove_file(&temp_dylib);
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut async_views = HotViewEngine::zero_copy_with_hot_watch(Some(temp_dylib.clone()));
        async_views.set_wake({
            let woken = std::sync::Arc::clone(&woken);
            std::sync::Arc::new(move || woken.store(true, std::sync::atomic::Ordering::SeqCst))
        });
        assert!(!async_views.is_dylib_loaded());
        assert!(!async_views.poll_reload_async().unwrap());

        std::fs::copy(&dylib_path, &temp_dylib).unwrap();
        assert!(!async_views.poll_reload_async().unwrap());
        assert!(async_views.has_pending_reload());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut swapped = false;
        while std::time::Instant::now() < deadline {
            if async_views.poll_reload_async().unwrap() {
                swapped = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let _ = std::fs::remove_file(&temp_dylib);
        assert!(swapped);
        assert!(woken.load(std::sync::atomic::Ordering::SeqCst));
        assert!(async_views.is_dylib_loaded());
        let mut async_harness =
            TestHarness::new(AppState::demo(), TokenStore::embedded(), async_views).unwrap();
        assert!(async_harness.dump_tree().unwrap().contains("roger-window"));
        async_harness.set_time_sec(2.0);
        assert!(async_harness.dump_tree().unwrap().contains("launcher-pill"));
    }
}
