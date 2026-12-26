use crate::{AppState, BackendEffect};
use roger_protocol::ApiCommand;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct OnSuccess {
    notice: String,
    clear_decision_draft: Option<String>,
    clear_field: Option<String>,
}

impl OnSuccess {
    pub(crate) fn notice(notice: String) -> Self {
        Self {
            notice,
            clear_decision_draft: None,
            clear_field: None,
        }
    }

    pub(crate) fn clearing_field(mut self, field: String) -> Self {
        self.clear_field = Some(field);
        self
    }

    pub(crate) fn clearing(mut self, decision_id: String) -> Self {
        self.clear_decision_draft = Some(decision_id);
        self
    }
}

impl AppState {
    pub(crate) fn request_then(
        &mut self,
        command: impl Into<ApiCommand>,
        then: OnSuccess,
    ) -> Option<BackendEffect> {
        let command = command.into();
        // why: a second press before the reply would start the same thread twice.
        if self.is_loading(command.clone()) {
            return None;
        }
        let key = command.key();
        let effect = self.request(command)?;
        self.features.cards.on_success.insert(key, then);
        Some(effect)
    }

    pub(crate) fn request_succeeded(&mut self, key: &str) {
        let Some(then) = self.features.cards.on_success.remove(key) else {
            return;
        };
        if let Some(decision_id) = then.clear_decision_draft {
            self.clear_decision_draft(&decision_id);
        }
        if let Some(field) = then.clear_field {
            let effect = self.apply_input(&field, String::new());
            self.pending_effects.extend(effect);
        }
        self.set_success_toast(then.notice);
    }
}
