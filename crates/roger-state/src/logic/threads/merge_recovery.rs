use super::text::non_empty;
use super::toast::{ToastNotice, ToastVariant};
use roger_protocol::{
    AfterResolve, MergeBlockerCode, MergeBlockerFile, MergeBlockerInfo, MergeStrategy,
    OrchTaskMergeResponse, OrchTaskMergeResult,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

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
    /// Offers the ways to resolve conflicts instead of retrying or dismissing.
    pub can_resolve_conflicts: bool,
    pub can_retry: bool,
    pub can_dismiss: bool,
    pub can_approve_missing_worktree: bool,
}

/// The blocker in the body of a failed merge request, if it has one.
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
        MergeBlockerCode::Unknown => view,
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
        return format!("No changes to merge — cleaned up worktree for “{task_title}”{restored}");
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MergeToastWindow {
    shown_at: BTreeMap<String, i64>,
}

impl MergeToastWindow {
    /// Whether to show the toast for this merge now.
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

#[cfg(test)]
mod tests {
    use super::super::testing::{merge, task};
    use super::*;
    use serde_json::json;

    fn blocker(value: Value) -> MergeBlockerInfo {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn extracts_a_structured_blocker_from_an_error_body() {
        let value = json!({
            "code": "dirty_primary",
            "summary": "Primary checkout has uncommitted changes.",
            "primary_branch": "main",
            "base_branch": "main",
            "files": [{ "path": "src/app.ts", "status": "M" }],
            "total_files": 1,
            "suggested_strategies": ["stash_and_merge", "commit_wip_and_merge"]
        });
        let body =
            json!({ "error": "Primary checkout has uncommitted changes.", "blocker": value });
        assert_eq!(extract_merge_blocker(&body), Some(blocker(value)));
    }

    #[test]
    fn an_error_without_a_usable_blocker_has_none() {
        for body in [
            Value::Null,
            json!({ "error": "Bad request" }),
            json!({ "blocker": null }),
            json!({ "blocker": { "code": "dirty_primary" } }),
            json!({ "blocker": { "code": 4, "summary": "x" } }),
        ] {
            assert_eq!(extract_merge_blocker(&body), None, "{body}");
        }
    }

    #[test]
    fn describes_a_dirty_primary_with_both_strategies() {
        let info = blocker(json!({
            "code": "dirty_primary", "summary": "Dirty primary",
            "primary_branch": "main", "base_branch": "main",
            "files": [{ "path": "README.md", "status": "M" }, { "path": "notes.txt", "status": "??" }],
            "total_files": 2,
            "suggested_strategies": ["stash_and_merge", "commit_wip_and_merge"]
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.tone, MergeBlockerTone::Warning);
        assert_eq!(view.title, "Uncommitted changes on main");
        assert_eq!(view.detail, "Primary checkout on 'main' has 2 uncommitted changes. Choose how to handle them before merging into 'main':");
        assert!(view.can_stash_and_merge && view.can_commit_wip_and_merge && view.can_retry);
        assert!(!view.can_resolve_conflicts);
    }

    #[test]
    fn a_detached_head_cannot_take_a_wip_commit() {
        let info = blocker(json!({
            "code": "dirty_primary", "summary": "Dirty detached HEAD",
            "primary_branch": null, "base_branch": "main",
            "files": [{ "path": "a.rs", "status": "M" }],
            "total_files": 1, "suggested_strategies": ["stash_and_merge"]
        }));
        let view = describe_merge_blocker(&info, "main");
        assert!(view.can_stash_and_merge && !view.can_commit_wip_and_merge);
        assert_eq!(view.title, "Uncommitted changes on primary checkout");
        assert!(view
            .detail
            .contains("detached HEAD has 1 uncommitted change."));
    }

    #[test]
    fn describes_conflicts_with_the_ways_to_resolve_them() {
        let info = blocker(json!({
            "code": "merge_conflict", "summary": "Conflict in shared.txt", "base_branch": "main",
            "files": [{ "path": "shared.txt", "status": "U" }],
            "total_files": 1, "suggested_strategies": ["rebase_in_thread"]
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.tone, MergeBlockerTone::Danger);
        assert_eq!(view.title, "Conflicts with main in 1 file");
        assert_eq!(view.detail, "Nothing was merged.");
        assert!(view.can_resolve_conflicts);
        assert!(!view.can_retry && !view.can_dismiss);
        assert!(!view.can_stash_and_merge && !view.can_commit_wip_and_merge);
        assert_eq!(view.files.len(), 1);
    }

    #[test]
    fn counts_every_conflicting_file_not_only_the_listed_ones() {
        let info = blocker(json!({
            "code": "merge_conflict", "base_branch": "develop",
            "files": [{ "path": "a.ts", "status": "U" }], "total_files": 14
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.title, "Conflicts with develop in 14 files");
        let info = MergeBlockerInfo {
            total_files: 0,
            ..info
        };
        assert_eq!(describe_merge_blocker(&info, "main").total_files, 1);
    }

    #[test]
    fn says_why_a_resolution_stopped_and_offers_to_resolve_again() {
        let info = blocker(json!({
            "code": "resolution_incomplete",
            "summary": "Conflict markers are still in a.ts.", "base_branch": "main"
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.title, "Conflicts not fully resolved");
        assert_eq!(view.detail, "Conflict markers are still in a.ts.");
        assert!(view.can_resolve_conflicts && !view.can_dismiss);
    }

    #[test]
    fn a_merge_that_failed_without_conflicts_can_be_retried_or_dismissed() {
        let info = blocker(json!({
            "code": "merge_conflict",
            "summary": "Merge into main failed (hook declined).", "base_branch": "main"
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.title, "Merge into main failed");
        assert!(view.detail.contains("hook declined"));
        assert!(!view.can_resolve_conflicts && view.can_retry && view.can_dismiss);
    }

    #[test]
    fn a_git_operation_in_progress_offers_only_a_retry() {
        let info = blocker(json!({
            "code": "repo_in_progress", "summary": "Active rebase", "in_progress_op": "rebase"
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.tone, MergeBlockerTone::Warning);
        assert_eq!(view.title, "Git rebase in progress");
        assert!(!view.can_stash_and_merge && !view.can_commit_wip_and_merge);
        assert!(!view.can_resolve_conflicts && view.can_retry);
    }

    #[test]
    fn a_missing_worktree_can_only_be_dismissed_or_approved() {
        let info = blocker(json!({ "code": "worktree_missing", "summary": "Worktree gone" }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.tone, MergeBlockerTone::Danger);
        assert!(view.can_approve_missing_worktree && view.can_dismiss && !view.can_retry);
    }

    #[test]
    fn a_diverged_remote_can_be_retried_and_is_never_force_pushed() {
        let info = blocker(json!({
            "code": "remote_diverged", "base_branch": "main",
            "summary": "Local 'main' (1 ahead) and 'origin/main' (1 ahead) have diverged."
        }));
        let view = describe_merge_blocker(&info, "main");
        assert_eq!(view.title, "Local main diverged from origin/main");
        assert!(view.hint.unwrap().contains("never force-pushes"));
        assert!(!view.can_stash_and_merge && !view.can_resolve_conflicts && view.can_retry);
    }

    #[test]
    fn the_remaining_blockers_keep_their_summary() {
        for (code, title) in [
            (
                "checkout_failed",
                "Could not switch primary checkout to trunk",
            ),
            ("task_running", "Thread is still running"),
            ("something_new", "Merge paused"),
        ] {
            let info = blocker(json!({ "code": code, "summary": "Why" }));
            let view = describe_merge_blocker(&info, "trunk");
            assert_eq!((view.title.as_str(), view.detail.as_str()), (title, "Why"));
            assert!(view.can_retry && view.can_dismiss && view.hint.is_none());
        }
    }

    fn toast(patch: Value, base: &str) -> ToastNotice {
        let mut value = json!({ "task": task("otask_1", "completed", json!({})), "merge": null });
        merge(&mut value, patch);
        let res = serde_json::from_value(value).unwrap();
        format_merge_success_toast("Fix merge flow", &res, base)
    }

    fn merged(patch: Value) -> ToastNotice {
        let mut value = json!({ "merged": true, "base_branch": "main", "merge_commit": "abc1234" });
        merge(&mut value, patch);
        toast(json!({ "merge": value }), "main")
    }

    #[test]
    fn a_restored_stash_is_mentioned() {
        let stash = json!({ "stashed_primary": true, "stash_restored": true });
        let notice = merged(stash.clone());
        assert_eq!(notice.variant, ToastVariant::Success);
        assert_eq!(
            notice.message,
            "Merged “Fix merge flow” into main (abc1234) & restored stashed changes"
        );
        let mut noop = stash;
        merge(&mut noop, json!({ "noop": true }));
        assert_eq!(
            merged(noop).message,
            "No changes to merge — cleaned up worktree for “Fix merge flow” & restored stashed changes"
        );
        assert_eq!(
            merged(json!({ "noop": true })).message,
            "No changes to merge — cleaned up worktree for “Fix merge flow”"
        );
    }

    #[test]
    fn a_stash_that_could_not_be_restored_is_a_long_error() {
        let warning = "Merged into main, stash preserved in stash@{0}";
        let notice = merged(json!({ "stashed_primary": true, "warning": warning }));
        assert_eq!(
            notice,
            ToastNotice::new(ToastVariant::Error, warning).lasting(10_000)
        );
    }

    #[test]
    fn a_wip_commit_is_named() {
        assert_eq!(
            merged(json!({ "wip_commit": "111aaaa" })).message,
            "Saved WIP (111aaaa) & merged “Fix merge flow” into main (abc1234)"
        );
    }

    #[test]
    fn says_what_happens_after_the_conflicts_are_resolved() {
        let message = |mode: &str| {
            let resolution = json!({ "mode": mode, "base_branch": "develop", "files": ["a.ts"] });
            let task = task("t", "running", json!({ "conflict_resolution": resolution }));
            toast(
                json!({ "task": task, "rebased_in_thread": true }),
                "develop",
            )
            .message
        };
        assert_eq!(
            message("merge"),
            "Resolving conflicts in “Fix merge flow”, then merging into develop"
        );
        assert_eq!(
            message("review"),
            "Resolving conflicts in “Fix merge flow” for your review"
        );
    }

    #[test]
    fn queued_and_running_merges_name_the_base_branch() {
        assert_eq!(
            toast(json!({ "queued": true }), "main").message,
            "Merge queued for “Fix merge flow” — will merge into main when ready"
        );
        assert_eq!(
            toast(json!({ "queued": true, "merging": true }), "main").message,
            "Merging “Fix merge flow” into main…"
        );
        assert_eq!(toast(json!({}), "main").message, "Merged “Fix merge flow”");
    }

    #[test]
    fn a_push_is_mentioned() {
        assert_eq!(
            merged(json!({ "pushed_to_origin": true, "remote_name": "origin" })).message,
            "Merged “Fix merge flow” into main (abc1234) & pushed to origin/main"
        );
        let retry = json!({
            "merge_commit": null, "strategy_used": "retry_push", "pushed_to_origin": true
        });
        assert_eq!(
            merged(retry).message,
            "Pushed main to origin/main for “Fix merge flow”"
        );
    }

    #[test]
    fn a_rejected_push_is_a_long_error() {
        let notice = merged(json!({ "push_error": "Merged locally, push rejected" }));
        assert_eq!(notice.variant, ToastVariant::Error);
        assert_eq!(notice.duration_ms, Some(10_000));
        assert_eq!(notice.message, "Merged locally, push rejected");
    }

    #[test]
    fn one_merge_reported_twice_shows_one_toast() {
        let mut window = MergeToastWindow::default();
        assert!(window.claim("otask_1", 1000));
        assert!(!window.claim("otask_1", 1200));
        assert!(window.claim("otask_2", 1200));
        assert!(window.claim("otask_1", 12_000));
    }

    #[test]
    fn a_blocked_merge_names_the_blocker_or_the_error() {
        let info = blocker(json!({
            "code": "merge_conflict", "summary": "Conflict in shared.txt", "base_branch": "main",
            "files": [{ "path": "shared.txt", "status": "U" }], "total_files": 1
        }));
        let notice = format_merge_blocked_toast("Fix merge flow", "ignored", Some(&info), "main");
        assert_eq!(notice.duration_ms, Some(8_000));
        assert_eq!(
            notice.message,
            "Couldn’t merge “Fix merge flow”: Conflicts with main in 1 file"
        );
        let plain = |error| format_merge_blocked_toast("A", error, None, "main").message;
        assert_eq!(
            plain("Repo folder unavailable"),
            "Couldn’t merge “A”: Repo folder unavailable"
        );
        assert_eq!(
            plain("  "),
            "Couldn’t merge “A”: Merge could not complete automatically"
        );
    }
}
