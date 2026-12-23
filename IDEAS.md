# Ideas & Deferred Roadmap

Items intentionally deferred during product validation so we can stay focused on core workflows first and revisit them when needed.

## Gemini Live Voice Mode
- **What:** Natural, interruptible voice overlay powered by the Gemini Live API, with spoken turns persisted into DM and thread chat history.
- **Why deferred:** Currently using a personal external voice tool, so built-in live voice is not an immediate bottleneck.
- **When to revisit:** When tighter hands-free integration with bot threads, interruptions, or inline artifact/decision control becomes valuable.

## Semantic Search & Automatic Decision Memory
- **What:** SQLite-backed vector embeddings powering semantic `Cmd+K` search across conversations and automatic recall of relevant past `ThreadDecision`s into new threads.
- **Why deferred:** Deferred for now while validating core thread orchestration, decisions, and PR Guide workflows.
- **When to revisit:** Once conversation and decision history grows large enough that keyword search and manual context linking start missing important prior decisions.

## OpenAI-Compatible Provider (`~/.omlx` + Colab vLLM)
- **What:** Support for OpenAI-compatible HTTP endpoints, including local MLX servers (`~/.omlx`) and remote Colab vLLM instances.
- **Why deferred:** Warm, reusable `agy acp` process sessions already cover daily work cleanly with low latency.
- **When to revisit:** When offline/private local inference or open-weights experimentation on Colab vLLM becomes a priority.

## Colab GPU Burst Offload (4A)
- **What:** On-demand Google Colab Pro GPU runtime bridge for heavy ML, media processing, or GPU-accelerated notebook execution launched from Roger bots.
- **Why deferred:** Unified Local Mac + Shared GCP VM / Home MacBook remote computer execution (Track 4B) covers browser, CLI, and always-on remote bot tasks without managing Colab session timeouts or notebook tunnels.
- **When to revisit:** When bots regularly need burst GPU compute (CUDA workloads, local video/audio batch inference, or scientific notebooks) that exceeds CPU-only GCP VMs or a Home MacBook.

## Colab LoRA Fine-Tuning Pipeline (6B)
- **What:** Automated export of conversation traces into an Unsloth/QLoRA training notebook on Google Colab Pro to fine-tune and serve custom open-weight model adapters.
- **Why deferred:** A pure-Rust eval tool (JSONL trace export + deterministic regression scoring) and the instant Self-Learning Feedback Harness (`bot_lessons` prompt adaptation via 👍/👎 feedback) were shipped instead, giving immediate next-turn adaptation across Antigravity ACP models without weight training or hosting overhead.
- **When to revisit:** When we run a self-hosted open-weight model (e.g., via `~/.omlx` or vLLM) and accumulate hundreds of curated high-signal traces where weight-level specialization outperforms prompt-level lessons.
