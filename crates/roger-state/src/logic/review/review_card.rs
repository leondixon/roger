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
    /// File and line counts, or `None` when the diff is unavailable or empty.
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

/// True when a diff is large enough that the Review guide beats skimming raw hunks.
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
    /// A card has no changes only when git diff succeeded with no files and no commits ahead.
    /// `probe` is `None` for cards that have nothing to diff.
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

/// Diff and Review guide pills show while the change check runs, so neither waits on it.
pub fn should_show_diff_pills(
    has_repo: bool,
    is_read_only_card: bool,
    diff_state: ReviewCardDiffState,
) -> bool {
    has_repo && !is_read_only_card && diff_state != ReviewCardDiffState::NoChanges
}

/// The task merged locally but pushing failed, and the user has not dismissed the warning.
pub fn has_pending_merge_push_error(task: &OrchTask) -> bool {
    !is_blank(task.merge_push_error.as_deref()) && is_blank(task.acknowledged_at.as_deref())
}

pub(super) fn is_read_only_audit_task<'a>(
    task: &OrchTask,
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
) -> bool {
    !task.changed_code
        && is_blank(task.worktree_path.as_deref())
        && (!task.suggested_actions.is_empty()
            || artifacts
                .into_iter()
                .any(|a| matches!(a.kind.as_str(), "doc" | "spec" | "mermaid")))
}

/// True for a finished audit, research or analysis thread: no code changes and no worktree, so the
/// card offers follow-up threads instead of merge controls.
pub fn is_read_only_review_card<'a>(
    task: &OrchTask,
    artifacts: impl IntoIterator<Item = &'a OrchArtifact>,
    project_uses_worktrees: bool,
) -> bool {
    if task.changed_code
        || has_pending_merge_push_error(task)
        || !is_blank(task.worktree_path.as_deref())
    {
        return false;
    }
    is_read_only_audit_task(task, artifacts)
        || task.project_id.as_deref().is_none_or(str::is_empty)
        || project_uses_worktrees
}

/// The thread changed code but has no worktree recorded, so there is nothing to diff or merge. The
/// primary checkout may hold someone else's edits, so it must not stand in.
pub fn has_untracked_code_changes(task: &OrchTask, project_uses_worktrees: bool) -> bool {
    task.changed_code
        && project_uses_worktrees
        && task.merged_at.as_deref().is_none_or(str::is_empty)
        && is_blank(task.merge_push_error.as_deref())
        && is_blank(task.worktree_path.as_deref())
}

/// Server state says the thread is merged, accepted or merging, so its card stays closed even
/// before local acknowledgements load.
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

/// The worker has handed over: its changes can be reviewed, though checks may still be running.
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

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{ConflictResolution, GitDiffFile, OrchSuggestedAction};

    const AT: &str = "2026-12-21T14:00:00Z";

    fn stats(files: usize, additions: usize, deletions: usize) -> Option<DiffSizeStats> {
        Some(DiffSizeStats {
            files,
            additions,
            deletions,
            truncated: false,
        })
    }

    fn changed(path: &str, additions: usize, deletions: usize) -> GitDiffFile {
        GitDiffFile {
            path: path.into(),
            status: "M".into(),
            additions,
            deletions,
            truncated: false,
        }
    }

    fn task() -> OrchTask {
        OrchTask {
            id: "t".into(),
            status: OrchTaskStatus::Completed,
            ..OrchTask::default()
        }
    }

    fn in_project() -> OrchTask {
        OrchTask {
            project_id: Some("proj_1".into()),
            ..task()
        }
    }

    fn with_action(task: OrchTask) -> OrchTask {
        OrchTask {
            suggested_actions: vec![OrchSuggestedAction::default()],
            ..task
        }
    }

    fn doc() -> OrchArtifact {
        OrchArtifact {
            id: "art_1".into(),
            kind: "doc".into(),
            ..OrchArtifact::default()
        }
    }

    fn visible(task: &OrchTask) -> bool {
        should_show_in_review_deck(task, &HashSet::new(), &HashSet::new())
    }

    #[test]
    fn small_diffs_do_not_recommend_the_guide() {
        assert!(!should_recommend_review_guide(None));
        for small in [
            stats(0, 0, 0),
            stats(1, 25, 10),
            stats(2, 90, 40),
            stats(3, 60, 30),
            stats(4, 70, 49),
        ] {
            assert!(!should_recommend_review_guide(small), "{small:?}");
        }
    }

    #[test]
    fn many_files_recommend_the_guide() {
        assert!(should_recommend_review_guide(stats(5, 15, 10)));
        assert_eq!(
            review_guide_tooltip(stats(5, 15, 10)).as_deref(),
            Some("Recommended for larger changes (5 files, 25 lines)")
        );
        assert_eq!(review_guide_tooltip(stats(1, 1, 1)), None);
    }

    #[test]
    fn many_lines_recommend_the_guide() {
        assert!(should_recommend_review_guide(stats(1, 160, 40)));
        assert!(!should_recommend_review_guide(stats(2, 199, 0)));
        assert!(should_recommend_review_guide(stats(2, 200, 0)));
    }

    #[test]
    fn medium_multi_file_changes_recommend_the_guide() {
        assert!(should_recommend_review_guide(stats(3, 80, 40)));
        assert!(should_recommend_review_guide(stats(4, 100, 25)));
    }

    #[test]
    fn a_truncated_diff_always_recommends_the_guide() {
        let truncated = stats(2, 10, 5).map(|s| DiffSizeStats {
            truncated: true,
            ..s
        });
        assert!(should_recommend_review_guide(truncated));
    }

    #[test]
    fn diff_size_comes_from_an_available_diff() {
        assert_eq!(DiffSizeStats::from_diff(&GitDiffResponse::default()), None);
        let diff = GitDiffResponse {
            available: true,
            files: vec![
                changed("a.ts", 42, 8),
                changed("b.ts", 110, 0),
                changed("c.ts", 12, 4),
            ],
            ..GitDiffResponse::default()
        };
        assert_eq!(DiffSizeStats::from_diff(&diff), stats(3, 164, 12));
        assert!(should_recommend_review_guide(DiffSizeStats::from_diff(
            &diff
        )));
    }

    #[test]
    fn read_only_cards_are_separate_from_code_branch_cards() {
        let worktree = OrchTask {
            worktree_path: Some("/tmp/wt/fix".into()),
            ..with_action(in_project())
        };
        assert!(!is_read_only_review_card(&worktree, &[doc()], true));
        assert!(is_read_only_review_card(
            &with_action(in_project()),
            &[],
            false
        ));
        assert!(is_read_only_review_card(&in_project(), &[doc()], false));
        assert!(is_read_only_review_card(&in_project(), &[], true));
        assert!(is_read_only_review_card(&task(), &[], false));
        assert!(!is_read_only_review_card(&in_project(), &[], false));
    }

    #[test]
    fn a_thread_that_changed_code_is_never_read_only() {
        let read = with_action(in_project());
        let built = OrchTask {
            changed_code: true,
            ..read.clone()
        };
        assert!(!is_read_only_audit_task(&built, &[doc()]));
        assert!(!is_read_only_review_card(&built, &[doc()], true));
        assert!(is_read_only_review_card(&read, &[doc()], true));
    }

    #[test]
    fn code_changes_are_untracked_only_without_a_worktree_to_merge() {
        let built = OrchTask {
            changed_code: true,
            ..task()
        };
        assert!(has_untracked_code_changes(&built, true));
        assert!(!has_untracked_code_changes(&built, false));
        for tracked in [
            OrchTask {
                worktree_path: Some("/tmp/wt/fix".into()),
                ..built.clone()
            },
            OrchTask {
                merged_at: Some(AT.into()),
                ..built.clone()
            },
            task(),
        ] {
            assert!(!has_untracked_code_changes(&tracked, true));
        }
    }

    #[test]
    fn diff_state_follows_the_probe() {
        use ReviewCardDiffState::*;
        let clean = GitDiffResponse {
            available: true,
            ..GitDiffResponse::default()
        };
        let edited = GitDiffResponse {
            files: vec![changed("src/app.ts", 4, 1)],
            ..clean.clone()
        };
        let empty_commit = GitDiffResponse {
            commits_ahead: 1,
            ..clean.clone()
        };
        let missing = GitDiffResponse {
            available: false,
            ..clean.clone()
        };
        let classify = |probe| ReviewCardDiffState::classify(Some(probe));
        assert_eq!(ReviewCardDiffState::classify(None), NotApplicable);
        assert_eq!(classify(DiffProbe::Idle), Checking);
        assert_eq!(classify(DiffProbe::Loading), Checking);
        assert_eq!(classify(DiffProbe::Loaded(&clean)), NoChanges);
        assert_eq!(classify(DiffProbe::Loaded(&edited)), HasChanges);
        assert_eq!(classify(DiffProbe::Loaded(&empty_commit)), HasChanges);
        assert_eq!(classify(DiffProbe::Failed), Unavailable);
        assert_eq!(classify(DiffProbe::Loaded(&missing)), Unavailable);
    }

    #[test]
    fn diff_pills_do_not_wait_on_the_change_check() {
        use ReviewCardDiffState::*;
        assert!(should_show_diff_pills(true, false, Checking));
        assert!(!should_show_diff_pills(true, false, NoChanges));
        assert!(!should_show_diff_pills(true, true, HasChanges));
        assert!(!should_show_diff_pills(false, false, HasChanges));
        assert!(should_show_diff_pills(true, false, HasChanges));
        assert!(should_show_diff_pills(true, false, Unavailable));
    }

    #[test]
    fn server_state_keeps_finished_cards_closed() {
        let resolving = |mode| OrchTask {
            conflict_resolution: Some(ConflictResolution {
                mode,
                ..ConflictResolution::default()
            }),
            ..task()
        };
        assert!(!is_task_closed_or_merging(&task()));
        assert!(visible(&task()));
        assert!(!is_task_closed_or_merging(&resolving(AfterResolve::Review)));
        for closed in [
            OrchTask {
                merge_in_progress: true,
                ..task()
            },
            OrchTask {
                merge_queued: true,
                ..task()
            },
            OrchTask {
                merged_at: Some(AT.into()),
                ..task()
            },
            OrchTask {
                acknowledged_at: Some(AT.into()),
                ..task()
            },
            resolving(AfterResolve::Merge),
        ] {
            assert!(is_task_closed_or_merging(&closed));
            assert!(!visible(&closed));
        }
    }

    #[test]
    fn locally_acknowledged_or_blocked_cards_stay_hidden() {
        let ids = HashSet::from(["t".to_string()]);
        assert!(!should_show_in_review_deck(&task(), &ids, &HashSet::new()));
        assert!(!should_show_in_review_deck(&task(), &HashSet::new(), &ids));
    }

    #[test]
    fn cards_show_from_hand_over_until_shipping() {
        use OrchTaskStatus::*;
        for status in [Testing, ReadyToShip, Completed] {
            let open = OrchTask { status, ..task() };
            assert!(visible(&open), "{status:?}");
            assert!(!visible(&OrchTask {
                merge_queued: true,
                ..open
            }));
        }
        for status in [
            Queued,
            Running,
            Paused,
            NeedsDecision,
            NeedsApproval,
            Shipping,
            Failed,
            Cancelled,
        ] {
            assert!(!visible(&OrchTask { status, ..task() }), "{status:?}");
        }
    }

    #[test]
    fn push_failed_merges_stay_open_and_never_turn_read_only() {
        let failed = OrchTask {
            merged_at: Some(AT.into()),
            merge_push_error: Some("branch protected".into()),
            ..in_project()
        };
        let dismissed = OrchTask {
            acknowledged_at: Some(AT.into()),
            ..failed.clone()
        };
        assert!(has_pending_merge_push_error(&failed));
        assert!(!has_pending_merge_push_error(&dismissed));
        assert!(!has_pending_merge_push_error(&task()));
        assert!(!is_task_closed_or_merging(&failed));
        assert!(is_task_closed_or_merging(&dismissed));
        assert!(visible(&failed));
        assert!(!is_read_only_review_card(&failed, &[], true));
    }
}
