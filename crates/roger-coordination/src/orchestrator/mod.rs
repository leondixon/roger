#[cfg(feature = "desktop")]
pub mod artifact_side_chat;
pub(crate) mod artifacts;
pub mod autonomy;
pub mod base_health;
pub mod base_sync;
pub mod blockers;
pub mod build_teams;
pub mod bus;
pub mod checkout_queue;
pub mod clank;
pub mod decision_chat;
pub mod decisions;
pub mod define;
pub mod domain_context;
pub mod fallback;
pub mod handoff;
pub mod home;
pub mod linear_blockers;
pub mod loop_runner;
pub mod machine_runs;
pub mod media_snapshot;
pub mod model_changes;
mod merge_gate;
pub(crate) mod merge_queue;
pub(crate) mod merging;
pub mod node_routing;
pub mod nodes;
pub mod origin_sync;
mod outcome_text;
#[cfg(feature = "desktop")]
pub mod pair_card;
#[cfg(feature = "desktop")]
pub mod repo_card;
pub mod plan_change_summary;
#[cfg(feature = "desktop")]
pub mod plan_explainer;
pub mod plan_replies;
#[cfg(feature = "desktop")]
pub mod plan_side_chat;
pub mod presets;
mod remote_exec;
pub mod restart_resume;
pub mod review_jobs;
pub mod routes;
pub mod runner;
pub mod settle;
#[cfg_attr(not(feature = "desktop"), expect(dead_code, reason = "helpers for the desktop-only chat modules"))]
mod side_chat_common;
pub mod sleep;
pub mod slack_threads;
pub mod spawn;
#[cfg(feature = "desktop")]
pub mod standalone_chat;
pub mod status_refs;
pub mod steps;
pub mod stills;
pub mod store;
pub mod subthreads;
pub mod task_lifecycle;
#[cfg(feature = "desktop")]
pub mod terminal_card;
#[cfg(feature = "desktop")]
pub(crate) mod terminal_handover;
#[cfg(feature = "desktop")]
pub mod terminal_link;
#[cfg(feature = "desktop")]
pub mod terminal_routes;
pub mod test_runner;
pub mod thread_catch_up;
pub mod thread_proposals;
pub mod ticket_graph;
pub mod ticket_manager;
#[cfg(feature = "desktop")]
mod tool_install;
pub mod turbo;
pub mod types;
pub mod update_hold;
pub mod vault_cards;
pub mod waits;
pub mod wakeups;
pub mod work_types;
pub(crate) mod workspace_files;
pub mod worktree_gc;

pub use bus::{
    build_attached_threads_context_block, build_orchestrator_context_block, spawn_dispatcher,
    OrchestratorCoordinator,
};
pub use merging::reconcile_interrupted_merges;
pub use crate::runtime::oneshot::run_fast_summarizer;
pub use routes::orchestrator_router;
pub use side_chat_common::{cut_off, CUT_OFF_NOTE};
pub use task_lifecycle::reconcile_interrupted_tasks;
pub use task_lifecycle::reconcile_stale_runtime_tasks;
pub use store::reset_interrupted_plan_replies;
#[cfg(feature = "desktop")]
pub use store::reset_interrupted_plan_side_chats;
#[cfg(feature = "desktop")]
pub use tool_install::router as tool_install_router;
pub use types::OrchEvent;
pub use update_hold::{UpdateHold, HUB_UPDATE_WAIT_REASON};

#[cfg(test)]
mod fallback_fixture;
#[cfg(test)]
mod fallback_tests;
#[cfg(test)]
mod lifecycle_fixture;
#[cfg(test)]
mod merge_gate_tests;
#[cfg(test)]
#[cfg(feature = "desktop")]
mod pair_card_tests;
#[cfg(test)]
#[cfg(feature = "desktop")]
mod tool_install_tests;

#[cfg(test)]
mod tests;
