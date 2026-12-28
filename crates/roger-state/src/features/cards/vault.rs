use crate::{AppState, BackendEffect};
use roger_core::VaultCardAction;
use roger_protocol::{
    VaultApproveCardReq, VaultCard, VaultCardKind, VaultCardStatus, VaultCommand,
    VaultSubmitCardReq,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};

const FIELD_PREFIX: &str = "vault-card:";
const VALUE: &str = "value";
const PROJECT: &str = "project";

pub fn vault_card_value_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{VALUE}")
}

pub fn vault_card_project_field(card_id: &str) -> String {
    format!("{FIELD_PREFIX}{card_id}:{PROJECT}")
}

#[derive(Clone, Default)]
struct Typed(BTreeMap<String, String>);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[REDACTED]")
    }
}

#[derive(Debug, Clone, Default)]
pub struct VaultCards {
    typed: Typed,
    pub revealed: BTreeSet<String>,
    pub grant_to_project: BTreeMap<String, bool>,
    pub project_id_override: BTreeMap<String, String>,
    pub busy: BTreeSet<String>,
    pub errors: BTreeMap<String, String>,
}

impl AppState {
    pub fn vault_card(&self, id: &str) -> Option<&VaultCard> {
        self.features
            .settings
            .vault_cards
            .iter()
            .find(|card| card.id == id)
    }

    pub fn vault_card_value(&self, card_id: &str) -> &str {
        self.features
            .cards
            .vault
            .typed
            .0
            .get(card_id)
            .map_or("", String::as_str)
    }

    pub fn vault_card_revealed(&self, card_id: &str) -> bool {
        self.features.cards.vault.revealed.contains(card_id)
    }

    pub fn vault_card_grant_to_project(&self, card: &VaultCard) -> bool {
        self.features
            .cards
            .vault
            .grant_to_project
            .get(&card.id)
            .copied()
            .unwrap_or(card.grant_to_project)
    }

    pub fn vault_card_project_id<'a>(&'a self, card: &'a VaultCard) -> &'a str {
        if let Some(overridden) = self
            .features
            .cards
            .vault
            .project_id_override
            .get(&card.id)
        {
            return overridden.as_str();
        }
        card.target_project_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.features
                    .settings
                    .vault_status
                    .default_project_id
                    .as_deref()
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or("")
    }

    pub fn vault_card_busy(&self, card_id: &str) -> bool {
        self.features.cards.vault.busy.contains(card_id)
    }

    pub fn vault_card_error(&self, card: &VaultCard) -> Option<String> {
        if card.status != VaultCardStatus::Pending {
            return None;
        }
        if let Some(error) = self.features.cards.vault.errors.get(&card.id) {
            return Some(error.clone());
        }
        card.error
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    }

    pub(crate) fn type_in_vault_card_field(&mut self, field: &str, text: String) -> bool {
        let Some((card_id, name)) = field
            .strip_prefix(FIELD_PREFIX)
            .and_then(|rest| rest.split_once(':'))
        else {
            return false;
        };
        let vault = &mut self.features.cards.vault;
        match name {
            VALUE => {
                vault.typed.0.insert(card_id.to_string(), text);
                vault.errors.remove(card_id);
                true
            }
            PROJECT => {
                vault.project_id_override.insert(card_id.to_string(), text);
                vault.errors.remove(card_id);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn wipe_vault_card_secret(&mut self, card_id: &str) {
        let vault = &mut self.features.cards.vault;
        vault.typed.0.remove(card_id);
        vault.revealed.remove(card_id);
    }

    pub(crate) fn forget_vault_card_draft(&mut self, card_id: &str) {
        let vault = &mut self.features.cards.vault;
        vault.typed.0.remove(card_id);
        vault.revealed.remove(card_id);
        vault.grant_to_project.remove(card_id);
        vault.project_id_override.remove(card_id);
        vault.busy.remove(card_id);
        vault.errors.remove(card_id);
    }

    pub(crate) fn prune_vault_card_drafts(&mut self) {
        let valid_ids: HashSet<String> = self
            .features
            .settings
            .vault_cards
            .iter()
            .map(|card| card.id.clone())
            .collect();
        let vault = &mut self.features.cards.vault;
        vault.typed.0.retain(|id, _| valid_ids.contains(id));
        vault.revealed.retain(|id| valid_ids.contains(id));
        vault.grant_to_project.retain(|id, _| valid_ids.contains(id));
        vault
            .project_id_override
            .retain(|id, _| valid_ids.contains(id));
        vault.busy.retain(|id| valid_ids.contains(id));
        vault.errors.retain(|id, _| valid_ids.contains(id));
    }

    pub(crate) fn apply_vault_card(
        &mut self,
        card_id: &str,
        action: VaultCardAction,
    ) -> Option<BackendEffect> {
        let card = self.vault_card(card_id)?.clone();
        let id = card.id.clone();
        match action {
            VaultCardAction::ToggleReveal => {
                let revealed = &mut self.features.cards.vault.revealed;
                if !revealed.remove(&id) {
                    revealed.insert(id);
                }
                None
            }
            VaultCardAction::ToggleGrantToProject => {
                let next = !self.vault_card_grant_to_project(&card);
                self.features
                    .cards
                    .vault
                    .grant_to_project
                    .insert(id, next);
                None
            }
            VaultCardAction::Submit => {
                if self.vault_card_busy(&id) || !self.features.settings.vault_status.configured {
                    return None;
                }
                let value = self.vault_card_value(&id).to_string();
                if value.trim().is_empty() {
                    self.features
                        .cards
                        .vault
                        .errors
                        .insert(id, "Secret value is required.".to_string());
                    return None;
                }
                let target_project_id = {
                    let trimmed = self.vault_card_project_id(&card).trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                };
                let grant_to_project = Some(self.vault_card_grant_to_project(&card));
                let command = VaultCommand::SubmitCard {
                    id: id.clone(),
                    body: VaultSubmitCardReq {
                        value,
                        target_project_id,
                        grant_to_project,
                    },
                };
                // why: wipe the typed secret immediately on submit so it never lingers in UI state.
                self.wipe_vault_card_secret(&id);
                let effect = self.request(command)?;
                let vault = &mut self.features.cards.vault;
                vault.busy.insert(id.clone());
                vault.errors.remove(&id);
                Some(effect)
            }
            VaultCardAction::Approve => {
                let needs_bitwarden = card.kind != VaultCardKind::AllowStored
                    && !self.features.settings.vault_status.configured;
                if self.vault_card_busy(&id) || needs_bitwarden {
                    return None;
                }
                let target_project_id = {
                    let trimmed = self.vault_card_project_id(&card).trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_string())
                };
                let grant_to_project = Some(self.vault_card_grant_to_project(&card));
                let command = VaultCommand::ApproveCard {
                    id: id.clone(),
                    body: VaultApproveCardReq {
                        target_project_id,
                        grant_to_project,
                    },
                };
                let effect = self.request(command)?;
                let vault = &mut self.features.cards.vault;
                vault.busy.insert(id.clone());
                vault.errors.remove(&id);
                Some(effect)
            }
            VaultCardAction::Dismiss => {
                self.wipe_vault_card_secret(&id);
                if self.vault_card_busy(&id) {
                    return None;
                }
                let effect = self.request(VaultCommand::DismissCard { id: id.clone() })?;
                let vault = &mut self.features.cards.vault;
                vault.busy.insert(id.clone());
                vault.errors.remove(&id);
                Some(effect)
            }
        }
    }

    pub(crate) fn vault_card_replied(&mut self, card: VaultCard) {
        let vault = &mut self.features.cards.vault;
        vault.busy.remove(&card.id);
        vault.errors.remove(&card.id);
        match card.status {
            VaultCardStatus::Stored => {
                self.set_success_toast(match card.kind {
                    VaultCardKind::AllowStored => format!("Allowed {}", card.key),
                    VaultCardKind::RequestSecret | VaultCardKind::AddToVault => {
                        format!("Stored {} in vault", card.key)
                    }
                });
                self.forget_vault_card(&card.id);
            }
            VaultCardStatus::Dismissed => {
                self.forget_vault_card(&card.id);
            }
            VaultCardStatus::Pending => {
                self.receive_vault_card(card);
            }
        }
    }

    pub(crate) fn vault_card_failed(&mut self, command: &VaultCommand, message: &str) -> bool {
        let id = match command {
            VaultCommand::SubmitCard { id, .. }
            | VaultCommand::ApproveCard { id, .. }
            | VaultCommand::DismissCard { id } => id.clone(),
            _ => return false,
        };
        let vault = &mut self.features.cards.vault;
        vault.busy.remove(&id);
        vault.errors.insert(id, message.to_string());
        true
    }
}
