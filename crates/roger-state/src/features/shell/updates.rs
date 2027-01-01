use crate::features::settings::HubStatus;
use crate::logic::integrations::dates::parse_iso_ms;
use crate::logic::threads::agent_updates::{
    derive_agent_update_display, summarize_update_outcomes, AgentUpdateDisplay,
};
use crate::logic::threads::toast::ToastVariant as NoticeVariant;
use crate::{AppState, BackendEffect};
use roger_core::{AppUpdateState, NativeAction, ShellAction, ToastVariant, UiAction};
use roger_protocol::{
    AgentUpdateOutcome, HubUpdateState, SettingsCommand, SyncState, WorkerMismatchKind,
    WorkerNodeStatus, WorkerNodeView, WorkerUpdateState,
};

pub const WORKER_ALERT_AUTO_MINIMIZE_MS: i64 = 5_000;
const HUB_OFFLINE_ALERT_MS: i64 = 3_600_000;

struct HubUpdateProblem {
    title: &'static str,
    detail: String,
    failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct WorkerAlertTray {
    active_key: Option<WorkerMismatchAlert>,
    minimized: bool,
    remaining_ms: i64,
    held: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkerAlertSeverity {
    Warning,
    Danger,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerMismatchAlert {
    pub severity: WorkerAlertSeverity,
    pub count: usize,
    pub title: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppUpdatePill {
    pub label: String,
    pub tooltip: String,
    pub busy: bool,
    pub is_error: bool,
}

impl AppState {
    pub fn app_update_pill(&self) -> Option<AppUpdatePill> {
        let status = self.native.app_update.as_ref().filter(|s| s.enabled)?;
        let version = status.latest_version.as_deref().unwrap_or_default();
        let (label, tooltip) = match (status.state, &status.error) {
            (AppUpdateState::Available, Some(error)) => (
                "Update failed".to_string(),
                format!("{error} Click to retry downloading Roger {version}."),
            ),
            (AppUpdateState::Available, None) => (
                format!("Update to {version}"),
                format!("Roger {version} is available. Click to download."),
            ),
            (AppUpdateState::Downloading, _) => (
                format!("Downloading {}%", (status.progress * 100.0).round()),
                format!("Downloading Roger {version}…"),
            ),
            (AppUpdateState::Ready, _) => (
                "Restart to update".to_string(),
                format!("Roger {version} is ready. Click to restart and install."),
            ),
            _ => return None,
        };
        Some(AppUpdatePill {
            label,
            tooltip,
            busy: status.state == AppUpdateState::Downloading,
            is_error: status.error.is_some(),
        })
    }

    pub(crate) fn run_app_update(&mut self) -> Option<BackendEffect> {
        let action = match self.native.app_update.as_ref()?.state {
            AppUpdateState::Available => NativeAction::DownloadUpdate,
            AppUpdateState::Ready => NativeAction::InstallUpdate,
            _ => return None,
        };
        Some(BackendEffect::Native(action))
    }

    pub fn is_updating_agents(&self) -> bool {
        self.is_loading(SettingsCommand::UpdateAgents {
            agent_ids: Vec::new(),
        })
    }

    pub fn agent_update_pill(&self) -> Option<AgentUpdateDisplay<'_>> {
        let status = self.features.settings.agent_updates.as_ref()?;
        derive_agent_update_display(&status.agents, self.is_updating_agents())
    }

    pub(crate) fn update_agents(&mut self) -> Option<BackendEffect> {
        if self.is_updating_agents() {
            return None;
        }
        let pill = self.agent_update_pill()?;
        let agent_ids = pill.outdated.iter().map(|agent| agent.id.clone()).collect();
        self.request(SettingsCommand::UpdateAgents { agent_ids })
    }

    pub(crate) fn agents_updated(&mut self, outcomes: &[AgentUpdateOutcome]) {
        let notice = summarize_update_outcomes(outcomes);
        let variant = match notice.variant {
            NoticeVariant::Success => ToastVariant::Success,
            NoticeVariant::Error => ToastVariant::Error,
            NoticeVariant::Info => ToastVariant::Info,
        };
        self.push_toast(notice.message, variant, false, None);
        if outcomes.iter().any(|outcome| outcome.success) {
            self.enqueue(SettingsCommand::IntegrationsStatus {});
            self.enqueue(SettingsCommand::Models { refresh: true });
        }
    }

    pub fn worker_mismatch_alert(&self) -> Option<WorkerMismatchAlert> {
        let affected_workers: Vec<&WorkerNodeView> = self
            .workers
            .iter()
            .filter(|w| worker_needs_alert(w))
            .collect();

        let hub = &self.features.settings.hub;
        let hub_sync_needs_update = !self.connection.is_demo()
            && hub
                .sync_status
                .as_ref()
                .is_some_and(|sync| sync.state == SyncState::NeedsUpdate);
        let hub_needs_update = !self.connection.is_demo()
            && (hub_sync_needs_update
                || (hub.connected && hub.sync_unsupported)
                || matches!(hub.status, HubStatus::OlderBackend));

        let update_problem = self.hub_update_problem();
        let hub_affected = hub_needs_update || update_problem.is_some();

        let count = affected_workers.len() + usize::from(hub_affected);
        if count == 0 {
            return None;
        }

        let has_danger = affected_workers.iter().any(|w| worker_is_danger(w))
            || update_problem.as_ref().is_some_and(|problem| problem.failed);
        let severity = if has_danger {
            WorkerAlertSeverity::Danger
        } else {
            WorkerAlertSeverity::Warning
        };

        let hub_detail = if hub_sync_needs_update {
            hub.sync_status
                .as_ref()
                .and_then(|sync| sync.detail.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Update Roger to sync with the hub.")
                .to_string()
        } else if hub.connected && hub.sync_unsupported {
            "Update Roger to sync with the hub.".to_string()
        } else {
            "Hub is running an older Roger backend without hub support.".to_string()
        };

        let (hub_title, hub_detail) = match update_problem {
            Some(problem) if !hub_needs_update => (problem.title, problem.detail),
            _ => ("Hub version mismatch", hub_detail),
        };

        let (title, detail) = if affected_workers.is_empty() {
            (hub_title.to_string(), hub_detail)
        } else if affected_workers.len() == 1 && !hub_affected {
            single_worker_alert_copy(affected_workers[0])
        } else {
            let (title, detail) = multi_alert_copy(&affected_workers, hub_affected, &hub_detail);
            if hub_affected && !hub_needs_update {
                let noun = if affected_workers.len() == 1 {
                    "worker"
                } else {
                    "workers"
                };
                (
                    format!("{} {noun} and hub need attention", affected_workers.len()),
                    detail,
                )
            } else {
                (title, detail)
            }
        };

        Some(WorkerMismatchAlert {
            severity,
            count,
            title,
            detail,
        })
    }

    fn hub_update_problem(&self) -> Option<HubUpdateProblem> {
        if self.connection.is_demo() {
            return None;
        }
        let hub = &self.features.settings.hub;
        let update = hub.update.as_ref()?;
        let said = |fallback: &str| {
            update
                .error
                .as_deref()
                .map(str::trim)
                .filter(|error| !error.is_empty())
                .unwrap_or(fallback)
                .to_string()
        };
        let problem = |title, detail, failed| {
            Some(HubUpdateProblem {
                title,
                detail,
                failed,
            })
        };
        match update.state {
            HubUpdateState::Failed => problem(
                "Hub update failed",
                said("Open Workers to see why and retry."),
                true,
            ),
            HubUpdateState::RolledBack => problem(
                "Hub update rolled back",
                said("The hub went back to the previous build."),
                false,
            ),
            HubUpdateState::NeedsApproval => problem(
                "Hub update needs your OK",
                "It changes the sync tables, so Macs stop syncing until Roger.app is updated on them. Open Workers to approve it."
                    .to_string(),
                false,
            ),
            HubUpdateState::Offline => {
                let checked = parse_iso_ms(update.last_checked_at.as_deref()?)?;
                if self.now_ms - checked <= HUB_OFFLINE_ALERT_MS {
                    return None;
                }
                problem(
                    "Hub can't reach GitHub",
                    "The hub has not been able to check for updates for over an hour.".to_string(),
                    false,
                )
            }
            _ => None,
        }
    }

    pub fn worker_alert_minimized(&self) -> bool {
        let Some(current) = self.worker_mismatch_alert() else {
            return false;
        };
        let tray = &self.features.shell.worker_alert;
        tray.minimized && tray.active_key.as_ref() == Some(&current)
    }

    pub(crate) fn sync_worker_alert(&mut self) -> bool {
        let current = self.worker_mismatch_alert();
        let tray = &mut self.features.shell.worker_alert;
        match current {
            None => {
                if tray.active_key.is_none() && !tray.minimized && tray.remaining_ms == 0 {
                    return false;
                }
                *tray = WorkerAlertTray::default();
                true
            }
            Some(alert) => {
                if tray.active_key.as_ref() == Some(&alert) {
                    return false;
                }
                tray.active_key = Some(alert);
                tray.minimized = false;
                tray.remaining_ms = WORKER_ALERT_AUTO_MINIMIZE_MS;
                true
            }
        }
    }

    pub(crate) fn tick_worker_alert(&mut self, elapsed_ms: i64) -> bool {
        if self.sync_worker_alert() {
            return true;
        }
        let tray = &mut self.features.shell.worker_alert;
        if tray.active_key.is_none() || tray.minimized || tray.held {
            return false;
        }
        tray.remaining_ms -= elapsed_ms;
        if tray.remaining_ms <= 0 {
            tray.remaining_ms = 0;
            tray.minimized = true;
            return true;
        }
        false
    }

    pub(crate) fn worker_alert_due_in(&self) -> Option<i64> {
        let current = self.worker_mismatch_alert()?;
        let tray = &self.features.shell.worker_alert;
        if tray.active_key.as_ref() != Some(&current) {
            return Some(WORKER_ALERT_AUTO_MINIMIZE_MS);
        }
        (!tray.minimized && !tray.held).then_some(tray.remaining_ms.max(0))
    }

    pub(crate) fn minimize_worker_alert(&mut self) {
        let Some(alert) = self.worker_mismatch_alert() else {
            self.features.shell.worker_alert = WorkerAlertTray::default();
            return;
        };
        let tray = &mut self.features.shell.worker_alert;
        tray.active_key = Some(alert);
        tray.minimized = true;
        tray.remaining_ms = 0;
        tray.held = false;
    }

    pub(crate) fn expand_worker_alert(&mut self) {
        let Some(alert) = self.worker_mismatch_alert() else {
            self.features.shell.worker_alert = WorkerAlertTray::default();
            return;
        };
        let tray = &mut self.features.shell.worker_alert;
        tray.active_key = Some(alert);
        tray.minimized = false;
        tray.remaining_ms = WORKER_ALERT_AUTO_MINIMIZE_MS;
    }

    pub(crate) fn hold_worker_alert(&mut self, held: bool) {
        self.features.shell.worker_alert.held = held;
    }

    pub(super) fn worker_alert_hold_action(&self, under: [Option<&str>; 2]) -> Option<UiAction> {
        let expanded = self.worker_mismatch_alert().is_some() && !self.worker_alert_minimized();
        let on_banner = expanded
            && under.iter().flatten().any(|id| {
                matches!(
                    *id,
                    "version-mismatch-banner"
                        | "version-mismatch-open-workers"
                        | "version-mismatch-minimize"
                )
            });
        match (on_banner, self.features.shell.worker_alert.held) {
            (true, false) => Some(ShellAction::HoldWorkerAlert.into()),
            (false, true) => Some(ShellAction::ReleaseWorkerAlert.into()),
            _ => None,
        }
    }
}

fn worker_needs_alert(worker: &WorkerNodeView) -> bool {
    if matches!(
        worker.status,
        WorkerNodeStatus::Offline | WorkerNodeStatus::Unknown
    ) {
        return worker.update_status.state == WorkerUpdateState::Restarting;
    }
    worker.mismatch.is_some()
        || worker.update_available
        || matches!(
            worker.update_status.state,
            WorkerUpdateState::Failed | WorkerUpdateState::Unsupported
        )
}

fn worker_is_danger(worker: &WorkerNodeView) -> bool {
    worker.update_status.state == WorkerUpdateState::Failed
        || worker.mismatch == Some(WorkerMismatchKind::ProtocolMismatch)
}

fn worker_display_name(worker: &WorkerNodeView) -> &str {
    let trimmed = worker.name.trim();
    if trimmed.is_empty() {
        worker.id.as_str()
    } else {
        trimmed
    }
}

fn single_worker_alert_copy(worker: &WorkerNodeView) -> (String, String) {
    let name = worker_display_name(worker);
    let err = worker
        .update_status
        .error
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if worker.update_status.state == WorkerUpdateState::Failed {
        let detail = err
            .unwrap_or("Auto-update failed. Open Workers to inspect versions and retry.")
            .to_string();
        return (format!("{name}: auto-update failed"), detail);
    }

    if worker.mismatch == Some(WorkerMismatchKind::ProtocolMismatch) {
        return (
            format!("{name}: protocol mismatch"),
            "Worker and hub speak incompatible protocol versions. Open Workers to update."
                .to_string(),
        );
    }

    if worker.mismatch == Some(WorkerMismatchKind::PlatformMismatch) {
        return (
            format!("{name}: platform mismatch"),
            "Worker runs a different OS/architecture than this hub and must be updated manually."
                .to_string(),
        );
    }

    if worker.update_status.state == WorkerUpdateState::Unsupported {
        let detail = err
            .unwrap_or(
                "This worker cannot self-update automatically. Open Workers for manual update steps.",
            )
            .to_string();
        return (format!("{name}: manual update required"), detail);
    }

    if worker.mismatch == Some(WorkerMismatchKind::MissingBuildId) {
        return (
            format!("{name}: unverified Roger build"),
            "Worker did not report a build ID. Open Workers to compare versions and update."
                .to_string(),
        );
    }

    if worker.update_status.state == WorkerUpdateState::Idle {
        if let Some(detail) = err {
            return (format!("{name}: Roger build mismatch"), detail.to_string());
        }
        match worker.mismatch {
            Some(WorkerMismatchKind::WorkerNewer) => {
                return (
                    format!("{name}: newer Roger build"),
                    "Worker is running a newer Roger build than this hub. Auto-update is paused; open Workers to match this hub's build manually."
                        .to_string(),
                );
            }
            Some(WorkerMismatchKind::DifferentProfile) => {
                return (
                    format!("{name}: different build profile"),
                    "Worker is running a different build profile than this hub. Auto-update is paused; open Workers to match this hub's build manually."
                        .to_string(),
                );
            }
            Some(WorkerMismatchKind::DifferentBuild) => {
                return (
                    format!("{name}: different Roger build"),
                    "Worker is running a different Roger build with ambiguous provenance. Auto-update is paused; open Workers to match this hub's build manually."
                        .to_string(),
                );
            }
            _ => {}
        }
    }

    match worker.update_status.state {
        WorkerUpdateState::WaitingForIdle => (
            format!("{name}: updating Roger"),
            "Update queued and waiting for active threads on this worker to finish.".to_string(),
        ),
        WorkerUpdateState::Uploading => (
            format!("{name}: updating Roger"),
            "Uploading Roger build to the worker…".to_string(),
        ),
        WorkerUpdateState::Building => (
            format!("{name}: updating Roger"),
            "Rebuilding Roger on the worker from origin/main…".to_string(),
        ),
        WorkerUpdateState::Restarting => (
            format!("{name}: updating Roger"),
            "Worker is restarting onto the new Roger build…".to_string(),
        ),
        _ => (
            format!("{name}: Roger build mismatch"),
            "Worker is running a different Roger build than this hub. Open Workers to update."
                .to_string(),
        ),
    }
}

fn multi_alert_copy(
    workers: &[&WorkerNodeView],
    hub_needs_update: bool,
    hub_detail: &str,
) -> (String, String) {
    let worker_count = workers.len();
    let failed_count = workers
        .iter()
        .filter(|w| w.update_status.state == WorkerUpdateState::Failed)
        .count();
    let protocol_count = workers
        .iter()
        .filter(|w| w.mismatch == Some(WorkerMismatchKind::ProtocolMismatch))
        .count();

    let title = if hub_needs_update {
        let noun = if worker_count == 1 {
            "worker"
        } else {
            "workers"
        };
        if failed_count > 0 {
            format!("{worker_count} {noun} and hub need attention ({failed_count} update failed)")
        } else {
            format!("{worker_count} {noun} and hub have version mismatches")
        }
    } else if failed_count == worker_count {
        format!("{failed_count} workers failed to auto-update")
    } else if failed_count > 0 {
        format!("{worker_count} workers need updates ({failed_count} failed)")
    } else if protocol_count > 0 {
        format!("{worker_count} workers have version/protocol mismatches")
    } else {
        format!("{worker_count} workers have Roger build mismatches")
    };

    let mut names: Vec<&str> = workers
        .iter()
        .take(3)
        .map(|w| worker_display_name(w))
        .collect();
    let extra = worker_count.saturating_sub(names.len());
    let mut parts = if extra > 0 {
        format!("{} +{extra} more", names.join(", "))
    } else {
        if hub_needs_update {
            names.push("Hub");
        }
        names.join(", ")
    };
    if extra > 0 && hub_needs_update {
        parts.push_str(", Hub");
    }
    let detail = if hub_needs_update {
        format!("{parts} — {hub_detail}")
    } else {
        format!("Affected: {parts}. Open Workers to inspect or retry.")
    };
    (title, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_protocol::{HubInfo, SyncStatus, WorkerUpdateStatus};

    fn live_state() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
        state.connection = ConnectionStatus::Connected;
        state
    }

    #[test]
    fn worker_mismatch_alert_aggregates_workers_and_hub_severities() {
        let mut state = live_state();
        assert_eq!(state.worker_mismatch_alert(), None);

        state.workers.push(WorkerNodeView {
            id: "mini".into(),
            name: "Mac Mini".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            update_available: true,
            ..Default::default()
        });
        let alert = state.worker_mismatch_alert().expect("build mismatch alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);
        assert!(alert.title.contains("Mac Mini"));

        state.workers[0].update_status = WorkerUpdateStatus {
            state: WorkerUpdateState::Failed,
            error: Some("HTTP 500 internal error".into()),
            attempts: 2,
            ..Default::default()
        };
        let alert = state.worker_mismatch_alert().expect("failed alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Danger);
        assert_eq!(alert.count, 1);
        assert!(alert.detail.contains("HTTP 500"));

        state.workers.push(WorkerNodeView {
            id: "studio".into(),
            name: "Mac Studio".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::ProtocolMismatch),
            ..Default::default()
        });
        let alert = state.worker_mismatch_alert().expect("two worker alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Danger);
        assert_eq!(alert.count, 2);

        state.apply_hub_event(crate::HubEvent::ConnectFinished {
            address: "http://100.64.1.2:47821".into(),
            outcome: crate::HubProbeOutcome::Connected(HubInfo {
                hub: true,
                name: "Hub".into(),
                machine_id: "h-1".into(),
                version: "0.2.0".into(),
                commit: Some("abcdef1".into()),
                no_project_work: false,
                ..Default::default()
            }),
            saved_token: true,
            at_ms: 1000,
        });
        assert_eq!(
            state.features.settings.hub.commit.as_deref(),
            Some("abcdef1")
        );
        state.apply_hub_event(crate::HubEvent::SyncStatusUpdated {
            status: SyncStatus {
                on: true,
                state: SyncState::NeedsUpdate,
                detail: Some("Hub requires Roger 0.2.0.".into()),
                ..Default::default()
            },
        });
        let alert = state
            .worker_mismatch_alert()
            .expect("workers plus hub alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Danger);
        assert_eq!(alert.count, 3);
        assert!(alert.detail.contains("Hub requires Roger 0.2.0."));

        state.workers.clear();
        let alert = state.worker_mismatch_alert().expect("hub only alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);
        assert_eq!(alert.title, "Hub version mismatch");
        assert_eq!(alert.detail, "Hub requires Roger 0.2.0.");
    }

    #[test]
    fn worker_mismatch_alert_covers_unsupported_sync_and_older_backend() {
        let mut state = live_state();
        state.features.settings.hub.connected = true;
        state.features.settings.hub.sync_unsupported = true;
        let alert = state
            .worker_mismatch_alert()
            .expect("sync unsupported alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);

        state.features.settings.hub.sync_unsupported = false;
        state.features.settings.hub.connected = false;
        state.features.settings.hub.status = HubStatus::OlderBackend;
        let alert = state.worker_mismatch_alert().expect("older backend alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);

        state.workers.push(WorkerNodeView {
            id: "old".into(),
            name: "Old Mini".into(),
            status: WorkerNodeStatus::Online,
            update_status: WorkerUpdateStatus {
                state: WorkerUpdateState::Unsupported,
                error: Some("404 not found".into()),
                ..Default::default()
            },
            ..Default::default()
        });
        let alert = state
            .worker_mismatch_alert()
            .expect("unsupported plus older backend");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 2);
    }

    #[test]
    fn worker_mismatch_alert_explains_paused_auto_update_for_protected_manual_builds() {
        let mut state = live_state();
        state.workers.push(WorkerNodeView {
            id: "mini".into(),
            name: "Mac Mini".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::WorkerNewer),
            ..Default::default()
        });
        let alert = state.worker_mismatch_alert().expect("worker newer alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);
        assert!(alert.title.contains("Mac Mini"));
        assert!(alert.title.contains("newer Roger build"));
        assert!(alert.detail.contains("Auto-update is paused"));
        assert!(alert.detail.contains("match this hub's build manually"));

        state.workers[0].mismatch = Some(WorkerMismatchKind::DifferentProfile);
        let alert = state
            .worker_mismatch_alert()
            .expect("different profile alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);
        assert!(alert.title.contains("different build profile"));
        assert!(alert.detail.contains("Auto-update is paused"));
        assert!(alert.detail.contains("match this hub's build manually"));

        state.workers[0].mismatch = Some(WorkerMismatchKind::DifferentBuild);
        let alert = state
            .worker_mismatch_alert()
            .expect("different build alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.count, 1);
        assert!(alert.title.contains("different Roger build"));
        assert!(alert.detail.contains("Auto-update is paused"));
        assert!(alert.detail.contains("match this hub's build manually"));
    }

    #[test]
    fn worker_mismatch_alert_shows_building_state_for_git_self_update() {
        let mut state = live_state();
        state.workers.push(WorkerNodeView {
            id: "omarchy".into(),
            name: "omarchy".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            update_available: true,
            update_status: WorkerUpdateStatus {
                state: WorkerUpdateState::Building,
                ..Default::default()
            },
            ..Default::default()
        });
        let alert = state.worker_mismatch_alert().expect("building alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(alert.title, "omarchy: updating Roger");
        assert!(alert.detail.contains("origin/main"));
    }

    #[test]
    fn worker_mismatch_alert_ignores_offline_and_unknown_workers() {
        let mut state = live_state();
        state.workers.push(WorkerNodeView {
            id: "omarchy".into(),
            name: "omarchy".into(),
            status: WorkerNodeStatus::Offline,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            update_available: true,
            ..Default::default()
        });
        state.workers.push(WorkerNodeView {
            id: "unknown-box".into(),
            name: "Unknown Box".into(),
            status: WorkerNodeStatus::Unknown,
            mismatch: Some(WorkerMismatchKind::ProtocolMismatch),
            update_status: WorkerUpdateStatus {
                state: WorkerUpdateState::Failed,
                ..Default::default()
            },
            ..Default::default()
        });
        assert_eq!(state.worker_mismatch_alert(), None);

        state.workers.push(WorkerNodeView {
            id: "mini".into(),
            name: "Mac Mini".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::BuildMismatch),
            update_available: true,
            ..Default::default()
        });
        let alert = state
            .worker_mismatch_alert()
            .expect("online worker still alerts");
        assert_eq!(alert.count, 1);
        assert!(alert.title.contains("Mac Mini"));
    }

    #[test]
    fn worker_alert_auto_minimizes_after_five_seconds_and_pauses_on_hover() {
        let mut state = live_state();
        let start = 1_000_000;
        state.tick(start);

        state.apply_server_event(roger_protocol::ServerEvent::WorkersUpdated(vec![
            WorkerNodeView {
                id: "mini".into(),
                name: "Mac Mini".into(),
                status: WorkerNodeStatus::Online,
                mismatch: Some(WorkerMismatchKind::BuildMismatch),
                update_available: true,
                update_status: WorkerUpdateStatus {
                    state: WorkerUpdateState::Uploading,
                    ..Default::default()
                },
                ..Default::default()
            },
        ]));

        assert!(!state.worker_alert_minimized());
        assert_eq!(state.worker_alert_due_in(), Some(WORKER_ALERT_AUTO_MINIMIZE_MS));

        state.tick(start + 4_999);
        assert!(!state.worker_alert_minimized());
        assert_eq!(state.worker_alert_due_in(), Some(1));

        let hold = state.hover_actions(Some("version-mismatch-open-workers"), None);
        assert_eq!(hold, vec![UiAction::from(ShellAction::HoldWorkerAlert)]);
        for action in hold {
            state.apply_action(action);
        }
        assert_eq!(state.worker_alert_due_in(), None);

        state.tick(start + 15_000);
        assert!(!state.worker_alert_minimized());

        let release = state.hover_actions(None, None);
        assert_eq!(release, vec![UiAction::from(ShellAction::ReleaseWorkerAlert)]);
        for action in release {
            state.apply_action(action);
        }
        assert_eq!(state.worker_alert_due_in(), Some(1));

        assert!(state.tick(start + 15_001));
        assert!(state.worker_alert_minimized());
        assert_eq!(state.worker_alert_due_in(), None);

        state.apply_action(ShellAction::ExpandWorkerAlert.into());
        assert!(!state.worker_alert_minimized());
        assert_eq!(state.worker_alert_due_in(), Some(WORKER_ALERT_AUTO_MINIMIZE_MS));

        state.apply_action(ShellAction::MinimizeWorkerAlert.into());
        assert!(state.worker_alert_minimized());

        let mut updated = state.workers.clone();
        updated[0].update_status.state = WorkerUpdateState::Failed;
        updated[0].update_status.error = Some("checksum mismatch".into());
        state.apply_server_event(roger_protocol::ServerEvent::WorkersUpdated(updated));
        assert!(!state.worker_alert_minimized());
        assert_eq!(state.worker_alert_due_in(), Some(WORKER_ALERT_AUTO_MINIMIZE_MS));

        assert!(state.tick(start + 20_001));
        assert!(state.worker_alert_minimized());

        state.apply_server_event(roger_protocol::ServerEvent::WorkersUpdated(Vec::new()));
        assert_eq!(state.worker_mismatch_alert(), None);
        assert!(!state.worker_alert_minimized());
    }

    #[test]
    fn worker_upgrade_already_up_to_date_shows_note_instead_of_restarting_toast() {
        let mut state = live_state();
        let worker = WorkerNodeView {
            id: "node_pi5".into(),
            name: "Raspberry Pi 5".into(),
            status: WorkerNodeStatus::Online,
            mismatch: Some(WorkerMismatchKind::WorkerNewer),
            update_status: WorkerUpdateStatus {
                state: WorkerUpdateState::Idle,
                error: Some("Raspberry Pi 5 is already running origin/main (ec2e3a5d40a1).".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        state.apply_response(
            &roger_protocol::ApiCommand::Worker(roger_protocol::WorkerCommand::Upgrade {
                id: "node_pi5".into(),
            }),
            roger_protocol::ApiResponse::Worker(roger_protocol::WorkerReply::Upgrade(Box::new(
                worker,
            ))),
        );
        assert_eq!(
            state.status_toast.as_deref(),
            Some("Raspberry Pi 5 is already running origin/main (ec2e3a5d40a1).")
        );
        assert_eq!(state.status_toast_variant, ToastVariant::Info);
        let alert = state.worker_mismatch_alert().expect("mismatch alert");
        assert_eq!(alert.severity, WorkerAlertSeverity::Warning);
        assert_eq!(
            alert.detail,
            "Raspberry Pi 5 is already running origin/main (ec2e3a5d40a1)."
        );
    }
}
