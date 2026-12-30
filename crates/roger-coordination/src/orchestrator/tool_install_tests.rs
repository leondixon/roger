use super::lifecycle_fixture::Fixture;
use super::merge_gate_tests::{
    commit, gated, pair, ready, run_no_project_work, settled, within_deadline, PASSING, RULES,
    TOKEN,
};
use super::store::UpdateOrchTaskParams;
use super::types::{MergeCheckState, OrchTask, OrchTaskStatus};
use crate::runtime::toolchain::stand_ins::StandIns;
use crate::state::AuthContext;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use roger_protocol::{ActionState, TerminalBufferResponse, TerminalCard, ToolId};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::Duration;

const PASSWORD: &str = "correct-horse-battery";

struct Bench {
    tools: StandIns,
    f: Fixture,
    worker: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Bench {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.abort();
        }
    }
}

impl Bench {
    async fn local() -> Self {
        let tools = StandIns::new();
        let f = gated(RULES).await;
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("cargo"))
            .find(|path| path.is_file())
            .unwrap();
        let dir = tools.path().display().to_string();
        let shims = f.tmp.join("shims");
        std::fs::create_dir_all(&shims).unwrap();
        let shim = shims.join("cargo");
        std::fs::write(
            &shim,
            format!(
                "#!/bin/sh\n[ -f '{dir}/no-rust' ] && exit 127\n\
                 [ \"$1\" = nextest ] || exec '{}' \"$@\"\n\
                 [ -f '{dir}/cargo-nextest' ] || {{ echo 'error: no such command: `nextest`' >&2; exit 101; }}\n\
                 exit 0",
                real.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
        for tool in ["git", "node", "claude-code", "github-cli", "rust"] {
            tools.script(tool, "echo 1.0");
        }
        std::env::set_var("SHELL", "/bin/sh");
        let path = std::env::var_os("PATH").unwrap();
        let dirs = std::iter::once(shims).chain(std::env::split_paths(&path));
        std::env::set_var("PATH", std::env::join_paths(dirs).unwrap());
        Self {
            tools,
            f,
            worker: None,
        }
    }

    async fn with_worker() -> Self {
        let mut bench = Self::local().await;
        let f = &bench.f;
        let data = f.tmp.join("worker-data");
        std::fs::create_dir_all(&data).unwrap();
        let (addr, handle) =
            crate::worker::server::spawn_worker_server_for_test(data.clone(), TOKEN.to_string(), false)
                .await
                .unwrap();
        bench.worker = Some(handle);
        // why: the worker's build queue would start this test program in place of Roger.
        std::fs::remove_dir_all(data.join("build-slots/bin")).unwrap();
        let url = format!("http://{addr}");
        let repo_id = f
            .state
            .db
            .get_project(&f.project_id)
            .unwrap()
            .unwrap()
            .main_repo()
            .unwrap()
            .repo_id
            .clone();
        let linked = f
            .client
            .put(format!("{url}/worker/repos/{repo_id}/path"))
            .bearer_auth(TOKEN)
            .json(&json!({ "path": f.repo.to_string_lossy() }))
            .send()
            .await
            .unwrap();
        assert!(linked.status().is_success());
        pair(&f.state, &url);
        f.state.workers.test_node(&f.state, "mini").await.unwrap();
        run_no_project_work(&f.state);
        bench
    }

    fn installer(&self, body: &str) {
        self.tools.script("roger-backend", body);
    }

    fn installs_nextest(&self) -> String {
        let path = self.tools.path().join("cargo-nextest");
        format!("printf '#!/bin/sh\\necho 1.0\\n' > '{0}'; chmod +x '{0}'", path.display())
    }

    async fn held(&self, title: &str) -> OrchTask {
        let (task, dir) = ready(&self.f, title).await;
        commit(&dir, "other/src/lib.rs", PASSING);
        self.f.merge(&task.id, None).await;
        let held = settled(&self.f, &task.id).await;
        assert_eq!(held.merge_check.as_ref().unwrap().state, MergeCheckState::Unavailable);
        held
    }

    async fn install(&self, machine: &str, tool: &str, then: Value) -> (u16, Value) {
        self.f
            .post(
                &format!("/api/machines/{machine}/tools/{tool}/install"),
                Some(json!({ "then": then })),
            )
            .await
    }

    async fn card(&self, what: &str, done: impl Fn(&TerminalCard) -> bool) -> TerminalCard {
        for _ in 0..600 {
            if let Some(card) = self.f.state.terminal_cards.list().into_iter().find(&done) {
                return card;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no card {what}: {:?}", self.f.state.terminal_cards.list());
    }

    async fn no_cards_left(&self) {
        for _ in 0..300 {
            if self.f.state.terminal_cards.list().is_empty() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("still open: {:?}", self.f.state.terminal_cards.list());
    }

    async fn output(&self, card: &TerminalCard) -> String {
        let id = card.action_terminal_id.as_deref().unwrap();
        let buffer: TerminalBufferResponse = self
            .f
            .client
            .get(format!("{}/api/terminals/{id}/buffer", self.f.base))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        String::from_utf8(STANDARD.decode(buffer.data_b64).unwrap()).unwrap()
    }
}

fn run_again(task: &OrchTask) -> Value {
    json!({ "kind": "run_merge_again", "task_id": task.id })
}

fn files_with(dir: &Path, needle: &[u8]) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_with(&path, needle));
        } else if std::fs::read(&path)
            .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
        {
            found.push(path.display().to_string());
        }
    }
    found
}

#[tokio::test]
async fn installing_nextest_on_the_worker_merges_the_held_thread() {
    within_deadline(async {
        let bench = Bench::with_worker().await;
        let held = bench.held("held for nextest").await;
        let check = held.merge_check.clone().unwrap();
        assert_eq!(check.reason.as_deref(), Some("cargo nextest is not installed on Mini."));
        let missing = check.missing_tool.unwrap();
        assert_eq!((missing.tool, missing.node_id.as_deref()), (ToolId::CargoNextest, Some("mini")));

        bench.installer("echo \"$@\"; echo no network; exit 4");
        let (status, body) = bench.install("mini", "cargo-nextest", run_again(&held)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["title"], "Install cargo nextest");
        let failed = bench
            .card("failed", |c| c.action_state == Some(ActionState::Failed { exit_code: Some(4) }))
            .await;
        let output = bench.output(&failed).await;
        assert!(output.contains("tools install cargo-nextest") && output.contains("no network"));
        assert!(bench.f.get(&held.id).merged_at.is_none());

        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let mut events = bench.f.state.events.subscribe();
        let log = seen.clone();
        tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                log.lock().unwrap().push_str(&serde_json::to_string(&event).unwrap());
            }
        });
        bench.installer(&format!(
            "printf 'Password:'; stty -echo; read secret; stty echo; [ \"$secret\" = {PASSWORD} ] || exit 5; {}",
            bench.installs_nextest()
        ));
        let (status, body) = bench.install("mini", "cargo-nextest", run_again(&held)).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["id"], failed.id, "the same card tries again");
        let asking = bench
            .card("asking", |c| c.action_state == Some(ActionState::NeedsPassword))
            .await;
        let (_, joined) = bench.install("mini", "cargo-nextest", run_again(&held)).await;
        assert_eq!(joined["id"], asking.id, "a second press joins the running install");
        let terminal = asking.action_terminal_id.clone().unwrap();
        let (status, body) = bench
            .f
            .post(
                &format!("/api/terminals/{terminal}/input"),
                Some(json!({ "data": format!("{PASSWORD}\n") })),
            )
            .await;
        assert_eq!(status, 200, "{body}");

        let merged = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let task = bench.f.get(&held.id);
                if task.merged_at.is_some() {
                    return task;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the merge should carry on");
        assert_eq!(merged.merge_check.unwrap().missing_tool, None);
        bench.no_cards_left().await;

        assert!(!seen.lock().unwrap().contains(PASSWORD));
        assert!(!seen.lock().unwrap().contains(&STANDARD.encode(PASSWORD)));
        assert_eq!(files_with(&bench.f.tmp, PASSWORD.as_bytes()), Vec::<String>::new());
        let messages = super::store::list_task_messages(&bench.f.state.db, &held.id).unwrap();
        assert!(messages.iter().all(|m| !m.content.contains("terminal")), "{messages:?}");
    })
    .await;
}

#[tokio::test]
async fn a_missing_cargo_is_reported_as_rust_and_a_cancelled_merge_stays_cancelled() {
    within_deadline(async {
        let bench = Bench::local().await;
        let no_rust = bench.tools.path().join("no-rust");
        std::fs::write(&no_rust, "").unwrap();
        let held = bench.held("held for rust").await;
        let missing = held.merge_check.clone().unwrap().missing_tool.unwrap();
        assert_eq!((missing.tool, missing.node_id), (ToolId::Rust, None));

        let release = bench.tools.path().join("release");
        bench.installer(&format!(
            "while [ ! -f '{}' ]; do sleep 0.05; done; rm '{}'; {}",
            release.display(),
            no_rust.display(),
            bench.installs_nextest()
        ));
        let (status, body) = bench.install("local", "rust", run_again(&held)).await;
        assert_eq!(status, 200, "{body}");
        bench.f.patch(
            &held.id,
            UpdateOrchTaskParams {
                merge_blocker: Some(None),
                merge_check: Some(None),
                ..Default::default()
            },
        );
        std::fs::write(&release, "").unwrap();
        bench.no_cards_left().await;
        let task = bench.f.get(&held.id);
        assert!(task.merged_at.is_none() && !task.merge_queued, "{task:?}");
    })
    .await;
}

#[tokio::test]
async fn a_thread_stopped_by_a_missing_node_is_retried_after_the_install() {
    within_deadline(async {
        let bench = Bench::local().await;
        let (task, _) = ready(&bench.f, "needs node").await;
        let error = "Claude Code needs Node.js to run. Open setup to fix it.";
        bench.f.patch(
            &task.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some(error.to_string())),
                ..Default::default()
            },
        );
        bench.installer("exit 0");
        let then = json!({ "kind": "retry_thread", "task_id": task.id });
        let (status, body) = bench.install("local", "cargo-nextest", then.clone()).await;
        assert_eq!(status, 409, "{body}");
        let (status, body) = bench.install("local", "node", then).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["command"], "roger-backend tools install node claude-code --sign-in");
        tokio::time::timeout(Duration::from_secs(30), async {
            while bench.f.get(&task.id).error.as_deref() == Some(error) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the thread should be retried");
    })
    .await;
}

#[tokio::test]
async fn installs_refuse_agents_unknown_tools_and_machines_that_cannot() {
    within_deadline(async {
        let bench = Bench::with_worker().await;
        let f = &bench.f;
        let (status, _) = bench.install("local", "left-pad", Value::Null).await;
        assert_eq!(status, 400);
        let (status, _) = bench.install("nowhere", "git", Value::Null).await;
        assert_eq!(status, 404);

        let (task, _) = ready(f, "an agent").await;
        let info = f.state.session_tokens.mint(&task.id, "mock", "/tmp");
        let app = crate::test_app::build_app(f.state.clone(), Default::default())
            .layer(axum::Extension(AuthContext::AgentSession(info)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let agent_base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let refused = f
            .client
            .post(format!("{agent_base}/api/machines/local/tools/git/install"))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), 403);

        for (terminals, wanted) in [
            (true, "Update Mini to install from here."),
            (
                false,
                "Terminals are off on Mini. Run this there: roger-backend tools install git",
            ),
        ] {
            let mut node = f.state.db.get_worker_node("mini").unwrap().unwrap();
            node.capabilities.supports_tool_install = false;
            node.capabilities.supports_terminal = terminals;
            f.state.db.delete_worker_node("mini").unwrap();
            f.state.db.insert_worker_node(&node).unwrap();
            let (status, body) = bench.install("mini", "git", Value::Null).await;
            assert_eq!((status, body["error"].as_str()), (409, Some(wanted)));
        }
        assert!(f.state.terminal_cards.list().is_empty());
    })
    .await;
}
