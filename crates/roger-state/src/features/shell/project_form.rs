use crate::logic::integrations::colors::BOT_SWATCHES;
use crate::logic::threads::ticket_prefix::{
    matching_linear_team_key, normalize_ticket_prefix, suggest_ticket_prefix,
    validate_ticket_prefix,
};
use crate::{AppState, BackendEffect};
use roger_core::{NativeAction, ProjectFormAction};
use roger_protocol::{CreateProjectReq, Project, ProjectCommand, RunCommandSpec, UpdateProjectReq};
use serde::{Deserialize, Serialize};

pub const MAX_RUN_COMMANDS: usize = 8;
pub const PROJECT_FIELD: &str = "project:";
pub const PROJECT_NAME: &str = "project:name";
pub const PROJECT_PREFIX: &str = "project:prefix";
pub const PROJECT_PATH: &str = "project:path";
pub const PROJECT_DESCRIPTION: &str = "project:description";
pub const PROJECT_TEAMS: &str = "project:teams";
const RUN: &str = "run:";
const DEFAULT_COLOR: &str = "#1884fc";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunPart {
    Command,
    Label,
    Folder,
    Url,
}

impl RunPart {
    const ALL: [Self; 4] = [Self::Command, Self::Label, Self::Folder, Self::Url];

    fn name(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::Label => "label",
            Self::Folder => "folder",
            Self::Url => "url",
        }
    }
}

pub fn run_field(key: u32, part: RunPart) -> String {
    format!("{PROJECT_FIELD}{RUN}{key}:{}", part.name())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunCommandDraft {
    // why: a new row has no backend id yet, so the open form names rows by `key`.
    pub key: u32,
    pub id: String,
    pub label: String,
    pub command: String,
    pub cwd_rel: String,
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectValues {
    pub name: String,
    pub ticket_prefix: String,
    pub path: String,
    pub description: String,
    pub linear_team_keys: String,
    pub color: String,
    pub default_use_worktree: bool,
    pub auto_push_on_merge: bool,
    pub run_commands: Vec<RunCommandDraft>,
}

impl ProjectValues {
    fn of(project: Option<&Project>) -> Self {
        let Some(project) = project else {
            return Self {
                color: DEFAULT_COLOR.to_string(),
                default_use_worktree: true,
                auto_push_on_merge: true,
                ..Self::default()
            };
        };
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        Self {
            name: project.name.clone(),
            ticket_prefix: project.ticket_prefix.clone(),
            path: project.path.clone(),
            description: project.description.clone(),
            linear_team_keys: project.linear_team_keys.join(", "),
            color: project.color.clone(),
            default_use_worktree: project.default_use_worktree,
            auto_push_on_merge: project.auto_push_on_merge,
            run_commands: (1..)
                .zip(&project.run_commands)
                .map(|(key, run)| RunCommandDraft {
                    key,
                    id: run.id.clone(),
                    label: run.label.clone(),
                    command: run.command.clone(),
                    cwd_rel: text(&run.cwd_rel),
                    url: text(&run.url),
                })
                .collect(),
        }
    }

    pub fn team_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for part in self
            .linear_team_keys
            .split(|c: char| c == ',' || c.is_whitespace())
        {
            let key = part.trim().to_uppercase();
            if !key.is_empty() && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    fn run_specs(&self) -> Vec<RunCommandSpec> {
        let optional = |text: &str| Some(text.trim().to_string()).filter(|text| !text.is_empty());
        self.run_commands
            .iter()
            .filter(|run| !run.command.trim().is_empty())
            .map(|run| RunCommandSpec {
                id: run.id.clone(),
                label: run.label.trim().to_string(),
                command: run.command.trim().to_string(),
                cwd_rel: optional(&run.cwd_rel),
                url: optional(&run.url),
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectForm {
    // why: the dialog must read the same while it closes, after the editor is gone.
    pub editing: bool,
    pub values: ProjectValues,
    initial: ProjectValues,
    prefix_touched: bool,
    pub expanded: Vec<u32>,
    pub confirming_remove: bool,
    last_run_key: u32,
}

impl ProjectForm {
    pub fn is_dirty(&self) -> bool {
        self.values != self.initial
    }

    fn run_command(&mut self, key: u32) -> Option<&mut RunCommandDraft> {
        self.values.run_commands.iter_mut().find(|r| r.key == key)
    }

    fn type_in_run(&mut self, key: u32, part: RunPart, text: String) {
        let Some(run) = self.run_command(key) else {
            return;
        };
        match part {
            RunPart::Command => run.command = text,
            RunPart::Label => run.label = text,
            RunPart::Folder => run.cwd_rel = text,
            RunPart::Url => run.url = text,
        }
    }
}

impl AppState {
    pub fn edited_project(&self) -> Option<&Project> {
        let id = self.features.shell.project_editor.as_ref()?.as_deref()?;
        self.projects.iter().find(|project| project.id == id)
    }

    fn edited_project_id(&self) -> Option<String> {
        self.features.shell.project_editor.clone()?
    }

    pub(crate) fn open_project_form(&mut self, id: Option<String>) {
        let project = id
            .as_deref()
            .and_then(|id| self.projects.iter().find(|project| project.id == id));
        if id.is_some() && project.is_none() {
            self.set_error_toast_no_autofix("That repository is no longer in Roger");
            return;
        }
        let values = ProjectValues::of(project);
        let is_edit = project.is_some();
        let expanded = values
            .run_commands
            .iter()
            .filter(|run| !run.cwd_rel.trim().is_empty() || !run.url.trim().is_empty())
            .map(|run| run.key)
            .collect();
        self.features.shell.project_form = ProjectForm {
            editing: is_edit,
            last_run_key: values.run_commands.len() as u32,
            initial: values.clone(),
            values,
            prefix_touched: is_edit,
            expanded,
            confirming_remove: false,
        };
        self.features.shell.project_editor = Some(id);
        self.repo_popover_open = false;
        self.repos_popover_open = false;
    }

    pub(crate) fn close_project_form(&mut self) {
        self.features.shell.project_editor = None;
        self.features.shell.project_form.confirming_remove = false;
    }

    pub(crate) fn type_in_project_form(&mut self, field: &str, text: String) {
        if self.features.shell.project_editor.is_none() {
            return;
        }
        let form = &mut self.features.shell.project_form;
        let values = &mut form.values;
        match field {
            "name" => values.name = text,
            "prefix" => {
                form.prefix_touched = true;
                values.ticket_prefix = text
                    .to_uppercase()
                    .chars()
                    .filter(char::is_ascii_alphanumeric)
                    .take(6)
                    .collect();
                return;
            }
            "path" => values.path = text,
            "description" => values.description = text,
            "teams" => values.linear_team_keys = text,
            _ => {
                let Some((key, part)) = field.strip_prefix(RUN).and_then(|f| f.split_once(':'))
                else {
                    return;
                };
                let part = RunPart::ALL.into_iter().find(|p| p.name() == part);
                if let (Ok(key), Some(part)) = (key.parse(), part) {
                    form.type_in_run(key, part, text);
                }
                return;
            }
        }
        if matches!(field, "name" | "teams") {
            self.suggest_project_prefix();
        }
    }

    pub(crate) fn pick_project_folder(&mut self, path: &str) {
        if self.features.shell.project_editor.is_none() {
            return;
        }
        let values = &mut self.features.shell.project_form.values;
        values.path = path.to_string();
        if !values.name.trim().is_empty() {
            return;
        }
        let folder = std::path::Path::new(path).file_name();
        if let Some(name) = folder.map(|name| name.to_string_lossy().into_owned()) {
            values.name = name;
            self.suggest_project_prefix();
        }
    }

    fn suggest_project_prefix(&mut self) {
        let form = &self.features.shell.project_form;
        if self.edited_project_id().is_some() || form.prefix_touched {
            return;
        }
        let name = form.values.name.trim();
        let prefix = if name.is_empty() {
            String::new()
        } else {
            let used: Vec<&str> = self
                .projects
                .iter()
                .map(|project| project.ticket_prefix.as_str())
                .filter(|prefix| !prefix.is_empty())
                .collect();
            let current = form.values.team_keys();
            let avoid: Vec<&str> = current
                .iter()
                .chain(self.linear_team_keys())
                .chain(self.projects.iter().flat_map(|p| &p.linear_team_keys))
                .map(String::as_str)
                .collect();
            suggest_ticket_prefix(name, &used, &avoid)
        };
        self.features.shell.project_form.values.ticket_prefix = prefix;
    }

    fn linear_team_keys(&self) -> &[String] {
        let workspace = self.features.linear.workspace.as_ref();
        workspace.map_or(&[], |workspace| &workspace.team_keys)
    }

    pub fn project_prefix_error(&self) -> Option<String> {
        validate_ticket_prefix(
            &self.features.shell.project_form.values.ticket_prefix,
            &self.projects,
            self.edited_project_id().as_deref(),
        )
    }

    pub fn project_prefix_error_shown(&self) -> Option<String> {
        let form = &self.features.shell.project_form;
        let said = self.edited_project_id().is_some()
            || form.prefix_touched
            || !form.values.ticket_prefix.is_empty();
        self.project_prefix_error().filter(|_| said)
    }

    pub fn project_prefix_clash(&self) -> Option<String> {
        if self.project_prefix_error().is_some() {
            return None;
        }
        let values = &self.features.shell.project_form.values;
        matching_linear_team_key(
            &values.ticket_prefix,
            &self.projects,
            &values.team_keys(),
            self.linear_team_keys(),
        )
    }

    pub fn is_saving_project(&self) -> bool {
        match self.edited_project_id() {
            Some(project_id) => self.is_loading(ProjectCommand::Update {
                project_id,
                body: UpdateProjectReq::default(),
            }),
            None => self.is_loading(ProjectCommand::Create {
                body: CreateProjectReq::default(),
            }),
        }
    }

    pub fn is_removing_project(&self) -> bool {
        self.edited_project_id()
            .is_some_and(|project_id| self.is_loading(ProjectCommand::Delete { project_id }))
    }

    pub fn can_save_project(&self) -> bool {
        !self
            .features
            .shell
            .project_form
            .values
            .name
            .trim()
            .is_empty()
            && self.project_prefix_error().is_none()
            && !self.is_saving_project()
            && !self.is_removing_project()
    }

    pub(crate) fn apply_project_form(
        &mut self,
        action: ProjectFormAction,
    ) -> Option<BackendEffect> {
        self.features.shell.project_editor.as_ref()?;
        let busy = self.is_saving_project() || self.is_removing_project();
        let form = &mut self.features.shell.project_form;
        match action {
            ProjectFormAction::BrowseFolder => {
                return Some(BackendEffect::Native(NativeAction::PickDirectory));
            }
            ProjectFormAction::SetColor(id) => {
                if let Some(swatch) = BOT_SWATCHES.iter().find(|swatch| swatch.id == id) {
                    form.values.color = format!("#{:06x}", swatch.color);
                }
            }
            ProjectFormAction::ToggleWorktree => {
                form.values.default_use_worktree = !form.values.default_use_worktree;
            }
            ProjectFormAction::ToggleAutoPush => {
                form.values.auto_push_on_merge = !form.values.auto_push_on_merge;
            }
            ProjectFormAction::AddCommand => {
                if form.values.run_commands.len() < MAX_RUN_COMMANDS {
                    form.last_run_key += 1;
                    let key = form.last_run_key;
                    form.values.run_commands.push(RunCommandDraft {
                        key,
                        ..RunCommandDraft::default()
                    });
                    return Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
                        id: run_field(key, RunPart::Command),
                    }));
                }
            }
            ProjectFormAction::RemoveCommand(key) => {
                form.values.run_commands.retain(|run| run.key != key);
                form.expanded.retain(|open| *open != key);
            }
            ProjectFormAction::PromoteCommand(key) => {
                let runs = &mut form.values.run_commands;
                let position = runs.iter().position(|run| run.key == key);
                if let Some(at) = position.filter(|at| *at > 0) {
                    runs.swap(at - 1, at);
                }
            }
            ProjectFormAction::ToggleCommandOptions(key) => {
                if form.expanded.contains(&key) {
                    form.expanded.retain(|open| *open != key);
                } else {
                    form.expanded.push(key);
                }
            }
            ProjectFormAction::AskRemove => form.confirming_remove = !busy && form.editing,
            ProjectFormAction::KeepProject => form.confirming_remove = false,
            ProjectFormAction::ConfirmRemove => {
                if busy || !form.confirming_remove {
                    return None;
                }
                let project_id = self.edited_project_id()?;
                return self.send_project(ProjectCommand::Delete { project_id });
            }
            ProjectFormAction::Save => return self.save_project(),
        }
        None
    }

    fn save_project(&mut self) -> Option<BackendEffect> {
        if !self.can_save_project() || self.features.shell.project_form.confirming_remove {
            return None;
        }
        let values = &self.features.shell.project_form.values;
        let name = values.name.trim().to_string();
        let ticket_prefix = normalize_ticket_prefix(&values.ticket_prefix);
        let description = values.description.trim().to_string();
        let path = values.path.trim().to_string();
        let color = values.color.clone();
        let command = match self.edited_project_id() {
            Some(project_id) => ProjectCommand::Update {
                project_id,
                body: UpdateProjectReq {
                    name: Some(name),
                    ticket_prefix: Some(ticket_prefix),
                    description: Some(description),
                    path: Some(path),
                    color: Some(color),
                    default_use_worktree: Some(values.default_use_worktree),
                    auto_push_on_merge: Some(values.auto_push_on_merge),
                    linear_team_keys: Some(values.team_keys()),
                    run_commands: Some(values.run_specs()),
                    ..UpdateProjectReq::default()
                },
            },
            None => ProjectCommand::Create {
                body: CreateProjectReq {
                    name,
                    ticket_prefix: Some(ticket_prefix),
                    description,
                    path: Some(path).filter(|path| !path.is_empty()),
                    color,
                    default_use_worktree: Some(values.default_use_worktree),
                    auto_push_on_merge: Some(values.auto_push_on_merge),
                    linear_team_keys: Some(values.team_keys()),
                    run_commands: Some(values.run_specs()),
                    ..CreateProjectReq::default()
                },
            },
        };
        self.send_project(command)
    }

    fn send_project(&mut self, command: ProjectCommand) -> Option<BackendEffect> {
        if !self.read_only && !self.connection.is_live() {
            self.set_error_toast_no_autofix("Not saved: Roger isn't connected to its backend");
            return None;
        }
        self.request(command)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{NativeEvent, ShellAction, UiAction};

    fn shop() -> Project {
        Project {
            id: "p1".into(),
            name: "Tide Tables".into(),
            path: "/repos/tide".into(),
            ticket_prefix: "TIDE".into(),
            color: "#14c370".into(),
            linear_team_keys: vec!["ENG".into()],
            run_commands: vec![
                RunCommandSpec {
                    id: "web".into(),
                    label: "Web".into(),
                    command: "bun run dev".into(),
                    cwd_rel: Some("apps/web".into()),
                    url: None,
                },
                RunCommandSpec {
                    id: "api".into(),
                    command: "cargo run".into(),
                    ..RunCommandSpec::default()
                },
            ],
            default_use_worktree: false,
            auto_push_on_merge: true,
            ..Project::default()
        }
    }

    fn live() -> AppState {
        let mut state = AppState::demo();
        state.connection = crate::ConnectionStatus::Connected;
        state.projects = vec![shop()];
        state
    }

    fn act(state: &mut AppState, action: ProjectFormAction) -> Option<BackendEffect> {
        state.apply_action(ShellAction::Project(action).into())
    }

    fn open(state: &mut AppState, id: Option<&str>) {
        let open = ShellAction::OpenProjectEditor(id.map(str::to_string));
        state.apply_action(open.into());
    }

    fn typed(state: &mut AppState, id: &str, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: id.into(),
            text: text.into(),
        });
    }

    fn sent(effect: Option<BackendEffect>) -> ProjectCommand {
        let Some(BackendEffect::Api(command)) = effect else {
            panic!("nothing was sent: {effect:?}");
        };
        match *command {
            roger_protocol::ApiCommand::Project(command) => command,
            other => panic!("not a repository command: {other:?}"),
        }
    }

    #[test]
    fn a_new_repository_sends_what_the_form_shows() {
        let mut state = live();
        open(&mut state, None);
        typed(&mut state, PROJECT_NAME, "Harbour Log");
        let values = &state.features.shell.project_form.values;
        assert_eq!(values.ticket_prefix, "HARL");
        typed(&mut state, PROJECT_PATH, " /repos/harbour ");
        typed(&mut state, PROJECT_TEAMS, "ops, OPS web");
        act(&mut state, ProjectFormAction::SetColor("orange".into()));
        act(&mut state, ProjectFormAction::ToggleAutoPush);
        act(&mut state, ProjectFormAction::AddCommand);
        act(&mut state, ProjectFormAction::AddCommand);
        typed(&mut state, &run_field(1, RunPart::Command), " make run ");
        typed(
            &mut state,
            &run_field(1, RunPart::Url),
            "http://localhost:1",
        );

        let ProjectCommand::Create { body } = sent(act(&mut state, ProjectFormAction::Save)) else {
            panic!("not a create");
        };
        assert_eq!(body.name, "Harbour Log");
        assert_eq!(body.path.as_deref(), Some("/repos/harbour"));
        assert_eq!(body.color, "#f9670e");
        assert_eq!(body.default_use_worktree, Some(true));
        assert_eq!(body.auto_push_on_merge, Some(false));
        assert_eq!(body.linear_team_keys.unwrap(), ["OPS", "WEB"]);
        let runs = body.run_commands.unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].command, "make run");
        assert_eq!(runs[0].url.as_deref(), Some("http://localhost:1"));
        assert_eq!(runs[0].cwd_rel, None);
        assert!(state.is_saving_project());
        assert_eq!(act(&mut state, ProjectFormAction::Save), None);
    }

    #[test]
    fn editing_sends_that_repository_with_its_commands_in_their_new_order() {
        let mut state = live();
        open(&mut state, Some("p1"));
        let form = &state.features.shell.project_form;
        assert!(!form.is_dirty());
        assert_eq!(form.expanded, [1]);
        act(&mut state, ProjectFormAction::PromoteCommand(2));
        act(&mut state, ProjectFormAction::ToggleWorktree);
        typed(&mut state, PROJECT_NAME, "Tides");
        assert_eq!(
            state.features.shell.project_form.values.ticket_prefix,
            "TIDE"
        );
        assert!(state.features.shell.project_form.is_dirty());

        let ProjectCommand::Update { project_id, body } =
            sent(act(&mut state, ProjectFormAction::Save))
        else {
            panic!("not an update");
        };
        assert_eq!(project_id, "p1");
        assert_eq!(body.name.as_deref(), Some("Tides"));
        assert_eq!(body.ticket_prefix.as_deref(), Some("TIDE"));
        assert_eq!(body.default_use_worktree, Some(true));
        let ids: Vec<_> = body
            .run_commands
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(ids, ["api", "web"]);
    }

    #[test]
    fn a_prefix_is_checked_and_a_bad_one_cannot_be_saved() {
        let mut state = live();
        open(&mut state, None);
        assert_eq!(state.project_prefix_error_shown(), None);
        typed(&mut state, PROJECT_NAME, "Other");
        typed(&mut state, PROJECT_PREFIX, "ti-de");
        assert_eq!(
            state.features.shell.project_form.values.ticket_prefix,
            "TIDE"
        );
        assert_eq!(
            state.project_prefix_error_shown().as_deref(),
            Some("Already used by Tide Tables.")
        );
        assert_eq!(act(&mut state, ProjectFormAction::Save), None);
        typed(&mut state, PROJECT_PREFIX, "eng");
        assert_eq!(state.project_prefix_clash().as_deref(), Some("ENG"));
        typed(&mut state, PROJECT_NAME, "Renamed");
        assert_eq!(
            state.features.shell.project_form.values.ticket_prefix,
            "ENG"
        );
    }

    #[test]
    fn removing_asks_first_and_removes_only_the_repository_on_screen() {
        let mut state = live();
        open(&mut state, Some("p1"));
        assert_eq!(act(&mut state, ProjectFormAction::ConfirmRemove), None);
        act(&mut state, ProjectFormAction::AskRemove);
        assert!(state.features.shell.project_form.confirming_remove);
        assert_eq!(act(&mut state, ProjectFormAction::Save), None);
        act(&mut state, ProjectFormAction::KeepProject);
        assert_eq!(act(&mut state, ProjectFormAction::ConfirmRemove), None);
        act(&mut state, ProjectFormAction::AskRemove);
        assert_eq!(
            sent(act(&mut state, ProjectFormAction::ConfirmRemove)),
            ProjectCommand::Delete {
                project_id: "p1".into()
            }
        );
        assert!(state.is_removing_project());
        assert_eq!(act(&mut state, ProjectFormAction::ConfirmRemove), None);
    }

    #[test]
    fn a_picked_folder_names_a_new_repository() {
        let mut state = live();
        open(&mut state, None);
        assert_eq!(
            act(&mut state, ProjectFormAction::BrowseFolder),
            Some(BackendEffect::Native(NativeAction::PickDirectory))
        );
        state.apply_native_event(NativeEvent::DirectoryPicked("/repos/harbour-log".into()));
        let values = &state.features.shell.project_form.values;
        assert_eq!(values.path, "/repos/harbour-log");
        assert_eq!(values.name, "harbour-log");
        assert!(!values.ticket_prefix.is_empty());
    }

    #[test]
    fn nothing_is_sent_without_a_backend_or_from_a_closed_dialog() {
        let mut state = AppState::demo();
        assert_eq!(act(&mut state, ProjectFormAction::Save), None);
        open(&mut state, None);
        typed(&mut state, PROJECT_NAME, "Offline");
        assert_eq!(act(&mut state, ProjectFormAction::Save), None);
        assert!(state.status_toast.unwrap().contains("isn't connected"));
    }
}
