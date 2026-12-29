use super::checkout_queue::{repo_has_valid_local_checkout, resolve_local_projects_root};
use super::pair_card::UiOnly;
use super::store;
use super::types::OrchEvent;
use crate::coordination::state::{AppState, AuthContext};
use crate::mcp::secrets::write_private;
use crate::mcp::server::protocol::{arg_required_str, arg_str, ToolOutput};
use crate::models::{CreateProjectReq, Project, WorkspaceRepo};
use crate::workspace::gh;
use crate::workspace::project_edits::{self, ProjectEditError};
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path as AxumPath, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use chrono::Utc;
use roger_protocol::{
    AddWorkspaceRepoReq, RepoCardAction, RepoCardConfirmReq, RepoCardStatus, RepoCardWorkspace,
    WorkspaceRepoCard, WorkspaceRepoCardUpdate,
};
use roger_workspace::github::{github_repo_name, parse_github_repo, repo_id_for_github};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;

const MAX_BODY: usize = 64 * 1024;
const CARDS_FILENAME: &str = "workspace_repo_cards.json";
const PICK_WORKSPACE: &str = "Pick a workspace first.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoCardError {
    NotFound(String),
    Invalid(String),
    Conflict(String),
    Failed(String),
}

impl RepoCardError {
    pub fn message(&self) -> &str {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    fn gone() -> Self {
        Self::NotFound("That workspace card has already been closed.".into())
    }
}

impl From<ProjectEditError> for RepoCardError {
    fn from(err: ProjectEditError) -> Self {
        match err {
            ProjectEditError::Invalid(m) => Self::Invalid(m),
            ProjectEditError::NotFound(m) => Self::NotFound(m),
            ProjectEditError::Conflict(m) => Self::Conflict(m),
            ProjectEditError::AlreadyInRoger { .. } => Self::Conflict("Already in Roger".into()),
            ProjectEditError::Internal(m) => Self::Failed(m),
        }
    }
}

impl IntoResponse for RepoCardError {
    fn into_response(self) -> Response {
        let status = match self {
            Self::NotFound(_) => StatusCode::NOT_FOUND,
            Self::Invalid(_) => StatusCode::BAD_REQUEST,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::Failed(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, Json(json!({ "error": self.message() }))).into_response()
    }
}

#[derive(Clone)]
pub struct WorkspaceRepoCards {
    path: Arc<PathBuf>,
    cards: Arc<Mutex<Vec<WorkspaceRepoCard>>>,
}

struct ToolRequest {
    action: RepoCardAction,
    repo: String,
    workspace: Option<String>,
    access: Option<Result<bool, String>>,
    source_task_id: Option<String>,
    source_title: Option<String>,
}

impl WorkspaceRepoCards {
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join(CARDS_FILENAME);
        let cards = load_cards(&path);
        Self {
            path: Arc::new(path),
            cards: Arc::new(Mutex::new(cards)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<WorkspaceRepoCard>> {
        self.cards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn persist(&self, cards: &[WorkspaceRepoCard]) -> Result<(), RepoCardError> {
        let bytes = serde_json::to_vec_pretty(cards)
            .map_err(|e| RepoCardError::Failed(format!("Serialize workspace cards: {e}")))?;
        write_private(&self.path, &bytes).map_err(|e| {
            RepoCardError::Failed(format!("Roger couldn't save the workspace card: {e}"))
        })
    }

    fn publish(state: &AppState, card_id: &str, card: Option<WorkspaceRepoCard>) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::WorkspaceRepoCardUpdated {
                update: WorkspaceRepoCardUpdate {
                    card_id: card_id.to_string(),
                    card: card.map(Box::new),
                },
            },
        );
    }

    pub async fn open_tool(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> ToolOutput {
        match self.open_from_tool(state, auth, args).await {
            Ok(val) => ToolOutput::ok_json(&val),
            Err(err) => ToolOutput::err(err),
        }
    }

    async fn open_from_tool(
        &self,
        state: &AppState,
        auth: &AuthContext,
        args: &Value,
    ) -> Result<Value, String> {
        let action = match arg_required_str(args, &["action"])?.as_str() {
            "add" => RepoCardAction::Add,
            "create" => RepoCardAction::Create,
            "remove" => RepoCardAction::Remove,
            other => {
                return Err(format!(
                    "Unknown action '{other}': use add, create or remove."
                ))
            }
        };
        let raw_repo = arg_required_str(args, &["repo"])?;
        let repo = parse_github_repo(&raw_repo)
            .ok_or_else(|| format!("Invalid GitHub repository '{raw_repo}'"))?;
        let workspace = arg_str(args, "workspace");
        if action == RepoCardAction::Create && workspace.is_none() {
            return Err(
                "Missing required string argument 'workspace' (the new workspace's name)".into(),
            );
        }
        let access = match action {
            RepoCardAction::Remove => None,
            _ => Some(gh::repo_is_private(&repo).await),
        };
        let (source_task_id, source_title) = match auth {
            AuthContext::AgentSession(info) if info.chat_id.starts_with("otask_") => {
                let title = store::get_task(&state.db, &info.chat_id)
                    .ok()
                    .flatten()
                    .map(|t| t.title)
                    .filter(|t| !t.trim().is_empty());
                (Some(info.chat_id.clone()), title)
            }
            _ => (None, None),
        };
        let card = self
            .open_or_update(
                state,
                ToolRequest {
                    action,
                    repo,
                    workspace,
                    access,
                    source_task_id,
                    source_title,
                },
            )
            .map_err(|e| e.message().to_string())?;

        let status = match card.error.as_deref() {
            Some(error) => format!(
                "A workspace card is open for the user, showing a problem: {error} Nothing has changed."
            ),
            None => "A workspace card is open for the user to confirm or cancel. Nothing has changed yet."
                .to_string(),
        };
        Ok(json!({
            "opened": true,
            "card_id": card.id,
            "error": card.error,
            "status": status,
        }))
    }

    fn open_or_update(
        &self,
        state: &AppState,
        req: ToolRequest,
    ) -> Result<WorkspaceRepoCard, RepoCardError> {
        let projects = state.db.list_projects().map_err(RepoCardError::Failed)?;
        let now = Utc::now().to_rfc3339();
        let mut cards = self.lock();
        let existing = cards.iter().position(|c| {
            c.state == RepoCardStatus::Pending
                && c.action == req.action
                && c.repo.eq_ignore_ascii_case(&req.repo)
        });
        let index = match existing {
            Some(index) => index,
            None => {
                cards.push(WorkspaceRepoCard {
                    id: format!("wrepo-{}", Uuid::new_v4()),
                    action: req.action,
                    created_at: now.clone(),
                    ..Default::default()
                });
                cards.len() - 1
            }
        };
        let card = &mut cards[index];
        card.repo = req.repo;
        card.updated_at = now;
        if req.source_task_id.is_some() {
            card.source_task_id = req.source_task_id;
            card.source_title = req.source_title;
        }

        let mut unresolved = None;
        if let Some(query) = req.workspace {
            if req.action == RepoCardAction::Create {
                card.workspace_name = query;
            } else {
                match find_workspace(&projects, &query) {
                    Ok(project) => {
                        card.project_id = Some(project.id.clone());
                        card.workspace_name = project.name.clone();
                    }
                    Err(message) => {
                        card.project_id = None;
                        card.workspace_name = query;
                        unresolved = Some(message);
                    }
                }
            }
        }
        refresh_choices(card, &projects);

        let access_error = match req.access {
            Some(Ok(private)) => {
                card.private = Some(private);
                None
            }
            Some(Err(message)) => {
                card.private = None;
                Some(message)
            }
            None => None,
        };
        card.clone_destination = match req.action {
            RepoCardAction::Remove => None,
            _ if access_error.is_some() => None,
            _ => clone_destination(state, &projects, &card.repo),
        };
        card.error = access_error.or(unresolved).or_else(|| {
            if req.action != RepoCardAction::Create && card.project_id.is_none() {
                (req.action == RepoCardAction::Remove && card.choices.is_empty())
                    .then(|| format!("No workspace contains {}.", card.repo))
            } else {
                check_change(&projects, state, card)
                    .err()
                    .map(|e| e.message().to_string())
            }
        });

        self.persist(&cards)?;
        let out = cards[index].clone();
        Self::publish(state, &out.id, Some(out.clone()));
        Ok(out)
    }

    pub fn list(&self, state: &AppState) -> Result<Vec<WorkspaceRepoCard>, RepoCardError> {
        let projects = state.db.list_projects().map_err(RepoCardError::Failed)?;
        let mut cards = self.lock();
        let mut changed = false;
        for card in cards.iter_mut() {
            if card.state == RepoCardStatus::Done {
                continue;
            }
            let before = card.choices.clone();
            refresh_choices(card, &projects);
            changed |= before != card.choices;
        }
        if changed {
            self.persist(&cards)?;
        }
        Ok(cards.clone())
    }

    pub async fn confirm(
        &self,
        state: &AppState,
        card_id: &str,
        req: RepoCardConfirmReq,
    ) -> Result<WorkspaceRepoCard, RepoCardError> {
        let card = self.begin(state, card_id, req)?;
        let cards = self.clone();
        let state = state.clone();
        // why: a client that disconnects drops the request, which must not leave the card applying.
        tokio::spawn(async move {
            let outcome = apply(&state, &card).await;
            cards.finish(&state, &card.id, outcome)
        })
        .await
        .map_err(|e| RepoCardError::Failed(format!("Applying the change failed: {e}")))?
    }

    fn begin(
        &self,
        state: &AppState,
        card_id: &str,
        req: RepoCardConfirmReq,
    ) -> Result<WorkspaceRepoCard, RepoCardError> {
        let projects = state.db.list_projects().map_err(RepoCardError::Failed)?;
        let mut cards = self.lock();
        let index = cards
            .iter()
            .position(|c| c.id == card_id)
            .ok_or_else(RepoCardError::gone)?;
        match cards[index].state {
            RepoCardStatus::Applying => {
                return Err(RepoCardError::Conflict(
                    "This change is already being applied.".into(),
                ));
            }
            RepoCardStatus::Done => {
                return Err(RepoCardError::Conflict(
                    "This change has already been applied.".into(),
                ));
            }
            _ => {}
        }
        let mut card = cards[index].clone();
        if card.action == RepoCardAction::Create {
            if let Some(name) = req.name {
                card.workspace_name = name.trim().to_string();
            }
        } else if let Some(project_id) = req.project_id {
            card.workspace_name = projects
                .iter()
                .find(|p| p.id == project_id)
                .map(|p| p.name.clone())
                .unwrap_or_default();
            card.project_id = Some(project_id);
        }
        card.state = RepoCardStatus::Applying;
        card.error = None;
        card.updated_at = Utc::now().to_rfc3339();
        let previous = std::mem::replace(&mut cards[index], card.clone());
        if let Err(e) = self.persist(&cards) {
            cards[index] = previous;
            return Err(e);
        }
        Self::publish(state, card_id, Some(card.clone()));
        Ok(card)
    }

    fn finish(
        &self,
        state: &AppState,
        card_id: &str,
        outcome: Result<Option<bool>, RepoCardError>,
    ) -> Result<WorkspaceRepoCard, RepoCardError> {
        let mut cards = self.lock();
        let index = cards
            .iter()
            .position(|c| c.id == card_id)
            .ok_or_else(RepoCardError::gone)?;
        let card = &mut cards[index];
        card.updated_at = Utc::now().to_rfc3339();
        let failure = match outcome {
            Ok(private) => {
                card.state = RepoCardStatus::Done;
                card.private = private.or(card.private);
                None
            }
            Err(e) => {
                card.state = RepoCardStatus::Pending;
                card.error = Some(e.message().to_string());
                Some(e)
            }
        };
        let out = card.clone();
        let saved = self.persist(&cards);
        Self::publish(state, card_id, Some(out.clone()));
        match failure {
            Some(e) => Err(e),
            None => saved.map(|()| out),
        }
    }

    pub fn dismiss(&self, state: &AppState, card_id: &str) -> Result<(), RepoCardError> {
        let mut cards = self.lock();
        if cards
            .iter()
            .any(|c| c.id == card_id && c.state == RepoCardStatus::Applying)
        {
            return Err(RepoCardError::Conflict(
                "This change is being applied and can't be cancelled.".into(),
            ));
        }
        cards.retain(|c| c.id != card_id);
        self.persist(&cards)?;
        Self::publish(state, card_id, None);
        Ok(())
    }
}

async fn apply(state: &AppState, card: &WorkspaceRepoCard) -> Result<Option<bool>, RepoCardError> {
    let projects = state.db.list_projects().map_err(RepoCardError::Failed)?;
    check_change(&projects, state, card)?;
    let private = match card.action {
        RepoCardAction::Remove => None,
        _ => Some(
            gh::repo_is_private(&card.repo)
                .await
                .map_err(RepoCardError::Invalid)?,
        ),
    };
    let path = existing_local_path(&projects, &card.repo);
    match card.action {
        RepoCardAction::Add => {
            let project_id = target_id(card)?;
            project_edits::add_workspace_repo(
                &state.db,
                &state.events,
                project_id,
                AddWorkspaceRepoReq {
                    github: Some(card.repo.clone()),
                    path,
                    ..Default::default()
                },
            )?;
        }
        RepoCardAction::Create => {
            let req = CreateProjectReq {
                name: card.workspace_name.clone(),
                github: Some(card.repo.clone()),
                path,
                ..Default::default()
            };
            project_edits::create_project(&state.db, &state.events, req).map_err(|e| match e {
                ProjectEditError::AlreadyInRoger { project_id } => {
                    let name = state.db.get_project(&project_id).ok().flatten();
                    already_in_roger(&card.repo, name.as_ref().map(|p| p.name.as_str()))
                }
                other => other.into(),
            })?;
        }
        RepoCardAction::Remove => {
            let project_id = target_id(card)?;
            let repo_id = projects
                .iter()
                .find(|p| p.id == project_id)
                .and_then(|p| workspace_repo(p, &card.repo))
                .map(|r| r.repo_id.clone())
                .ok_or_else(|| not_in_workspace(card))?;
            project_edits::delete_workspace_repo(&state.db, project_id, &repo_id)?;
        }
    }
    Ok(private)
}

fn check_change(
    projects: &[Project],
    state: &AppState,
    card: &WorkspaceRepoCard,
) -> Result<(), RepoCardError> {
    if card.action == RepoCardAction::Create {
        let name = card.workspace_name.trim();
        if name.is_empty() {
            return Err(RepoCardError::Invalid("Workspace name is required.".into()));
        }
        if let Some(existing) = state
            .db
            .find_single_repo_project_by_github(&card.repo)
            .map_err(RepoCardError::Failed)?
        {
            return Err(already_in_roger(&card.repo, Some(&existing.name)));
        }
        if projects.iter().any(|p| same_name(&p.name, name)) {
            return Err(RepoCardError::Conflict(format!(
                "A workspace named \"{name}\" already exists."
            )));
        }
        return Ok(());
    }
    let project_id = target_id(card)?;
    let project = projects
        .iter()
        .find(|p| p.id == project_id)
        .ok_or_else(|| RepoCardError::NotFound("That workspace no longer exists.".into()))?;
    let held = workspace_repo(project, &card.repo).is_some();
    match card.action {
        RepoCardAction::Add if held => Err(RepoCardError::Conflict(format!(
            "{} is already in the workspace \"{}\".",
            card.repo, project.name
        ))),
        RepoCardAction::Remove if !held => Err(not_in_workspace(card)),
        _ => Ok(()),
    }
}

fn target_id(card: &WorkspaceRepoCard) -> Result<&str, RepoCardError> {
    card.project_id
        .as_deref()
        .ok_or_else(|| RepoCardError::Invalid(PICK_WORKSPACE.into()))
}

fn not_in_workspace(card: &WorkspaceRepoCard) -> RepoCardError {
    RepoCardError::NotFound(format!(
        "{} isn't in the workspace \"{}\".",
        card.repo, card.workspace_name
    ))
}

fn already_in_roger(repo: &str, workspace: Option<&str>) -> RepoCardError {
    let place = workspace
        .map(|name| format!(" as the workspace \"{name}\""))
        .unwrap_or_default();
    RepoCardError::Conflict(format!("{repo} is already in Roger{place}."))
}

fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn find_workspace<'a>(projects: &'a [Project], query: &str) -> Result<&'a Project, String> {
    if let Some(project) = projects.iter().find(|p| p.id == query) {
        return Ok(project);
    }
    let mut named = projects.iter().filter(|p| same_name(&p.name, query));
    match (named.next(), named.next()) {
        (Some(project), None) => Ok(project),
        (Some(_), Some(_)) => Err(format!(
            "More than one workspace is called \"{query}\". Pick one on the card."
        )),
        (None, _) => Err(format!("There's no workspace called \"{query}\".")),
    }
}

fn workspace_repo<'a>(project: &'a Project, repo: &str) -> Option<&'a WorkspaceRepo> {
    let repo_id = repo_id_for_github(repo);
    project.repos.iter().find(|r| {
        r.repo_id == repo_id
            || r.github_repo
                .as_deref()
                .is_some_and(|gh| gh.eq_ignore_ascii_case(repo))
    })
}

fn refresh_choices(card: &mut WorkspaceRepoCard, projects: &[Project]) {
    card.choices = projects
        .iter()
        .filter(|p| match card.action {
            RepoCardAction::Add => true,
            RepoCardAction::Create => false,
            RepoCardAction::Remove => workspace_repo(p, &card.repo).is_some(),
        })
        .map(|p| RepoCardWorkspace {
            project_id: p.id.clone(),
            name: p.name.clone(),
        })
        .collect();
}

fn existing_local_path(projects: &[Project], repo: &str) -> Option<String> {
    projects
        .iter()
        .filter_map(|p| workspace_repo(p, repo))
        .find(|r| repo_has_valid_local_checkout(r) && Path::new(r.path.trim()).is_absolute())
        .map(|r| r.path.trim().to_string())
}

fn clone_destination(state: &AppState, projects: &[Project], repo: &str) -> Option<String> {
    existing_local_path(projects, repo).or_else(|| {
        let root = resolve_local_projects_root(state).ok()?;
        let name = github_repo_name(repo)?;
        Some(root.join(name).to_string_lossy().into_owned())
    })
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/workspace-repo-cards", get(list_cards))
        .route("/api/workspace-repo-cards/{id}/confirm", post(confirm_card))
        .route("/api/workspace-repo-cards/{id}/dismiss", post(dismiss_card))
        .layer(DefaultBodyLimit::max(MAX_BODY))
}

fn respond<T: serde::Serialize>(result: Result<T, RepoCardError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => e.into_response(),
    }
}

async fn list_cards(_: UiOnly, State(state): State<AppState>) -> Response {
    respond(state.workspace_repo_cards.list(&state))
}

async fn confirm_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
    body: Bytes,
) -> Response {
    let req = if body.is_empty() {
        Ok(RepoCardConfirmReq::default())
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| RepoCardError::Invalid("Roger couldn't read that request.".into()))
    };
    respond(match req {
        Ok(req) => state.workspace_repo_cards.confirm(&state, &id, req).await,
        Err(e) => Err(e),
    })
}

async fn dismiss_card(
    _: UiOnly,
    State(state): State<AppState>,
    AxumPath(id): AxumPath<String>,
) -> Response {
    respond(
        state
            .workspace_repo_cards
            .dismiss(&state, &id)
            .map(|()| json!({ "dismissed": true })),
    )
}

fn load_cards(path: &Path) -> Vec<WorkspaceRepoCard> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut cards: Vec<WorkspaceRepoCard> = serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!(
            "[workspace-repo-card] ignoring unreadable {}: {e}",
            path.display()
        );
        Vec::new()
    });
    for card in &mut cards {
        if card.state == RepoCardStatus::Applying {
            card.state = RepoCardStatus::Pending;
        }
    }
    cards
}
