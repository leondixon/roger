use crate::locate::{augmented_path_os, find_executable_in_augmented_path};
use crate::providers;
use ring::digest::{digest, SHA256};
use roger_backend_models::models::AppSettings;
use roger_protocol::ToolId;
use serde_json::Value;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const CHECK_TIMEOUT: Duration = Duration::from_secs(10);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
#[cfg(target_os = "macos")]
const APPLE_INSTALLER_WAIT: Duration = Duration::from_secs(45 * 60);
const NODE_DIST: &str = "https://nodejs.org/dist";
const RUSTUP_INSTALLER: &str = "https://sh.rustup.rs";
const NEXTEST_LATEST: &str = "https://get.nexte.st/latest";
const GH_PACKAGES: &str = "https://cli.github.com/packages";
const GH_KEYRING: &str = "/etc/apt/keyrings/githubcli-archive-keyring.gpg";
const GH_SOURCES: &str = "/etc/apt/sources.list.d/github-cli.list";

pub const TOOLS_HELP: &str = "Usage:\n\
    \x20 roger-backend tools check                          Show which tools Roger needs are missing\n\
    \x20 roger-backend tools install [tool...] [--sign-in]  Install the missing ones\n\n\
    Tools: git, node, claude-code, github-cli, rust, cargo-nextest (default: all)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolCheck {
    Ready { version: String },
    Missing,
    Broken { reason: String },
}

impl ToolCheck {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

#[derive(Debug, Default)]
pub struct InstallReport {
    pub failed: Vec<(ToolId, String)>,
    pub sign_ins_left: Vec<ToolId>,
}

pub fn run_if_requested() -> Option<i32> {
    let mut args = std::env::args().skip(1);
    if args.next()? != "tools" {
        return None;
    }
    Some(run_cli(&args.collect::<Vec<_>>()))
}

fn run_cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("check") if args.len() == 1 => {
            let mut missing = false;
            for tool in ToolId::ALL {
                let check = check(tool);
                missing |= !check.is_ready();
                println!("{}", check_line(tool, &check));
            }
            i32::from(missing)
        }
        Some("install") => match parse_install(&args[1..]) {
            Ok((tools, sign_in)) => {
                let report = install_missing(&tools, sign_in);
                i32::from(!report.failed.is_empty())
            }
            Err(e) => {
                eprintln!("ERROR: {e}\n{TOOLS_HELP}");
                2
            }
        },
        Some("--help" | "-h" | "help") | None => {
            println!("{TOOLS_HELP}");
            0
        }
        Some(other) => {
            eprintln!("ERROR: Unknown tools subcommand '{other}'\n{TOOLS_HELP}");
            2
        }
    }
}

fn parse_install(args: &[String]) -> Result<(Vec<ToolId>, bool), String> {
    let mut tools = Vec::new();
    let mut sign_in = false;
    for arg in args {
        match arg.as_str() {
            "--sign-in" => sign_in = true,
            slug => tools.push(ToolId::parse(slug).ok_or_else(|| format!("Unknown tool '{slug}'"))?),
        }
    }
    if tools.is_empty() {
        tools = ToolId::ALL.to_vec();
    }
    Ok((tools, sign_in))
}

fn check_line(tool: ToolId, check: &ToolCheck) -> String {
    let name = tool.name();
    match check {
        ToolCheck::Ready { version } => format!("  {name:<14} ready ({version})"),
        ToolCheck::Missing => format!("  {name:<14} missing"),
        ToolCheck::Broken { reason } => format!("  {name:<14} not working: {reason}"),
    }
}

pub fn missing_tools() -> Vec<ToolId> {
    #[cfg(any(test, feature = "test-support"))]
    if stand_ins::dir().is_none() {
        return Vec::new();
    }
    ToolId::ALL
        .into_iter()
        .filter(|tool| !check(*tool).is_ready())
        .collect()
}

pub fn install_missing(tools: &[ToolId], sign_in: bool) -> InstallReport {
    let mut report = InstallReport::default();
    let wanted = |tool: ToolId| {
        tools.contains(&tool) || (tool == ToolId::Rust && tools.contains(&ToolId::CargoNextest))
    };
    for tool in ToolId::ALL.into_iter().filter(|tool| wanted(*tool)) {
        match ensure(tool, &report) {
            Ok(()) if tool.can_sign_in() && !is_signed_in(tool) => {
                if !sign_in {
                    report.sign_ins_left.push(tool);
                } else if let Err(e) = sign_in_to(tool) {
                    eprintln!("Could not sign in to {}: {e}", tool.name());
                    report.failed.push((tool, e));
                }
            }
            Ok(()) => {}
            Err(e) => {
                eprintln!("Could not install {}: {e}", tool.name());
                report.failed.push((tool, e));
            }
        }
    }
    report
}

fn ensure(tool: ToolId, report: &InstallReport) -> Result<(), String> {
    let before = check(tool);
    println!("{}", check_line(tool, &before));
    if before.is_ready() {
        return Ok(());
    }
    if tool == ToolId::CargoNextest && report.failed.iter().any(|(t, _)| *t == ToolId::Rust) {
        return Err("it needs Rust, which could not be installed".to_string());
    }
    println!("Installing {}...", tool.name());
    run_recipe(tool)?;
    let after = check(tool);
    println!("{}", check_line(tool, &after));
    match after {
        ToolCheck::Ready { .. } => Ok(()),
        ToolCheck::Missing => Err("the installer finished, but Roger can't find it".to_string()),
        ToolCheck::Broken { reason } => Err(format!("it was installed but does not run: {reason}")),
    }
}

pub fn check(tool: ToolId) -> ToolCheck {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(dir) = stand_ins::dir() {
        return version_check(Some(dir.join(tool.slug())).filter(|p| p.is_file()), &[]);
    }
    match tool {
        ToolId::Git => {
            #[cfg(target_os = "macos")]
            let bin = find_executable_in_augmented_path("git")
                .filter(|p| p != Path::new("/usr/bin/git") || has_command_line_tools());
            #[cfg(not(target_os = "macos"))]
            let bin = find_executable_in_augmented_path("git");
            version_check(bin, &["--version"])
        }
        ToolId::Node => {
            let node = version_check(find_executable_in_augmented_path("node"), &["--version"]);
            if node.is_ready() && find_executable_in_augmented_path("npx").is_none() {
                return ToolCheck::Broken {
                    reason: "npx was not found next to it".to_string(),
                };
            }
            node
        }
        ToolId::ClaudeCode => version_check(
            providers::resolve_claude_cli(&AppSettings::default()),
            &["--version"],
        ),
        ToolId::GithubCli => version_check(find_executable_in_augmented_path("gh"), &["--version"]),
        ToolId::Rust => {
            let cargo = version_check(find_executable_in_augmented_path("cargo"), &["--version"]);
            if cargo.is_ready() && !has_linker() {
                return ToolCheck::Broken {
                    reason: "no C compiler was found to link programs with".to_string(),
                };
            }
            cargo
        }
        ToolId::CargoNextest => version_check(
            find_executable_in_augmented_path("cargo-nextest"),
            &["nextest", "--version"],
        ),
        ToolId::Unknown => ToolCheck::Missing,
    }
}

#[cfg(target_os = "macos")]
fn has_command_line_tools() -> bool {
    output_of(Command::new("/usr/bin/xcode-select").arg("-p")).is_ok()
}

fn has_linker() -> bool {
    #[cfg(target_os = "macos")]
    return has_command_line_tools();
    #[cfg(not(target_os = "macos"))]
    find_executable_in_augmented_path("cc").is_some()
}

fn version_check(bin: Option<PathBuf>, args: &[&str]) -> ToolCheck {
    let Some(bin) = bin else {
        return ToolCheck::Missing;
    };
    match output_of(Command::new(&bin).args(args)) {
        Ok(text) => ToolCheck::Ready {
            version: text.lines().next().unwrap_or_default().trim().to_string(),
        },
        Err(reason) => ToolCheck::Broken { reason },
    }
}

fn output_of(cmd: &mut Command) -> Result<String, String> {
    let mut child = cmd
        .env("PATH", augmented_path_os())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > CHECK_TIMEOUT {
            child.kill().map_err(|e| e.to_string())?;
            child.wait().map_err(|e| e.to_string())?;
            return Err("it did not answer in time".to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut out = String::new();
    let mut err = String::new();
    if let Some(mut pipe) = child.stdout.take() {
        pipe.read_to_string(&mut out).map_err(|e| e.to_string())?;
    }
    if status.success() {
        return Ok(out);
    }
    if let Some(mut pipe) = child.stderr.take() {
        pipe.read_to_string(&mut err).map_err(|e| e.to_string())?;
    }
    let last = err.lines().rev().find(|l| !l.trim().is_empty());
    Err(last.map_or_else(|| status.to_string(), |l| l.trim().to_string()))
}

fn run_shown(cmd: &mut Command) -> Result<(), String> {
    let words: Vec<_> = std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    println!("$ {}", words.join(" "));
    let status = cmd
        .env("PATH", augmented_path_os())
        .status()
        .map_err(|e| format!("{} could not start: {e}", words[0]))?;
    if status.success() {
        return Ok(());
    }
    Err(format!("{} stopped with {status}", words[0]))
}

fn run_as_root(args: &[&str]) -> Result<(), String> {
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    if unsafe { libc::geteuid() } == 0 {
        return run_shown(Command::new(args[0]).args(&args[1..]));
    }
    if !std::io::stdin().is_terminal() {
        return Err(format!(
            "this step needs an administrator password. Run it in a terminal: sudo {}",
            args.join(" ")
        ));
    }
    run_shown(Command::new("sudo").args(args))
}

#[derive(Clone, Copy)]
enum PackageManager {
    Apt,
    Dnf,
    Pacman,
}

impl PackageManager {
    fn find() -> Option<Self> {
        [
            ("apt-get", Self::Apt),
            ("dnf", Self::Dnf),
            ("pacman", Self::Pacman),
        ]
        .into_iter()
        .find(|(bin, _)| find_executable_in_augmented_path(bin).is_some())
        .map(|(_, manager)| manager)
    }

    fn install(self, package: &str) -> Result<(), String> {
        match self {
            Self::Apt => {
                run_as_root(&["apt-get", "update"])?;
                run_as_root(&["apt-get", "install", "-y", package])
            }
            Self::Dnf => run_as_root(&["dnf", "install", "-y", package]),
            Self::Pacman => run_as_root(&["pacman", "-S", "--needed", "--noconfirm", package]),
        }
    }
}

fn install_package(what: &str, apt: &str, dnf: &str, pacman: &str) -> Result<(), String> {
    let manager = PackageManager::find()
        .ok_or_else(|| format!("install {what} with this system's package manager, then try again"))?;
    manager.install(match manager {
        PackageManager::Apt => apt,
        PackageManager::Dnf => dnf,
        PackageManager::Pacman => pacman,
    })
}

fn run_recipe(tool: ToolId) -> Result<(), String> {
    #[cfg(any(test, feature = "test-support"))]
    {
        // why: a test that forgets its stand-ins would otherwise install real software.
        let dir = stand_ins::dir().ok_or("tests can't install real tools")?;
        run_shown(&mut Command::new(dir.join(format!("install-{}", tool.slug()))))
    }
    #[cfg(not(any(test, feature = "test-support")))]
    match tool {
        ToolId::Git => install_git(),
        ToolId::Node => install_node(),
        ToolId::ClaudeCode => install_claude_code(),
        ToolId::GithubCli => install_github_cli(),
        ToolId::Rust => install_rust(),
        ToolId::CargoNextest => install_nextest(),
        ToolId::Unknown => Err("Roger doesn't know this tool".to_string()),
    }
}

#[cfg_attr(
    any(test, feature = "test-support"),
    expect(dead_code, reason = "tests run stand-in installers instead")
)]
mod recipes {
    use super::*;

    #[cfg(target_os = "macos")]
    pub fn install_command_line_tools() -> Result<(), String> {
        if has_command_line_tools() {
            return Ok(());
        }
        let asked = Command::new("/usr/bin/xcode-select")
            .arg("--install")
            .status()
            .map_err(|e| format!("xcode-select could not start: {e}"))?;
        println!("Finish the install in Apple's window on this Mac. Roger waits for it ({asked}).");
        let started = Instant::now();
        while !has_command_line_tools() {
            if started.elapsed() > APPLE_INSTALLER_WAIT {
                return Err("Apple's Command Line Tools were not installed in time".to_string());
            }
            std::thread::sleep(Duration::from_secs(3));
        }
        Ok(())
    }

    pub fn install_git() -> Result<(), String> {
        #[cfg(target_os = "macos")]
        return install_command_line_tools();
        #[cfg(not(target_os = "macos"))]
        install_package("Git", "git", "git", "git")
    }

    pub fn install_claude_code() -> Result<(), String> {
        run_script("bash", "https://claude.ai/install.sh", &[])
    }

    pub fn install_rust() -> Result<(), String> {
        if !has_linker() {
            #[cfg(target_os = "macos")]
            install_command_line_tools()?;
            #[cfg(not(target_os = "macos"))]
            install_package("a C compiler", "build-essential", "gcc", "gcc")?;
        }
        if output_of(Command::new("cargo").arg("--version")).is_ok() {
            return Ok(());
        }
        run_script("sh", RUSTUP_INSTALLER, &["-y"])
    }

    pub fn install_github_cli() -> Result<(), String> {
        if let Some(brew) = crate::setup::find_brew() {
            return brew_install(&brew, "gh");
        }
        if !matches!(PackageManager::find(), Some(PackageManager::Apt)) {
            return install_package("the GitHub CLI", "gh", "gh", "github-cli");
        }
        let arch = output_of(Command::new("dpkg").arg("--print-architecture"))?;
        let dir = scratch_dir("github-cli")?;
        let key = dir.join("keyring.gpg");
        let list = dir.join("github-cli.list");
        write(&key, &download(&format!("{GH_PACKAGES}/githubcli-archive-keyring.gpg"))?)?;
        let source = format!(
            "deb [arch={} signed-by={GH_KEYRING}] {GH_PACKAGES} stable main\n",
            arch.trim()
        );
        write(&list, source.as_bytes())?;
        run_as_root(&["mkdir", "-p", "-m", "755", "/etc/apt/keyrings"])?;
        run_as_root(&["install", "-m", "644", &key.to_string_lossy(), GH_KEYRING])?;
        run_as_root(&["install", "-m", "644", &list.to_string_lossy(), GH_SOURCES])?;
        remove_dir(&dir)?;
        PackageManager::Apt.install("gh")
    }

    pub fn install_node() -> Result<(), String> {
        if let Some(brew) = crate::setup::find_brew() {
            return brew_install(&brew, "node");
        }
        let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("linux", "x86_64") => "linux-x64",
            ("linux", "aarch64") => "linux-arm64",
            ("macos", "x86_64") => "darwin-x64",
            ("macos", "aarch64") => "darwin-arm64",
            (os, arch) => {
                return Err(format!(
                    "Node.js has no official build for {os} on {arch}. Install it by hand, then try again"
                ))
            }
        };
        let index: Value = serde_json::from_slice(&download(&format!("{NODE_DIST}/index.json"))?)
            .map_err(|e| format!("nodejs.org sent an unreadable list of versions: {e}"))?;
        let version = newest_lts(&index).ok_or("nodejs.org lists no long-term support version")?;
        let file = format!("node-{version}-{platform}.tar.gz");
        let sums = download_text(&format!("{NODE_DIST}/{version}/SHASUMS256.txt"))?;
        let archive = download(&format!("{NODE_DIST}/{version}/{file}"))?;
        verify_sha256(&archive, &sums, &file)?;

        let home = home()?;
        let target = home.join(".local/share/roger/node").join(&version);
        if target.exists() {
            remove_dir(&target)?;
        }
        create_dir(&target)?;
        let packed = target.join(&file);
        write(&packed, &archive)?;
        run_shown(
            Command::new("tar")
                .args(["--strip-components", "1", "-xzf"])
                .arg(&packed)
                .arg("-C")
                .arg(&target),
        )?;
        std::fs::remove_file(&packed).map_err(|e| format!("remove {}: {e}", packed.display()))?;

        let bin = home.join(".local/bin");
        create_dir(&bin)?;
        for name in ["node", "npm", "npx"] {
            link(&target.join("bin").join(name), &bin.join(name))?;
        }
        let node = target.join("bin/node");
        match output_of(Command::new(&node).arg("--version")) {
            Err(e) if e.contains("libatomic") => {
                install_package("libatomic", "libatomic1", "libatomic", "gcc-libs")
            }
            _ => Ok(()),
        }
    }

    pub fn install_nextest() -> Result<(), String> {
        let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("macos", _) => "mac",
            ("linux", "x86_64") => "linux",
            ("linux", "aarch64") => "linux-arm",
            (os, arch) => {
                return Err(format!(
                    "cargo nextest has no ready-made build for {os} on {arch}. Run `cargo install cargo-nextest --locked`"
                ))
            }
        };
        let release = redirect_of(&format!("{NEXTEST_LATEST}/{platform}"))?;
        let name = release
            .rsplit('/')
            .next()
            .and_then(|file| file.strip_suffix(".tar.gz"))
            .ok_or_else(|| format!("cargo nextest's download moved to an unknown file: {release}"))?;
        let sums = download_text(&format!("{}.sha256", release.trim_end_matches(".tar.gz")))?;
        let archive = download(&release)?;
        verify_sha256(&archive, &sums, &format!("{name}.tar.gz"))?;

        let bin = std::env::var_os("CARGO_HOME")
            .map(PathBuf::from)
            .map_or_else(|| home().map(|h| h.join(".cargo")), Ok)?
            .join("bin");
        create_dir(&bin)?;
        let dir = scratch_dir("cargo-nextest")?;
        let packed = dir.join("cargo-nextest.tar.gz");
        write(&packed, &archive)?;
        run_shown(
            Command::new("tar")
                .arg("-xzf")
                .arg(&packed)
                .arg("-C")
                .arg(&bin)
                .arg("cargo-nextest"),
        )?;
        remove_dir(&dir)
    }

    fn brew_install(brew: &Path, formula: &str) -> Result<(), String> {
        run_shown(
            Command::new(brew)
                .args(["install", formula])
                .env("HOMEBREW_NO_AUTO_UPDATE", "1"),
        )
    }

    fn run_script(shell: &str, url: &str, args: &[&str]) -> Result<(), String> {
        let dir = scratch_dir("installer")?;
        let script = dir.join("install.sh");
        write(&script, &download(url)?)?;
        println!("Running the installer from {url}");
        let ran = run_shown(Command::new(shell).arg(&script).args(args));
        remove_dir(&dir)?;
        ran
    }

    fn link(from: &Path, to: &Path) -> Result<(), String> {
        match std::fs::symlink_metadata(to) {
            Ok(meta) if meta.is_symlink() => {
                std::fs::remove_file(to).map_err(|e| format!("replace {}: {e}", to.display()))?;
            }
            Ok(_) => {
                return Err(format!(
                    "{} is in the way. Move it, then try again",
                    to.display()
                ))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("read {}: {e}", to.display())),
        }
        std::os::unix::fs::symlink(from, to).map_err(|e| format!("link {}: {e}", to.display()))
    }

    fn home() -> Result<PathBuf, String> {
        dirs::home_dir().ok_or_else(|| "this account has no home folder".to_string())
    }

    fn scratch_dir(label: &str) -> Result<PathBuf, String> {
        let dir = std::env::temp_dir().join(format!("roger-{label}-{}", uuid::Uuid::new_v4()));
        create_dir(&dir)?;
        Ok(dir)
    }

    fn create_dir(dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))
    }

    fn remove_dir(dir: &Path) -> Result<(), String> {
        std::fs::remove_dir_all(dir).map_err(|e| format!("remove {}: {e}", dir.display()))
    }

    fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
        std::fs::write(path, bytes).map_err(|e| format!("write {}: {e}", path.display()))
    }
}

#[cfg(not(any(test, feature = "test-support")))]
use recipes::*;

fn newest_lts(index: &Value) -> Option<String> {
    index
        .as_array()?
        .iter()
        .find(|release| release["lts"].is_string())
        .and_then(|release| release["version"].as_str())
        .map(str::to_string)
}

fn verify_sha256(bytes: &[u8], sums: &str, file: &str) -> Result<(), String> {
    let expected = sums
        .lines()
        .filter_map(|line| line.split_once(char::is_whitespace))
        .find(|(_, name)| name.trim().trim_start_matches('*') == file)
        .map(|(sum, _)| sum)
        .ok_or_else(|| format!("no checksum was published for {file}"))?;
    let actual: String = digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if actual.eq_ignore_ascii_case(expected) {
        return Ok(());
    }
    Err(format!("{file} does not match its published checksum"))
}

fn fetch(url: &str, follow: bool) -> Result<(Option<String>, Vec<u8>), String> {
    let redirects = if follow {
        reqwest::redirect::Policy::default()
    } else {
        reqwest::redirect::Policy::none()
    };
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("could not start a download: {e}"))?
        .block_on(async {
            let response = reqwest::Client::builder()
                .user_agent("roger-backend")
                .timeout(DOWNLOAD_TIMEOUT)
                .redirect(redirects)
                .build()?
                .get(url)
                .send()
                .await?
                .error_for_status()?;
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .map(str::to_string);
            Ok((location, response.bytes().await?.to_vec()))
        })
        .map_err(|e: reqwest::Error| format!("could not download {url}: {e}"))
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    println!("Downloading {url}");
    fetch(url, true).map(|(_, bytes)| bytes)
}

fn download_text(url: &str) -> Result<String, String> {
    String::from_utf8(download(url)?).map_err(|e| format!("{url} is not text: {e}"))
}

fn redirect_of(url: &str) -> Result<String, String> {
    fetch(url, false)?
        .0
        .ok_or_else(|| format!("{url} did not point to a download"))
}

fn sign_in_program(tool: ToolId) -> Option<PathBuf> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(dir) = stand_ins::dir() {
        return Some(dir.join(tool.slug()));
    }
    match tool {
        ToolId::ClaudeCode => providers::resolve_claude_cli(&AppSettings::default()),
        ToolId::GithubCli => find_executable_in_augmented_path("gh"),
        _ => None,
    }
}

fn is_signed_in(tool: ToolId) -> bool {
    let Some(bin) = sign_in_program(tool) else {
        return false;
    };
    let mut cmd = Command::new(bin);
    providers::cli::use_claude_subscription(&mut cmd);
    let Ok(status) = output_of(cmd.args(["auth", "status"])) else {
        return false;
    };
    tool != ToolId::ClaudeCode
        || serde_json::from_str::<Value>(status.trim())
            .is_ok_and(|status| status["loggedIn"].as_bool() == Some(true))
}

fn sign_in_to(tool: ToolId) -> Result<(), String> {
    let name = tool.name();
    if !std::io::stdin().is_terminal() {
        return Err("signing in needs a terminal".to_string());
    }
    let bin = sign_in_program(tool).ok_or_else(|| format!("{name} was not found"))?;
    println!("Signing in to {name}...");
    let mut cmd = Command::new(bin);
    providers::cli::use_claude_subscription(&mut cmd);
    run_shown(cmd.args(["auth", "login"]))?;
    if is_signed_in(tool) {
        return Ok(());
    }
    Err(format!("{name} is still signed out"))
}

pub fn setup_step() {
    println!("Checking the tools Roger needs");
    let report = install_missing(&ToolId::ALL, false);
    for (tool, reason) in &report.failed {
        println!("  {} was not installed: {reason}", tool.name());
    }
    if !report.failed.is_empty() {
        println!("  Try again with: roger-backend tools install");
    }
    for tool in &report.sign_ins_left {
        println!(
            "  Sign in to {}: roger-backend tools install {} --sign-in",
            tool.name(),
            tool.slug()
        );
    }
}

pub fn install_program() -> Result<PathBuf, String> {
    #[cfg(any(test, feature = "test-support"))]
    {
        stand_ins::dir()
            .map(|dir| dir.join("roger-backend"))
            .ok_or_else(|| "tests can't install real tools".to_string())
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        let exe = std::env::current_exe().map_err(|e| format!("find the Roger program: {e}"))?;
        // why: Linux names a program replaced by an update "<path> (deleted)"; the new one is at <path>.
        let path = exe.to_string_lossy();
        Ok(path
            .strip_suffix(" (deleted)")
            .map_or_else(|| exe.clone(), PathBuf::from))
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod stand_ins {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    static DIR: Mutex<Option<PathBuf>> = Mutex::new(None);
    static IN_USE: Mutex<()> = Mutex::new(());

    pub struct StandIns {
        dir: PathBuf,
        _in_use: MutexGuard<'static, ()>,
    }

    impl StandIns {
        pub fn new() -> Self {
            let in_use = IN_USE.lock().unwrap_or_else(PoisonError::into_inner);
            let dir = std::env::temp_dir().join(format!("roger-tools-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create the stand-ins folder");
            *DIR.lock().unwrap_or_else(PoisonError::into_inner) = Some(dir.clone());
            Self {
                dir,
                _in_use: in_use,
            }
        }

        pub fn path(&self) -> &Path {
            &self.dir
        }

        pub fn script(&self, name: &str, body: &str) {
            let path = self.dir.join(name);
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write a stand-in");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .expect("make a stand-in runnable");
        }
    }

    impl Default for StandIns {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Drop for StandIns {
        fn drop(&mut self) {
            *DIR.lock().unwrap_or_else(PoisonError::into_inner) = None;
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    pub(super) fn dir() -> Option<PathBuf> {
        DIR.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_only_what_is_missing_and_carries_on_after_a_failure() {
        let tools = stand_ins::StandIns::new();
        let dir = tools.path().display().to_string();
        let working = format!("printf '#!/bin/sh\\necho 1.0\\n' > {dir}/NAME; chmod +x {dir}/NAME");
        tools.script("git", "echo 2.0");
        tools.script("install-git", &format!("touch {dir}/git-was-reinstalled"));
        tools.script("install-node", "echo no network >&2; exit 7");
        tools.script("install-claude-code", "true");
        tools.script("install-github-cli", &working.replace("NAME", "github-cli"));
        tools.script("install-rust", &working.replace("NAME", "rust"));
        tools.script(
            "install-cargo-nextest",
            &working.replace("NAME", "cargo-nextest").replace("echo 1.0", "exit 3"),
        );

        let report = install_missing(&ToolId::ALL, false);

        assert!(!tools.path().join("git-was-reinstalled").exists());
        let failed: Vec<_> = report.failed.iter().map(|(tool, _)| *tool).collect();
        assert_eq!(
            failed,
            [ToolId::Node, ToolId::ClaudeCode, ToolId::CargoNextest]
        );
        assert_eq!(missing_tools(), failed);
    }

    #[test]
    fn a_download_must_match_its_published_checksum() {
        let sums = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  a.tar.gz\n";
        assert_eq!(verify_sha256(b"abc", sums, "a.tar.gz"), Ok(()));
        assert!(verify_sha256(b"abd", sums, "a.tar.gz").is_err());
        assert!(verify_sha256(b"abc", sums, "b.tar.gz").is_err());
    }
}
