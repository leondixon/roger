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
    ApiKeyAction, InspectorTab, PaletteCommand, SearchFilter, SearchTarget, SettingsSection,
    ShellAction, ShellCommand, UiAction,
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
                if self.opens_paused_card(&task_id) {
                    return self.open_thread_card(task_id);
                }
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
            PaletteCommand::AddApiKey => self.apply_api_key(ApiKeyAction::Open {
                project_id: None,
                key: None,
            }),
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
                PaletteCommand::AddApiKey,
                "Add API key",
                "Save a key to Bitwarden for a project",
                None,
                "secret token credential env bitwarden",
            ),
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
