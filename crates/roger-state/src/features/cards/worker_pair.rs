use crate::{AppState, BackendEffect};
use roger_core::WorkerPairCardAction;
use roger_protocol::{
    WorkerCommand, WorkerPairCard, WorkerPairCardStatus, WorkerPairProbeReq, WorkerPairProbeState,
    WorkerPairSubmitReq,
};
use std::collections::{BTreeMap, HashMap};

const FIELD_PREFIX: &str = "worker-pair:";
const NAME: &str = "name";
const URL: &str = "url";
const TOKEN: &str = "token";
const PROJECTS_ROOT: &str = "projects_root";
pub const DEFAULT_WORKER_PROJECTS_ROOT: &str = "~/coding";

pub fn worker_pair_name_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{NAME}")
}

pub fn worker_pair_url_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{URL}")
}

pub fn worker_pair_token_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{TOKEN}")
}

pub fn worker_pair_projects_root_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{PROJECTS_ROOT}")
}

#[derive(Clone, Default)]
struct Typed(BTreeMap<(String, String), String>);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Typed({} fields)", self.0.len())
    }
}

#[derive(Debug, Clone, Default)]
pub struct WorkerPairCards {
    drafts: HashMap<String, WorkerPairCardDraft>,
    typed: Typed,
}

#[derive(Debug, Clone, Default)]
pub struct WorkerPairCardDraft {
    pub auto_sync_override: Option<bool>,
    pub replacing_token: bool,
    pub error: Option<String>,
    sent: Option<WorkerCommand>,
}

fn sanitize_command(command: &WorkerCommand) -> WorkerCommand {
    let mut kept = command.clone();
    match &mut kept {
        WorkerCommand::ProbePairCard { body, .. } => body.pairing_token = None,
        WorkerCommand::SubmitPairCard { body, .. } => body.pairing_token = None,
        _ => {}
    }
    kept
}

fn pair_card_of(command: &WorkerCommand) -> Option<&str> {
    match command {
        WorkerCommand::ProbePairCard { id, .. }
        | WorkerCommand::SubmitPairCard { id, .. }
        | WorkerCommand::DismissPairCard { id } => Some(id),
        _ => None,
    }
}

impl AppState {
    pub fn worker_pair_card(&self, id: &str) -> Option<&WorkerPairCard> {
        self.features
            .settings
            .worker_pair_cards
            .iter()
            .find(|card| card.id == id)
    }

    pub fn worker_pair_draft(&self, id: &str) -> WorkerPairCardDraft {
        self.features
            .cards
            .worker_pair
            .drafts
            .get(id)
            .cloned()
            .unwrap_or_default()
    }

    fn worker_pair_typed(&self, card_id: &str, field: &str) -> Option<&str> {
        let key = (card_id.to_string(), field.to_string());
        self.features
            .cards
            .worker_pair
            .typed
            .0
            .get(&key)
            .map(String::as_str)
    }

    pub fn effective_name<'a>(&'a self, card: &'a WorkerPairCard) -> &'a str {
        self.worker_pair_typed(&card.id, NAME).unwrap_or(&card.name)
    }

    pub fn effective_url<'a>(&'a self, card: &'a WorkerPairCard) -> &'a str {
        self.worker_pair_typed(&card.id, URL)
            .unwrap_or(&card.worker_url)
    }

    pub fn effective_token(&self, card_id: &str) -> &str {
        self.worker_pair_typed(card_id, TOKEN).unwrap_or("")
    }

    pub fn effective_projects_root<'a>(&'a self, card: &'a WorkerPairCard) -> &'a str {
        self.worker_pair_typed(&card.id, PROJECTS_ROOT)
            .or_else(|| {
                card.projects_root
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or(DEFAULT_WORKER_PROJECTS_ROOT)
    }

    pub fn effective_auto_sync(&self, card: &WorkerPairCard) -> bool {
        self.worker_pair_draft(&card.id)
            .auto_sync_override
            .unwrap_or(card.auto_sync_configs)
    }

    pub fn is_replacing_token(&self, card_id: &str) -> bool {
        self.worker_pair_draft(card_id).replacing_token
    }

    pub fn worker_pair_busy(&self, card_id: &str) -> Option<WorkerCommand> {
        let sent = self
            .features
            .cards
            .worker_pair
            .drafts
            .get(card_id)?
            .sent
            .as_ref()?;
        self.is_loading(sent.clone()).then(|| sent.clone())
    }

    pub fn worker_pair_error(&self, card: &WorkerPairCard) -> Option<String> {
        if matches!(card.state, WorkerPairCardStatus::Paired { .. }) {
            return None;
        }
        let draft = self.features.cards.worker_pair.drafts.get(&card.id);
        if let Some(error) = draft.and_then(|d| d.error.as_ref()) {
            return Some(error.clone());
        }
        if let Some(error) = card.error.as_deref().filter(|s| !s.is_empty()) {
            return Some(error.to_string());
        }
        if let Some(WorkerPairProbeState::Failed { error }) = &card.probe {
            if !error.is_empty() {
                return Some(error.clone());
            }
        }
        draft
            .and_then(|d| d.sent.as_ref())
            .and_then(|cmd| self.load_error(cmd.clone()).map(str::to_string))
    }

    pub(crate) fn type_in_worker_pair_field(&mut self, field: &str, text: String) -> bool {
        let Some((card_id, name)) = field
            .strip_prefix(FIELD_PREFIX)
            .and_then(|rest| rest.split_once(':'))
        else {
            return false;
        };
        let key = (card_id.to_string(), name.to_string());
        self.features.cards.worker_pair.typed.0.insert(key, text);
        if let Some(draft) = self.features.cards.worker_pair.drafts.get_mut(card_id) {
            draft.error = None;
        }
        true
    }

    pub(crate) fn wipe_worker_pair_token(&mut self, card_id: &str) {
        let key = (card_id.to_string(), TOKEN.to_string());
        self.features.cards.worker_pair.typed.0.remove(&key);
    }

    pub(crate) fn forget_worker_pair_draft(&mut self, card_id: &str) {
        let cards = &mut self.features.cards.worker_pair;
        cards.drafts.remove(card_id);
        cards.typed.0.retain(|(id, _), _| id != card_id);
    }

    pub(crate) fn prune_worker_pair_drafts(&mut self) {
        let valid_ids: std::collections::HashSet<String> = self
            .features
            .settings
            .worker_pair_cards
            .iter()
            .map(|card| card.id.clone())
            .collect();
        let cards = &mut self.features.cards.worker_pair;
        cards.drafts.retain(|id, _| valid_ids.contains(id));
        cards.typed.0.retain(|(id, _), _| valid_ids.contains(id));
    }

    fn worker_pair_edit(&mut self, card_id: &str) -> &mut WorkerPairCardDraft {
        self.features
            .cards
            .worker_pair
            .drafts
            .entry(card_id.to_string())
            .or_default()
    }

    fn worker_pair_send(&mut self, card_id: &str, command: WorkerCommand) -> Option<BackendEffect> {
        if self.worker_pair_busy(card_id).is_some() {
            return None;
        }
        let kept = sanitize_command(&command);
        let effect = self.request(command)?;
        let draft = self.worker_pair_edit(card_id);
        draft.sent = Some(kept);
        draft.error = None;
        Some(effect)
    }

    pub(crate) fn apply_worker_pair_card(
        &mut self,
        card_id: &str,
        action: WorkerPairCardAction,
    ) -> Option<BackendEffect> {
        let card = self.worker_pair_card(card_id)?.clone();
        let id = card.id.clone();
        match action {
            WorkerPairCardAction::Dismiss => {
                let effect = self.worker_pair_send(&id, WorkerCommand::DismissPairCard { id: id.clone() });
                self.forget_worker_pair_draft(&id);
                return effect;
            }
            WorkerPairCardAction::Probe => {
                let url = self.effective_url(&card).trim().to_string();
                if url.is_empty() {
                    self.worker_pair_edit(&id).error = Some("Worker URL is required.".to_string());
                    return None;
                }
                let needs_replacement = !card.has_token || self.is_replacing_token(&id);
                let pairing_token = if needs_replacement {
                    let typed = self.effective_token(&id).trim().to_string();
                    (!typed.is_empty()).then_some(typed)
                } else {
                    None
                };
                let command = WorkerCommand::ProbePairCard {
                    id: id.clone(),
                    body: WorkerPairProbeReq {
                        worker_url: Some(url),
                        pairing_token,
                    },
                };
                let effect = self.worker_pair_send(&id, command)?;
                self.wipe_worker_pair_token(&id);
                return Some(effect);
            }
            WorkerPairCardAction::Pair => {
                let name = self.effective_name(&card).trim().to_string();
                let url = self.effective_url(&card).trim().to_string();
                if name.is_empty() {
                    self.worker_pair_edit(&id).error = Some("Worker name is required.".to_string());
                    return None;
                }
                if url.is_empty() {
                    self.worker_pair_edit(&id).error = Some("Worker URL is required.".to_string());
                    return None;
                }
                let replacing = self.is_replacing_token(&id);
                let pairing_token = if !card.has_token || replacing {
                    let typed = self.effective_token(&id).trim().to_string();
                    (!typed.is_empty()).then_some(typed)
                } else {
                    None
                };
                if !card.has_token && pairing_token.is_none() {
                    self.worker_pair_edit(&id).error =
                        Some("Pairing token is required.".to_string());
                    return None;
                }
                if replacing && pairing_token.is_none() {
                    self.worker_pair_edit(&id).error = Some(
                        "Enter a replacement pairing token or click Keep pre-filled.".to_string(),
                    );
                    return None;
                }
                let auto_sync_configs = self.effective_auto_sync(&card);
                let projects_root = {
                    let value = self.effective_projects_root(&card).trim().to_string();
                    (!value.is_empty()).then_some(value)
                };
                let command = WorkerCommand::SubmitPairCard {
                    id: id.clone(),
                    body: WorkerPairSubmitReq {
                        name,
                        worker_url: url,
                        pairing_token,
                        auto_sync_configs,
                        projects_root,
                    },
                };
                let effect = self.worker_pair_send(&id, command)?;
                self.wipe_worker_pair_token(&id);
                return Some(effect);
            }
            WorkerPairCardAction::ToggleAutoSync => {
                let next = !self.effective_auto_sync(&card);
                self.worker_pair_edit(&id).auto_sync_override = Some(next);
            }
            WorkerPairCardAction::StartReplaceToken => {
                let draft = self.worker_pair_edit(&id);
                draft.replacing_token = true;
                draft.error = None;
            }
            WorkerPairCardAction::CancelReplaceToken => {
                let draft = self.worker_pair_edit(&id);
                draft.replacing_token = false;
                draft.error = None;
                self.wipe_worker_pair_token(&id);
            }
        }
        None
    }

    pub(crate) fn worker_pair_replied(&mut self, card: WorkerPairCard, submitted: bool) {
        if let Some(draft) = self.features.cards.worker_pair.drafts.get_mut(&card.id) {
            draft.error = None;
            draft.sent = None;
            if submitted || card.has_token {
                draft.replacing_token = false;
            }
        }
        if submitted {
            if let WorkerPairCardStatus::Paired {
                updated_existing, ..
            } = &card.state
            {
                let verb = if *updated_existing {
                    "Updated"
                } else {
                    "Paired"
                };
                self.set_success_toast(format!("{verb} {}", card.name));
                self.enqueue(WorkerCommand::List {});
            }
        }
        self.receive_worker_pair_card(card);
    }

    pub(crate) fn worker_pair_failed(&mut self, command: &WorkerCommand, message: &str) -> bool {
        let Some(id) = pair_card_of(command).map(str::to_string) else {
            return false;
        };
        if self.worker_pair_card(&id).is_none() {
            return false;
        }
        let draft = self.worker_pair_edit(&id);
        draft.error = Some(message.to_string());
        draft.sent = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{CardsAction, UiAction};
    use roger_protocol::ApiCommand;

    fn sample_pair_card(id: &str, projects_root: Option<&str>) -> WorkerPairCard {
        WorkerPairCard {
            id: id.to_string(),
            name: "Mac Mini".to_string(),
            worker_url: "http://100.64.1.2:47822".to_string(),
            has_token: true,
            projects_root: projects_root.map(str::to_string),
            auto_sync_configs: true,
            ..Default::default()
        }
    }

    #[test]
    fn projects_root_defaults_to_tilde_coding_and_submits_edited_value() {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        let default_card = sample_pair_card("wpair-1", None);
        let custom_card = sample_pair_card("wpair-2", Some("~/work"));
        state.features.settings.worker_pair_cards =
            vec![default_card.clone(), custom_card.clone()];

        assert_eq!(state.effective_projects_root(&default_card), "~/coding");
        assert_eq!(state.effective_projects_root(&custom_card), "~/work");

        state.apply_action(UiAction::InputChanged {
            id: worker_pair_projects_root_field("wpair-1"),
            text: "~/repos".to_string(),
        });
        assert_eq!(state.effective_projects_root(&default_card), "~/repos");

        let effect = state.apply_action(
            CardsAction::WorkerPair {
                card_id: "wpair-1".to_string(),
                action: WorkerPairCardAction::Pair,
            }
            .into(),
        );
        let submitted = match effect {
            Some(BackendEffect::Api(api)) => match *api {
                ApiCommand::Worker(WorkerCommand::SubmitPairCard { body, .. }) => Some(body),
                _ => None,
            },
            _ => None,
        };
        let submitted = submitted.expect("submit pair card effect");
        assert_eq!(submitted.projects_root.as_deref(), Some("~/repos"));
    }
}
