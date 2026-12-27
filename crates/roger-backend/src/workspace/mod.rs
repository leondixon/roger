//! Local workspace inspection, review, files, terminals, repo indexing, and skills domain:
//! - `git_diff`: git status, branches, worktrees, and scoped diffs
//! - `change_guide`: AI-assisted change review guides
//! - `markdown_files`: workspace file discovery and safe file reads
//! - `repo_index`: repository domain boundaries, architecture summaries, and ownership cadence
//! - `terminal`: interactive PTY terminal sessions
//! - `skills`: slash commands and built-in skills

pub(crate) mod attachments;
pub mod cargo_seed;
pub mod change_guide;
pub(crate) mod file_range;
pub mod git_diff;
pub(crate) mod locate;
pub mod markdown_files;
pub mod repo_index;
pub mod review_hunks;
pub mod review_ranking;
pub mod run_targets;
pub mod skills;
pub mod terminal;
