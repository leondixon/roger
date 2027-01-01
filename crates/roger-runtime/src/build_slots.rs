use roger_backend_models::models::AppSettings;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

const SHIM_FLAG: &str = "--build-slot";
const SHIM_DIR_SUFFIX: &str = "build-slots/bin";
const HELD_ENV: &str = "ROGER_BUILD_SLOT";
const HOPS_ENV: &str = "ROGER_BUILD_SHIM_HOPS";
const JOBS_ENV: &str = "CARGO_BUILD_JOBS";
const PRIORITY_WAITERS_DIR: &str = "priority-waiters";
const TOOLS: [&str; 4] = ["cargo", "bun", "npm", "pnpm"];
const POLL: Duration = Duration::from_millis(300);

pub const PRIORITY_ENV: &str = "ROGER_BUILD_SLOT_PRIORITY";
pub const PRIORITY_HIGH: &str = "high";

static SHIM_DIR: OnceLock<PathBuf> = OnceLock::new();
static CHILD: AtomicI32 = AtomicI32::new(0);
static PENDING_SIGNAL: AtomicI32 = AtomicI32::new(0);
static PRIORITY_WAITER_COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn run_if_requested() -> Option<i32> {
    let mut args = env::args_os().skip(1);
    if args.next()? != SHIM_FLAG {
        return None;
    }
    let (Some(bin_dir), Some(tool)) = (args.next(), args.next()) else {
        eprintln!("[roger] {SHIM_FLAG} needs a shim folder and a tool name");
        return Some(2);
    };
    Some(run_shim(
        Path::new(&bin_dir),
        &tool.to_string_lossy(),
        &args.collect::<Vec<_>>(),
    ))
}

pub fn install(data_dir: &Path, settings: &AppSettings) {
    let installed = env::current_exe()
        .map_err(|e| format!("find the backend binary: {e}"))
        .and_then(|backend| write_shims(data_dir, &backend, slot_limit(settings)));
    match installed {
        Ok(bin_dir) => {
            SHIM_DIR.get_or_init(|| bin_dir);
        }
        Err(e) => eprintln!("[build_slots] builds and tests are not limited: {e}"),
    }
}

pub fn apply_settings(settings: &AppSettings) {
    let Some(slots_dir) = shim_dir().and_then(Path::parent) else {
        return;
    };
    if let Err(e) = write_limit(slots_dir, slot_limit(settings)) {
        eprintln!("[build_slots] the new limit was not applied: {e}");
    }
}

pub fn effective_slot_limit(settings: &AppSettings, throttled: bool) -> u32 {
    let base = slot_limit(settings);
    if base == 0 {
        0
    } else if throttled {
        1
    } else {
        base
    }
}

pub fn apply_throttled_limit(data_dir: &Path, settings: &AppSettings, throttled: bool) {
    let slots_dir = match std::path::absolute(data_dir) {
        Ok(abs) => abs.join("build-slots"),
        Err(e) => {
            eprintln!("[build_slots] cannot resolve {}: {e}", data_dir.display());
            return;
        }
    };
    if !slots_dir.exists() {
        if let Err(e) = fs::create_dir_all(&slots_dir) {
            eprintln!("[build_slots] cannot create {}: {e}", slots_dir.display());
            return;
        }
    }
    if let Err(e) = write_limit(&slots_dir, effective_slot_limit(settings, throttled)) {
        eprintln!("[build_slots] the throttled limit was not applied: {e}");
    }
}

pub fn read_current_limit(data_dir: &Path) -> Option<u32> {
    let slots_dir = std::path::absolute(data_dir).ok()?.join("build-slots");
    read_limit(&slots_dir).ok()
}

pub fn shim_dir() -> Option<&'static Path> {
    SHIM_DIR.get().map(PathBuf::as_path)
}

pub fn path_with_shims(shims: &Path, base: Option<OsString>) -> OsString {
    let base = base.unwrap_or_default();
    if base.is_empty() {
        return shims.into();
    }
    if env::split_paths(&base).next().as_deref() == Some(shims) {
        return base;
    }
    let dirs = std::iter::once(shims.to_path_buf()).chain(env::split_paths(&base));
    env::join_paths(dirs).unwrap_or_else(|e| {
        eprintln!("[build_slots] cannot add {} to PATH: {e}", shims.display());
        base
    })
}

/// why: tests started by a Roger agent would otherwise queue for that Roger's build slots, one of
/// which the test run itself already holds.
#[cfg(any(test, feature = "test-support"))]
pub fn path_without_shims(base: &std::ffi::OsStr) -> OsString {
    let dirs = env::split_paths(base).filter(|dir| !dir.ends_with(SHIM_DIR_SUFFIX));
    env::join_paths(dirs).unwrap_or_else(|_| base.to_os_string())
}

pub fn forget_inherited_slot(command: &mut tokio::process::Command) {
    command.env_remove(HELD_ENV).env_remove(HOPS_ENV);
}

pub fn set_high_priority(cmd: &mut tokio::process::Command) {
    cmd.env(PRIORITY_ENV, PRIORITY_HIGH);
}

fn slot_limit(settings: &AppSettings) -> u32 {
    if settings.compute_caps_enabled {
        settings.compute_max_heavy_commands
    } else {
        0
    }
}

fn write_shims(data_dir: &Path, backend: &Path, limit: u32) -> Result<PathBuf, String> {
    let slots_dir = std::path::absolute(data_dir)
        .map_err(|e| format!("resolve {}: {e}", data_dir.display()))?
        .join("build-slots");
    let bin_dir = slots_dir.join("bin");
    env::join_paths([&bin_dir]).map_err(|e| format!("{}: {e}", bin_dir.display()))?;
    fs::create_dir_all(&bin_dir).map_err(|e| format!("create {}: {e}", bin_dir.display()))?;
    write_limit(&slots_dir, limit)?;
    let backend = sh_quote(backend)?;
    let quoted_bin_dir = sh_quote(&bin_dir)?;
    for tool in TOOLS {
        let script = format!(
            r#"#!/bin/sh
if [ -f {backend} ] && [ -x {backend} ]; then
  exec {backend} {SHIM_FLAG} {quoted_bin_dir} {tool} "$@"
fi
IFS=:
set -f
clean=
for dir in $PATH; do
  case "$dir" in
    */{SHIM_DIR_SUFFIX}|*/{SHIM_DIR_SUFFIX}/) ;;
    *) clean="$clean${{clean:+:}}${{dir:-.}}" ;;
  esac
done
PATH=$clean
export PATH
for dir in $PATH; do
  candidate="$dir/{tool}"
  if [ -f "$candidate" ] && [ -x "$candidate" ]; then
    exec "$candidate" "$@"
  fi
done
echo "[roger] {tool}: command not found" >&2
exit 127
"#
        );
        write_atomic(&bin_dir.join(tool), &script, 0o755)?;
    }
    Ok(bin_dir)
}

fn sh_quote(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("{} is not valid UTF-8", path.display()))?;
    Ok(format!("'{}'", text.replace('\'', r"'\''")))
}

fn write_atomic(path: &Path, contents: &str, mode: u32) -> Result<(), String> {
    if let Ok(meta) = fs::metadata(path) {
        if meta.permissions().mode() & 0o7777 == mode
            && fs::read_to_string(path).ok().as_deref() == Some(contents)
        {
            return Ok(());
        }
    }
    let temp = path.with_extension(format!("tmp-{}", std::process::id()));
    fs::write(&temp, contents)
        .and_then(|()| fs::set_permissions(&temp, fs::Permissions::from_mode(mode)))
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|e| format!("write {}: {e}", path.display()))
}

fn write_limit(slots_dir: &Path, limit: u32) -> Result<(), String> {
    write_atomic(&slots_dir.join("limit"), &limit.to_string(), 0o644)
}

fn read_limit(slots_dir: &Path) -> Result<u32, String> {
    let path = slots_dir.join("limit");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
    text.trim()
        .parse()
        .map_err(|e| format!("parse {}: {e}", path.display()))
}

fn run_shim(bin_dir: &Path, tool: &str, args: &[OsString]) -> i32 {
    let owner = format!("{}.{tool}", std::process::id());
    let mut hops = earlier_hops(env::var_os(HOPS_ENV), &owner);
    let path = env::var_os("PATH").unwrap_or_default();
    let Some(real) = resolve_tool(tool, &path, bin_dir, &hops) else {
        eprintln!("[roger] {tool}: command not found");
        return 127;
    };
    let mut command = Command::new(&real);
    command.args(args);
    hops.push(real);
    match env::join_paths(std::iter::once(PathBuf::from(owner)).chain(hops)) {
        Ok(value) => {
            command.env(HOPS_ENV, value);
        }
        Err(e) => eprintln!("[roger] cannot guard {tool} against calling itself: {e}"),
    }

    if env::var_os(HELD_ENV).is_some() || !is_heavy(tool, args) {
        return exec(command, tool);
    }
    match acquire(bin_dir.parent().unwrap_or(bin_dir)) {
        Ok(Some((slot, limit))) => {
            let code = run_in_slot(command, tool, limit);
            drop(slot);
            code
        }
        Ok(None) => exec(command, tool),
        Err(e) => {
            eprintln!("[roger] Build slots unavailable ({e}), running {tool} without one");
            exec(command, tool)
        }
    }
}

fn exec(mut command: Command, tool: &str) -> i32 {
    let error = command.exec();
    eprintln!("[roger] cannot run {tool}: {error}");
    126
}

// why: a version manager can hand a command back to the shim by `exec`, which keeps the pid,
// so the tools already tried by this process are skipped instead of looping.
fn earlier_hops(value: Option<OsString>, owner: &str) -> Vec<PathBuf> {
    let mut parts = value.iter().flat_map(env::split_paths);
    match parts.next() {
        Some(first) if first.as_os_str() == owner => parts.collect(),
        _ => Vec::new(),
    }
}

fn resolve_tool(tool: &str, path: &OsStr, bin_dir: &Path, tried: &[PathBuf]) -> Option<PathBuf> {
    let own = fs::canonicalize(bin_dir).ok();
    env::split_paths(path)
        .map(|dir| {
            if dir.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                dir
            }
        })
        .filter(|dir| {
            let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.clone());
            // why: a Roger started by a Roger agent inherits the outer shim folder, and two
            // shim folders that only skip themselves would call each other forever.
            Some(&real) != own.as_ref() && !real.ends_with(SHIM_DIR_SUFFIX)
        })
        .map(|dir| dir.join(tool))
        .find(|candidate| {
            !tried.contains(candidate)
                && fs::metadata(candidate)
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

fn is_heavy(tool: &str, args: &[OsString]) -> bool {
    let args: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
    let args: Vec<&str> = args.iter().map(|a| a.as_ref()).collect();
    match tool {
        "cargo" => is_heavy_cargo(&args),
        "bun" | "npm" | "pnpm" => is_heavy_package_command(tool, &args),
        _ => false,
    }
}

fn is_heavy_cargo(args: &[&str]) -> bool {
    let mut args = args.iter().copied();
    while let Some(arg) = args.next() {
        match arg {
            "-Z" | "-C" | "--config" | "--color" | "--explain" => {
                args.next();
            }
            "--version" | "-V" | "--help" | "-h" | "--list" => return false,
            _ if arg.starts_with('-') || arg.starts_with('+') => {}
            _ => {
                return matches!(
                    arg,
                    "build"
                        | "b"
                        | "test"
                        | "t"
                        | "check"
                        | "c"
                        | "clippy"
                        | "nextest"
                        | "bench"
                        | "doc"
                        | "d"
                        | "rustc"
                ) && !args
                    .take_while(|a| *a != "--")
                    .any(|a| matches!(a, "--help" | "-h" | "--version" | "-V"));
            }
        }
    }
    false
}

fn is_heavy_package_command(manager: &str, args: &[&str]) -> bool {
    if args.iter().any(|a| {
        matches!(
            *a,
            "--watch" | "--watchAll" | "--watch=true" | "--watchAll=true"
        )
    }) {
        return false;
    }
    let mut rest = args.iter().copied();
    let Some(command) = next_word(manager, &mut rest) else {
        return false;
    };
    let script = match (manager, command) {
        ("npm", "run" | "run-script" | "rum" | "urn") | ("bun" | "pnpm", "run") => {
            match next_word(manager, &mut rest) {
                Some(script) => script,
                None => return false,
            }
        }
        ("npm", "test" | "t" | "tst") | ("pnpm", "test" | "t") | ("bun", "test") => "test",
        ("npm", _) => return false,
        ("bun", "build") if !args.iter().any(|a| *a == "-F" || a.starts_with("--filter")) => {
            return false
        }
        (_, script) => script,
    };
    if !is_heavy_script(script) {
        return false;
    }
    if !script.starts_with("test") {
        return true;
    }
    let mut after_separator = false;
    !rest.any(|arg| {
        after_separator |= arg == "--";
        // why: before `--`, npm reads `-w` as the workspace to run in, not as watch.
        arg == "-w" && (manager != "npm" || after_separator)
    })
}

fn next_word<'a>(manager: &str, args: &mut impl Iterator<Item = &'a str>) -> Option<&'a str> {
    while let Some(arg) = args.next() {
        let takes_value = match manager {
            "bun" => matches!(
                arg,
                "--cwd"
                    | "--filter"
                    | "-F"
                    | "--env-file"
                    | "--config"
                    | "-c"
                    | "--preload"
                    | "-r"
                    | "--require"
                    | "--import"
                    | "--shell"
            ),
            "npm" => matches!(
                arg,
                "--prefix" | "-C" | "--workspace" | "-w" | "--userconfig" | "--loglevel"
            ),
            _ => matches!(
                arg,
                "-C" | "--dir"
                    | "--filter"
                    | "--filter-prod"
                    | "-F"
                    | "--reporter"
                    | "--loglevel"
                    | "--workspace-concurrency"
            ),
        };
        if takes_value {
            args.next();
        } else if matches!(arg, "--help" | "-h" | "--version" | "-v") {
            return None;
        } else if !arg.starts_with('-') {
            return Some(arg);
        }
    }
    None
}

fn is_heavy_script(name: &str) -> bool {
    !name.contains("watch")
        && !name.contains("dev")
        && [
            "test",
            "check",
            "lint",
            "typecheck",
            "build",
            "e2e",
            "package",
        ]
        .iter()
        .any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '-', '.', '_']))
        })
}

fn is_high_priority() -> bool {
    env::var(PRIORITY_ENV).ok().as_deref() == Some(PRIORITY_HIGH)
}

fn pid_is_alive(pid: libc::pid_t) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: libc::kill with signal 0 only checks process existence.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

struct PriorityWaiterGuard {
    path: PathBuf,
}

impl PriorityWaiterGuard {
    fn register(slots_dir: &Path) -> Option<Self> {
        let dir = slots_dir.join(PRIORITY_WAITERS_DIR);
        fs::create_dir_all(&dir).ok()?;
        let counter = PRIORITY_WAITER_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{}-{counter}", std::process::id()));
        fs::write(&path, "").ok()?;
        Some(Self { path })
    }
}

impl Drop for PriorityWaiterGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn has_live_priority_waiters(slots_dir: &Path) -> bool {
    let dir = slots_dir.join(PRIORITY_WAITERS_DIR);
    let Ok(entries) = fs::read_dir(&dir) else {
        return false;
    };
    let mut live = false;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|s| s.split('-').next())
            .and_then(|s| s.parse::<libc::pid_t>().ok())
        else {
            let _ = fs::remove_file(entry.path());
            continue;
        };
        if pid_is_alive(pid) {
            live = true;
        } else {
            let _ = fs::remove_file(entry.path());
        }
    }
    live
}

fn acquire(slots_dir: &Path) -> Result<Option<(File, u32)>, String> {
    let high_priority = is_high_priority();
    let mut waiting_since = None;
    let mut _priority_waiter = None;
    let acquired = loop {
        let limit = read_limit(slots_dir)?;
        if limit == 0 {
            break None;
        }
        if let Some(slot) = try_acquire(slots_dir, limit, high_priority)? {
            break Some((slot, limit));
        }
        if high_priority && _priority_waiter.is_none() {
            _priority_waiter = PriorityWaiterGuard::register(slots_dir);
        }
        if waiting_since.is_none() {
            eprintln!(
                "[roger] Waiting for a build slot ({limit} of {limit} in use by other threads)..."
            );
            waiting_since = Some(Instant::now());
        }
        std::thread::sleep(POLL);
    };
    drop(_priority_waiter);
    if let Some(since) = waiting_since {
        eprintln!(
            "[roger] Starting after waiting {}s for a build slot",
            since.elapsed().as_secs()
        );
    }
    Ok(acquired)
}

fn try_acquire(slots_dir: &Path, limit: u32, high_priority: bool) -> Result<Option<File>, String> {
    if !high_priority && has_live_priority_waiters(slots_dir) {
        return Ok(None);
    }
    for index in 0..limit {
        let path = slots_dir.join(format!("slot-{index}"));
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(|e| format!("open {}: {e}", path.display()))?;
        // SAFETY: the descriptor belongs to `file`, which outlives the call.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(file));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::WouldBlock {
            return Err(format!("lock {}: {error}", path.display()));
        }
    }
    Ok(None)
}

fn run_in_slot(mut command: Command, tool: &str, limit: u32) -> i32 {
    command.env(HELD_ENV, "1");
    if tool == "cargo" && env::var_os(JOBS_ENV).is_none() {
        let cargo_home = env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .or_else(|| dirs::home_dir().map(|home| home.join(".cargo")));
        let cpus = std::thread::available_parallelism().map(|n| n.get());
        match (env::current_dir(), cpus) {
            (Ok(cwd), Ok(cpus)) => {
                if let Some(jobs) = cargo_jobs(&cwd, cargo_home.as_deref(), cpus, limit) {
                    command.env(JOBS_ENV, jobs.to_string());
                }
            }
            (Err(e), _) | (_, Err(e)) => eprintln!("[roger] cargo jobs are not limited: {e}"),
        }
    }

    forward_signals();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("[roger] cannot run {tool}: {e}");
            return 126;
        }
    };
    let pid = child.id() as libc::pid_t;
    CHILD.store(pid, Ordering::SeqCst);
    let pending = PENDING_SIGNAL.swap(0, Ordering::SeqCst);
    if pending != 0 {
        send_signal(pid, pending);
    }
    match child.wait() {
        Ok(status) => status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
            .unwrap_or(1),
        Err(e) => {
            eprintln!("[roger] lost track of {tool}: {e}");
            1
        }
    }
}

fn cargo_jobs(cwd: &Path, cargo_home: Option<&Path>, cpus: usize, limit: u32) -> Option<usize> {
    let configured = cwd
        .ancestors()
        .map(|dir| dir.join(".cargo"))
        .chain(cargo_home.map(Path::to_path_buf))
        .flat_map(|dir| [dir.join("config.toml"), dir.join("config")])
        .any(|file| fs::read_to_string(file).is_ok_and(|text| sets_jobs(&text)));
    (!configured).then(|| (cpus / limit.max(1) as usize).max(1))
}

fn sets_jobs(config: &str) -> bool {
    config.lines().any(|line| {
        line.split_once('=')
            .is_some_and(|(key, value)| match key.trim() {
                "jobs" | "build.jobs" => true,
                "build" => value.contains("jobs"),
                _ => false,
            })
    })
}

fn send_signal(pid: libc::pid_t, signal: libc::c_int) {
    // SAFETY: kill takes no pointers and is async-signal-safe.
    unsafe {
        libc::kill(pid, signal);
    }
}

extern "C" fn forward_signal(signal: libc::c_int) {
    match CHILD.load(Ordering::SeqCst) {
        0 => PENDING_SIGNAL.store(signal, Ordering::SeqCst),
        child => send_signal(child, signal),
    }
}

fn forward_signals() {
    let handler = forward_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: the handler only touches atomics and calls kill, both async-signal-safe.
        unsafe {
            if libc::signal(signal, handler) == libc::SIG_IGN {
                libc::signal(signal, libc::SIG_IGN);
            }
        }
    }
}

#[cfg(test)]
#[expect(clippy::unwrap_in_result, reason = "test helpers")]
mod tests {
    use super::*;
    use std::process::{Child, Stdio};

    const TEST_BIN_DIR: &str = "ROGER_SHIM_TEST_BIN_DIR";
    const TEST_TOOL: &str = "ROGER_SHIM_TEST_TOOL";
    const TEST_ARGS: &str = "ROGER_SHIM_TEST_ARGS";
    const HOLD: &str = r#": > "$DIR/started.$$"
i=0
while [ ! -e "$DIR/release" ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done"#;

    #[test]
    fn shim_process() {
        let (Some(bin_dir), Ok(tool)) = (env::var_os(TEST_BIN_DIR), env::var(TEST_TOOL)) else {
            return;
        };
        let args: Vec<OsString> = env::var(TEST_ARGS)
            .unwrap()
            .split_whitespace()
            .map(OsString::from)
            .collect();
        std::process::exit(run_shim(Path::new(&bin_dir), &tool, &args));
    }

    struct Sandbox {
        root: PathBuf,
        bin: PathBuf,
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::write(self.root.join("release"), "");
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    impl Sandbox {
        fn new(limit: u32) -> Self {
            let root = env::temp_dir().join(format!("roger slots {}", uuid::Uuid::new_v4()));
            fs::create_dir_all(root.join("tools")).unwrap();
            let backend = root.join("fake backend's binary");
            let script = format!(
                r#"#!/bin/sh
export {TEST_BIN_DIR}="$2" {TEST_TOOL}="$3"
shift 3
{TEST_ARGS}="$*" exec {} --exact build_slots::tests::shim_process --nocapture
"#,
                sh_quote(&env::current_exe().unwrap()).unwrap()
            );
            write_atomic(&backend, &script, 0o755).unwrap();
            let bin = write_shims(&root.join("data"), &backend, limit).unwrap();
            Self { root, bin }
        }

        fn tool(&self, dir: &str, name: &str, body: &str) {
            let dir = self.root.join(dir);
            fs::create_dir_all(&dir).unwrap();
            let script = format!("#!/bin/sh\nDIR={}\n{body}\n", sh_quote(&self.root).unwrap());
            write_atomic(&dir.join(name), &script, 0o755).unwrap();
        }

        fn command(&self, tool: &str, args: &[&str], dirs: &[PathBuf]) -> Command {
            let mut path = vec![self.bin.clone()];
            path.extend_from_slice(dirs);
            path.extend([
                self.root.join("tools"),
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
            ]);
            let mut command = Command::new(self.bin.join(tool));
            command
                .args(args)
                .current_dir(&self.root)
                .env("PATH", env::join_paths(path).unwrap())
                .env("CARGO_HOME", self.root.join("cargo-home"))
                .env_remove(HELD_ENV)
                .env_remove(HOPS_ENV)
                .env_remove(JOBS_ENV)
                .stdin(Stdio::null())
                .stdout(Stdio::null());
            command
        }

        fn spawn(&self, log: &str, tool: &str, args: &[&str]) -> Child {
            self.command(tool, args, &[])
                .stderr(File::create(self.root.join(log)).unwrap())
                .spawn()
                .unwrap()
        }

        fn run(&self, tool: &str, args: &[&str]) -> (Option<i32>, String) {
            let output = self
                .command(tool, args, &[])
                .stderr(Stdio::piped())
                .output()
                .unwrap();
            (
                output.status.code(),
                String::from_utf8_lossy(&output.stderr).into_owned(),
            )
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.root.join(name)).unwrap_or_default()
        }

        fn started(&self) -> usize {
            fs::read_dir(&self.root)
                .unwrap()
                .filter(|e| {
                    let name = e.as_ref().unwrap().file_name();
                    name.to_string_lossy().starts_with("started.")
                })
                .count()
        }
    }

    fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn exit_code(child: &mut Child) -> Option<i32> {
        let mut status = None;
        wait_until("the command to exit", || {
            status = child.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap().code()
    }

    #[test]
    fn classifies_heavy_commands() {
        let cases = [
            ("cargo", "build", true),
            ("cargo", "b --release", true),
            ("cargo", "test -- --help", true),
            ("cargo", "t", true),
            ("cargo", "check --tests", true),
            ("cargo", "c", true),
            ("cargo", "+nightly clippy", true),
            ("cargo", "-v --config build.x=1 --color never build", true),
            ("cargo", "-Z unstable-options -C backend build", true),
            ("cargo", "nextest run", true),
            ("cargo", "bench", true),
            ("cargo", "doc", true),
            ("cargo", "rustc", true),
            ("cargo", "run", false),
            ("cargo", "run -- build", false),
            ("cargo", "--version", false),
            ("cargo", "-V", false),
            ("cargo", "--help", false),
            ("cargo", "build --help", false),
            ("cargo", "help build", false),
            ("cargo", "install ripgrep", false),
            ("cargo", "metadata", false),
            ("cargo", "", false),
            ("bun", "test", true),
            ("bun", "test src/a.test.ts", true),
            ("bun", "test --watch", false),
            ("bun", "--watch test", false),
            ("bun", "test -w", false),
            ("bun", "run build", true),
            ("bun", "run build:web", true),
            ("bun", "run --cwd web build", true),
            ("bun", "--cwd web run build", true),
            ("bun", "--cwd=web run lint", true),
            ("bun", "--filter x run typecheck", true),
            ("bun", "lint", true),
            ("bun", "check", true),
            ("bun", "build:web", true),
            ("bun", "build ./index.ts --outdir dist", false),
            ("bun", "--filter web build", true),
            ("bun", "run dev", false),
            ("bun", "run dev --test", false),
            ("bun", "run build:dev", false),
            ("bun", "run test:watch", false),
            ("bun", "run start", false),
            ("bun", "run", false),
            ("bun", "install", false),
            ("bun", "add test", false),
            ("bun", "index.ts", false),
            ("bun", "run checkout", false),
            ("bun", "--version", false),
            ("npm", "test", true),
            ("npm", "t", true),
            ("npm", "run test_unit", true),
            ("npm", "run e2e", true),
            ("npm", "run package:mac", true),
            ("npm", "--prefix web run build", true),
            ("npm", "run -w packages/a build", true),
            ("npm", "run build -w packages/a", true),
            ("npm", "test -w packages/a", true),
            ("npm", "test -- -w", false),
            ("npm", "test -- --watchAll", false),
            ("npm", "test -- --watchAll=false", true),
            ("npm", "start", false),
            ("npm", "install", false),
            ("npm", "ci", false),
            ("npm", "build", false),
            ("pnpm", "test", true),
            ("pnpm", "build", true),
            ("pnpm", "-C web build", true),
            ("pnpm", "--filter x build", true),
            ("pnpm", "-r run build", true),
            ("pnpm", "-w test", true),
            ("pnpm", "test -w", false),
            ("pnpm", "dev", false),
            ("pnpm", "add -D vitest", false),
            ("pnpm", "exec vite", false),
            ("node", "test", false),
        ];
        for (tool, line, heavy) in cases {
            let args: Vec<OsString> = line.split_whitespace().map(OsString::from).collect();
            assert_eq!(is_heavy(tool, &args), heavy, "{tool} {line}");
        }
    }

    #[test]
    fn only_as_many_heavy_commands_as_slots_run_at_once() {
        let sandbox = Sandbox::new(2);
        sandbox.tool("tools", "cargo", HOLD);
        let logs = ["a.log", "b.log", "c.log"];
        let mut children = logs.map(|log| sandbox.spawn(log, "cargo", &["build"]));
        let waiting = "[roger] Waiting for a build slot (2 of 2 in use by other threads)...";
        wait_until("two to start and one to queue", || {
            sandbox.started() == 2 && logs.iter().any(|log| sandbox.read(log).contains(waiting))
        });
        std::thread::sleep(POLL * 2);
        assert_eq!(sandbox.started(), 2);

        fs::write(sandbox.root.join("release"), "").unwrap();
        for child in &mut children {
            assert_eq!(exit_code(child), Some(0));
        }
        assert_eq!(sandbox.started(), 3);
        let output: String = logs.iter().map(|log| sandbox.read(log)).collect();
        assert_eq!(output.matches("Waiting for a build slot").count(), 1);
        assert_eq!(output.matches("Starting after waiting").count(), 1);
    }

    #[test]
    fn a_killed_holder_frees_its_slot() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", HOLD);
        let mut holder = sandbox.spawn("a.log", "cargo", &["build"]);
        wait_until("the holder to start", || sandbox.started() == 1);
        let mut waiter = sandbox.spawn("b.log", "cargo", &["test"]);
        wait_until("the second to queue", || {
            sandbox.read("b.log").contains("Waiting")
        });

        holder.kill().unwrap();
        holder.wait().unwrap();
        wait_until("the second to start", || sandbox.started() == 2);
        fs::write(sandbox.root.join("release"), "").unwrap();
        assert_eq!(exit_code(&mut waiter), Some(0));
    }

    #[test]
    fn a_new_limit_reaches_commands_already_waiting() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", HOLD);
        let mut holder = sandbox.spawn("a.log", "cargo", &["build"]);
        wait_until("the holder to start", || sandbox.started() == 1);
        let mut waiter = sandbox.spawn("b.log", "cargo", &["build"]);
        wait_until("the second to queue", || {
            sandbox.read("b.log").contains("Waiting")
        });

        write_limit(sandbox.bin.parent().unwrap(), 2).unwrap();
        wait_until("the second to start", || sandbox.started() == 2);
        fs::write(sandbox.root.join("release"), "").unwrap();
        assert_eq!(exit_code(&mut holder), Some(0));
        assert_eq!(exit_code(&mut waiter), Some(0));
    }

    #[test]
    fn nested_commands_run_under_the_outer_slot() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", "bun run build");
        sandbox.tool(
            "tools",
            "bun",
            r#"echo "$ROGER_BUILD_SLOT $*" > "$DIR/nested""#,
        );
        let (code, stderr) = sandbox.run("cargo", &["build"]);
        assert_eq!(code, Some(0), "{stderr}");
        assert!(!stderr.contains("Waiting"), "{stderr}");
        assert_eq!(sandbox.read("nested"), "1 run build\n");
    }

    #[test]
    fn light_commands_take_no_slot_and_heavy_cargo_gets_a_job_share() {
        let sandbox = Sandbox::new(2);
        sandbox.tool(
            "tools",
            "cargo",
            r#"echo "${ROGER_BUILD_SLOT:-none} ${CARGO_BUILD_JOBS:-none}" > "$DIR/$1""#,
        );
        assert_eq!(sandbox.run("cargo", &["run"]).0, Some(0));
        assert_eq!(sandbox.run("cargo", &["build"]).0, Some(0));
        let cpus = std::thread::available_parallelism().unwrap().get();
        assert_eq!(sandbox.read("run"), "none none\n");
        assert_eq!(sandbox.read("build"), format!("1 {}\n", (cpus / 2).max(1)));

        write_limit(sandbox.bin.parent().unwrap(), 0).unwrap();
        assert_eq!(sandbox.run("cargo", &["build"]).0, Some(0));
        assert_eq!(sandbox.read("build"), "none none\n");
    }

    #[test]
    fn a_broken_limit_file_runs_the_command_without_a_slot() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", "exit 3");
        fs::write(sandbox.bin.parent().unwrap().join("limit"), "many").unwrap();
        let (code, stderr) = sandbox.run("cargo", &["build"]);
        assert_eq!(code, Some(3));
        assert!(stderr.contains("Build slots unavailable"), "{stderr}");
    }

    #[test]
    fn exit_codes_pass_through() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", "exit 7");
        sandbox.tool("tools", "npm", "kill -TERM $$");
        assert_eq!(sandbox.run("cargo", &["build"]).0, Some(7));
        assert_eq!(sandbox.run("cargo", &["run"]).0, Some(7));
        assert_eq!(sandbox.run("npm", &["test"]).0, Some(143));
    }

    #[test]
    fn signals_reach_the_running_command() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", &format!("trap 'exit 5' TERM\n{HOLD}"));
        let mut child = sandbox.spawn("a.log", "cargo", &["build"]);
        wait_until("the command to start", || sandbox.started() == 1);
        send_signal(child.id() as libc::pid_t, libc::SIGTERM);
        assert_eq!(exit_code(&mut child), Some(5));
    }

    #[test]
    fn scripts_run_the_tool_themselves_without_the_backend() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", r#"echo "$*" > "$DIR/ran"; exit 4"#);
        write_shims(
            &sandbox.root.join("data"),
            &sandbox.root.join("missing backend"),
            1,
        )
        .unwrap();
        assert_eq!(sandbox.run("cargo", &["build", "--release"]).0, Some(4));
        assert_eq!(sandbox.read("ran"), "build --release\n");
        let (code, stderr) = sandbox.run("pnpm", &["build"]);
        assert_eq!(code, Some(127));
        assert!(stderr.contains("pnpm: command not found"), "{stderr}");
    }

    #[test]
    fn a_shim_never_runs_a_shim() {
        let sandbox = Sandbox::new(1);
        sandbox.tool("tools", "cargo", "exit 6");
        let outer = write_shims(
            &sandbox.root.join("outer"),
            &sandbox.root.join("fake backend's binary"),
            1,
        )
        .unwrap();
        let run = |args: &[&str]| {
            sandbox
                .command("cargo", args, std::slice::from_ref(&outer))
                .status()
                .unwrap()
                .code()
        };
        assert_eq!(run(&["build"]), Some(6));
        assert_eq!(run(&["run"]), Some(6));
        for data_dir in ["data", "outer"] {
            write_shims(
                &sandbox.root.join(data_dir),
                &sandbox.root.join("missing backend"),
                1,
            )
            .unwrap();
        }
        assert_eq!(run(&["build"]), Some(6));
    }

    #[test]
    fn a_tool_that_execs_back_into_the_shim_reaches_the_next_one() {
        let sandbox = Sandbox::new(1);
        sandbox.tool(
            "manager",
            "cargo",
            &format!(
                r#"exec {} "$@""#,
                sh_quote(&sandbox.bin.join("cargo")).unwrap()
            ),
        );
        sandbox.tool("tools", "cargo", "exit 8");
        let manager = sandbox.root.join("manager");
        for args in [["build"], ["run"]] {
            let mut child = sandbox
                .command("cargo", &args, std::slice::from_ref(&manager))
                .spawn()
                .unwrap();
            assert_eq!(exit_code(&mut child), Some(8), "{args:?}");
        }
    }

    #[test]
    fn shims_go_first_on_path_once() {
        let shims = Path::new("/data dir/build-slots/bin");
        let path = |base: &str| path_with_shims(shims, Some(base.into()));
        assert_eq!(path("/a:/b"), "/data dir/build-slots/bin:/a:/b");
        assert_eq!(
            path("/data dir/build-slots/bin:/a"),
            "/data dir/build-slots/bin:/a"
        );
        assert_eq!(path(""), "/data dir/build-slots/bin");
        assert_eq!(path_with_shims(shims, None), "/data dir/build-slots/bin");
    }

    #[test]
    fn a_configured_job_count_is_left_alone() {
        let sandbox = Sandbox::new(1);
        let project = sandbox.root.join("project");
        let nested = project.join("src");
        let home = sandbox.root.join("cargo-home");
        fs::create_dir_all(project.join(".cargo")).unwrap();
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&home).unwrap();
        let jobs = || cargo_jobs(&nested, Some(&home), 14, 4);
        assert_eq!(jobs(), Some(3));
        assert_eq!(cargo_jobs(&nested, Some(&home), 2, 4), Some(1));

        fs::write(home.join("config"), "[build]\n# jobs = 2\n").unwrap();
        assert_eq!(jobs(), Some(3));
        fs::write(home.join("config"), "[build]\njobs = 2\n").unwrap();
        assert_eq!(jobs(), None);
        fs::remove_file(home.join("config")).unwrap();
        fs::write(project.join(".cargo/config.toml"), "build.jobs=2\n").unwrap();
        assert_eq!(jobs(), None);
    }

    #[test]
    fn turning_caps_off_means_unlimited() {
        let mut settings = AppSettings::default();
        assert_eq!(slot_limit(&settings), 2);
        assert_eq!(effective_slot_limit(&settings, false), 2);
        assert_eq!(effective_slot_limit(&settings, true), 1);
        settings.compute_caps_enabled = false;
        assert_eq!(slot_limit(&settings), 0);
        assert_eq!(effective_slot_limit(&settings, true), 0);
    }

    #[test]
    fn throttle_lowers_limit_to_one_and_restores_configured_limit() {
        let dir = env::temp_dir().join(format!("roger-slot-throttle-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let settings = AppSettings {
            compute_caps_enabled: true,
            compute_max_heavy_commands: 3,
            ..Default::default()
        };

        apply_throttled_limit(&dir, &settings, false);
        assert_eq!(read_current_limit(&dir), Some(3));

        apply_throttled_limit(&dir, &settings, true);
        assert_eq!(read_current_limit(&dir), Some(1));

        apply_throttled_limit(&dir, &settings, false);
        assert_eq!(read_current_limit(&dir), Some(3));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dead_priority_waiter_marker_is_pruned_and_does_not_block_normal_callers() {
        let slots_dir =
            env::temp_dir().join(format!("roger-slot-dead-waiter-{}", uuid::Uuid::new_v4()));
        let waiters_dir = slots_dir.join(PRIORITY_WAITERS_DIR);
        fs::create_dir_all(&waiters_dir).unwrap();

        let mut child = Command::new("/bin/sh").args(["-c", "true"]).spawn().unwrap();
        let dead_pid = child.id();
        let _ = child.wait().unwrap();

        let stale = waiters_dir.join(format!("{dead_pid}-0"));
        fs::write(&stale, "").unwrap();
        assert!(stale.exists());

        let slot = try_acquire(&slots_dir, 1, false).unwrap();
        assert!(slot.is_some());
        assert!(!stale.exists());

        drop(slot);
        let _ = fs::remove_dir_all(&slots_dir);
    }

    #[test]
    fn live_priority_waiter_blocks_normal_caller_while_high_priority_succeeds() {
        let slots_dir =
            env::temp_dir().join(format!("roger-slot-live-waiter-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&slots_dir).unwrap();

        let guard = PriorityWaiterGuard::register(&slots_dir).unwrap();
        assert!(guard.path.exists());

        assert!(try_acquire(&slots_dir, 1, false).unwrap().is_none());

        let high_slot = try_acquire(&slots_dir, 1, true).unwrap();
        assert!(high_slot.is_some());
        drop(high_slot);

        drop(guard);
        assert!(try_acquire(&slots_dir, 1, false).unwrap().is_some());

        let _ = fs::remove_dir_all(&slots_dir);
    }
}
