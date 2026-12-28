# Approval Gate — Sub-Domain

Part of [MCP & Integrations](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-integrations/src/approval_gate.rs`

## Core Types

`ApprovalGate`, `ApprovalOutcome::{Approved { edited, payload }, Rejected { reason }}`, `CancelOnDrop`, `RefusalCheck` (`orchestrator::turbo::refuses_outside_actions`)

## Events

### Produced

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `CoreEvent::ApprovalRequested` (`approval:requested`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `roger-integrations/src/approval_gate.rs` -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`id, chat_id, source, action, summary, payload, status: "pending"`) |
| `CoreEvent::ApprovalResolved` (`approval:resolved`) | `CoreEventPublisher` -> `EventHub` -> `/api/ws` | `approval_gate.rs` (`request_approval`, `CancelOnDrop`) -> `roger-state`, `orchestrator/bus.rs` | `ApprovalRequestRecord` (`status: approved\|rejected, reason, edited payload, resolved_at`) |

### Consumed

| Event | Transport | Producer -> Consumer | Payload Summary |
|---|---|---|---|
| `ClientWsMessage::ApprovalRespond` (`approval:respond`) | `/api/ws` inbound JSON (`http/ws.rs`) | UI (`roger-state`) -> `ApprovalGate::resolve` | `{ id, decision: "approve"\|"reject", edited_payload?, reason? }` (REST fallback: `POST /api/approvals/{id}/respond`) |
