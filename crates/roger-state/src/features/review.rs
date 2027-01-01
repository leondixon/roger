use crate::responses::waiting_notice;
use crate::features::composer::composer_field;
use crate::features::shell::ToastAction;
use crate::logic::review::change_impact::{
    compute_change_impact, resolve_diff_index, ImpactSource,
};
use crate::logic::review::followup::{build_followup_requests, FollowupDraft};
use crate::logic::review::outcome::{format_review_outcome, OutcomeLimits, ReviewOutcome};
use crate::logic::review::review_card::{
    has_mergeable_branch, has_pending_merge_push_error, has_untracked_code_changes,
    is_read_only_review_card, should_show_diff_pills, DiffProbe, DiffSizeStats,
    ReviewCardDiffState,
};
use crate::logic::threads::assignments::{assignment_key, find_assignment_holder};
use crate::logic::threads::merge_recovery::{
    describe_merge_blocker, format_merge_blocked_toast, format_merge_success_toast,
};
use crate::logic::threads::status_ref_text::strip_status_refs;
use crate::logic::threads::task_run_helpers::build_task_run_cache_key;
use crate::logic::threads::toast::ToastVariant as NoticeVariant;
use crate::{ApiError, AppState, BackendEffect, DeckCardKind, ToastVariant};
use roger_core::{
    DiffAction, InspectorTab, MergeChoice, NativeAction, ReviewAction, UiAction, UiCommand,
};
use roger_protocol::{
    AcceptTaskBody, AfterResolve, ApiCommand, LoopMode, MergeStrategy, MergeTaskBody, OrchSuggestedAction,
    OrchTask, OrchTaskMergeResponse, OrchTaskMergeResult, ReviewCommand, SendTaskMessageBody,
    TaskCommand, TaskReply,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;

pub const CLOSE_CANCEL_ID: &str = "review-close-cancel";
pub const MERGE_ANYWAY_CANCEL_ID: &str = "review-merge-anyway-cancel";

pub fn review_draft(task_id: &str) -> String {
    format!("review:{task_id}")
}

pub fn review_field(task_id: &str) -> String {
    composer_field(&review_draft(task_id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewBusy {
    Merge(MergeChoice),
    CheckAgain,
    DismissBlocker,
    Accept,
    Approve,
    Done,
    DismissPushFailure,
    DismissMissingWorktree,
    CloseUnmerged,
    Delete,
    Followup,
    Spawn,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Spawning {
    waiting: Vec<ApiCommand>,
    total: usize,
    started: Vec<String>,
    failed: Vec<(Option<String>, String)>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewCard {
    busy: Option<(ReviewBusy, ApiCommand)>,
    spawning: Option<Spawning>,
    // why: the backend says the thread is gone before it answers the delete.
    deleting_title: Option<String>,
    pub confirming_close: bool,
    pub confirming_merge_anyway: bool,
    pub fixing_manually: bool,
    pub show_all_files: bool,
    pub show_raw_summary: bool,
    pub approve_after_check: bool,
    pub selected: Vec<String>,
    pub started: Vec<String>,
    pub start_errors: HashMap<String, String>,
    pub target_project: Option<String>,
    pub target_node_id: Option<String>,
}

impl ReviewCard {
    fn leave(&mut self) {
        *self = Self {
            busy: self.busy.take(),
            spawning: self.spawning.take(),
            deleting_title: self.deleting_title.take(),
            ..Self::default()
        };
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TouchedDomain {
    pub id: String,
    pub label: String,
    pub layer: String,
    pub paths: Vec<String>,
    pub tooltip: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReviewState {
    pub cards: HashMap<String, ReviewCard>,
    touched: HashMap<String, Vec<TouchedDomain>>,
    #[serde(skip)]
    outcomes: HashMap<String, (String, bool, ReviewOutcome)>,
    shown: Option<String>,
    diff_read: HashMap<String, String>,
    merge_checked: HashMap<String, String>,
    merges_seen: u64,
    kept_worktrees: std::collections::HashMap<String, Option<String>>,
    #[serde(skip)]
    merge_toasts_at: HashMap<(String, bool), i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReviewFacts {
    pub push_failed: bool,
    pub read_only: bool,
    pub audit: bool,
    pub no_diff: bool,
    pub checking: bool,
    pub untracked: bool,
    pub worktree: bool,
    pub mergeable: bool,
    pub has_repo: bool,
    pub should_diff: bool,
    pub base_branch: String,
    pub diff_stats: Option<DiffSizeStats>,
    pub diff_state: Option<ReviewCardDiffState>,
}

impl ReviewFacts {
    pub fn shows_diff_pills(&self) -> bool {
        let state = self.diff_state.unwrap_or(ReviewCardDiffState::NotApplicable);
        should_show_diff_pills(self.has_repo && !self.untracked, self.read_only, state)
    }

    pub fn can_close_unmerged(&self) -> bool {
        !self.read_only && !self.no_diff && !self.checking && !self.push_failed && self.mergeable
    }
}

fn filled(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|v| !v.trim().is_empty())
}

fn base_branch(task: &OrchTask) -> String {
    task.base_branch
        .as_deref()
        .map(str::trim)
        .filter(|base| !base.is_empty())
        .unwrap_or("main")
        .to_string()
}

fn title_of(task: &OrchTask) -> String {
    strip_status_refs(&task.title).into_owned()
}

impl AppState {
    fn uses_worktrees(&self, task: &OrchTask) -> bool {
        task.project_id
            .as_deref()
            .and_then(|id| self.projects.iter().find(|project| project.id == id))
            .is_none_or(|project| project.default_use_worktree)
    }

    pub fn review_facts(&self, task: &OrchTask) -> ReviewFacts {
        let uses_worktrees = self.uses_worktrees(task);
        let artifacts = self.artifacts.iter().filter(|a| a.task_id == task.id);
        let push_failed = has_pending_merge_push_error(task);
        let no_worktree = is_read_only_review_card(task, artifacts.clone(), uses_worktrees);
        let untracked = has_untracked_code_changes(task, uses_worktrees);
        let has_repo =
            filled(&task.project_id) || filled(&task.branch) || filled(&task.worktree_path);
        let worktree = filled(&task.worktree_path) && filled(&task.branch);
        let mergeable_branch = has_mergeable_branch(task);
        let mergeable = worktree || mergeable_branch;
        let should_diff = has_repo && !no_worktree && !push_failed && !untracked;

        let command = ReviewCommand::Diff {
            task_id: task.id.clone(),
        };
        let diff = self.task_diffs.get(&task.id);
        let probe = should_diff.then(|| match diff {
            _ if self.is_loading(command.clone()) => DiffProbe::Loading,
            Some(diff) => DiffProbe::Loaded(diff),
            None if self.connection.is_live() && self.load_error(command).is_none() => {
                DiffProbe::Idle
            }
            None => DiffProbe::Failed,
        });
        let diff_state = ReviewCardDiffState::classify(probe);
        let unchanged = diff_state == ReviewCardDiffState::NoChanges;
        // why: searches and audits get a worktree like every thread, so an unchanged one is
        // still read-only.
        let read_only = no_worktree || (!task.suggested_actions.is_empty() && unchanged);
        let audit = !task.changed_code
            && !filled(&task.worktree_path)
            && !mergeable_branch
            && (!task.suggested_actions.is_empty()
                || artifacts
                    .clone()
                    .any(|a| matches!(a.kind.as_str(), "doc" | "spec" | "mermaid")));

        ReviewFacts {
            push_failed,
            read_only,
            audit,
            no_diff: !read_only && unchanged,
            checking: !read_only && diff_state == ReviewCardDiffState::Checking,
            untracked,
            worktree,
            mergeable,
            has_repo,
            should_diff,
            base_branch: base_branch(task),
            diff_stats: diff.filter(|_| should_diff).and_then(DiffSizeStats::from_diff),
            diff_state: Some(diff_state),
        }
    }

    pub fn review_card(&self, task_id: &str) -> Option<&ReviewCard> {
        self.features.review.cards.get(task_id)
    }

    fn card_mut(&mut self, task_id: &str) -> &mut ReviewCard {
        self.features
            .review
            .cards
            .entry(task_id.to_string())
            .or_default()
    }

    pub fn review_busy(&self, task_id: &str) -> Option<ReviewBusy> {
        let card = self.review_card(task_id)?;
        if card.spawning.is_some() {
            return Some(ReviewBusy::Spawn);
        }
        let (busy, command) = card.busy.as_ref()?;
        self.requests.is_loading(command).then_some(*busy)
    }

    pub fn touched_domains(&self, task_id: &str) -> &[TouchedDomain] {
        let touched = self.features.review.touched.get(task_id);
        touched.map_or(&[], Vec::as_slice)
    }

    pub fn review_outcome(
        &self,
        task: &OrchTask,
        strip_verification: bool,
    ) -> Cow<'_, ReviewOutcome> {
        let source = outcome_source(task);
        match self.features.review.outcomes.get(&task.id) {
            Some((parsed_from, stripped, outcome))
                if parsed_from == source && *stripped == strip_verification =>
            {
                Cow::Borrowed(outcome)
            }
            _ => Cow::Owned(parse_outcome(task, strip_verification)),
        }
    }

    fn tests_have_run(&self, task: &OrchTask) -> bool {
        let reported = self
            .artifacts
            .iter()
            .any(|a| a.task_id == task.id && a.kind == "test_results");
        // why: a self-check records a passing `last_check` without running any command.
        let shell_checked = task
            .loop_config
            .as_ref()
            .is_some_and(|config| config.mode == LoopMode::ShellCheck)
            && task
                .loop_state
                .as_ref()
                .and_then(|state| state.last_check.as_ref())
                .is_some_and(|check| check.exit_code.is_some());
        reported || shell_checked
    }

    pub fn review_outcome_pending(&self, task: &OrchTask) -> bool {
        if self.tests_have_run(task) {
            return false;
        }
        // why: a thread with no changes has nothing to test, so waiting would hide it for good.
        let facts = self.review_facts(task);
        !facts.read_only && !facts.no_diff
    }

    pub fn has_review_check_pills(&self, task: &OrchTask) -> bool {
        let has_test_artifact = self
            .card_artifacts(&task.id, None)
            .into_iter()
            .flat_map(|shown| &shown.ids)
            .filter_map(|id| self.artifact_by_id(id))
            .any(|artifact| artifact.kind == "test_results");
        if has_test_artifact {
            return true;
        }
        let run = self.card_run(&task.id);
        !crate::logic::review::checks::review_checks(task, run.as_deref()).is_empty()
    }

    pub fn startable_actions<'a>(&'a self, task: &'a OrchTask) -> Vec<&'a OrchSuggestedAction> {
        let started = self.review_card(&task.id).map(|card| &card.started);
        task.suggested_actions
            .iter()
            .filter(|action| {
                !started.is_some_and(|started| started.contains(&action.id))
                    && self.assignment_holder(&task.id, action).is_none()
            })
            .collect()
    }

    pub fn assignment_holder(
        &self,
        task_id: &str,
        action: &OrchSuggestedAction,
    ) -> Option<&OrchTask> {
        find_assignment_holder(&self.tasks, &assignment_key(task_id, action))
    }

    pub fn selected_actions<'a>(&'a self, task: &'a OrchTask) -> Vec<&'a OrchSuggestedAction> {
        let Some(card) = self.review_card(&task.id) else {
            return Vec::new();
        };
        let mut actions = self.startable_actions(task);
        actions.retain(|action| card.selected.contains(&action.id));
        actions
    }

    pub fn review_target_project(&self, task: &OrchTask) -> String {
        let picked = self.review_card(&task.id).and_then(|c| c.target_project.clone());
        picked.unwrap_or_else(|| {
            let only = match self.selected_actions(task).as_slice() {
                [only] => only.project_id.clone().filter(|id| !id.is_empty()),
                _ => None,
            };
            only.or_else(|| task.project_id.clone()).unwrap_or_default()
        })
    }

    pub fn review_target_node(&self, task: &OrchTask) -> Option<&str> {
        self.review_card(&task.id)
            .and_then(|c| c.target_node_id.as_deref())
    }

    pub fn review_effective_node(&self, task: &OrchTask) -> String {
        if let Some(explicit) = self.review_target_node(task) {
            return explicit.to_string();
        }
        let project = self.review_target_project(task);
        let project_opt = (!project.is_empty()).then_some(project.as_str());
        self.preview_target_node(project_opt)
    }

    pub fn review_primary_action(&self, task_id: &str) -> Option<UiAction> {
        let task = self.task_by_id(task_id)?;
        let facts = self.review_facts(task);
        let id = task.id.clone();
        let merge = |choice| ReviewAction::Merge {
            task_id: id.clone(),
            choice,
        };
        let action = if facts.push_failed {
            merge(MergeChoice::RetryPush)
        } else if facts.read_only {
            ReviewAction::StartThreads(id.clone())
        } else if facts.no_diff {
            ReviewAction::Accept(id.clone())
        } else if let Some(blocker) = &task.merge_blocker {
            let view = describe_merge_blocker(blocker, &facts.base_branch);
            let fixing = self.review_card(&id).is_some_and(|c| c.fixing_manually);
            let install = self
                .merge_tool_offer(task)
                .and_then(|offer| offer.primary_action());
            if install.is_some() {
                return install;
            }
            match (view.can_resolve_conflicts, fixing) {
                _ if view.can_fix_checks => merge(MergeChoice::FixChecks),
                (true, true) => ReviewAction::CheckAgain(id.clone()),
                (true, false) => merge(MergeChoice::ResolveAndMerge),
                (false, _) if facts.mergeable => {
                    return Some(UiAction::MergeTask(id.clone()));
                }
                (false, _) => ReviewAction::Approve(id.clone()),
            }
        } else if facts.mergeable {
            return Some(UiAction::MergeTask(id));
        } else {
            ReviewAction::Approve(id.clone())
        };
        Some(action.into())
    }

    pub fn review_secondary_action(&self, task_id: &str) -> Option<UiAction> {
        let task = self.task_by_id(task_id)?;
        let facts = self.review_facts(task);
        let id = task.id.clone();
        if facts.push_failed || facts.no_diff || facts.checking {
            None
        } else if facts.read_only {
            Some(ReviewAction::Done(id).into())
        } else {
            facts.mergeable.then(|| ReviewAction::AskClose(id).into())
        }
    }


    pub(crate) fn load_review_card(&mut self) {
        let shown = self
            .selected_deck_card()
            .filter(|card| matches!(card.kind, DeckCardKind::Review | DeckCardKind::Audit))
            .map(|card| card.task_id);
        if self.features.review.shown != shown {
            let left = std::mem::replace(&mut self.features.review.shown, shown.clone());
            if let Some(card) = left.and_then(|id| self.features.review.cards.get_mut(&id)) {
                card.leave();
            }
        }
        let Some(task) = shown.and_then(|id| self.task_by_id(&id)).cloned() else {
            return;
        };
        let id = task.id.clone();
        self.read_for_card(&task);

        let source = outcome_source(&task);
        let strip_verification = self.has_review_check_pills(&task);
        let known = self.features.review.outcomes.get(&id);
        if known
            .is_none_or(|(parsed_from, stripped, _)| {
                parsed_from != source || *stripped != strip_verification
            })
        {
            let entry = (
                source.to_string(),
                strip_verification,
                parse_outcome(&task, strip_verification),
            );
            self.features.review.outcomes.insert(id.clone(), entry);
        }
        if !self.features.review.touched.contains_key(&id) {
            if let Some(touched) = self.find_touched_domains(&task) {
                self.features.review.touched.insert(id.clone(), touched);
            }
        }
        self.finish_early_approval(&id);
    }

    fn read_for_card(&mut self, task: &OrchTask) {
        if !self.connection.is_live() {
            return;
        }
        let project = task.project_id.as_deref();
        let project = project.and_then(|id| self.projects.iter().find(|p| p.id == id));
        let key = build_task_run_cache_key(task, project.map(|p| p.updated_at.as_str()));
        let facts = self.review_facts(task);
        let task_id = task.id.clone();
        if facts.should_diff && self.features.review.diff_read.get(&task_id) != Some(&key) {
            self.features
                .review
                .diff_read
                .insert(task_id.clone(), key.clone());
            self.features.review.touched.remove(&task_id);
            self.enqueue(ReviewCommand::Diff {
                task_id: task_id.clone(),
            });
        }
        if facts.shows_diff_pills() {
            self.load_guide_count(&task_id, &key);
        }
        if self.run_eligible(task, &facts) {
            self.load_run_targets(&task_id, &key);
        }
        let mergeable = facts.mergeable
            && !facts.read_only
            && !facts.no_diff
            && !facts.checking
            && !facts.push_failed;
        let key = format!("{key}|{}", self.features.review.merges_seen);
        // why: the check is a POST, which read-only mode would answer with a warning.
        if mergeable
            && !self.read_only
            && self.features.review.merge_checked.get(&task_id) != Some(&key)
        {
            self.features
                .review
                .merge_checked
                .insert(task_id.clone(), key);
            self.enqueue(TaskCommand::CheckMerge {
                task_id,
                recheck: false,
            });
        }
    }

    fn find_touched_domains(&self, task: &OrchTask) -> Option<Vec<TouchedDomain>> {
        let diff = self.task_diffs.get(&task.id)?;
        let loading = self.is_loading(ReviewCommand::Diff {
            task_id: task.id.clone(),
        });
        if loading || !diff.available || diff.files.is_empty() {
            return None;
        }
        let index = resolve_diff_index(Some(task), None, &self.repo_indexes)?;
        let source = ImpactSource {
            task_id: Some(&task.id),
            title: Some(&task.title),
            branch: task.branch.as_deref(),
        };
        let impact = compute_change_impact(index, diff, source);
        let mut touched: Vec<(usize, TouchedDomain)> = impact
            .domains
            .iter()
            .filter_map(|domain| {
                let node = index.domains.iter().find(|d| d.id == domain.domain_id)?;
                let paths: Vec<String> = domain
                    .changes
                    .files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect();
                let count = paths.len();
                let files = if count == 1 { "file" } else { "files" };
                let mut tooltip = format!("{} ({count} {files})", node.label);
                if !node.summary.is_empty() {
                    tooltip.push_str(&format!("\n{}", node.summary));
                }
                if !node.contracts.is_empty() {
                    tooltip.push_str(&format!("\nContracts: {}", node.contracts.join(", ")));
                }
                tooltip.push_str("\nClick to filter diff to this domain");
                let domain = TouchedDomain {
                    id: node.id.clone(),
                    label: node.label.clone(),
                    layer: node.layer.clone(),
                    paths,
                    tooltip,
                };
                Some((count, domain))
            })
            .collect();
        touched.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
        Some(touched.into_iter().map(|(_, domain)| domain).collect())
    }

    pub(crate) fn finish_early_approval(&mut self, task_id: &str) {
        let waiting = self.review_card(task_id).is_some_and(|c| c.approve_after_check);
        let Some(task) = self.task_by_id(task_id).filter(|_| waiting) else {
            return;
        };
        let facts = self.review_facts(task);
        if facts.checking {
            return;
        }
        self.card_mut(task_id).approve_after_check = false;
        // why: a card that turns out read-only has a different main button than the one pressed.
        let effect = if facts.read_only {
            None
        } else if facts.no_diff {
            self.close_review(task_id, ReviewBusy::Accept, None)
        } else if facts.mergeable {
            self.merge_review(task_id, MergeChoice::Default)
        } else {
            self.close_review(task_id, ReviewBusy::Approve, None)
        };
        self.pending_effects.extend(effect);
    }


    pub(crate) fn apply_review(&mut self, action: ReviewAction) -> Option<BackendEffect> {
        match action {
            ReviewAction::Merge { task_id, choice } => return self.merge_review(&task_id, choice),
            ReviewAction::CheckAgain(task_id) => {
                let command = TaskCommand::CheckMerge {
                    task_id: task_id.clone(),
                    recheck: true,
                };
                return self.run_review(&task_id, ReviewBusy::CheckAgain, command);
            }
            ReviewAction::DismissBlocker(task_id) => {
                let command = TaskCommand::CancelMerge {
                    task_id: task_id.clone(),
                };
                return self.run_review(&task_id, ReviewBusy::DismissBlocker, command);
            }
            ReviewAction::FixManually { task_id, manual } => {
                self.card_mut(&task_id).fixing_manually = manual;
            }
            ReviewAction::CopyWorktreePath(task_id) => {
                let path = self.task_by_id(&task_id)?.worktree_path.clone()?;
                self.set_info_toast("Copied worktree path");
                return Some(BackendEffect::Native(NativeAction::CopyText(path)));
            }
            ReviewAction::ShowAllBlockerFiles(task_id) => {
                self.card_mut(&task_id).show_all_files = true;
            }
            ReviewAction::ShowDomain {
                task_id,
                paths,
                label,
            } => {
                let open = UiAction::OpenInspector {
                    task_id: task_id.clone(),
                    tab: InspectorTab::Diff,
                };
                let opened = self.apply_action(open);
                self.pending_effects.extend(opened);
                let filter = DiffAction::Filter {
                    task_id,
                    paths,
                    label,
                };
                return self.apply_action(filter.into());
            }
            ReviewAction::ToggleRawSummary(task_id) => {
                let card = self.card_mut(&task_id);
                card.show_raw_summary = !card.show_raw_summary;
            }
            ReviewAction::Accept(task_id) => {
                return self.close_review(&task_id, ReviewBusy::Accept, None);
            }
            ReviewAction::Approve(task_id) => {
                return self.close_review(&task_id, ReviewBusy::Approve, None);
            }
            ReviewAction::Done(task_id) => {
                return self.close_review(&task_id, ReviewBusy::Done, None);
            }
            ReviewAction::DismissPushFailure(task_id) => {
                return self.close_review(&task_id, ReviewBusy::DismissPushFailure, None);
            }
            ReviewAction::DismissMissingWorktree(task_id) => {
                return self.close_review(&task_id, ReviewBusy::DismissMissingWorktree, None);
            }
            ReviewAction::AskClose(task_id) => {
                self.card_mut(&task_id).confirming_close = true;
                return Some(BackendEffect::Ui(UiCommand::Focus {
                    id: CLOSE_CANCEL_ID.to_string(),
                }));
            }
            ReviewAction::CancelClose(task_id) => {
                if self.review_busy(&task_id).is_none() {
                    self.card_mut(&task_id).confirming_close = false;
                }
            }
            ReviewAction::CloseUnmerged(task_id) => {
                if !self.review_card(&task_id)?.confirming_close {
                    return None;
                }
                let body = AcceptTaskBody {
                    close_unmerged: Some(true),
                };
                return self.close_review(&task_id, ReviewBusy::CloseUnmerged, Some(body));
            }
            ReviewAction::AskMergeAnyway(task_id) => {
                self.card_mut(&task_id).confirming_merge_anyway = true;
                return Some(BackendEffect::Ui(UiCommand::Focus {
                    id: MERGE_ANYWAY_CANCEL_ID.to_string(),
                }));
            }
            ReviewAction::CancelMergeAnyway(task_id) => {
                if self.review_busy(&task_id).is_none() {
                    self.card_mut(&task_id).confirming_merge_anyway = false;
                }
            }
            ReviewAction::Delete(task_id) => return self.delete_reviewed(&task_id),
            ReviewAction::Submit(task_id) => {
                let read_only = self.review_facts(self.task_by_id(&task_id)?).read_only;
                if !read_only {
                    return self.send_review_followup(&task_id);
                }
                if self.review_has_input(&task_id) {
                    return self.start_review_threads(&task_id);
                }
            }
            ReviewAction::SendFollowup(task_id) => return self.send_review_followup(&task_id),
            ReviewAction::FocusFollowup(task_id) => {
                return Some(BackendEffect::Ui(UiCommand::Focus {
                    id: review_field(&task_id),
                }));
            }
            ReviewAction::StartThreads(task_id) => return self.start_review_threads(&task_id),
            ReviewAction::ToggleSuggestion { task_id, action_id } => {
                crate::features::toggle(&mut self.card_mut(&task_id).selected, action_id);
            }
            ReviewAction::SelectSuggestions { task_id, all } => {
                let task = self.task_by_id(&task_id)?;
                let selected = if all {
                    let startable = self.startable_actions(task);
                    startable.iter().map(|action| action.id.clone()).collect()
                } else {
                    Vec::new()
                };
                self.card_mut(&task_id).selected = selected;
            }
            ReviewAction::SetTargetProject {
                task_id,
                project_id,
            } => self.card_mut(&task_id).target_project = Some(project_id),
            ReviewAction::SetTargetNode { task_id, node_id } => {
                self.card_mut(&task_id).target_node_id = node_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("auto"))
                    .map(|id| {
                        if id.eq_ignore_ascii_case("local") {
                            "local".to_string()
                        } else {
                            id.to_string()
                        }
                    });
            }
        }
        None
    }

    fn run_review(
        &mut self,
        task_id: &str,
        busy: ReviewBusy,
        command: impl Into<ApiCommand>,
    ) -> Option<BackendEffect> {
        if self.review_busy(task_id).is_some() {
            return None;
        }
        let command = command.into();
        let effect = self.request(command.clone())?;
        self.card_mut(task_id).busy = Some((busy, command));
        Some(effect)
    }

    pub(crate) fn merge_review(
        &mut self,
        task_id: &str,
        choice: MergeChoice,
    ) -> Option<BackendEffect> {
        let task = self.task_by_id(task_id)?;
        if self.connection.is_demo() {
            let title = task.title.clone();
            self.fold_catch_up(task_id);
            self.merge_demo_thread(task_id);
            self.set_info_toast(format!("Merged: {title}"));
            self.sync_task_to_selected_deck();
            return None;
        }
        if choice == MergeChoice::MergeAnyway && !self.review_card(task_id)?.confirming_merge_anyway
        {
            return None;
        }
        let body = merge_body(task, choice);
        self.fold_catch_up(task_id);
        let reading = ReviewCommand::Diff {
            task_id: task_id.to_string(),
        };
        let shown = self.features.review.shown.as_deref() == Some(task_id);
        if choice == MergeChoice::Default && shown && self.is_loading(reading) {
            self.card_mut(task_id).approve_after_check = true;
            return None;
        }
        let command = TaskCommand::Merge {
            task_id: task_id.to_string(),
            body,
        };
        self.run_review(task_id, ReviewBusy::Merge(choice), command)
    }

    fn close_review(
        &mut self,
        task_id: &str,
        busy: ReviewBusy,
        body: Option<AcceptTaskBody>,
    ) -> Option<BackendEffect> {
        self.task_by_id(task_id)?;
        self.fold_catch_up(task_id);
        if self.connection.is_demo() {
            self.acknowledge_task(task_id);
            self.sync_task_to_selected_deck();
            return None;
        }
        let command = TaskCommand::Accept {
            task_id: task_id.to_string(),
            body,
        };
        self.run_review(task_id, busy, command)
    }

    fn delete_reviewed(&mut self, task_id: &str) -> Option<BackendEffect> {
        if !self.review_card(task_id)?.confirming_close {
            return None;
        }
        let title = title_of(self.task_by_id(task_id)?);
        if self.connection.is_demo() {
            self.remove_task(task_id);
            self.sync_task_to_selected_deck();
            return None;
        }
        self.card_mut(task_id).deleting_title = Some(title);
        let command = TaskCommand::Delete {
            task_id: task_id.to_string(),
        };
        self.run_review(task_id, ReviewBusy::Delete, command)
    }

    pub fn review_has_input(&self, task_id: &str) -> bool {
        !self.field_text(&review_field(task_id)).trim().is_empty()
            || self
                .features
                .composer
                .extras
                .get(&review_draft(task_id))
                .is_some_and(|extras| *extras != Default::default())
    }

    fn send_review_followup(&mut self, task_id: &str) -> Option<BackendEffect> {
        let draft = review_draft(task_id);
        let content = self.field_text(&review_field(task_id)).trim().to_string();
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let attachments = self.ready_attachments(&draft);
        if content.is_empty() && attachments.is_empty() {
            return None;
        }
        self.task_by_id(task_id)?;
        self.fold_catch_up(task_id);
        if self.connection.is_demo() {
            self.set_info_toast("Demo: nothing was sent");
            return None;
        }
        let command = TaskCommand::Send {
            task_id: task_id.to_string(),
            body: SendTaskMessageBody {
                content,
                attachments,
                requested_node_id: None,
            },
        };
        self.fold_catch_up(task_id);
        self.run_review(task_id, ReviewBusy::Followup, command)
    }

    fn start_review_threads(&mut self, task_id: &str) -> Option<BackendEffect> {
        if self.review_busy(task_id).is_some() {
            return None;
        }
        let draft = review_draft(task_id);
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let task = self.task_by_id(task_id)?;
        let input = self.field_text(&review_field(task_id)).trim().to_string();
        let selected = self.selected_actions(task);
        let has_findings = !task.latest_summary.trim().is_empty()
            || self.artifacts.iter().any(|a| a.task_id == task_id);
        let findings = (has_findings && task.suggested_actions.is_empty())
            .then_some(task.title.as_str());
        let target = self.review_target_project(task);
        let target_node = self.review_target_node(task).map(str::to_string).or_else(|| {
            (!self.workers.is_empty())
                .then(|| self.review_effective_node(task))
                .filter(|id| id != "auto")
        });
        let picked = self
            .review_card(task_id)
            .is_some_and(|card| card.target_project.is_some());
        let attachments = self.ready_attachments(&draft);
        let bodies = build_followup_requests(FollowupDraft {
            selected_actions: &selected,
            input: &input,
            typed: Some(&input),
            attachments: &attachments,
            findings_title: findings,
            target_project_id: (picked && !self.projects.is_empty())
                .then_some((!target.is_empty()).then_some(target.as_str())),
            target_node_id: target_node.as_deref(),
        });
        if bodies.is_empty() {
            let message = if task.suggested_actions.is_empty() {
                "Describe a next step above to start a Plan thread, or press ⌘2 if you’re done"
            } else {
                "Select items or describe a next step, or press ⌘2 if you’re done"
            };
            self.set_info_toast(message);
            return Some(BackendEffect::Ui(UiCommand::Focus {
                id: review_field(task_id),
            }));
        }
        if self.connection.is_demo() {
            self.set_info_toast("Demo: nothing was sent");
            return None;
        }
        if self.block_if_read_only("starting the thread") || !self.connection.is_live() {
            return None;
        }
        let commands: Vec<ApiCommand> = bodies
            .into_iter()
            .map(|body| {
                TaskCommand::SpawnFollowup {
                    task_id: task_id.to_string(),
                    body,
                }
                .into()
            })
            .collect();
        let spawning = Spawning {
            total: commands.len(),
            waiting: commands.clone(),
            ..Spawning::default()
        };
        let effect = self.request_batch(commands)?;
        let card = self.card_mut(task_id);
        card.spawning = Some(spawning);
        card.start_errors.clear();
        Some(effect)
    }


    fn take_busy(&mut self, task_id: &str, command: &TaskCommand) -> Option<ReviewBusy> {
        let card = self.features.review.cards.get_mut(task_id)?;
        let command = ApiCommand::from(command.clone());
        let (busy, _) = card.busy.take_if(|(_, sent)| *sent == command)?;
        Some(busy)
    }

    pub(crate) fn review_replied(&mut self, command: &TaskCommand, reply: &TaskReply) {
        match (command, reply) {
            (TaskCommand::Merge { task_id, .. }, TaskReply::Merge(reply)) => {
                self.take_busy(task_id, command);
                self.card_mut(task_id).confirming_merge_anyway = false;
                self.review_merged(task_id, reply);
            }
            (TaskCommand::Accept { task_id, .. }, TaskReply::Accept(reply)) => {
                let title = title_of(&reply.task);
                let base = base_branch(&reply.task);
                let Some(busy) = self.take_busy(task_id, command) else {
                    return;
                };
                match busy {
                    ReviewBusy::Accept => self.set_success_toast(format!("Accepted “{title}”")),
                    ReviewBusy::Approve => self.set_success_toast(format!("Approved “{title}”")),
                    ReviewBusy::Done => {
                        self.set_info_toast(format!("Moved “{title}” to History"));
                    }
                    ReviewBusy::DismissPushFailure => self.set_info_toast(format!(
                        "Dismissed “{title}” — local merge stays on {base}"
                    )),
                    ReviewBusy::DismissMissingWorktree => self
                        .set_success_toast(format!("Dismissed “{title}” from review deck")),
                    ReviewBusy::CloseUnmerged => {
                        self.card_mut(task_id).confirming_close = false;
                        self.set_info_toast(format!(
                            "Closed “{title}” — branch and worktree kept"
                        ));
                    }
                    _ => {}
                }
            }
            (TaskCommand::Delete { task_id }, TaskReply::Delete(reply)) => {
                if self.take_busy(task_id, command).is_some() {
                    let card = self.features.review.cards.remove(task_id);
                    let title = card.and_then(|card| card.deleting_title).unwrap_or_default();
                    self.set_info_toast(match &reply.waiting_for {
                        Some(machine) => waiting_notice(machine, "delete", &title),
                        None => format!("Deleted “{title}” and its branch"),
                    });
                }
            }
            (TaskCommand::CancelMerge { task_id }, TaskReply::CancelMerge(_)) => {
                if self.take_busy(task_id, command).is_some() {
                    self.unacknowledge_task(task_id);
                }
            }
            (TaskCommand::CheckMerge { task_id, .. }, TaskReply::CheckMerge(reply)) => {
                if self.take_busy(task_id, command) != Some(ReviewBusy::CheckAgain) {
                    return;
                }
                match &reply.task.merge_blocker {
                    Some(blocker) => {
                        let base = base_branch(&reply.task);
                        let title = describe_merge_blocker(blocker, &base).title;
                        self.set_info_toast(title);
                    }
                    None => {
                        let base = base_branch(&reply.task);
                        self.set_success_toast(format!("No conflicts with {base} now"));
                    }
                }
            }
            (TaskCommand::Send { task_id, .. }, TaskReply::Send(task)) => {
                if self.take_busy(task_id, command).is_some() {
                    let title = title_of(task);
                    self.features.shell.fields.remove(&review_field(task_id));
                    self.features.composer.extras.remove(&review_draft(task_id));
                    self.set_success_toast(format!("Resumed “{title}” in background"));
                }
            }
            (TaskCommand::SpawnFollowup { task_id, .. }, TaskReply::SpawnFollowup(task)) => {
                self.spawn_settled(task_id, command, Ok(title_of(task)));
            }
            _ => {}
        }
    }

    pub(crate) fn review_failed(&mut self, command: &TaskCommand, error: &ApiError) -> bool {
        match command {
            TaskCommand::Merge { task_id, .. } => {
                self.take_busy(task_id, command);
                self.card_mut(task_id).confirming_merge_anyway = false;
                self.review_merge_failed(task_id, error);
                true
            }
            TaskCommand::CheckMerge { task_id, .. } => {
                if self.take_busy(task_id, command) == Some(ReviewBusy::CheckAgain) {
                    return false;
                }
                // why: the merge makes its own check, so the choices only show up later.
                tracing::warn!(%task_id, message = %error.message, "could not check for conflicts");
                true
            }
            TaskCommand::Accept { task_id, .. } => {
                if self.take_busy(task_id, command) == Some(ReviewBusy::Accept) {
                    self.features.review.diff_read.remove(task_id);
                }
                if let Some(card) = self.features.review.cards.get_mut(task_id) {
                    card.confirming_close = false;
                }
                false
            }
            TaskCommand::Delete { task_id } => {
                if self.take_busy(task_id, command).is_some() {
                    self.card_mut(task_id).confirming_close = false;
                }
                false
            }
            TaskCommand::CancelMerge { task_id } => {
                self.take_busy(task_id, command);
                false
            }
            TaskCommand::Send { task_id, .. } => {
                if self.take_busy(task_id, command).is_none() {
                    return false;
                }
                // why: the card still holds the text, so it must not also reach another field.
                let message = format!("Couldn't send the message: {}", error.message);
                self.set_error_toast_no_autofix(message);
                self.pending_effects.push(BackendEffect::RefreshBootstrap);
                true
            }
            TaskCommand::SpawnFollowup { task_id, .. } => {
                self.spawn_settled(task_id, command, Err(error.message.clone()))
            }
            _ => false,
        }
    }

    fn spawn_settled(
        &mut self,
        task_id: &str,
        command: &TaskCommand,
        result: Result<String, String>,
    ) -> bool {
        let Some(card) = self.features.review.cards.get_mut(task_id) else {
            return false;
        };
        let Some(spawning) = card.spawning.as_mut() else {
            return false;
        };
        let sent = ApiCommand::from(command.clone());
        let Some(at) = spawning.waiting.iter().position(|c| *c == sent) else {
            return false;
        };
        spawning.waiting.remove(at);
        let action_id = match command {
            TaskCommand::SpawnFollowup { body, .. } => body.action_id.clone(),
            _ => None,
        };
        match result {
            Ok(title) => {
                spawning.started.push(title);
                card.started.extend(action_id);
            }
            Err(error) => spawning.failed.push((action_id, error)),
        }
        if !spawning.waiting.is_empty() {
            return true;
        }
        let Some(done) = card.spawning.take() else {
            return true;
        };
        if let Some((_, error)) = done.failed.first() {
            card.start_errors = done
                .failed
                .iter()
                .filter_map(|(id, error)| Some((id.clone()?, error.clone())))
                .collect();
            let message = if done.total == 1 {
                error.clone()
            } else {
                format!(
                    "Started {} of {} threads. {} failed to start.",
                    done.started.len(),
                    done.total,
                    done.failed.len()
                )
            };
            self.set_error_toast_no_autofix(message);
            self.pending_effects.push(BackendEffect::RefreshBootstrap);
            return true;
        }
        card.selected.clear();
        self.features.shell.fields.remove(&review_field(task_id));
        self.features.composer.extras.remove(&review_draft(task_id));
        self.set_success_toast(match done.started.as_slice() {
            [only] => format!("Started thread: “{only}”"),
            started => format!("Started {} threads", started.len()),
        });
        // why: closing is saved on the server so the item this thread holds is released.
        let close = TaskCommand::Accept {
            task_id: task_id.to_string(),
            body: None,
        };
        self.enqueue(close);
        true
    }

    fn claim_merge_toast(&mut self, task_id: &str, blocked: bool) -> bool {
        const MERGE_TOAST_DEDUP_MS: i64 = 4_000;
        let key = (task_id.to_string(), blocked);
        if let Some(&at) = self.features.review.merge_toasts_at.get(&key) {
            if self.now_ms.saturating_sub(at) < MERGE_TOAST_DEDUP_MS {
                return false;
            }
        }
        self.features.review.merge_toasts_at.insert(key, self.now_ms);
        true
    }

    fn review_merged(&mut self, task_id: &str, reply: &OrchTaskMergeResponse) {
        let push_error = filled(&reply.task.merge_push_error)
            || reply.merge.as_ref().is_some_and(|m| filled(&m.push_error));
        if reply.rebased_in_thread || push_error {
            self.unacknowledge_task(task_id);
        } else {
            if !reply.queued && !reply.merging {
                self.live_activity.remove(task_id);
            }
            self.acknowledge_task(task_id);
        }
        if !self.claim_merge_toast(task_id, false) {
            return;
        }
        let title = title_of(&reply.task);
        let notice = format_merge_success_toast(&title, reply, &base_branch(&reply.task));
        let variant = match notice.variant {
            NoticeVariant::Success => ToastVariant::Success,
            NoticeVariant::Error => ToastVariant::Error,
            NoticeVariant::Info => ToastVariant::Info,
        };
        self.set_toast(notice.message, variant, false);
    }

    pub fn kept_worktree_note(&self, task: &OrchTask) -> Option<String> {
        task.merged_at.as_deref().filter(|at| !at.is_empty())?;
        let on_disk = task.worktree_path.as_deref().is_some_and(|p| !p.is_empty());
        if !on_disk && task.node_id.is_none() {
            return None;
        }
        let reason = match self.features.review.kept_worktrees.get(&task.id) {
            Some(reported) => reported.clone(),
            None => self
                .features
                .shell
                .recent_events
                .iter()
                .filter(|e| {
                    e.event_type == "task_merge_completed"
                        && e.task_id.as_deref() == Some(task.id.as_str())
                })
                .max_by(|a, b| a.created_at.cmp(&b.created_at))
                .and_then(|e| e.payload.pointer("/merge/worktree_kept")?.as_str())
                .map(str::to_owned),
        }?;
        Some(format!(
            "Worktree kept after the merge: {reason}. Roger will try again."
        ))
    }

    pub(crate) fn review_merge_reported(
        &mut self,
        task_id: &str,
        title: &str,
        merge: OrchTaskMergeResult,
    ) {
        if self.features.shell.loads.is_replaying() {
            return;
        }
        self.features.review.merges_seen += 1;
        self.features
            .review
            .kept_worktrees
            .insert(task_id.to_owned(), merge.worktree_kept.clone());
        if title.is_empty() || !self.claim_merge_toast(task_id, false) {
            return;
        }
        let base = merge.base_branch.clone();
        let reply = OrchTaskMergeResponse {
            merge: Some(merge),
            ..OrchTaskMergeResponse::default()
        };
        let notice = format_merge_success_toast(&strip_status_refs(title), &reply, &base);
        let variant = match notice.variant {
            NoticeVariant::Success => ToastVariant::Success,
            NoticeVariant::Error => ToastVariant::Error,
            NoticeVariant::Info => ToastVariant::Info,
        };
        self.set_toast(notice.message, variant, false);
    }

    pub(crate) fn review_merge_failed(&mut self, task_id: &str, error: &ApiError) {
        let blocker = error.merge_blocker();
        if blocker.is_some() {
            self.block_merge(task_id, blocker.clone());
            self.unacknowledge_task(task_id);
        } else {
            self.pending_effects.push(BackendEffect::RefreshBootstrap);
        }
        let title = self.task_by_id(task_id).map(title_of);
        let title = title.unwrap_or_else(|| task_id.to_string());
        self.say_merge_blocked(task_id, &title, &error.message, blocker.as_ref());
    }

    pub(crate) fn say_merge_blocked(
        &mut self,
        task_id: &str,
        title: &str,
        error: &str,
        blocker: Option<&roger_protocol::MergeBlockerInfo>,
    ) {
        if self.features.shell.loads.is_replaying() || !self.claim_merge_toast(task_id, true) {
            return;
        }
        let base = self.task_by_id(task_id).map(base_branch);
        let base = base.unwrap_or_else(|| "main".to_string());
        let notice = format_merge_blocked_toast(title, error, blocker, &base);
        self.push_toast(
            notice.message,
            ToastVariant::Error,
            false,
            Some(ToastAction {
                label: "Show card".to_string(),
                action: Box::new(UiAction::SelectTask(task_id.to_string())),
            }),
        );
    }
}

fn outcome_source(task: &OrchTask) -> &str {
    match task.latest_summary.trim() {
        "" => task.goal.trim(),
        summary => summary,
    }
}

fn parse_outcome(task: &OrchTask, strip_verification: bool) -> ReviewOutcome {
    format_review_outcome(
        &task.latest_summary,
        Some(&task.goal),
        OutcomeLimits {
            strip_verification,
            ..OutcomeLimits::default()
        },
    )
}

fn merge_body(task: &OrchTask, choice: MergeChoice) -> Option<MergeTaskBody> {
    let strategy = |strategy| MergeTaskBody {
        strategy: Some(strategy),
        ..MergeTaskBody::default()
    };
    let resolve = |after| MergeTaskBody {
        after_resolve: Some(after),
        conflict_files: task
            .merge_blocker
            .iter()
            .flat_map(|blocker| blocker.files.iter().map(|file| file.path.clone()))
            .collect(),
        ..strategy(MergeStrategy::RebaseInThread)
    };
    Some(match choice {
        MergeChoice::Default => return None,
        MergeChoice::ShipNow => MergeTaskBody {
            ship_now: Some(true),
            ..MergeTaskBody::default()
        },
        MergeChoice::StashAndMerge => strategy(MergeStrategy::StashAndMerge),
        MergeChoice::CommitWipAndMerge => strategy(MergeStrategy::CommitWipAndMerge),
        MergeChoice::ResolveAndMerge => resolve(AfterResolve::Merge),
        MergeChoice::ResolveThenReview => resolve(AfterResolve::Review),
        MergeChoice::RetryPush => strategy(MergeStrategy::RetryPush),
        MergeChoice::FixChecks => strategy(MergeStrategy::FixChecks),
        MergeChoice::MergeAnyway => MergeTaskBody {
            override_checks: Some(true),
            ..MergeTaskBody::default()
        },
    })
}
