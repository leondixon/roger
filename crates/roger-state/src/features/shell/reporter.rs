use crate::logic::integrations::engine_setup::needs_setup;
use crate::logic::integrations::error_reporter::{
    ApiCall, DevErrorOutcome, DevErrorReport, DevErrorReportResponse, DevErrorSource, ErrorContext,
    ErrorScene, ErrorSignal, ReporterNotice,
};
use crate::{ApiError, AppState};
use roger_core::{InspectorTab, ToastVariant, UiAction};
use roger_protocol::{ApiCommand, ErrorReport, ErrorReportResponse, SettingsCommand, StreamTarget};

use super::ToastAction;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InlineAlert {
    pub message: String,
    pub task_id: Option<String>,
}

impl AppState {
    fn error_scene(&self) -> ErrorScene {
        let on_standalone = self.chat_card_shown();
        let task_id = (!on_standalone)
            .then(|| self.inspector_task_id.clone())
            .flatten();
        let artifact_id = self
            .features
            .artifacts
            .open
            .clone()
            .filter(|_| self.inspector_tab == InspectorTab::Artifacts && task_id.is_some());
        ErrorScene {
            view: Some(
                if self.settings_open {
                    "settings"
                } else {
                    "orchestrator"
                }
                .to_string(),
            ),
            ambient: ErrorContext {
                task_id,
                artifact_id,
                ..ErrorContext::default()
            },
        }
    }

    pub(crate) fn report_chat_stream_error(&mut self, target: &StreamTarget, error: &str) {
        if needs_setup(error) {
            return;
        }
        let (context, use_ambient) = match target {
            StreamTarget::StandaloneChat { .. } | StreamTarget::Orchestrator { .. } => {
                (ErrorContext::default(), false)
            }
            StreamTarget::DecisionChat { decision_id, .. } => (
                ErrorContext {
                    task_id: self
                        .decision_by_id(decision_id)
                        .map(|decision| decision.task_id.clone()),
                    ..ErrorContext::default()
                },
                true,
            ),
            StreamTarget::PlanSideChat { chat_id } => {
                let task_id = self
                    .features
                    .chats
                    .plan_side_chats
                    .iter()
                    .find(|chat| chat.id == *chat_id)
                    .and_then(|chat| self.decision_by_id(&chat.decision_id))
                    .map(|decision| decision.task_id.clone());
                (
                    ErrorContext {
                        task_id,
                        ..ErrorContext::default()
                    },
                    true,
                )
            }
            StreamTarget::ArtifactSideChat { chat_id } => {
                let artifact_id = self
                    .features
                    .chats
                    .artifact_side_chats
                    .iter()
                    .find(|chat| chat.id == *chat_id)
                    .map(|chat| chat.artifact_id.clone());
                let task_id = artifact_id
                    .as_deref()
                    .and_then(|id| self.artifact_by_id(id))
                    .map(|artifact| artifact.task_id.clone());
                (
                    ErrorContext {
                        task_id,
                        artifact_id,
                        ..ErrorContext::default()
                    },
                    true,
                )
            }
        };
        let mut scene = self.error_scene();
        if !use_ambient {
            scene.ambient = ErrorContext::default();
        }
        let signal = ErrorSignal {
            source: DevErrorSource::Alert,
            message: error.to_string(),
            context,
            ..ErrorSignal::default()
        };
        let _ = self
            .features
            .shell
            .reporter
            .report(signal, &scene, self.now_ms);
    }

    fn report_problem(&mut self, signal: ErrorSignal) {
        let scene = self.error_scene();
        // why: no screenshot is taken, so the request for one is left unanswered.
        let _ = self
            .features
            .shell
            .reporter
            .report(signal, &scene, self.now_ms);
    }

    pub(crate) fn report_toast(&mut self, message: &str) {
        self.report_problem(ErrorSignal {
            source: DevErrorSource::Toast,
            message: message.to_string(),
            ..ErrorSignal::default()
        });
    }

    pub fn report_alerts(&mut self, showing: Vec<InlineAlert>) {
        let seen = &mut self.features.shell.seen_alerts;
        let new: Vec<InlineAlert> = showing
            .iter()
            .filter(|alert| !seen.contains(*alert))
            .cloned()
            .collect();
        *seen = showing.into_iter().collect();
        for alert in new {
            // why: a card with an install button leaves out the words that mark a setup problem.
            let setup_problem = alert
                .task_id
                .as_deref()
                .and_then(|id| self.task_by_id(id))
                .and_then(|task| task.error.as_deref())
                .is_some_and(needs_setup);
            if setup_problem {
                continue;
            }
            self.report_problem(ErrorSignal {
                source: DevErrorSource::Alert,
                message: alert.message,
                context: ErrorContext {
                    task_id: alert.task_id,
                    ..ErrorContext::default()
                },
                ..ErrorSignal::default()
            });
        }
    }

    pub fn report_media_failure(&mut self, url: &str) {
        let path = url.split('?').next().unwrap_or_default();
        if !path.starts_with("/api/") {
            return;
        }
        let context = crate::logic::integrations::error_reporter::context_from_url(path);
        self.report_problem(ErrorSignal {
            source: DevErrorSource::Media,
            message: "Image failed to load".to_string(),
            url: Some(path.to_string()),
            context,
            ..ErrorSignal::default()
        });
    }

    // why: called before the answer is applied, so an expected failure is not reported
    // when its toast appears.
    pub fn record_api_call(
        &mut self,
        command: &ApiCommand,
        error: Option<&ApiError>,
        duration_ms: u64,
    ) {
        let request = command.request();
        let call = ApiCall {
            method: request.method.as_str().to_string(),
            path: request.path.clone(),
            status: error.map_or(Some(200), |error| error.status),
            duration_ms,
            message: error.map(|error| error.message.clone()),
        };
        let scene = self.error_scene();
        self.features
            .shell
            .reporter
            .record_api_call(&call, &scene, self.now_ms);
    }

    pub fn note_views_reloaded(&mut self) {
        let now = self.now_ms;
        self.features.shell.reporter.note_hot_update(now);
    }

    pub(crate) fn error_report_due_in(&self) -> Option<i64> {
        // why: phones are refused the report route, so a due report would wake the app forever.
        if self.is_paired_device() {
            return None;
        }
        let due = self.features.shell.reporter.due_at()?;
        Some((due - self.now_ms).max(0))
    }

    pub fn send_error_reports(&mut self, backend_log: impl FnOnce() -> Vec<String>) {
        let status = &self.dev_backend_status;
        let reporter = &mut self.features.shell.reporter;
        reporter.set_backend_state(status.state, self.now_ms);
        if status.enabled {
            reporter.enable();
        }
        let due = reporter.take_due(self.now_ms);
        if due.is_empty() {
            return;
        }
        let log = backend_log();
        for report in due {
            match to_wire(report.finish(&log, None)) {
                Ok(report) => self.enqueue(SettingsCommand::ReportError { report }),
                Err(error) => tracing::warn!("Auto-fix: could not build an error report: {error}"),
            }
        }
    }

    pub(crate) fn error_report_answered(&mut self, response: &ErrorReportResponse) {
        let response = DevErrorReportResponse {
            outcome: serde_json::from_value(response.outcome.clone().into())
                .unwrap_or(DevErrorOutcome::Unknown),
            signature: response.signature.clone(),
            occurrences: response.occurrences.max(0) as u64,
            task_id: response.task_id.clone(),
        };
        let Some(notice) = self.features.shell.reporter.handle_response(&response) else {
            return;
        };
        let task_id = response
            .task_id
            .filter(|_| notice == ReporterNotice::GaveUp);
        let view = task_id.map(|task_id| ToastAction {
            label: "View thread".into(),
            action: Box::new(UiAction::OpenThreadCard(task_id)),
        });
        self.push_toast(notice.text(), ToastVariant::Info, false, view);
    }

    pub(crate) fn error_report_failed(&mut self, error: &ApiError) {
        if let Some(warning) = self.features.shell.reporter.handle_send_failure() {
            tracing::warn!("{warning}: {error}");
        }
    }
}

fn to_wire(report: DevErrorReport) -> serde_json::Result<ErrorReport> {
    serde_json::from_value(serde_json::to_value(report)?)
}
