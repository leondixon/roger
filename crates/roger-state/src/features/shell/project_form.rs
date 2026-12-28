use crate::events::upsert_by_id;
use crate::logic::integrations::colors::BOT_SWATCHES;
use crate::logic::threads::ticket_prefix::{
    matching_linear_team_key, normalize_ticket_prefix, suggest_ticket_prefix,
    validate_ticket_prefix,
};
use crate::{AppState, BackendEffect};
use roger_core::{NativeAction, ProjectFormAction};
use roger_protocol::{
    AddWorkspaceRepoReq, BaseSyncOutcome, CreateProjectReq, GithubReposResponse, Project,
    ProjectCommand, ProjectOriginStatus, RunCommandSpec, SetProjectOriginReq, UpdateProjectReq,
    UpdateWorkspaceRepoReq,
};
use serde::{Deserialize, Serialize};

pub const MAX_RUN_COMMANDS: usize = 8;
pub const PROJECT_FIELD: &str = "project:";
pub const PROJECT_NAME: &str = "project:name";
pub const PROJECT_PREFIX: &str = "project:prefix";
pub const PROJECT_PATH: &str = "project:path";
pub const PROJECT_DESCRIPTION: &str = "project:description";
pub const PROJECT_TEAMS: &str = "project:teams";
pub const PROJECT_VAULT_KEYS: &str = "project:vault-keys";
pub const PROJECT_VAULT_PROJECT_ID: &str = "project:vault-project-id";
pub const PROJECT_ORIGIN_URL: &str = "project:origin-url";
const RUN: &str = "run:";
const DEFAULT_COLOR: &str = "#1884fc";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BehindOriginPill {
    pub project_id: String,
    pub project_name: String,
    pub behind: u32,
    pub busy: bool,
}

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
    pub default_branch: String,
    pub description: String,
    pub linear_team_keys: String,
    pub vault_secret_keys: String,
    pub vault_project_id: String,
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
            default_branch: text(&project.default_branch),
            description: project.description.clone(),
            linear_team_keys: project.linear_team_keys.join(", "),
            vault_secret_keys: project.vault_secret_keys.join(", "),
            vault_project_id: text(&project.vault_project_id),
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

    pub fn vault_keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = Vec::new();
        for part in self
            .vault_secret_keys
            .split(|c: char| c == ',' || c.is_whitespace())
        {
            let key = part.trim().to_string();
            if !key.is_empty() && !keys.contains(&key) {
                keys.push(key);
            }
        }
        keys
    }

    pub fn vault_project_id_opt(&self) -> Option<String> {
        let trimmed = self.vault_project_id.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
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
    project_id: Option<String>,
    pub values: ProjectValues,
    initial: ProjectValues,
    prefix_touched: bool,
    pub expanded: Vec<u32>,
    pub confirming_remove: bool,
    pub origin_url: String,
    #[serde(skip)]
    pub github_repos: Option<GithubReposResponse>,
    #[serde(skip)]
    pub github_search: String,
    #[serde(skip)]
    pub add_repo_input: String,
    last_run_key: u32,
}

impl ProjectForm {
    pub const GITHUB_SEARCH_FIELD: &'static str = "project:github-search";
    pub const ADD_REPO_FIELD: &'static str = "project:add-repo";
    pub const DEFAULT_BRANCH_FIELD: &'static str = "project:default-branch";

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

    fn form_project_id(&self) -> Option<&str> {
        self.features
            .shell
            .project_editor
            .as_ref()
            .and_then(Option::as_deref)
            .or(self.features.shell.project_form.project_id.as_deref())
    }

    pub(crate) fn open_project_form(&mut self, id: Option<String>) {
        let project = id
            .as_deref()
            .and_then(|id| self.projects.iter().find(|project| project.id == id));
        if id.is_some() && project.is_none() {
            self.set_error_toast_no_autofix("That workspace is no longer in Roger");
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
        let github_repos = self.features.shell.project_form.github_repos.clone();
        self.features.shell.project_form = ProjectForm {
            editing: is_edit,
            project_id: id.clone(),
            last_run_key: values.run_commands.len() as u32,
            initial: values.clone(),
            values,
            prefix_touched: is_edit,
            expanded,
            confirming_remove: false,
            origin_url: String::new(),
            github_repos,
            github_search: String::new(),
            add_repo_input: String::new(),
        };
        self.features.shell.project_editor = Some(id);
        self.repo_popover_open = false;
        self.repos_popover_open = false;
    }

    pub(crate) fn close_project_form(&mut self) {
        self.features.shell.project_editor = None;
        self.features.shell.project_form.confirming_remove = false;
    }

    pub(crate) fn close_project_form_for(&mut self, id: Option<String>) {
        if let Some(id) = id {
            self.features.shell.project_form.project_id = Some(id);
        }
        self.close_project_form();
    }

    pub(crate) fn type_in_project_form(&mut self, field: &str, text: String) {
        if field == "origin-url" {
            self.features.shell.project_form.origin_url = text;
            return;
        }
        if field == "github-search" {
            self.features.shell.project_form.github_search = text;
            return;
        }
        if field == "add-repo" {
            self.features.shell.project_form.add_repo_input = text;
            return;
        }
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
            "default-branch" => values.default_branch = text,
            "description" => values.description = text,
            "teams" => values.linear_team_keys = text,
            "vault-keys" => values.vault_secret_keys = text,
            "vault-project-id" => values.vault_project_id = text,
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
            self.form_project_id(),
        )
    }

    pub fn project_prefix_error_shown(&self) -> Option<String> {
        let form = &self.features.shell.project_form;
        let said = form.editing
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
        let default_branch = values.default_branch.trim().to_string();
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
                    default_branch: Some(default_branch).filter(|b| !b.is_empty()),
                    default_use_worktree: Some(values.default_use_worktree),
                    auto_push_on_merge: Some(values.auto_push_on_merge),
                    linear_team_keys: Some(values.team_keys()),
                    run_commands: Some(values.run_specs()),
                    vault_secret_keys: Some(values.vault_keys()),
                    vault_project_id: Some(values.vault_project_id.trim().to_string()),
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
                    vault_secret_keys: Some(values.vault_keys()),
                    vault_project_id: values.vault_project_id_opt(),
                    ..CreateProjectReq::default()
                },
            },
        };
        self.send_project(command)
    }

    pub fn project_origin_url(&self) -> &str {
        &self.features.shell.project_form.origin_url
    }

    pub fn clear_project_origin_url(&mut self) {
        self.features.shell.project_form.origin_url.clear();
    }

    pub fn project_origin_status(&self, project_id: &str) -> Option<&ProjectOriginStatus> {
        self.project_origin_statuses.get(project_id)
    }

    pub fn is_syncing_project_origin(&self, project_id: &str) -> bool {
        self.is_loading(ProjectCommand::SyncOrigin {
            project_id: project_id.to_string(),
        })
    }

    pub fn is_setting_project_origin(&self, project_id: &str) -> bool {
        self.is_loading(ProjectCommand::SetOrigin {
            project_id: project_id.to_string(),
            body: SetProjectOriginReq {
                origin_url: String::new(),
            },
        })
    }

    pub fn sync_project_origin(&mut self, project_id: impl Into<String>) -> Option<BackendEffect> {
        self.request(ProjectCommand::SyncOrigin {
            project_id: project_id.into(),
        })
    }

    pub fn set_project_origin(&mut self, project_id: impl Into<String>) -> Option<BackendEffect> {
        let origin_url = self.features.shell.project_form.origin_url.trim().to_string();
        if origin_url.is_empty() {
            return None;
        }
        self.request(ProjectCommand::SetOrigin {
            project_id: project_id.into(),
            body: SetProjectOriginReq { origin_url },
        })
    }

    pub fn behind_origin_pill(&self) -> Option<BehindOriginPill> {
        let build = |status: &ProjectOriginStatus| match status.hub {
            BaseSyncOutcome::SkippedDirty { behind } if behind > 0 => {
                let project_name = self
                    .projects
                    .iter()
                    .find(|project| project.id == status.project_id)
                    .map(|project| project.name.clone())
                    .unwrap_or_else(|| status.project_id.clone());
                Some(BehindOriginPill {
                    project_id: status.project_id.clone(),
                    project_name,
                    behind,
                    busy: self.is_syncing_project_origin(&status.project_id),
                })
            }
            _ => None,
        };
        if let Some(selected) = self.selected_project.as_deref() {
            return self.project_origin_statuses.get(selected).and_then(build);
        }
        for project in &self.projects {
            if let Some(pill) = self.project_origin_statuses.get(&project.id).and_then(build) {
                return Some(pill);
            }
        }
        let mut keys: Vec<&String> = self.project_origin_statuses.keys().collect();
        keys.sort();
        keys.into_iter()
            .filter_map(|id| self.project_origin_statuses.get(id))
            .find_map(build)
    }

    fn send_project(&mut self, command: ProjectCommand) -> Option<BackendEffect> {
        if !self.read_only && !self.connection.is_live() {
            self.set_error_toast_no_autofix("Not saved: Roger isn't connected to its backend");
            return None;
        }
        self.request(command)
    }

    pub(crate) fn on_workspace_selector_opened(&mut self) -> Option<BackendEffect> {
        self.features.shell.project_form.github_search.clear();
        self.request(ProjectCommand::GithubRepos {
            q: None,
            refresh: false,
        })
    }

    pub(crate) fn receive_github_repos(&mut self, repos: GithubReposResponse) {
        self.features.shell.project_form.github_repos = Some(repos);
    }

    pub(crate) fn workspace_repos_updated(&mut self, project: Project) {
        self.features.shell.project_form.add_repo_input.clear();
        let name = project.name.clone();
        upsert_by_id(&mut self.projects, project, |p| &p.id);
        self.set_success_toast(format!("Updated workspace \"{name}\""));
    }

    pub fn github_repos(&self) -> Option<&GithubReposResponse> {
        self.features.shell.project_form.github_repos.as_ref()
    }

    pub fn is_loading_github_repos(&self) -> bool {
        self.is_loading(ProjectCommand::GithubRepos {
            q: None,
            refresh: false,
        }) || self.is_loading(ProjectCommand::GithubRepos {
            q: None,
            refresh: true,
        })
    }

    pub fn workspace_search(&self) -> &str {
        &self.features.shell.project_form.github_search
    }

    pub fn workspace_search_github_target(&self) -> Option<String> {
        parse_github_repo(&self.features.shell.project_form.github_search)
    }

    pub fn workspace_add_repo_input(&self) -> &str {
        &self.features.shell.project_form.add_repo_input
    }

    pub fn is_adding_workspace_repo(&self, project_id: &str) -> bool {
        self.is_loading(ProjectCommand::AddRepo {
            project_id: project_id.to_string(),
            body: AddWorkspaceRepoReq::default(),
        })
    }

    pub fn is_updating_workspace_repo(&self, project_id: &str, repo_id: &str) -> bool {
        self.is_loading(ProjectCommand::UpdateRepo {
            project_id: project_id.to_string(),
            repo_id: repo_id.to_string(),
            body: UpdateWorkspaceRepoReq::default(),
        })
    }

    pub fn is_deleting_workspace_repo(&self, project_id: &str, repo_id: &str) -> bool {
        self.is_loading(ProjectCommand::DeleteRepo {
            project_id: project_id.to_string(),
            repo_id: repo_id.to_string(),
        })
    }

    pub fn has_registered_github_repo(&self, name_with_owner: &str) -> bool {
        self.projects.iter().any(|project| {
            project.repos.iter().any(|repo| {
                repo.github_repo
                    .as_deref()
                    .is_some_and(|known| known.eq_ignore_ascii_case(name_with_owner))
            })
        })
    }

    pub fn build_add_repo_req(raw: &str) -> Option<AddWorkspaceRepoReq> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(github) = parse_github_repo(trimmed) {
            Some(AddWorkspaceRepoReq {
                github: Some(github),
                ..AddWorkspaceRepoReq::default()
            })
        } else {
            Some(AddWorkspaceRepoReq {
                path: Some(trimmed.to_string()),
                ..AddWorkspaceRepoReq::default()
            })
        }
    }

    pub fn build_create_github_workspace_req(name_with_owner: &str) -> CreateProjectReq {
        let name = name_with_owner
            .split_once('/')
            .map(|(_, repo)| repo)
            .unwrap_or(name_with_owner)
            .to_string();
        CreateProjectReq {
            name,
            github: Some(name_with_owner.to_string()),
            color: DEFAULT_COLOR.to_string(),
            default_use_worktree: Some(true),
            auto_push_on_merge: Some(true),
            ..CreateProjectReq::default()
        }
    }
}

fn valid_github_segment(seg: &str) -> bool {
    if seg.is_empty() || seg.len() > 100 || seg.starts_with('-') || seg == "." || seg == ".." {
        return false;
    }
    seg.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub fn parse_github_repo(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let rest = if let Some(s) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
        .or_else(|| trimmed.strip_prefix("ssh://git@github.com/"))
        .or_else(|| trimmed.strip_prefix("git@github.com:"))
        .or_else(|| trimmed.strip_prefix("github.com/"))
    {
        s
    } else if trimmed.contains("://") || trimmed.contains('@') || trimmed.contains(':') {
        return None;
    } else {
        trimmed
    };
    let mut parts = rest.split('/');
    let owner = parts.next()?.trim();
    let repo_raw = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let repo = repo_raw.strip_suffix(".git").unwrap_or(repo_raw);
    if !valid_github_segment(owner) || !valid_github_segment(repo) {
        return None;
    }
    Some(format!("{owner}/{repo}"))
}
