# Artifacts, Side-Chats & Summaries — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{artifacts,media_snapshot,stills,activity_summary,plan_change_summary,thread_catch_up,review_jobs,plan_explainer,define,decision_chat,plan_replies,plan_side_chat,artifact_side_chat,standalone_chat,thread_proposals,slack_threads,side_chat_common}.rs`

## Core Types

`OrchArtifact`, `SummaryRefreshPriority`, `ChangeSummary`, `ThreadCatchUp`, `ReviewJob`, `EditTagScanner`, `ScannerEvent`, `OrchThreadProposal`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `artifact_published`, `artifact_updated` | `OrchEvent` (P, S) -> `/api/ws` | MCP, `routes/artifacts`, `plan_explainer`, `plan_side_chat`, `artifact_side_chat` -> `activity_summary` (Milestone), UI | `{ artifact: OrchArtifact, task_title, by_roger }` |
| `task_activity_summary_updated` | `OrchEvent` (E) -> `/api/ws` | `activity_summary.rs` -> UI WS | `{ summary: OrchActivitySummary }` |
| `plan_reply_{updated,progress}`, `plan_side_chat_{updated,progress}`, `artifact_side_chat_updated`, `standalone_chat_updated` | `OrchEvent` (E) -> `/api/ws` | `plan_replies`, `plan_side_chat`, `artifact_side_chat`, `standalone_chat` -> UI WS | `{ reply/side_chat }` or `{ task_id, decision_id, reply_id/chat_id, activity?, preview }` |
| `thread_proposal_updated`, `plan_explainer_status`, `worker_pair_card_updated`, `wakeup_status`, `task_test_run_updated`, `project_origin_status` | `OrchEvent` (E) -> `/api/ws` | `thread_proposals`, `plan_explainer`, `pair_card`, `wakeups`, `test_runner`, `origin_sync` -> UI WS | Proposal, explainer status, pair card update, wakeup banner, `TaskTestRun`, origin sync status |
| `user_message`, `delta`, `thought`, `tool_call`, `live_edit`, `thread_proposal`, `done`, `error` | HTTP SSE (`side_chat_common::emit_sse`) | `decision_chat`, `plan_side_chat`, `artifact_side_chat`, `standalone_chat` -> `roger-state` | Streamed JSON chunks & live-edit blocks extracted by `EditTagScanner` |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `system:compute_updated` | `ServerEvent` (`EventHub`) | `server.rs::spawn_compute_monitor` -> `plan_explainer.rs` | `ComputeSnapshot`; gates/waits explainer rendering when host load is high |

### Internal & Wire Channels

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `summary_semaphore` (4) / `plan_explainer` semaphore (2) / `repo_merge_locks` | Tokio `Semaphore` / per-repo `Mutex` | `activity_summary`, `plan_explainer`, `merging` -> background tasks | Bounds concurrent LLM summaries, video renders, and serializes git merges per repo |
| `roger:{ready,variant-changed,pin-click,pin-select,text-selection}` / `roger:{set-mode,set-variant,sync-pins,focus-pin,focus-selector,apply-live-html}` | Iframe `window.postMessage` (`artifacts.rs`) | Mockup preview iframe <-> Desktop/Web host | Bidirectional variant switching, pin annotations, text selection, live HTML edits |
