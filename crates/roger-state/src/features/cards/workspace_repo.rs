use crate::events::upsert_by_id;
use crate::{AppState, BackendEffect};
use roger_core::WorkspaceRepoCardAction;
use roger_protocol::{
    ProjectCommand, RepoCardAction, RepoCardConfirmReq, RepoCardStatus, RepoCardWorkspace,
    WorkspaceRepoCard,
};
use std::collections::HashMap;

const FIELD_PREFIX: &str = "workspace-repo:";

pub fn workspace_repo_name_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:name")
}

#[derive(Debug, Clone, Default)]
pub struct WorkspaceRepoCards {
    cards: Vec<WorkspaceRepoCard>,
    drafts: HashMap<String, Draft>,
}

#[derive(Debug, Clone, Default)]
struct Draft {
    name: Option<String>,
    project_id: Option<String>,
    error: Option<String>,
    sent: Option<ProjectCommand>,
}

fn card_of(command: &ProjectCommand) -> Option<&str> {
    match command {
        ProjectCommand::ConfirmRepoCard { id, .. } | ProjectCommand::DismissRepoCard { id } => {
            Some(id)
        }
        _ => None,
    }
}

impl AppState {
    pub fn workspace_repo_cards(&self) -> &[WorkspaceRepoCard] {
        &self.features.cards.workspace_repo.cards
    }

    pub fn workspace_repo_card(&self, id: &str) -> Option<&WorkspaceRepoCard> {
        self.workspace_repo_cards()
            .iter()
            .find(|card| card.id == id)
    }

    fn workspace_repo_draft(&self, id: &str) -> Option<&Draft> {
        self.features.cards.workspace_repo.drafts.get(id)
    }

    fn workspace_repo_edit(&mut self, id: &str) -> &mut Draft {
        self.features
            .cards
            .workspace_repo
            .drafts
            .entry(id.to_string())
            .or_default()
    }

    pub fn workspace_repo_name<'a>(&'a self, card: &'a WorkspaceRepoCard) -> &'a str {
        self.workspace_repo_draft(&card.id)
            .and_then(|draft| draft.name.as_deref())
            .unwrap_or(&card.workspace_name)
    }

    pub fn workspace_repo_choice<'a>(
        &self,
        card: &'a WorkspaceRepoCard,
    ) -> Option<&'a RepoCardWorkspace> {
        let picked = self
            .workspace_repo_draft(&card.id)
            .and_then(|draft| draft.project_id.as_deref())
            .or(card.project_id.as_deref())?;
        card.choices
            .iter()
            .find(|choice| choice.project_id == picked)
    }

    pub fn workspace_repo_busy(&self, card_id: &str) -> Option<&ProjectCommand> {
        let sent = self.workspace_repo_draft(card_id)?.sent.as_ref()?;
        self.is_loading(sent.clone()).then_some(sent)
    }

    pub fn workspace_repo_error<'a>(&'a self, card: &'a WorkspaceRepoCard) -> Option<&'a str> {
        if card.state == RepoCardStatus::Done {
            return None;
        }
        self.workspace_repo_draft(&card.id)
            .and_then(|draft| draft.error.as_deref())
            .or(card.error.as_deref())
            .filter(|error| !error.is_empty())
    }

    /// why: another client may have confirmed with a choice that only the card carries.
    pub fn workspace_repo_target<'a>(&'a self, card: &'a WorkspaceRepoCard) -> &'a str {
        let sent =
            self.workspace_repo_draft(&card.id)
                .and_then(|draft| match draft.sent.as_ref()? {
                    ProjectCommand::ConfirmRepoCard { body, .. } => Some(body),
                    _ => None,
                });
        if card.action == RepoCardAction::Create {
            return sent
                .and_then(|body| body.name.as_deref())
                .unwrap_or(&card.workspace_name);
        }
        sent.and_then(|body| body.project_id.as_deref())
            .or(card.project_id.as_deref())
            .and_then(|id| card.choices.iter().find(|choice| choice.project_id == id))
            .map_or(card.workspace_name.as_str(), |choice| choice.name.as_str())
    }

    fn workspace_repo_body(&self, card: &WorkspaceRepoCard) -> Option<RepoCardConfirmReq> {
        match card.action {
            RepoCardAction::Create => {
                let name = self.workspace_repo_name(card).trim();
                (!name.is_empty()).then(|| RepoCardConfirmReq {
                    project_id: None,
                    name: Some(name.to_string()),
                })
            }
            RepoCardAction::Add | RepoCardAction::Remove => {
                self.workspace_repo_choice(card)
                    .map(|choice| RepoCardConfirmReq {
                        project_id: Some(choice.project_id.clone()),
                        name: None,
                    })
            }
        }
    }

    pub fn workspace_repo_can_confirm(&self, card: &WorkspaceRepoCard) -> bool {
        card.state == RepoCardStatus::Pending
            && self.workspace_repo_busy(&card.id).is_none()
            && self.workspace_repo_body(card).is_some()
    }

    pub(crate) fn type_in_workspace_repo_field(&mut self, field: &str, text: &str) -> bool {
        let Some(card_id) = field
            .strip_prefix(FIELD_PREFIX)
            .and_then(|rest| rest.strip_suffix(":name"))
        else {
            return false;
        };
        let draft = self.workspace_repo_edit(card_id);
        draft.name = Some(text.to_string());
        draft.error = None;
        true
    }

    pub(crate) fn receive_workspace_repo_card(&mut self, card: WorkspaceRepoCard) {
        let newly_done = card.state == RepoCardStatus::Done
            && self
                .workspace_repo_card(&card.id)
                .is_none_or(|known| known.state != RepoCardStatus::Done);
        upsert_by_id(&mut self.features.cards.workspace_repo.cards, card, |c| {
            &c.id
        });
        // why: the backend broadcasts no project changes to clients.
        if newly_done {
            self.enqueue(ProjectCommand::List {});
        }
    }

    pub(crate) fn replace_workspace_repo_cards(&mut self, cards: Vec<WorkspaceRepoCard>) {
        let state = &mut self.features.cards.workspace_repo;
        state
            .drafts
            .retain(|id, _| cards.iter().any(|card| card.id == *id));
        state.cards = cards;
    }

    pub(crate) fn forget_workspace_repo_card(&mut self, id: &str) {
        let state = &mut self.features.cards.workspace_repo;
        state.cards.retain(|card| card.id != id);
        state.drafts.remove(id);
    }

    fn workspace_repo_send(
        &mut self,
        card_id: &str,
        command: ProjectCommand,
    ) -> Option<BackendEffect> {
        let effect = self.request(command.clone())?;
        let draft = self.workspace_repo_edit(card_id);
        draft.sent = Some(command);
        draft.error = None;
        Some(effect)
    }

    pub(crate) fn apply_workspace_repo_card(
        &mut self,
        card_id: &str,
        action: WorkspaceRepoCardAction,
    ) -> Option<BackendEffect> {
        let card = self.workspace_repo_card(card_id)?.clone();
        let id = card.id.clone();
        match action {
            WorkspaceRepoCardAction::Dismiss => {
                if self.workspace_repo_busy(&id).is_some() || card.state == RepoCardStatus::Applying
                {
                    return None;
                }
                self.workspace_repo_send(&id, ProjectCommand::DismissRepoCard { id: id.clone() })
            }
            WorkspaceRepoCardAction::Confirm => {
                if !self.workspace_repo_can_confirm(&card) {
                    return None;
                }
                let body = self.workspace_repo_body(&card)?;
                self.workspace_repo_send(
                    &id,
                    ProjectCommand::ConfirmRepoCard {
                        id: id.clone(),
                        body,
                    },
                )
            }
            WorkspaceRepoCardAction::PickWorkspace(project_id) => {
                let draft = self.workspace_repo_edit(&id);
                draft.project_id = Some(project_id);
                draft.error = None;
                None
            }
        }
    }

    pub(crate) fn workspace_repo_failed(
        &mut self,
        command: &ProjectCommand,
        message: &str,
    ) -> bool {
        let Some(id) = card_of(command).map(str::to_string) else {
            return false;
        };
        if self.workspace_repo_card(&id).is_none() {
            return false;
        }
        let draft = self.workspace_repo_edit(&id);
        draft.error = Some(message.to_string());
        draft.sent = None;
        true
    }
}
