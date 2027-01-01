use super::text::non_empty;
use super::threads_hud::testing_before_merge;
use super::toast::{ToastNotice, ToastVariant};
use roger_protocol::{
    AfterResolve, MergeBlockerCode, MergeBlockerFile, MergeBlockerInfo, MergeCheck, MergeCheckState, MergeStrategy, OrchTask,
    OrchTaskMergeResponse, OrchTaskMergeResult,
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MergeBlockerTone {
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeBlockerView<'a> {
    pub tone: MergeBlockerTone,
    pub title: String,
    pub detail: String,
    pub hint: Option<String>,
    pub files: &'a [MergeBlockerFile],
    pub total_files: usize,
    pub can_stash_and_merge: bool,
    pub can_commit_wip_and_merge: bool,
    pub can_resolve_conflicts: bool,
    pub can_retry: bool,
    pub can_dismiss: bool,
    pub can_approve_missing_worktree: bool,
    pub can_fix_checks: bool,
    pub can_merge_anyway: bool,
}

pub fn extract_merge_blocker(error_body: &Value) -> Option<MergeBlockerInfo> {
    let blocker = error_body.get("blocker")?;
    if !blocker.get("code")?.is_string() || !blocker.get("summary")?.is_string() {
        return None;
    }
    MergeBlockerInfo::deserialize(blocker).ok()
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub fn describe_merge_blocker<'a>(
    blocker: &'a MergeBlockerInfo,
    fallback_base_branch: &str,
) -> MergeBlockerView<'a> {
    let base = non_empty(blocker.base_branch.as_deref()).unwrap_or(fallback_base_branch);
    let primary = non_empty(blocker.primary_branch.as_deref());
    let total_files = blocker.total_files.max(blocker.files.len());
    let view = MergeBlockerView {
        tone: MergeBlockerTone::Warning,
        title: "Merge paused".into(),
        detail: blocker.summary.clone(),
        hint: None,
        files: &blocker.files,
        total_files,
        can_stash_and_merge: false,
        can_commit_wip_and_merge: false,
        can_resolve_conflicts: false,
        can_retry: true,
        can_dismiss: true,
        can_approve_missing_worktree: false,
        can_fix_checks: false,
        can_merge_anyway: false,
    };

    match blocker.code {
        MergeBlockerCode::DirtyPrimary => {
            let suggests = |strategy| blocker.suggested_strategies.contains(&strategy);
            let branch = primary.map_or("detached HEAD".into(), |name| format!("'{name}'"));
            let changes = if total_files > 0 {
                counted(total_files, "uncommitted change", "uncommitted changes")
            } else {
                "uncommitted changes".into()
            };
            MergeBlockerView {
                title: format!("Uncommitted changes on {}", primary.unwrap_or("primary checkout")),
                detail: format!("Primary checkout on {branch} has {changes}. Choose how to handle them before merging into '{base}':"),
                hint: Some("Your local edits are never discarded — if restoring a stash hits a conflict, the stash stays intact in git.".into()),
                can_stash_and_merge: suggests(MergeStrategy::StashAndMerge),
                can_commit_wip_and_merge: suggests(MergeStrategy::CommitWipAndMerge),
                ..view
            }
        }
        MergeBlockerCode::MergeConflict | MergeBlockerCode::ResolutionIncomplete => {
            let incomplete = blocker.code == MergeBlockerCode::ResolutionIncomplete;
            let can_resolve = incomplete || total_files > 0;
            let title = if incomplete {
                "Conflicts not fully resolved".into()
            } else if can_resolve {
                format!("Conflicts with {base} in {}", counted(total_files, "file", "files"))
            } else {
                format!("Merge into {base} failed")
            };
            MergeBlockerView {
                tone: MergeBlockerTone::Danger,
                title,
                detail: if incomplete || !can_resolve {
                    blocker.summary.clone()
                } else {
                    "Nothing was merged.".into()
                },
                hint: can_resolve.then(|| "Resolve & merge has the agent fix the conflicts and run the checks. The card only comes back if checks fail or it is unsure.".into()),
                can_resolve_conflicts: can_resolve,
                can_retry: !can_resolve,
                can_dismiss: !can_resolve,
                ..view
            }
        }
        MergeBlockerCode::RepoInProgress => MergeBlockerView {
            title: format!(
                "Git {} in progress",
                non_empty(blocker.in_progress_op.as_deref()).unwrap_or("operation")
            ),
            hint: Some("Finish or abort the active git operation in your primary checkout, then click Retry.".into()),
            ..view
        },
        MergeBlockerCode::CheckoutFailed => MergeBlockerView {
            title: format!("Could not switch primary checkout to {base}"),
            ..view
        },
        MergeBlockerCode::WorktreeMissing => MergeBlockerView {
            tone: MergeBlockerTone::Danger,
            title: "Worktree directory is missing".into(),
            hint: Some("You can dismiss this card if the changes were already merged manually, or close the thread.".into()),
            can_retry: false,
            can_approve_missing_worktree: true,
            ..view
        },
        MergeBlockerCode::TaskRunning => MergeBlockerView {
            title: "Thread is still running".into(),
            ..view
        },
        MergeBlockerCode::RemoteDiverged => MergeBlockerView {
            title: format!("Local {base} diverged from origin/{base}"),
            hint: Some(format!("Reconcile local '{base}' with 'origin/{base}' (for example, git pull --rebase origin {base}), then click Retry. Roger never force-pushes.")),
            ..view
        },
        MergeBlockerCode::ChecksFailed => MergeBlockerView {
            tone: MergeBlockerTone::Danger,
            title: blocker
                .checks
                .as_ref()
                .map_or("Tests failed".into(), failed_checks_title),
            detail: "Nothing was merged.".into(),
            hint: Some("Fix & merge has the agent fix the tests, then runs them again and merges if they pass.".into()),
            can_fix_checks: true,
            can_merge_anyway: true,
            ..view
        },
        MergeBlockerCode::ChecksUnavailable => MergeBlockerView {
            title: "Tests could not run".into(),
            detail: blocker
                .checks
                .as_ref()
                .and_then(|check| non_empty(check.reason.as_deref()))
                .unwrap_or(&blocker.summary)
                .to_owned(),
            can_merge_anyway: true,
            ..view
        },
        MergeBlockerCode::BaseBranchBroken => MergeBlockerView {
            tone: MergeBlockerTone::Warning,
            title: format!("{base} has pre-existing test failures"),
            detail: blocker.summary.clone(),
            hint: Some(format!(
                "Held until the {base}-fix thread lands. This branch will re-queue automatically once {base} passes."
            )),
            can_fix_checks: false,
            can_merge_anyway: true,
            ..view
        },
        MergeBlockerCode::Unknown => view,
    }
}

fn failed_checks_title(check: &MergeCheck) -> String {
    let suites: BTreeSet<&str> = check
        .failed_tests
        .iter()
        .filter_map(|name| name.split_whitespace().next())
        .collect();
    let total = check.failed_total.max(check.failed_tests.len());
    match suites.first() {
        None => "Tests failed".into(),
        Some(suite) if suites.len() == 1 => format!("Tests failed: {total} in {suite}"),
        Some(_) => format!("Tests failed: {total} in {} crates", suites.len()),
    }
}

const WARNING_TOAST_MS: u64 = 10_000;
const BLOCKED_TOAST_MS: u64 = 8_000;

pub fn format_merge_success_toast(
    task_title: &str,
    res: &OrchTaskMergeResponse,
    fallback_base_branch: &str,
) -> ToastNotice {
    let success = |message: String| ToastNotice::new(ToastVariant::Success, message);
    if res.merging {
        return success(format!(
            "Merging “{task_title}” into {fallback_base_branch}…"
        ));
    }
    if res.queued && testing_before_merge(&res.task).is_some() {
        return success(format!(
            "Testing “{task_title}” before merging into {fallback_base_branch}"
        ));
    }
    if res.task.merge_queued && res.task.status.is_live() && fixing_checks(&res.task) {
        return success(format!(
            "Fixing tests in “{task_title}”, then merging into {fallback_base_branch}"
        ));
    }
    if res.queued {
        return success(format!(
            "Merge queued for “{task_title}” — will merge into {fallback_base_branch} when ready"
        ));
    }
    if res.rebased_in_thread {
        let merges_after = res
            .task
            .conflict_resolution
            .as_ref()
            .is_some_and(|resolution| resolution.mode == AfterResolve::Merge);
        return success(if merges_after {
            format!(
                "Resolving conflicts in “{task_title}”, then merging into {fallback_base_branch}"
            )
        } else {
            format!("Resolving conflicts in “{task_title}” for your review")
        });
    }
    let Some(merge) = &res.merge else {
        return success(format!("Merged “{task_title}”"));
    };
    let problem = [&merge.push_error, &merge.warning]
        .into_iter()
        .find_map(|text| set(text));
    match problem {
        Some(problem) => ToastNotice::new(ToastVariant::Error, problem).lasting(WARNING_TOAST_MS),
        None => success(describe_merge(task_title, merge)),
    }
}

fn fixing_checks(task: &OrchTask) -> bool {
    task.merge_check
        .as_ref()
        .is_some_and(|check| check.state == MergeCheckState::Failed && check.fix_attempts > 0)
}

fn set(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|text| !text.is_empty())
}

fn describe_merge(task_title: &str, merge: &OrchTaskMergeResult) -> String {
    let base = &merge.base_branch;
    let remote = set(&merge.remote_name).unwrap_or("origin");
    if merge.strategy_used.as_deref() == Some("retry_push") && merge.pushed_to_origin {
        return format!("Pushed {base} to {remote}/{base} for “{task_title}”");
    }
    let restored = if merge.stashed_primary && merge.stash_restored {
        " & restored stashed changes"
    } else {
        ""
    };
    if merge.noop {
        let cleaned = if merge.cleaned_worktree {
            "cleaned up worktree"
        } else {
            "closed"
        };
        let of = if merge.cleaned_worktree { "for " } else { "" };
        return format!("No changes to merge — {cleaned} {of}“{task_title}”{restored}");
    }
    let sha = set(&merge.merge_commit)
        .map(|sha| format!(" ({sha})"))
        .unwrap_or_default();
    let pushed = if merge.pushed_to_origin {
        format!(" & pushed to {remote}/{base}")
    } else {
        String::new()
    };
    match set(&merge.wip_commit).filter(|_| restored.is_empty()) {
        Some(wip) => {
            format!("Saved WIP ({wip}) & merged “{task_title}” into {base}{sha}{pushed}")
        }
        None => format!("Merged “{task_title}” into {base}{sha}{pushed}{restored}"),
    }
}

pub fn format_merge_blocked_toast(
    task_title: &str,
    error: &str,
    blocker: Option<&MergeBlockerInfo>,
    fallback_base_branch: &str,
) -> ToastNotice {
    let detail = match blocker {
        Some(blocker) => describe_merge_blocker(blocker, fallback_base_branch).title,
        None => non_empty(Some(error))
            .unwrap_or("Merge could not complete automatically")
            .to_owned(),
    };
    ToastNotice::new(
        ToastVariant::Error,
        format!("Couldn’t merge “{task_title}”: {detail}"),
    )
    .lasting(BLOCKED_TOAST_MS)
}

const MERGE_TOAST_WINDOW_MS: i64 = 10_000;

/// why: a finished merge is reported by both the HTTP response and the WebSocket, and either may
/// be the only one to arrive, so whichever comes first shows the toast.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MergeToastWindow {
    shown_at: BTreeMap<String, i64>,
}

impl MergeToastWindow {
    pub fn claim(&mut self, task_id: &str, now_ms: i64) -> bool {
        self.shown_at
            .retain(|_, shown_at| now_ms - *shown_at < MERGE_TOAST_WINDOW_MS);
        if self.shown_at.contains_key(task_id) {
            return false;
        }
        self.shown_at.insert(task_id.to_owned(), now_ms);
        true
    }
}
