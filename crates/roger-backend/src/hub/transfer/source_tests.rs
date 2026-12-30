use super::*;
use crate::coordination::orchestrator::store::{CreateOrchTaskParams, UpdateOrchTaskParams};
use crate::coordination::orchestrator::types::OrchTaskStatus;
use crate::db::PersistedAcpSession;
use crate::runtime::agent_registry::AgentRegistry;
use crate::server::build_app;
use crate::sync::wire::SyncState;
use futures_util::StreamExt;
use reqwest::Method;
use serde_json::{json, Value};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::net::TcpListener;
use uuid::Uuid;

const HUB: &str = "hub-machine";
const MINI: &str = "node_mini";
const OTHER: &str = "node_other";

struct Mac {
    state: ServerState,
    dir: PathBuf,
    port: u16,
}

fn temp(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("roger-transfer-{tag}-{}", Uuid::new_v4()))
}

impl Mac {
    async fn open(dir: PathBuf, name: &str, hub: bool) -> Self {
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        let agents = AgentRegistry::open(&dir).unwrap();
        let mut state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        state.hub_identity.hub = hub;
        state.hub_identity.name = name.to_string();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let app = build_app(state.clone(), Arc::new(format!("{name}-token")));
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        crate::sync::resume(&state).unwrap();
        crate::sync::start(&state);
        Self { state, dir, port }
    }

    async fn call(&self, method: Method, body: Value) -> u16 {
        let mut request = reqwest::Client::new()
            .request(
                method,
                format!("http://127.0.0.1:{}/api/sync/hub", self.port),
            )
            .bearer_auth(format!("{}-token", self.state.hub_identity.name));
        if !body.is_null() {
            request = request.json(&body);
        }
        request.send().await.unwrap().status().as_u16()
    }

    fn thread(&self, title: &str, node: Option<&str>, project: Option<&str>) -> String {
        let id = store::create_task(
            &self.state.db,
            CreateOrchTaskParams {
                title: title.to_string(),
                goal: title.to_string(),
                project_id: project.map(str::to_string),
                agent_id: "claude".to_string(),
                model: "opus-high".to_string(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        self.update(
            &id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Paused),
                node_id: node.map(|n| Some(n.to_string())),
                ..Default::default()
            },
        );
        id
    }

    fn update(&self, id: &str, patch: UpdateOrchTaskParams) {
        store::update_task(&self.state.db, id, patch).unwrap();
    }

    fn close(&self, id: &str) {
        self.update(
            id,
            UpdateOrchTaskParams {
                acknowledged_at: Some(Some("2026-01-01T00:00:00Z".to_string())),
                ..Default::default()
            },
        );
    }

    fn run_sql(&self, sql: &str) {
        self.state
            .db
            .with_conn(|conn| conn.execute_batch(sql).map_err(text))
            .unwrap();
    }

    fn worker(&self, id: &str, url: &str) {
        self.run_sql(&format!(
            "INSERT INTO worker_nodes(id,name,tailscale_url,token_secret_key,auto_sync_configs,created_at,updated_at)
             VALUES('{id}','{id}','{url}','{key}',0,'2026','2026')",
            key = worker_token_secret_key(id)
        ));
        self.state
            .mcp
            .secrets()
            .set(&worker_token_secret_key(id), &format!("{id}-token"))
            .unwrap();
    }

    fn workspace(&self) {
        self.run_sql(&format!(
            "INSERT INTO projects(id,name,path,default_node_id,created_at,updated_at)
             VALUES('p1','Roger','/Users/me/roger','{MINI}','2026','2026');
             INSERT INTO workspace_repos(project_id,repo_id,github_repo,is_main,path)
             VALUES('p1','r1','acme/roger',1,'/Users/me/roger');"
        ));
    }

    fn home(&self, id: &str) -> Option<String> {
        self.state.db.with_conn(|conn| home_of(conn, id)).unwrap()
    }

    fn title(&self, id: &str) -> Option<String> {
        store::get_task(&self.state.db, id)
            .unwrap()
            .map(|t| t.title)
    }

    fn rename(&self, id: &str, title: &str) {
        self.state
            .db
            .with_conn(|conn| {
                conn.execute("UPDATE orch_tasks SET title=?2 WHERE id=?1", [id, title])
                    .map_err(text)
            })
            .unwrap();
    }

    fn count(&self, sql: &str) -> i64 {
        self.state
            .db
            .with_conn(|conn| conn.query_row(sql, [], |r| r.get(0)).map_err(text))
            .unwrap()
    }

    fn up_to_date(&self) -> bool {
        let status = crate::sync::status(&self.state).unwrap();
        status.state == SyncState::UpToDate && status.waiting == 0
    }
}

async fn until<F, Fut>(what: &str, mut done: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !done().await {
        assert!(std::time::Instant::now() < deadline, "never saw {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

struct Threads {
    local: String,
    remote: String,
    finished: String,
}

async fn source() -> (Mac, Threads) {
    let mac = Mac::open(temp("source"), "book", false).await;
    mac.worker(MINI, "http://127.0.0.1:9");
    mac.worker(OTHER, "http://127.0.0.1:10");
    mac.workspace();
    let local = mac.thread("On the book", None, Some("p1"));
    let remote = mac.thread("On a worker", Some(OTHER), Some("p1"));
    let finished = mac.thread("Finished", Some(MINI), Some("p1"));
    mac.close(&finished);
    (
        mac,
        Threads {
            local,
            remote,
            finished,
        },
    )
}

fn spec<'a>(mac: &'a Mac, handed: &'a [String]) -> CopySpec<'a> {
    CopySpec {
        source_machine: mac.state.sync.machine(),
        source_name: "book",
        hub_machine: HUB,
        mini_node: MINI,
        handed,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hub_made_from_the_copy_and_this_mac_agree_on_who_owns_what() {
    let (book, threads) = source().await;
    let Threads {
        local,
        remote,
        finished,
    } = &threads;
    let handed = handover_threads(&book.state, MINI).unwrap();
    assert_eq!(handed, std::slice::from_ref(remote));

    let out = temp("hub");
    safe_copy(&book.state, &out, &spec(&book, &handed)).unwrap();
    hand_over(&book.state, &handed, HUB).unwrap();

    let hub = Mac::open(out, "mini", true).await;
    assert_eq!(hub.state.sync.machine(), HUB);
    let book_id = book.state.sync.machine().to_string();
    assert_eq!(hub.home(remote), None);
    assert_eq!(hub.home(local).as_deref(), Some(book_id.as_str()));
    assert_eq!(hub.home(finished).as_deref(), Some(book_id.as_str()));

    let address = format!("http://127.0.0.1:{}", hub.port);
    let body = json!({ "address": address, "token": "mini-token" });
    assert_eq!(book.call(Method::PUT, body).await, 200);
    until("up to date", || async { book.up_to_date() }).await;

    hub.rename(remote, "Changed on the hub");
    book.rename(local, "Changed on the book");
    until("both changes across", || async {
        book.title(remote).as_deref() == Some("Changed on the hub")
            && hub.title(local).as_deref() == Some("Changed on the book")
    })
    .await;
    until("up to date again", || async { book.up_to_date() }).await;

    for mac in [&book, &hub] {
        assert_eq!(mac.count("SELECT count(*) FROM sync_clashes"), 0);
        assert_eq!(mac.count("SELECT count(*) FROM orch_tasks"), 3);
        assert_eq!(mac.count("SELECT count(*) FROM projects"), 1);
    }
    assert_eq!(book.home(remote).as_deref(), Some(HUB));
    assert_eq!(book.home(local), None);
    assert_eq!(book.home(finished), None);
    assert_eq!(hub.home(remote), None);
    assert_eq!(hub.home(local).as_deref(), Some(book_id.as_str()));

    assert_eq!(book.call(Method::DELETE, Value::Null).await, 200);
    take_back(&book.state, &handed).unwrap();
    assert_eq!(book.home(remote), None);
    assert_eq!(
        book.count(&format!(
            "SELECT count(*) FROM sync_rows WHERE row_id='{remote}' AND home='{book_id}' AND source=''"
        )),
        1
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn handing_over_again_after_syncing_was_once_on_is_still_not_sent_as_this_macs() {
    let (book, threads) = source().await;
    let remote = &threads.remote;
    let handed = vec![remote.clone()];
    let unreachable = json!({ "address": "http://127.0.0.1:9", "token": "t" });
    assert_eq!(book.call(Method::PUT, unreachable).await, 200);
    assert_eq!(book.call(Method::DELETE, Value::Null).await, 200);
    let recorded = |home: &str| {
        book.count(&format!(
            "SELECT count(*) FROM sync_rows WHERE tbl='orch_tasks' AND row_id='{remote}' AND home='{home}'"
        ))
    };

    hand_over(&book.state, &handed, HUB).unwrap();
    assert_eq!(
        (book.home(remote).as_deref(), recorded(HUB)),
        (Some(HUB), 1)
    );
    take_back(&book.state, &handed).unwrap();
    assert_eq!(
        (book.home(remote), recorded(book.state.sync.machine())),
        (None, 1)
    );

    let missing = vec![remote.clone(), "task_missing".to_string()];
    assert!(hand_over(&book.state, &missing, HUB).is_err());
    assert_eq!((book.home(remote), recorded(HUB)), (None, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_copy_for_the_hub_carries_nothing_that_belongs_only_to_this_mac() {
    let (book, threads) = source().await;
    let (local, remote) = (&threads.local, &threads.remote);
    for chat_id in [local, remote] {
        book.state
            .db
            .upsert_acp_session(&PersistedAcpSession {
                chat_id: chat_id.clone(),
                agent_id: "claude".to_string(),
                cwd: "/w".to_string(),
                session_id: format!("s-{chat_id}"),
                sent_message_ids: Vec::new(),
                model: String::new(),
                last_context_size: None,
            })
            .unwrap();
    }
    book.state
        .db
        .patch_settings(PatchSettingsReq {
            projects_root: Some("/Users/me/code".to_string()),
            claude_cli_path: Some("/Users/me/bin/claude".to_string()),
            node_routing_excluded_nodes: Some(vec!["local".into(), MINI.into(), OTHER.into()]),
            ticket_manager_autopilot: Some(true),
            ..Default::default()
        })
        .unwrap();
    fs::write(book.dir.join("attachments/a.txt"), b"hello").unwrap();
    fs::write(book.dir.join("mcp_servers.json"), b"[]").unwrap();
    fs::write(book.dir.join("terminal_cards.json"), b"[]").unwrap();
    book.state
        .mcp
        .secrets()
        .set("mcp/api/oauth", "grant")
        .unwrap();
    for secret in ["hub_token", "mcp_secrets.key"] {
        if !book.dir.join(secret).exists() {
            fs::write(book.dir.join(secret), b"secret").unwrap();
        }
    }
    for secret in ["hub_token", "mcp_secrets.key", "mcp_secrets.json"] {
        assert!(book.dir.join(secret).is_file(), "{secret}");
    }
    fs::create_dir_all(book.dir.join("worktrees/x")).unwrap();
    fs::write(book.dir.join("worktrees/x/code.rs"), b"code").unwrap();

    let out = temp("copy");
    let handed = vec![remote.clone()];
    let files = safe_copy(&book.state, &out, &spec(&book, &handed)).unwrap();
    for present in [
        "clankers.db",
        "machine_id",
        "attachments/a.txt",
        "mcp_servers.json",
    ] {
        assert!(files.contains(&PathBuf::from(present)), "{present}");
    }
    for absent in [
        "hub_token",
        "mcp_secrets.key",
        "mcp_secrets.json",
        "terminal_cards.json",
        "worktrees/x/code.rs",
    ] {
        assert!(!out.join(absent).exists(), "{absent}");
    }
    assert_eq!(
        fs::read_to_string(out.join("machine_id")).unwrap().trim(),
        HUB
    );

    let copy = Connection::open(out.join("clankers.db")).unwrap();
    let one = |sql: &str| -> String { copy.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        one("SELECT value FROM sync_state WHERE key='machine'"),
        book.state.sync.machine()
    );
    assert_eq!(
        one("SELECT group_concat(id || ':' || enabled) FROM worker_nodes"),
        format!("{OTHER}:0")
    );
    assert_eq!(
        one("SELECT path || ':' || COALESCE(default_node_id,'') FROM projects"),
        ":"
    );
    assert_eq!(one("SELECT path FROM workspace_repos"), "");
    assert_eq!(
        one("SELECT group_concat(chat_id) FROM acp_sessions"),
        *remote
    );
    let settings: AppSettings =
        serde_json::from_str(&one("SELECT value_json FROM settings WHERE key='app'")).unwrap();
    assert_eq!(settings.projects_root, "");
    assert_eq!(settings.claude_cli_path, "");
    assert_eq!(settings.node_routing_excluded_nodes, [OTHER]);
    assert!(!settings.ticket_manager_autopilot && settings.compute_queue_paused);

    assert_eq!(
        book.count("SELECT count(*) FROM sqlite_master WHERE name='sync_state'"),
        0
    );
    assert_eq!(book.home(remote), None);
    assert_eq!(
        book.count("SELECT count(*) FROM worker_nodes WHERE enabled=1"),
        2
    );
    assert_eq!(book.count("SELECT count(*) FROM acp_sessions"), 2);
    assert_eq!(
        book.state.db.get_settings().unwrap().projects_root,
        "/Users/me/code"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_backup_is_private_and_the_keys_leave_out_the_minis() {
    let (book, _) = source().await;
    book.state
        .mcp
        .secrets()
        .set("mcp/api/oauth", "grant")
        .unwrap();
    fs::write(book.dir.join("attachments/a.txt"), b"hello").unwrap();
    fs::create_dir_all(book.dir.join("worktrees/x")).unwrap();
    fs::write(book.dir.join("worktrees/x/code.rs"), b"code").unwrap();

    let dest = temp("backup");
    backup(&book.state, &dest).unwrap();
    for present in [
        "clankers.db",
        "machine_id",
        "mcp_secrets.json",
        "attachments/a.txt",
    ] {
        assert!(dest.join(present).is_file(), "{present}");
    }
    assert!(!dest.join("worktrees").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| fs::metadata(dest.join(path)).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(""), mode("attachments")), (0o700, 0o700));
        assert_eq!(
            (mode("clankers.db"), mode("attachments/a.txt")),
            (0o600, 0o600)
        );
    }
    assert!(data_size(&book.state).unwrap() > 5);

    let keys = export_keys(&book.state, MINI).unwrap();
    assert_eq!(keys.get("mcp/api/oauth").map(String::as_str), Some("grant"));
    assert!(keys.contains_key(&worker_token_secret_key(OTHER)));
    assert!(!keys.contains_key(&worker_token_secret_key(MINI)));

    let repos = repos(&book.state).unwrap();
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].remote_url, "https://github.com/acme/roger.git");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_unfinished_threads_count_and_pausing_can_be_undone() {
    let (book, threads) = source().await;
    let remote = &threads.remote;
    assert_eq!(
        unfinished_threads_on(&book.state, MINI).unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        unfinished_threads_on(&book.state, OTHER).unwrap(),
        ["On a worker"]
    );
    assert!(busy_worker_threads(&book.state, &[])
        .await
        .unwrap()
        .is_empty());
    book.update(
        remote,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Running),
            ..Default::default()
        },
    );
    assert_eq!(
        busy_worker_threads(&book.state, &[]).await.unwrap(),
        ["On a worker"]
    );
    assert!(busy_worker_threads(&book.state, &[OTHER.to_string()])
        .await
        .unwrap()
        .is_empty());

    pause(&book.state).unwrap();
    let paused = book.state.db.get_settings().unwrap();
    assert!(!paused.ticket_manager_autopilot && paused.compute_queue_paused);
    restore_settings(&book.state, true, false).unwrap();
    let restored = book.state.db.get_settings().unwrap();
    assert!(restored.ticket_manager_autopilot && !restored.compute_queue_paused);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_switched_off_worker_has_no_connection_left_until_switched_on() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let open = Arc::new(AtomicUsize::new(0));
    let counted = open.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let open = counted.clone();
            tokio::spawn(async move {
                if let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await {
                    open.fetch_add(1, Ordering::SeqCst);
                    while let Some(Ok(_)) = socket.next().await {}
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            });
        }
    });
    let mac = Mac::open(temp("worker"), "book", false).await;
    mac.worker(OTHER, &url);
    let ids = vec![OTHER.to_string()];
    let connected = || async { open.load(Ordering::SeqCst) == 1 };

    switch_workers_on(&mac.state, &ids).await.unwrap();
    until("connected", connected).await;
    switch_workers_off(&mac.state, &ids).await.unwrap();
    assert!(
        !mac.state
            .db
            .get_worker_node(OTHER)
            .unwrap()
            .unwrap()
            .enabled
    );
    until("hung up", || async { open.load(Ordering::SeqCst) == 0 }).await;
    mac.state
        .workers
        .ensure_connection(mac.state.app.clone(), OTHER.to_string())
        .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(open.load(Ordering::SeqCst), 0);

    switch_workers_on(&mac.state, &ids).await.unwrap();
    until("connected again", connected).await;
    switch_workers_off(&mac.state, &ids).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn the_hub_takes_no_project_work_and_keeps_tables_the_copy_does_not_know() {
    let (book, threads) = source().await;
    book.run_sql(
        "CREATE TABLE unknown_to_the_copy(id TEXT PRIMARY KEY, node_id TEXT);
         INSERT INTO unknown_to_the_copy VALUES('turn', 'node_other');",
    );
    let out = temp("hub-pass-through");
    safe_copy(&book.state, &out, &spec(&book, std::slice::from_ref(&threads.remote))).unwrap();

    let copy = Connection::open(out.join("clankers.db")).unwrap();
    let one = |sql: &str| -> String { copy.query_row(sql, [], |r| r.get(0)).unwrap() };
    let settings: AppSettings =
        serde_json::from_str(&one("SELECT value_json FROM settings WHERE key='app'")).unwrap();
    assert!(settings.local_no_project_work);
    assert_eq!(
        one("SELECT id || ':' || node_id FROM unknown_to_the_copy"),
        "turn:node_other"
    );
    assert!(!book.state.db.get_settings().unwrap().local_no_project_work);
}
