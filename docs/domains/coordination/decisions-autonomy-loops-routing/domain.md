# Decisions, Autonomy, Loops & Routing — Sub-Domain

Part of [Coordination](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`orchestrator/{decisions,autonomy,loop_runner,work_types,presets,fallback,model_changes,nodes,node_routing,pair_card}.rs`

## Core Types

`AutonomyMode`, `DecisionPolicy`, `OrchLoopConfig`/`State`, `LoopMode`/`Phase`/`StopReason`, `LoopDecision`, `ResolvedRouting`, `ResolvedPreset`, `FallbackEngine`, `WorkerNodeManager`, `NodePlacement`, `WorkerPairCards`

## Model Switching

- **Command:** `POST /api/orchestrator/tasks/{id}/model` picks a model for one thread, or returns it to its slot's model when `model` is left out. A refusal is a 409 with `code`: `shipping`, `at_limit`, `not_ready` or `not_on_worker`.
- **From a card:** `POST /api/orchestrator/decisions/{id}/resolve` takes `routing: { preset?, slot? }`, and a card option can carry the same `routing`. The body's choice wins over the option's. No `preset` means the current settings, and no `slot` keeps the thread's difficulty. `presets::resolve_pick` turns it into a model, the checks above run before the card is resolved, and a refusal leaves the card pending. The pick is pinned, its slot is saved, and the next turn starts on it. A thread cannot change its own model, so a pick only takes effect when the user confirms. Autonomous mode leaves a card pending when the option it would choose carries `routing`. An agent whose option promises a switch without `routing` gets `routing_warnings`, and corrects the card by asking again with `replaces_decision_id`, which closes the old one.
- **Record:** `model_changed` events in `orch_events` are the only record. The pending change, whether the pick is pinned, and who wrote each reply are all derived from them. Events stay on the Mac that runs the thread and are not synced.
- **When:** during a turn, `next_turn` stores the change with `applied: false` and `start_turn` applies it; `now` stops the turn, saves its partial reply, then switches.
- **Context:** each provider keeps its own saved session. A provider that takes over gets the messages it has not seen plus a handover block with a work log. A worker gets the conversation inside that block, because it is sent only the newest prompt.
- **Pinned picks:** failed checks never replace a picked model; a provider limit does until it clears. If the picked provider is signed out or gone, the message is held in the queue with the reason.

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `decision_requested`, `decision_updated`, `decision_resolved` | `OrchEvent` (P; S on requested/resolved) -> `/api/ws` | MCP, `decisions`, `subthreads`, `loop_runner`, `work_types`, `node_routing`, `plan_side_chat`, `sync/clashes` -> `subthreads::on_event`, `plan_explainer`, `activity_summary`, UI | `{ decision: OrchDecision, task_title, artifacts[]? }` |
| `routing_corrected` | `OrchEvent` (P) -> `/api/ws` | `routes/routing_feedback.rs` -> `orch_events`, `roger-state` | `{ feedback: OrchRoutingFeedback, task: OrchTask, switched }` |
| `model_changed` | `OrchEvent` (P) -> `/api/ws` | `model_changes.rs` (user pick, routing default, plan approval, feedback, escalation, provider limit) -> `orch_events`, `roger-state` | `{ task_id, change: ModelChange }` |
| `settings:updated`, `provider_limits:updated`, `workers:updated`, `slack_thread:updated`, `repo_index:updated`, `chat:updated`, `permission:resolved` | `ServerEvent` -> `EventHub` (`/api/ws`) | `work_types`/`node_routing`, `fallback`, `nodes`, `slack_threads`, `task_lifecycle`, `bus`/`routes/overview`, `sandbox_mode/seed/threads` -> `roger-state` | `AppSettings`, `ProviderLimitsStatus`, `Vec<WorkerNodeView>`, `SlackThread`, `ProjectRepoIndex`, `Chat`, `{ id, chat_id, outcome, option_id }` |
