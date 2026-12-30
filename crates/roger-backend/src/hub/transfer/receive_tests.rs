use super::*;
use crate::app::ServerState;
use crate::build_app;
use crate::db::Database;
use crate::hub::transfer::host::MachineFacts;
use crate::hub::transfer::wire::RepoRef;
use crate::runtime::agent_registry::AgentRegistry;
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::Mutex as StdMutex;

const PROVIDER_KEY: &str = "sk-very-secret-provider-key";

pub(crate) struct FakeHost {
    base: PathBuf,
    pub(crate) running: StdMutex<Option<ServerState>>,
    port: u16,
    hub: StdMutex<Option<tokio::task::JoinHandle<()>>>,
    runtime: tokio::runtime::Handle,
    fail_publish: AtomicBool,
    never_serves: AtomicBool,
    published: AtomicBool,
    pub(crate) web_client: AtomicBool,
    pub(crate) worker_removed: AtomicUsize,
}

impl HubHost for FakeHost {
    fn layout(&self) -> Layout {
        Layout {
            root: self.base.join("roger-hub"),
            other_data: vec![self.base.join("Clankers")],
        }
    }

    fn facts(&self, _https_port: u16) -> Result<MachineFacts, String> {
        Ok(MachineFacts {
            name: "Test Mini".to_string(),
            free_bytes: 500_000_000_000,
            total_ram_bytes: 32_000_000_000,
            available_ram_bytes: 16_000_000_000,
            web_client: self.web_client.load(Ordering::SeqCst),
            tailscale_name: Some("mini.test.ts.net".to_string()),
            https_port_free: true,
            funnel_off: true,
            warnings: vec!["sleeps".to_string()],
            ..MachineFacts::default()
        })
    }

    fn bind_address(&self) -> Result<(IpAddr, u16), String> {
        Ok((Ipv4Addr::LOCALHOST.into(), self.port))
    }

    fn start_service(&self, config_path: &Path) -> Result<(), String> {
        if self.never_serves.load(Ordering::SeqCst) {
            return Ok(());
        }
        let config = load_config(config_path).map_err(|e| e.message().to_string())?;
        let token = fs::read_to_string(&config.token_path).map_err(|e| e.to_string())?;
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, self.port))
            .map_err(|e| e.to_string())?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let _runtime = self.runtime.enter();
        let listener = tokio::net::TcpListener::from_std(listener).map_err(|e| e.to_string())?;
        let db = Database::open(&config.data_dir)?;
        let agents = AgentRegistry::open(&config.data_dir)?;
        let mut state = ServerState::new_with_data_dir(db, agents, config.data_dir, self.port);
        if self.web_client.load(Ordering::SeqCst) {
            let web = self.base.join("web");
            fs::create_dir_all(&web).map_err(|e| e.to_string())?;
            fs::write(web.join("index.html"), "<p>roger</p>").map_err(|e| e.to_string())?;
            state.web_dir = Some(web);
        }
        state.hub_identity.hub = true;
        state.hub_identity.name = config.name.clone();
        crate::sync::resume(&state)?;
        *self.running.lock().map_err(|e| e.to_string())? = Some(state.clone());
        let app = build_app(state, Arc::new(token));
        *self.hub.lock().map_err(|e| e.to_string())? = Some(tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        }));
        Ok(())
    }

    fn stop_service(&self, _config_path: &Path) -> Result<(), String> {
        // why: a real hub's process dies, and with it every connection it holds to a worker.
        if let Some(state) = self.running.lock().map_err(|e| e.to_string())?.take() {
            state.sync.close();
            self.runtime.block_on(async {
                for node in state.db.list_worker_nodes().unwrap_or_default() {
                    state.workers.disconnect_node(&node.id).await;
                }
            });
        }
        if let Some(hub) = self.hub.lock().map_err(|e| e.to_string())?.take() {
            hub.abort();
            while !hub.is_finished() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        Ok(())
    }

    fn publish(&self, _ip: IpAddr, _port: u16, https_port: u16) -> Result<String, String> {
        if self.fail_publish.load(Ordering::SeqCst) {
            return Err("publish refused".to_string());
        }
        self.published.store(true, Ordering::SeqCst);
        Ok(format!("https://mini.test.ts.net:{https_port}"))
    }

    fn unpublish(&self, _https_port: u16) -> Result<(), String> {
        self.published.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn remove_worker_service(&self) -> Result<(), String> {
        self.worker_removed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

struct Mini {
    base: PathBuf,
    host: Arc<FakeHost>,
    url: String,
    client: reqwest::Client,
}

impl Drop for Mini {
    fn drop(&mut self) {
        if let Some(hub) = self.host.hub.lock().unwrap().take() {
            hub.abort();
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

async fn serve_receiver(host: Arc<FakeHost>, with_peer: bool) -> String {
    let receiver = Receiver::new(host.clone());
    receiver.follow_projects_root(Arc::new(RwLock::new(host.base.join("projects"))));
    receiver.set_ready_timeout(Duration::from_secs(5));
    if host.never_serves.load(Ordering::SeqCst) {
        receiver.set_ready_timeout(Duration::from_millis(300));
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(receiver);
    tokio::spawn(async move {
        if with_peer {
            let service = app.into_make_service_with_connect_info::<SocketAddr>();
            let _ = axum::serve(listener, service).await;
        } else {
            let _ = axum::serve(listener, app).await;
        }
    });
    url
}

pub(crate) fn fake_host(base: &Path) -> Arc<FakeHost> {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    Arc::new(FakeHost {
        base: base.to_path_buf(),
        running: StdMutex::new(None),
        port,
        hub: StdMutex::new(None),
        runtime: tokio::runtime::Handle::current(),
        fail_publish: AtomicBool::new(false),
        never_serves: AtomicBool::new(false),
        published: AtomicBool::new(false),
        web_client: AtomicBool::new(true),
        worker_removed: AtomicUsize::new(0),
    })
}

pub(crate) fn temp_base() -> PathBuf {
    let base = std::env::temp_dir().join(format!("roger-receive-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&base).unwrap();
    fs::canonicalize(base).unwrap()
}

async fn mini() -> Mini {
    let base = temp_base();
    let host = fake_host(&base);
    let url = serve_receiver(host.clone(), true).await;
    Mini {
        base,
        host,
        url,
        client: reqwest::Client::new(),
    }
}

impl Mini {
    fn layout(&self) -> Layout {
        self.host.layout()
    }

    async fn chunk(&self, id: &str, path: &str, offset: u64, bytes: &[u8]) -> u16 {
        self.client
            .put(format!(
                "{}/worker/hub/{id}/files/{path}?offset={offset}",
                self.url
            ))
            .header(SHA256_HEADER, sha256_hex(bytes))
            .body(bytes.to_vec())
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn post(&self, path: &str) -> reqwest::Response {
        self.client
            .post(format!("{}/worker/hub/{path}", self.url))
            .send()
            .await
            .unwrap()
    }

    async fn send_keys(&self, id: &str) -> u16 {
        self.client
            .put(format!("{}/worker/hub/{id}/keys", self.url))
            .json(&BTreeMap::from([("provider/anthropic", PROVIDER_KEY)]))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn start(&self, id: &str) -> reqwest::Response {
        self.client
            .post(format!("{}/worker/hub/{id}/start", self.url))
            .json(&StartAsk {
                name: "Mini hub".to_string(),
            })
            .send()
            .await
            .unwrap()
    }

    async fn upload_hub(&self, id: &str, remote: &Path) {
        let source = self.base.join("source");
        {
            let db = Database::open(&source).unwrap();
            db.with_conn(|conn| {
                conn.execute_batch(&format!(
                    "INSERT OR REPLACE INTO projects (id, name, path, created_at, updated_at)
                       VALUES ('p1', 'Thing', '/macbook/thing', 'now', 'now');
                     INSERT OR REPLACE INTO workspace_repos
                       (project_id, repo_id, github_repo, remote_url, is_main, path)
                       VALUES ('p1', 'thing', 'acme/thing', '{}', 1, '/macbook/thing');
                     PRAGMA wal_checkpoint(TRUNCATE);",
                    remote.display()
                ))
                .map_err(|e| e.to_string())
            })
            .unwrap();
        }
        let database = fs::read(source.join(DATABASE_FILE)).unwrap();
        assert_eq!(self.chunk(id, DATABASE_FILE, 0, &database).await, 200);
        assert_eq!(
            self.chunk(id, MACHINE_ID_FILE, 0, b"hub-machine\n").await,
            200
        );
        assert_eq!(self.send_keys(id).await, 200);
    }

    fn earlier_hub(&self) {
        let layout = self.layout();
        fs::create_dir_all(layout.data_dir()).unwrap();
        fs::write(layout.data_dir().join("old.txt"), "old data").unwrap();
        fs::write(layout.config_path(), "old config").unwrap();
        fs::write(layout.token_path(), "old token").unwrap();
    }
}

fn git(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.email=t@example.com", "-c", "user.name=t"])
        .args(args)
        .output()
        .unwrap();
    assert!(done.status.success(), "git {args:?}");
}

fn remote_repo(base: &Path) -> PathBuf {
    let remote = base.join("remote");
    fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "-q"]);
    git(&remote, &["commit", "-q", "--allow-empty", "-m", "first"]);
    remote
}

fn snapshot(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        let Ok(entries) = fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(dir)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                found.insert(format!("{name}/"), Vec::new());
                pending.push(path);
            } else {
                found.insert(name, fs::read(&path).unwrap());
            }
        }
    }
    found
}

fn holds(dir: &Path, needle: &str) -> bool {
    snapshot(dir)
        .values()
        .any(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes()))
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[tokio::test(flavor = "multi_thread")]
async fn chunks_are_appended_only_when_checksum_offset_and_path_are_right() {
    let mini = mini().await;
    let file = mini.layout().incoming_dir("t1").join("sub/notes.txt");

    assert_eq!(mini.chunk("t1", "sub/notes.txt", 0, b"hello ").await, 200);
    assert_eq!(mini.chunk("t1", "sub/notes.txt", 6, b"world").await, 200);
    assert_eq!(fs::read(&file).unwrap(), b"hello world");
    assert_eq!(mode(&file), 0o600);
    assert_eq!(mode(file.parent().unwrap()), 0o700);

    assert_eq!(mini.chunk("t1", "sub/notes.txt", 6, b"world").await, 409);
    let wrong = mini
        .client
        .put(format!(
            "{}/worker/hub/t1/files/sub/notes.txt?offset=11",
            mini.url
        ))
        .header(SHA256_HEADER, sha256_hex(b"something else"))
        .body("!")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status().as_u16(), 400);
    assert_eq!(fs::read(&file).unwrap(), b"hello world");

    for path in [
        "..%2F..%2Fescape",
        "%2Fetc%2Fpasswd",
        "a%5Cb",
        "a%2F%2Fb",
        "a%2F",
    ] {
        assert_eq!(mini.chunk("t1", path, 0, b"x").await, 400, "{path}");
    }
    assert_eq!(mini.chunk("a%2F..%2Fb", "f", 0, b"x").await, 400);
    assert!(!mini.layout().root.join("escape").exists());

    let big = vec![7u8; CHUNK_BYTES];
    assert_eq!(mini.chunk("t1", "big", 0, &big).await, 200);
    assert_eq!(mini.chunk("t2", "other", 0, b"x").await, 409);
    assert_eq!(mini.chunk("t1", "sub/notes.txt", 0, b"again").await, 200);
    assert_eq!(fs::read(&file).unwrap(), b"again");
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_need_a_private_peer_and_never_reach_the_disk_in_plain_text() {
    let mini = mini().await;
    assert_eq!(mini.send_keys("t1").await, 200);
    assert!(!holds(&mini.base, PROVIDER_KEY));

    let unknown_peer = serve_receiver(mini.host.clone(), false).await;
    let refused = mini
        .client
        .put(format!("{unknown_peer}/worker/hub/t1/keys"))
        .json(&BTreeMap::from([("a", "b")]))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 403);

    let echoed = mini
        .client
        .put(format!("{}/worker/hub/t1/keys", mini.url))
        .body(format!("\"{PROVIDER_KEY}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(echoed.status().as_u16(), 400);
    assert!(!echoed.text().await.unwrap().contains(PROVIDER_KEY));

    assert!(is_private_peer("100.64.1.2".parse().unwrap()));
    assert!(is_private_peer("::ffff:127.0.0.1".parse().unwrap()));
    assert!(!is_private_peer("192.168.1.2".parse().unwrap()));
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_copies_open_databases_and_leaves_out_rebuildable_folders() {
    let mini = mini().await;
    mini.earlier_hub();
    let app_data = mini.base.join("Clankers");
    fs::create_dir_all(app_data.join("worktrees/x")).unwrap();
    fs::write(app_data.join("worktrees/x/file"), "big").unwrap();
    fs::write(app_data.join("settings.json"), "{}").unwrap();
    let live = Connection::open(app_data.join(DATABASE_FILE)).unwrap();
    live.execute_batch(
        "PRAGMA journal_mode=WAL; CREATE TABLE t (v TEXT); INSERT INTO t VALUES ('kept');",
    )
    .unwrap();

    let reply: BackupReply = mini.post("t1/backup").await.json().await.unwrap();
    let backup = PathBuf::from(reply.path);

    assert_eq!(backup, mini.layout().backup_dir("t1"));
    assert_eq!(mode(&backup), 0o700);
    assert_eq!(fs::read(backup.join("data/old.txt")).unwrap(), b"old data");
    assert_eq!(fs::read(backup.join("config.json")).unwrap(), b"old config");
    assert_eq!(fs::read(backup.join("token")).unwrap(), b"old token");
    let copy = backup.join("other/Clankers");
    assert!(copy.join("settings.json").is_file());
    assert!(!copy.join("worktrees").exists());
    assert!(!copy.join("clankers.db-wal").exists());
    let value: String = Connection::open(copy.join(DATABASE_FILE))
        .unwrap()
        .query_row("SELECT v FROM t", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, "kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn start_brings_up_the_hub_and_stop_puts_everything_back() {
    let mini = mini().await;
    mini.earlier_hub();
    let layout = mini.layout();
    let remote = remote_repo(&mini.base);
    let earlier = snapshot(&layout.root);
    mini.upload_hub("t1", &remote).await;

    let response = mini.start("t1").await;
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(status.is_success(), "{body}");
    let reply: StartReply = serde_json::from_str(&body).unwrap();

    assert_eq!(
        reply.address,
        format!("http://127.0.0.1:{}", mini.host.port)
    );
    assert!(reply.token.starts_with("rgh_"));
    assert_eq!(
        reply.public_url.as_deref(),
        Some("https://mini.test.ts.net:8443")
    );
    assert_eq!(reply.warnings, ["sleeps"]);
    let config = load_config(&layout.config_path()).unwrap();
    assert_eq!(config.public_url, reply.public_url);
    assert_eq!(mode(&layout.config_path()), 0o600);
    assert_eq!(mode(&layout.token_path()), 0o600);
    let identity = mini
        .client
        .get(format!("{}/api/hub", reply.address))
        .bearer_auth(&reply.token)
        .send()
        .await
        .unwrap();
    assert!(identity.status().is_success());

    let clone = mini.base.join("projects/thing");
    assert!(clone.join(".git").is_dir());
    let db = Connection::open(layout.data_dir().join(DATABASE_FILE)).unwrap();
    for sql in [
        "SELECT path FROM workspace_repos",
        "SELECT path FROM projects WHERE id = 'p1'",
    ] {
        let path: String = db.query_row(sql, [], |row| row.get(0)).unwrap();
        assert_eq!(PathBuf::from(path), clone, "{sql}");
    }
    drop(db);
    assert_eq!(
        SecretStore::open(&layout.data_dir())
            .get("provider/anthropic")
            .unwrap()
            .as_deref(),
        Some(PROVIDER_KEY)
    );
    assert!(!holds(&layout.root, PROVIDER_KEY));

    let restarted = serve_receiver(mini.host.clone(), true).await;
    for _ in 0..2 {
        let stopped = mini
            .client
            .post(format!("{restarted}/worker/hub/t1/stop"))
            .send()
            .await
            .unwrap();
        assert!(
            stopped.status().is_success(),
            "{}",
            stopped.text().await.unwrap()
        );
    }

    assert_eq!(snapshot(&layout.root), earlier);
    assert!(!clone.exists());
    assert!(!mini.host.published.load(Ordering::SeqCst));
    assert!(!port_is_open(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        mini.host.port
    ))));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_start_undoes_itself_and_can_be_retried() {
    let mini = mini().await;
    mini.earlier_hub();
    let layout = mini.layout();
    mini.upload_hub("t1", &remote_repo(&mini.base)).await;
    let old = |name: &str| fs::read_to_string(layout.root.join(name)).unwrap();

    mini.host.fail_publish.store(true, Ordering::SeqCst);
    let failed = mini.start("t1").await;
    assert_eq!(failed.status().as_u16(), 500);
    assert!(failed.text().await.unwrap().contains("publish refused"));
    assert_eq!(old("data/old.txt"), "old data");
    assert_eq!(old("config.json"), "old config");
    assert_eq!(old("token"), "old token");
    assert!(layout.incoming_dir("t1").join(DATABASE_FILE).is_file());
    assert!(!mini.base.join("projects/thing").exists());
    assert!(!port_is_open(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        mini.host.port
    ))));

    mini.host.fail_publish.store(false, Ordering::SeqCst);
    let retried = mini.start("t1").await;
    assert!(
        retried.status().is_success(),
        "{}",
        retried.text().await.unwrap()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_that_never_answers_or_a_repo_that_cannot_be_cloned_fails_the_start() {
    let base = temp_base();
    let host = fake_host(&base);
    host.never_serves.store(true, Ordering::SeqCst);
    let url = serve_receiver(host.clone(), true).await;
    let mini = Mini {
        base,
        host,
        url,
        client: reqwest::Client::new(),
    };
    let layout = mini.layout();

    mini.upload_hub("t1", &mini.base.join("no-such-remote"))
        .await;
    let unclonable = mini.start("t1").await;
    assert!(unclonable
        .text()
        .await
        .unwrap()
        .contains("Could not clone acme/thing"));

    mini.upload_hub("t1", &remote_repo(&mini.base)).await;
    let silent = mini.start("t1").await;
    assert!(silent.text().await.unwrap().contains("did not come up"));
    assert!(!layout.data_dir().exists());
    assert!(!layout.config_path().exists());
    assert!(!layout.token_path().exists());
    assert!(layout.incoming_dir("t1").is_dir());

    assert!(mini.post("never-seen/stop").await.status().is_success());
    assert!(layout.incoming_dir("t1").is_dir());
    assert!(mini.post("t1/stop").await.status().is_success());
    assert!(!layout.incoming_dir("t1").exists());
    assert_eq!(mini.chunk("t2", "f", 0, b"x").await, 200);
}

#[tokio::test(flavor = "multi_thread")]
async fn commit_keeps_the_hub_and_removes_the_worker_after_replying() {
    let mini = mini().await;
    mini.upload_hub("t1", &remote_repo(&mini.base)).await;
    assert_eq!(mini.post("t1/commit").await.status().as_u16(), 409);
    assert!(mini.start("t1").await.status().is_success());

    assert!(mini.post("t1/commit").await.status().is_success());
    assert_eq!(mini.host.worker_removed.load(Ordering::SeqCst), 0);
    tokio::time::sleep(COMMIT_REPLY_GRACE * 3).await;

    assert_eq!(mini.host.worker_removed.load(Ordering::SeqCst), 1);
    assert!(!mini.layout().incoming_dir("t1").exists());
    assert!(mini.post("t1/stop").await.status().is_success());
    assert!(mini.layout().data_dir().join(DATABASE_FILE).is_file());
    assert!(port_is_open(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        mini.host.port
    ))));
}

fn holds_key_file(folder: &Path) -> bool {
    fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            holds_key_file(&path)
        } else {
            path.extension().is_some_and(|extension| extension == "key")
        }
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn check_reports_the_machine_and_leaves_nothing_behind() {
    let mini = mini().await;
    let remote = remote_repo(&mini.base);
    let repo = |name: &str, url: &Path| RepoRef {
        project_id: "p1".to_string(),
        repo_id: name.to_string(),
        github_repo: format!("acme/{name}"),
        remote_url: url.to_string_lossy().into_owned(),
        default_branch: None,
    };
    let reply: CheckReply = mini
        .client
        .post(format!("{}/worker/hub/check", mini.url))
        .json(&CheckAsk {
            repos: vec![repo("good", &remote), repo("gone", &mini.base.join("gone"))],
            github_tokens: BTreeMap::new(),
            https_port: HUB_HTTPS_PORT,
        })
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    assert_eq!(reply.machine_name, "Test Mini");
    assert!(reply.secret_store_ok);
    assert_eq!(reply.unreadable_repos, ["acme/gone"]);
    assert!(!mini.layout().root.exists());
    assert!(!holds_key_file(&mini.base));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_worker_router_asks_for_its_token_on_transfer_routes() {
    use crate::worker::server::{build_worker_router, WorkerServerConfig, WorkerServerState};
    let base = temp_base();
    let (state, proxy) = WorkerServerState::new(WorkerServerConfig {
        node_id: "node".to_string(),
        worker_name: "Mini".to_string(),
        bind_ip: Ipv4Addr::LOCALHOST.into(),
        port: 0,
        data_dir: base.join("worker"),
        token: "rgw_test".to_string(),
        max_concurrent_tasks: 1,
        max_heavy_commands: 1,
        register_mock_agent: false,
        update_target: None,
        source_dir: None,
        allow_terminals: false,
        config_path: None,
        projects_root: Some(base.join("projects").to_string_lossy().into_owned()),
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = build_worker_router(state, super::worker_routes);
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    let client = reqwest::Client::new();
    for path in ["check", "t/backup", "t/start", "t/stop", "t/commit"] {
        let refused = client
            .post(format!("{url}/worker/hub/{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status().as_u16(), 401, "{path}");
    }
    for path in ["t/files/a", "t/keys"] {
        let refused = client
            .put(format!("{url}/worker/hub/{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status().as_u16(), 401, "{path}");
    }
    server.abort();
    proxy.abort();
    let _ = fs::remove_dir_all(&base);
}

#[tokio::test(flavor = "multi_thread")]
async fn start_without_web_client_skips_publish_and_rolls_back_cleanly() {
    let mini = mini().await;
    mini.host.web_client.store(false, Ordering::SeqCst);
    mini.earlier_hub();
    let layout = mini.layout();
    let remote = remote_repo(&mini.base);
    let earlier = snapshot(&layout.root);
    mini.upload_hub("t1", &remote).await;

    let response = mini.start("t1").await;
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(status.is_success(), "{body}");
    let reply: StartReply = serde_json::from_str(&body).unwrap();

    assert_eq!(reply.public_url, None);
    assert!(!mini.host.published.load(Ordering::SeqCst));
    let config = load_config(&layout.config_path()).unwrap();
    assert_eq!(config.public_url, None);

    let mobile = mini
        .client
        .get(format!("{}/m/", reply.address))
        .bearer_auth(&reply.token)
        .send()
        .await
        .unwrap();
    assert_eq!(mobile.status().as_u16(), 404);

    let stopped = mini.post("t1/stop").await;
    assert!(
        stopped.status().is_success(),
        "{}",
        stopped.text().await.unwrap()
    );
    assert_eq!(snapshot(&layout.root), earlier);
    assert!(!mini.base.join("projects/thing").exists());
    assert!(!mini.host.published.load(Ordering::SeqCst));
    assert!(!port_is_open(SocketAddr::from((
        Ipv4Addr::LOCALHOST,
        mini.host.port
    ))));
}
