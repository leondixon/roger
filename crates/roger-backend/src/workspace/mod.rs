//! Local workspace inspection, review, files, terminals, repo indexing, and skills domain:
//! - `git_diff`: git status, branches, worktrees, and scoped diffs
//! - `change_guide`: AI-assisted change review guides
//! - `markdown_files`: workspace file discovery and safe file reads
//! - `repo_index`: repository domain boundaries, architecture summaries, and ownership cadence
//! - `terminal`: interactive PTY terminal sessions
//! - `skills`: slash commands and built-in skills

pub(crate) mod gh;
pub(crate) mod locate;
pub mod markdown_files;
pub(crate) mod project_edits;
pub mod review_ranking;
pub mod terminal;

pub use roger_workspace::{
    affected_tests, attachments, cargo_seed, change_guide, file_range, git_diff, repo_index,
    review_hunks, run_targets,
};
