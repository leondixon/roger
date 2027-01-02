use crate::coordination::orchestrator::autonomy::{self, DecisionPolicy};
use crate::coordination::orchestrator::blockers;
use crate::coordination::orchestrator::build_teams;
use crate::coordination::orchestrator::bus::resolve_agent_for_model_switch;
use crate::coordination::orchestrator::decisions::{check_replaceable, close_replaced_card};
use crate::coordination::orchestrator::domain_context;
use crate::coordination::orchestrator::fallback;
use crate::coordination::orchestrator::handoff;
use crate::coordination::orchestrator::loop_runner;
use crate::coordination::orchestrator::nodes::refuse_hub_pick;
use crate::coordination::orchestrator::presets;
use crate::coordination::orchestrator::routes::{
    capture_task_git_diff, discard_unstarted_task, read_artifact_text, read_safe_workspace_text,
    resolve_decision_with_attachments, SafeFileError,
};
use crate::coordination::orchestrator::runner::{
    ensure_task_worktree, promote_task_worktree, refuse_if_excluded, resolve_task_workspace,
};
use crate::coordination::orchestrator::settle::{has_unmerged_changes, settle_finished_task};
use crate::coordination::orchestrator::spawn::{self, SpawnTaskRequest};
use crate::coordination::orchestrator::status_refs;
use crate::coordination::orchestrator::subthreads::{self, SubthreadSpec};
use crate::coordination::orchestrator::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    UpdateOrchArtifactParams, UpdateOrchTaskParams,
};
use crate::coordination::orchestrator::types::{
    coerce_markdown_mermaid_kind, normalize_artifact_kind, normalize_decision_kind, AutonomyMode,
    ConflictResolution, LoopMode, OrchArtifact, OrchDecisionOption, OrchDecisionQuestion,
    OrchEvent, OrchLoopConfig, OrchSuggestedAction, OrchTask, OrchTaskStatus, RoutingSlot,
};
use crate::coordination::orchestrator::work_types::{self, ResolvedRouting, UnclassifiedProposal};
use roger_protocol::{
    format_routing_badge, is_plan_high_work_type, merged_work_type_index, UNCLASSIFIED_WORK_TYPE,
};
use crate::db::Database;
use crate::events::ServerEvent;
use crate::app::{AppState, AuthContext, ServerState};
use crate::mcp::server::protocol::{
    arg_bool, arg_required_str, arg_str, arg_str_raw, arg_usize, handle_mcp_http, ToolDef,
    ToolOutput,
};
use crate::models::{ModelPreset, PatchSettingsReq, TierFallbackProfile, TierModelChoice};
use crate::runtime::acp_manager::is_orchestrator_session;
use crate::runtime::providers;
use uuid::Uuid;
use axum::{
    body::Bytes,
    extract::{Extension, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
#[cfg(test)]
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrchestratorRole {
    Orchestrator,
    TaskWorker,
}

#[derive(Debug, Deserialize, Default)]
pub struct OrchestratorMcpQuery {
    pub role: Option<String>,
}

const REPLACES_DECISION_HELP: &str = "ID of this thread's waiting decision or plan card that this one corrects. The old card is closed when this one is shown.";
const ARTIFACT_LINK_HELP: &str = "Link the words that mention an attached artifact as `[the events board](artifact:<ref>)`.";
const TASK_COMPLETE_TOOL_DESC: &str = "Mark this task complete with a plain-English, domain-first outcome summary for the Review Card (Capabilities Added, Data Contracts when changed, and a compact `> [!TIP]` Why / Mental model note — attach structured `test_results` artifacts for test/check pills instead of a verbose Verification bullet list, omit empty sections, and skip file-by-file edit lists). Never call this when you have open questions for the user or are waiting for Plan approval — call task_request_decision instead. task_id defaults to the caller's task.";

fn ref_schema() -> Value {
    json!({
        "type": "string",
        "description": "Short name for linking this artifact from card text, e.g. `events-board` for `[the events board](artifact:events-board)`. 1 to 40 lowercase letters, digits or hyphens, starting with a letter or digit. Reuse it for a newer version."
    })
}

fn artifact_schema() -> Value {
    json!({
        "type": "array",
        "description": "Optional list of structured artifacts (spec, doc, design, mockup, mermaid, script, image, video, diff, review_guide, test_results, url).",
        "items": {
            "type": "object",
            "properties": {
                "kind": {
                    "type": "string",
                    "enum": ["spec", "doc", "design", "mockup", "mermaid", "script", "image", "video", "diff", "review_guide", "test_results", "url"],
                    "description": domain_context::MCP_TEST_RESULTS_HELP
                },
                "title": { "type": "string" },
                "path": { "type": "string" },
                "content": { "type": "string", "description": domain_context::MCP_SPEC_FORMAT_HELP },
                "metadata": { "type": "object" },
                "ref": ref_schema()
            },
            "required": ["kind", "title"],
            "additionalProperties": false
        }
    })
}

fn decision_options_schema() -> Value {
    json!({
        "type": "array",
        "description": "Optional structured choices shown in the decision card.",
        "items": {
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "label": { "type": "string" },
                "description": { "type": "string" },
                "recommended": { "type": "boolean" },
                "terminal_command": { "type": "string", "description": "Optional single-line command to run in a live Terminal Card on this thread's machine when the user picks or opens terminal on this option (e.g. 'npx vercel login')." },
                "routing": {
                    "type": "object",
                    "description": "Choosing this option switches this thread's preset and/or difficulty and resumes it on that. Set at least one of the two.",
                    "properties": {
                        "preset": { "type": "string", "description": "Preset name, e.g. 'Gemini'." },
                        "slot": { "type": "string", "enum": worker_slot_enum_json(), "description": "Difficulty. Omit to keep the current one." }
                    },
                    "additionalProperties": false
                }
            },
            "required": ["id", "label"],
            "additionalProperties": false
        }
    })
}

fn decision_questions_schema() -> Value {
    json!({
        "type": "array",
        "description": "Optional list of discrete open questions for a Stacked Plan Card (kind='plan'). Each question anchors to its section in the Plan document and renders inline.",
        "items": {
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "prompt": { "type": "string", "description": "Single focused open question to settle." },
                "section_heading": { "type": "string", "description": "Optional markdown heading text in the Plan spec to anchor this question directly underneath." },
                "options": decision_options_schema(),
                "allow_custom": { "type": "boolean", "description": "Show 'Something else' custom answer option (default: true)." }
            },
            "required": ["prompt"],
            "additionalProperties": false
        }
    })
}

fn block_ids_schema() -> Value {
    json!({
        "type": "array",
        "items": { "type": "string" },
        "minItems": 1,
        "description": "Ids (`otask_…`) of the threads to wait for."
    })
}

fn run_to_test_item_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "label": { "type": "string", "description": "Short label shown on the Review Card (e.g. 'AoE Studio', 'Web app')." },
            "command": { "type": "string", "description": "Shell command to run inside the thread's worktree to launch and test the app (e.g. 'cargo run -p aoe-studio' or 'bun run dev')." },
            "cwd_rel": { "type": "string", "description": "Optional relative subdirectory inside the worktree." },
            "url": { "type": "string", "description": "Optional http(s) URL to open once running (e.g. 'http://localhost:5173')." }
        },
        "required": ["command"],
        "additionalProperties": false
    })
}

fn run_to_test_schema() -> Value {
    json!({
        "description": "Optional command(s) the reviewer can launch directly from the Review Card to test this branch interactively (single object or array of up to 5 targets).",
        "anyOf": [
            run_to_test_item_schema(),
            {
                "type": "array",
                "maxItems": 5,
                "items": run_to_test_item_schema()
            }
        ]
    })
}

fn suggested_actions_schema() -> Value {
    json!({
        "type": "array",
        "description": "Optional suggested next-step threads for read-only Audit/Research completions or work searches. The user ticks one or more, and each starts its own thread seeded with this audit (max 8).",
        "items": {
            "type": "object",
            "properties": {
                "id": { "type": "string" },
                "label": { "type": "string", "description": "Short clickable action title (e.g. 'Implement unit-family normalization')." },
                "description": { "type": "string", "description": "One-line scope hint." },
                "prompt": { "type": "string", "description": "Seed prompt for the spawned follow-up thread." },
                "kind": { "type": "string", "enum": ["plan", "research", "run"], "description": "How the thread starts. 'run': one simple, well-defined operation done straight away with no plan, such as pushing a branch, re-running a check or closing an issue. 'plan': anything that changes code or needs design choices; it proposes a plan first. 'research': read-only investigation. Treated as 'plan' when omitted." },
                "work_key": { "type": "string", "description": "Linear issue key this item is about (e.g. 'ABC-123'). Starting it assigns the issue to the new thread." },
                "project_id": { "type": "string", "description": "Optional target repository ID when an action applies to a specific repo." }
            },
            "required": ["label", "prompt", "kind"],
            "additionalProperties": false
        }
    })
}

fn status_get_tool() -> ToolDef {
    ToolDef::new(
        "status_get",
        "What threads (any project) and Linear issues are doing right now, by id or by part of a thread title. When text in a card mentions one, write the returned `link` (`[Name](status:<id>)`): the card shows its live status, so do not also write the status in words.",
        json!({
            "type": "object",
            "properties": {
                "ids": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Thread ids (`otask_…`) and Linear issue keys (e.g. 'ABC-123'), at most 50."
                },
                "query": { "type": "string", "description": "Part of a thread title, case-insensitive. Returns the 10 most recently updated matches." }
            },
            "additionalProperties": false
        }),
    )
}

fn worker_pair_open_tool() -> ToolDef {
    ToolDef::new(
        "worker_pair_open",
        "Open a one-click Pair Worker card in the user's Card Deck for pairing a new remote worker node or updating an existing one. Call this instead of printing raw worker URL / pairing token blocks, and never echo raw `rgw_...` tokens into replies or summaries.",
        json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "Display name for the worker machine (e.g. 'Omarchy GPU')." },
                "worker_url": { "type": "string", "description": "Worker Tailscale URL (e.g. 'http://100.64.0.10:47822' or 'https://worker.ts.net')." },
                "pairing_token": { "type": "string", "description": "Optional pairing token (`rgw_...`), sealed privately for the card so the user can pair in one click." },
                "node_id": { "type": "string", "description": "Optional worker node_id from `worker init` for probe verification." },
                "auto_sync_configs": { "type": "boolean", "description": "Whether to auto-sync hub configs to this worker after pairing (default: true)." }
            },
            "required": ["name", "worker_url"],
            "additionalProperties": false
        }),
    )
}

fn phone_app_open_tool() -> ToolDef {
    ToolDef::new(
        "phone_app_open",
        "Serve Roger's phone app (its mobile site) from the hub over the user's private tailnet, and get its link with a one-time pairing code. Call this when the user wants Roger on their phone. It stays served after this thread ends. Give the user the link and the code in your reply: the code works once, for five minutes.",
        json!({ "type": "object", "properties": {}, "additionalProperties": false }),
    )
}

#[cfg(feature = "desktop")]
fn terminal_open_tool() -> ToolDef {
    ToolDef::new(
        "terminal_open",
        "Open an interactive Terminal Card in the user's Card Deck when the user must run something or sign in on this Mac or a paired worker. For an API key or token the user already has, use vault_request_secret instead. If the command produces a value you need, such as a session key, name it in `keys` and have the command write it to `$ROGER_KEY_FILE_<NAME>`: Roger passes it to this thread only and resumes you, and you never see it. The user must click Start; the terminal never runs automatically. Prefer non-browser flags like `--no-launch-browser` when suggesting a command, and never pass secrets or tokens in `command`.",
        json!({
            "type": "object",
            "properties": {
                "machine": { "type": "string", "description": "Optional target machine: 'local', a paired worker name, or a worker node id. Defaults to where this thread runs." },
                "title": { "type": "string", "maxLength": 60, "description": "Short name for the terminal that says what it is for, e.g. 'Sign in to Vercel'. Never a generic name like 'Shell'." },
                "reason": { "type": "string", "description": "Short one-line reason shown to the user on the card." },
                "command": { "type": "string", "description": "Optional single-line command to run once the user starts the terminal. Prefer non-browser flags like `--no-launch-browser` and never include secrets." },
                "keys": { "type": "array", "items": { "type": "string" }, "description": "Optional environment variable names the command will produce, e.g. ['BW_SESSION'] with command `bw login --raw > \"$ROGER_KEY_FILE_BW_SESSION\"`. If the command fails, nothing is passed. Set for this thread until Roger restarts." }
            },
            "required": ["title", "reason"],
            "additionalProperties": false
        }),
    )
}

#[cfg(feature = "desktop")]
fn vault_request_secret_tool() -> ToolDef {
    ToolDef::new(
        "vault_request_secret",
        "Get an API key or token you will reuse. If it is already in the vault and allowed here, nothing opens and the status is 'available'. Otherwise this pauses the task and opens a card where the user allows the stored key or enters its value directly into the vault, without exposing it in chat or tool outputs. Once stored, the secret is injected into subsequent turns as an environment variable.",
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Optional task ID (defaults to the caller's task)." },
                "key": { "type": "string", "description": "Uppercase environment variable name (e.g. 'GEMINI_API_KEY')." },
                "reason": { "type": "string", "description": "Short explanation of why this secret is needed." },
                "target_project_id": { "type": "string", "description": "Optional Bitwarden Secrets Manager project ID." },
                "grant_to_project": { "type": "boolean", "description": "Also add this key to the project's vault allowlist for future tasks (default: false)." },
                "replace": { "type": "boolean", "description": "Ask for a new value even if the key is already stored, because the stored one is wrong or expired (default: false)." },
                "note": { "type": "string", "description": "Optional non-secret note stored alongside the vault item." }
            },
            "required": ["key"],
            "additionalProperties": false
        }),
    )
}

#[cfg(feature = "desktop")]
fn vault_prepare_drop_tool() -> ToolDef {
    ToolDef::new(
        "vault_prepare_drop",
        "Allocate a private 0600 drop-file path for capturing a generated or CLI-issued secret directly into the vault without reading its value into the model context. Write the secret to the returned path (as KEY=value, JSON, or raw value), then call vault_capture_drop.",
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Optional task ID (defaults to the caller's task)." }
            },
            "additionalProperties": false
        }),
    )
}

#[cfg(feature = "desktop")]
fn vault_capture_drop_tool() -> ToolDef {
    ToolDef::new(
        "vault_capture_drop",
        "Inspect a populated drop-file server-side (never echoing its contents) and open an Add to Vault approval card so the user can save it to the vault and shred the drop-file.",
        json!({
            "type": "object",
            "properties": {
                "task_id": { "type": "string", "description": "Optional task ID (defaults to the caller's task)." },
                "drop_id": { "type": "string", "description": "Drop ID returned by vault_prepare_drop." },
                "key": { "type": "string", "description": "Optional uppercase env var key name (required when drop-file contains a raw value)." },
                "reason": { "type": "string", "description": "Short explanation of what secret was captured." },
                "target_project_id": { "type": "string", "description": "Optional Bitwarden Secrets Manager project ID." },
                "grant_to_project": { "type": "boolean", "description": "Also add this key to the project's vault allowlist for future tasks (default: false)." },
                "note": { "type": "string", "description": "Optional non-secret note stored alongside the vault item." }
            },
            "required": ["drop_id"],
            "additionalProperties": false
        }),
    )
}

fn worker_slot_enum_json() -> Value {
    json!(["easy", "medium", "hard", "hardest", "3d_build", "3d_design"])
}

fn subthread_items_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "maxItems": subthreads::MAX_SUBTHREADS,
        "description": "One entry per sub-thread. Each runs on its own and sees only its own prompt.",
        "items": {
            "type": "object",
            "properties": {
                "title": { "type": "string", "description": "Short name that tells this result apart from its siblings." },
                "prompt": { "type": "string", "description": "Complete instructions for this sub-thread, including the context it needs." },
                "goal": { "type": "string", "description": "Goal and success criteria (defaults to prompt)." },
                "work_type": { "type": "string", "description": "Slug from the Work Type Index (or 'unclassified')." },
                "one_way_door": { "type": "boolean", "description": "Bump the resolved routing slot up by one step when touching contracts, schemas, or borderline complexity." },
                "fallback_slot": { "type": "string", "enum": worker_slot_enum_json(), "description": "Fallback worker slot when work_type is 'unclassified'." },
                "suggested_slug": { "type": "string", "description": "Proposed slug when work_type is 'unclassified'." },
                "unclassified_reason": { "type": "string", "description": "Why no existing Work Type Index entry fits." },
                "routing_slot": { "type": "string", "enum": worker_slot_enum_json(), "description": "Optional explicit worker slot override." },
                "agent_id": { "type": "string" },
                "model": { "type": "string" }
            },
            "required": ["title", "prompt"],
            "additionalProperties": false
        }
    })
}

pub fn orchestrator_tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new(
            "mcp_setup_open",
            "Use whenever the user asks to add, connect, set up, change or remove an MCP server or integration. Opens a card in the card deck where the user does everything. Do NOT spawn a thread for it, do not look the server up yourself, and never ask for or pass keys.",
            json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "The service or saved server the user named, e.g. 'Linear'." },
                    "action": { "type": "string", "enum": ["add", "change", "remove"], "description": "Default 'add'." },
                    "address": { "type": "string", "description": "Only when the user wrote a URL or command for the server: that text, copied exactly. Otherwise omit." }
                },
                "required": ["name"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "projects_list",
            "List configured projects and their repository paths.",
            json!({
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "models_get",
            "Read configured model assignments across all orchestration slots (dispatch, easy, medium, hard, hardest, 3d_build, 3d_design, chat, chat_fast, define), effective routing under provider limits, fallback overrides, presets, active preset match, the Work Type Index, and optionally cached available models.",
            json!({
                "type": "object",
                "properties": {
                    "include_available": {
                        "type": "boolean",
                        "description": "Include cached available provider models and ready engines (default: true)."
                    }
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "models_update",
            "Update configured orchestration models immediately: apply a preset by id/name, override individual slot assignments, toggle auto_switch_on_provider_limit, or update fallback overrides.",
            json!({
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "description": "Built-in or custom preset id or name to apply (e.g. 'builtin:claude', 'Gemini', 'Hybrid')."
                    },
                    "slots": {
                        "type": "object",
                        "description": "Per-slot model overrides. Keys: dispatch, easy, medium, hard, hardest, 3d_build, 3d_design, chat, chat_fast, define. Values: { model, agent? } or model string."
                    },
                    "auto_switch_on_provider_limit": {
                        "type": "boolean",
                        "description": "Automatically switch to the fallback profile when a provider hits its usage limit."
                    },
                    "fallback_on_claude_limit": {
                        "type": "object",
                        "description": "Partial update of slot overrides used when Claude hits its limit. Pass null for a slot to clear its override."
                    },
                    "fallback_on_antigravity_limit": {
                        "type": "object",
                        "description": "Partial update of slot overrides used when Antigravity hits its limit. Pass null for a slot to clear its override."
                    }
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "models_preset_manage",
            "Create, update, or delete custom model presets. Built-in presets cannot be mutated or deleted.",
            json!({
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["create", "update", "delete"]
                    },
                    "name": {
                        "type": "string",
                        "description": "Preset name (required for create; used to look up or rename for update; used to look up for delete)."
                    },
                    "preset_id": {
                        "type": "string",
                        "description": "Custom preset id for update or delete."
                    },
                    "slots": {
                        "type": "object",
                        "description": "Optional per-slot model overrides overlaid onto current choices (create) or existing preset choices (update)."
                    }
                },
                "required": ["action"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_spawn",
            "Spawn a new isolated Orchestrator task (otask_*). Every thread on a git repo runs in its own git worktree (unless the repo disabled worktrees); use_worktree=false is ignored. Do NOT use this to duplicate an existing thread — reuse it with task_send.",
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Short descriptive title of the work (never a raw reply like 'yes' or 'do this')." },
                    "goal": { "type": "string", "description": "Task goal and success criteria." },
                    "prompt": { "type": "string", "description": "Initial prompt to execute (defaults to goal)." },
                    "project_id": { "type": "string", "description": "Optional project ID." },
                    "branch": { "type": "string", "description": "Optional base branch for the task's git worktree (defaults to the project's default branch or current HEAD; worktrees are used by default whenever enabled on the repo)." },
                    "use_worktree": { "type": "boolean", "description": "Ignored for git repos with worktrees enabled: threads always run in an isolated worktree. Pass true to require one." },
                    "worktree_hint": { "type": "string", "description": "Optional slug hint for worktree branch/directory." },
                    "work_type": {
                        "type": "string",
                        "description": "Required classification slug from the Work Type Index, or 'unclassified' with fallback_slot, suggested_slug, and unclassified_reason."
                    },
                    "one_way_door": {
                        "type": "boolean",
                        "description": "Pass true when borderline or touching public contracts, schemas, wire protocols, or core architectural boundaries to escalate the resolved slot by one step."
                    },
                    "fallback_slot": {
                        "type": "string",
                        "enum": worker_slot_enum_json(),
                        "description": "Worker slot to run immediately when work_type is 'unclassified' (defaults to 'hard')."
                    },
                    "suggested_slug": {
                        "type": "string",
                        "description": "Proposed snake_case work type slug when work_type is 'unclassified'."
                    },
                    "unclassified_reason": {
                        "type": "string",
                        "description": "Short explanation of why no existing Work Type Index entry fits."
                    },
                    "routing_slot": {
                        "type": "string",
                        "enum": worker_slot_enum_json(),
                        "description": "Optional explicit worker slot override."
                    },
                    "agent_id": { "type": "string", "description": "Optional agent ID override. Only set when the user explicitly names an agent." },
                    "model": { "type": "string", "description": "Optional model override. Only set when the user explicitly names a model (e.g. 'use Opus for this'); otherwise omit so the thread follows the active routing slot." },
                    "work_key": { "type": "string", "description": "Linear issue key this thread will work on (e.g. 'ABC-123'). Assigns the issue to the thread; refused if another open thread holds it. Omit for searches and reviews." },
                    "start": { "type": "boolean", "description": "Immediately start the task turn (default: true)." },
                    "autonomy_mode": {
                        "type": "string",
                        "enum": ["off", "full", "turbo"],
                        "description": "Optional autonomous execution mode: 'off' (default), 'full' to auto-approve plans and decisions with recommended defaults, or 'turbo' for 'full' where the thread also splits its work into parallel slices across every machine."
                    },
                    "loop_config": {
                        "type": "object",
                        "description": "Optional repeat-until-check loop configuration.",
                        "properties": {
                            "mode": { "type": "string", "enum": ["off", "shell_check", "self_check"] },
                            "max_iterations": { "type": "integer", "minimum": 1, "maximum": 25 },
                            "verify_command": { "type": "string" },
                            "check_criteria": { "type": "string" },
                            "check_timeout_secs": { "type": "integer", "minimum": 10, "maximum": 1800 },
                            "max_identical_failures": { "type": "integer", "minimum": 1, "maximum": 25 }
                        },
                        "additionalProperties": false
                    },
                    "blocked_by": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Ids of open threads to wait for. The new thread stays on hold, without a worktree, and starts by itself once every one of them is merged, closed, cancelled or discarded."
                    },
                    "block_note": { "type": "string", "description": "What the user said about waiting; passed to the thread when it starts." },
                    "source_task_ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Linked source research thread IDs (or ticket IDs like R-244) whose summaries, sub-threads, and artifacts are seeded into the prompt and become readable via task_get_source."
                    },
                    "requested_node_id": { "type": "string", "description": "Optional execution node target: 'auto', 'local', 'hub', a paired worker node id ('node_...'), or 'every' to do one action without a repository on every machine, with one thread per machine and one card. Use 'hub' only when the user names the hub (its machine name counts), never because of a routing rule, and check the machine list in your context for what is enabled. On the hub, 'local' means 'auto'." }
                },
                "required": ["title"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_spawn_subthreads",
            "Start one parent thread with up to 8 sub-threads that run at the same time. The user gets ONE card with all results when they are ready, picks from it, and the parent carries on. Use this instead of several task_spawn calls when the user wants versions or options to choose from, or parts they will judge together. Pass parent_task_id to add sub-threads to an existing thread.",
            json!({
                "type": "object",
                "properties": {
                    "title": { "type": "string", "description": "Title of the new parent thread." },
                    "goal": { "type": "string", "description": "What the parent thread does overall, including what happens after the user picks." },
                    "project_id": { "type": "string" },
                    "work_type": { "type": "string", "description": "Parent work type slug from the Work Type Index (or 'unclassified')." },
                    "one_way_door": { "type": "boolean" },
                    "fallback_slot": { "type": "string", "enum": worker_slot_enum_json() },
                    "suggested_slug": { "type": "string" },
                    "unclassified_reason": { "type": "string" },
                    "routing_slot": { "type": "string", "enum": worker_slot_enum_json() },
                    "parent_task_id": { "type": "string", "description": "Existing thread to add the sub-threads to, instead of title, goal and project_id." },
                    "requested_node_id": { "type": "string", "description": "Optional execution node target for the parent and its sub-threads: 'auto', 'local', or a paired worker node id ('node_...'). On the hub, 'local' means 'auto'; use 'hub' only when the user names the hub." },
                    "items": subthread_items_schema()
                },
                "required": ["items"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_group",
            "Put existing separate threads for one job under one parent, so the user gets one card for all of them instead of a card each. Creates the parent unless parent_task_id is given.",
            json!({
                "type": "object",
                "properties": {
                    "task_ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": subthreads::MAX_SUBTHREADS },
                    "title": { "type": "string", "description": "Title of the new parent thread." },
                    "goal": { "type": "string", "description": "What the parent thread does after the user picks." },
                    "work_type": { "type": "string", "description": "Parent work type slug from the Work Type Index (or 'unclassified')." },
                    "one_way_door": { "type": "boolean" },
                    "fallback_slot": { "type": "string", "enum": worker_slot_enum_json() },
                    "suggested_slug": { "type": "string" },
                    "unclassified_reason": { "type": "string" },
                    "routing_slot": { "type": "string", "enum": worker_slot_enum_json() },
                    "parent_task_id": { "type": "string" }
                },
                "required": ["task_ids"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_promote_worktree",
            "Promote an existing non-worktree Orchestrator task into an isolated git worktree in-place (creating branch roger/<slug>-<shortid>) so implementation continues in the SAME thread. Idempotent if the task already has a worktree.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "Existing Orchestrator task ID (otask_*) to promote." },
                    "branch": { "type": "string", "description": "Optional base branch to create the worktree from (defaults to the task/project base branch or current HEAD branch)." },
                    "worktree_hint": { "type": "string", "description": "Optional slug hint for the worktree branch/directory (defaults to the task title)." }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_list",
            "List isolated Orchestrator tasks with optional filters.",
            json!({
                "type": "object",
                "properties": {
                    "status": {
                        "type": "string",
                        "enum": ["queued", "running", "paused", "needs_decision", "needs_approval", "testing", "ready_to_ship", "shipping", "completed", "failed", "cancelled"]
                    },
                    "project_id": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1 }
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_get",
            "Get full details, messages, decisions, and artifacts for an Orchestrator task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "include_messages": { "type": "boolean", "description": "Include messages (default: true)." },
                    "message_limit": { "type": "integer", "minimum": 1, "maximum": 200 }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_send",
            "Send a follow-up prompt to an existing Orchestrator task and start its next turn. For a task with a pending plan or decision card, use task_decide instead.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "content": { "type": "string" },
                    "prompt": { "type": "string" }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_decide",
            "Resolve a pending decision on behalf of the user and optionally resume the task.",
            json!({
                "type": "object",
                "properties": {
                    "decision_id": { "type": "string" },
                    "answer": { "type": "string" },
                    "option_id": { "type": "string" },
                    "action": {
                        "type": "string",
                        "enum": ["approve", "revise"],
                        "description": "Optional Plan Card action ('approve' or 'revise')."
                    },
                    "model": {
                        "type": "string",
                        "description": "Optional Stage-2 build model override when approving a Plan: a model id (e.g. 'sonnet-high' or 'gemini-pro-orchestrator-neon') or a build team 'orchestrator:<lead>+<writer>' (e.g. 'orchestrator:opus-high+gemini-helium-high'); persists on the task for remaining turns."
                    },
                    "resume": { "type": "boolean", "description": "Send the decision back to the task and run the next turn (default: true)." }
                },
                "required": ["decision_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_publish_decision",
            "Publish an interactive Plan Card (kind='plan', with optional discrete open questions[] and spec/mockup artifacts) or standalone Decision Card (kind='decision') for the user on a task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": ["decision", "plan"],
                        "description": "'plan' for a Stacked Plan Card (sub-decisions -> Confirm Plan -> auto-worktree build), or 'decision' (default) for a standalone mid-flight trade-off."
                    },
                    "title": { "type": "string" },
                    "question": { "type": "string", "description": ARTIFACT_LINK_HELP },
                    "summary": { "type": "string", "description": ARTIFACT_LINK_HELP },
                    "options": decision_options_schema(),
                    "questions": decision_questions_schema(),
                    "artifacts": artifact_schema(),
                    "replaces_decision_id": { "type": "string", "description": REPLACES_DECISION_HELP }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_publish_artifact",
            "Publish or update a structured artifact (spec, doc, design, mockup, mermaid, script, image, video, diff, review_guide, test_results, url) on a task. Pass artifact_id to publish a new revision in-place.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "artifact_id": { "type": "string", "description": "Optional existing artifact ID to update in-place as a new revision." },
                    "decision_id": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": ["spec", "doc", "design", "mockup", "mermaid", "script", "image", "video", "diff", "review_guide", "test_results", "url"],
                        "description": domain_context::MCP_TEST_RESULTS_HELP
                    },
                    "title": { "type": "string" },
                    "path": { "type": "string" },
                    "content": { "type": "string", "description": domain_context::MCP_SPEC_FORMAT_HELP },
                    "summary": { "type": "string", "description": "Optional short summary when updating an existing artifact revision." },
                    "metadata": { "type": "object" },
                    "ref": ref_schema()
                },
                "required": ["task_id", "kind", "title"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_diff",
            "Inspect the current git diff for an Orchestrator task's workspace or worktree.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_read_file",
            "Read a text file inside an Orchestrator task's workspace (path traversal protected).",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "path": { "type": "string" }
                },
                "required": ["task_id", "path"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_stop",
            "Stop the currently running turn on an Orchestrator task without cancelling the task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_cancel",
            "Cancel an Orchestrator task and stop any active turn, on whichever machine it runs.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_delete",
            "Delete a thread and its sub-threads for good, on whichever machine it runs. This also removes its worktree and branch, including work that was never merged. Use it only when the user asked to delete that thread; use task_cancel to just end one.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_block",
            "Put a thread on hold until other threads are merged, closed, cancelled or discarded. Its card leaves the deck and comes back by itself. A running turn finishes first. Adds to any threads it already waits for.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string", "description": "The thread to put on hold." },
                    "blocked_by": block_ids_schema(),
                    "note": { "type": "string", "description": "What the user said about waiting; passed to the thread on its next turn." }
                },
                "required": ["task_id", "blocked_by"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_unblock",
            "Bring a thread that is on hold back now, or stop it waiting for some of its blockers.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "blocker_ids": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Threads to stop waiting for. Omit to stop waiting for all of them."
                    }
                },
                "required": ["task_id"],
                "additionalProperties": false
            }),
        ),
        status_get_tool(),
        worker_pair_open_tool(),
        #[cfg(feature = "desktop")]
        terminal_open_tool(),
        phone_app_open_tool(),
        #[cfg(feature = "desktop")]
        vault_request_secret_tool(),
        #[cfg(feature = "desktop")]
        vault_prepare_drop_tool(),
        #[cfg(feature = "desktop")]
        vault_capture_drop_tool(),
    ]
}

pub fn task_worker_tools() -> Vec<ToolDef> {
    vec![
        ToolDef::new(
            "task_run_writers",
            "Only for a Turbo thread, or a build whose writers run on a different engine from you (your instructions say so). Starts one or more writers, each in its own thread on a branch from yours, so commit your changes first. Inform the user before calling this if swarming (2 or more writers) and how many you are running. End your turn after this call: you are resumed when all have finished, with their branches merged into yours.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "items": {
                        "type": "array",
                        "minItems": 1,
                        "items": {
                            "type": "object",
                            "properties": {
                                "title": { "type": "string" },
                                "prompt": { "type": "string", "description": "Everything the writer needs; it sees only this." },
                                "work_type": { "type": "string", "description": "Optional Work Type Index slug for this slice (defaults to 'bounded_feature')." },
                                "key": { "type": "string", "description": "Clank: a short unique name for this slice. Setting it on any item makes the call a Clank plan, which Roger checks before anything starts." },
                                "owns": { "type": "array", "items": { "type": "string" }, "description": "Clank: repo-relative files or globs only this slice may change. No two slices may own the same file." },
                                "depends_on": { "type": "array", "items": { "type": "string" }, "description": "Clank: keys of slices that must be merged before this one starts." },
                                "checks": { "type": "array", "items": { "type": "string" }, "description": "Clank: commands this slice must run and pass." }
                            },
                            "required": ["title", "prompt"],
                            "additionalProperties": false
                        }
                    }
                },
                "required": ["items"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_spawn_subthreads",
            "Start up to 8 sub-threads of this thread that run at the same time, for versions or independent parts the user will judge together. They start from this thread's branch, so commit what they need first. End your turn after this call: you are resumed when all have finished, to compare them and show one results card.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "items": subthread_items_schema()
                },
                "required": ["items"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_get_subthread",
            "Read one of this thread's sub-threads: status, summary, files, artifacts with their content, and its last reply.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "subthread_id": { "type": "string" }
                },
                "required": ["subthread_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_get_source",
            "Read a linked source research thread (or one of its sub-threads) and its artifacts. Optionally pass artifact_id to fetch one artifact's full content.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "source_task_id": { "type": "string", "description": "Linked source thread ID, ticket ID, or one of its sub-threads." },
                    "artifact_id": { "type": "string", "description": "Optional artifact ID to fetch full content from the source thread or its sub-threads." },
                    "include_subthreads": { "type": "boolean", "description": "Include sub-thread manifest when reading a source thread (default: true)." }
                },
                "required": ["source_task_id"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_send_subthread",
            "Ask one of this thread's sub-threads for changes. End your turn afterwards: you are resumed when it has finished.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "subthread_id": { "type": "string" },
                    "content": { "type": "string" }
                },
                "required": ["subthread_id", "content"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_request_decision",
            "Pause this task and present a Stacked Plan Card (kind='plan', with a spec artifact and discrete open questions[]), a standalone mid-flight Decision Card (kind='decision'), or the one card with all sub-thread results (kind='results'). Always use this instead of task_complete whenever you have open questions or need user choices before proceeding. task_id defaults to the caller's task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": ["decision", "plan", "results"],
                        "description": "'plan' for a Stacked Plan Card (sub-decisions -> Confirm Plan -> auto-worktree build), 'decision' (default) for a standalone mid-flight trade-off, or 'results' to present this thread's sub-threads: summary compares them, and each option has the sub-thread's task_id as id and a one-line verdict as description."
                    },
                    "title": { "type": "string" },
                    "question": { "type": "string", "description": ARTIFACT_LINK_HELP },
                    "summary": { "type": "string", "description": ARTIFACT_LINK_HELP },
                    "options": decision_options_schema(),
                    "questions": decision_questions_schema(),
                    "artifacts": artifact_schema(),
                    "replaces_decision_id": { "type": "string", "description": REPLACES_DECISION_HELP },
                    "work_key": { "type": "string", "description": "Linear issue key (e.g. 'ABC-123') to assign to this thread. Set only when the user told this thread to take the issue on itself." }
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_publish_artifact",
            "Publish or update a structured artifact (spec, doc, design, mockup, mermaid, script, image, video, diff, review_guide, test_results, url) on this task. Pass artifact_id to publish a new revision in-place. task_id defaults to the caller's task.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "artifact_id": { "type": "string", "description": "Optional existing artifact ID to update in-place as a new revision." },
                    "decision_id": { "type": "string" },
                    "kind": {
                        "type": "string",
                        "enum": ["spec", "doc", "design", "mockup", "mermaid", "script", "image", "video", "diff", "review_guide", "test_results", "url"],
                        "description": domain_context::MCP_TEST_RESULTS_HELP
                    },
                    "title": { "type": "string" },
                    "path": { "type": "string" },
                    "content": { "type": "string", "description": domain_context::MCP_SPEC_FORMAT_HELP },
                    "summary": { "type": "string", "description": "Optional short summary when updating an existing artifact revision." },
                    "metadata": { "type": "object" },
                    "ref": ref_schema()
                },
                "required": ["kind", "title"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_complete",
            TASK_COMPLETE_TOOL_DESC,
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "summary": {
                        "type": "string",
                        "description": domain_context::MCP_TASK_COMPLETE_SUMMARY_HELP
                    },
                    "artifacts": artifact_schema(),
                    "suggested_actions": suggested_actions_schema(),
                    "run_to_test": run_to_test_schema()
                },
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_loop_retry",
            "Self-check loop mode only: request another loop iteration when your self-check criteria are not yet satisfied. End your turn immediately after calling this.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "reason": { "type": "string", "description": "What failed or remains incomplete in this iteration." },
                    "next_focus": { "type": "string", "description": "Optional concrete plan for the next iteration." },
                    "failure_key": { "type": "string", "description": "Optional stable error key for repeated-failure detection." }
                },
                "required": ["reason"],
                "additionalProperties": false
            }),
        ),
        ToolDef::new(
            "task_block",
            "Put this thread on hold until other threads are merged, closed, cancelled or discarded, then end your turn. The app starts it again with their results.",
            json!({
                "type": "object",
                "properties": {
                    "task_id": { "type": "string" },
                    "blocked_by": block_ids_schema(),
                    "note": { "type": "string", "description": "What to pick up once the other threads are done; passed back to you on your next turn." }
                },
                "required": ["blocked_by"],
                "additionalProperties": false
            }),
        ),
        status_get_tool(),
        worker_pair_open_tool(),
        #[cfg(feature = "desktop")]
        terminal_open_tool(),
        phone_app_open_tool(),
        #[cfg(feature = "desktop")]
        vault_request_secret_tool(),
        #[cfg(feature = "desktop")]
        vault_prepare_drop_tool(),
        #[cfg(feature = "desktop")]
        vault_capture_drop_tool(),
    ]
}

pub fn tools_for_role(role: OrchestratorRole) -> Vec<ToolDef> {
    match role {
        OrchestratorRole::Orchestrator => orchestrator_tools(),
        OrchestratorRole::TaskWorker => task_worker_tools(),
    }
}

pub async fn handle_orchestrator_mcp(
    State(state): State<ServerState>,
    auth_ext: Option<Extension<AuthContext>>,
    Query(query): Query<OrchestratorMcpQuery>,
    body: Bytes,
) -> Response {
    let role = match query
        .role
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some("orchestrator") => OrchestratorRole::Orchestrator,
        None | Some("task-worker") | Some("task_worker") => OrchestratorRole::TaskWorker,
        Some(other) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({
                    "error": format!("Invalid orchestrator MCP role '{other}': expected 'orchestrator' or 'task-worker'")
                })),
            )
                .into_response();
        }
    };

    let Some(Extension(auth)) = auth_ext else {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: missing auth context" })),
        )
            .into_response();
    };

    // Enforce server-side authorization: non-orchestrator agent sessions cannot access role=orchestrator.
    if role == OrchestratorRole::Orchestrator {
        if let AuthContext::AgentSession(ref info) = auth {
            if !is_orchestrator_session(&state.db, &info.chat_id).unwrap_or(false) {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "error": "Forbidden: only the orchestrator chat session may access role=orchestrator MCP tools"
                    })),
                )
                    .into_response();
            }
        }
    }

    if role == OrchestratorRole::TaskWorker {
        if let AuthContext::AgentSession(ref info) = auth {
            let is_worker = info.chat_id.starts_with("otask_")
                || is_orchestrator_session(&state.db, &info.chat_id).unwrap_or(false);
            if !is_worker {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({
                        "error": "Forbidden: only orchestrator task worker sessions may access role=task-worker MCP tools"
                    })),
                )
                    .into_response();
            }
        }
    }

    let server_name = match role {
        OrchestratorRole::Orchestrator => "roger-orchestrator",
        OrchestratorRole::TaskWorker => "roger-task-worker",
    };
    let tools = tools_for_role(role);

    handle_mcp_http(server_name, &tools, body, move |name, args| {
        let state = state.clone();
        let auth = auth.clone();
        // why: Boxing prevents handle_mcp_http/handle_single_message from stacking copies of execute_tool's large debug future.
        Box::pin(async move {
            let args = super::redact_agent_args(&state, &auth, args);
            if let Some(answer) = crate::sync::away_tool(&state, &name, &args).await {
                return match answer {
                    Ok(done) => ToolOutput::ok_json(&done),
                    Err(e) => ToolOutput::err(e),
                };
            }
            Box::pin(execute_tool(&state, &auth, role, &name, args)).await
        })
    })
    .await
}

fn resolve_worker_task_id(
    state: &AppState,
    auth: &AuthContext,
    args: &Value,
) -> Result<String, String> {
    let explicit = arg_str(args, "task_id").or_else(|| arg_str(args, "id"));
    match auth {
        AuthContext::UiClient => explicit.ok_or_else(|| "Missing required string argument 'task_id'".to_string()),
        AuthContext::Device(_) => Err("Forbidden: paired devices cannot use agent tools".to_string()),
        AuthContext::AgentSession(info) => {
            if is_orchestrator_session(&state.db, &info.chat_id).unwrap_or(false) {
                return explicit
                    .ok_or_else(|| "Missing required string argument 'task_id'".to_string());
            }
            if !info.chat_id.starts_with("otask_") {
                return Err(
                    "Forbidden: caller session is not an orchestrator task worker".to_string(),
                );
            }
            match explicit {
                Some(tid) if tid != info.chat_id => Err(format!(
                    "Task worker '{}' cannot act on different task '{tid}'",
                    info.chat_id
                )),
                Some(tid) => Ok(tid),
                None => Ok(info.chat_id.clone()),
            }
        }
    }
}

#[derive(Debug, Deserialize)]
struct ArtifactInput {
    kind: String,
    title: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    metadata: Option<Value>,
    #[serde(default, rename = "ref")]
    reference: Option<Value>,
}

fn apply_artifact_ref(
    reference: Option<Value>,
    metadata: &mut Option<Value>,
) -> Result<Option<String>, String> {
    let Some(raw) = reference
        .or_else(|| metadata.as_ref().and_then(|m| m.get("ref")).cloned())
        .filter(|r| !r.is_null())
    else {
        return Ok(None);
    };
    let reference = status_refs::parse_artifact_ref(&raw)?;
    match metadata {
        Some(Value::Object(map)) => {
            map.insert("ref".to_string(), raw);
        }
        _ => *metadata = Some(json!({ "ref": raw })),
    }
    Ok(Some(reference))
}

fn parse_artifacts_input(args: &Value) -> Result<Vec<ArtifactInput>, String> {
    let Some(val) = args.get("artifacts") else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let mut inputs = serde_json::from_value::<Vec<ArtifactInput>>(val.clone())
        .map_err(|e| format!("Invalid 'artifacts' array: {e}"))?;
    let mut refs = HashSet::new();
    for input in &mut inputs {
        if let Some(reference) = apply_artifact_ref(input.reference.take(), &mut input.metadata)? {
            if !refs.insert(reference.clone()) {
                return Err(format!(
                    "Two artifacts in this call have the ref '{reference}': give each its own"
                ));
            }
        }
    }
    Ok(inputs)
}

fn parse_options_input(args: &Value) -> Result<Vec<OrchDecisionOption>, String> {
    let Some(val) = args.get("options") else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value::<Vec<OrchDecisionOption>>(val.clone())
        .map_err(|e| format!("Invalid 'options' array: {e}"))
}

fn parse_questions_input(args: &Value) -> Result<Vec<OrchDecisionQuestion>, String> {
    let Some(val) = args.get("questions") else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value::<Vec<OrchDecisionQuestion>>(val.clone())
        .map_err(|e| format!("Invalid 'questions' array: {e}"))
}

fn all_options<'a>(
    options: &'a [OrchDecisionOption],
    questions: &'a [OrchDecisionQuestion],
) -> impl Iterator<Item = &'a OrchDecisionOption> {
    options.iter().chain(questions.iter().flat_map(|q| &q.options))
}

fn check_option_routing<'a>(
    db: &Database,
    task: &OrchTask,
    options: impl Iterator<Item = &'a OrchDecisionOption>,
) -> Result<(), String> {
    for option in options {
        let Some(pick) = &option.routing else {
            continue;
        };
        let label = option.label.trim();
        if pick.slot.is_none() && pick.preset.as_deref().is_none_or(|p| p.trim().is_empty()) {
            return Err(format!(
                "Option '{label}': 'routing' needs a preset, a slot, or both"
            ));
        }
        presets::resolve_pick(db, task, pick).map_err(|e| format!("Option '{label}': {e}"))?;
    }
    Ok(())
}

fn word_phrase(text: &str) -> String {
    let lower = text.to_lowercase().replace('’', "'");
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .map(|word| word.trim_matches('\''))
        .filter(|word| !word.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

fn promises_model_change(label: &str, preset_names: &[String]) -> bool {
    const NEGATIONS: [&str; 7] = ["keep", "stay", "don't", "dont", "do not", "not", "never"];
    const VERBS: [&str; 7] = [
        "switch", "move", "change", "run", "continue", "use", "resume",
    ];
    const MODEL_WORDS: [&str; 8] = [
        "claude",
        "gemini",
        "opus",
        "sonnet",
        "haiku",
        "antigravity",
        "model",
        "routing chip",
    ];
    let label = word_phrase(label);
    let has = |phrase: &str| label.contains(&word_phrase(phrase));
    !NEGATIONS.into_iter().any(has)
        && VERBS.into_iter().any(has)
        && (MODEL_WORDS.into_iter().any(has) || preset_names.iter().any(|name| has(name)))
}

fn routing_warnings<'a>(
    db: &Database,
    options: impl Iterator<Item = &'a OrchDecisionOption>,
) -> Result<Vec<String>, String> {
    let preset_names: Vec<String> = presets::all_presets(db, &db.get_settings()?)
        .into_iter()
        .map(|preset| preset.name)
        .collect();
    Ok(options
        .filter(|o| o.routing.is_none() && promises_model_change(&o.label, &preset_names))
        .map(|o| {
            format!(
                "Option '{}' reads as a model switch but has no `routing`, so choosing it does not change this thread's model.",
                o.label.trim()
            )
        })
        .collect())
}

fn normalize_heading_label(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let body = if trimmed.starts_with('#') {
        trimmed.trim_start_matches('#').trim()
    } else if !is_list_item(trimmed)
        && ((trimmed.starts_with("**") && trimmed.ends_with("**"))
            || (trimmed.starts_with("**") && trimmed.ends_with(":**"))
            || (trimmed.starts_with("**") && trimmed.ends_with("**:"))
            || trimmed.ends_with(':'))
    {
        trimmed
    } else {
        return None;
    };
    let cleaned = body
        .trim_matches(['*', '_', ':', '#', ' ', '\t'])
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn is_open_questions_heading(normalized: &str) -> bool {
    const EXACT: [&str; 2] = ["question", "questions"];
    const PHRASES: [&str; 11] = [
        "open question",
        "clarifying question",
        "questions for",
        "questions to ",
        "questions before",
        "decision needed",
        "decisions needed",
        "needs your decision",
        "need your input",
        "before proceeding",
        "before building",
    ];
    EXACT.contains(&normalized) || PHRASES.iter().any(|p| normalized.contains(p))
}

fn is_list_item(trimmed: &str) -> bool {
    if trimmed.starts_with("- ") || trimmed.starts_with("* ") || trimmed.starts_with("+ ") {
        return true;
    }
    let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 {
        let rest = &trimmed[digits..];
        return rest.starts_with(". ") || rest.starts_with(") ");
    }
    false
}

fn line_ends_with_question_mark(trimmed: &str) -> bool {
    trimmed
        .trim_end_matches(['*', '_', '"', '\'', ')', ']', ' ', '\t'])
        .ends_with('?')
}

fn summary_has_open_questions(summary: &str, has_changes: bool) -> bool {
    let mut in_fence = false;
    let mut in_questions_section = false;
    let mut trailing_question_bullets = 0usize;

    for raw_line in summary.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = normalize_heading_label(trimmed) {
            if is_open_questions_heading(&heading) {
                in_questions_section = true;
                continue;
            }
            if trimmed.starts_with('#') {
                in_questions_section = false;
                continue;
            }
        }
        if in_questions_section && trimmed.contains('?') {
            return true;
        }
        if !has_changes && is_list_item(trimmed) && line_ends_with_question_mark(trimmed) {
            trailing_question_bullets += 1;
            if trailing_question_bullets >= 2 {
                return true;
            }
        }
    }
    false
}

fn should_refuse_planning_task_complete(
    task: &OrchTask,
    has_changes: bool,
    has_suggested_actions: bool,
    has_spec_artifact: bool,
) -> bool {
    if task.parent_task_id.is_some()
        || has_changes
        || task.work_stage != "planning"
        || task.status == OrchTaskStatus::NeedsDecision
    {
        return false;
    }
    if has_spec_artifact {
        return true;
    }
    if has_suggested_actions {
        return false;
    }
    !matches!(
        task.work_type
            .as_deref()
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("plan_redteam")
    )
}

fn check_task_complete_not_asking_questions(
    task: &OrchTask,
    summary: &str,
    has_changes: bool,
    has_suggested_actions: bool,
    has_spec_artifact: bool,
) -> Result<(), String> {
    if task.parent_task_id.is_some() {
        return Ok(());
    }
    if summary_has_open_questions(summary, has_changes) {
        if has_changes {
            return Err(
                "Your summary contains open questions for the user. Do not ask questions in `task_complete` (which renders a Review card without interactive options). Call `task_request_decision` (`kind: \"decision\"` with structured `options[]` or `questions[]`) to settle them first, or remove the open questions if no decision is needed."
                    .to_string(),
            );
        }
        return Err(
            "Your summary contains open questions for the user. Do not ask questions in `task_complete` (which renders a Review card without interactive options). Call `task_request_decision` instead — use `kind: \"plan\"` with a `spec` artifact and discrete `questions[]` for a plan, or `kind: \"decision\"` with `options[]` / `questions[]` for standalone questions."
                .to_string(),
        );
    }
    if should_refuse_planning_task_complete(
        task,
        has_changes,
        has_suggested_actions,
        has_spec_artifact,
    ) {
        return Err(
            "This thread is in planning with no approved plan or code changes. Present your plan with `task_request_decision` (`kind: \"plan\"`, attaching a `spec` artifact and any discrete open `questions[]`) instead of `task_complete`."
                .to_string(),
        );
    }
    Ok(())
}

fn parse_ids_input(args: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(raw) => serde_json::from_value(raw.clone())
            .map(Some)
            .map_err(|e| format!("Invalid '{key}': expected a list of thread ids ({e})")),
    }
}

fn task_with_ticket_ids(task: &OrchTask, prefixes: &HashMap<String, String>) -> Value {
    let mut val = serde_json::to_value(task).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "ticket_id".to_string(),
            json!(store::resolved_ticket_id(task, prefixes)),
        );
        obj.insert(
            "internal_ticket_id".to_string(),
            json!(store::format_internal_ticket_id(task, prefixes)),
        );
    }
    val
}

fn parse_work_key_input(args: &Value) -> Result<Option<String>, String> {
    arg_str(args, "work_key")
        .map(|raw| store::normalize_work_key(&raw))
        .transpose()
}

#[cfg(test)]
use crate::coordination::orchestrator::spawn::validate_task_title;

fn parse_worker_slot(raw: Option<&str>, field_name: &str) -> Result<Option<RoutingSlot>, String> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match RoutingSlot::parse(raw) {
        Some(slot) if slot.is_worker_slot() => Ok(Some(slot)),
        _ => Err(format!(
            "Invalid {field_name} '{raw}': expected one of easy, medium, hard, hardest, 3d_build, 3d_design"
        )),
    }
}

fn resolve_requested_routing(
    db: &Database,
    args: &Value,
    default_work_type: &str,
) -> Result<(ResolvedRouting, Option<UnclassifiedProposal>), String> {
    let work_type = arg_str(args, "work_type");
    let one_way_door = arg_bool(args, "one_way_door").unwrap_or(false);
    let explicit_slot = parse_worker_slot(arg_str(args, "routing_slot").as_deref(), "routing_slot")?;
    let fallback_slot_arg = parse_worker_slot(arg_str(args, "fallback_slot").as_deref(), "fallback_slot")?;
    let suggested_slug = arg_str(args, "suggested_slug").unwrap_or_default();
    let unclassified_reason = arg_str(args, "unclassified_reason").unwrap_or_default();
    let is_unclassified = work_type
        .as_deref()
        .map(|raw| raw.trim().to_ascii_lowercase())
        .is_some_and(|lower| {
            lower == UNCLASSIFIED_WORK_TYPE
                || lower.starts_with(&format!("{UNCLASSIFIED_WORK_TYPE}:"))
        });
    let proposal = if is_unclassified
        || fallback_slot_arg.is_some()
        || !suggested_slug.is_empty()
        || !unclassified_reason.is_empty()
    {
        Some(UnclassifiedProposal {
            fallback_slot: fallback_slot_arg.unwrap_or(RoutingSlot::Hard),
            suggested_slug,
            reason: unclassified_reason,
        })
    } else {
        None
    };
    let explicit_agent = arg_str(args, "agent_id");
    let explicit_model = arg_str(args, "model");
    let resolved = work_types::resolve_work_type_routing(
        db,
        work_type.as_deref(),
        one_way_door,
        proposal.as_ref(),
        explicit_slot,
        explicit_agent.as_deref(),
        explicit_model.as_deref(),
        default_work_type,
    )?;
    Ok((resolved, proposal))
}

fn parse_subthread_items(
    db: &Database,
    args: &Value,
    parent: Option<&OrchTask>,
) -> Result<Vec<SubthreadSpec>, String> {
    let items = args
        .get("items")
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing required array argument 'items'".to_string())?;
    items
        .iter()
        .map(|item| {
            let title = arg_required_str(item, &["title"])?;
            let prompt = arg_str_raw(item, "prompt")
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| format!("Sub-thread “{title}” has no prompt"))?;
            let asks_for_routing = [
                "work_type",
                "one_way_door",
                "fallback_slot",
                "suggested_slug",
                "unclassified_reason",
                "routing_slot",
                "agent_id",
                "model",
            ]
            .iter()
            .any(|key| match item.get(*key) {
                Some(Value::String(s)) => !s.trim().is_empty(),
                Some(Value::Bool(b)) => *b,
                _ => false,
            });
            let (agent_id, model, work_type, routing_slot, base_routing_slot, slot_escalation_reason) =
                if let Some(parent) = parent.filter(|_| !asks_for_routing) {
                    let custom_parent_agent =
                        !matches!(parent.agent_id.as_str(), "claude" | "claude-cli" | "agy");
                    if is_plan_high_work_type(parent.work_type.as_deref(), parent.routing_slot) {
                        let (resolved, _) =
                            resolve_requested_routing(db, item, "bounded_feature")?;
                        let (agent_id, model) = if custom_parent_agent {
                            (parent.agent_id.clone(), parent.model.clone())
                        } else {
                            (resolved.agent_id, resolved.model)
                        };
                        (
                            agent_id,
                            model,
                            Some(resolved.work_type),
                            Some(resolved.slot),
                            Some(resolved.base_slot),
                            resolved.escalation_reason,
                        )
                    } else if custom_parent_agent
                        || matches!(
                            parent.routing_slot,
                            Some(RoutingSlot::Easy | RoutingSlot::Medium)
                        )
                    {
                        (
                            parent.agent_id.clone(),
                            parent.model.clone(),
                            parent.work_type.clone(),
                            parent.routing_slot,
                            parent.base_routing_slot.or(parent.routing_slot),
                            None,
                        )
                    } else {
                        let (resolved, _) =
                            resolve_requested_routing(db, item, "bounded_feature")?;
                        (
                            resolved.agent_id,
                            resolved.model,
                            Some(resolved.work_type),
                            Some(resolved.slot),
                            Some(resolved.base_slot),
                            resolved.escalation_reason,
                        )
                    }
                } else {
                    let (resolved, _) = resolve_requested_routing(db, item, "bounded_feature")?;
                    (
                        resolved.agent_id,
                        resolved.model,
                        Some(resolved.work_type),
                        Some(resolved.slot),
                        Some(resolved.base_slot),
                        resolved.escalation_reason,
                    )
                };
            Ok(SubthreadSpec {
                goal: arg_str_raw(item, "goal").unwrap_or_else(|| prompt.clone()),
                title,
                prompt,
                agent_id,
                model,
                work_type,
                routing_slot,
                base_routing_slot,
                slot_escalation_reason,
                is_writer: false,
            })
        })
        .collect()
}

fn load_task(db: &Database, id: &str) -> Result<OrchTask, String> {
    store::get_task(db, id)?.ok_or_else(|| format!("Task '{id}' not found"))
}

/// why: on the hub an agent writing `local` means nowhere in particular; only `hub` names it.
fn agent_node_arg(state: &AppState, args: &Value) -> Option<String> {
    arg_str(args, "requested_node_id")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .filter(|s| !(state.server.is_hub() && s.eq_ignore_ascii_case("local")))
}

async fn spawn_parent_with_subthreads(state: &AppState, args: &Value) -> Result<Value, String> {
    if let Some(parent_id) = arg_str(args, "parent_task_id") {
        return spawn_own_subthreads(state, &parent_id, args).await;
    }
    let title = arg_required_str(args, &["title"])?;
    let specs = parse_subthread_items(&state.db, args, None)?;
    if specs.is_empty() || specs.len() > subthreads::MAX_SUBTHREADS {
        return Err(format!(
            "'items' must have 1 to {} entries",
            subthreads::MAX_SUBTHREADS
        ));
    }
    let project_id = arg_str(args, "project_id");
    subthreads::check_project_folder(&state.db, project_id.as_deref())?;
    let (resolved, _) = resolve_requested_routing(&state.db, args, "bounded_feature")?;
    let inferred_work_type = if arg_str(args, "work_type").is_some() {
        resolved.work_type
    } else {
        specs
            .first()
            .and_then(|s| s.work_type.as_deref())
            .filter(|first| specs.iter().all(|s| s.work_type.as_deref() == Some(*first)))
            .map(str::to_string)
            .unwrap_or(resolved.work_type)
    };
    let pending_launcher_node = state
        .workers
        .take_pending_launcher_node()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let arg_node = agent_node_arg(state, args);
    let requested_node_id = match pending_launcher_node {
        Some(pin) if !pin.eq_ignore_ascii_case("auto") => Some(pin),
        pending => arg_node.or(pending),
    };
    let requested_node_id = match requested_node_id {
        Some(id) if roger_protocol::is_every_machine(&id) => {
            state.workers.set_pending_launcher_node(Some(id));
            return Err("Sub-threads can't run on every machine. Call task_spawn once with requested_node_id 'every' instead.".to_string());
        }
        Some(id) if spawn::is_hub_node(&id) => {
            if !state.server.is_hub() {
                return Err("A group of sub-threads can't be started on the hub from here. Start one thread on it with task_spawn, or pick another machine.".to_string());
            }
            Some("local".to_string())
        }
        other => other,
    };
    refuse_hub_pick(state, requested_node_id.as_deref())?;
    if requested_node_id.is_some() {
        refuse_if_excluded(state, requested_node_id.as_deref())?;
    }
    let parent = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            goal: arg_str_raw(args, "goal").unwrap_or_else(|| title.clone()),
            title,
            project_id,
            agent_id: resolved.agent_id,
            model: resolved.model,
            model_source: Some(resolved.model_source),
            work_type: Some(inferred_work_type),
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            requested_node_id,
            ..Default::default()
        },
    )?;
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: parent.clone(),
        },
    );
    match subthreads::spawn_subthreads(state, &parent.id, specs).await {
        Ok(started) => Ok(json!({
            "parent": load_task(&state.db, &parent.id)?,
            "subthreads": started,
        })),
        Err(e) => {
            discard_unstarted_task(state, &parent.id).await;
            Err(e)
        }
    }
}

async fn spawn_own_subthreads(
    state: &AppState,
    parent_id: &str,
    args: &Value,
) -> Result<Value, String> {
    let parent = load_task(&state.db, parent_id)?;
    let specs = parse_subthread_items(&state.db, args, Some(&parent))?;
    let started = subthreads::spawn_subthreads(state, parent_id, specs).await?;
    Ok(json!({
        "subthreads": started,
        "next": "End your turn now. You are resumed when all sub-threads have finished.",
    }))
}

async fn run_writers(state: &AppState, task_id: &str, args: &Value) -> Result<Value, String> {
    let slices = serde_json::from_value(args.get("items").cloned().unwrap_or_default())
        .map_err(|e| format!("Invalid 'items' array: {e}"))?;
    Ok(match build_teams::run_writers_or_clank(state, task_id, slices).await? {
        build_teams::WritersRun::Writers(writers) => json!({
            "writers": writers,
            "next": "End your turn now. You are resumed when all writers have finished, with their branches merged into yours.",
        }),
        build_teams::WritersRun::Accepted(ledger) => json!({
            "accepted": true,
            "ledger": ledger,
            "next": "End your turn now. Roger runs the slices in parallel, merges each as it finishes and resumes you when all are merged or handed back.",
        }),
        build_teams::WritersRun::Refused(refusal) => json!({
            "accepted": false,
            "refusal": refusal,
            "message": refusal.to_string(),
            "next": "Do this work in this thread yourself, or fix the plan and call task_run_writers again.",
        }),
    })
}

async fn group_threads(state: &AppState, args: &Value) -> Result<Value, String> {
    let ids: Vec<String> = serde_json::from_value(args.get("task_ids").cloned().unwrap_or_default())
        .map_err(|e| format!("Invalid 'task_ids' array: {e}"))?;
    let title = arg_str(args, "title");
    let parent_id = arg_str(args, "parent_task_id");
    let new_parent = |first: &OrchTask| {
        let title = title.ok_or_else(|| "'title' is required for a new parent thread".to_string())?;
        let (resolved, _) = resolve_requested_routing(&state.db, args, "bounded_feature")?;
        let work_type = if arg_str(args, "work_type").is_some() {
            Some(resolved.work_type)
        } else {
            first.work_type.clone().or(Some(resolved.work_type))
        };
        Ok(CreateOrchTaskParams {
            goal: arg_str_raw(args, "goal").unwrap_or_else(|| title.clone()),
            title,
            project_id: first.project_id.clone(),
            base_branch: first.base_branch.clone(),
            agent_id: resolved.agent_id,
            model: resolved.model,
            model_source: Some(resolved.model_source),
            work_type,
            routing_slot: Some(resolved.slot),
            base_routing_slot: Some(resolved.base_slot),
            slot_escalation_reason: resolved.escalation_reason,
            ..Default::default()
        })
    };
    let parent = subthreads::group_threads(state, parent_id.as_deref(), new_parent, &ids).await?;
    Ok(json!({ "parent": parent }))
}

fn read_subthread(state: &AppState, parent_id: &str, id: &str) -> Result<Value, String> {
    let caller = load_task(&state.db, parent_id)?;
    let sub = handoff::lookup_task_by_ref(&state.db, id)?
        .filter(|t| {
            t.parent_task_id.as_deref() == Some(parent_id)
                || handoff::is_readable_source(&caller, t)
        })
        .ok_or_else(|| format!("'{id}' is not a sub-thread of this thread"))?;
    let last_reply = store::list_task_messages(&state.db, &sub.id)?
        .into_iter()
        .rev()
        .find(|m| m.role == "assistant")
        .map(|m| m.content);
    let mut artifacts = store::list_artifacts(&state.db, Some(&sub.id))?;
    for art in &mut artifacts {
        if art.content.is_none() {
            if let Some(path) = art.path.clone() {
                art.content = read_artifact_text(state, &sub, art, &path)
                    .ok()
                    .map(|r| r.content);
            }
        }
    }
    Ok(json!({
        "subthread": sub,
        "artifacts": artifacts,
        "last_reply": last_reply,
    }))
}

fn into_output(result: Result<Value, String>) -> ToolOutput {
    match result {
        Ok(value) => ToolOutput::ok_json(&value),
        Err(e) => ToolOutput::err(e),
    }
}

fn parse_suggested_actions_input(args: &Value) -> Result<Option<Vec<OrchSuggestedAction>>, String> {
    let Some(val) = args.get("suggested_actions") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(Some(Vec::new()));
    }
    serde_json::from_value::<Vec<OrchSuggestedAction>>(val.clone())
        .map(Some)
        .map_err(|e| format!("Invalid 'suggested_actions' array: {e}"))
}

fn parse_run_to_test_input(
    args: &Value,
) -> Result<Option<Vec<crate::models::RunCommandSpec>>, String> {
    let Some(val) = args.get("run_to_test") else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if val.is_object() {
        let single: crate::models::RunCommandSpec = serde_json::from_value(val.clone())
            .map_err(|e| format!("Invalid 'run_to_test' object: {e}"))?;
        return Ok(Some(vec![single]));
    }
    if val.is_array() {
        let list: Vec<crate::models::RunCommandSpec> = serde_json::from_value(val.clone())
            .map_err(|e| format!("Invalid 'run_to_test' array: {e}"))?;
        return Ok(Some(list));
    }
    Err("Invalid 'run_to_test': expected an object or array of objects".to_string())
}

fn is_document(kind: &str) -> bool {
    matches!(kind, "spec" | "doc")
}

fn stored_artifact_kind(kind: &str, content: Option<&str>) -> Result<String, String> {
    Ok(coerce_markdown_mermaid_kind(
        normalize_artifact_kind(kind)?,
        content,
    ))
}

fn list_arg<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The text a card shows. Artifacts are read as stored, for their normalised kind.
fn card_texts<'a>(args: &'a Value, artifacts: &'a [OrchArtifact]) -> Vec<&'a str> {
    let questions = list_arg(args, "questions");
    let choices = list_arg(args, "options")
        .iter()
        .chain(questions.iter().flat_map(|q| list_arg(q, "options")))
        .chain(list_arg(args, "suggested_actions"));
    ["title", "summary", "question"]
        .iter()
        .map(|key| &args[*key])
        .chain(questions.iter().map(|q| &q["prompt"]))
        .chain(choices.flat_map(|c| [&c["label"], &c["description"]]))
        .filter_map(Value::as_str)
        .chain(
            artifacts
                .iter()
                .filter(|a| is_document(&a.kind))
                .filter_map(|a| a.content.as_deref()),
        )
        .collect()
}

fn document_texts(args: &Value) -> Vec<&str> {
    ["title", "summary", "content"]
        .iter()
        .filter_map(|key| args[*key].as_str())
        .collect()
}

fn check_card_links(
    db: &Database,
    task_id: &str,
    args: &Value,
    inputs: &[ArtifactInput],
) -> Result<(), String> {
    let mut texts = card_texts(args, &[]);
    for input in inputs {
        if is_document(&stored_artifact_kind(&input.kind, input.content.as_deref())?) {
            texts.extend(input.content.as_deref());
        }
    }
    let refs: Vec<&str> = inputs
        .iter()
        .filter_map(|input| input.metadata.as_ref()?.get("ref")?.as_str())
        .collect();
    status_refs::check_artifact_links(db, task_id, &refs, &texts)
}

/// Warns rather than fails: the publish has happened, and a retry would publish it twice.
fn with_status_warnings(state: &AppState, output: ToolOutput, texts: &[&str]) -> ToolOutput {
    let ToolOutput::Json(mut result) = output else {
        return output;
    };
    let warnings = status_refs::link_warnings(&state.db, texts)
        .unwrap_or_else(|e| vec![format!("Could not check the status links: {e}")]);
    if !warnings.is_empty() {
        result["status_warnings"] = json!(warnings);
    }
    ToolOutput::Json(result)
}

async fn execute_status_get(state: &AppState, args: &Value) -> ToolOutput {
    let ids = match parse_ids_input(args, "ids") {
        Ok(ids) => ids.unwrap_or_default(),
        Err(e) => return ToolOutput::err(e),
    };
    let query = arg_str(args, "query");
    if ids.is_empty() && query.is_none() {
        return ToolOutput::err("Give `ids` (thread ids or Linear keys) or `query` (part of a thread title)");
    }
    let mut items = if ids.is_empty() {
        Vec::new()
    } else {
        match status_refs::lookup(state, &ids).await {
            Ok(items) => items,
            Err((_, e)) => return ToolOutput::err(e),
        }
    };
    if let Some(query) = query {
        match status_refs::search_threads(&state.db, &query) {
            Ok(matches) => {
                for found in matches {
                    if !items.iter().any(|item| item.reference == found.reference) {
                        items.push(found);
                    }
                }
            }
            Err(e) => return ToolOutput::err(e),
        }
    }
    for item in &mut items {
        item.issue = None;
    }
    ToolOutput::ok_json(&json!({ "items": items }))
}

fn canonical_slot_key(raw: &str) -> Result<RoutingSlot, String> {
    RoutingSlot::parse(raw).ok_or_else(|| {
        format!(
            "Unknown slot '{raw}': expected dispatch, easy, medium, hard, hardest, 3d_build, 3d_design, chat, chat_fast, or define"
        )
    })
}

fn slot_choice_mut(choices: &mut fallback::TierChoices, slot: RoutingSlot) -> &mut TierModelChoice {
    match slot {
        RoutingSlot::Dispatch => &mut choices.dispatch,
        RoutingSlot::Easy => &mut choices.easy,
        RoutingSlot::Medium => &mut choices.medium,
        RoutingSlot::Hard => &mut choices.hard,
        RoutingSlot::Hardest => &mut choices.hardest,
        RoutingSlot::Build3d => &mut choices.build_3d,
        RoutingSlot::Design3d => &mut choices.design_3d,
        RoutingSlot::Chat => &mut choices.chat,
        RoutingSlot::ChatFast => &mut choices.chat_fast,
        RoutingSlot::Define => &mut choices.define,
    }
}

fn fallback_slot_mut(
    profile: &mut TierFallbackProfile,
    slot: RoutingSlot,
) -> &mut Option<TierModelChoice> {
    match slot {
        RoutingSlot::Dispatch => &mut profile.dispatch,
        RoutingSlot::Easy => &mut profile.easy,
        RoutingSlot::Medium => &mut profile.medium,
        RoutingSlot::Hard => &mut profile.hard,
        RoutingSlot::Hardest => &mut profile.hardest,
        RoutingSlot::Build3d => &mut profile.build_3d,
        RoutingSlot::Design3d => &mut profile.design_3d,
        RoutingSlot::Chat => &mut profile.chat,
        RoutingSlot::ChatFast => &mut profile.chat_fast,
        RoutingSlot::Define => &mut profile.define,
    }
}

fn parse_tier_choice(value: &Value, current_agent: &str) -> Result<TierModelChoice, String> {
    match value {
        Value::String(raw) => {
            let model = raw.trim();
            if model.is_empty() {
                return Err("Model string cannot be empty".to_string());
            }
            let agent = resolve_agent_for_model_switch(current_agent, None, model);
            Ok(TierModelChoice {
                agent,
                model: model.to_string(),
            })
        }
        Value::Object(map) => {
            let model = map
                .get("model")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Slot choice object requires a non-empty 'model' string".to_string())?;
            let explicit_agent = map
                .get("agent")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let agent = resolve_agent_for_model_switch(current_agent, explicit_agent, model);
            Ok(TierModelChoice {
                agent,
                model: model.to_string(),
            })
        }
        _ => Err("Slot choice must be a model string or { model, agent? } object".to_string()),
    }
}

fn apply_slots_override(choices: &mut fallback::TierChoices, value: &Value) -> Result<(), String> {
    let map = value
        .as_object()
        .ok_or_else(|| "'slots' must be an object".to_string())?;
    for (raw_key, val) in map {
        let slot = canonical_slot_key(raw_key)?;
        let target = slot_choice_mut(choices, slot);
        let parsed = parse_tier_choice(val, &target.agent)?;
        *target = parsed;
    }
    Ok(())
}

fn apply_fallback_override(
    existing: &TierFallbackProfile,
    value: &Value,
    default_choices: &fallback::TierChoices,
) -> Result<TierFallbackProfile, String> {
    let map = value
        .as_object()
        .ok_or_else(|| "Fallback profile update must be an object".to_string())?;
    let mut next = existing.clone();
    for (raw_key, val) in map {
        let slot = canonical_slot_key(raw_key)?;
        let fallback_agent = default_choices.get(slot).agent.as_str();
        let target = fallback_slot_mut(&mut next, slot);
        if val.is_null() {
            *target = None;
        } else {
            let current_agent = target
                .as_ref()
                .map(|c| c.agent.as_str())
                .unwrap_or(fallback_agent);
            *target = Some(parse_tier_choice(val, current_agent)?);
        }
    }
    Ok(next.normalized())
}

fn generate_preset_id(existing: &[ModelPreset]) -> String {
    let taken: HashSet<&str> = existing.iter().map(|p| p.id.as_str()).collect();
    for _ in 0..64 {
        let raw = Uuid::new_v4().simple().to_string();
        let id = format!("preset_{}", &raw[..8]);
        if !taken.contains(id.as_str()) {
            return id;
        }
    }
    format!("preset_{}", &Uuid::new_v4().simple().to_string()[..12])
}

async fn execute_models_get(state: &AppState, args: &Value) -> ToolOutput {
    let include_available = arg_bool(args, "include_available").unwrap_or(true);
    let settings = match state.db.get_settings() {
        Ok(s) => s,
        Err(e) => return ToolOutput::err(e),
    };
    let configured = fallback::saved_choices(&settings);
    let limits = fallback::status(&state.db);
    let presets = presets::all_presets(&state.db, &settings);
    let active_preset_id = presets::find_matching_preset(&configured, &presets);
    let work_type_index = merged_work_type_index(&settings.work_type_index_overrides);

    let mut payload = json!({
        "slots": configured,
        "configured": configured,
        "effective": limits.effective,
        "active_profile": limits.active_profile,
        "auto_switch_on_provider_limit": settings.auto_switch_on_provider_limit,
        "fallback_on_claude_limit": settings.fallback_on_claude_limit,
        "fallback_on_antigravity_limit": settings.fallback_on_antigravity_limit,
        "active_preset_id": active_preset_id,
        "presets": presets,
        "work_type_index": work_type_index,
    });
    if include_available {
        let available_models = providers::fetch_all_integration_models(&settings, false).await;
        let ready_engines = fallback::ready_engines(&state.db);
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "available_models".to_string(),
                serde_json::to_value(available_models).unwrap_or(Value::Null),
            );
            obj.insert(
                "ready_engines".to_string(),
                serde_json::to_value(ready_engines).unwrap_or(Value::Null),
            );
        }
    }
    ToolOutput::ok_json(&payload)
}

fn execute_models_update(state: &AppState, args: &Value) -> ToolOutput {
    let preset_arg = arg_str(args, "preset");
    let slots_arg = args.get("slots").filter(|v| !v.is_null());
    let auto_switch_arg = arg_bool(args, "auto_switch_on_provider_limit");
    let claude_fb_arg = args
        .get("fallback_on_claude_limit")
        .filter(|v| !v.is_null());
    let agy_fb_arg = args
        .get("fallback_on_antigravity_limit")
        .filter(|v| !v.is_null());

    if preset_arg.is_none()
        && slots_arg.is_none()
        && auto_switch_arg.is_none()
        && claude_fb_arg.is_none()
        && agy_fb_arg.is_none()
    {
        return ToolOutput::err(
            "Provide at least one field to update: preset, slots, auto_switch_on_provider_limit, fallback_on_claude_limit, or fallback_on_antigravity_limit".to_string(),
        );
    }

    let settings = match state.db.get_settings() {
        Ok(s) => s,
        Err(e) => return ToolOutput::err(e),
    };
    let before = fallback::saved_choices(&settings);
    let mut next = before.clone();
    let presets = presets::all_presets(&state.db, &settings);
    let mut preset_applied: Option<String> = None;

    if let Some(ref query) = preset_arg {
        let Some(found) = presets::find_preset_by_id_or_name(&presets, query) else {
            return ToolOutput::err(format!("Preset '{query}' not found"));
        };
        next = found.choices.clone();
        preset_applied = Some(found.id.clone());
    }

    if let Some(slots_val) = slots_arg {
        if let Err(e) = apply_slots_override(&mut next, slots_val) {
            return ToolOutput::err(e);
        }
    }

    let mut patch = PatchSettingsReq::default();
    let mut changed = Vec::new();
    for slot in RoutingSlot::ALL {
        let before_choice = before.get(slot);
        let after_choice = next.get(slot);
        if before_choice != after_choice {
            changed.push(json!({
                "slot": slot.as_str(),
                "before": before_choice,
                "after": after_choice,
            }));
            match slot {
                RoutingSlot::Dispatch => {
                    patch.orchestration_dispatch_agent = Some(after_choice.agent.clone());
                    patch.orchestration_dispatch_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Easy => {
                    patch.orchestration_easy_agent = Some(after_choice.agent.clone());
                    patch.orchestration_easy_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Medium => {
                    patch.orchestration_medium_agent = Some(after_choice.agent.clone());
                    patch.orchestration_medium_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Hard => {
                    patch.orchestration_hard_agent = Some(after_choice.agent.clone());
                    patch.orchestration_hard_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Hardest => {
                    patch.orchestration_hardest_agent = Some(after_choice.agent.clone());
                    patch.orchestration_hardest_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Build3d => {
                    patch.orchestration_3d_build_agent = Some(after_choice.agent.clone());
                    patch.orchestration_3d_build_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Design3d => {
                    patch.orchestration_3d_design_agent = Some(after_choice.agent.clone());
                    patch.orchestration_3d_design_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Chat => {
                    patch.orchestration_chat_agent = Some(after_choice.agent.clone());
                    patch.orchestration_chat_model = Some(after_choice.model.clone());
                }
                RoutingSlot::ChatFast => {
                    patch.orchestration_chat_fast_agent = Some(after_choice.agent.clone());
                    patch.orchestration_chat_fast_model = Some(after_choice.model.clone());
                }
                RoutingSlot::Define => {
                    patch.orchestration_define_agent = Some(after_choice.agent.clone());
                    patch.orchestration_define_model = Some(after_choice.model.clone());
                }
            }
        }
    }

    if let Some(enabled) = auto_switch_arg {
        patch.auto_switch_on_provider_limit = Some(enabled);
    }
    if let Some(val) = claude_fb_arg {
        match apply_fallback_override(&settings.fallback_on_claude_limit, val, &next) {
            Ok(profile) => patch.fallback_on_claude_limit = Some(profile),
            Err(e) => return ToolOutput::err(e),
        }
    }
    if let Some(val) = agy_fb_arg {
        match apply_fallback_override(&settings.fallback_on_antigravity_limit, val, &next) {
            Ok(profile) => patch.fallback_on_antigravity_limit = Some(profile),
            Err(e) => return ToolOutput::err(e),
        }
    }

    let updated = match state.db.patch_settings(patch) {
        Ok(s) => s,
        Err(e) => return ToolOutput::err(e),
    };
    fallback::refresh_routing(state);
    state
        .events
        .publish(ServerEvent::SettingsUpdated(updated.clone()));

    let configured = fallback::saved_choices(&updated);
    let limits = fallback::status(&state.db);
    let updated_presets = presets::all_presets(&state.db, &updated);
    let active_preset_id = presets::find_matching_preset(&configured, &updated_presets);

    let mut payload = json!({
        "changed": changed,
        "slots": configured,
        "configured": configured,
        "effective": limits.effective,
        "active_profile": limits.active_profile,
        "active_preset_id": active_preset_id,
    });
    if let (Some(pid), Some(obj)) = (preset_applied, payload.as_object_mut()) {
        obj.insert("preset_applied".to_string(), Value::String(pid));
    }
    ToolOutput::ok_json(&payload)
}

fn find_custom_preset_index(
    custom: &[ModelPreset],
    all: &[presets::ResolvedPreset],
    preset_id: Option<&str>,
    name: Option<&str>,
) -> Result<usize, String> {
    if let Some(id) = preset_id.map(str::trim).filter(|s| !s.is_empty()) {
        if id.starts_with("builtin:") {
            return Err(format!("Built-in preset '{id}' cannot be modified or deleted"));
        }
        return custom
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| format!("Custom preset '{id}' not found"));
    }
    let query = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Provide 'preset_id' or 'name'".to_string())?;
    if let Some(idx) = custom
        .iter()
        .position(|p| p.name.trim().eq_ignore_ascii_case(query))
    {
        return Ok(idx);
    }
    if presets::is_builtin_preset_name(all, query) {
        return Err(format!(
            "Built-in preset '{query}' cannot be modified or deleted"
        ));
    }
    Err(format!("Custom preset '{query}' not found"))
}

fn execute_models_preset_manage(state: &AppState, args: &Value) -> ToolOutput {
    let action = match arg_required_str(args, &["action"]) {
        Ok(v) => v.trim().to_ascii_lowercase(),
        Err(e) => return ToolOutput::err(e),
    };
    let name_arg = arg_str(args, "name");
    let preset_id_arg = arg_str(args, "preset_id");
    let slots_arg = args.get("slots").filter(|v| !v.is_null());

    let settings = match state.db.get_settings() {
        Ok(s) => s,
        Err(e) => return ToolOutput::err(e),
    };
    let all = presets::all_presets(&state.db, &settings);
    let current = fallback::saved_choices(&settings);
    let mut custom = settings.model_presets.clone();

    let affected = match action.as_str() {
        "create" => {
            let Some(name) = name_arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                return ToolOutput::err("Preset 'name' is required for action 'create'".to_string());
            };
            if presets::is_builtin_preset_name(&all, &name)
                || custom
                    .iter()
                    .any(|p| p.name.trim().eq_ignore_ascii_case(&name))
            {
                return ToolOutput::err(format!("A preset named '{name}' already exists"));
            }
            let mut choices = current.clone();
            if let Some(slots_val) = slots_arg {
                if let Err(e) = apply_slots_override(&mut choices, slots_val) {
                    return ToolOutput::err(e);
                }
            }
            let preset = ModelPreset {
                id: generate_preset_id(&custom),
                name,
                dispatch: choices.dispatch,
                easy: choices.easy,
                medium: choices.medium,
                hard: choices.hard,
                hardest: choices.hardest,
                build_3d: choices.build_3d,
                design_3d: choices.design_3d,
                chat: choices.chat,
                chat_fast: choices.chat_fast,
                define: choices.define,
            };
            custom.push(preset.clone());
            preset
        }
        "update" => {
            let idx = match find_custom_preset_index(
                &custom,
                &all,
                preset_id_arg.as_deref(),
                name_arg.as_deref(),
            ) {
                Ok(i) => i,
                Err(e) => return ToolOutput::err(e),
            };
            let existing = custom[idx].clone();
            let renamed = if preset_id_arg.is_some() {
                name_arg
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case(existing.name.trim()))
                    .map(str::to_string)
            } else {
                None
            };
            if let Some(ref new_name) = renamed {
                if presets::is_builtin_preset_name(&all, new_name)
                    || custom.iter().enumerate().any(|(i, p)| {
                        i != idx && p.name.trim().eq_ignore_ascii_case(new_name)
                    })
                {
                    return ToolOutput::err(format!("A preset named '{new_name}' already exists"));
                }
            }
            let updated_preset = if let Some(slots_val) = slots_arg {
                let mut choices = fallback::TierChoices {
                    dispatch: existing.dispatch,
                    easy: existing.easy,
                    medium: existing.medium,
                    hard: existing.hard,
                    hardest: existing.hardest,
                    build_3d: existing.build_3d,
                    design_3d: existing.design_3d,
                    chat: existing.chat,
                    chat_fast: existing.chat_fast,
                    define: existing.define,
                };
                if let Err(e) = apply_slots_override(&mut choices, slots_val) {
                    return ToolOutput::err(e);
                }
                ModelPreset {
                    id: existing.id,
                    name: renamed.unwrap_or(existing.name),
                    dispatch: choices.dispatch,
                    easy: choices.easy,
                    medium: choices.medium,
                    hard: choices.hard,
                    hardest: choices.hardest,
                    build_3d: choices.build_3d,
                    design_3d: choices.design_3d,
                    chat: choices.chat,
                    chat_fast: choices.chat_fast,
                    define: choices.define,
                }
            } else if let Some(new_name) = renamed {
                ModelPreset {
                    name: new_name,
                    ..existing
                }
            } else {
                ModelPreset {
                    id: existing.id,
                    name: existing.name,
                    dispatch: current.dispatch.clone(),
                    easy: current.easy.clone(),
                    medium: current.medium.clone(),
                    hard: current.hard.clone(),
                    hardest: current.hardest.clone(),
                    build_3d: current.build_3d.clone(),
                    design_3d: current.design_3d.clone(),
                    chat: current.chat.clone(),
                    chat_fast: current.chat_fast.clone(),
                    define: current.define.clone(),
                }
            };
            custom[idx] = updated_preset.clone();
            updated_preset
        }
        "delete" => {
            let idx = match find_custom_preset_index(
                &custom,
                &all,
                preset_id_arg.as_deref(),
                name_arg.as_deref(),
            ) {
                Ok(i) => i,
                Err(e) => return ToolOutput::err(e),
            };
            custom.remove(idx)
        }
        other => {
            return ToolOutput::err(format!(
                "Invalid action '{other}': expected 'create', 'update', or 'delete'"
            ));
        }
    };

    let updated = match state.db.patch_settings(PatchSettingsReq {
        model_presets: Some(custom),
        ..Default::default()
    }) {
        Ok(s) => s,
        Err(e) => return ToolOutput::err(e),
    };
    state
        .events
        .publish(ServerEvent::SettingsUpdated(updated.clone()));

    let updated_presets = presets::all_presets(&state.db, &updated);
    let configured = fallback::saved_choices(&updated);
    let active_preset_id = presets::find_matching_preset(&configured, &updated_presets);

    ToolOutput::ok_json(&json!({
        "action": action,
        "preset": affected,
        "presets": updated_presets,
        "active_preset_id": active_preset_id,
    }))
}

fn artifact_ref_str(metadata: Option<&Value>) -> Option<&str> {
    metadata
        .and_then(|m| m.get("ref"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn matching_inline_artifact<'a>(
    existing: &'a [OrchArtifact],
    inp: &ArtifactInput,
) -> Option<&'a OrchArtifact> {
    let inp_ref = artifact_ref_str(inp.metadata.as_ref());
    existing.iter().find(|art| {
        if art.kind != inp.kind || art.title != inp.title {
            return false;
        }
        if let Some(r) = inp_ref {
            if artifact_ref_str(Some(&art.metadata)) == Some(r) {
                return true;
            }
        }
        art.content == inp.content && art.path == inp.path
    })
}

fn persist_inline_artifacts(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    decision_id: Option<&str>,
    inputs: Vec<ArtifactInput>,
) -> Result<Vec<OrchArtifact>, String> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let mut existing = store::list_artifacts(&state.db, Some(task_id))?;
    let mut out = Vec::with_capacity(inputs.len());
    for inp in inputs {
        if let Some(found) = matching_inline_artifact(&existing, &inp) {
            out.push(found.clone());
            continue;
        }
        let art = store::create_artifact(
            &state.db,
            CreateOrchArtifactParams {
                task_id: task_id.to_string(),
                decision_id: decision_id.map(str::to_string),
                kind: inp.kind,
                title: inp.title,
                path: inp.path,
                content: inp.content,
                metadata: inp.metadata,
            },
        )?;
        state.orchestrator.publish_event(
            state,
            OrchEvent::ArtifactPublished {
                artifact: art.clone(),
                task_title: task_title.to_string(),
                by_roger: false,
            },
        );
        existing.push(art.clone());
        out.push(art);
    }
    Ok(out)
}

fn published_artifact_output(state: &AppState, artifact: &OrchArtifact, args: &Value) -> ToolOutput {
    let output = ToolOutput::ok_json(artifact);
    if !is_document(&artifact.kind) {
        return output;
    }
    with_status_warnings(state, output, &document_texts(args))
}

async fn execute_decision_request(state: &AppState, task_id: &str, args: &Value) -> ToolOutput {
    Box::pin(execute_decision_request_inner(state, task_id, args)).await
}

async fn execute_decision_request_inner(state: &AppState, task_id: &str, args: &Value) -> ToolOutput {
    let task = match store::get_task(&state.db, task_id) {
        Ok(Some(t)) => t,
        Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
        Err(e) => return ToolOutput::err(e),
    };
    let kind = match normalize_decision_kind(arg_str(args, "kind").as_deref()) {
        Ok(k) => k,
        Err(e) => return ToolOutput::err(e),
    };
    if task.parent_task_id.is_some() && kind != "decision" {
        return ToolOutput::err(format!(
            "A sub-thread can't show a {kind} card: its parent thread presents the results. Finish with `task_complete`."
        ));
    }
    if kind == "versions" {
        return ToolOutput::err("Invalid decision kind 'versions'");
    }
    let replaces = arg_str(args, "replaces_decision_id");
    if let Some(old) = &replaces {
        if kind == "results" {
            return ToolOutput::err("A results card can't replace another card");
        }
        if let Err(e) = check_replaceable(&state.db, &task.id, old) {
            return ToolOutput::err(e);
        }
    }
    if kind == "results" {
        if list_arg(args, "options")
            .iter()
            .any(|option| !option["routing"].is_null())
        {
            return ToolOutput::err(
                "A results card can't take `routing` on its options: they pick sub-threads. Offer a model switch on a 'decision' or 'plan' card.",
            );
        }
        if let Err(e) = check_card_links(&state.db, &task.id, args, &[]) {
            return ToolOutput::err(e);
        }
        let output = into_output(present_results(state, &task, args).await);
        return with_status_warnings(state, output, &card_texts(args, &[]));
    }
    let question = match arg_str_raw(args, "question").filter(|v| !v.trim().is_empty()) {
        Some(v) => v,
        None if kind == "plan" => {
            "Review the plan and settle open decisions before building.".to_string()
        }
        None => return ToolOutput::err("Missing required string argument 'question'"),
    };
    let title = arg_str(args, "title").unwrap_or_else(|| task.title.clone());
    let summary = arg_str_raw(args, "summary").unwrap_or_default();
    let options = match parse_options_input(args) {
        Ok(o) => o,
        Err(e) => return ToolOutput::err(e),
    };
    let questions = match parse_questions_input(args) {
        Ok(q) => q,
        Err(e) => return ToolOutput::err(e),
    };
    let art_inputs = match parse_artifacts_input(args) {
        Ok(a) => a,
        Err(e) => return ToolOutput::err(e),
    };
    if let Err(e) = check_card_links(&state.db, &task.id, args, &art_inputs) {
        return ToolOutput::err(e);
    }
    if let Err(e) = check_option_routing(&state.db, &task, all_options(&options, &questions)) {
        return ToolOutput::err(e);
    }
    let mut routing_warnings = match routing_warnings(&state.db, all_options(&options, &questions)) {
        Ok(w) => w,
        Err(e) => return ToolOutput::err(e),
    };
    if replaces.is_none() {
        if let Ok(decisions) = store::list_decisions(&state.db, Some(&task.id)) {
            if let Some(existing) = decisions.into_iter().find(|d| {
                d.status == "pending"
                    && d.kind == kind
                    && d.title == title
                    && d.summary == summary
                    && d.question == question
            }) {
                let existing_artifacts: Vec<OrchArtifact> =
                    store::list_artifacts(&state.db, Some(&task.id))
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|a| a.decision_id.as_deref() == Some(existing.id.as_str()))
                        .collect();
                let mut result = json!({
                    "decision": existing,
                    "artifacts": existing_artifacts,
                });
                if !routing_warnings.is_empty() {
                    routing_warnings.push(format!(
                        "If you meant a switch, call again with `routing` on that option, e.g. {{ \"preset\": \"Gemini\" }}, and `replaces_decision_id` set to '{}', so this card is replaced rather than shown twice.",
                        existing.id
                    ));
                    result["routing_warnings"] = json!(routing_warnings);
                }
                let output = ToolOutput::ok_json(&result);
                return with_status_warnings(state, output, &card_texts(args, &existing_artifacts));
            }
        }
    }
    match parse_work_key_input(args) {
        Ok(Some(_)) if task.parent_task_id.is_some() => {
            return ToolOutput::err("A sub-thread can't take an issue. Its parent thread can.");
        }
        Ok(Some(key)) => {
            if let Err(e) = store::claim_work_key(&state.db, &task.id, &key) {
                return ToolOutput::err(format!(
                    "{e}. Retry without work_key and tell the user which thread holds it."
                ));
            }
        }
        Ok(None) => {}
        Err(e) => return ToolOutput::err(e),
    }

    let decision = match store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some(kind),
            title,
            question,
            summary,
            options,
            questions,
        },
    ) {
        Ok(d) => d,
        Err(e) => return ToolOutput::err(e),
    };

    let artifacts = match persist_inline_artifacts(
        state,
        &task.id,
        &task.title,
        Some(&decision.id),
        art_inputs,
    ) {
        Ok(a) => a,
        Err(e) => return ToolOutput::err(e),
    };

    if let Some(old) = &replaces {
        if let Err(e) = close_replaced_card(state, old).await {
            return ToolOutput::err(e);
        }
    }

    if let Err(e) = subthreads::resolve_pending_results_for_transition(
        state,
        &task.id,
        &task.title,
        &decision.kind,
    )
    .await
    {
        eprintln!(
            "[orchestrator] failed to resolve pending results card for {}: {e}",
            task.id
        );
    }

    let fresh_task = store::get_task(&state.db, &task.id)
        .ok()
        .flatten()
        .unwrap_or_else(|| task.clone());
    if let DecisionPolicy::AutoResolve {
        answer,
        action,
        reason,
    } = autonomy::evaluate_decision(&fresh_task, &decision)
    {
        let promoted = if action == Some("approve") {
            let wt = match ensure_task_worktree(state, &fresh_task).await {
                Ok(p) => p,
                Err(e) => return ToolOutput::err(e),
            };
            if let Err(e) = store::set_decision_outcome(&state.db, &decision.id, "approve") {
                return ToolOutput::err(e);
            }
            wt
        } else {
            None
        };
        let resolved =
            match store::resolve_decision(&state.db, &decision.id, "resolved", Some(&answer)) {
                Ok(Some(d)) => d,
                Ok(None) => return ToolOutput::err(format!("Decision '{}' not found", decision.id)),
                Err(e) => return ToolOutput::err(e),
            };
        if action == Some("approve") {
            if let Err(e) =
                subthreads::close_open_subthreads_for_transition(state, &fresh_task.id).await
            {
                return ToolOutput::err(e);
            }
        }
        state.orchestrator.publish_event(
            state,
            OrchEvent::DecisionResolved {
                decision: resolved.clone(),
                task_title: fresh_task.title.clone(),
            },
        );
        if let Ok(Some(updated_task)) = store::get_task(&state.db, &fresh_task.id) {
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
        }
        let mut instruction = autonomy::inline_auto_resolve_instruction(&resolved.kind).to_string();
        if let Some(ref wt_task) = promoted {
            if let Some(path) = wt_task.worktree_path.as_deref() {
                let branch_info = wt_task
                    .branch
                    .as_deref()
                    .map(|b| format!(" (branch `{b}`)"))
                    .unwrap_or_default();
                instruction.push_str(&format!(
                    " A new git worktree was created for this task at `{path}`{branch_info}; perform all edits inside it."
                ));
            }
        }
        let mut result = json!({
            "auto_resolved": true,
            "autonomy_mode": "full",
            "policy_reason": reason,
            "decision": resolved,
            "artifacts": artifacts,
            "instruction": instruction
        });
        if !routing_warnings.is_empty() {
            result["routing_warnings"] = json!(routing_warnings);
        }
        let output = ToolOutput::ok_json(&result);
        return with_status_warnings(state, output, &card_texts(args, &artifacts));
    }

    state.orchestrator.clear_queued_merge_state(&task.id).await;
    if let Ok(Some(updated)) = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            merge_queued: Some(false),
            merge_queued_strategy: Some(None),
            ..Default::default()
        },
    ) {
        state.orchestrator.mark_turn_handed_back(&task.id).await;
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated });
    }

    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision: decision.clone(),
            task_title: task.title,
            artifacts: artifacts.clone(),
        },
    );

    let mut result = json!({
        "decision": decision,
        "artifacts": artifacts
    });
    if !routing_warnings.is_empty() {
        routing_warnings.push(format!(
            "If you meant a switch, call again with `routing` on that option, e.g. {{ \"preset\": \"Gemini\" }}, and `replaces_decision_id` set to '{}', so this card is replaced rather than shown twice.",
            decision.id
        ));
        result["routing_warnings"] = json!(routing_warnings);
    }
    let output = ToolOutput::ok_json(&result);
    with_status_warnings(state, output, &card_texts(args, &artifacts))
}

async fn present_results(
    state: &AppState,
    task: &OrchTask,
    args: &Value,
) -> Result<Value, String> {
    subthreads::refuse_if_waiting(&state.db, &task.id)?;
    let options = args
        .get("options")
        .filter(|v| !v.is_null())
        .map(|v| serde_json::from_value::<Vec<ResultVerdict>>(v.clone()))
        .transpose()
        .map_err(|e| format!("Invalid 'options' array: {e}"))?
        .unwrap_or_default()
        .into_iter()
        .map(|verdict| OrchDecisionOption {
            id: verdict.id,
            label: String::new(),
            description: verdict.description,
            recommended: verdict.recommended,
            terminal_command: None,
            routing: None,
        })
        .collect();
    let summary = arg_str_raw(args, "summary").unwrap_or_default();
    let decision = subthreads::present_card(state, &task.id, &summary, options)?;
    state.orchestrator.clear_queued_merge_state(&task.id).await;
    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            merge_queued: Some(false),
            ..Default::default()
        },
    )?;
    state.orchestrator.mark_turn_handed_back(&task.id).await;
    if let Some(task) = updated {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task });
    }
    Ok(json!({ "decision": decision }))
}

#[derive(Debug, Deserialize)]
struct ResultVerdict {
    id: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    recommended: bool,
}

async fn execute_worker_pair_open(
    state: &ServerState,
    auth: &AuthContext,
    args: &Value,
) -> ToolOutput {
    match state.machine_role() {
        roger_protocol::MachineRole::Hub => state.worker_pair_cards.open_tool(state, auth, args),
        roger_protocol::MachineRole::Member => {
            let name = match arg_required_str(args, &["name"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let worker_url = match arg_required_str(args, &["worker_url"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let pairing_token = arg_str(args, "pairing_token");
            let node_id = arg_str(args, "node_id");
            let auto_sync_configs = arg_bool(args, "auto_sync_configs").unwrap_or(true);
            let projects_root = arg_str(args, "projects_root");
            let (source_task_id, source_title) = match auth {
                AuthContext::AgentSession(info) if info.chat_id.starts_with("otask_") => {
                    let title = store::get_task(&state.db, &info.chat_id)
                        .ok()
                        .flatten()
                        .map(|t| t.title)
                        .filter(|t| !t.trim().is_empty());
                    (Some(info.chat_id.clone()), title)
                }
                _ => (None, None),
            };
            let payload = json!({
                "name": name,
                "worker_url": worker_url,
                "pairing_token": pairing_token,
                "node_id": node_id,
                "auto_sync_configs": auto_sync_configs,
                "projects_root": projects_root,
                "source_task_id": source_task_id,
                "source_title": source_title,
            });
            let resp = state
                .sync
                .forward_to_hub(
                    state,
                    reqwest::Method::POST,
                    "/api/workers/pair-cards",
                    Some(payload),
                )
                .await;
            let status = resp.status();
            let bytes = match axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024).await {
                Ok(b) => b,
                Err(e) => return ToolOutput::err(format!("Failed to read hub response: {e}")),
            };
            if !status.is_success() {
                let err = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v["error"].as_str().map(str::to_string))
                    .unwrap_or_else(|| format!("The hub rejected the pairing card ({status})."));
                return ToolOutput::err(err);
            }
            let card: roger_protocol::WorkerPairCard = match serde_json::from_slice(&bytes) {
                Ok(card) => card,
                Err(e) => return ToolOutput::err(format!("Invalid hub pairing card response: {e}")),
            };
            let already_paired = card.existing_worker.is_some();
            let status_msg = if already_paired {
                format!(
                    "A Pair Worker card for {} is open in the card deck to update and reconnect the existing worker.",
                    card.name
                )
            } else {
                format!(
                    "A Pair Worker card for {} is open in the card deck; finish pairing there.",
                    card.name
                )
            };
            ToolOutput::ok_json(&json!({
                "opened": true,
                "card_id": card.id,
                "already_paired": already_paired,
                "status": status_msg,
            }))
        }
        roger_protocol::MachineRole::Worker
        | roger_protocol::MachineRole::NotSetUp
        | roger_protocol::MachineRole::Unknown => ToolOutput::err(
            state
                .server
                .worker_ownership_error()
                .unwrap_or_else(|| "Set this machine up as a hub first.".to_string()),
        ),
    }
}

async fn execute_tool(
    state: &ServerState,
    auth: &AuthContext,
    role: OrchestratorRole,
    name: &str,
    args: Value,
) -> ToolOutput {
    match name {
        "mcp_setup_open" if role == OrchestratorRole::Orchestrator => {
            crate::mcp::setup::tool::open(state, auth, &args)
        }
        "models_get" if role == OrchestratorRole::Orchestrator => {
            execute_models_get(state, &args).await
        }
        "models_update" if role == OrchestratorRole::Orchestrator => {
            execute_models_update(state, &args)
        }
        "models_preset_manage" if role == OrchestratorRole::Orchestrator => {
            execute_models_preset_manage(state, &args)
        }
        "status_get" => execute_status_get(state, &args).await,
        "worker_pair_open" => execute_worker_pair_open(state, auth, &args).await,
        #[cfg(feature = "desktop")]
        "terminal_open" => state.terminal_cards.open_tool(state, auth, &args),
        "phone_app_open" => Box::pin(state.phone_app.open_tool(state, auth)).await,
        #[cfg(feature = "desktop")]
        "vault_request_secret" => {
            Box::pin(state.vault_cards.tool_request_secret(state, auth, &args)).await
        }
        #[cfg(feature = "desktop")]
        "vault_prepare_drop" => {
            Box::pin(state.vault_cards.tool_prepare_drop(state, auth, &args)).await
        }
        #[cfg(feature = "desktop")]
        "vault_capture_drop" => {
            Box::pin(state.vault_cards.tool_capture_drop(state, auth, &args)).await
        }
        "projects_list" => match state.db.list_projects() {
            Ok(projects) => ToolOutput::ok_json(&json!({ "projects": projects })),
            Err(e) => ToolOutput::err(e),
        },
        "task_spawn" => {
            let title = match arg_required_str(&args, &["title"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let source_task_ids = match parse_ids_input(&args, "source_task_ids") {
                Ok(Some(ids)) => ids,
                Ok(None) => Vec::new(),
                Err(e) => return ToolOutput::err(e),
            };
            let autonomy_mode = match arg_str(&args, "autonomy_mode") {
                Some(raw) => match AutonomyMode::parse_strict(&raw) {
                    Ok(m) => m,
                    Err(e) => return ToolOutput::err(e),
                },
                None => AutonomyMode::Off,
            };
            let loop_config = match args.get("loop_config") {
                None | Some(Value::Null) => None,
                Some(raw) => match serde_json::from_value::<OrchLoopConfig>(raw.clone()) {
                    Ok(cfg) => Some(cfg),
                    Err(e) => return ToolOutput::err(format!("Invalid 'loop_config': {e}")),
                },
            };
            let work_key = match parse_work_key_input(&args) {
                Ok(k) => k,
                Err(e) => return ToolOutput::err(e),
            };
            let blocked_by = match parse_ids_input(&args, "blocked_by") {
                Ok(Some(ids)) => ids,
                Ok(None) => Vec::new(),
                Err(e) => return ToolOutput::err(e),
            };
            let routing_slot = match parse_worker_slot(
                arg_str(&args, "routing_slot").as_deref(),
                "routing_slot",
            ) {
                Ok(s) => s,
                Err(e) => return ToolOutput::err(e),
            };
            let fallback_slot = match parse_worker_slot(
                arg_str(&args, "fallback_slot").as_deref(),
                "fallback_slot",
            ) {
                Ok(s) => s,
                Err(e) => return ToolOutput::err(e),
            };
            let req = SpawnTaskRequest {
                title,
                goal: arg_str_raw(&args, "goal"),
                prompt: arg_str_raw(&args, "prompt"),
                source_task_ids,
                project_id: arg_str(&args, "project_id"),
                branch: arg_str(&args, "branch"),
                explicit_use_worktree: arg_bool(&args, "use_worktree"),
                worktree_hint: arg_str(&args, "worktree_hint"),
                work_type: arg_str(&args, "work_type"),
                one_way_door: arg_bool(&args, "one_way_door").unwrap_or(false),
                routing_slot,
                fallback_slot,
                suggested_slug: arg_str(&args, "suggested_slug"),
                unclassified_reason: arg_str(&args, "unclassified_reason"),
                agent_id: arg_str(&args, "agent_id"),
                model: arg_str(&args, "model"),
                work_key,
                blocked_by,
                merge_blockers: Vec::new(),
                block_note: arg_str_raw(&args, "block_note"),
                autonomy_mode,
                loop_config,
                requested_node_id: agent_node_arg(state, &args),
                repo_id: None,
                consume_pending_launcher_node: true,
                started_from: None,
                start: arg_bool(&args, "start").unwrap_or(true),
                default_work_type: "bounded_feature",
            };
            let explicit_override = req
                .model
                .as_deref()
                .is_some_and(|m| !m.trim().is_empty())
                || req
                    .agent_id
                    .as_deref()
                    .is_some_and(|a| !a.trim().is_empty());
            match spawn::spawn_orchestrator_task(state, req).await {
                Ok(outcome) => {
                    let task = outcome.task;
                    let base_routing_display = format_routing_badge(
                        task.routing_slot,
                        task.work_type.as_deref(),
                        &task.model,
                    );
                    let routing_display = if explicit_override {
                        format!("{base_routing_display} (override)")
                    } else {
                        base_routing_display
                    };
                    if task.machine_run.is_some() && !outcome.started {
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": false,
                            "awaiting_confirmation": true,
                            "note": "Nothing runs until the user confirms the machines on the card. Tell them that in one sentence.",
                            "model_override": explicit_override,
                            "routing_display": routing_display
                        }))
                    } else if outcome.blocked {
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": false,
                            "blocked": true,
                            "linear_blockers": outcome.linear_blockers,
                            "work_type": task.work_type,
                            "routing_slot": task.routing_slot,
                            "base_routing_slot": task.base_routing_slot,
                            "slot_escalation_reason": task.slot_escalation_reason,
                            "model_override": explicit_override,
                            "routing_display": routing_display
                        }))
                    } else if outcome.started || outcome.queued {
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": outcome.started,
                            "queued": outcome.queued,
                            "work_type": task.work_type,
                            "routing_slot": task.routing_slot,
                            "base_routing_slot": task.base_routing_slot,
                            "slot_escalation_reason": task.slot_escalation_reason,
                            "model_override": explicit_override,
                            "routing_display": routing_display
                        }))
                    } else {
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": false,
                            "work_type": task.work_type,
                            "routing_slot": task.routing_slot,
                            "base_routing_slot": task.base_routing_slot,
                            "slot_escalation_reason": task.slot_escalation_reason,
                            "model_override": explicit_override,
                            "routing_display": routing_display
                        }))
                    }
                }
                Err(e) => ToolOutput::err(e.into_message()),
            }
        }
        "task_block" => {
            let task_id = match role {
                OrchestratorRole::TaskWorker => resolve_worker_task_id(state, auth, &args),
                OrchestratorRole::Orchestrator => arg_required_str(&args, &["task_id", "id"]),
            };
            let blocker_ids = parse_ids_input(&args, "blocked_by").map(Option::unwrap_or_default);
            let (task_id, blocker_ids) = match (task_id, blocker_ids) {
                (Ok(task_id), Ok(ids)) => (task_id, ids),
                (Err(e), _) | (_, Err(e)) => return ToolOutput::err(e),
            };
            let note = arg_str_raw(&args, "note");
            let blocked = blockers::block(state, &task_id, &blocker_ids, note.as_deref()).await;
            let blocked = match (blocked, role) {
                (Ok(task), OrchestratorRole::TaskWorker) => {
                    blockers::pause_own_turn(state, task).await
                }
                (Ok(task), OrchestratorRole::Orchestrator) => Ok(task),
                (Err((_, e)), _) => Err(e),
            };
            match blocked {
                Ok(task) => ToolOutput::ok_json(&json!({ "task": task, "blocked": true })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_unblock" => {
            let task_id = arg_required_str(&args, &["task_id", "id"]);
            let blocker_ids = parse_ids_input(&args, "blocker_ids");
            let (task_id, blocker_ids) = match (task_id, blocker_ids) {
                (Ok(task_id), Ok(ids)) => (task_id, ids),
                (Err(e), _) | (_, Err(e)) => return ToolOutput::err(e),
            };
            match blockers::unblock(state, &task_id, blocker_ids.as_deref()) {
                Ok(task) => ToolOutput::ok_json(&json!({ "task": task })),
                Err((_, e)) => ToolOutput::err(e),
            }
        }
        "task_spawn_subthreads" => {
            into_output(match role {
                OrchestratorRole::Orchestrator => spawn_parent_with_subthreads(state, &args).await,
                OrchestratorRole::TaskWorker => match resolve_worker_task_id(state, auth, &args) {
                    Ok(id) => spawn_own_subthreads(state, &id, &args).await,
                    Err(e) => Err(e),
                },
            })
        }
        "task_run_writers" => into_output(match resolve_worker_task_id(state, auth, &args) {
            Ok(id) => run_writers(state, &id, &args).await,
            Err(e) => Err(e),
        }),
        "task_group" => into_output(group_threads(state, &args).await),
        "task_get_subthread" => into_output(
            resolve_worker_task_id(state, auth, &args).and_then(|id| {
                read_subthread(state, &id, &arg_required_str(&args, &["subthread_id"])?)
            }),
        ),
        "task_get_source" => into_output(
            resolve_worker_task_id(state, auth, &args).and_then(|caller_id| {
                let caller = load_task(&state.db, &caller_id)?;
                let source_task_id = arg_required_str(&args, &["source_task_id"])?;
                let artifact_id = arg_str(&args, "artifact_id");
                let include_subthreads = arg_bool(&args, "include_subthreads").unwrap_or(true);
                handoff::read_source_payload(
                    state,
                    &caller,
                    &source_task_id,
                    artifact_id.as_deref(),
                    include_subthreads,
                )
            }),
        ),
        "task_send_subthread" => {
            let (id, sub_id, content) = match (
                resolve_worker_task_id(state, auth, &args),
                arg_required_str(&args, &["subthread_id"]),
                arg_required_str(&args, &["content"]),
            ) {
                (Ok(id), Ok(sub_id), Ok(content)) => (id, sub_id, content),
                (Err(e), _, _) | (_, Err(e), _) | (_, _, Err(e)) => return ToolOutput::err(e),
            };
            into_output(
                subthreads::send_to_subthread(state, &id, &sub_id, content)
                    .await
                    .map(|task| {
                        json!({
                            "subthread": task,
                            "next": "End your turn now. You are resumed when it has finished.",
                        })
                    }),
            )
        }
        "task_promote_worktree" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let branch = arg_str(&args, "branch");
            let worktree_hint = arg_str(&args, "worktree_hint");
            match promote_task_worktree(
                state,
                &task_id,
                branch.as_deref(),
                worktree_hint.as_deref(),
            )
            .await
            {
                Ok(res) => ToolOutput::ok_json(&res),
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_list" => {
            let status_filter = match arg_str(&args, "status") {
                Some(s) => match OrchTaskStatus::parse(&s) {
                    Ok(st) => Some(st),
                    Err(e) => return ToolOutput::err(e),
                },
                None => None,
            };
            let project_id = arg_str(&args, "project_id");
            let limit = arg_usize(&args, "limit");
            match store::list_tasks(&state.db, status_filter, project_id.as_deref(), limit) {
                Ok(tasks) => {
                    let prefixes = store::project_prefix_map(&state.db);
                    let enriched: Vec<Value> = tasks
                        .iter()
                        .map(|t| task_with_ticket_ids(t, &prefixes))
                        .collect();
                    ToolOutput::ok_json(&json!({ "tasks": enriched }))
                }
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_get" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let include_messages = arg_bool(&args, "include_messages").unwrap_or(true);
            let message_limit = arg_usize(&args, "message_limit").unwrap_or(50).clamp(1, 200);
            let task = match store::get_task(&state.db, &task_id) {
                Ok(Some(t)) => t,
                Ok(None) => match store::find_task_by_internal_ticket_id(&state.db, &task_id) {
                    Ok(Some(t)) => t,
                    Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                    Err(e) => return ToolOutput::err(e),
                },
                Err(e) => return ToolOutput::err(e),
            };
            let mut messages = if include_messages {
                store::list_task_messages(&state.db, &task.id).unwrap_or_default()
            } else {
                Vec::new()
            };
            if messages.len() > message_limit {
                messages = messages.split_off(messages.len() - message_limit);
            }
            let decisions = store::list_decisions(&state.db, Some(&task.id)).unwrap_or_default();
            let artifacts = store::list_artifacts(&state.db, Some(&task.id)).unwrap_or_default();
            let prefixes = store::project_prefix_map(&state.db);
            ToolOutput::ok_json(&json!({
                "task": task_with_ticket_ids(&task, &prefixes),
                "messages": messages,
                "decisions": decisions,
                "artifacts": artifacts
            }))
        }
        "task_send" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let content = match arg_str_raw(&args, "content").or_else(|| arg_str_raw(&args, "prompt"))
            {
                Some(v) if !v.trim().is_empty() => v,
                _ => return ToolOutput::err("Missing required string argument 'content'"),
            };
            match store::list_decisions(&state.db, Some(&task_id)) {
                Ok(decisions) => {
                    if let Some(pending) = decisions
                        .into_iter()
                        .find(|d| {
                            d.status == "pending" && !matches!(d.kind.as_str(), "results" | "versions")
                        })
                    {
                        let guidance = if pending.kind == "plan" {
                            format!(
                                "Use `task_decide` with decision_id=\"{}\" and action=\"approve\" or \"revise\" instead of `task_send`.",
                                pending.id
                            )
                        } else {
                            format!(
                                "Use `task_decide` with decision_id=\"{}\" and answer/option_id instead of `task_send`.",
                                pending.id
                            )
                        };
                        return ToolOutput::err(format!(
                            "Task '{task_id}' has a pending {} card (decision_id: '{}'). {guidance}",
                            pending.kind, pending.id
                        ));
                    }
                }
                Err(e) => return ToolOutput::err(e),
            }
            match crate::coordination::orchestrator::ticket_manager::send_message(
                &state.app,
                &task_id,
                content,
                Vec::new(),
            )
            .await
            {
                Ok((task, queued)) => ToolOutput::ok_json(&json!({
                    "task": task,
                    "started": !queued,
                    "queued": queued
                })),
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_decide" => {
            let decision_id = match arg_required_str(&args, &["decision_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let answer = arg_str_raw(&args, "answer").unwrap_or_default();
            let option_id = arg_str(&args, "option_id");
            let action = arg_str(&args, "action");
            let model = arg_str(&args, "model");
            let resume = arg_bool(&args, "resume").unwrap_or(true);
            match resolve_decision_with_attachments(
                state,
                &decision_id,
                &answer,
                option_id.as_deref(),
                action.as_deref(),
                resume,
                Vec::new(),
                model.as_deref(),
                None,
                None,
            )
            .await
            {
                Ok(decision) => ToolOutput::ok_json(&decision),
                Err((_, msg)) => ToolOutput::err(msg),
            }
        }
        "task_publish_decision" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            execute_decision_request(state, &task_id, &args).await
        }
        "task_request_decision" => {
            let task_id = match resolve_worker_task_id(state, auth, &args) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            execute_decision_request(state, &task_id, &args).await
        }
        "task_publish_artifact" => {
            let task_id = match role {
                OrchestratorRole::TaskWorker => match resolve_worker_task_id(state, auth, &args) {
                    Ok(v) => v,
                    Err(e) => return ToolOutput::err(e),
                },
                OrchestratorRole::Orchestrator => match arg_required_str(&args, &["task_id", "id"])
                {
                    Ok(v) => v,
                    Err(e) => return ToolOutput::err(e),
                },
            };
            let task = match store::get_task(&state.db, &task_id) {
                Ok(Some(t)) => t,
                Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => return ToolOutput::err(e),
            };
            let kind = match arg_required_str(&args, &["kind"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let title = match arg_required_str(&args, &["title"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let existing = match arg_str(&args, "artifact_id") {
                Some(artifact_id) => {
                    let existing = match store::get_artifact(&state.db, &artifact_id) {
                        Ok(Some(a)) => a,
                        Ok(None) => {
                            return ToolOutput::err(format!("Artifact '{artifact_id}' not found"));
                        }
                        Err(e) => return ToolOutput::err(e),
                    };
                    if existing.task_id != task.id {
                        return ToolOutput::err(format!(
                            "Artifact '{artifact_id}' does not belong to task '{}'",
                            task.id
                        ));
                    }
                    Some(existing)
                }
                None => None,
            };
            let new_ref = args.get("ref").filter(|v| !v.is_null()).cloned();
            let mut metadata = args
                .get("metadata")
                .cloned()
                .filter(|v| v.is_object())
                .or_else(|| {
                    existing
                        .as_ref()
                        .filter(|_| new_ref.is_some())
                        .map(|a| a.metadata.clone())
                });
            let reference = match apply_artifact_ref(new_ref, &mut metadata) {
                Ok(r) => r,
                Err(e) => return ToolOutput::err(e),
            };
            let stored_kind = match existing.as_ref().map_or_else(
                || stored_artifact_kind(&kind, args["content"].as_str()),
                |a| Ok(a.kind.clone()),
            ) {
                Ok(k) => k,
                Err(e) => return ToolOutput::err(e),
            };
            if is_document(&stored_kind) {
                let refs: Vec<&str> = reference.as_deref().into_iter().collect();
                if let Err(e) = status_refs::check_artifact_links(
                    &state.db,
                    &task.id,
                    &refs,
                    &document_texts(&args),
                ) {
                    return ToolOutput::err(e);
                }
            }
            if let Some(artifact_id) = existing.map(|a| a.id) {
                return match store::update_artifact(
                    &state.db,
                    &artifact_id,
                    UpdateOrchArtifactParams {
                        title: Some(title),
                        content: arg_str_raw(&args, "content"),
                        metadata,
                        author: "agent".to_string(),
                        summary: arg_str(&args, "summary"),
                        ..Default::default()
                    },
                ) {
                    Ok(Some(artifact)) => {
                        state.orchestrator.publish_event(
                            state,
                            OrchEvent::ArtifactUpdated {
                                artifact: artifact.clone(),
                                task_title: task.title,
                                by_roger: role == OrchestratorRole::Orchestrator,
                            },
                        );
                        published_artifact_output(state, &artifact, &args)
                    }
                    Ok(None) => ToolOutput::err(format!("Artifact '{artifact_id}' not found")),
                    Err(e) => ToolOutput::err(e),
                };
            }
            match store::create_artifact(
                &state.db,
                CreateOrchArtifactParams {
                    task_id: task.id.clone(),
                    decision_id: arg_str(&args, "decision_id"),
                    kind,
                    title,
                    path: arg_str(&args, "path"),
                    content: arg_str_raw(&args, "content"),
                    metadata,
                },
            ) {
                Ok(artifact) => {
                    state.orchestrator.publish_event(
                        state,
                        OrchEvent::ArtifactPublished {
                            artifact: artifact.clone(),
                            task_title: task.title,
                            by_roger: role == OrchestratorRole::Orchestrator,
                        },
                    );
                    published_artifact_output(state, &artifact, &args)
                }
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_complete" => {
            let task_id = match resolve_worker_task_id(state, auth, &args) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let task = match store::get_task(&state.db, &task_id) {
                Ok(Some(t)) => t,
                Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => return ToolOutput::err(e),
            };
            if let Err(e) = subthreads::refuse_if_waiting(&state.db, &task.id) {
                return ToolOutput::err(e);
            }
            match subthreads::open_subthreads(&state.db, &task.id) {
                Ok(open) if open.is_empty() => {}
                Ok(open) => {
                    let can_transition = !build_teams::has_writers(&open)
                        && matches!(
                            subthreads::has_transitioned_from_results(&state.db, &task.id),
                            Ok(true)
                        );
                    if can_transition {
                        if let Err(e) =
                            subthreads::close_open_subthreads_for_transition(state, &task.id).await
                        {
                            return ToolOutput::err(e);
                        }
                    } else {
                        return ToolOutput::err("The user has not picked from your sub-threads' results yet. Show them with `task_request_decision` (`kind: \"results\"`), then end your turn.");
                    }
                }
                Err(e) => return ToolOutput::err(e),
            }
            let art_inputs = match parse_artifacts_input(&args) {
                Ok(a) => a,
                Err(e) => return ToolOutput::err(e),
            };
            if let Err(e) = check_card_links(&state.db, &task.id, &args, &art_inputs) {
                return ToolOutput::err(e);
            }
            let suggested_actions = match parse_suggested_actions_input(&args) {
                Ok(a) => a,
                Err(e) => return ToolOutput::err(e),
            };
            let run_targets = match parse_run_to_test_input(&args) {
                Ok(r) => r,
                Err(e) => return ToolOutput::err(e),
            };
            let mut summary = arg_str_raw(&args, "summary")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Task completed".to_string());
            let has_changes = has_unmerged_changes(state, &task).await;
            let has_suggested_actions = suggested_actions
                .as_ref()
                .is_some_and(|items| !items.is_empty());
            let has_spec_artifact = art_inputs
                .iter()
                .any(|a| normalize_artifact_kind(&a.kind).as_deref() == Ok("spec"));
            if let Err(e) = check_task_complete_not_asking_questions(
                &task,
                &summary,
                has_changes,
                has_suggested_actions,
                has_spec_artifact,
            ) {
                return ToolOutput::err(e);
            }
            if task.is_turbo_lead() {
                match crate::coordination::orchestrator::turbo::missing_slices_note(state, &task)
                    .await
                {
                    Ok(Some(note)) => summary = format!("{summary}\n\n{note}"),
                    Ok(None) => {}
                    Err(e) => return ToolOutput::err(e),
                }
            }
            let turn_open = state.orchestrator.is_task_active(&task.id).await;
            let already_completed = matches!(
                task.status,
                OrchTaskStatus::Testing | OrchTaskStatus::Completed
            ) && (!turn_open || state.orchestrator.has_turn_handed_back(&task.id).await)
                && task.latest_summary.trim() == summary.trim();
            if already_completed {
                let existing_artifacts =
                    store::list_artifacts(&state.db, Some(&task.id)).unwrap_or_default();
                let output = ToolOutput::ok_json(&json!({
                    "task": task,
                    "artifacts": existing_artifacts,
                }));
                return with_status_warnings(state, output, &card_texts(&args, &existing_artifacts));
            }
            let artifacts =
                match persist_inline_artifacts(state, &task.id, &task.title, None, art_inputs) {
                    Ok(a) => a,
                    Err(e) => return ToolOutput::err(e),
                };
            let shell_loop_active =
                task.has_active_loop() && task.loop_mode() == LoopMode::ShellCheck;
            let nothing_to_test = turn_open
                && !shell_loop_active
                && task.work_stage == "research"
                && !has_changes;
            let status = if nothing_to_test {
                OrchTaskStatus::Completed
            } else {
                OrchTaskStatus::Testing
            };
            let updated = match store::update_task(
                &state.db,
                &task.id,
                UpdateOrchTaskParams {
                    status: Some(status),
                    latest_summary: Some(summary.clone()),
                    current_activity: Some(None),
                    error: Some(None),
                    suggested_actions,
                    run_targets,
                    conflict_resolution: task.conflict_resolution.clone().map(|r| {
                        Some(ConflictResolution {
                            handed_over: true,
                            ..r
                        })
                    }),
                    ..Default::default()
                },
            ) {
                Ok(Some(t)) => t,
                Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => return ToolOutput::err(e),
            };
            state.orchestrator.mark_turn_handed_back(&updated.id).await;
            let completed = OrchEvent::TaskCompleted {
                task_id: updated.id.clone(),
                title: updated.title.clone(),
                summary: updated.latest_summary.clone(),
                artifacts: artifacts.clone(),
            };
            // With no turn open there are no checks to wait for.
            let updated = if status == OrchTaskStatus::Testing
                && !state.orchestrator.is_task_active(&updated.id).await
            {
                match settle_finished_task(state, &updated.id, Some(completed)).await {
                    Ok(settled) => settled.unwrap_or(updated),
                    Err(e) => return ToolOutput::err(e),
                }
            } else {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated.clone() });
                state.orchestrator.publish_event(state, completed);
                updated
            };
            let output = ToolOutput::ok_json(&json!({
                "task": updated,
                "artifacts": artifacts
            }));
            with_status_warnings(state, output, &card_texts(&args, &artifacts))
        }
        "task_loop_retry" => {
            let task_id = match resolve_worker_task_id(state, auth, &args) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let reason = match arg_required_str(&args, &["reason"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let next_focus = arg_str_raw(&args, "next_focus");
            let failure_key = arg_str(&args, "failure_key");
            into_output(
                loop_runner::record_self_check_retry(
                    state,
                    &task_id,
                    &reason,
                    next_focus.as_deref(),
                    failure_key.as_deref(),
                )
                .await,
            )
        }
        "task_diff" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let task = match store::get_task(&state.db, &task_id) {
                Ok(Some(t)) => t,
                Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => return ToolOutput::err(e),
            };
            let diff = capture_task_git_diff(state, &task).await;
            ToolOutput::ok_json(&diff)
        }
        "task_read_file" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let path = match arg_required_str(&args, &["path"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let task = match store::get_task(&state.db, &task_id) {
                Ok(Some(t)) => t,
                Ok(None) => return ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => return ToolOutput::err(e),
            };
            let settings = state.db.get_settings().unwrap_or_default();
            let workspace = resolve_task_workspace(state, &task, &settings);
            match read_safe_workspace_text(&workspace, &path) {
                Ok(file) => ToolOutput::ok_json(&file),
                Err(SafeFileError::BadRequest(m))
                | Err(SafeFileError::Forbidden(m))
                | Err(SafeFileError::NotFound(m))
                | Err(SafeFileError::Internal(m)) => ToolOutput::err(m),
            }
        }
        "task_stop" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            match subthreads::stop_with_subthreads(state, &task_id).await {
                Ok(Some((task, stopped))) => ToolOutput::ok_json(&json!({
                    "task_id": task_id,
                    "stopped": stopped,
                    "task": task
                })),
                Ok(None) => ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_cancel" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            match subthreads::cancel_with_subthreads(state, &task_id).await {
                Ok(Some(task)) => ToolOutput::ok_json(&task),
                Ok(None) => ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => ToolOutput::err(e),
            }
        }
        "task_delete" => {
            let task_id = match arg_required_str(&args, &["task_id", "id"]) {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            match subthreads::delete_with_subthreads(state, &task_id).await {
                Ok(Some(deleted)) => ToolOutput::ok_json(&deleted),
                Ok(None) => ToolOutput::err(format!("Task '{task_id}' not found")),
                Err(e) => ToolOutput::err(e),
            }
        }
        other => ToolOutput::err(format!("Unknown orchestrator tool '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn temp_db() -> (Database, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-mcp-orch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        db.with_conn(roger_db::init_orchestrator_tables).unwrap();
        (db, dir)
    }

    #[test]
    fn validate_task_title_rejects_generic_replies_and_accepts_real_titles() {
        for bad in ["", "   ", "y", "yes", "Yes!", "do this", "OK.", "sure", "a"] {
            assert!(
                validate_task_title(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
        assert_eq!(
            validate_task_title("  Fix checkout race  ").unwrap(),
            "Fix checkout race"
        );
        assert_eq!(
            validate_task_title("Audit thread creation").unwrap(),
            "Audit thread creation"
        );
    }

    #[test]
    fn resolve_requested_routing_maps_work_types_one_way_door_and_unclassified() {
        let (db, dir) = temp_db();

        let (easy, proposal) =
            resolve_requested_routing(&db, &json!({ "work_type": "lookup" }), "bounded_feature")
                .unwrap();
        assert!(proposal.is_none());
        assert_eq!(easy.work_type, "lookup");
        assert_eq!(easy.base_slot, RoutingSlot::Easy);
        assert_eq!(easy.slot, RoutingSlot::Easy);
        assert_eq!(easy.escalation_reason, None);

        let (escalated, _) = resolve_requested_routing(
            &db,
            &json!({ "work_type": "bounded_feature", "one_way_door": true }),
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(escalated.base_slot, RoutingSlot::Medium);
        assert_eq!(escalated.slot, RoutingSlot::Hard);
        assert_eq!(escalated.escalation_reason.as_deref(), Some("one_way_door"));

        let (uncl, prop) = resolve_requested_routing(
            &db,
            &json!({
                "work_type": "unclassified",
                "fallback_slot": "hard",
                "suggested_slug": "billing-audit",
                "unclassified_reason": "No billing audit work type exists"
            }),
            "bounded_feature",
        )
        .unwrap();
        assert_eq!(uncl.work_type, "unclassified:billing_audit");
        assert_eq!(uncl.slot, RoutingSlot::Hard);
        assert!(prop.is_some());

        let unknown =
            resolve_requested_routing(&db, &json!({ "work_type": "nonexistent_slug" }), "bounded_feature");
        assert!(unknown.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_high_parent_does_not_leak_slot_to_subthreads() {
        let (db, dir) = temp_db();
        let parent = store::create_task(
            &db,
            CreateOrchTaskParams {
                title: "Swarm plan".to_string(),
                goal: "Plan slices".to_string(),
                agent_id: "claude".to_string(),
                model: "opus-high".to_string(),
                work_type: Some("swarm_plan".to_string()),
                routing_slot: Some(RoutingSlot::Hardest),
                base_routing_slot: Some(RoutingSlot::Hard),
                ..Default::default()
            },
        )
        .unwrap();

        let specs = parse_subthread_items(
            &db,
            &json!({
                "items": [
                    { "title": "Slice A", "prompt": "Build slice A" },
                    { "title": "Slice B", "prompt": "Check logs", "work_type": "log_triage" }
                ]
            }),
            Some(&parent),
        )
        .unwrap();
        assert_eq!(specs[0].work_type.as_deref(), Some("bounded_feature"));
        assert_eq!(specs[0].routing_slot, Some(RoutingSlot::Medium));
        assert_eq!(specs[1].work_type.as_deref(), Some("log_triage"));
        assert_eq!(specs[1].routing_slot, Some(RoutingSlot::Easy));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_spawn_schema_uses_two_layer_work_type_index() {
        let tools = orchestrator_tools();
        let spawn = tools.iter().find(|t| t.name == "task_spawn").unwrap();
        let props = &spawn.input_schema["properties"];
        assert!(props.get("task_class").is_none());
        assert!(props.get("model_tier").is_none());
        assert!(props.get("work_type").is_some());
        assert!(props.get("one_way_door").is_some());
        assert!(props.get("fallback_slot").is_some());
        assert!(props.get("suggested_slug").is_some());
        assert!(props.get("unclassified_reason").is_some());
        assert!(props.get("routing_slot").is_some());

        let worker_tools = task_worker_tools();
        let writers = worker_tools.iter().find(|t| t.name == "task_run_writers").unwrap();
        assert!(writers.input_schema["properties"]["items"]["items"]["properties"]
            .get("work_type")
            .is_some());
    }

    fn temp_state() -> (ServerState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-mcp-models-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        db.with_conn(roger_db::init_orchestrator_tables).unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap();
        let state = ServerState::new_with_data_dir(db, agents, dir.clone(), 0);
        (state, dir)
    }

    fn parse_ok_json(out: ToolOutput) -> Value {
        match out {
            ToolOutput::Json(v) => v,
            ToolOutput::Error(msg) => panic!("unexpected tool error: {msg}"),
        }
    }

    #[tokio::test]
    async fn models_get_update_and_preset_manage_end_to_end() {
        let (state, dir) = temp_state();
        let auth = AuthContext::UiClient;
        let role = OrchestratorRole::Orchestrator;
        let mut rx = state.events.subscribe();

        let initial = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_get",
                json!({ "include_available": false }),
            )
            .await,
        );
        assert_eq!(initial["configured"]["3d_build"]["agent"], "claude");
        assert_eq!(initial["configured"]["3d_build"]["model"], "opus-medium");
        assert_eq!(initial["configured"]["dispatch"]["model"], "haiku");
        assert_eq!(initial["configured"]["define"]["agent"], "claude");
        assert_eq!(initial["configured"]["define"]["model"], "sonnet-medium");
        assert_eq!(initial["presets"].as_array().unwrap().len(), 3);
        assert!(initial.get("build_writers").is_none());
        assert!(initial["work_type_index"].as_array().unwrap().len() >= 40);
        assert_eq!(initial["active_preset_id"], "builtin:claude");

        let applied = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_update",
                json!({ "preset": "Hybrid" }),
            )
            .await,
        );
        assert_eq!(applied["preset_applied"], "builtin:hybrid");
        assert_eq!(applied["active_preset_id"], "builtin:hybrid");
        assert_eq!(applied["configured"]["dispatch"]["model"], "gemini-helium-low");
        assert_eq!(applied["configured"]["hardest"]["model"], "opus-high");
        assert_eq!(applied["configured"]["3d_build"]["model"], "opus-medium");
        assert_eq!(applied["configured"]["define"]["agent"], "agy");
        assert_eq!(applied["configured"]["define"]["model"], "gemini-helium-high");
        let mut saw_settings_updated = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, ServerEvent::SettingsUpdated(_)) {
                saw_settings_updated = true;
            }
        }
        assert!(saw_settings_updated);

        let patched = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_update",
                json!({
                    "slots": {
                        "3d_build": "gemini-4-neon-high",
                        "easy": { "agent": "claude", "model": "haiku" },
                        "define": { "agent": "claude", "model": "sonnet-low" }
                    },
                    "fallback_on_claude_limit": {
                        "3d_design": { "agent": "agy", "model": "gemini-4-neon-high" },
                        "define": { "agent": "agy", "model": "gemini-helium-high" }
                    }
                }),
            )
            .await,
        );
        assert_eq!(patched["configured"]["3d_build"]["agent"], "agy");
        assert_eq!(
            patched["configured"]["3d_build"]["model"],
            "gemini-4-neon-high"
        );
        assert_eq!(patched["configured"]["easy"]["model"], "haiku");
        assert_eq!(patched["configured"]["define"]["agent"], "claude");
        assert_eq!(patched["configured"]["define"]["model"], "sonnet-low");
        let changed_slots: HashSet<&str> = patched["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["slot"].as_str().unwrap())
            .collect();
        assert_eq!(changed_slots, HashSet::from(["3d_build", "easy", "define"]));
        assert_eq!(
            state
                .db
                .get_settings()
                .unwrap()
                .fallback_on_claude_limit
                .define,
            Some(TierModelChoice {
                agent: "agy".to_string(),
                model: "gemini-helium-high".to_string(),
            })
        );
        assert_eq!(
            state
                .db
                .get_settings()
                .unwrap()
                .fallback_on_claude_limit
                .design_3d,
            Some(TierModelChoice {
                agent: "agy".to_string(),
                model: "gemini-4-neon-high".to_string(),
            })
        );

        let cleared_fb = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_update",
                json!({ "fallback_on_claude_limit": { "3d_design": null } }),
            )
            .await,
        );
        assert_eq!(cleared_fb["configured"]["3d_build"]["agent"], "agy");
        assert!(state
            .db
            .get_settings()
            .unwrap()
            .fallback_on_claude_limit
            .design_3d
            .is_none());

        let bad_slot = execute_tool(
            &state,
            &auth,
            role,
            "models_update",
            json!({ "slots": { "nope": "opus-high" } }),
        )
        .await;
        assert!(matches!(bad_slot, ToolOutput::Error(_)));

        let bad_preset = execute_tool(
            &state,
            &auth,
            role,
            "models_update",
            json!({ "preset": "nonexistent" }),
        )
        .await;
        assert!(matches!(bad_preset, ToolOutput::Error(_)));

        let created = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_preset_manage",
                json!({
                    "action": "create",
                    "name": "My Studio",
                    "slots": { "3d_build": { "agent": "claude", "model": "opus-medium" } }
                }),
            )
            .await,
        );
        let created_id = created["preset"]["id"].as_str().unwrap().to_string();
        assert!(created_id.starts_with("preset_"));
        assert_eq!(created["preset"]["3d_build"]["model"], "opus-medium");

        let dup_err = execute_tool(
            &state,
            &auth,
            role,
            "models_preset_manage",
            json!({ "action": "create", "name": "my studio" }),
        )
        .await;
        assert!(matches!(dup_err, ToolOutput::Error(_)));

        let updated = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_preset_manage",
                json!({
                    "action": "update",
                    "preset_id": created_id,
                    "name": "My Studio 2",
                    "slots": { "hard": "sonnet-high" }
                }),
            )
            .await,
        );
        assert_eq!(updated["preset"]["name"], "My Studio 2");
        assert_eq!(updated["preset"]["hard"]["model"], "sonnet-high");

        let builtin_err = execute_tool(
            &state,
            &auth,
            role,
            "models_preset_manage",
            json!({ "action": "delete", "preset_id": "builtin:claude" }),
        )
        .await;
        assert!(matches!(builtin_err, ToolOutput::Error(_)));

        let builtin_name_err = execute_tool(
            &state,
            &auth,
            role,
            "models_preset_manage",
            json!({ "action": "delete", "name": "Claude" }),
        )
        .await;
        assert!(matches!(builtin_name_err, ToolOutput::Error(_)));

        let deleted = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_preset_manage",
                json!({ "action": "delete", "preset_id": created_id }),
            )
            .await,
        );
        assert_eq!(deleted["action"], "delete");
        assert!(!state
            .db
            .get_settings()
            .unwrap()
            .model_presets
            .iter()
            .any(|p| p.id == created_id));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
