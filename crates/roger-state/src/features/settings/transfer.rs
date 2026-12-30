use crate::effect::HubEffect;
use crate::{AppState, BackendEffect};
use roger_protocol::{
    HubInfo, TransferCheck, TransferProblem, TransferReport, TransferState, TransferStatus,
    TransferStep, TransferStepName, TransferStepState, WorkerNodeView,
};
use serde::{Deserialize, Serialize};

pub const ACTION_TRANSFER_CHECK: &str = "hub:transfer:check";
pub const ACTION_TRANSFER_CONFIRM: &str = "hub:transfer:confirm";
pub const ACTION_TRANSFER_CANCEL: &str = "hub:transfer:cancel";
pub const ACTION_TRANSFER_DISMISS: &str = "hub:transfer:dismiss";
pub const ACTION_TRANSFER_SAVE: &str = "hub:transfer:save";
pub const ACTION_TRANSFER_DEMO_NEXT: &str = "hub:transfer:demo-next";
pub const ACTION_TRANSFER_PICK: &str = "hub:transfer:pick:";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferPhase {
    #[default]
    Idle,
    Checking {
        node_id: String,
    },
    Checked(TransferReport),
    Starting {
        node_id: String,
    },
    Refused(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferView {
    pub picked: Option<String>,
    pub phase: TransferPhase,
    pub status: Option<TransferStatus>,
    pub save_error: Option<String>,
}

fn is_finished(state: TransferState) -> bool {
    matches!(state, TransferState::Done | TransferState::RolledBack)
}

impl AppState {
    pub fn hub_transfer_locked(&self) -> bool {
        let transfer = &self.features.settings.transfer;
        matches!(transfer.phase, TransferPhase::Starting { .. })
            || transfer.status.as_ref().is_some_and(|status| {
                matches!(
                    status.state,
                    TransferState::Running
                        | TransferState::RollingBack
                        | TransferState::WaitingToUndo
                )
            })
    }

    pub fn hub_transfer_target(&self) -> Option<&WorkerNodeView> {
        let picked = self.features.settings.transfer.picked.as_deref();
        let named = |part: &str| {
            self.workers
                .iter()
                .find(|worker| worker.name.to_lowercase().contains(part))
        };
        self.workers
            .iter()
            .find(|worker| Some(worker.id.as_str()) == picked)
            .or_else(|| self.workers.iter().find(|worker| worker.no_project_work))
            .or_else(|| named("pi"))
            .or_else(|| named("mini"))
            .or_else(|| self.workers.first())
    }

    pub(crate) fn apply_transfer_action(&mut self, action: &str) -> Option<BackendEffect> {
        if let Some(id) = action.strip_prefix(ACTION_TRANSFER_PICK) {
            let transfer = &mut self.features.settings.transfer;
            transfer.picked = Some(id.to_string());
            transfer.phase = TransferPhase::Idle;
            return None;
        }
        match action {
            ACTION_TRANSFER_CHECK => self.check_transfer(),
            ACTION_TRANSFER_CONFIRM => self.start_transfer(),
            ACTION_TRANSFER_CANCEL => {
                self.features.settings.transfer.phase = TransferPhase::Idle;
                None
            }
            ACTION_TRANSFER_DISMISS => {
                self.dismiss_transfer();
                None
            }
            ACTION_TRANSFER_SAVE => {
                self.features.settings.transfer.save_error = None;
                self.finish_transfer()
            }
            ACTION_TRANSFER_DEMO_NEXT if self.connection.is_demo() => {
                self.advance_demo_transfer();
                None
            }
            _ => None,
        }
    }

    fn check_transfer(&mut self) -> Option<BackendEffect> {
        if self.hub_transfer_locked() || self.block_if_read_only("the hub transfer check") {
            return None;
        }
        let worker = self.hub_transfer_target()?;
        let (node_id, name) = (worker.id.clone(), worker.name.clone());
        if self.connection.is_demo() {
            self.features.settings.transfer.phase =
                TransferPhase::Checked(demo_report(node_id, name));
            return None;
        }
        self.features.settings.transfer.phase = TransferPhase::Checking {
            node_id: node_id.clone(),
        };
        Some(BackendEffect::Hub(HubEffect::TransferCheck { node_id }))
    }

    fn start_transfer(&mut self) -> Option<BackendEffect> {
        let TransferPhase::Checked(report) = &self.features.settings.transfer.phase else {
            return None;
        };
        if !report.passed() || self.hub_transfer_locked() {
            return None;
        }
        let (node_id, target) = (report.node_id.clone(), report.target.clone());
        if self.block_if_read_only("the hub transfer") {
            return None;
        }
        let transfer = &mut self.features.settings.transfer;
        transfer.save_error = None;
        if self.connection.is_demo() {
            transfer.phase = TransferPhase::Idle;
            transfer.status = Some(demo_status(node_id, target, TransferState::Running));
            return None;
        }
        transfer.status = None;
        transfer.phase = TransferPhase::Starting {
            node_id: node_id.clone(),
        };
        Some(BackendEffect::Hub(HubEffect::TransferStart { node_id }))
    }

    pub(crate) fn dismiss_transfer(&mut self) {
        let transfer = &mut self.features.settings.transfer;
        let Some(status) = transfer
            .status
            .take_if(|status| is_finished(status.state))
        else {
            return;
        };
        transfer.save_error = None;
        if !self.connection.is_demo() {
            self.edit_prefs(|prefs| prefs.hub.dismissed_transfer = Some(status.id));
        }
    }

    fn finish_transfer(&self) -> Option<BackendEffect> {
        if self.read_only {
            return None;
        }
        let status = self.features.settings.transfer.status.as_ref()?;
        (status.state == TransferState::Done).then(|| {
            BackendEffect::Hub(HubEffect::TransferFinish {
                target: status.target.clone(),
            })
        })
    }

    pub(crate) fn apply_transfer_status(&mut self, status: TransferStatus) {
        if self.connection.is_demo() {
            return;
        }
        if is_finished(status.state)
            && self.prefs.hub.dismissed_transfer.as_deref() == Some(status.id.as_str())
        {
            return;
        }
        let transfer = &mut self.features.settings.transfer;
        // why: a slow reply must not put a finished transfer back into progress.
        if transfer
            .status
            .as_ref()
            .is_some_and(|seen| seen.id == status.id && is_finished(seen.state))
            && !is_finished(status.state)
        {
            return;
        }
        transfer.phase = TransferPhase::Idle;
        transfer.status = Some(status);
        if let Some(effect) = self.finish_transfer() {
            self.pending_effects.push(effect);
        }
    }

    pub(crate) fn apply_transfer_checked(
        &mut self,
        node_id: &str,
        result: Result<TransferReport, String>,
    ) {
        let transfer = &mut self.features.settings.transfer;
        if !matches!(&transfer.phase, TransferPhase::Checking { node_id: asked } if asked == node_id)
        {
            return;
        }
        transfer.phase = match result {
            Ok(report) => TransferPhase::Checked(report),
            Err(message) => TransferPhase::Refused(message),
        };
    }

    /// why: the 202 body is older than any live update already received for the same transfer.
    pub(crate) fn apply_transfer_started(&mut self, result: Result<TransferStatus, String>) {
        let transfer = &mut self.features.settings.transfer;
        match result {
            Ok(status) => {
                if transfer.status.as_ref().is_none_or(|seen| seen.id != status.id) {
                    self.apply_transfer_status(status);
                }
            }
            Err(message) => {
                if matches!(transfer.phase, TransferPhase::Starting { .. }) {
                    transfer.phase = TransferPhase::Refused(message);
                }
            }
        }
    }

    pub(crate) fn adopt_transferred_hub(
        &mut self,
        address: String,
        info: Option<HubInfo>,
        target: String,
        at_ms: i64,
    ) {
        self.features.settings.transfer.save_error = None;
        let already_saved = self.features.settings.hub.connected
            && self.prefs.hub.address.as_deref() == Some(address.as_str());
        if !already_saved {
            let info = info.unwrap_or_else(|| HubInfo {
                hub: true,
                name: target,
                ..HubInfo::default()
            });
            self.adopt_hub(address, info, true, at_ms);
        }
        if self.prefs_writable {
            self.pending_effects
                .push(BackendEffect::Hub(HubEffect::TransferAcknowledge));
        }
    }

    fn advance_demo_transfer(&mut self) {
        let Some(status) = self.features.settings.transfer.status.take() else {
            return;
        };
        let next = match status.state {
            TransferState::Running => TransferState::RollingBack,
            TransferState::RollingBack => TransferState::WaitingToUndo,
            TransferState::WaitingToUndo => TransferState::RolledBack,
            TransferState::RolledBack => TransferState::Done,
            TransferState::Done | TransferState::Unknown => TransferState::Running,
        };
        self.features.settings.transfer.status =
            Some(demo_status(status.node_id, status.target, next));
    }
}

fn demo_report(node_id: String, target: String) -> TransferReport {
    let check = |name: &str, detail: String| TransferCheck {
        name: name.to_string(),
        ok: true,
        detail,
        fix: None,
    };
    let mut checks = vec![
        check("Worker online", format!("{target} answered.")),
        check("Same Roger build", "Both machines run the same build.".into()),
        check("Disk space", "212 GB free.".into()),
    ];
    let mut warnings = vec!["1 thread on Linux Builder is unfinished.".to_string()];
    let name = target.to_lowercase();
    if !name.contains("mini") && !name.contains("pi") {
        checks[1] = TransferCheck {
            name: "Same Roger build".to_string(),
            ok: false,
            detail: format!("{target} runs an older Roger."),
            fix: Some(format!("Update Roger on {target}, then check again.")),
        };
        checks[2] = TransferCheck {
            name: "Always on".to_string(),
            ok: false,
            detail: format!("{target} is set to sleep."),
            fix: Some("Turn off automatic sleep on that machine.".to_string()),
        };
        warnings.clear();
    }
    TransferReport {
        node_id,
        target,
        checks,
        warnings,
    }
}

fn demo_status(node_id: String, target: String, state: TransferState) -> TransferStatus {
    use TransferStepState::{Done, Failed, Running, Undone, Waiting};
    let states = match state {
        TransferState::Running => [Done, Done, Done, Running, Waiting, Waiting, Waiting],
        TransferState::RollingBack => [Done, Done, Done, Done, Done, Failed, Waiting],
        TransferState::WaitingToUndo => [Done, Undone, Done, Done, Done, Failed, Waiting],
        TransferState::RolledBack => [Done, Undone, Done, Undone, Undone, Failed, Waiting],
        TransferState::Done | TransferState::Unknown => [Done; 7],
    };
    let steps = TransferStepName::ALL
        .into_iter()
        .zip(states)
        .map(|(name, state)| TransferStep {
            name,
            state,
            detail: match (name, state) {
                (TransferStepName::Backup, Done) => Some("Both machines backed up.".to_string()),
                (TransferStepName::Copy, Running) => Some("Copying 1.2 of 3.4 GB".to_string()),
                _ => None,
            },
        })
        .collect();
    let failed = matches!(
        state,
        TransferState::RollingBack | TransferState::WaitingToUndo | TransferState::RolledBack
    );
    TransferStatus {
        id: "demo-transfer".to_string(),
        node_id,
        target: target.clone(),
        state,
        steps,
        failure: failed.then(|| TransferProblem {
            step: TransferStepName::Start,
            what: format!("The hub on {target} did not start."),
            fix: format!("Check that port 8443 is free on {target}, then try again."),
        }),
        warnings: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, HubEvent};
    use roger_core::UiAction;
    use roger_protocol::ServerEvent;

    const ADDRESS: &str = "http://100.64.0.12:47821";

    fn state() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state.prefs_writable = true;
        state
    }

    fn status(state: TransferState) -> TransferStatus {
        TransferStatus {
            id: "t-1".into(),
            target: "Mac Mini".into(),
            state,
            ..TransferStatus::default()
        }
    }

    fn act(state: &mut AppState, action: &str) -> Option<BackendEffect> {
        state.apply_action(UiAction::Custom(action.into()))
    }

    fn finish() -> BackendEffect {
        BackendEffect::Hub(HubEffect::TransferFinish {
            target: "Mac Mini".into(),
        })
    }

    #[test]
    fn a_done_transfer_is_saved_like_a_connect_before_it_is_acknowledged() {
        let mut state = state();
        state.apply_server_event(ServerEvent::HubTransferUpdated(status(TransferState::Done)));
        assert!(state.take_effects().contains(&finish()));

        state.apply_hub_event(HubEvent::TransferAdopted {
            address: ADDRESS.into(),
            info: None,
            target: "Mac Mini".into(),
            at_ms: 5,
        });
        assert_eq!(state.prefs.hub.address.as_deref(), Some(ADDRESS));
        assert_eq!(state.prefs.hub.hub_name.as_deref(), Some("Mac Mini"));
        assert!(state.prefs.hub.connected);
        assert!(state.features.settings.hub.connected);
        assert_eq!(
            state.take_effects(),
            [
                BackendEffect::SavePrefs,
                BackendEffect::Hub(HubEffect::TransferAcknowledge)
            ]
        );
    }

    #[test]
    fn a_failed_save_can_be_retried_and_is_not_dismissed_away() {
        let mut state = state();
        state.apply_hub_event(HubEvent::TransferStatusLoaded {
            status: status(TransferState::Done),
        });
        state.take_effects();
        state.apply_hub_event(HubEvent::TransferSaveFailed {
            message: "Roger couldn't save the hub token.".into(),
        });
        assert!(!state.prefs.hub.connected);
        assert_eq!(act(&mut state, ACTION_TRANSFER_SAVE), Some(finish()));
        assert_eq!(state.features.settings.transfer.save_error, None);
    }

    #[test]
    fn a_dismissed_transfer_stays_away_and_a_late_reply_cannot_restart_it() {
        let mut state = state();
        state.apply_hub_event(HubEvent::TransferStatusLoaded {
            status: status(TransferState::RolledBack),
        });
        state.apply_hub_event(HubEvent::TransferStatusLoaded {
            status: status(TransferState::Running),
        });
        assert!(!state.hub_transfer_locked());

        act(&mut state, ACTION_TRANSFER_DISMISS);
        assert_eq!(state.prefs.hub.dismissed_transfer.as_deref(), Some("t-1"));
        state.apply_hub_event(HubEvent::TransferStatusLoaded {
            status: status(TransferState::RolledBack),
        });
        assert_eq!(state.features.settings.transfer.status, None);
    }

    #[test]
    fn a_refused_start_shows_the_reason_and_unlocks() {
        let mut state = state();
        state.features.settings.transfer.phase = TransferPhase::Starting {
            node_id: "mini".into(),
        };
        assert!(state.hub_transfer_locked());
        state.apply_hub_event(HubEvent::TransferStarted {
            result: Err("A thread is merging.".into()),
        });
        assert!(!state.hub_transfer_locked());
        assert_eq!(
            state.features.settings.transfer.phase,
            TransferPhase::Refused("A thread is merging.".into())
        );
    }

    #[test]
    fn read_only_windows_neither_check_nor_save() {
        let mut state = state();
        state.read_only = true;
        state.workers = vec![WorkerNodeView::default()];
        assert_eq!(act(&mut state, ACTION_TRANSFER_CHECK), None);
        state.apply_server_event(ServerEvent::HubTransferUpdated(status(TransferState::Done)));
        assert!(!state.take_effects().contains(&finish()));
    }
}
