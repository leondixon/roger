# Agent Registry, Updates & Readiness — Sub-Domain

Part of [Runtime](../domain.md). Global maps: [domain.md](../../../domain.md) · [event.md](../../../event.md)

## Owning Paths

`roger-runtime/src/{agent_registry,agent_updates,engine_probe,engine_errors,setup,toolchain}.rs`

## Core Types

`AgentRegistry`, `AgentUpdateService`, `AgentUpdateInfo`, `ProbedSession`, `ReadyEngine`, `ProbeError`, `EngineProblem`, `SetupStatus`, `SetupEngine`, `EngineState`, `SetupTool`, `SetupGroup`, `InstallAction`

## Events

No events of its own.

## Required tools

`toolchain.rs` holds the one list of tools Roger installs (`ToolId`: git, node, claude-code, github-cli, rust, cargo-nextest). `roger-backend tools check | install [tool...] [--sign-in]` is the only installer: `worker init` and `hub init` run it for every tool unless `--skip-tools`, a card button runs it for one in a visible terminal, and the Setup window calls the same recipes. A tool counts as installed only when it runs. Servers check at start and report what is missing; they never install.
