# Typed Command & Stream Contracts — Sub-Domain

Part of [Client Protocol & State](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`crates/roger-protocol/src/commands/{mod,artifacts,chats,decisions,file_paths,linear,mcp,plans,projects,reviews,runs,settings,slack,streams,tasks,workers}.rs`

## Core Types

`ApiCommand`, `ApiResponse`, `ApiRequest`, `HttpMethod`, `Ack`, `StreamCommand`, `StreamTarget` (`Orchestrator`/`DecisionChat`/`PlanSideChat`/`ArtifactSideChat`/`StandaloneChat`), `StreamEvent`, `SseParser`

## Events

No events of its own.
