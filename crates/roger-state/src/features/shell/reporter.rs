use crate::logic::integrations::error_reporter::{
    ApiCall, DevErrorOutcome, DevErrorReport, DevErrorReportResponse, DevErrorSource, ErrorContext,
    ErrorScene, ErrorSignal, ReporterNotice,
};
use crate::{ApiError, AppState};
use roger_core::{InspectorTab, ToastVariant, UiAction};
use roger_protocol::{ApiCommand, ErrorReport, ErrorReportResponse, SettingsCommand};

use super::ToastAction;

impl AppState {
    fn error_scene(&self) -> ErrorScene {
        let artifact_id = self
            .features
            .artifacts
            .open
            .clone()
            .filter(|_| self.inspector_tab == InspectorTab::Artifacts);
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
                task_id: self.inspector_task_id.clone(),
                artifact_id: artifact_id.filter(|_| self.inspector_task_id.is_some()),
                ..ErrorContext::default()
            },
        }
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

    pub fn report_alerts(&mut self, showing: Vec<String>) {
        let seen = &mut self.features.shell.seen_alerts;
        let new: Vec<String> = showing
            .iter()
            .filter(|message| !seen.contains(*message))
            .cloned()
            .collect();
        *seen = showing.into_iter().collect();
        for message in new {
            self.report_problem(ErrorSignal {
                source: DevErrorSource::Alert,
                message,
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
            action: Box::new(UiAction::OpenInspector {
                task_id,
                tab: InspectorTab::Activity,
            }),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BackendEffect;
    use roger_protocol::{ErrorReportSource, TaskCommand};

    fn dev_state() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:0", false);
        state.connection = crate::ConnectionStatus::Connected;
        state.dev_backend_status.enabled = true;
        state.now_ms = 1_000_000;
        state
    }

    fn reports(state: &mut AppState) -> Vec<ErrorReport> {
        state.now_ms += 2000;
        state.send_error_reports(Vec::new);
        state
            .take_effects()
            .into_iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(command) => match *command {
                    ApiCommand::Settings(SettingsCommand::ReportError { report }) => Some(report),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    fn failure(status: u16, message: &str) -> ApiError {
        ApiError {
            status: Some(status),
            ..ApiError::local(message)
        }
    }

    fn command() -> ApiCommand {
        TaskCommand::Detail {
            task_id: "t1".into(),
        }
        .into()
    }

    #[test]
    fn an_error_toast_is_reported_to_the_backend_once() {
        let mut state = dev_state();
        state.set_error_toast("The merge broke");
        let sent = reports(&mut state);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].source, ErrorReportSource::Toast);
        assert_eq!(sent[0].message, "The merge broke");
        state.set_error_toast("The merge broke");
        assert!(reports(&mut state).is_empty());
    }

    #[test]
    fn toasts_that_ask_for_no_fix_are_not_reported() {
        let mut state = dev_state();
        state.set_error_toast_no_autofix("Couldn't connect");
        state.set_warning_toast("Careful");
        state.set_error_toast("No engine is signed in. Open setup to fix it.");
        assert!(reports(&mut state).is_empty());
        let toast = state.features.shell.toasts.last().expect("toast");
        assert_eq!(toast.action.as_ref().expect("action").label, "Open setup");
    }

    #[test]
    fn a_server_error_is_reported_with_its_call_and_an_expected_one_is_not() {
        let mut state = dev_state();
        state.record_api_call(&command(), Some(&failure(500, "database is locked")), 12);
        state.set_error_toast("Couldn't load: database is locked");
        let sent = reports(&mut state);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].source, ErrorReportSource::Api);
        assert_eq!(sent[0].status, Some(500));
        assert_eq!(sent[0].api_calls.as_ref().map(Vec::len), Some(1));

        state.record_api_call(&command(), Some(&failure(409, "that thread is busy")), 3);
        state.set_error_toast("that thread is busy");
        assert!(reports(&mut state).is_empty());
    }

    #[test]
    fn nothing_is_sent_outside_dev_mode() {
        let mut state = dev_state();
        state.dev_backend_status.enabled = false;
        state.set_error_toast("The merge broke");
        assert!(reports(&mut state).is_empty());
    }

    #[test]
    fn an_inline_error_is_reported_when_it_appears_and_not_again_while_it_stays() {
        let mut state = dev_state();
        state.report_alerts(vec!["Couldn't read the diff".into()]);
        assert_eq!(reports(&mut state).len(), 1);
        state.now_ms += 60_000;
        state.report_alerts(vec!["Couldn't read the diff".into()]);
        assert!(reports(&mut state).is_empty());
    }

    #[test]
    fn a_backend_image_that_fails_is_reported_and_a_data_uri_is_not() {
        let mut state = dev_state();
        state.report_media_failure("data:image/png;base64,AAAA");
        state.report_media_failure("/api/orchestrator/tasks/t1/image?path=a.png");
        let sent = reports(&mut state);
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].source, ErrorReportSource::Media);
        assert_eq!(sent[0].task_id.as_deref(), Some("t1"));
        assert_eq!(
            sent[0].url.as_deref(),
            Some("/api/orchestrator/tasks/t1/image")
        );
    }

    #[test]
    fn giving_up_offers_the_thread_once() {
        let mut state = dev_state();
        let answer = ErrorReportResponse {
            outcome: "gave_up".into(),
            signature: "abc".into(),
            occurrences: 3,
            task_id: Some("t9".into()),
        };
        state.error_report_answered(&answer);
        state.error_report_answered(&answer);
        assert_eq!(state.features.shell.toasts.len(), 1);
        let toast = &state.features.shell.toasts[0];
        assert_eq!(toast.message, "This error came back after two fixes");
        assert_eq!(toast.action.as_ref().expect("action").label, "View thread");
    }
}
