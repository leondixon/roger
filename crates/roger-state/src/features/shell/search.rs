use crate::logic::integrations::models::format_compact_task_model_label;
use crate::logic::integrations::shortcuts::format_accelerator;
use crate::logic::threads::assignments::{thread_ticket_id, TicketPrefixes};
use crate::logic::threads::design_canvas::artifact_kind_label;
use crate::logic::threads::status_ref_text::strip_status_refs;
use crate::logic::threads::test_results::TestCaseStatus;
use crate::logic::threads::thread_search::{
    search_threads, RECENT_THREAD_LIMIT, THREAD_RESULT_LIMIT,
};
use crate::logic::threads::thread_status::describe_thread_status;
use crate::logic::threads::threads_hud::format_thread_age;
use crate::{AppState, BackendEffect};
use roger_core::{
    InspectorTab, PaletteCommand, SearchFilter, SearchTarget, SettingsSection, ShellAction,
    ShellCommand, UiAction,
};
use roger_protocol::OrchTask;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Search {
    pub query: String,
    pub filter: SearchFilter,
    pub active: usize,
    pub groups: Vec<SearchGroup>,
    pub counts: Option<(usize, usize)>,
    pointer_on: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchGroup {
    pub label: &'static str,
    pub hits: Vec<SearchHit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub target: SearchTarget,
    pub title: String,
    pub subtitle: String,
    pub shortcut: Option<String>,
    pub thread: Option<Box<ThreadPreview>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThreadPreview {
    pub project: Option<(String, String)>,
    pub ticket: Option<String>,
    pub branch: Option<String>,
    pub model: Option<String>,
    pub status: String,
    pub snippet_label: &'static str,
    pub snippet: String,
}

impl Search {
    pub fn hits(&self) -> impl Iterator<Item = &SearchHit> {
        self.groups.iter().flat_map(|group| &group.hits)
    }

    pub fn len(&self) -> usize {
        self.groups.iter().map(|group| group.hits.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn highlighted(&self) -> Option<&SearchHit> {
        self.hits().nth(self.active)
    }

    pub fn empty_text(&self) -> &'static str {
        match self.filter {
            SearchFilter::Commands => "No matching commands",
            _ if self.query.trim().is_empty() => "No threads yet",
            SearchFilter::Threads => "No matching threads",
            SearchFilter::All => "No matching threads or commands",
        }
    }
}

pub fn search_hit_id(index: usize) -> String {
    format!("search-hit-{index}")
}

impl AppState {
    pub(super) fn open_search(&mut self) {
        self.features.shell.search = Some(Search::default());
        self.refresh_search();
    }

    pub(crate) fn set_search_query(&mut self, query: String) {
        let Some(search) = &mut self.features.shell.search else {
            return;
        };
        if search.query != query {
            search.query = query;
            search.active = 0;
            self.refresh_search();
        }
    }

    pub(super) fn set_search_filter(&mut self, filter: SearchFilter) {
        if let Some(search) = &mut self.features.shell.search {
            search.filter = filter;
            search.active = 0;
            self.refresh_search();
        }
    }

    pub(super) fn cycle_search_filter(&mut self) {
        let Some(search) = &self.features.shell.search else {
            return;
        };
        let at = SearchFilter::ALL
            .iter()
            .position(|filter| *filter == search.filter)
            .unwrap_or_default();
        self.set_search_filter(SearchFilter::ALL[(at + 1) % SearchFilter::ALL.len()]);
    }

    pub(super) fn move_search_highlight(&mut self, step: i32) {
        if let Some(search) = &mut self.features.shell.search {
            let count = search.len() as i32;
            if count > 0 {
                search.active = (search.active as i32 + step).rem_euclid(count) as usize;
                self.reveal_search_highlight();
            }
        }
    }

    pub(super) fn jump_search_highlight(&mut self, last: bool) {
        if let Some(search) = &mut self.features.shell.search {
            search.active = if last {
                search.len().saturating_sub(1)
            } else {
                0
            };
            self.reveal_search_highlight();
        }
    }

    fn reveal_search_highlight(&mut self) {
        if let Some(search) = &self.features.shell.search {
            let id = search_hit_id(search.active);
            self.pending_effects
                .push(BackendEffect::Ui(roger_core::UiCommand::ScrollIntoView {
                    id,
                }));
        }
    }

    pub(super) fn highlight_search(&mut self, index: usize) {
        if let Some(search) = &mut self.features.shell.search {
            search.active = index.min(search.len().saturating_sub(1));
        }
    }

    // why: the highlight follows the pointer only when it moves to another result, so that one
    // resting over the list does not undo the arrow keys.
    pub(super) fn search_pointer_moved(&mut self, under: Option<&str>) -> Option<UiAction> {
        let search = self.features.shell.search.as_mut()?;
        let index = under
            .and_then(|id| id.strip_prefix("search-hit-"))
            .and_then(|index| index.parse().ok());
        if index == search.pointer_on {
            return None;
        }
        search.pointer_on = index;
        index.map(|index| ShellAction::SearchHighlight(index).into())
    }

    pub(super) fn choose_search(&mut self, target: SearchTarget) -> Option<BackendEffect> {
        self.features.shell.search = None;
        let command = match target {
            SearchTarget::Thread(task_id) => {
                return self.apply_action_inner(UiAction::OpenInspector {
                    task_id,
                    tab: InspectorTab::Activity,
                })
            }
            SearchTarget::Command(command) => command,
        };
        match command {
            PaletteCommand::Run(command) => self.perform(command),
            PaletteCommand::NewRequestIn(project) => {
                self.apply_action_inner(UiAction::SelectProject(Some(project)));
                self.perform(ShellCommand::NewRequest)
            }
            PaletteCommand::AddProject => {
                self.apply_action_inner(ShellAction::OpenProjectEditor(None).into())
            }
            PaletteCommand::Shortcuts => {
                self.apply_action_inner(UiAction::OpenSettings(SettingsSection::Shortcuts))
            }
            PaletteCommand::Integrations => {
                self.apply_action_inner(UiAction::OpenSettings(SettingsSection::Integrations))
            }
        }
    }

    pub(crate) fn refresh_search(&mut self) -> bool {
        let Some(search) = &self.features.shell.search else {
            return false;
        };
        let (query, filter) = (search.query.trim().to_string(), search.filter);
        let limit = if query.is_empty() && filter != SearchFilter::Threads {
            RECENT_THREAD_LIMIT
        } else {
            THREAD_RESULT_LIMIT
        };
        let prefixes = self.ticket_prefixes();
        let mut threads = search_threads(&self.tasks, &query, limit, &prefixes);
        let mut artifact_matches: std::collections::HashMap<&str, String> =
            std::collections::HashMap::new();
        if !query.is_empty() && threads.len() < limit {
            let phrase = query.to_lowercase();
            let terms: Vec<&str> = phrase.split_whitespace().collect();
            let mut seen: std::collections::HashSet<&str> =
                threads.iter().map(|t| t.id.as_str()).collect();
            for task in &self.tasks {
                if threads.len() >= limit {
                    break;
                }
                if seen.contains(task.id.as_str()) {
                    continue;
                }
                if let Some(snippet) = self.match_task_artifact(&task.id, &terms) {
                    seen.insert(task.id.as_str());
                    artifact_matches.insert(task.id.as_str(), snippet);
                    threads.push(task);
                }
            }
        }
        let commands = self.palette_commands(&query.to_lowercase());
        let counts = (!query.is_empty()).then_some((threads.len(), commands.len()));
        let mut groups = Vec::new();
        if filter != SearchFilter::Commands && !threads.is_empty() {
            let label = match filter {
                _ if !query.is_empty() => "Threads",
                SearchFilter::Threads => "All threads",
                _ => "Recent threads",
            };
            let hits = threads
                .into_iter()
                .map(|thread| {
                    self.thread_hit(
                        thread,
                        &prefixes,
                        artifact_matches.get(thread.id.as_str()).map(String::as_str),
                    )
                })
                .collect();
            groups.push(SearchGroup { label, hits });
        }
        if filter != SearchFilter::Threads && !commands.is_empty() {
            groups.push(SearchGroup {
                label: "Commands",
                hits: commands,
            });
        }
        let search = self.features.shell.search.as_mut().expect("checked above");
        let changed = search.groups != groups || search.counts != counts;
        search.groups = groups;
        search.counts = counts;
        search.active = search.active.min(search.len().saturating_sub(1));
        changed
    }

    fn match_task_artifact(&self, task_id: &str, terms: &[&str]) -> Option<String> {
        for artifact in self.artifacts.iter().filter(|a| a.task_id == task_id) {
            let title = artifact.title.to_lowercase();
            let kind = artifact_kind_label(&artifact.kind).to_lowercase();
            if artifact.kind == "test_results" {
                let parsed = self.parsed_test_results(artifact);
                let summary = parsed
                    .as_deref()
                    .map(|p| p.pill_summary())
                    .unwrap_or_default();
                let summary_lc = summary.to_lowercase();
                let command_lc = parsed
                    .as_deref()
                    .and_then(|p| p.command.as_deref())
                    .unwrap_or_default()
                    .to_lowercase();
                let matched_basic = terms.iter().all(|term| {
                    title.contains(term)
                        || kind.contains(term)
                        || summary_lc.contains(term)
                        || command_lc.contains(term)
                });
                let matched_case = parsed.as_deref().is_some_and(|p| {
                    p.cases.iter().any(|c| {
                        let name = c.name.to_lowercase();
                        let msg = c.message.as_deref().unwrap_or_default().to_lowercase();
                        let is_fail = c.status == TestCaseStatus::Failed;
                        terms.iter().all(|term| {
                            name.contains(term) || (is_fail && msg.contains(term))
                        })
                    })
                });
                if matched_basic || matched_case {
                    return Some(if summary.is_empty() {
                        artifact.title.clone()
                    } else {
                        format!("{} — {summary}", artifact.title)
                    });
                }
            } else if terms
                .iter()
                .all(|term| title.contains(term) || kind.contains(term))
            {
                return Some(format!(
                    "{}: {}",
                    artifact_kind_label(&artifact.kind),
                    artifact.title
                ));
            }
        }
        None
    }

    fn thread_hit(
        &self,
        thread: &OrchTask,
        prefixes: &TicketPrefixes,
        artifact_snippet: Option<&str>,
    ) -> SearchHit {
        let project = thread
            .project_id
            .as_ref()
            .and_then(|id| self.projects.iter().find(|project| project.id == *id));
        let ticket = thread_ticket_id(thread, prefixes);
        let status = describe_thread_status(thread).label;
        let age = format_thread_age(thread, self.now_ms);
        let name = project.map_or("No project", |project| project.name.as_str());
        let subtitle = [status, name, ticket.as_deref().unwrap_or_default(), &age]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let (snippet_label, snippet) = if let Some(found) = artifact_snippet {
            ("Artifact", found)
        } else if thread.latest_summary.is_empty() {
            ("Goal", thread.goal.as_str())
        } else {
            ("Latest", thread.latest_summary.as_str())
        };
        let models = self.features.settings.models.as_ref();
        SearchHit {
            target: SearchTarget::Thread(thread.id.clone()),
            title: thread.title.clone(),
            subtitle,
            shortcut: None,
            thread: Some(Box::new(ThreadPreview {
                project: project.map(|project| (project.name.clone(), project.color.clone())),
                ticket,
                branch: thread.branch.clone().filter(|branch| !branch.is_empty()),
                model: format_compact_task_model_label(&thread.model, models)
                    .map(|model| model.full_label),
                status: [status, &age]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · "),
                snippet_label,
                snippet: strip_status_refs(snippet).into_owned(),
            })),
        }
    }

    fn palette_commands(&self, query: &str) -> Vec<SearchHit> {
        let run = PaletteCommand::Run;
        let keys = |accelerator| Some(format_accelerator(accelerator, cfg!(target_os = "macos")));
        let mut commands = vec![(
            run(ShellCommand::NewRequest),
            "New request".to_string(),
            "Ask Roger for something".to_string(),
            keys("CommandOrControl+N"),
            "create start thread launcher ask",
        )];
        for project in &self.projects {
            let path = if project.path.is_empty() {
                "Ask Roger for something in this project"
            } else {
                &project.path
            };
            commands.push((
                PaletteCommand::NewRequestIn(project.id.clone()),
                format!("New request in {}", project.name),
                path.to_string(),
                None,
                "create start thread project repo",
            ));
        }
        let fixed = |command, title: &str, description: &str, shortcut, keywords| {
            (
                command,
                title.to_string(),
                description.to_string(),
                shortcut,
                keywords,
            )
        };
        if self.is_roger_replying() {
            commands.push(fixed(
                run(ShellCommand::StopReply),
                "Stop Roger’s reply",
                "Interrupt what Roger is answering now; threads keep going",
                keys("CommandOrControl+."),
                "cancel abort interrupt generation",
            ));
        }
        commands.extend([
            fixed(
                PaletteCommand::AddProject,
                "Add project",
                "Point Roger at another folder",
                None,
                "create new repo folder workspace",
            ),
            fixed(
                run(ShellCommand::ToggleThreads),
                "Toggle threads",
                "Show or hide the threads panel",
                keys("CommandOrControl+\\"),
                "dock panel hide show background",
            ),
            fixed(
                run(ShellCommand::ToggleLinear),
                "Toggle Linear issues",
                "Show or hide the Linear panel",
                keys("CommandOrControl+Shift+\\"),
                "panel hide show",
            ),
            fixed(
                run(ShellCommand::ToggleTheme),
                "Switch theme",
                "Toggle between light and dark",
                None,
                "dark light appearance mode",
            ),
            fixed(
                run(ShellCommand::TogglePerformance),
                "Toggle performance readout",
                "Frame rate, long tasks, CPU and memory. Stays on this computer",
                None,
                "fps gpu speed slow lag stats debug",
            ),
            fixed(
                run(ShellCommand::Settings),
                "Open settings",
                "Preferences, agents and providers",
                keys("CommandOrControl+,"),
                "preferences config options",
            ),
            fixed(
                PaletteCommand::Shortcuts,
                "Keyboard shortcuts",
                "See and change keyboard shortcuts",
                None,
                "settings keys hotkeys keybindings",
            ),
            fixed(
                PaletteCommand::Integrations,
                "Manage integrations",
                "Connect Linear, Slack and other tools",
                None,
                "settings linear slack connect",
            ),
        ]);
        commands
            .into_iter()
            .filter(|(_, title, description, _, keywords)| {
                query.is_empty()
                    || format!("{title} {description} {keywords}")
                        .to_lowercase()
                        .contains(query)
            })
            .map(|(command, title, subtitle, shortcut, _)| SearchHit {
                target: SearchTarget::Command(command),
                title,
                subtitle,
                shortcut,
                thread: None,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ComposerAction, RecordTarget, SettingsAction};
    use crate::features::shell::KeyContext;
    use crate::logic::integrations::shortcuts::{
        KeyPress, ShortcutAction, ShortcutBinding, ShortcutCommand,
    };
    use roger_protocol::Project;

    fn state() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.connection = crate::ConnectionStatus::Connected;
        state.projects = vec![Project {
            id: "p1".into(),
            name: "atlas".into(),
            ticket_prefix: "AT".into(),
            ..Project::default()
        }];
        state.tasks = vec![
            OrchTask {
                id: "a".into(),
                title: "Retry the upload".into(),
                project_id: Some("p1".into()),
                updated_at: "2026-02-01T00:00:00Z".into(),
                latest_summary: "Added a backoff".into(),
                ..OrchTask::default()
            },
            OrchTask {
                id: "b".into(),
                title: "Rename the settings page".into(),
                updated_at: "2026-01-01T00:00:00Z".into(),
                ..OrchTask::default()
            },
        ];
        state
    }

    fn act(state: &mut AppState, action: ShellAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    fn search(state: &AppState) -> &Search {
        state.features.shell.search.as_ref().expect("open")
    }

    fn titles(state: &AppState) -> Vec<&str> {
        search(state).hits().map(|hit| hit.title.as_str()).collect()
    }

    #[test]
    fn it_lists_recent_threads_then_commands_and_filters_as_typed() {
        let mut state = state();
        act(&mut state, ShellAction::OpenSearch);
        let labels: Vec<_> = search(&state).groups.iter().map(|g| g.label).collect();
        assert_eq!(labels, ["Recent threads", "Commands"]);
        assert_eq!(
            titles(&state)[..4],
            [
                "Retry the upload",
                "Rename the settings page",
                "New request",
                "New request in atlas"
            ]
        );
        assert_eq!(search(&state).counts, None);

        state.set_search_query("upload".into());
        assert_eq!(titles(&state), ["Retry the upload"]);
        assert_eq!(search(&state).counts, Some((1, 0)));

        act(&mut state, ShellAction::SearchCycleFilter);
        act(&mut state, ShellAction::SearchCycleFilter);
        assert_eq!(search(&state).filter, SearchFilter::Commands);
        assert!(search(&state).is_empty());
        assert_eq!(search(&state).empty_text(), "No matching commands");
    }

    #[test]
    fn the_highlight_wraps_and_ignores_a_resting_pointer() {
        let mut state = state();
        act(&mut state, ShellAction::OpenSearch);
        let count = search(&state).len();
        act(&mut state, ShellAction::SearchMove(-1));
        assert_eq!(search(&state).active, count - 1);
        act(&mut state, ShellAction::SearchMove(1));
        assert_eq!(search(&state).active, 0);
        let under = Some("search-hit-1");
        assert_eq!(state.hover_actions(under, None).len(), 1);
        assert!(state.hover_actions(under, None).is_empty());
        act(&mut state, ShellAction::SearchJump { last: true });
        assert_eq!(search(&state).active, count - 1);
    }

    #[test]
    fn choosing_a_thread_opens_it_and_a_command_runs_it() {
        let mut state = state();
        act(&mut state, ShellAction::OpenSearch);
        act(&mut state, ShellAction::SearchSubmit);
        assert_eq!(state.inspector_task_id.as_deref(), Some("a"));
        assert!(state.features.shell.search.is_none());

        act(&mut state, ShellAction::OpenSearch);
        let target = SearchTarget::Command(PaletteCommand::NewRequestIn("p1".into()));
        act(&mut state, ShellAction::SearchChoose(target));
        assert_eq!(state.selected_project.as_deref(), Some("p1"));
        assert_eq!(state.inspector_task_id, None);
    }

    fn press(code: &'static str, key: &'static str) -> KeyPress<'static> {
        KeyPress {
            code,
            key,
            ..KeyPress::default()
        }
    }

    fn command(code: &'static str, key: &'static str) -> KeyPress<'static> {
        KeyPress {
            meta: cfg!(target_os = "macos"),
            ctrl: !cfg!(target_os = "macos"),
            ..press(code, key)
        }
    }

    fn run(state: &mut AppState, press: KeyPress) {
        let action = state
            .key_action(&press, KeyContext::default())
            .expect("a shortcut");
        state.apply_action(action);
    }

    #[test]
    fn shortcuts_toggle_search_and_wait_behind_dialogs() {
        let mut state = state();
        run(&mut state, command("KeyK", "k"));
        assert!(state.features.shell.search.is_some());
        run(&mut state, command("Comma", ","));
        assert!(!state.settings_open);
        run(&mut state, command("KeyK", "k"));
        assert!(state.features.shell.search.is_none());
        run(&mut state, command("Comma", ","));
        assert!(state.settings_open);
        run(&mut state, command("KeyK", "k"));
        assert!(state.features.shell.search.is_none());
    }

    #[test]
    fn a_users_own_shortcut_comes_first() {
        use crate::logic::integrations::shortcuts::{
            ShortcutAction, ShortcutBinding, ShortcutCommand,
        };
        let mut state = state();
        state.prefs.shortcuts = vec![ShortcutBinding {
            id: "mine".into(),
            keys: "CommandOrControl+K".into(),
            action: ShortcutAction::Command {
                command: ShortcutCommand::Settings,
            },
            enabled: true,
        }];
        run(&mut state, command("KeyK", "k"));
        assert!(state.settings_open);
    }

    #[test]
    fn arrows_leave_the_deck_alone_while_typing_or_behind_the_inspector() {
        let mut state = state();
        let left = press("ArrowLeft", "");
        assert_eq!(state.key_action(&left, KeyContext::default()), None);
        state.canvas_mode = roger_core::CanvasMode::Cards;
        let typing = KeyContext {
            editing: true,
            in_launcher: false,
            held: false,
            attach: None,
            passage: Vec::new(),
        };
        assert_eq!(state.key_action(&left, typing), None);
        assert_eq!(
            state.key_action(&left, KeyContext::default()),
            Some(UiAction::PrevDeckCard)
        );
        state.inspector_task_id = Some("a".into());
        assert_eq!(state.key_action(&left, KeyContext::default()), None);
    }

    #[test]
    fn brackets_go_back_and_forward() {
        let state = state();
        let mut back = command("BracketLeft", "[");
        back.meta = true;
        back.ctrl = false;
        assert_eq!(
            state.key_action(&back, KeyContext::default()),
            Some(ShellAction::NavigateBack.into())
        );
        let forward = KeyPress {
            alt: true,
            ..press("ArrowRight", "")
        };
        assert_eq!(
            state.key_action(&forward, KeyContext::default()),
            Some(ShellAction::NavigateForward.into())
        );
    }

    #[test]
    fn a_key_being_recorded_is_left_to_the_recorder() {
        let mut state = AppState::demo();
        state.apply_action(ShellAction::Run(ShellCommand::Settings).into());
        state.apply_action(SettingsAction::Record(RecordTarget::NewShortcut).into());
        for (code, key) in [("KeyK", "k"), ("KeyN", "n"), ("Comma", ",")] {
            assert_eq!(state.key_action(&command(code, key), KeyContext::default()), None);
        }
    }

    #[test]
    fn the_panels_attach_and_performance_keys_are_bound() {
        let mut state = state();
        let run = |command| Some(UiAction::from(ShellAction::Run(command)));
        let backslash = command("Backslash", "\\");
        let nothing = KeyContext::default();
        assert_eq!(
            state.key_action(&backslash, nothing.clone()),
            run(ShellCommand::ToggleThreads)
        );
        let shifted = KeyPress {
            shift: true,
            ..command("Backslash", "|")
        };
        assert_eq!(
            state.key_action(&shifted, nothing.clone()),
            run(ShellCommand::ToggleLinear)
        );
        let attach = UiAction::from(ComposerAction::PickFiles {
            draft: "launcher".into(),
        });
        let focused = KeyContext {
            editing: true,
            in_launcher: true,
            held: false,
            attach: Some(attach.clone()),
            passage: Vec::new(),
        };
        assert_eq!(state.key_action(&command("KeyU", "u"), focused), Some(attach));
        assert_eq!(state.key_action(&command("KeyU", "u"), nothing.clone()), None);
        state.prefs.shortcuts = vec![ShortcutBinding {
            id: "mine".into(),
            keys: "CommandOrControl+Shift+P".into(),
            action: ShortcutAction::Command {
                command: ShortcutCommand::TogglePerformance,
            },
            enabled: true,
        }];
        let perf = KeyPress {
            shift: true,
            ..command("KeyP", "p")
        };
        assert_eq!(
            state.key_action(&perf, nothing),
            run(ShellCommand::TogglePerformance)
        );
    }

    #[test]
    fn escape_closes_the_palette_before_anything_under_it() {
        let mut state = state();
        state.inspector_task_id = Some("a".into());
        state.features.shell.search = Some(Search::default());
        state.apply_action(UiAction::CloseOverlay);
        assert!(state.features.shell.search.is_none());
        assert_eq!(state.inspector_task_id.as_deref(), Some("a"));
    }

    #[test]
    fn search_finds_threads_by_test_results_kind_title_and_failing_case() {
        let mut state = state();
        state.artifacts.push(
            serde_json::from_value(serde_json::json!({
                "id": "oart_tr",
                "task_id": "a",
                "kind": "test_results",
                "title": "Basket test suite",
                "content": r#"{"command":"npm test","cases":[{"name":"free_delivery_threshold","status":"failed","message":"expected 2.95"}]}"#
            }))
            .unwrap(),
        );
        state.open_search();
        state.set_search_query("test results".into());
        assert!(state
            .features
            .shell
            .search
            .as_ref()
            .unwrap()
            .hits()
            .any(|h| h.target == SearchTarget::Thread("a".into())));

        state.set_search_query("free_delivery_threshold".into());
        assert!(state
            .features
            .shell
            .search
            .as_ref()
            .unwrap()
            .hits()
            .any(|h| h.target == SearchTarget::Thread("a".into())));
    }
}
