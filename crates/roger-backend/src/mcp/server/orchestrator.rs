use crate::coordination::orchestrator::autonomy::{self, DecisionPolicy};
use crate::coordination::orchestrator::blockers;
use crate::coordination::orchestrator::linear_blockers;
use crate::coordination::orchestrator::build_teams;
use crate::coordination::orchestrator::bus::{
    infer_model_tier_for_task, normalize_routing_tier, resolve_agent_for_model_switch,
    resolve_model_for_tier, resolve_tier_for_task_class, STAGE2_BUILD_ORCHESTRATOR_MODEL,
};
use crate::coordination::orchestrator::domain_context;
use crate::coordination::orchestrator::fallback;
use crate::coordination::orchestrator::handoff;
use crate::coordination::orchestrator::loop_runner;
use crate::coordination::orchestrator::presets;
use crate::coordination::orchestrator::routes::{
    capture_task_git_diff, discard_unstarted_task, read_artifact_text, read_safe_workspace_text,
    resolve_decision_with_attachments, SafeFileError,
};
use crate::coordination::orchestrator::runner::{
    ensure_task_worktree, promote_task_worktree, require_project_folder, resolve_task_workspace,
    send_or_queue_task_message,
};
use crate::coordination::orchestrator::settle::{has_unmerged_changes, settle_finished_task};
use crate::coordination::orchestrator::status_refs;
use crate::coordination::orchestrator::subthreads::{self, SubthreadSpec};
use crate::coordination::orchestrator::store::{
    self, CreateOrchArtifactParams, CreateOrchDecisionParams, CreateOrchTaskParams,
    UpdateOrchArtifactParams, UpdateOrchTaskParams,
};
use crate::coordination::orchestrator::ticket_manager;
use crate::coordination::orchestrator::types::{
    coerce_markdown_mermaid_kind, normalize_artifact_kind, normalize_decision_kind, AutonomyMode,
    ConflictResolution, LoopMode, OrchArtifact, OrchDecisionOption, OrchDecisionQuestion,
    OrchEvent, OrchLoopConfig, OrchLoopState, OrchSuggestedAction, OrchTask, OrchTaskStatus,
};
use crate::db::Database;
use crate::events::ServerEvent;
use crate::app::{AppState, AuthContext};
use crate::mcp::server::protocol::{
    arg_bool, arg_required_str, arg_str, arg_str_raw, arg_usize, handle_mcp_http, ToolDef,
    ToolOutput,
};
use crate::models::{ModelPreset, PatchSettingsReq, TierFallbackProfile, TierModelChoice};
use crate::runtime::acp_manager::is_orchestrator_session;
use crate::runtime::build_team::BuildTeam;
use crate::runtime::providers;
use crate::workspace::git_diff;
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

const ARTIFACT_LINK_HELP: &str = "Link the words that mention an attached artifact as `[the events board](artifact:<ref>)`.";
const TASK_COMPLETE_TOOL_DESC: &str = "Mark this task complete with a plain-English, domain-first outcome summary for the Review Card (Capabilities Added, Domains & Subdomains, Data Contracts when changed, compact `> [!TIP]` Why / Mental model note, and verification results — omit empty sections and skip file-by-file edit lists). task_id defaults to the caller's task.";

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
                "recommended": { "type": "boolean" }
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
                "task_class": { "type": "string", "enum": ["query", "audit", "ops", "run", "spec", "complex_fix", "build", "3d"] },
                "model_tier": { "type": "string", "enum": ["main", "sub", "orchestrator_neon", "chat", "modeling_3d"] },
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
            "Read configured model assignments across all orchestration tiers (dispatcher, main, build, sub, chat, modeling_3d), effective routing under provider limits, fallback overrides, presets, active preset match, and optionally cached available models.",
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
            "Update configured orchestration models immediately: apply a preset by id/name, override individual tier assignments, toggle auto_switch_on_provider_limit, or update fallback overrides.",
            json!({
                "type": "object",
                "properties": {
                    "preset": {
                        "type": "string",
                        "description": "Built-in or custom preset id or name to apply (e.g. 'builtin:claude', 'Gemini', 'Hybrid')."
                    },
                    "tiers": {
                        "type": "object",
                        "description": "Per-tier model overrides. Keys: dispatcher, main, build, sub, chat, modeling_3d (aliases: 3d, 3d_modeling). Values: { model, agent? } or model string."
                    },
                    "auto_switch_on_provider_limit": {
                        "type": "boolean",
                        "description": "Automatically switch to the fallback profile when a provider hits its usage limit."
                    },
                    "fallback_on_claude_limit": {
                        "type": "object",
                        "description": "Partial update of tier overrides used when Claude hits its limit. Pass null for a tier to clear its override."
                    },
                    "fallback_on_antigravity_limit": {
                        "type": "object",
                        "description": "Partial update of tier overrides used when Antigravity hits its limit. Pass null for a tier to clear its override."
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
                    "tiers": {
                        "type": "object",
                        "description": "Optional per-tier model overrides overlaid onto current choices (create) or existing preset choices (update)."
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
                    "task_class": {
                        "type": "string",
                        "enum": ["query", "audit", "ops", "run", "spec", "complex_fix", "build", "3d"],
                        "description": "Semantic request classification used to pick the right model tier automatically when model_tier is omitted: 'query'/'audit'/'ops' -> 'sub' (fast model for Linear lookups, status checks, scouting, simple mechanical edits); 'spec'/'complex_fix'/'run' -> 'main' (deep reasoning for plans, architecture, tricky/stateful bugs, and direct user-approved operations needing permission-mode parity); 'build' -> 'orchestrator_neon' (well-specced direct implementation); '3d' -> 'modeling_3d' (3D modeling, meshes, geometry, Blender, CAD, procedural 3D assets, and 3D scenes)."
                    },
                    "model_tier": {
                        "type": "string",
                        "enum": ["main", "sub", "orchestrator_neon", "chat", "modeling_3d"],
                        "description": "Explicit model routing tier: 'sub' (fast model via orchestration_sub_model for queries, Linear lookups, scouting, audits, and simple ops), 'main' (Stage-1 specs/plans, architecture, and complex/stateful bug fixes via orchestration_main_model), 'orchestrator_neon' (well-specced build/implementation turns on the configured Build model, or Sonnet High when Build is set to Orchestrator (Opus), which only runs approved plans), 'chat' (drafting answers to Slack questions and other human-facing writing via orchestration_chat_model; not for code, planning or research), or 'modeling_3d' (3D modeling, Blender, CAD, and procedural 3D assets via orchestration_modeling_3d_model). Overrides task_class; overridden by explicit agent_id/model."
                    },
                    "agent_id": { "type": "string", "description": "Optional agent ID override." },
                    "model": { "type": "string", "description": "Optional model override." },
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
                    "requested_node_id": { "type": "string", "description": "Optional execution node target: 'auto', 'local', or a paired worker node id ('node_...')." }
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
                    "task_class": { "type": "string", "enum": ["query", "audit", "ops", "run", "spec", "complex_fix", "build", "3d"] },
                    "parent_task_id": { "type": "string", "description": "Existing thread to add the sub-threads to, instead of title, goal and project_id." },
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
                    "task_class": { "type": "string", "enum": ["query", "audit", "ops", "run", "spec", "complex_fix", "build", "3d"] },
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
                    "artifacts": artifact_schema()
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
            "Cancel an Orchestrator task and stop any active turn.",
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
                                "prompt": { "type": "string", "description": "Everything the writer needs; it sees only this." }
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
            "Pause this task and present a Stacked Plan Card (kind='plan', with a spec artifact and discrete open questions[]), a standalone mid-flight Decision Card (kind='decision'), or the one card with all sub-thread results (kind='results'). task_id defaults to the caller's task.",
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
    ]
}

pub fn tools_for_role(role: OrchestratorRole) -> Vec<ToolDef> {
    match role {
        OrchestratorRole::Orchestrator => orchestrator_tools(),
        OrchestratorRole::TaskWorker => task_worker_tools(),
    }
}

pub async fn handle_orchestrator_mcp(
    State(state): State<AppState>,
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
            if let Some(answer) = crate::sync::away_tool(&state, &name, &args).await {
                return match answer {
                    Ok(done) => ToolOutput::ok_json(&done),
                    Err(e) => ToolOutput::err(e),
                };
            }
            execute_tool(&state, &auth, role, &name, args).await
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

struct RequestedModel {
    agent_id: String,
    model: String,
    task_class: Option<String>,
    model_tier: Option<String>,
}

const GENERIC_REPLY_TITLES: &[&str] = &[
    "y",
    "yes",
    "yep",
    "yeah",
    "yup",
    "ya",
    "n",
    "no",
    "nah",
    "nope",
    "ok",
    "okay",
    "k",
    "kk",
    "sure",
    "go",
    "do it",
    "do this",
    "proceed",
    "continue",
    "lgtm",
    "approved",
    "approve",
    "sounds good",
    "thanks",
    "thank you",
    "thx",
    "ty",
    "please",
    "pls",
];

fn validate_task_title(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Task title cannot be empty".to_string());
    }
    let normalized: String = trimmed
        .trim_matches(|c: char| !c.is_alphanumeric())
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    if normalized.chars().count() < 2 || GENERIC_REPLY_TITLES.contains(&normalized.as_str()) {
        return Err(format!(
            "Task title “{trimmed}” is too generic; provide a short descriptive title of the work to perform."
        ));
    }
    Ok(trimmed.to_string())
}

fn is_non_build_tier(tier: &str) -> bool {
    tier != "orchestrator_neon" && tier != "build"
}

fn resolve_requested_model(
    db: &Database,
    args: &Value,
    default_tier: &str,
) -> Result<RequestedModel, String> {
    let explicit_tier = normalize_routing_tier(arg_str(args, "model_tier").as_deref())?;
    let task_class = arg_str(args, "task_class");
    let classified_tier = resolve_tier_for_task_class(task_class.as_deref())?;
    let effective_tier = explicit_tier.as_deref().or(classified_tier);
    let resolved_tier = effective_tier.unwrap_or(default_tier);
    let (tier_agent, tier_model) = resolve_model_for_tier(db, Some(resolved_tier))?;
    let explicit_model = arg_str(args, "model");
    let mut model = explicit_model.clone().unwrap_or(tier_model);
    let mut agent_id = match arg_str(args, "agent_id") {
        Some(a) => a,
        None if explicit_model.is_some() => {
            resolve_agent_for_model_switch(&tier_agent, None, &model)
        }
        None => tier_agent,
    };
    let explicit_agent = arg_str(args, "agent_id");
    if is_non_build_tier(resolved_tier) && explicit_model.is_none() {
        if let Some(team) = BuildTeam::parse(&model) {
            if explicit_agent.is_none() {
                agent_id = team.lead_agent().to_string();
            }
            model = team.lead;
        } else if model.eq_ignore_ascii_case(STAGE2_BUILD_ORCHESTRATOR_MODEL) {
            let (main_agent, main_model) = resolve_model_for_tier(db, Some("main"))?;
            if let Some(team) = BuildTeam::parse(&main_model) {
                if explicit_agent.is_none() {
                    agent_id = team.lead_agent().to_string();
                }
                model = team.lead;
            } else if !main_model.eq_ignore_ascii_case(STAGE2_BUILD_ORCHESTRATOR_MODEL) {
                if explicit_agent.is_none() {
                    agent_id = main_agent;
                }
                model = main_model;
            }
        }
    }
    let model_tier = if explicit_model.is_some() && explicit_tier.is_none() {
        classified_tier
            .map(str::to_string)
            .or_else(|| infer_model_tier_for_task(db, &model, None))
    } else {
        Some(resolved_tier.to_string())
    };
    Ok(RequestedModel {
        agent_id,
        model,
        task_class,
        model_tier,
    })
}

/// why: Sub-threads run on their parent's model unless an item asks for another. A build team
/// only leads builds, so its sub-threads use the main model.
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
            let mut requested = resolve_requested_model(db, item, "main")?;
            let asks_for_model = ["model", "model_tier", "task_class", "agent_id"]
                .iter()
                .any(|key| arg_str(item, key).is_some());
            if let Some(parent) = parent
                .filter(|p| !asks_for_model && BuildTeam::parse(&p.model).is_none())
            {
                requested.agent_id.clone_from(&parent.agent_id);
                requested.model.clone_from(&parent.model);
                requested.model_tier.clone_from(&parent.model_tier);
            }
            Ok(SubthreadSpec {
                goal: arg_str_raw(item, "goal").unwrap_or_else(|| prompt.clone()),
                title,
                prompt,
                agent_id: requested.agent_id,
                model: requested.model,
                task_class: requested.task_class,
                model_tier: requested.model_tier,
            })
        })
        .collect()
}

fn load_task(db: &Database, id: &str) -> Result<OrchTask, String> {
    store::get_task(db, id)?.ok_or_else(|| format!("Task '{id}' not found"))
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
    let requested = resolve_requested_model(&state.db, args, "main")?;
    let inferred_class = requested.task_class.or_else(|| {
        let first = specs.first()?.task_class.as_deref()?;
        specs
            .iter()
            .all(|s| s.task_class.as_deref() == Some(first))
            .then(|| first.to_string())
    });
    let parent = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            goal: arg_str_raw(args, "goal").unwrap_or_else(|| title.clone()),
            title,
            project_id,
            agent_id: requested.agent_id,
            model: requested.model,
            task_class: inferred_class,
            model_tier: requested.model_tier,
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
    let writers = build_teams::run_writers(state, task_id, slices).await?;
    Ok(json!({
        "writers": writers,
        "next": "End your turn now. You are resumed when all writers have finished, with their branches merged into yours.",
    }))
}

async fn group_threads(state: &AppState, args: &Value) -> Result<Value, String> {
    let ids: Vec<String> = serde_json::from_value(args.get("task_ids").cloned().unwrap_or_default())
        .map_err(|e| format!("Invalid 'task_ids' array: {e}"))?;
    let title = arg_str(args, "title");
    let parent_id = arg_str(args, "parent_task_id");
    let new_parent = |first: &OrchTask| {
        let title = title.ok_or_else(|| "'title' is required for a new parent thread".to_string())?;
        let requested = resolve_requested_model(&state.db, args, "main")?;
        Ok(CreateOrchTaskParams {
            goal: arg_str_raw(args, "goal").unwrap_or_else(|| title.clone()),
            title,
            project_id: first.project_id.clone(),
            base_branch: first.base_branch.clone(),
            agent_id: requested.agent_id,
            model: requested.model,
            task_class: requested.task_class.or_else(|| first.task_class.clone()),
            model_tier: requested.model_tier,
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

fn canonical_tier_key(raw: &str) -> Result<&'static str, String> {
    match raw.trim().to_ascii_lowercase().replace('-', "_").as_str() {
        "dispatcher" => Ok("dispatcher"),
        "main" => Ok("main"),
        "build" | "orchestrator_neon" => Ok("build"),
        "sub" => Ok("sub"),
        "chat" => Ok("chat"),
        "modeling_3d" | "3d" | "3d_modeling" | "three_d" => Ok("modeling_3d"),
        other => Err(format!(
            "Unknown tier '{other}': expected dispatcher, main, build, sub, chat, or modeling_3d"
        )),
    }
}

fn tier_choice_mut<'a>(choices: &'a mut fallback::TierChoices, key: &str) -> &'a mut TierModelChoice {
    match key {
        "dispatcher" => &mut choices.dispatcher,
        "main" => &mut choices.main,
        "build" => &mut choices.build,
        "sub" => &mut choices.sub,
        "chat" => &mut choices.chat,
        _ => &mut choices.modeling_3d,
    }
}

fn fallback_slot_mut<'a>(
    profile: &'a mut TierFallbackProfile,
    key: &str,
) -> &'a mut Option<TierModelChoice> {
    match key {
        "dispatcher" => &mut profile.dispatcher,
        "main" => &mut profile.main,
        "build" => &mut profile.build,
        "sub" => &mut profile.sub,
        "chat" => &mut profile.chat,
        _ => &mut profile.modeling_3d,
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
                .ok_or_else(|| "Tier choice object requires a non-empty 'model' string".to_string())?;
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
        _ => Err("Tier choice must be a model string or { model, agent? } object".to_string()),
    }
}

fn apply_tiers_override(choices: &mut fallback::TierChoices, value: &Value) -> Result<(), String> {
    let map = value
        .as_object()
        .ok_or_else(|| "'tiers' must be an object".to_string())?;
    for (raw_key, val) in map {
        let key = canonical_tier_key(raw_key)?;
        let slot = tier_choice_mut(choices, key);
        let parsed = parse_tier_choice(val, &slot.agent)?;
        *slot = parsed;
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
        let key = canonical_tier_key(raw_key)?;
        let fallback_agent = match key {
            "dispatcher" => &default_choices.dispatcher.agent,
            "main" => &default_choices.main.agent,
            "build" => &default_choices.build.agent,
            "sub" => &default_choices.sub.agent,
            "chat" => &default_choices.chat.agent,
            _ => &default_choices.modeling_3d.agent,
        };
        let slot = fallback_slot_mut(&mut next, key);
        if val.is_null() {
            *slot = None;
        } else {
            let current_agent = slot
                .as_ref()
                .map(|c| c.agent.as_str())
                .unwrap_or(fallback_agent.as_str());
            *slot = Some(parse_tier_choice(val, current_agent)?);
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

    let mut payload = json!({
        "configured": configured,
        "build_writers": settings.orchestration_build_writers,
        "effective": limits.effective,
        "active_profile": limits.active_profile,
        "auto_switch_on_provider_limit": settings.auto_switch_on_provider_limit,
        "fallback_on_claude_limit": settings.fallback_on_claude_limit,
        "fallback_on_antigravity_limit": settings.fallback_on_antigravity_limit,
        "active_preset_id": active_preset_id,
        "presets": presets,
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
    let tiers_arg = args.get("tiers").filter(|v| !v.is_null());
    let auto_switch_arg = arg_bool(args, "auto_switch_on_provider_limit");
    let claude_fb_arg = args
        .get("fallback_on_claude_limit")
        .filter(|v| !v.is_null());
    let agy_fb_arg = args
        .get("fallback_on_antigravity_limit")
        .filter(|v| !v.is_null());

    if preset_arg.is_none()
        && tiers_arg.is_none()
        && auto_switch_arg.is_none()
        && claude_fb_arg.is_none()
        && agy_fb_arg.is_none()
    {
        return ToolOutput::err(
            "Provide at least one field to update: preset, tiers, auto_switch_on_provider_limit, fallback_on_claude_limit, or fallback_on_antigravity_limit".to_string(),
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

    if let Some(tiers_val) = tiers_arg {
        if let Err(e) = apply_tiers_override(&mut next, tiers_val) {
            return ToolOutput::err(e);
        }
    }

    let mut patch = PatchSettingsReq::default();
    let mut changed = Vec::new();
    for (tier, before_choice, after_choice) in [
        ("dispatcher", &before.dispatcher, &next.dispatcher),
        ("main", &before.main, &next.main),
        ("build", &before.build, &next.build),
        ("sub", &before.sub, &next.sub),
        ("chat", &before.chat, &next.chat),
        ("modeling_3d", &before.modeling_3d, &next.modeling_3d),
    ] {
        if before_choice != after_choice {
            changed.push(json!({
                "tier": tier,
                "before": before_choice,
                "after": after_choice,
            }));
            match tier {
                "dispatcher" => {
                    patch.orchestration_dispatcher_agent = Some(after_choice.agent.clone());
                    patch.orchestration_dispatcher_model = Some(after_choice.model.clone());
                }
                "main" => {
                    patch.orchestration_main_agent = Some(after_choice.agent.clone());
                    patch.orchestration_main_model = Some(after_choice.model.clone());
                }
                "build" => {
                    patch.orchestration_build_agent = Some(after_choice.agent.clone());
                    patch.orchestration_build_model = Some(after_choice.model.clone());
                }
                "sub" => {
                    patch.orchestration_sub_agent = Some(after_choice.agent.clone());
                    patch.orchestration_sub_model = Some(after_choice.model.clone());
                }
                "chat" => {
                    patch.orchestration_chat_agent = Some(after_choice.agent.clone());
                    patch.orchestration_chat_model = Some(after_choice.model.clone());
                }
                _ => {
                    patch.orchestration_modeling_3d_agent = Some(after_choice.agent.clone());
                    patch.orchestration_modeling_3d_model = Some(after_choice.model.clone());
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
    let tiers_arg = args.get("tiers").filter(|v| !v.is_null());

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
            if let Some(tiers_val) = tiers_arg {
                if let Err(e) = apply_tiers_override(&mut choices, tiers_val) {
                    return ToolOutput::err(e);
                }
            }
            let preset = ModelPreset {
                id: generate_preset_id(&custom),
                name,
                dispatcher: choices.dispatcher,
                main: choices.main,
                build: choices.build,
                sub: choices.sub,
                chat: Some(choices.chat),
                modeling_3d: Some(choices.modeling_3d),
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
            let updated_preset = if let Some(tiers_val) = tiers_arg {
                let mut choices = fallback::TierChoices {
                    dispatcher: existing.dispatcher,
                    main: existing.main,
                    build: existing.build,
                    sub: existing.sub,
                    chat: existing.chat.unwrap_or_else(|| current.chat.clone()),
                    modeling_3d: existing
                        .modeling_3d
                        .unwrap_or_else(|| current.modeling_3d.clone()),
                };
                if let Err(e) = apply_tiers_override(&mut choices, tiers_val) {
                    return ToolOutput::err(e);
                }
                ModelPreset {
                    id: existing.id,
                    name: renamed.unwrap_or(existing.name),
                    dispatcher: choices.dispatcher,
                    main: choices.main,
                    build: choices.build,
                    sub: choices.sub,
                    chat: Some(choices.chat),
                    modeling_3d: Some(choices.modeling_3d),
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
                    dispatcher: current.dispatcher.clone(),
                    main: current.main.clone(),
                    build: current.build.clone(),
                    sub: current.sub.clone(),
                    chat: Some(current.chat.clone()),
                    modeling_3d: Some(current.modeling_3d.clone()),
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

fn persist_inline_artifacts(
    state: &AppState,
    task_id: &str,
    task_title: &str,
    decision_id: Option<&str>,
    inputs: Vec<ArtifactInput>,
) -> Result<Vec<OrchArtifact>, String> {
    let mut out = Vec::with_capacity(inputs.len());
    for inp in inputs {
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
    if kind == "results" {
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
        let output = ToolOutput::ok_json(&json!({
            "auto_resolved": true,
            "autonomy_mode": "full",
            "policy_reason": reason,
            "decision": resolved,
            "artifacts": artifacts,
            "instruction": instruction
        }));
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

    let output = ToolOutput::ok_json(&json!({
        "decision": decision,
        "artifacts": artifacts
    }));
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

async fn execute_tool(
    state: &AppState,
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
        "projects_list" => match state.db.list_projects() {
            Ok(projects) => ToolOutput::ok_json(&json!({ "projects": projects })),
            Err(e) => ToolOutput::err(e),
        },
        "task_spawn" => {
            let title = match arg_required_str(&args, &["title"]).and_then(|v| validate_task_title(&v))
            {
                Ok(v) => v,
                Err(e) => return ToolOutput::err(e),
            };
            let goal = arg_str_raw(&args, "goal")
                .or_else(|| arg_str_raw(&args, "prompt"))
                .unwrap_or_else(|| title.clone());
            let prompt = arg_str_raw(&args, "prompt").unwrap_or_else(|| goal.clone());
            let source_task_ids = match parse_ids_input(&args, "source_task_ids") {
                Ok(Some(raw_ids)) if !raw_ids.is_empty() => {
                    match handoff::resolve_source_task_ids(&state.db, &raw_ids) {
                        Ok(ids) => ids,
                        Err(e) => return ToolOutput::err(e),
                    }
                }
                Ok(_) => Vec::new(),
                Err(e) => return ToolOutput::err(e),
            };
            let prompt = if !source_task_ids.is_empty() {
                match handoff::build_inherited_context_prompt(
                    state,
                    &source_task_ids,
                    &prompt,
                    false,
                ) {
                    Ok(seeded) => seeded,
                    Err(e) => return ToolOutput::err(e),
                }
            } else {
                prompt
            };
            let explicit_use_worktree = arg_bool(&args, "use_worktree");
            let project_id = arg_str(&args, "project_id");
            let mut branch = arg_str(&args, "branch");
            let mut base_branch: Option<String> = None;
            let worktree_hint = arg_str(&args, "worktree_hint");
            let mut worktree_path: Option<String> = None;
            let autonomy_mode = match arg_str(&args, "autonomy_mode") {
                Some(raw) => match AutonomyMode::parse_strict(&raw) {
                    Ok(m) => m,
                    Err(e) => return ToolOutput::err(e),
                },
                None => AutonomyMode::Off,
            };
            let loop_config = match args.get("loop_config") {
                None | Some(Value::Null) => None,
                Some(raw) => {
                    let parsed: OrchLoopConfig = match serde_json::from_value(raw.clone()) {
                        Ok(cfg) => cfg,
                        Err(e) => return ToolOutput::err(format!("Invalid 'loop_config': {e}")),
                    };
                    match parsed.normalized() {
                        Ok(norm) => norm,
                        Err(e) => return ToolOutput::err(e),
                    }
                }
            };
            let work_key = match parse_work_key_input(&args) {
                Ok(k) => k,
                Err(e) => return ToolOutput::err(e),
            };
            if let Some(ref key) = work_key {
                if let Err(e) = store::check_work_key_free(&state.db, key, None) {
                    return ToolOutput::err(e);
                }
            }

            let mut blocker_ids = match parse_ids_input(&args, "blocked_by") {
                Ok(Some(ids)) if !ids.is_empty() => match blockers::check(state, &ids).await {
                    Ok(ids) => ids,
                    Err((_, e)) => return ToolOutput::err(e),
                },
                Ok(_) => Vec::new(),
                Err(e) => return ToolOutput::err(e),
            };
            let resolved_linear = if let Some(key) = work_key
                .as_deref()
                .and_then(|k| linear_blockers::linear_work_key(Some(k)))
            {
                linear_blockers::resolve_work_key_blockers(state, &key, None).await
            } else {
                linear_blockers::ResolvedLinearBlockers::default()
            };
            for tid in &resolved_linear.thread_ids {
                if !blocker_ids.contains(tid) {
                    blocker_ids.push(tid.clone());
                }
            }
            let linear_note = linear_blockers::format_block_note(&resolved_linear);
            let linear_blockers_list = resolved_linear.linear_blockers;
            let has_blockers = !blocker_ids.is_empty() || !linear_blockers_list.is_empty();

            let loaded_project = if let Some(ref pid) = project_id {
                match state.db.get_project(pid) {
                    Ok(Some(p)) => Some(p),
                    Ok(None) => {
                        if explicit_use_worktree == Some(true) {
                            return ToolOutput::err(format!("Project '{pid}' not found"));
                        }
                        None
                    }
                    Err(e) => return ToolOutput::err(e),
                }
            } else {
                None
            };
            // The card is created before the turn starts, so refusing only there would leave it dead.
            if let Some(Err(e)) = loaded_project.as_ref().map(require_project_folder) {
                return ToolOutput::err(e);
            }

            let requested = match resolve_requested_model(&state.db, &args, "main") {
                Ok(r) => r,
                Err(e) => return ToolOutput::err(e),
            };

            let requested_node_id = args
                .get("requested_node_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| state.workers.take_pending_launcher_node());
            // why: a Turbo lead runs here; the machine picked for it is for its slices.
            let effective_node_target = requested_node_id
                .as_deref()
                .or_else(|| {
                    loaded_project
                        .as_ref()
                        .and_then(|p| p.default_node_id.as_deref())
                })
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let targets_remote_node = autonomy_mode != AutonomyMode::Turbo
                && effective_node_target.is_some_and(|raw| {
                    !raw.eq_ignore_ascii_case("auto") && !raw.eq_ignore_ascii_case("local")
                });
            let effective_is_auto = autonomy_mode != AutonomyMode::Turbo
                && effective_node_target.is_none_or(|raw| raw.eq_ignore_ascii_case("auto"));
            let defer_for_remote_placement = targets_remote_node
                || (effective_is_auto
                    && state
                        .db
                        .list_worker_nodes()
                        .unwrap_or_default()
                        .iter()
                        .any(|n| n.enabled));

            let repo_default_worktree = match loaded_project {
                Some(ref proj) => {
                    proj.default_use_worktree
                        && !proj.path.trim().is_empty()
                        && git_diff::is_git_repo(&PathBuf::from(proj.path.trim())).await
                }
                None => false,
            };
            let use_worktree = repo_default_worktree || explicit_use_worktree == Some(true);
            let mut created_worktree: Option<(PathBuf, PathBuf, String)> = None;

            if use_worktree {
                let Some(ref proj) = loaded_project else {
                    return ToolOutput::err("project_id is required when use_worktree=true");
                };
                let repo_path = PathBuf::from(proj.path.trim());
                if proj.path.trim().is_empty() || !repo_path.is_dir() {
                    return ToolOutput::err(
                        "Cannot create a worktree: selected project has no valid folder path",
                    );
                }
                let resolved_base = branch
                    .clone()
                    .or_else(|| {
                        proj.default_branch
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .or(git_diff::current_git_branch(&repo_path).await);
                // Created when the thread starts, so it includes what its blockers merge.
                if (has_blockers && repo_default_worktree) || defer_for_remote_placement {
                    base_branch = resolved_base;
                    branch = None;
                } else {
                    let hint = worktree_hint.as_deref().unwrap_or(title.as_str());
                    match git_diff::create_git_worktree(
                        &repo_path,
                        &state.db.worktrees_dir,
                        &proj.name,
                        resolved_base.as_deref(),
                        Some(hint),
                    )
                    .await
                    {
                        Ok(wt) => {
                            base_branch = resolved_base;
                            created_worktree =
                                Some((repo_path, wt.path.clone(), wt.branch.clone()));
                            branch = Some(wt.branch);
                            worktree_path = Some(wt.path.to_string_lossy().to_string());
                        }
                        Err(e) => return ToolOutput::err(e),
                    }
                }
            } else if let Some(ref proj) = loaded_project {
                let repo_path = PathBuf::from(proj.path.trim());
                if !proj.path.trim().is_empty() && repo_path.is_dir() && branch.is_none() {
                    branch = git_diff::current_git_branch(&repo_path).await;
                }
            }

            let task = match store::create_task(
                &state.db,
                CreateOrchTaskParams {
                    title,
                    goal,
                    project_id,
                    branch,
                    base_branch,
                    worktree_path,
                    agent_id: requested.agent_id,
                    model: requested.model,
                    task_class: requested.task_class,
                    model_tier: requested.model_tier,
                    work_key,
                    allow_duplicate_work_key: false,
                    parent_task_id: None,
                    source_task_ids,
                    requested_node_id,
                },
            ) {
                Ok(t) => t,
                Err(e) => {
                    if let Some((repo_path, wt_path, wt_branch)) = created_worktree {
                        let _ = git_diff::remove_git_worktree(
                            &repo_path,
                            &state.db.worktrees_dir,
                            &wt_path,
                            Some(&wt_branch),
                        )
                        .await;
                    }
                    return ToolOutput::err(e);
                }
            };
            let task = if autonomy_mode.is_autonomous() || loop_config.is_some() {
                match store::update_task(
                    &state.db,
                    &task.id,
                    UpdateOrchTaskParams {
                        autonomy_mode: autonomy_mode.is_autonomous().then_some(autonomy_mode),
                        loop_config: loop_config.clone().map(Some),
                        loop_state: loop_config
                            .as_ref()
                            .map(|_| Some(OrchLoopState::initial_running())),
                        ..Default::default()
                    },
                ) {
                    Ok(Some(updated)) => updated,
                    Ok(None) => task,
                    Err(e) => {
                        if let Some((repo_path, wt_path, wt_branch)) = created_worktree {
                            let _ = git_diff::remove_git_worktree(
                                &repo_path,
                                &state.db.worktrees_dir,
                                &wt_path,
                                Some(&wt_branch),
                            )
                            .await;
                        }
                        return ToolOutput::err(e);
                    }
                }
            } else {
                task
            };
            if has_blockers {
                let explicit_note = arg_str_raw(&args, "block_note");
                let note = match (explicit_note, linear_note) {
                    (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
                    (a, b) => a.or(b),
                };
                let held = linear_blockers::apply_initial_holds(
                    state,
                    &task.id,
                    &prompt,
                    &blocker_ids,
                    &linear_blockers_list,
                    note.as_deref(),
                )
                .await;
                return match held {
                    Ok(task) => {
                        state
                            .orchestrator
                            .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });
                        let linear_keys: Vec<&str> =
                            linear_blockers_list.iter().map(|(k, _)| k.as_str()).collect();
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": false,
                            "blocked": true,
                            "linear_blockers": linear_keys
                        }))
                    }
                    Err(e) => {
                        discard_unstarted_task(state, &task.id).await;
                        ToolOutput::err(e)
                    }
                };
            }
            state
                .orchestrator
                .publish_event(state, OrchEvent::TaskCreated { task: task.clone() });

            let start = arg_bool(&args, "start").unwrap_or(true);
            if start && !prompt.trim().is_empty() {
                match ticket_manager::start_new_thread(state, &task.id, prompt, Vec::new()).await {
                    Ok(task) => {
                        let queued = task.status == OrchTaskStatus::Queued;
                        ToolOutput::ok_json(&json!({
                            "task": task,
                            "started": !queued,
                            "queued": queued
                        }))
                    }
                    Err(e) => {
                        discard_unstarted_task(state, &task.id).await;
                        ToolOutput::err(e)
                    }
                }
            } else {
                ToolOutput::ok_json(&json!({
                    "task": task,
                    "started": false
                }))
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
            match send_or_queue_task_message(state.clone(), task_id, content, Vec::new()).await {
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
            let artifacts =
                match persist_inline_artifacts(state, &task.id, &task.title, None, art_inputs) {
                    Ok(a) => a,
                    Err(e) => return ToolOutput::err(e),
                };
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
            if task.is_turbo_lead() {
                match crate::coordination::orchestrator::turbo::missing_slices_note(state, &task)
                    .await
                {
                    Ok(Some(note)) => summary = format!("{summary}\n\n{note}"),
                    Ok(None) => {}
                    Err(e) => return ToolOutput::err(e),
                }
            }
            // With its turn still open the worker's final checks are running. Research that
            // changed nothing has nothing to check.
            let turn_open = state.orchestrator.is_task_active(&task.id).await;
            let shell_loop_active =
                task.has_active_loop() && task.loop_mode() == LoopMode::ShellCheck;
            let nothing_to_test = turn_open
                && !shell_loop_active
                && task.work_stage == "research"
                && !has_unmerged_changes(state, &task).await;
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
        other => ToolOutput::err(format!("Unknown orchestrator tool '{other}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PatchSettingsReq;
    use uuid::Uuid;

    fn temp_db() -> (Database, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-mcp-orch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        db.with_conn(store::init_orchestrator_tables).unwrap();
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
    fn resolve_requested_model_handles_run_class_build_team_unwrapping_and_tier_persistence() {
        let (db, dir) = temp_db();

        let run_req = resolve_requested_model(&db, &json!({ "task_class": "run" }), "main").unwrap();
        assert_eq!(run_req.task_class.as_deref(), Some("run"));
        assert_eq!(run_req.model_tier.as_deref(), Some("main"));

        let explicit_with_class = resolve_requested_model(
            &db,
            &json!({ "task_class": "build", "model": "sonnet-high" }),
            "main",
        )
        .unwrap();
        assert_eq!(explicit_with_class.model, "sonnet-high");
        assert_eq!(
            explicit_with_class.model_tier.as_deref(),
            Some("orchestrator_neon")
        );

        let explicit_only =
            resolve_requested_model(&db, &json!({ "model": "opus-high" }), "main").unwrap();
        assert_eq!(explicit_only.model, "opus-high");
        assert_eq!(explicit_only.model_tier.as_deref(), Some("main"));

        db.patch_settings(PatchSettingsReq {
            orchestration_main_agent: Some("claude".to_string()),
            orchestration_main_model: Some("opus-orchestrator-high".to_string()),
            ..Default::default()
        })
        .unwrap();
        let spec_req =
            resolve_requested_model(&db, &json!({ "task_class": "spec" }), "main").unwrap();
        assert_eq!(spec_req.model, "opus-high");
        assert_eq!(spec_req.agent_id, "claude");
        assert_eq!(spec_req.model_tier.as_deref(), Some("main"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chat_model_tier_is_accepted_and_resolves_to_the_saved_chat_choice() {
        let (db, dir) = temp_db();

        let default = resolve_requested_model(
            &db,
            &json!({ "task_class": "ops", "model_tier": "chat" }),
            "main",
        )
        .unwrap();
        assert_eq!(default.agent_id, "agy");
        assert_eq!(default.model, "gemini-4-helium-high");
        assert_eq!(default.model_tier.as_deref(), Some("chat"));

        db.patch_settings(PatchSettingsReq {
            orchestration_chat_agent: Some("claude".to_string()),
            orchestration_chat_model: Some("sonnet-high".to_string()),
            ..Default::default()
        })
        .unwrap();
        let saved =
            resolve_requested_model(&db, &json!({ "model_tier": "chat" }), "main").unwrap();
        assert_eq!(saved.agent_id, "claude");
        assert_eq!(saved.model, "sonnet-high");

        let tools = orchestrator_tools();
        let spawn = tools.iter().find(|t| t.name == "task_spawn").unwrap();
        let subthreads = subthread_items_schema();
        for tiers in [
            &spawn.input_schema["properties"]["model_tier"]["enum"],
            &subthreads["items"]["properties"]["model_tier"]["enum"],
        ] {
            assert!(tiers
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some("chat")));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn task_spawn_schema_reflects_worktree_by_default_and_run_task_class() {
        let tools = orchestrator_tools();
        let spawn = tools.iter().find(|t| t.name == "task_spawn").unwrap();
        let branch_desc = spawn.input_schema["properties"]["branch"]["description"]
            .as_str()
            .unwrap();
        assert!(!branch_desc.contains("requires use_worktree=true"));
        let classes = spawn.input_schema["properties"]["task_class"]["enum"]
            .as_array()
            .unwrap();
        assert!(classes.iter().any(|v| v.as_str() == Some("run")));
        assert!(classes.iter().any(|v| v.as_str() == Some("3d")));
        let tiers = spawn.input_schema["properties"]["model_tier"]["enum"]
            .as_array()
            .unwrap();
        assert!(tiers.iter().any(|v| v.as_str() == Some("modeling_3d")));
    }

    fn temp_state() -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("roger-mcp-models-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::open(&dir).unwrap();
        db.with_conn(store::init_orchestrator_tables).unwrap();
        let agents = crate::runtime::agent_registry::AgentRegistry::open(&dir).unwrap();
        let state = AppState::new_with_data_dir(db, agents, dir.clone(), 0);
        (state, dir)
    }

    fn parse_ok_json(out: ToolOutput) -> Value {
        match out {
            ToolOutput::Json(v) => v,
            ToolOutput::Error(msg) => panic!("unexpected tool error: {msg}"),
        }
    }

    #[test]
    fn modeling_3d_task_class_and_tier_aliases_resolve_correctly() {
        let (db, dir) = temp_db();

        for args in [
            json!({ "task_class": "3d" }),
            json!({ "model_tier": "modeling_3d" }),
            json!({ "model_tier": "3d" }),
            json!({ "model_tier": "3d_modeling" }),
        ] {
            let resolved = resolve_requested_model(&db, &args, "main").unwrap();
            assert_eq!(resolved.agent_id, "claude");
            assert_eq!(resolved.model, "opus-medium");
            assert_eq!(resolved.model_tier.as_deref(), Some("modeling_3d"));
        }

        let _ = std::fs::remove_dir_all(&dir);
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
        assert_eq!(initial["configured"]["modeling_3d"]["agent"], "claude");
        assert_eq!(initial["configured"]["modeling_3d"]["model"], "opus-medium");
        assert_eq!(initial["presets"].as_array().unwrap().len(), 3);
        assert!(initial["active_preset_id"].is_null());

        let applied = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_update",
                json!({ "preset": "Claude" }),
            )
            .await,
        );
        assert_eq!(applied["preset_applied"], "builtin:claude");
        assert_eq!(applied["active_preset_id"], "builtin:claude");
        assert_eq!(applied["configured"]["main"]["model"], "opus-medium");
        assert_eq!(applied["configured"]["modeling_3d"]["model"], "opus-medium");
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
                    "tiers": {
                        "3d": "gemini-4-neon-high",
                        "sub": { "agent": "claude", "model": "haiku-low" }
                    },
                    "fallback_on_claude_limit": {
                        "modeling_3d": { "agent": "agy", "model": "gemini-4-neon-high" }
                    }
                }),
            )
            .await,
        );
        assert_eq!(patched["configured"]["modeling_3d"]["agent"], "agy");
        assert_eq!(
            patched["configured"]["modeling_3d"]["model"],
            "gemini-4-neon-high"
        );
        assert_eq!(patched["configured"]["sub"]["model"], "haiku-low");
        let changed_tiers: HashSet<&str> = patched["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["tier"].as_str().unwrap())
            .collect();
        assert_eq!(changed_tiers, HashSet::from(["modeling_3d", "sub"]));
        assert_eq!(
            state
                .db
                .get_settings()
                .unwrap()
                .fallback_on_claude_limit
                .modeling_3d,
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
                json!({ "fallback_on_claude_limit": { "modeling_3d": null } }),
            )
            .await,
        );
        assert_eq!(cleared_fb["configured"]["modeling_3d"]["agent"], "agy");
        assert!(state
            .db
            .get_settings()
            .unwrap()
            .fallback_on_claude_limit
            .modeling_3d
            .is_none());

        state
            .db
            .patch_settings(PatchSettingsReq {
                model_presets: Some(vec![ModelPreset {
                    id: "legacy_1".to_string(),
                    name: "Legacy".to_string(),
                    dispatcher: TierModelChoice {
                        agent: "claude".to_string(),
                        model: "sonnet-low".to_string(),
                    },
                    main: TierModelChoice {
                        agent: "claude".to_string(),
                        model: "opus-high".to_string(),
                    },
                    build: TierModelChoice {
                        agent: "claude".to_string(),
                        model: "opus-orchestrator-high".to_string(),
                    },
                    sub: TierModelChoice {
                        agent: "claude".to_string(),
                        model: "sonnet-medium".to_string(),
                    },
                    chat: None,
                    modeling_3d: None,
                }]),
                ..Default::default()
            })
            .unwrap();
        let legacy_applied = parse_ok_json(
            execute_tool(
                &state,
                &auth,
                role,
                "models_update",
                json!({ "preset": "legacy_1" }),
            )
            .await,
        );
        assert_eq!(legacy_applied["configured"]["main"]["model"], "opus-high");
        assert_eq!(legacy_applied["configured"]["modeling_3d"]["agent"], "agy");
        assert_eq!(
            legacy_applied["configured"]["modeling_3d"]["model"],
            "gemini-4-neon-high"
        );

        let bad_tier = execute_tool(
            &state,
            &auth,
            role,
            "models_update",
            json!({ "tiers": { "nope": "opus-high" } }),
        )
        .await;
        assert!(matches!(bad_tier, ToolOutput::Error(_)));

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
                    "tiers": { "3d": { "agent": "claude", "model": "opus-medium" } }
                }),
            )
            .await,
        );
        let created_id = created["preset"]["id"].as_str().unwrap().to_string();
        assert!(created_id.starts_with("preset_"));
        assert_eq!(created["preset"]["modeling_3d"]["model"], "opus-medium");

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
                    "tiers": { "main": "sonnet-high" }
                }),
            )
            .await,
        );
        assert_eq!(updated["preset"]["name"], "My Studio 2");
        assert_eq!(updated["preset"]["main"]["model"], "sonnet-high");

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
