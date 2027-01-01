//! Live status links: one status rule, the lookup, `status_get`, publish warnings and deletion.

use super::blockers;
use super::lifecycle_fixture::{fixture, within_deadline, Fixture};
use super::routes::discard_unstarted_task;
use super::status_refs::{self, thread_status};
use super::store::{self, UpdateOrchTaskParams};
use super::types::{OrchEvent, OrchTask, OrchTaskStatus};
use crate::integrations::external::test_stub::spawn_linear_reply_stub;
use crate::integrations::external::ExternalIntegrations;
use serde_json::{json, Value};

#[test]
fn thread_status_matches_the_cases_shared_with_the_ui() {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../../../roger-backend/tests/fixtures/threadStatus.json")).unwrap();
    assert!(!cases.is_empty());
    for case in cases {
        let mut task = json!({
            "id": "otask_1", "title": "Thread", "goal": "Goal", "status": "queued",
            "project_id": null, "branch": null, "worktree_path": null,
            "agent_id": "mock", "model": "mock-default", "latest_summary": "",
            "current_activity": null, "error": null,
            "created_at": "2026-12-23T10:00:00Z", "updated_at": "2026-12-23T10:00:00Z"
        });
        task.as_object_mut()
            .unwrap()
            .extend(case["task"].as_object().unwrap().clone());
        let task: OrchTask = serde_json::from_value(task).unwrap();
        let (label, tone) = thread_status(&task);
        assert_eq!(
            (label, serde_json::to_value(tone).unwrap()),
            (case["label"].as_str().unwrap(), case["tone"].clone()),
            "{}",
            case["name"]
        );
    }
}

async fn status(f: &Fixture, refs: &str) -> (u16, Value) {
    let resp = f
        .client
        .get(format!("{}/api/orchestrator/status", f.base))
        .query(&[("refs", refs)])
        .send()
        .await
        .unwrap();
    (resp.status().as_u16(), resp.json().await.unwrap())
}

async fn call_tool(
    f: &Fixture,
    role: &str,
    token: Option<&str>,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    let mut request = f
        .client
        .post(format!("{}/mcp/orchestrator?role={role}", f.base))
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let resp: Value = request.send().await.unwrap().json().await.unwrap();
    let text = resp["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{resp}"))
        .to_string();
    if resp["result"]["isError"] == true {
        return Err(text);
    }
    Ok(serde_json::from_str(&text).unwrap())
}

async fn delete(f: &Fixture, id: &str) {
    let resp = f
        .client
        .delete(format!("{}/api/orchestrator/tasks/{id}", f.base))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
}

/// What deleting a thread left behind before `task_deleted` existed.
fn delete_without_event(f: &Fixture, id: &str) {
    let task = f.get(id);
    f.state
        .orchestrator
        .publish_event(&f.state, OrchEvent::TaskUpdated { task });
    assert!(store::delete_task(&f.state.db, id).unwrap());
}

fn mark_merged(f: &Fixture, id: &str) {
    f.patch(
        id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            merged_at: Some(Some(store::now_rfc3339())),
            ..Default::default()
        },
    );
}

fn summary(item: &Value) -> (&str, &str, &str) {
    (
        item["found"].as_str().unwrap(),
        item["label"].as_str().unwrap(),
        item["tone"].as_str().unwrap(),
    )
}

#[tokio::test]
async fn threads_resolve_whether_live_discarded_or_never_seen() {
    within_deadline(async {
        let f = fixture().await;
        let working = f.bare_thread("Orbit [mock] a\\b", None);
        f.patch(
            &working.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Running),
                current_activity: Some(Some(format!("Reading\n{}", "x".repeat(300)))),
                ..Default::default()
            },
        );
        let failed = f.bare_thread("failed", None);
        f.patch(
            &failed.id,
            UpdateOrchTaskParams {
                status: Some(OrchTaskStatus::Failed),
                error: Some(Some("boom".into())),
                ..Default::default()
            },
        );
        let mock_a = f.bare_thread("mock A", None);
        let mock_b = f.bare_thread("mock B", None);
        let waiting = f.bare_thread("waiting", None);
        blockers::block(
            &f.state,
            &waiting.id,
            &[mock_a.id.clone(), mock_b.id.clone()],
            None,
        )
        .await
        .unwrap();

        let discarded = f.bare_thread("discarded", None);
        delete(&f, &discarded.id).await;
        let merged = f.bare_thread("merged then discarded", None);
        mark_merged(&f, &merged.id);
        delete(&f, &merged.id).await;
        let legacy = f.bare_thread("legacy", None);
        delete_without_event(&f, &legacy.id);
        let legacy_merged = f.bare_thread("legacy merged", None);
        mark_merged(&f, &legacy_merged.id);
        delete_without_event(&f, &legacy_merged.id);

        let refs = [
            working.id.as_str(),
            &failed.id,
            &waiting.id,
            &discarded.id,
            &merged.id,
            &legacy.id,
            &legacy_merged.id,
            "otask_never",
        ];
        let requested = format!("{},{}, {}", refs.join(","), working.id, failed.id);
        let (code, body) = status(&f, &requested).await;
        assert_eq!(code, 200, "{body}");
        let items = body["items"].as_array().unwrap();
        let order: Vec<&str> = items.iter().map(|i| i["ref"].as_str().unwrap()).collect();
        assert_eq!(order, refs);

        assert_eq!(summary(&items[0]), ("live", "Building", "live"));
        assert_eq!(items[0]["kind"], "thread");
        assert_eq!(
            items[0]["link"],
            format!("[Orbit \\[mock\\] a\\\\b](status:{})", working.id)
        );
        let detail = items[0]["detail"].as_str().unwrap();
        assert!(
            detail.starts_with("Reading x") && detail.chars().count() == 180,
            "{detail}"
        );
        assert_eq!(items[0]["issue"], Value::Null);

        assert_eq!(summary(&items[1]), ("live", "Failed", "fail"));
        assert_eq!(items[1]["detail"], "boom");
        assert_eq!(summary(&items[2]), ("live", "Blocked", "muted"));
        assert_eq!(items[2]["detail"], "Waiting for “mock A” and “mock B”");

        assert_eq!(summary(&items[3]), ("discarded", "Deleted", "muted"));
        assert_eq!(items[3]["title"], "discarded");
        assert_eq!(summary(&items[4]), ("discarded", "Merged", "done"));
        assert_eq!(items[4]["title"], "merged then discarded");
        assert_eq!(summary(&items[5]), ("discarded", "Deleted", "muted"));
        assert_eq!(items[5]["title"], "legacy");
        assert_eq!(summary(&items[6]), ("discarded", "Merged", "done"));
        assert_eq!(items[6]["title"], "legacy merged");

        assert_eq!(summary(&items[7]), ("unknown", "Unknown thread", "muted"));
        assert_eq!(items[7]["title"], Value::Null);
        assert_eq!(items[7]["link"], Value::Null);
    })
    .await
}

#[tokio::test]
async fn bad_refs_are_rejected() {
    within_deadline(async {
        let f = fixture().await;
        for refs in [
            "nonsense",
            "abc-1",
            "A-1",
            "ABC-",
            "otask_",
            "otask_ok,ABC-1x",
        ] {
            let (code, body) = status(&f, refs).await;
            assert_eq!(code, 400, "{refs}: {body}");
            let bad = refs.rsplit(',').next().unwrap();
            assert!(body["error"].as_str().unwrap().contains(bad), "{body}");
        }
        assert_eq!(status(&f, " , ").await.0, 400);
        let many: Vec<String> = (0..51).map(|n| format!("otask_{n}")).collect();
        assert_eq!(status(&f, &many.join(",")).await.0, 400);
        assert_eq!(status(&f, &many[..50].join(",")).await.0, 200);
        let repeated = vec!["otask_same"; 60].join(",");
        assert_eq!(status(&f, &repeated).await.0, 200);
    })
    .await
}

fn linear_node(identifier: &str, state: &str, state_type: &str) -> Value {
    json!({
        "id": format!("lin-{identifier}"),
        "identifier": identifier,
        "title": format!("Title {identifier}"),
        "description": "Description",
        "priorityLabel": "High",
        "url": format!("https://linear.app/test/issue/{identifier}"),
        "updatedAt": "2026-12-23T10:00:00.000Z",
        "state": { "name": state, "type": state_type, "color": "#f2c94c" },
        "assignee": { "name": "Alice" },
        "labels": { "nodes": [{ "name": "backend" }] }
    })
}

async fn look_up(f: &Fixture, external: ExternalIntegrations, refs: &[&str]) -> Vec<Value> {
    let mut state = f.state.clone();
    state.external = external;
    let refs: Vec<String> = refs.iter().map(|r| r.to_string()).collect();
    let items = status_refs::lookup(&state, &refs).await.unwrap();
    serde_json::to_value(items)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn set_linear_key(f: &Fixture, key: &str) {
    let mut settings = f.state.db.get_settings().unwrap();
    settings.linear_api_key = key.into();
    f.state.db.save_settings(&settings).unwrap();
}

#[tokio::test]
async fn linear_issues_are_fetched_in_one_request_and_never_fail_the_threads() {
    within_deadline(async {
        let f = fixture().await;
        let thread = f.bare_thread("thread", None);

        if std::env::var("LINEAR_API_KEY").is_err() {
            let unused = ExternalIntegrations::with_base_urls("http://127.0.0.1:1/graphql", "");
            let items = look_up(&f, unused, &["ABC-1", &thread.id]).await;
            assert_eq!(
                summary(&items[0]),
                ("unavailable", "Status unavailable", "muted")
            );
            assert!(items[0]["detail"]
                .as_str()
                .unwrap()
                .contains("not configured"));
            assert_eq!(summary(&items[1]), ("live", "Queued", "muted"));
        }

        set_linear_key(&f, "lin_test_key");
        let mut uncoloured = linear_node("XY2-7", "Todo", "unstarted");
        uncoloured["state"].as_object_mut().unwrap().remove("color");
        let reply = json!({ "data": { "issues": { "nodes": [
            uncoloured,
            linear_node("ABC-2", "Done", "completed"),
            linear_node("ABC-1", "In Review", "started"),
        ] } } });
        let (external, requests, stub) = spawn_linear_reply_stub(200, reply.to_string()).await;
        let items = look_up(
            &f,
            external,
            &["ABC-1", &thread.id, "ABC-2", "XY2-7", "ABC-4", "ABC-1"],
        )
        .await;
        stub.abort();
        let order: Vec<&str> = items.iter().map(|i| i["ref"].as_str().unwrap()).collect();
        assert_eq!(order, ["ABC-1", &thread.id, "ABC-2", "XY2-7", "ABC-4"]);
        assert_eq!(summary(&items[0]), ("live", "In Review", "live"));
        assert_eq!(items[0]["kind"], "linear");
        assert_eq!(items[0]["title"], "Title ABC-1");
        assert_eq!(items[0]["link"], "[ABC-1](status:ABC-1)");
        assert_eq!(items[0]["updated_at"], "2026-12-23T10:00:00.000Z");
        assert_eq!(items[0]["issue"]["status_type"], "started");
        assert_eq!(items[0]["issue"]["status_color"], "#f2c94c");
        assert_eq!(items[0]["issue"]["assignee"], "Alice");
        assert_eq!(items[0]["issue"]["labels"], json!(["backend"]));
        assert_eq!(summary(&items[2]), ("live", "Done", "done"));
        assert_eq!(summary(&items[3]), ("live", "Todo", "muted"));
        assert!(items[3]["issue"].get("status_color").is_none());
        assert_eq!(summary(&items[4]), ("unknown", "Unknown issue", "muted"));
        assert_eq!(items[4]["title"], Value::Null);
        assert_eq!(items[4]["link"], Value::Null);

        {
            let requests = requests.read().unwrap();
            assert_eq!(requests.len(), 1);
            assert_eq!(
                requests[0]["variables"]["filter"],
                json!({ "or": [
                    { "team": { "key": { "eq": "ABC" } }, "number": { "in": [1, 2, 4] } },
                    { "team": { "key": { "eq": "XY2" } }, "number": { "in": [7] } }
                ] })
            );
            let query = requests[0]["query"].as_str().unwrap();
            assert!(query.contains("state { name type color }"));
            assert!(!query.contains("ABC"));
        }

        let partial = json!({ "data": { "issues": { "nodes": [{ "identifier": "ABC-1" }] } } });
        for (code, reply, message) in [
            (503, "down".to_string(), "503"),
            (200, json!({ "data": {} }).to_string(), "issues.nodes"),
            (200, partial.to_string(), "missing issue id"),
        ] {
            let (external, _, stub) = spawn_linear_reply_stub(code, reply).await;
            let items = look_up(&f, external, &[&thread.id, "ABC-1"]).await;
            stub.abort();
            assert_eq!(summary(&items[0]), ("live", "Queued", "muted"));
            assert_eq!(
                summary(&items[1]),
                ("unavailable", "Status unavailable", "muted")
            );
            let detail = items[1]["detail"].as_str().unwrap();
            assert!(detail.contains(message), "{detail}");
        }
    })
    .await
}

#[tokio::test]
async fn a_worker_reads_other_projects_threads_and_searches_by_title() {
    within_deadline(async {
        let f = fixture().await;
        let caller = f.bare_thread("caller", None);
        let (other, _) = f.thread("Orbit mock in a project", None).await;
        assert!(caller.project_id != other.project_id);
        let token = f
            .state
            .session_tokens
            .mint(&caller.id, "mock", "/tmp")
            .token;

        for role in ["task-worker", "orchestrator"] {
            let token = (role == "task-worker").then_some(token.as_str());
            let body = call_tool(&f, role, token, "status_get", json!({ "ids": [other.id] }))
                .await
                .unwrap();
            let item = &body["items"][0];
            assert_eq!(item["title"], "Orbit mock in a project");
            assert_eq!(item["label"], "Queued");
            assert_eq!(item["issue"], Value::Null);
        }

        let older: Vec<OrchTask> = (0..11)
            .map(|n| f.bare_thread(&format!("Nebula {n}"), None))
            .collect();
        let found = call_tool(
            &f,
            "task-worker",
            Some(&token),
            "status_get",
            json!({ "query": "nEbUlA" }),
        )
        .await
        .unwrap();
        let titles: Vec<&str> = found["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["title"].as_str().unwrap())
            .collect();
        assert_eq!(titles.len(), 10);
        assert_eq!((titles[0], titles[9]), ("Nebula 10", "Nebula 1"));

        let both = call_tool(
            &f,
            "task-worker",
            Some(&token),
            "status_get",
            json!({ "ids": [older[0].id], "query": "nebula 0" }),
        )
        .await
        .unwrap();
        assert_eq!(both["items"].as_array().unwrap().len(), 1);

        let none = call_tool(
            &f,
            "task-worker",
            Some(&token),
            "status_get",
            json!({ "query": "no such title" }),
        )
        .await
        .unwrap();
        assert_eq!(none, json!({ "items": [] }));

        for args in [json!({}), json!({ "ids": [] }), json!({ "ids": ["nope"] })] {
            call_tool(&f, "task-worker", Some(&token), "status_get", args)
                .await
                .unwrap_err();
        }
    })
    .await
}

#[tokio::test]
async fn publishing_warns_about_links_that_will_not_show_a_status() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("writer", None);
        let other = f.bare_thread("other", None);
        let gone = f.bare_thread("gone", None);
        delete(&f, &gone.id).await;
        let publish = |kind: &str, content: String| {
            let args = json!({
                "task_id": task.id, "kind": kind, "title": "Notes", "content": content
            });
            call_tool(&f, "task-worker", None, "task_publish_artifact", args)
        };

        let fine = format!(
            "See [other](status:{}), [gone](status:{}) and [ABC-1](status:ABC-1).\n\n\
             `[x](status:otask_inline)` and ``a ` [x](status:otask_double)``\n\n\
             ```md\n[x](status:otask_fenced)\n```\n\n~~~\n[x](status:nonsense)\n~~~\n",
            other.id, gone.id
        );
        let ok = publish("spec", fine).await.unwrap();
        assert!(ok.get("status_warnings").is_none(), "{ok}");

        let broken = "A stray ` here.\n\n[`a`](status:otask_missing), [b](status:not-a-ref), \
                      [again](status:otask_missing)";
        let warned = publish("doc", broken.to_string()).await.unwrap();
        let warnings = warned["status_warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), 2, "{warned}");
        assert!(warnings[0]
            .as_str()
            .unwrap()
            .starts_with("No thread has the id otask_missing."));
        assert!(warnings[1].as_str().unwrap().contains("'not-a-ref'"));
        assert!(warned["id"].is_string());

        let revised = call_tool(
            &f,
            "orchestrator",
            None,
            "task_publish_artifact",
            json!({
                "task_id": task.id, "artifact_id": warned["id"], "kind": "doc", "title": "Notes",
                "content": "[a](status:otask_revised)"
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            revised["status_warnings"].as_array().unwrap().len(),
            1,
            "{revised}"
        );

        let script = publish("script", "# [a](status:otask_missing)".to_string())
            .await
            .unwrap();
        assert!(script.get("status_warnings").is_none(), "{script}");

        let link = |id: &str| format!("[t](status:otask_{id})");
        let args = json!({
            "task_id": task.id,
            "kind": "plan",
            "title": link("title"),
            "question": link("question"),
            "summary": link("summary"),
            "options": [{ "id": "a", "label": link("label"), "description": link("description") }],
            "questions": [{
                "prompt": link("prompt"),
                "options": [{ "id": "b", "label": link("nested") }]
            }],
            "artifacts": [{ "kind": "spec", "title": "Plan", "content": link("spec") }]
        });
        for (role, tool) in [
            ("task-worker", "task_request_decision"),
            ("orchestrator", "task_publish_decision"),
        ] {
            let decided = call_tool(&f, role, None, tool, args.clone()).await.unwrap();
            assert_eq!(
                decided["status_warnings"].as_array().unwrap().len(),
                8,
                "{decided}"
            );
            assert!(decided["decision"]["id"].is_string());
        }

        let done = call_tool(
            &f,
            "task-worker",
            None,
            "task_complete",
            json!({
                "task_id": task.id,
                "summary": link("summary"),
                "artifacts": [{ "kind": "doc", "title": "Report", "content": link("report") }],
                "suggested_actions": [{
                    "label": link("action"),
                    "description": link("action_description"),
                    "prompt": "Do it"
                }]
            }),
        )
        .await
        .unwrap();
        assert_eq!(
            done["status_warnings"].as_array().unwrap().len(),
            4,
            "{done}"
        );
        assert!(done["task"]["id"].is_string());
    })
    .await
}

#[tokio::test]
async fn deleting_a_thread_tells_the_ui() {
    within_deadline(async {
        let f = fixture().await;
        let merged = f.bare_thread("merged", None);
        mark_merged(&f, &merged.id);
        let unstarted = f.bare_thread("unstarted", None);
        let mut events = f.state.orchestrator.subscribe();

        delete(&f, &merged.id).await;
        discard_unstarted_task(&f.state, &unstarted.id).await;

        let mut deleted = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let OrchEvent::TaskDeleted {
                ref task_id,
                ref title,
                merged,
            } = event
            {
                assert!(!event.is_ephemeral() && !event.triggers_wakeup());
                deleted.push((task_id.clone(), title.clone(), merged));
            }
        }
        assert_eq!(
            deleted,
            [
                (merged.id.clone(), "merged".to_string(), true),
                (unstarted.id.clone(), "unstarted".to_string(), false),
            ]
        );
        let recorded = store::list_events(&f.state.db, 50).unwrap();
        let record = recorded
            .iter()
            .find(|e| e.event_type == "task_deleted" && e.task_id.as_deref() == Some(&merged.id))
            .unwrap();
        assert_eq!(record.payload["title"], "merged");
    })
    .await
}

async fn worker_call(f: &Fixture, name: &str, args: Value) -> Result<Value, String> {
    call_tool(f, "task-worker", None, name, args).await
}

fn saved(f: &Fixture, task_id: &str) -> (Value, usize, usize) {
    let decisions = store::list_decisions(&f.state.db, Some(task_id)).unwrap();
    let artifacts = store::list_artifacts(&f.state.db, Some(task_id)).unwrap();
    (
        serde_json::to_value(f.get(task_id)).unwrap(),
        decisions.len(),
        artifacts.len(),
    )
}

#[tokio::test]
async fn artifact_links_open_a_ref_from_the_call_or_the_thread_or_an_artifact_id() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("writer", None);
        let other = f.bare_thread("other", None);
        let elsewhere = worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": other.id, "kind": "doc", "title": "Elsewhere" }),
        )
        .await
        .unwrap();

        let decided = worker_call(
            &f,
            "task_request_decision",
            json!({
                "task_id": task.id,
                "kind": "plan",
                "summary": "See [the events board](artifact:events-board).",
                "artifacts": [
                    { "kind": "spec", "title": "Plan", "ref": "plan",
                      "content": "[board](artifact:events-board) and [me](artifact:plan)" },
                    { "kind": "design", "title": "Events board", "ref": "events-board",
                      "metadata": { "variant": "a" } },
                    { "kind": "doc", "title": "By hand", "metadata": { "ref": "0-by-hand" } },
                    { "kind": "doc", "title": "Both", "ref": "given",
                      "metadata": { "ref": "Ignored!" } }
                ]
            }),
        )
        .await
        .unwrap();
        let refs: Vec<&Value> = decided["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| &a["metadata"]["ref"])
            .collect();
        assert_eq!(refs, ["plan", "events-board", "0-by-hand", "given"]);
        assert_eq!(decided["artifacts"][1]["metadata"]["variant"], "a");

        let link = format!(
            "[the board](artifact:events-board), [the other doc](artifact:{})",
            elsewhere["id"].as_str().unwrap()
        );
        for (role, tool) in [
            ("task-worker", "task_publish_artifact"),
            ("orchestrator", "task_publish_artifact"),
        ] {
            let args = json!({ "task_id": task.id, "kind": "doc", "title": "Notes", "content": link });
            call_tool(&f, role, None, tool, args).await.unwrap();
        }
        worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "doc", "title": "Self", "ref": "self",
                    "content": "[this](artifact:self)" }),
        )
        .await
        .unwrap();

        let code = "`[x](artifact:nope)` and ``a ` [x](artifact:nope)``\n\n\
                    ```md\n[x](artifact:nope)\n```\n\n~~~\n[x](artifact:nope)\n~~~\n";
        worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "spec", "title": "Code", "content": code }),
        )
        .await
        .unwrap();
        worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "script", "title": "Script",
                    "content": "# [x](artifact:nope)" }),
        )
        .await
        .unwrap();

        let done = worker_call(
            &f,
            "task_complete",
            json!({ "task_id": task.id, "summary": link }),
        )
        .await
        .unwrap();
        assert_eq!(done["task"]["latest_summary"], link);
    })
    .await
}

#[tokio::test]
async fn an_artifact_link_to_nothing_is_refused_before_anything_is_saved() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("writer", None);
        let bare = worker_call(
            &f,
            "task_request_decision",
            json!({ "task_id": task.id, "question": "[x](artifact:nope)?" }),
        )
        .await
        .unwrap_err();
        assert!(bare.contains("no artifact refs yet"), "{bare}");

        let existing = worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "doc", "title": "Old", "ref": "old",
                    "content": "Fine" }),
        )
        .await
        .unwrap();
        let before = saved(&f, &task.id);

        let bad = "[a](artifact:nope) [b](artifact:oart_missing)";
        let fine_artifact = json!({ "kind": "design", "title": "Board", "ref": "board" });
        let mut refused = vec![
            (
                "task_request_decision",
                json!({ "task_id": task.id, "kind": "plan", "work_key": "ABC-1",
                        "summary": bad, "artifacts": [fine_artifact] }),
            ),
            (
                "task_publish_artifact",
                json!({ "task_id": task.id, "kind": "doc", "title": "New", "content": bad }),
            ),
            (
                "task_publish_artifact",
                json!({ "task_id": task.id, "artifact_id": existing["id"], "kind": "doc",
                        "title": "Old", "content": bad }),
            ),
            (
                "task_complete",
                json!({ "task_id": task.id, "summary": bad, "artifacts": [fine_artifact] }),
            ),
            (
                "task_complete",
                json!({ "task_id": task.id, "summary": "Done", "suggested_actions":
                        [{ "label": bad, "prompt": "Do it", "kind": "run" }] }),
            ),
            (
                "task_request_decision",
                json!({ "task_id": task.id, "kind": "results", "summary": bad }),
            ),
        ];
        for kind in ["spec", "Doc", " DOC ", "mermaid"] {
            refused.push((
                "task_complete",
                json!({ "task_id": task.id, "summary": "Done", "artifacts":
                        [fine_artifact, { "kind": kind, "title": "Report",
                                          "content": format!("# Report\n\n{bad}") }] }),
            ));
        }
        for (tool, args) in refused {
            let error = worker_call(&f, tool, args.clone()).await.unwrap_err();
            assert!(
                error.contains("artifact:nope, artifact:oart_missing") && error.contains("old"),
                "{args}: {error}"
            );
            assert_eq!(saved(&f, &task.id), before, "{args}");
        }
        let published = call_tool(
            &f,
            "orchestrator",
            None,
            "task_publish_decision",
            json!({ "task_id": task.id, "question": bad }),
        )
        .await
        .unwrap_err();
        assert!(published.contains("Valid refs: old."), "{published}");
        assert_eq!(saved(&f, &task.id), before);
        store::check_work_key_free(&f.state.db, "ABC-1", None).unwrap();
    })
    .await
}

#[tokio::test]
async fn artifact_refs_must_be_well_formed_and_unique_within_a_call() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("writer", None);
        let before = saved(&f, &task.id);
        let long = "a".repeat(41);
        for bad in [
            json!(""),
            json!("-a"),
            json!("Board"),
            json!("a_b"),
            json!("a b"),
            json!("é"),
            json!(long),
            json!(7),
        ] {
            for (tool, args) in [
                (
                    "task_publish_artifact",
                    json!({ "task_id": task.id, "kind": "doc", "title": "T", "ref": bad }),
                ),
                (
                    "task_publish_artifact",
                    json!({ "task_id": task.id, "kind": "doc", "title": "T",
                            "metadata": { "ref": bad } }),
                ),
                (
                    "task_complete",
                    json!({ "task_id": task.id,
                            "artifacts": [{ "kind": "doc", "title": "T", "ref": bad }] }),
                ),
            ] {
                let error = worker_call(&f, tool, args).await.unwrap_err();
                assert!(error.starts_with("Invalid artifact ref"), "{bad}: {error}");
            }
        }
        for tool in ["task_request_decision", "task_complete"] {
            let error = worker_call(
                &f,
                tool,
                json!({ "task_id": task.id, "question": "Which?", "artifacts": [
                    { "kind": "doc", "title": "A", "ref": "same" },
                    { "kind": "doc", "title": "B", "metadata": { "ref": "same" } }
                ] }),
            )
            .await
            .unwrap_err();
            assert!(error.contains("the ref 'same'"), "{error}");
        }
        assert_eq!(saved(&f, &task.id), before);

        let longest = "a".repeat(40);
        worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "doc", "title": "T", "ref": longest }),
        )
        .await
        .unwrap();
    })
    .await
}

#[tokio::test]
async fn revising_an_artifact_keeps_its_ref() {
    within_deadline(async {
        let f = fixture().await;
        let task = f.bare_thread("writer", None);
        let first = worker_call(
            &f,
            "task_publish_artifact",
            json!({ "task_id": task.id, "kind": "doc", "title": "T", "ref": "notes",
                    "metadata": { "variant": "a" } }),
        )
        .await
        .unwrap();
        let revise = |extra: Value| {
            let mut args = json!({
                "task_id": task.id, "artifact_id": first["id"], "kind": "doc", "title": "T",
                "content": "[me](artifact:notes)"
            });
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            worker_call(&f, "task_publish_artifact", args)
        };

        let plain = revise(json!({})).await.unwrap();
        assert_eq!(plain["metadata"], json!({ "variant": "a", "ref": "notes" }));
        let replaced = revise(json!({ "metadata": { "variant": "b" } }))
            .await
            .unwrap();
        assert_eq!(replaced["metadata"], json!({ "variant": "b", "ref": "notes" }));
        let renamed = revise(json!({ "ref": "report", "content": "[me](artifact:report)" }))
            .await
            .unwrap();
        assert_eq!(renamed["metadata"], json!({ "variant": "b", "ref": "report" }));
        let both = revise(json!({ "ref": "final", "metadata": {}, "content": "Done" }))
            .await
            .unwrap();
        assert_eq!(both["metadata"], json!({ "ref": "final" }));
    })
    .await
}

#[tokio::test]
async fn internal_ticket_ids_resolve_in_status_refs_search_and_mcp() {
    within_deadline(async {
        let f = fixture().await;
        let proj = f
            .state
            .db
            .create_project(crate::models::CreateProjectReq {
                name: "roger".into(),
                description: String::new(),
                path: None,
                github: None,
                color: String::new(),
                default_use_worktree: None,
                auto_push_on_merge: None,
                auto_merge_base: None,
                linear_team_keys: None,
                linear_project_ids: None,
                ticket_prefix: None,
                run_commands: None,
                default_node_id: None,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(proj.ticket_prefix, "ROGER");

        let scoped = store::create_task(
            &f.state.db,
            store::CreateOrchTaskParams {
                title: "Scoped task".into(),
                goal: "Scoped task".into(),
                project_id: Some(proj.id.clone()),
                agent_id: "mock".into(),
                model: "mock-default".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let unscoped = f.bare_thread("Unscoped task", None);
        let scoped_key = format!("ROGER-{}", scoped.ticket_number);
        let unscoped_key = format!("R-{}", unscoped.ticket_number);

        let unused = ExternalIntegrations::with_base_urls("http://127.0.0.1:1/graphql", "");
        let items = look_up(&f, unused, &[&scoped_key, &unscoped_key, "R-99999"]).await;
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["ref"], scoped.id);
        assert_eq!(items[0]["kind"], "thread");
        assert_eq!(summary(&items[0]), ("live", "Queued", "muted"));
        assert_eq!(items[1]["ref"], unscoped.id);
        assert_eq!(items[1]["kind"], "thread");
        assert_eq!(summary(&items[1]), ("live", "Queued", "muted"));
        assert_eq!(items[2]["ref"], "R-99999");
        assert_eq!(summary(&items[2]), ("unknown", "Unknown thread", "muted"));

        let matches_scoped = status_refs::search_threads(&f.state.db, &scoped_key.to_lowercase()).unwrap();
        assert_eq!(matches_scoped.len(), 1);
        assert_eq!(matches_scoped[0].reference, scoped.id);

        let matches_unscoped = status_refs::search_threads(&f.state.db, &unscoped_key).unwrap();
        assert_eq!(matches_unscoped.len(), 1);
        assert_eq!(matches_unscoped[0].reference, unscoped.id);

        let warnings = status_refs::link_warnings(
            &f.state.db,
            &[&format!("[ok](status:{unscoped_key}) [bad](status:R-99999)")],
        )
        .unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("R-99999"), "{warnings:?}");

        let list_res = call_tool(&f, "orchestrator", None, "task_list", json!({}))
            .await
            .unwrap();
        let listed = list_res["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == scoped.id)
            .unwrap();
        assert_eq!(listed["ticket_id"], scoped_key);
        assert_eq!(listed["internal_ticket_id"], scoped_key);

        let got = call_tool(
            &f,
            "orchestrator",
            None,
            "task_get",
            json!({ "task_id": scoped_key }),
        )
        .await
        .unwrap();
        assert_eq!(got["task"]["id"], scoped.id);
        assert_eq!(got["task"]["ticket_id"], scoped_key);
        assert_eq!(got["task"]["internal_ticket_id"], scoped_key);

        f.state
            .db
            .update_project(
                &proj.id,
                crate::models::UpdateProjectReq {
                    ticket_prefix: Some("RGR".into()),
                    ..Default::default()
                },
            )
            .unwrap()
            .unwrap();
        let renamed_key = format!("RGR-{}", scoped.ticket_number);
        let got_renamed = call_tool(
            &f,
            "orchestrator",
            None,
            "task_get",
            json!({ "task_id": renamed_key }),
        )
        .await
        .unwrap();
        assert_eq!(got_renamed["task"]["id"], scoped.id);
        assert_eq!(got_renamed["task"]["internal_ticket_id"], renamed_key);
        assert!(call_tool(
            &f,
            "orchestrator",
            None,
            "task_get",
            json!({ "task_id": scoped_key }),
        )
        .await
        .is_err());
    })
    .await
}
