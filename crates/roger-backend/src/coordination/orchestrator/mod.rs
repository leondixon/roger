pub mod activity_summary;
pub mod artifact_side_chat;
pub(crate) mod artifacts;
pub mod autonomy;
pub mod blockers;
pub mod build_teams;
pub mod bus;
pub mod checkout_queue;
pub mod decision_chat;
pub(crate) mod decisions;
pub mod define;
pub mod domain_context;
pub mod fallback;
pub mod handoff;
pub mod home;
pub mod linear_blockers;
pub mod loop_runner;
pub mod media_snapshot;
mod merge_gate;
pub(crate) mod merging;
pub mod node_routing;
pub mod nodes;
pub mod origin_sync;
mod outcome_text;
pub mod pair_card;
pub mod repo_card;
pub mod plan_change_summary;
pub mod plan_explainer;
pub mod plan_replies;
pub mod plan_side_chat;
pub mod presets;
mod remote_exec;
pub mod restart_resume;
pub mod review_jobs;
pub mod routes;
pub mod runner;
pub mod settle;
mod side_chat_common;
pub mod sleep;
pub mod slack_threads;
pub mod spawn;
pub mod standalone_chat;
pub mod status_refs;
pub mod stills;
pub mod store;
pub mod subthreads;
pub(crate) mod task_lifecycle;
pub mod terminal_card;
pub(crate) mod terminal_handover;
pub mod terminal_link;
pub mod test_runner;
pub mod thread_catch_up;
pub mod thread_proposals;
pub mod ticket_graph;
pub mod ticket_manager;
pub mod turbo;
pub mod types;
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
pub(crate) use merging::reconcile_interrupted_merges;
pub use routes::orchestrator_router;
pub(crate) use task_lifecycle::reconcile_interrupted_tasks;
#[cfg(test)]
pub(crate) use task_lifecycle::reconcile_stale_runtime_tasks;
pub use store::{reset_interrupted_plan_replies, reset_interrupted_plan_side_chats};
pub use types::OrchEvent;

#[cfg(test)]
mod autonomy_tests;
#[cfg(test)]
mod blocker_tests;
#[cfg(test)]
mod fallback_tests;
#[cfg(test)]
mod handoff_tests;
#[cfg(test)]
mod lifecycle_tests;
#[cfg(test)]
mod merge_gate_tests;
#[cfg(test)]
mod pair_card_tests;
#[cfg(test)]
mod repo_card_tests;
#[cfg(test)]
mod queued_messages_tests;
#[cfg(test)]
mod status_refs_tests;
#[cfg(test)]
mod subthreads_tests;
#[cfg(test)]
mod turbo_tests;
#[cfg(test)]
mod wakeups_tests;

#[cfg(test)]
mod tests;
