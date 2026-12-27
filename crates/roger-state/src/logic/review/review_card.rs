use super::text::is_blank;
use roger_protocol::{AfterResolve, GitDiffResponse, OrchArtifact, OrchTask, OrchTaskStatus};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DiffSizeStats {
    pub files: usize,
    pub additions: usize,
    pub deletions: usize,
    pub truncated: bool,
}

impl DiffSizeStats {
    pub fn from_diff(diff: &GitDiffResponse) -> Option<Self> {
        (diff.available && !diff.files.is_empty()).then(|| Self {
            files: diff.files.len(),
            additions: diff.files.iter().map(|f| f.additions).sum(),
            deletions: diff.files.iter().map(|f| f.deletions).sum(),
            truncated: diff.truncated,
        })
    }

    pub fn total_lines(&self) -> usize {
        self.additions + self.deletions
    }
}

pub const GUIDE_MIN_FILES: usize = 5;
pub const GUIDE_MIN_LINES: usize = 200;
pub const GUIDE_COMBINED_MIN_FILES: usize = 3;
pub const GUIDE_COMBINED_MIN_LINES: usize = 120;

pub fn should_recommend_review_guide(stats: Option<DiffSizeStats>) -> bool {
    stats.is_some_and(|stats| {
        let lines = stats.total_lines();
        stats.files > 0
            && (stats.truncated
                || stats.files >= GUIDE_MIN_FILES
                || lines >= GUIDE_MIN_LINES
                || (stats.files >= GUIDE_COMBINED_MIN_FILES && lines >= GUIDE_COMBINED_MIN_LINES))
    })
}

pub fn review_guide_tooltip(stats: Option<DiffSizeStats>) -> Option<String> {
    let stats = stats.filter(|stats| should_recommend_review_guide(Some(*stats)))?;
    let files = match stats.files {
        1 => "1 file".to_string(),
        n => format!("{n} files"),
    };
    Some(match stats.total_lines() {
        0 => format!("Recommended for larger changes ({files})"),
        lines => format!("Recommended for larger changes ({files}, {lines} lines)"),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DiffProbe<'a> {
    Idle,
    Loading,
    Loaded(&'a GitDiffResponse),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewCardDiffState {
    NotApplicable,
    Checking,
    NoChanges,
    HasChanges,
    Unavailable,
}

impl ReviewCardDiffState {
    /// why: a failed git diff must not count as no changes; it has to succeed with nothing in it.
    pub fn classify(probe: Option<DiffProbe>) -> Self {
        match probe {
            None => Self::NotApplicable,
            Some(DiffProbe::Idle | DiffProbe::Loading) => Self::Checking,
            Some(DiffProbe::Failed) => Self::Unavailable,
            Some(DiffProbe::Loaded(diff)) if !diff.available => Self::Unavailable,
            Some(DiffProbe::Loaded(diff)) if diff.files.is_empty() && diff.commits_ahead == 0 => {
                Self::NoChanges
            }
            Some(DiffProbe::Loaded(_)) => Self::HasChanges,
        }
    }
}

/// why: the pills show while the change check runs, so neither waits on it.
pub fn should_show_diff_pills(
    has_repo: bool,
    is_read_only_card: bool,
    diff_state: ReviewCardDiffState,
) -> bool {
    has_repo && !is_read_only_card && diff_state != ReviewCardDiffState::NoChanges
}

pub fn has_pending_merge_push_error(task: &OrchTask) -> bool {
    !is_blank(task.merge_push_error.as_deref()) && is_blank(task.acknowledged_at.as_deref())
}

pub fn has_mergeable_branch(task: &OrchTask) -> bool {
    let Some(branch) = task
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|branch| !branch.is_empty())
    else {
        return false;
    };
    if is_blank(task.worktree_path.as_deref()) && is_blank(task.project_id.as_deref()) {
        return false;
    }
    match task
        .base_branch
        .as_deref()
        .map(str::trim)
        .filter(|base| !base.is_empty())
    {
        Some(base) => branch != base,
        None => !matches!(branch, "main" | "master"),
    }
}

pub(super) fn is_read_only_audit_task<'a>(
    task: &OrchTask,
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
) -> bool {
    !task.changed_code
        && is_blank(task.worktree_path.as_deref())
        && !has_mergeable_branch(task)
        && (!task.suggested_actions.is_empty()
            || artifacts
                .into_iter()
                .any(|a| matches!(a.kind.as_str(), "doc" | "spec" | "mermaid")))
}

pub fn is_read_only_review_card<'a>(
    task: &OrchTask,
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
    project_uses_worktrees: bool,
) -> bool {
    if task.changed_code
        || has_pending_merge_push_error(task)
        || !is_blank(task.worktree_path.as_deref())
        || has_mergeable_branch(task)
    {
        return false;
    }
    is_read_only_audit_task(task, artifacts)
        || task.project_id.as_deref().is_none_or(str::is_empty)
        || project_uses_worktrees
}

/// why: the primary checkout may hold someone else's edits, so it must not stand in for a worktree.
pub fn has_untracked_code_changes(task: &OrchTask, project_uses_worktrees: bool) -> bool {
    task.changed_code
        && project_uses_worktrees
        && task.merged_at.as_deref().is_none_or(str::is_empty)
        && is_blank(task.merge_push_error.as_deref())
        && is_blank(task.worktree_path.as_deref())
        && !has_mergeable_branch(task)
}

/// why: server state keeps the card closed even before local acknowledgements load.
pub fn is_task_closed_or_merging(task: &OrchTask) -> bool {
    let resolving_merge = task
        .conflict_resolution
        .as_ref()
        .is_some_and(|resolution| resolution.mode == AfterResolve::Merge);
    if task.merge_queued
        || task.merge_in_progress
        || resolving_merge
        || !is_blank(task.acknowledged_at.as_deref())
    {
        return true;
    }
    is_blank(task.merge_push_error.as_deref()) && !is_blank(task.merged_at.as_deref())
}

/// why: once the worker hands over, its changes can be reviewed even while checks still run.
pub fn is_reviewable_status(status: OrchTaskStatus) -> bool {
    matches!(
        status,
        OrchTaskStatus::Testing | OrchTaskStatus::ReadyToShip | OrchTaskStatus::Completed
    )
}

pub fn should_show_in_review_deck(
    task: &OrchTask,
    acknowledged_ids: &HashSet<String>,
    blocked_ids: &HashSet<String>,
) -> bool {
    is_reviewable_status(task.status)
        && !is_task_closed_or_merging(task)
        && !acknowledged_ids.contains(&task.id)
        && !blocked_ids.contains(&task.id)
}
