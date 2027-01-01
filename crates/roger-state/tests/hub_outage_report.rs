use roger_protocol::{ApiCommand, HubCommand, SettingsCommand, WorkerCommand};
use roger_state::client::ApiError;
use roger_state::{AppState, BackendEffect, ConnectionStatus, DEFAULT_BACKEND_URL};

const OUTAGE: &str = "The hub can't be reached.";

fn is_reported(command: impl Into<ApiCommand>, status: u16, message: &str) -> bool {
    let command = command.into();
    let error = ApiError {
        message: message.to_string(),
        status: Some(status),
        data: serde_json::Value::Null,
    };
    let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
    state.connection = ConnectionStatus::Connected;
    state.dev_backend_status.enabled = true;
    state.now_ms = 1_000_000;

    state.record_api_call(&command, Some(&error), 15_003);
    state.apply_failure(&command, &error);
    state.now_ms += 2_000;
    state.send_error_reports(Vec::new);

    state.take_effects().into_iter().any(|effect| {
        matches!(effect, BackendEffect::Api(command)
            if matches!(*command, ApiCommand::Settings(SettingsCommand::ReportError { .. })))
    })
}

#[test]
fn an_unreachable_hub_does_not_start_a_fix_thread() {
    assert!(!is_reported(HubCommand::UpdateStatus {}, 503, OUTAGE));
    assert!(!is_reported(HubCommand::Devices {}, 503, OUTAGE));
    assert!(!is_reported(HubCommand::PairMac {}, 503, OUTAGE));
    assert!(!is_reported(HubCommand::RevokeDevice { id: "d1".to_string() }, 503, OUTAGE));
}

#[test]
fn real_failures_are_still_reported() {
    assert!(is_reported(HubCommand::UpdateStatus {}, 500, "read hub-update.json: denied"));
    assert!(is_reported(HubCommand::Devices {}, 500, "database is locked"));
    assert!(is_reported(WorkerCommand::Compute {}, 503, "no answer"));
}
