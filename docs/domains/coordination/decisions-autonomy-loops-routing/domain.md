# Decisions, Autonomy, Loops & Routing — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{decisions,autonomy,loop_runner,work_types,presets,fallback,nodes,node_routing,pair_card}.rs`

## Core Types

`AutonomyMode`, `DecisionPolicy`, `OrchLoopConfig`/`State`, `LoopMode`/`Phase`/`StopReason`, `LoopDecision`, `ResolvedRouting`, `ResolvedPreset`, `FallbackEngine`, `WorkerNodeManager`, `NodePlacement`, `WorkerPairCards`

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `decision_requested`, `decision_updated`, `decision_resolved` | `OrchEvent` (P; S on requested/resolved) -> `/api/ws` | MCP, `decisions`, `subthreads`, `loop_runner`, `work_types`, `node_routing`, `plan_side_chat`, `sync/clashes` -> `subthreads::on_event`, `plan_explainer`, `activity_summary`, UI | `{ decision: OrchDecision, task_title, artifacts[]? }` |
| `routing_corrected` | `OrchEvent` (P) -> `/api/ws` | `routes/routing_feedback.rs` -> `orch_events`, `roger-state` | `{ feedback: OrchRoutingFeedback, task: OrchTask, switched }` |
| `settings:updated`, `provider_limits:updated`, `workers:updated`, `slack_thread:updated`, `repo_index:updated`, `chat:updated`, `permission:resolved` | `ServerEvent` -> `EventHub` (`/api/ws`) | `work_types`/`node_routing`, `fallback`, `nodes`, `slack_threads`, `task_lifecycle`, `bus`/`routes/overview`, `sandbox_mode/seed/threads` -> `roger-state` | `AppSettings`, `ProviderLimitsStatus`, `Vec<WorkerNodeView>`, `SlackThread`, `ProjectRepoIndex`, `Chat`, `{ id, chat_id, outcome, option_id }` |
