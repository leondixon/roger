use super::{Lightbox, ProjectForm};
use crate::features::artifacts::documents::PassageQuote;
use crate::features::artifacts::image_compare::ImageCompareState;
use crate::features::artifacts::test_results::TestResultsState;
use crate::features::cards::plan_edit::PlanEdit;
use crate::features::cards::{ApprovalDraft, DecisionDraft};
use crate::features::composer::{DraftExtras, Outgoing, UploadState};
use crate::features::diff::DiffState;
use crate::features::documents::DocumentsState;
use crate::features::inspector::OpenFile;
use crate::logic::threads::navigation_history::NavHistory;
use crate::{AppState, OpenedCard, StickToBottomState};
use roger_core::{
    InspectorAction,    ArtifactViewMode, ArtifactsAction, CanvasMode, CommentFilter, DesignViewport, DocMode,
    FileBackdrop, InlinePlanViewMode, InspectorTab, SearchFilter, SettingsSection, SetupStep,
    SidePlanView, TaskFilter, TextInputTarget, ThreadsDockView, UiAction,
};
use roger_protocol::{ArtifactCommand, OrchLoopConfig, OrchSideChatQuote};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RestartState {
    #[serde(alias = "text")]
    pub unsent: Option<Value>,
    pub screen: Option<Value>,
    pub cards: Option<Value>,
    pub artifacts: Option<Value>,
    pub workspace: Option<Value>,
    pub navigation: Option<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Unsent {
    launcher: String,
    discussion: String,
    settings_search: String,
    fields: HashMap<String, String>,
    chats: HashMap<String, String>,
    threads: HashMap<String, String>,
    cards: HashMap<String, DecisionDraft>,
    approvals: HashMap<String, ApprovalDraft>,
    plan_replies: HashMap<String, String>,
    artifacts: HashMap<String, String>,
    extras: HashMap<String, DraftExtras>,
    queue: Vec<Outgoing>,
    failed: Option<Outgoing>,
    loop_config: Option<OrchLoopConfig>,
    node_id: Option<String>,
    reply_card_id: Option<String>,
    autonomous: bool,
    #[serde(default)]
    turbo: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum SavedTab {
    Known(InspectorTab),
    Retired(String),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Screen {
    canvas_mode: Option<CanvasMode>,
    project: Option<String>,
    card: Option<String>,
    selected_task_id: Option<String>,
    inspector: Option<(String, SavedTab)>,
    artifact: Option<String>,
    settings: Option<SettingsSection>,
    setup: Option<SetupStep>,
    project_editor: Option<(Option<String>, ProjectForm)>,
    standalone: bool,
    standalone_chat: Option<String>,
    linear: bool,
    slack: bool,
    search: Option<String>,
    typing_in: TextInputTarget,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct CardsSnapshot {
    plan_step: usize,
    selected_options: HashMap<String, String>,
    selected_audit_suggestions: Vec<String>,
    audit_target_project_override: Option<String>,
    card_autonomy_overrides: HashMap<String, bool>,
    dismissed_deck_keys: Vec<String>,
    blocked_card_task_id: Option<String>,
    thread_card_task_id: Option<String>,
    opened_card: Option<OpenedCard>,
    decision_discuss_open: bool,
    expanded_previews: HashSet<String>,
    inline_plan_view: HashMap<String, InlinePlanViewMode>,
    expanded_diff_blocks: HashSet<String>,
    open_plan_reply: HashMap<String, String>,
    side_plan: HashMap<String, SidePlanView>,
    plan_edit: Option<PlanEdit>,
    results_picks: HashMap<String, Vec<String>>,
    results_comparing: HashSet<String>,
    active_plan_side_chat: HashMap<String, String>,
    active_artifact_side_chat: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct DesignSnapshot {
    artifact_id: String,
    viewport: DesignViewport,
    annotate: bool,
    live_edit: bool,
    variant: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct ArtifactDocumentSnapshot {
    modes: HashMap<String, DocMode>,
    comments_toggled: HashMap<String, bool>,
    selected_comment: Option<String>,
    comment_filter: CommentFilter,
    quote: Option<PassageQuote>,
    editing_comment: Option<String>,
    side_chat: HashMap<String, String>,
    history_open: HashMap<String, bool>,
    quotes: HashMap<String, Vec<OrchSideChatQuote>>,
    view_base: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct ArtifactsSnapshot {
    rail: bool,
    zoom: Option<u16>,
    artifact_view_mode: ArtifactViewMode,
    design: DesignSnapshot,
    documents: ArtifactDocumentSnapshot,
    image_compare: Option<ImageCompareState>,
    test_results: TestResultsState,
    lightbox: Option<Lightbox>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct OpenFileSnapshot {
    task_id: Option<String>,
    chat_id: Option<String>,
    path: String,
    line: Option<u32>,
    line_end: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct WorkspaceSnapshot {
    open_file: Option<OpenFileSnapshot>,
    steps_open: Option<String>,
    loop_output_open: bool,
    diff: DiffState,
    collapsed_diff_files: Vec<String>,
    guide_focused: Option<(String, String)>,
    guide_unranked_open: bool,
    guide_skip_open: bool,
    impact_selected: Option<String>,
    impact_submodule: Option<String>,
    impact_zoom: Option<u16>,
    files_show_raw: bool,
    files_filter: String,
    files_sort: Option<(usize, bool)>,
    files_backdrop: FileBackdrop,
    files_zoom: Option<u16>,
    documents: DocumentsState,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct NavigationSnapshot {
    history: NavHistory,
    search_filter: Option<SearchFilter>,
    search_active: Option<usize>,
    sidebar_filter: TaskFilter,
    threads_dock_expanded: bool,
    threads_dock_view: ThreadsDockView,
    collapsed_thread_groups: Vec<String>,
    dock_folded: Vec<String>,
    dock_queued_only: bool,
    linear_ready_only: bool,
    linear_search_text: String,
    linear_selected: Option<String>,
    slack_open: Option<String>,
    slack_watch_open: bool,
    orbit_focused_planet: Option<usize>,
    chat_scroll: StickToBottomState,
}

fn encode_section<T: Serialize>(section: &T) -> Option<Value> {
    serde_json::to_value(section).ok()
}

fn decode_section<T: DeserializeOwned>(value: Option<&Value>, section: &str) -> Option<T> {
    let value = value?;
    match serde_json::from_value(value.clone()) {
        Ok(parsed) => Some(parsed),
        Err(error) => {
            tracing::warn!(section, %error, "ignoring incompatible restart state section");
            None
        }
    }
}

impl AppState {
    pub fn restart_state(&mut self) -> RestartState {
        // why: the fields of the open card and thread are only mirrors of these drafts.
        self.store_card_inputs();
        let composer = &self.features.composer;
        let unsent = Unsent {
            launcher: self.composer_text.clone(),
            discussion: self.discuss_input_text.clone(),
            settings_search: if self.settings_search_text.is_empty() {
                self.settings_search.clone()
            } else {
                self.settings_search_text.clone()
            },
            fields: self.features.shell.fields.clone(),
            chats: self.features.chats.drafts.clone(),
            threads: self.features.inspector.drafts.clone(),
            cards: self.features.cards.drafts.clone(),
            approvals: self.features.cards.approvals.clone(),
            plan_replies: self.features.cards.plan_reply_drafts.clone(),
            artifacts: self.features.artifacts.drafts.clone(),
            extras: composer.extras.clone(),
            queue: composer.queue.clone(),
            failed: composer.failed.clone(),
            loop_config: composer.loop_config.clone(),
            node_id: composer.node_id.clone(),
            reply_card_id: composer.reply_card_id.clone(),
            autonomous: self.autonomous_mode,
            turbo: self.turbo_mode,
        };
        let shell = &self.features.shell;
        let screen = Screen {
            canvas_mode: Some(self.canvas_mode),
            project: self.selected_project.clone(),
            card: self
                .deck_cards()
                .get(self.selected_deck_index)
                .map(|card| card.id.clone()),
            selected_task_id: self.selected_task_id.clone(),
            inspector: self
                .inspector_task_id
                .clone()
                .map(|task| (task, SavedTab::Known(self.inspector_tab))),
            artifact: self.features.artifacts.open.clone(),
            settings: self.settings_open.then_some(self.settings_section),
            setup: self.setup_open.then_some(self.setup_step),
            project_editor: shell
                .project_editor
                .clone()
                .map(|id| (id, shell.project_form.clone())),
            standalone: self.features.chats.standalone_open,
            standalone_chat: self.active_standalone_chat_id.clone(),
            linear: self.linear_pane_open,
            slack: self.slack_panel_open,
            search: shell.search.as_ref().map(|search| search.query.clone()),
            typing_in: self.active_input,
        };
        let cards_state = &self.features.cards;
        let cards = CardsSnapshot {
            plan_step: self.plan_step,
            selected_options: self.selected_options.clone(),
            selected_audit_suggestions: self.selected_audit_suggestions.clone(),
            audit_target_project_override: self.audit_target_project_override.clone(),
            card_autonomy_overrides: self.card_autonomy_overrides.clone(),
            dismissed_deck_keys: self.dismissed_deck_keys.clone(),
            blocked_card_task_id: self.blocked_card_task_id.clone(),
            thread_card_task_id: self.thread_card_task_id.clone(),
            opened_card: self.opened_card.clone(),
            decision_discuss_open: self.decision_discuss_open,
            expanded_previews: cards_state.expanded_previews.clone(),
            inline_plan_view: cards_state.inline_plan_view.clone(),
            expanded_diff_blocks: cards_state.expanded_diff_blocks.clone(),
            open_plan_reply: cards_state.open_plan_reply.clone(),
            side_plan: cards_state.side_plan.clone(),
            plan_edit: cards_state.plan_edit.clone(),
            results_picks: cards_state.results.picks.clone(),
            results_comparing: cards_state.results.comparing.clone(),
            active_plan_side_chat: self.features.chats.active_plan_side_chat.clone(),
            active_artifact_side_chat: self.features.chats.active_artifact_side_chat.clone(),
        };
        let artifacts_state = &self.features.artifacts;
        let artifacts = ArtifactsSnapshot {
            rail: artifacts_state.rail,
            zoom: artifacts_state.zoom,
            artifact_view_mode: self.artifact_view_mode,
            design: DesignSnapshot {
                artifact_id: artifacts_state.design.artifact_id.clone(),
                viewport: artifacts_state.design.viewport,
                annotate: artifacts_state.design.annotate,
                live_edit: artifacts_state.design.live_edit,
                variant: artifacts_state.design.variant.clone(),
            },
            documents: ArtifactDocumentSnapshot {
                modes: artifacts_state.documents.modes.clone(),
                comments_toggled: artifacts_state.documents.comments_toggled.clone(),
                selected_comment: artifacts_state.documents.selected_comment.clone(),
                comment_filter: artifacts_state.documents.comment_filter,
                quote: artifacts_state.documents.quote.clone(),
                editing_comment: artifacts_state.documents.editing_comment.clone(),
                side_chat: artifacts_state.documents.side_chat.clone(),
                history_open: artifacts_state.documents.history_open.clone(),
                quotes: artifacts_state.documents.quotes.clone(),
                view_base: artifacts_state.documents.view_base,
            },
            image_compare: artifacts_state.image_compare.clone(),
            test_results: artifacts_state.test_results.clone(),
            lightbox: shell.lightbox.clone(),
        };
        let workspace = WorkspaceSnapshot {
            open_file: self
                .features
                .inspector
                .open_file
                .as_ref()
                .map(|file| OpenFileSnapshot {
                    task_id: file.task_id.clone(),
                    chat_id: file.chat_id.clone(),
                    path: file.path.clone(),
                    line: file.line,
                    line_end: file.line_end,
                }),
            steps_open: self.features.inspector.steps_open.clone(),
            loop_output_open: self.features.inspector.loop_output_open,
            diff: self.features.diff.clone(),
            collapsed_diff_files: self.collapsed_diff_files.clone(),
            guide_focused: self.features.guide.focused.clone(),
            guide_unranked_open: self.guide_unranked_open,
            guide_skip_open: self.guide_skip_open,
            impact_selected: self.features.impact.selected.clone(),
            impact_submodule: self.features.impact.submodule.clone(),
            impact_zoom: self.features.impact.zoom,
            files_show_raw: self.features.files.show_raw,
            files_filter: self.features.files.filter.clone(),
            files_sort: self.features.files.sort,
            files_backdrop: self.features.files.backdrop,
            files_zoom: self.features.files.zoom,
            documents: self.features.documents.clone(),
        };
        let navigation = NavigationSnapshot {
            history: shell.history.clone(),
            search_filter: shell.search.as_ref().map(|search| search.filter),
            search_active: shell.search.as_ref().map(|search| search.active),
            sidebar_filter: self.sidebar_filter,
            threads_dock_expanded: self.threads_dock_expanded,
            threads_dock_view: self.threads_dock_view,
            collapsed_thread_groups: self.collapsed_thread_groups.clone(),
            dock_folded: self.features.dock.folded.clone(),
            dock_queued_only: self.features.dock.queued_only,
            linear_ready_only: self.features.linear.ready_only,
            linear_search_text: self.features.linear.search_text.clone(),
            linear_selected: self.features.linear.selected.clone(),
            slack_open: self.features.slack.open.clone(),
            slack_watch_open: self.features.slack.watch_open,
            orbit_focused_planet: self.orbit_focused_planet,
            chat_scroll: self.chat_scroll.clone(),
        };
        RestartState {
            unsent: encode_section(&unsent),
            screen: encode_section(&screen),
            cards: encode_section(&cards),
            artifacts: encode_section(&artifacts),
            workspace: encode_section(&workspace),
            navigation: encode_section(&navigation),
        }
    }

    pub fn restore_unsent(&mut self, restart: &RestartState) {
        let Some(text) = decode_section::<Unsent>(restart.unsent.as_ref(), "unsent") else {
            return;
        };
        self.composer_text = text.launcher;
        self.discuss_input_text = text.discussion;
        self.settings_search = text.settings_search.clone();
        self.settings_search_text = text.settings_search;
        self.features.shell.fields.extend(text.fields);
        self.features.chats.drafts.extend(text.chats);
        self.features.inspector.drafts.extend(text.threads);
        self.features.cards.drafts.extend(text.cards);
        self.features.cards.approvals.extend(text.approvals);
        self.features
            .cards
            .plan_reply_drafts
            .extend(text.plan_replies);
        self.features.artifacts.drafts.extend(text.artifacts);
        let composer = &mut self.features.composer;
        composer.extras.extend(text.extras);
        // why: the upload ended with the old program; failed files offer to try again.
        for attachment in composer
            .extras
            .values_mut()
            .flat_map(|e| &mut e.attachments)
        {
            if attachment.state == UploadState::Uploading {
                attachment.state = UploadState::Failed("Interrupted by the restart".into());
            }
        }
        composer.queue = text.queue;
        composer.failed = text.failed;
        composer.loop_config = text.loop_config;
        composer.node_id = text.node_id;
        composer.reply_card_id = text.reply_card_id;
        self.autonomous_mode = text.autonomous;
        self.turbo_mode = text.turbo;
        self.bump_rev();
    }

    pub fn restore_screen(&mut self, restart: &RestartState) {
        let mut restored_plan_step = None;
        if let Some(cards) = decode_section::<CardsSnapshot>(restart.cards.as_ref(), "cards") {
            restored_plan_step = Some(cards.plan_step);
            self.plan_step = cards.plan_step;
            self.selected_options = cards.selected_options;
            self.selected_audit_suggestions = cards.selected_audit_suggestions;
            self.audit_target_project_override = cards.audit_target_project_override;
            self.card_autonomy_overrides = cards.card_autonomy_overrides;
            self.dismissed_deck_keys = cards.dismissed_deck_keys;
            self.blocked_card_task_id = cards.blocked_card_task_id;
            self.thread_card_task_id = cards.thread_card_task_id;
            self.opened_card = cards.opened_card;
            self.decision_discuss_open = cards.decision_discuss_open;
            let cards_state = &mut self.features.cards;
            cards_state.expanded_previews = cards.expanded_previews;
            cards_state.inline_plan_view = cards.inline_plan_view;
            cards_state.expanded_diff_blocks = cards.expanded_diff_blocks;
            cards_state.open_plan_reply = cards.open_plan_reply;
            cards_state.side_plan = cards.side_plan;
            cards_state.plan_edit = cards.plan_edit;
            cards_state.results.picks = cards.results_picks;
            cards_state.results.comparing = cards.results_comparing;
            self.features.chats.active_plan_side_chat = cards.active_plan_side_chat;
            self.features.chats.active_artifact_side_chat = cards.active_artifact_side_chat;
        }
        if let Some(screen) = decode_section::<Screen>(restart.screen.as_ref(), "screen") {
            if let Some(mode) = screen.canvas_mode {
                self.canvas_mode = mode;
            }
            self.selected_project = screen.project;
            self.features.chats.standalone_open = screen.standalone;
            let cards = self.deck_cards();
            if let Some(index) = cards
                .iter()
                .position(|c| Some(&c.id) == screen.card.as_ref())
            {
                self.selected_deck_index = index;
            }
            self.selected_task_id = screen
                .selected_task_id
                .filter(|id| self.task_by_id(id).is_some())
                .or_else(|| self.selected_deck_card().map(|c| c.task_id))
                .or_else(|| self.tasks.first().map(|t| t.id.clone()));
            match screen.inspector {
                Some((task_id, tab)) if self.task_by_id(&task_id).is_some() => match tab {
                    SavedTab::Known(tab) => {
                        self.restore_action(UiAction::OpenInspector { task_id, tab });
                    }
                    SavedTab::Retired(_) => self.restore_action(UiAction::OpenThreadCard(task_id)),
                },
                _ => self.restore_action(UiAction::CloseInspector),
            }
            if let Some(section) = screen.settings {
                self.restore_action(UiAction::OpenSettings(section));
            }
            if let Some(step) = screen.setup {
                self.restore_action(UiAction::OpenSetup(step));
            }
            if let Some((id, form)) = screen.project_editor {
                self.features.shell.project_editor = Some(id);
                self.features.shell.project_form = form;
            }
            if let Some(chat_id) = screen.standalone_chat.filter(|_| screen.standalone) {
                self.restore_action(UiAction::SelectStandaloneChat(chat_id));
            }
            if let Some(step) = restored_plan_step {
                self.plan_step = step;
            }
            self.linear_pane_open = screen.linear;
            self.slack_panel_open = screen.slack;
            if let Some(query) = screen.search {
                self.open_search();
                self.set_search_query(query);
            }
            if let Some(artifact_id) = screen.artifact {
                self.restore_action(ArtifactsAction::Open(artifact_id).into());
            }
            self.active_input = screen.typing_in;
        }
        if let Some(artifacts) =
            decode_section::<ArtifactsSnapshot>(restart.artifacts.as_ref(), "artifacts")
        {
            self.artifact_view_mode = artifacts.artifact_view_mode;
            let artifacts_state = &mut self.features.artifacts;
            artifacts_state.rail = artifacts.rail;
            artifacts_state.zoom = artifacts.zoom;
            artifacts_state.design.artifact_id = artifacts.design.artifact_id;
            artifacts_state.design.viewport = artifacts.design.viewport;
            artifacts_state.design.annotate = artifacts.design.annotate;
            artifacts_state.design.live_edit = artifacts.design.live_edit;
            artifacts_state.design.variant = artifacts.design.variant;
            artifacts_state.design.ready = false;
            artifacts_state.documents.modes = artifacts.documents.modes;
            artifacts_state.documents.comments_toggled = artifacts.documents.comments_toggled;
            artifacts_state.documents.selected_comment = artifacts.documents.selected_comment;
            artifacts_state.documents.comment_filter = artifacts.documents.comment_filter;
            artifacts_state.documents.quote = artifacts.documents.quote;
            artifacts_state.documents.editing_comment = artifacts.documents.editing_comment;
            artifacts_state.documents.side_chat = artifacts.documents.side_chat;
            artifacts_state.documents.history_open = artifacts.documents.history_open;
            artifacts_state.documents.quotes = artifacts.documents.quotes;
            artifacts_state.documents.view_base = artifacts.documents.view_base;
            artifacts_state.image_compare = artifacts.image_compare;
            artifacts_state.test_results = artifacts.test_results;
            self.features.shell.lightbox = artifacts.lightbox;
            if self.connection.is_live() {
                let open_id = self.features.artifacts.open.clone();
                let side_chat_artifacts: Vec<String> = self
                    .features
                    .artifacts
                    .documents
                    .side_chat
                    .keys()
                    .filter(|id| open_id.as_deref() != Some(id.as_str()))
                    .cloned()
                    .collect();
                for artifact_id in side_chat_artifacts {
                    self.enqueue(ArtifactCommand::ListSideChats { artifact_id });
                }
            }
        }
        if let Some(workspace) =
            decode_section::<WorkspaceSnapshot>(restart.workspace.as_ref(), "workspace")
        {
            self.features.inspector.open_file = workspace.open_file.map(|file| OpenFile {
                task_id: file.task_id,
                chat_id: file.chat_id,
                path: file.path,
                line: file.line,
                line_end: file.line_end,
                file: None,
            });
            if let Some(file) = &self.features.inspector.open_file {
                self.inspector_task_id.clone_from(&file.task_id);
                let effect = self.read_linked_file();
                self.pending_effects.extend(effect);
            }
            if let Some(task_id) = workspace.steps_open {
                self.restore_action(InspectorAction::OpenSteps(task_id).into());
            }
            self.features.inspector.loop_output_open = workspace.loop_output_open;
            self.features.diff = workspace.diff;
            self.collapsed_diff_files = workspace.collapsed_diff_files;
            self.features.guide.focused = workspace.guide_focused;
            self.guide_unranked_open = workspace.guide_unranked_open;
            self.guide_skip_open = workspace.guide_skip_open;
            self.features.impact.selected = workspace.impact_selected;
            self.features.impact.submodule = workspace.impact_submodule;
            self.features.impact.zoom = workspace.impact_zoom;
            self.features.files.show_raw = workspace.files_show_raw;
            self.features.files.filter = workspace.files_filter;
            self.features.files.sort = workspace.files_sort;
            self.features.files.backdrop = workspace.files_backdrop;
            self.features.files.zoom = workspace.files_zoom;
            self.features.documents = workspace.documents;
        }
        if let Some(nav) =
            decode_section::<NavigationSnapshot>(restart.navigation.as_ref(), "navigation")
        {
            self.features.shell.history = nav.history;
            if let Some(filter) = nav.search_filter {
                self.set_search_filter(filter);
            }
            if let Some(active) = nav.search_active {
                if let Some(search) = &mut self.features.shell.search {
                    search.active = if search.is_empty() {
                        active
                    } else {
                        active.min(search.len() - 1)
                    };
                }
            }
            self.sidebar_filter = nav.sidebar_filter;
            self.threads_dock_expanded = nav.threads_dock_expanded;
            self.threads_dock_view = nav.threads_dock_view;
            self.collapsed_thread_groups = nav.collapsed_thread_groups;
            self.features.dock.folded = nav.dock_folded;
            self.features.dock.queued_only = nav.dock_queued_only;
            self.features.linear.ready_only = nav.linear_ready_only;
            self.features.linear.search_text = nav.linear_search_text;
            self.features.linear.selected = nav.linear_selected;
            self.features.slack.open = nav.slack_open;
            self.features.slack.watch_open = nav.slack_watch_open;
            self.orbit_focused_planet = nav.orbit_focused_planet;
        }
        self.features.cards.viewed_card = None;
        self.card_inputs_for = None;
        self.inspector_input_for = None;
        self.reconcile_card_inputs();
        if self.decision_discuss_open {
            let effect = self.load_discussion();
            self.pending_effects.extend(effect);
        }
        self.drain_queue();
        self.bump_rev();
    }

    pub fn restore_scroll(&mut self, restart: &RestartState) {
        let Some(nav) =
            decode_section::<NavigationSnapshot>(restart.navigation.as_ref(), "navigation")
        else {
            return;
        };
        self.chat_scroll = nav.chat_scroll;
        self.bump_rev();
    }

    fn restore_action(&mut self, action: UiAction) {
        let effect = self.apply_action(action);
        self.pending_effects.extend(effect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::diff::DiffFilter;
    use crate::logic::threads::navigation_history::NavEntry;
    use crate::{BackendEffect, SavedScrollPosition};
    use roger_core::{
        DevBackendState, DevBackendStatus, DevBuildTarget, ImageCompareMode, MdEvent,
    };
    use roger_protocol::Attachment;
    use serde_json::json;

    #[test]
    fn restart_state_full_round_trip_and_scroll_restore() {
        let mut state = AppState::demo();
        let task_id = state.tasks[0].id.clone();

        state.composer_text = "draft launcher text".to_string();
        state.discuss_input_text = "draft discuss".to_string();
        state.autonomous_mode = true;
        state.turbo_mode = true;

        state.selected_project = Some("proj_1".to_string());
        state.inspector_task_id = Some(task_id.clone());
        state.inspector_tab = InspectorTab::Diff;
        state.features.artifacts.open = Some("art_1".to_string());
        state.linear_pane_open = true;
        state.slack_panel_open = true;
        state.open_search();
        state.set_search_query("fix".to_string());
        state.set_search_filter(SearchFilter::Commands);

        state.plan_step = 2;
        state
            .selected_options
            .insert("dec_1".to_string(), "opt_a".to_string());
        state.selected_audit_suggestions = vec!["sug_1".to_string()];
        state.audit_target_project_override = Some("proj_override".to_string());
        state
            .card_autonomy_overrides
            .insert(task_id.clone(), true);
        state.dismissed_deck_keys = vec!["deck_old".to_string()];
        state.blocked_card_task_id = Some("blocked_1".to_string());
        state.decision_discuss_open = true;
        state
            .features
            .cards
            .expanded_previews
            .insert("prev_1".to_string());
        state
            .features
            .cards
            .inline_plan_view
            .insert("dec_1".to_string(), InlinePlanViewMode::Diff);
        state
            .features
            .cards
            .expanded_diff_blocks
            .insert("blk_1".to_string());
        state
            .features
            .cards
            .open_plan_reply
            .insert("dec_1".to_string(), "reply_1".to_string());
        state
            .features
            .cards
            .side_plan
            .insert("dec_1".to_string(), SidePlanView::Draft);
        state.features.cards.plan_edit = Some(PlanEdit {
            decision_id: "dec_1".to_string(),
            artifact_id: "art_1".to_string(),
            preview: true,
        });
        state
            .features
            .cards
            .results
            .picks
            .insert("dec_res".to_string(), vec!["sub_1".to_string()]);
        state
            .features
            .cards
            .results
            .comparing
            .insert("dec_res".to_string());
        state
            .features
            .chats
            .active_plan_side_chat
            .insert("dec_1".to_string(), "psc_1".to_string());
        state
            .features
            .chats
            .active_artifact_side_chat
            .insert("art_1".to_string(), "asc_1".to_string());

        state.features.artifacts.rail = true;
        state.artifact_view_mode = ArtifactViewMode::SplitEdit;
        state.features.artifacts.design.artifact_id = "art_design".to_string();
        state.features.artifacts.design.viewport = DesignViewport::Tablet;
        state.features.artifacts.design.annotate = true;
        state.features.artifacts.design.live_edit = true;
        state.features.artifacts.design.variant = Some("v2".to_string());
        state.features.artifacts.documents.selected_comment = Some("c_1".to_string());
        state.features.artifacts.documents.comment_filter = CommentFilter::Resolved;
        state.features.artifacts.documents.quote = Some(PassageQuote {
            artifact_id: "art_1".to_string(),
            quote: "quoted text".to_string(),
            heading: Some("Intro".to_string()),
        });
        state.features.artifacts.documents.view_base = true;
        state.features.artifacts.image_compare = Some(ImageCompareState {
            before_id: "img_a".to_string(),
            after_id: "img_b".to_string(),
            mode: ImageCompareMode::Slider,
            split: 0.35,
        });
        state.features.shell.lightbox = Lightbox::new(
            vec![Attachment {
                id: "img_1".to_string(),
                original_name: "shot.png".to_string(),
                url: "/media/shot.png".to_string(),
                is_image: true,
                ..Default::default()
            }],
            0,
        );

        state.features.inspector.open_file = Some(OpenFile {
            task_id: Some(task_id.clone()),
            chat_id: None,
            path: "src/main.rs".to_string(),
            line: Some(42),
            line_end: Some(50),
            file: None,
        });
        state.features.inspector.steps_open = Some(task_id.clone());
        state.features.inspector.loop_output_open = true;
        state.features.diff.focused = Some((task_id.clone(), "src/lib.rs".to_string()));
        state.features.diff.tier = 2;
        state.features.diff.wrap = true;
        state.features.diff.filter = Some(DiffFilter {
            task_id: task_id.clone(),
            paths: vec!["src/lib.rs".to_string()],
            label: "Turn 2".to_string(),
        });
        state.collapsed_diff_files = vec!["Cargo.lock".to_string()];
        state.features.guide.focused = Some((task_id.clone(), "hunk_1".to_string()));
        state.guide_unranked_open = true;
        state.guide_skip_open = true;
        state.features.impact.selected = Some("dom_ui".to_string());
        state.features.impact.submodule = Some("sub_nav".to_string());
        state.features.impact.zoom = Some(125);
        state.features.files.show_raw = true;
        state.features.files.filter = "error".to_string();
        state.features.files.sort = Some((1, true));
        state.features.files.backdrop = FileBackdrop::Dark;
        state.features.files.zoom = Some(150);
        let _ = state.apply_documents(roger_core::DocumentsAction::Event {
            document: "doc_1".to_string(),
            task_id: None,
            chat_id: None,
            event: MdEvent::ToggleBlock("block_1".to_string()),
        });

        state.features.shell.history.record(
            NavEntry::Deck {
                card_key: Some("card_a".to_string()),
            },
            &["card_a".to_string()],
        );
        state.sidebar_filter = TaskFilter::NeedsAction;
        state.threads_dock_expanded = false;
        state.threads_dock_view = ThreadsDockView::History;
        state.collapsed_thread_groups = vec!["group_1".to_string()];
        state.features.dock.folded = vec!["fold_1".to_string()];
        state.features.dock.queued_only = true;
        state.features.linear.ready_only = true;
        state.features.linear.search_text = "ENG-42".to_string();
        state.features.linear.selected = Some("ENG-42".to_string());
        state.features.slack.open = Some("slack_1".to_string());
        state.features.slack.watch_open = true;
        state.orbit_focused_planet = Some(1);
        state.chat_scroll.scope_key = Some("sc:chat_1".to_string());
        state.chat_scroll.scroll_top = 420.0;
        state.chat_scroll.pinned = false;
        state.chat_scroll.saved_positions.insert(
            "sc:chat_1".to_string(),
            SavedScrollPosition {
                scroll_top: 420.0,
                pinned: false,
            },
        );

        let snapshot = state.restart_state();
        let serialized = serde_json::to_string(&snapshot).expect("serialize restart state");
        let parsed: RestartState =
            serde_json::from_str(&serialized).expect("deserialize restart state");

        let mut restored = AppState::demo();
        restored.restore_unsent(&parsed);
        restored.restore_screen(&parsed);

        assert_eq!(restored.composer_text, "draft launcher text");
        assert_eq!(restored.discuss_input_text, "draft discuss");
        assert!(restored.autonomous_mode);
        assert!(restored.turbo_mode);

        assert_eq!(restored.selected_project.as_deref(), Some("proj_1"));
        assert_eq!(restored.inspector_task_id.as_deref(), Some(task_id.as_str()));
        assert_eq!(restored.inspector_tab, InspectorTab::Diff);
        assert_eq!(restored.features.artifacts.open.as_deref(), Some("art_1"));
        assert!(restored.linear_pane_open);
        assert!(restored.slack_panel_open);
        assert_eq!(
            restored
                .features
                .shell
                .search
                .as_ref()
                .map(|s| (s.query.as_str(), s.filter)),
            Some(("fix", SearchFilter::Commands))
        );

        assert_eq!(restored.plan_step, 2);
        assert_eq!(
            restored.selected_options.get("dec_1").map(String::as_str),
            Some("opt_a")
        );
        assert_eq!(restored.selected_audit_suggestions, vec!["sug_1"]);
        assert_eq!(
            restored.audit_target_project_override.as_deref(),
            Some("proj_override")
        );
        assert_eq!(restored.card_autonomy_overrides.get(&task_id), Some(&true));
        assert_eq!(restored.dismissed_deck_keys, vec!["deck_old"]);
        assert_eq!(restored.blocked_card_task_id.as_deref(), Some("blocked_1"));
        assert!(restored.decision_discuss_open);
        assert!(restored.features.cards.expanded_previews.contains("prev_1"));
        assert_eq!(
            restored.features.cards.inline_plan_view.get("dec_1"),
            Some(&InlinePlanViewMode::Diff)
        );
        assert!(restored.features.cards.expanded_diff_blocks.contains("blk_1"));
        assert_eq!(
            restored
                .features
                .cards
                .open_plan_reply
                .get("dec_1")
                .map(String::as_str),
            Some("reply_1")
        );
        assert_eq!(
            restored.features.cards.side_plan.get("dec_1"),
            Some(&SidePlanView::Draft)
        );
        assert_eq!(
            restored.features.cards.plan_edit,
            Some(PlanEdit {
                decision_id: "dec_1".to_string(),
                artifact_id: "art_1".to_string(),
                preview: true,
            })
        );
        assert_eq!(
            restored.features.cards.results.picks.get("dec_res"),
            Some(&vec!["sub_1".to_string()])
        );
        assert!(restored.features.cards.results.comparing.contains("dec_res"));
        assert_eq!(
            restored
                .features
                .chats
                .active_plan_side_chat
                .get("dec_1")
                .map(String::as_str),
            Some("psc_1")
        );
        assert_eq!(
            restored
                .features
                .chats
                .active_artifact_side_chat
                .get("art_1")
                .map(String::as_str),
            Some("asc_1")
        );

        assert!(restored.features.artifacts.rail);
        assert_eq!(restored.artifact_view_mode, ArtifactViewMode::SplitEdit);
        assert_eq!(
            restored.features.artifacts.design.viewport,
            DesignViewport::Tablet
        );
        assert!(restored.features.artifacts.design.annotate);
        assert!(restored.features.artifacts.design.live_edit);
        assert_eq!(
            restored.features.artifacts.design.variant.as_deref(),
            Some("v2")
        );
        assert_eq!(
            restored
                .features
                .artifacts
                .documents
                .selected_comment
                .as_deref(),
            Some("c_1")
        );
        assert_eq!(
            restored.features.artifacts.documents.comment_filter,
            CommentFilter::Resolved
        );
        assert!(restored.features.artifacts.documents.view_base);
        assert_eq!(
            restored
                .features
                .artifacts
                .image_compare
                .as_ref()
                .map(|c| (c.mode, c.split)),
            Some((ImageCompareMode::Slider, 0.35))
        );
        assert!(restored.features.shell.lightbox.is_some());

        assert_eq!(
            restored
                .features
                .inspector
                .open_file
                .as_ref()
                .map(|f| (f.path.as_str(), f.line, f.line_end)),
            Some(("src/main.rs", Some(42), Some(50)))
        );
        assert_eq!(restored.features.inspector.steps_open.as_deref(), Some(task_id.as_str()));
        assert!(restored.features.inspector.loop_output_open);
        assert_eq!(restored.features.diff.tier, 2);
        assert!(restored.features.diff.wrap);
        assert!(restored.features.diff.filter.is_some());
        assert_eq!(restored.collapsed_diff_files, vec!["Cargo.lock"]);
        assert_eq!(
            restored.features.guide.focused,
            Some((task_id, "hunk_1".to_string()))
        );
        assert!(restored.guide_unranked_open);
        assert!(restored.guide_skip_open);
        assert_eq!(restored.features.impact.selected.as_deref(), Some("dom_ui"));
        assert_eq!(
            restored.features.impact.submodule.as_deref(),
            Some("sub_nav")
        );
        assert_eq!(restored.features.impact.zoom, Some(125));
        assert!(restored.features.files.show_raw);
        assert_eq!(restored.features.files.filter, "error");
        assert_eq!(restored.features.files.sort, Some((1, true)));
        assert_eq!(restored.features.files.backdrop, FileBackdrop::Dark);
        assert_eq!(restored.features.files.zoom, Some(150));
        assert!(restored
            .features
            .documents
            .view("doc_1")
            .expanded
            .contains("block_1"));

        assert_eq!(restored.features.shell.history.entries().len(), 1);
        assert_eq!(restored.sidebar_filter, TaskFilter::NeedsAction);
        assert!(!restored.threads_dock_expanded);
        assert_eq!(restored.threads_dock_view, ThreadsDockView::History);
        assert_eq!(restored.collapsed_thread_groups, vec!["group_1"]);
        assert_eq!(restored.features.dock.folded, vec!["fold_1"]);
        assert!(restored.features.dock.queued_only);
        assert!(restored.features.linear.ready_only);
        assert_eq!(restored.features.linear.search_text, "ENG-42");
        assert_eq!(restored.features.linear.selected.as_deref(), Some("ENG-42"));
        assert_eq!(restored.features.slack.open.as_deref(), Some("slack_1"));
        assert!(restored.features.slack.watch_open);
        assert_eq!(restored.orbit_focused_planet, Some(1));

        assert_eq!(restored.chat_scroll.scroll_top, 0.0);
        restored.restore_scroll(&parsed);
        assert_eq!(restored.chat_scroll.scope_key.as_deref(), Some("sc:chat_1"));
        assert_eq!(restored.chat_scroll.scroll_top, 420.0);
        assert!(!restored.chat_scroll.pinned);
        assert_eq!(
            restored.chat_scroll.saved_positions.get("sc:chat_1"),
            Some(&SavedScrollPosition {
                scroll_top: 420.0,
                pinned: false,
            })
        );
    }

    #[test]
    fn restart_state_corrupt_section_does_not_break_other_sections() {
        let mut state = AppState::demo();
        state.composer_text = "keep me".to_string();
        state.selected_project = Some("proj_keep".to_string());
        state.plan_step = 3;
        state.features.artifacts.rail = true;
        state.features.impact.zoom = Some(140);
        state.sidebar_filter = TaskFilter::Active;
        state.chat_scroll.scroll_top = 180.0;

        let mut snapshot = state.restart_state();
        snapshot.cards = Some(json!("invalid"));
        let raw = serde_json::to_string(&snapshot).expect("serialize");
        let parsed: RestartState = serde_json::from_str(&raw).expect("deserialize");

        let mut restored = AppState::demo();
        restored.restore_unsent(&parsed);
        restored.restore_screen(&parsed);
        restored.restore_scroll(&parsed);

        assert_eq!(restored.composer_text, "keep me");
        assert_eq!(restored.selected_project.as_deref(), Some("proj_keep"));
        assert_eq!(restored.plan_step, 0);
        assert!(restored.features.artifacts.rail);
        assert_eq!(restored.features.impact.zoom, Some(140));
        assert_eq!(restored.sidebar_filter, TaskFilter::Active);
        assert_eq!(restored.chat_scroll.scroll_top, 180.0);
    }

    #[test]
    fn toggle_dev_auto_sync_updates_status_prefs_and_returns_effect() {
        let mut state = AppState {
            prefs_writable: true,
            ..AppState::default()
        };
        assert!(state.dev_backend_status.auto_sync_enabled);
        assert!(state.prefs.dev_auto_sync_enabled());

        let effect = state.apply_action(UiAction::ToggleDevAutoSync);
        assert_eq!(effect, Some(BackendEffect::SetDevAutoSync(false)));
        assert!(!state.dev_backend_status.auto_sync_enabled);
        assert_eq!(state.prefs.dev_auto_sync, Some(false));
        assert!(!state.prefs.dev_auto_sync_enabled());
        assert!(state.pending_effects.contains(&BackendEffect::SavePrefs));

        state.pending_effects.clear();
        let effect = state.apply_action(UiAction::ToggleDevAutoSync);
        assert_eq!(effect, Some(BackendEffect::SetDevAutoSync(true)));
        assert!(state.dev_backend_status.auto_sync_enabled);
        assert_eq!(state.prefs.dev_auto_sync, Some(true));
        assert!(state.prefs.dev_auto_sync_enabled());
        assert!(state.pending_effects.contains(&BackendEffect::SavePrefs));
    }

    #[test]
    fn reload_dev_backend_allows_waiting_safe_point_and_preserves_auto_sync() {
        let mut state = AppState {
            dev_backend_status: DevBackendStatus {
                enabled: true,
                auto_sync_enabled: false,
                target: DevBuildTarget::App,
                state: DevBackendState::WaitingSafePoint,
                waiting_reason: Some("Typing in composer".to_string()),
                ..DevBackendStatus::default()
            },
            ..AppState::default()
        };

        let effect = state.apply_action(UiAction::ReloadDevBackend);
        assert_eq!(effect, Some(BackendEffect::ReloadDevBackend));
        assert_eq!(state.dev_backend_status.state, DevBackendState::Reloading);
        assert_eq!(state.dev_backend_status.waiting_reason, None);
        assert!(!state.dev_backend_status.auto_sync_enabled);

        assert_eq!(state.apply_action(UiAction::ReloadDevBackend), None);
    }
}
