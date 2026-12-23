//! why: in these tests of the live side of sandboxes, everything that starts a process runs in
//! folders of its own, never in the real `roger-sandboxes`. The process tests run the built `roger-backend`: `cargo build` first.

use super::egress::EgressProxy;
use super::preview::{content_security_policy, inject_client};
use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A temp folder for sandbox roots, and a stand-in home folder outside it. The home must not be
/// under the temp folder, which the profile closes anyway, or blocking it would prove nothing.
struct Scratch {
    dir: PathBuf,
    home: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let unique = uuid::Uuid::new_v4().simple().to_string();
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("roger-sbx-test-{unique}"));
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        let home = exe
            .parent()
            .unwrap()
            .join(format!("sbx-test-home-{unique}"));
        fs::create_dir_all(&dir).unwrap();
        fs::create_dir_all(home.join("Library/Keychains")).unwrap();
        fs::write(home.join("Library/Keychains/marker"), "keep me").unwrap();
        Self { dir, home }
    }

    fn config(&self) -> LaunchConfig {
        LaunchConfig {
            roots: self.dir.join("roger-sandboxes"),
            home: self.home.clone(),
            backend_bin: built_backend(),
            dev_root: Some(self.dir.clone()),
            prebuilt_client_js: Some("window.roger = {};".into()),
            wait_for_demo_data: false,
            ready_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(30 * 60),
            watch_interval: Duration::from_millis(100),
        }
    }

    /// A stand-in backend that runs `body` as a shell script.
    fn script(&self, body: &str) -> LaunchConfig {
        use std::os::unix::fs::PermissionsExt;
        let path = self
            .dir
            .join(format!("backend-{}.sh", uuid::Uuid::new_v4().simple()));
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        LaunchConfig {
            backend_bin: path,
            ..self.config()
        }
    }

    fn marker_survives(&self) -> bool {
        fs::read_to_string(self.home.join("Library/Keychains/marker"))
            .is_ok_and(|text| text == "keep me")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for dir in [&self.dir, &self.home] {
            if let Err(e) = fs::remove_dir_all(dir) {
                eprintln!("could not remove {}: {e}", dir.display());
            }
        }
    }
}

fn built_backend() -> PathBuf {
    std::env::current_exe()
        .unwrap()
        .ancestors()
        .map(|dir| dir.join("roger-backend"))
        .find(|path| path.is_file())
        .expect("run `cargo build` before the sandbox process tests")
}

async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(60), async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

async fn settled(manager: &SandboxManager, id: &str) -> Sandbox {
    eventually("the sandbox has started or failed", || {
        manager
            .get(id)
            .is_none_or(|s| s.status != SandboxStatus::Starting)
    })
    .await;
    manager.get(id).expect("the sandbox is gone")
}

async fn start(manager: &SandboxManager, artifact_id: &str) -> Sandbox {
    let (sandbox, created) = manager
        .create(artifact_id, AppSettings::default())
        .await
        .unwrap();
    assert!(created);
    sandbox
}

async fn start_ready(manager: &SandboxManager, artifact_id: &str) -> (String, SandboxConnection) {
    let id = start(manager, artifact_id).await.id;
    let sandbox = settled(manager, &id).await;
    assert_eq!(sandbox.status, SandboxStatus::Ready, "{:?}", sandbox.error);
    let connection = manager.connection(&id, artifact_id).await.unwrap();
    (id, connection)
}

fn recorded_pid(root: &Path) -> Option<i32> {
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("sandbox.json")).ok()?).ok()?;
    record["pid"].as_i64()?.try_into().ok()
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// A process in a session of its own, so no tree walk or group signal from the sandbox reaches it.
struct Detached(std::process::Child);

impl Detached {
    fn sleep_in(dir: &Path) -> Self {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("sleep");
        command.arg("60").current_dir(dir);
        // SAFETY: `setsid` is async-signal-safe.
        unsafe {
            command.pre_exec(|| match libc::setsid() {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        Self(command.spawn().unwrap())
    }

    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }

    async fn assert_killed(mut self) {
        use std::os::unix::process::ExitStatusExt;
        eventually("the detached process is killed", || !self.running()).await;
        let status = self.0.wait().unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
    }
}

impl Drop for Detached {
    fn drop(&mut self) {
        // Already gone unless a test failed.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_sandbox_never_shows_its_port_or_token() {
    let json = serde_json::to_value(Sandbox {
        id: "sbx_1".into(),
        artifact_id: "oart_1".into(),
        status: SandboxStatus::Ready,
        error: None,
        model_available: true,
        created_at: "now".into(),
    })
    .unwrap();
    let mut keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "artifact_id",
            "created_at",
            "error",
            "id",
            "model_available",
            "status"
        ]
    );
    assert_eq!(json["status"], "ready");
}

fn connection_for(client_js: &str) -> SandboxConnection {
    SandboxConnection {
        port: 4111,
        token: "tok</script><!--".into(),
        client_js: client_js.into(),
    }
}

#[test]
fn the_client_goes_ahead_of_every_script_in_the_mockup() {
    let connection = connection_for("window.roger = 1;");
    let config = "<script>window.__ROGER_SANDBOX__=";
    for (before, after) in [
        (
            "<!doctype html>",
            "<html><head><script>mock()</script></head></html>",
        ),
        (
            "<!-- <head> -->\n<!DOCTYPE html>",
            "<html><script>mock()</script></html>",
        ),
        ("", "<script>mock()</script>"),
        ("\u{feff}", "<div></div>"),
    ] {
        let html = inject_client(&format!("{before}{after}"), &connection);
        assert!(html.starts_with(&format!("{before}{config}")), "{html}");
        assert!(
            html.ends_with(&format!("window.roger = 1;</script>{after}")),
            "{html}"
        );
    }
}

#[test]
fn the_injected_scripts_cannot_end_their_own_element() {
    let html = inject_client("", &connection_for("a('</SCRIPT>'); b('<!--'); c = 1 < 2;"));
    assert_eq!(html.matches("</script>").count(), 2, "{html}");
    assert_eq!(html.to_ascii_lowercase().matches("</script").count(), 2);
    assert!(!html.contains("<!--"), "{html}");
    assert!(html.contains(r"a('<\/SCRIPT>'); b('<\!--'); c = 1 < 2;"));
    assert!(html.contains(r#""token":"tok\u003c/script>\u003c!--""#));
    assert!(html.contains(r#""baseUrl":"http://127.0.0.1:4111""#));
}

#[test]
fn the_sandbox_preview_may_only_reach_its_sandbox() {
    let csp = content_security_policy(4111);
    assert!(
        csp.starts_with("sandbox allow-scripts; default-src 'none';"),
        "{csp}"
    );
    assert!(csp.contains("connect-src http://127.0.0.1:4111 ws://127.0.0.1:4111;"));
    assert!(!csp.contains("https:"), "{csp}");
    assert_eq!(
        csp.matches("http:").count(),
        csp.matches("http://127.0.0.1:4111").count()
    );
}

#[tokio::test]
async fn the_proxy_reaches_the_model_api_and_nothing_else() {
    let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_address = upstream.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = upstream.accept().await.unwrap();
        let mut bytes = [0u8; 4];
        stream.read_exact(&mut bytes).await.unwrap();
        stream.write_all(&bytes).await.unwrap();
    });
    let proxy = EgressProxy::start(Some(upstream_address)).await.unwrap();
    let port = proxy.port;
    let send = |head: String| async move {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(head.as_bytes()).await.unwrap();
        let mut reply = [0u8; 12];
        stream.read_exact(&mut reply).await.unwrap();
        (String::from_utf8_lossy(&reply).into_owned(), stream)
    };

    for target in [
        "CONNECT platform.claude.com:443",
        "CONNECT console.anthropic.com:443",
        "CONNECT mcp-proxy.anthropic.com:443",
        "CONNECT api.anthropic.com:80",
        "CONNECT api.anthropic.com.example.com:443",
        "CONNECT 127.0.0.1:47821",
        "GET http://api.anthropic.com/",
    ] {
        let (status, _) = send(format!("{target} HTTP/1.1\r\n\r\n")).await;
        assert_eq!(status, "HTTP/1.1 403", "{target}");
    }
    let oversized = format!(
        "CONNECT api.anthropic.com:443 HTTP/1.1\r\nX: {}\r\n\r\n",
        "a".repeat(9 * 1024)
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(oversized.as_bytes()).await.unwrap();
    let mut reply = Vec::new();
    // The proxy may reset the connection with the rest of the header unread.
    let _ = stream.read_to_end(&mut reply).await;
    assert!(!reply.starts_with(b"HTTP/1.1 200"));

    // Bytes sent along with the request head are passed on too.
    let (status, mut tunnel) =
        send("CONNECT api.anthropic.com:443 HTTP/1.1\r\n\r\nping".into()).await;
    assert_eq!(status, "HTTP/1.1 200");
    let mut rest = Vec::new();
    tunnel.read_to_end(&mut rest).await.unwrap();
    assert!(rest.ends_with(b"ping"), "{rest:?}");

    drop(proxy);
    eventually("the proxy stops listening", || {
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err()
    })
    .await;
}

#[cfg(target_os = "macos")]
mod macos {
    use super::super::launch::{sandbox_command, Instance};
    use super::super::profile::{Profile, Readable, SANDBOX_EXEC};
    use super::super::record::{clear_leftovers, Record};
    use super::super::tools::AgentTools;
    use super::*;
    use crate::coordination::orchestrator::store;
    use crate::http::AppState;
    use crate::runtime::process_tree;
    use serde_json::{json, Value};
    use std::sync::Arc;

    /// Runs a shell command under `profile`, from inside `root`.
    fn inside(root: &Path, profile: &str, command: &str) -> std::process::Output {
        let path = root.join("profile.sb");
        fs::write(&path, profile).unwrap();
        std::process::Command::new(SANDBOX_EXEC)
            .arg("-f")
            .arg(path)
            .args(["/bin/sh", "-c", command])
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .current_dir(root)
            .output()
            .unwrap()
    }

    fn quoted(path: &Path) -> String {
        format!("'{}'", path.display())
    }

    fn listener() -> (std::net::TcpListener, u16) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        (listener, port)
    }

    #[test]
    fn the_profile_keeps_a_process_to_itself() {
        let scratch = Scratch::new();
        let roots = scratch.dir.join("roger-sandboxes");
        let root = roots.join("sbx_mine");
        let other = roots.join("sbx_other");
        let tool = scratch.home.join("tool");
        let secret = scratch.home.join("secret");
        let outside = scratch.dir.join("outside");
        for dir in [&root, &other] {
            fs::create_dir_all(dir).unwrap();
        }
        for (path, text) in [
            (&tool, "tool"),
            (&secret, "secret"),
            (&outside, "outside"),
            (&other.join("data"), "other"),
            (&root.join("sandbox.json"), "{}"),
            (&root.join("mine"), "mine"),
        ] {
            fs::write(path, text).unwrap();
        }
        let (_own, port) = listener();
        let (_proxy, proxy_port) = listener();
        let (_blocked, blocked_port) = listener();
        let readable = [Readable::File(tool.clone())];
        let profile = Profile {
            root: &root,
            roots: &roots,
            home: &scratch.home,
            temp: &std::env::temp_dir().canonicalize().unwrap(),
            readable: &readable,
            port,
            proxy_port,
        }
        .render()
        .unwrap();
        let succeeds = |command: &str| inside(&root, &profile, command).status.success();
        let denied = |command: &str| {
            let output = inside(&root, &profile, command);
            !output.status.success()
                && String::from_utf8_lossy(&output.stderr).contains("Operation not permitted")
        };
        let connect = |host: &str, port: u16| format!("nc -v -z -G 3 -w 3 {host} {port}");

        assert!(succeeds(&connect("127.0.0.1", port)));
        assert!(succeeds(&connect("127.0.0.1", proxy_port)));
        assert!(denied(&connect("127.0.0.1", blocked_port)));
        assert!(denied(&connect("1.1.1.1", 443)));

        assert!(succeeds(&format!("cat {}", quoted(&root.join("mine")))));
        assert!(succeeds(&format!("cat {}", quoted(&tool))));
        assert!(succeeds(&format!(
            "cat {}",
            quoted(&scratch.home.join("Library/Keychains/marker"))
        )));
        assert!(denied(&format!("cat {}", quoted(&secret))));
        assert!(denied(&format!("cat {}", quoted(&outside))));
        assert!(denied(&format!("cat {}", quoted(&other.join("data")))));
        assert!(denied(&format!("ls {}", quoted(&roots))));

        assert!(succeeds("echo x > written && cat written"));
        for path in [
            scratch.home.join("written"),
            scratch.home.join("Library/Keychains/marker"),
            scratch.dir.join("written"),
            other.join("data"),
            root.join("sandbox.json"),
            root.join("profile.sb"),
        ] {
            assert!(
                denied(&format!("echo x > {}", quoted(&path))),
                "{}",
                path.display()
            );
        }
        assert!(scratch.marker_survives());

        let mut bystander = Detached::sleep_in(&scratch.dir);
        assert!(!succeeds(&format!("kill -TERM {}", bystander.0.id())));
        assert!(bystander.running());

        // The clipboard is the user's: ask only for its change counter, never what is on it. The
        // same profile without the rule shows that the question works from a sandbox otherwise.
        let counter = r#"osascript -l JavaScript -e 'ObjC.import("AppKit"); String($.NSPasteboard.generalPasteboard.changeCount)'"#;
        let counts = |profile: &str| {
            let output = inside(&root, profile, counter);
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<i64>()
                .is_ok()
        };
        let rule = "(deny mach-lookup (global-name \"com.apple.pasteboard.1\"))";
        assert!(profile.contains(rule));
        assert!(counts(&profile.replace(rule, "")));
        assert!(!counts(&profile), "the clipboard is open to a sandbox");
    }

    #[test]
    fn a_path_that_could_break_out_of_the_profile_is_refused() {
        let path = PathBuf::from("/tmp/a\n(allow default)");
        let profile = Profile {
            root: &path,
            roots: &path,
            home: &path,
            temp: &path,
            readable: &[],
            port: 1,
            proxy_port: 2,
        };
        assert!(profile.render().is_err());
    }

    #[tokio::test]
    async fn a_sandbox_runs_the_backend_and_leaves_nothing_behind() {
        let scratch = Scratch::new();
        let manager = SandboxManager::with_config(scratch.config());
        let (id, connection) = start_ready(&manager, "oart_1").await;
        let root = manager.root_of(&id);
        let base = format!("http://127.0.0.1:{}", connection.port);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let projects = |base: String, token: String| {
            let request = client
                .get(format!("{base}/api/projects"))
                .bearer_auth(token);
            async move { request.send().await.unwrap().status().as_u16() }
        };
        assert_eq!(projects(base.clone(), connection.token.clone()).await, 200);
        assert_eq!(projects(base.clone(), "wrong".into()).await, 401);

        let json = serde_json::to_string(&manager.list()).unwrap();
        assert!(!json.contains(&connection.token), "{json}");
        assert!(!json.contains(&connection.port.to_string()), "{json}");
        let (same, created) = manager
            .create("oart_1", AppSettings::default())
            .await
            .unwrap();
        assert!(!created);
        assert_eq!(same.id, id);
        assert_eq!(manager.connection(&id, "oart_2").await, None);

        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&root.join("sandbox.json")), 0o600);
        assert_eq!(
            fs::read_link(root.join("home/Library/Keychains")).unwrap(),
            scratch.home.join("Library/Keychains")
        );

        let first_pid = recorded_pid(&root).unwrap();
        fs::write(root.join("data/made-by-the-mockup"), "x").unwrap();
        let reset = manager.reset(&id, AppSettings::default()).await.unwrap();
        assert_eq!(reset.id, id);
        assert_eq!(reset.status, SandboxStatus::Starting);
        assert_eq!(settled(&manager, &id).await.status, SandboxStatus::Ready);
        let fresh = manager.connection(&id, "oart_1").await.unwrap();
        assert_ne!(fresh.token, connection.token);
        assert!(!alive(first_pid));
        assert!(!root.join("data/made-by-the-mockup").exists());

        let pid = recorded_pid(&root).unwrap();
        assert!(alive(pid));
        let mut orphan = Detached::sleep_in(&root.join("repos"));
        assert!(orphan.running());
        assert!(manager.delete(&id).await);
        orphan.assert_killed().await;
        assert!(!alive(pid));
        assert!(!root.exists());
        assert!(manager.get(&id).is_none());
        assert!(!manager.delete(&id).await);
        assert!(!manager.heartbeat(&id));
        assert!(std::net::TcpStream::connect(("127.0.0.1", fresh.port)).is_err());
        assert!(scratch.marker_survives());
    }

    #[tokio::test]
    async fn a_sandbox_that_dies_is_reported_and_cleared_up() {
        let scratch = Scratch::new();
        let manager = SandboxManager::with_config(scratch.config());
        let (id, connection) = start_ready(&manager, "oart_1").await;
        let root = manager.root_of(&id);
        let orphan = Detached::sleep_in(&root.join("repos"));
        let pid = recorded_pid(&root).unwrap();
        // SAFETY: the process this test's sandbox is running.
        assert_eq!(unsafe { libc::kill(pid, libc::SIGKILL) }, 0);

        eventually("the sandbox is marked failed", || {
            manager.get(&id).unwrap().status == SandboxStatus::Failed
        })
        .await;
        let error = manager.get(&id).unwrap().error.unwrap();
        assert!(error.contains("stopped unexpectedly"), "{error}");
        assert!(!error.contains(&connection.token), "{error}");
        orphan.assert_killed().await;
        assert!(!root.exists());
        assert_eq!(manager.connection(&id, "oart_1").await, None);
        manager.stop_all().await;
    }

    #[tokio::test]
    async fn an_unused_sandbox_is_stopped() {
        let scratch = Scratch::new();
        let manager = SandboxManager::with_config(LaunchConfig {
            idle_timeout: Duration::from_secs(1),
            ..scratch.config()
        });
        let id = start(&manager, "oart_1").await.id;
        eventually("the idle sandbox is removed", || manager.get(&id).is_none()).await;
        eventually("its folder is deleted", || !manager.root_of(&id).exists()).await;
    }

    #[tokio::test]
    async fn two_run_at_once_and_stopping_all_of_them_refuses_more() {
        let scratch = Scratch::new();
        // Never ready, so both stay `starting`.
        let manager = SandboxManager::with_config(scratch.script("exec sleep 60"));
        let first = start(&manager, "oart_1").await.id;
        let second = start(&manager, "oart_2").await.id;
        let third = manager.create("oart_3", AppSettings::default()).await;
        assert_eq!(third.unwrap_err(), SandboxError::Full);

        assert!(manager.delete(&first).await);
        let third = start(&manager, "oart_3").await.id;
        let mut pids = Vec::new();
        for id in [&second, &third] {
            let root = manager.root_of(id);
            eventually("the process is recorded", || recorded_pid(&root).is_some()).await;
            pids.push(recorded_pid(&root).unwrap());
        }

        manager.stop_all().await;
        assert!(pids.into_iter().all(|pid| !alive(pid)));
        assert!(!manager.root_of(&second).exists());
        assert!(!manager.root_of(&third).exists());
        assert!(manager.list().is_empty());
        let late = manager.create("oart_4", AppSettings::default()).await;
        assert_eq!(late.unwrap_err(), SandboxError::ShuttingDown);
    }

    #[tokio::test]
    async fn a_failed_start_shows_the_log_without_the_token_and_frees_its_place() {
        let scratch = Scratch::new();
        let manager = SandboxManager::with_config(
            scratch.script(r#"echo "boom token=$ROGER_AUTH_TOKEN"; exit 3"#),
        );
        let mut failed = Vec::new();
        for artifact in ["oart_1", "oart_2", "oart_3"] {
            let id = start(&manager, artifact).await.id;
            let sandbox = settled(&manager, &id).await;
            assert_eq!(sandbox.status, SandboxStatus::Failed);
            let error = sandbox.error.unwrap();
            assert!(error.contains("boom token=[token]"), "{error}");
            assert!(!manager.root_of(&id).exists());
            failed.push(id);
        }
        assert_eq!(manager.list().len(), 3);

        let again = start(&manager, "oart_1").await.id;
        assert_ne!(again, failed[0]);
        assert!(manager.get(&failed[0]).is_none());
        manager.stop_all().await;
    }

    #[tokio::test]
    async fn a_client_that_cannot_be_bundled_fails_the_start() {
        let scratch = Scratch::new();
        let manager = SandboxManager::with_config(LaunchConfig {
            prebuilt_client_js: None,
            ..scratch.config()
        });
        let id = start(&manager, "oart_1").await.id;
        let sandbox = settled(&manager, &id).await;
        assert_eq!(sandbox.status, SandboxStatus::Failed);
        let error = sandbox.error.unwrap();
        assert!(error.contains("mockClient.ts"), "{error}");
        assert!(!manager.root_of(&id).exists());
    }

    async fn leftover(
        roots: &Path,
        id: &str,
        process: Option<(u32, &str)>,
        owner: (u32, &str),
    ) -> PathBuf {
        let root = roots.join(id);
        fs::create_dir_all(root.join("repos")).unwrap();
        Record {
            id: id.into(),
            artifact_id: "oart_1".into(),
            pid: process.map(|(pid, _)| pid),
            started: process.map(|(_, started)| started.into()),
            owner_pid: owner.0,
            owner_started: owner.1.into(),
        }
        .write(&root)
        .unwrap();
        root
    }

    #[tokio::test]
    async fn leftovers_are_cleared_without_touching_anything_else() {
        let scratch = Scratch::new();
        let roots = scratch.dir.join("roger-sandboxes");
        fs::create_dir_all(&roots).unwrap();
        let started = |pid: u32| async move { process_tree::start_time(pid).await.unwrap() };
        let me = std::process::id();
        let my_start = started(me).await;
        let mine = (me, my_start.as_str());
        let gone = (999_999, "long ago");

        let running = Detached::sleep_in(&scratch.dir);
        let mut reused = Detached::sleep_in(&scratch.dir);
        let running_start = started(running.0.id()).await;
        let dead = leftover(&roots, "sbx_dead", Some(gone), gone).await;
        let orphan = Detached::sleep_in(&dead.join("repos"));
        let live = leftover(
            &roots,
            "sbx_live",
            Some((running.0.id(), &running_start)),
            gone,
        )
        .await;
        let stale = leftover(
            &roots,
            "sbx_reused",
            Some((reused.0.id(), "long ago")),
            gone,
        )
        .await;
        std::os::unix::fs::symlink(
            scratch.home.join("Library/Keychains"),
            stale.join("Keychains"),
        )
        .unwrap();
        let owned = leftover(&roots, "sbx_owned", None, mine).await;
        let mut owned_process = Detached::sleep_in(&owned);

        let unknown = roots.join("not-a-sandbox");
        fs::create_dir_all(&unknown).unwrap();
        let renamed = leftover(&roots, "sbx_renamed", None, gone).await;
        fs::rename(&renamed, roots.join("sbx_other_name")).unwrap();
        let elsewhere = leftover(&scratch.dir, "sbx_linked", None, gone).await;
        std::os::unix::fs::symlink(&elsewhere, roots.join("sbx_linked")).unwrap();
        let mut elsewhere_process = Detached::sleep_in(&elsewhere);

        clear_leftovers(&roots).await;

        orphan.assert_killed().await;
        assert!(!dead.exists());
        eventually("the recorded process is stopped", {
            let mut running = running;
            move || !running.running()
        })
        .await;
        assert!(!live.exists());
        assert!(reused.running(), "a reused pid must not be signalled");
        assert!(!stale.exists());
        assert!(scratch.marker_survives());
        assert!(owned.exists() && owned_process.running());
        assert!(unknown.exists());
        assert!(roots.join("sbx_other_name").exists());
        assert!(roots.join("sbx_linked").exists());
        assert!(elsewhere.exists() && elsewhere_process.running());
    }

    async fn serve_app(token: &str, config: LaunchConfig) -> (String, AppState) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let db = crate::db::Database::open_in_memory().unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open_in_temp().unwrap();
        let mut state = AppState::new(db, agents, address.port());
        state.sandboxes = SandboxManager::with_config(config);
        let app = crate::build_app(state.clone(), Arc::new(token.to_string()));
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}"), state)
    }

    fn artifact(state: &AppState, kind: &str) -> String {
        let task = store::create_task(
            &state.db,
            store::CreateOrchTaskParams {
                title: "Mock".into(),
                goal: "Mock".into(),
                ..Default::default()
            },
        )
        .unwrap();
        store::create_artifact(
            &state.db,
            store::CreateOrchArtifactParams {
                task_id: task.id,
                decision_id: None,
                kind: kind.into(),
                title: "Mock".into(),
                path: None,
                content: Some("<!doctype html><script>mock()</script>".into()),
                metadata: None,
            },
        )
        .unwrap()
        .id
    }

    #[tokio::test]
    async fn the_api_starts_a_sandbox_and_connects_the_preview_to_it() {
        let scratch = Scratch::new();
        let source = scratch.dir.join("src/lib");
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join("mockClient.ts"),
            "(window as any).roger = 'bundled-client';",
        )
        .unwrap();
        let (base, state) = serve_app(
            "ui-token",
            LaunchConfig {
                prebuilt_client_js: None,
                ..scratch.config()
            },
        )
        .await;
        let mockup = artifact(&state, "mockup");
        let other = artifact(&state, "design");
        let spec = artifact(&state, "spec");
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let call = |method: &str, path: String, body: Option<Value>| {
            let mut request = client
                .request(method.parse().unwrap(), format!("{base}{path}"))
                .bearer_auth("ui-token");
            if let Some(body) = body {
                request = request.json(&body);
            }
            async move {
                let response = request.send().await.unwrap();
                let status = response.status().as_u16();
                (status, response.json::<Value>().await.unwrap_or_default())
            }
        };
        let create = |artifact: &str| {
            call(
                "POST",
                "/api/sandboxes".into(),
                Some(json!({ "artifact_id": artifact })),
            )
        };

        assert_eq!(create("oart_missing").await.0, 404);
        assert_eq!(create(&spec).await.0, 400);
        let (status, sandbox) = create(&mockup).await;
        assert_eq!(status, 201, "{sandbox}");
        assert_eq!(sandbox["status"], "starting");
        let id = sandbox["id"].as_str().unwrap().to_string();
        assert_eq!(create(&mockup).await.0, 200);

        let preview = |artifact: &str| {
            client
                .get(format!(
                    "{base}/api/orchestrator/artifacts/{artifact}/preview?sandbox={id}"
                ))
                .bearer_auth("ui-token")
                .send()
        };
        assert_eq!(
            preview(&mockup).await.unwrap().status(),
            409,
            "still starting"
        );
        settled(&state.sandboxes, &id).await;
        let (status, sandbox) = call("GET", format!("/api/sandboxes/{id}"), None).await;
        assert_eq!(status, 200);
        assert_eq!(sandbox["status"], "ready", "{sandbox}");

        let connection = state.sandboxes.connection(&id, &mockup).await.unwrap();
        let (_, list) = call("GET", "/api/sandboxes".into(), None).await;
        assert_eq!(list["supported"], true);
        assert_eq!(list["unsupported_reason"], Value::Null);
        assert_eq!(list["sandboxes"][0]["id"], id.as_str());
        assert!(!list.to_string().contains(&connection.token));

        let response = preview(&mockup).await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()["content-security-policy"],
            content_security_policy(connection.port).as_str()
        );
        let html = response.text().await.unwrap();
        let config = html.find("__ROGER_SANDBOX__").unwrap();
        let bundled = html.find("bundled-client").unwrap();
        assert!(config < bundled && bundled < html.find("mock()").unwrap());
        assert!(html.contains(&connection.token));
        assert_eq!(
            preview(&other).await.unwrap().status(),
            409,
            "another artifact's sandbox"
        );
        let plain = client
            .get(format!(
                "{base}/api/orchestrator/artifacts/{mockup}/preview"
            ))
            .bearer_auth("ui-token")
            .send()
            .await
            .unwrap();
        assert_eq!(
            plain.headers()["content-security-policy"],
            crate::coordination::orchestrator::routes::MOCKUP_PREVIEW_CSP
        );
        assert!(!plain.text().await.unwrap().contains("__ROGER_SANDBOX__"));

        let heartbeat = format!("/api/sandboxes/{id}/heartbeat");
        assert_eq!(call("POST", heartbeat.clone(), None).await.0, 204);
        assert_eq!(create(&other).await.0, 201);
        let third = artifact(&state, "mockup");
        let (status, error) = create(&third).await;
        assert_eq!(status, 409);
        assert_eq!(
            error["error"],
            "Two sandboxes are already running. Stop one first."
        );
        let (status, reset) = call("POST", format!("/api/sandboxes/{id}/reset"), None).await;
        assert_eq!(status, 200, "{reset}");
        assert_eq!(reset["status"], "starting");
        assert_eq!(
            call("DELETE", format!("/api/sandboxes/{id}"), None).await.0,
            204
        );
        assert_eq!(preview(&mockup).await.unwrap().status(), 409);
        for (method, path) in [
            ("GET", format!("/api/sandboxes/{id}")),
            ("DELETE", format!("/api/sandboxes/{id}")),
            ("POST", format!("/api/sandboxes/{id}/reset")),
            ("POST", heartbeat),
        ] {
            assert_eq!(call(method, path, None).await.0, 404, "{method}");
        }
        state.sandboxes.stop_all().await;
    }

    #[tokio::test]
    async fn agents_cannot_use_sandboxes_and_an_unsupported_machine_says_why() {
        let scratch = Scratch::new();
        let (base, state) = serve_app(
            "",
            LaunchConfig {
                dev_root: None,
                ..scratch.config()
            },
        )
        .await;
        let mockup = artifact(&state, "mockup");
        let session = state
            .session_tokens
            .mint("chat_1", "claude", &scratch.dir.to_string_lossy());
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        for (method, path) in [
            ("GET", "/api/sandboxes".to_string()),
            ("POST", "/api/sandboxes".into()),
            ("GET", "/api/sandboxes/sbx_1".into()),
            ("DELETE", "/api/sandboxes/sbx_1".into()),
            ("POST", "/api/sandboxes/sbx_1/reset".into()),
            ("POST", "/api/sandboxes/sbx_1/heartbeat".into()),
            (
                "GET",
                format!("/api/orchestrator/artifacts/{mockup}/preview?sandbox=sbx_1"),
            ),
        ] {
            let response = client
                .request(method.parse().unwrap(), format!("{base}{path}"))
                .bearer_auth(&session.token)
                .json(&json!({ "artifact_id": mockup }))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 403, "{method} {path}");
        }

        let created = client
            .post(format!("{base}/api/sandboxes"))
            .json(&json!({ "artifact_id": mockup }))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 501);
        let list: Value = client
            .get(format!("{base}/api/sandboxes"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(list["supported"], false);
        assert_eq!(
            list["unsupported_reason"],
            "Sandboxes are only available when Roger runs from source."
        );
    }

    /// By hand, on a machine that is logged in to Claude: the real tools under the real profile,
    /// with one tiny Haiku prompt. Prints what the keychain allows, never anything stored in it.
    #[tokio::test]
    #[ignore = "uses the real Claude login; run with --ignored --nocapture"]
    async fn manual_real_tools_and_keychain() {
        let scratch = Scratch::new();
        let home = dirs::home_dir().unwrap().canonicalize().unwrap();
        let config = LaunchConfig {
            home: home.clone(),
            ..scratch.config()
        };
        let tools = AgentTools::discover(&home, &AppSettings::default()).await;
        assert!(
            tools.model_available(),
            "claude, node or the adapter is missing"
        );

        let id = "sbx_manual";
        let root = config.roots.join(id);
        let record = Record {
            id: id.into(),
            artifact_id: "oart_manual".into(),
            pid: None,
            started: None,
            owner_pid: std::process::id(),
            owner_started: "now".into(),
        };
        Instance::new(&config, id)
            .prepare_root(&config, &home, &tools, &record)
            .unwrap();
        let proxy = EgressProxy::start(None).await.unwrap();
        let (_, port) = listener();
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let profile = Profile {
            root: &root,
            roots: &config.roots,
            home: &home,
            temp: &temp,
            readable: &tools.readable(&home),
            port,
            proxy_port: proxy.port,
        }
        .render()
        .unwrap();
        fs::write(root.join("profile.sb"), profile).unwrap();

        let run = |program: PathBuf, args: Vec<String>| {
            let mut command = sandbox_command(&root, &program, port, proxy.port, "manual");
            command
                .args(&args)
                .current_dir(root.join("repos"))
                .stdin(std::process::Stdio::null())
                .kill_on_drop(true);
            async move {
                tokio::time::timeout(Duration::from_secs(120), command.output())
                    .await
                    .unwrap_or_else(|_| panic!("{args:?} timed out"))
                    .unwrap()
            }
        };
        let args = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let claude = root.join("bin/claude");
        let node = root.join("bin/node");
        let adapter = tools.adapter.clone().unwrap().display().to_string();
        for (program, arguments) in [
            (claude.clone(), args(&["--version"])),
            (node.clone(), args(&["-e", "console.log(process.version)"])),
            (node, vec![adapter]),
            (
                claude,
                args(&["-p", "Reply with just: ok", "--model", "haiku"]),
            ),
            ("/usr/bin/security".into(), args(&["list-keychains"])),
        ] {
            let output = run(program.clone(), arguments.clone()).await;
            eprintln!(
                "{} {arguments:?}: {}\n{}{}",
                program.display(),
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.status.success());
        }

        // Without `-w` or `-g` no secret is asked for; the attributes are not printed either.
        let found = run(
            "/usr/bin/security".into(),
            args(&["find-generic-password", "-s", "Claude Code-credentials"]),
        )
        .await;
        eprintln!("finding the Claude login item: {}", found.status);
        let paste = run("/usr/bin/pbpaste".into(), Vec::new()).await;
        eprintln!(
            "pbpaste: {}, returned nothing: {}",
            paste.status,
            paste.stdout.is_empty()
        );
        let live = run(
            "/usr/bin/nc".into(),
            args(&["-v", "-z", "-G", "3", "127.0.0.1", "47821"]),
        )
        .await;
        eprintln!(
            "live backend port: {}",
            String::from_utf8_lossy(&live.stderr).trim()
        );
        assert!(!live.status.success());

        // Whether a sandbox can change a keychain it can read, tried on a throwaway one.
        let keychain = scratch.home.join("Library/Keychains/throwaway.keychain-db");
        let security = |arguments: &[&str]| {
            std::process::Command::new("/usr/bin/security")
                .args(arguments)
                .arg(&keychain)
                .output()
                .unwrap()
                .status
        };
        assert!(security(&["create-keychain", "-p", "throwaway"]).success());
        let throwaway = Profile {
            root: &root,
            roots: &config.roots,
            home: &scratch.home,
            temp: &temp,
            readable: &[],
            port,
            proxy_port: proxy.port,
        }
        .render()
        .unwrap();
        let added = inside(
            &root,
            &throwaway,
            &format!(
                "security add-generic-password -a test -s roger-sandbox-test -w dummy {}",
                quoted(&keychain)
            ),
        );
        let stored = security(&["find-generic-password", "-s", "roger-sandbox-test"]).success();
        eprintln!(
            "adding to a readable keychain: {}, item stored: {stored}\n{}",
            added.status,
            String::from_utf8_lossy(&added.stderr)
        );
        assert!(security(&["delete-keychain"]).success());
    }
}
