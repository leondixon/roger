use roger_core::{ToastVariant, UiAction};
use roger_protocol::{
    ApiCommand, ApiResponse, BaseSyncOutcome, OrchEvent, OriginSync, Project, ProjectCommand,
    ProjectOriginStatus, ProjectReply, ServerEvent, SetProjectOriginReq, StateSnapshotBundle,
};
use roger_state::features::shell::PROJECT_ORIGIN_URL;
use roger_state::{AppState, BackendEffect, ConnectionStatus};

fn live_state() -> AppState {
    let mut state = AppState::empty_live("http://127.0.0.1:47821", false);
    state.connection = ConnectionStatus::Connected;
    state.projects = vec![
        Project {
            id: "proj_a".to_string(),
            name: "Alpha".to_string(),
            ..Default::default()
        },
        Project {
            id: "proj_b".to_string(),
            name: "Beta".to_string(),
            ..Default::default()
        },
    ];
    state
}

#[test]
fn orch_event_upserts_project_origin_status() {
    let mut state = live_state();
    state.apply_server_event(ServerEvent::OrchestratorEvent(
        OrchEvent::ProjectOriginStatus {
            project_id: "proj_a".to_string(),
            origin_url: Some("git@github.com:org/alpha.git".to_string()),
            hub: BaseSyncOutcome::UpToDate,
            workers: vec![(
                "worker_1".to_string(),
                OriginSync::AuthFailed {
                    error: "Permission denied".to_string(),
                },
            )],
        },
    ));

    let status = state
        .project_origin_status("proj_a")
        .expect("origin status stored");
    assert_eq!(
        status.origin_url.as_deref(),
        Some("git@github.com:org/alpha.git")
    );
    assert_eq!(status.hub, BaseSyncOutcome::UpToDate);
    assert_eq!(status.workers.len(), 1);
}

#[test]
fn bootstrap_enqueues_origin_statuses_and_reply_populates_map() {
    let mut state = live_state();
    state.apply_bootstrap(StateSnapshotBundle::default());
    let effects = state.take_effects();
    let enqueued = effects.iter().any(|effect| {
        matches!(
            effect,
            BackendEffect::Api(cmd) if matches!(cmd.as_ref(), ApiCommand::Project(ProjectCommand::OriginStatuses {}))
        )
    });
    assert!(enqueued);

    let cmd = ApiCommand::Project(ProjectCommand::OriginStatuses {});
    let reply = ApiResponse::Project(ProjectReply::OriginStatuses(Box::new(vec![
        ProjectOriginStatus {
            project_id: "proj_a".to_string(),
            origin_url: Some("git@github.com:org/alpha.git".to_string()),
            hub: BaseSyncOutcome::UpToDate,
            workers: Vec::new(),
        },
        ProjectOriginStatus {
            project_id: "proj_b".to_string(),
            origin_url: Some("git@github.com:org/beta.git".to_string()),
            hub: BaseSyncOutcome::SkippedDirty { behind: 3 },
            workers: Vec::new(),
        },
    ])));
    state.apply_response(&cmd, reply);

    assert_eq!(state.project_origin_statuses.len(), 2);
    assert_eq!(
        state.project_origin_status("proj_b").map(|s| &s.hub),
        Some(&BaseSyncOutcome::SkippedDirty { behind: 3 })
    );
}

#[test]
fn sync_origin_reply_upserts_and_sets_outcome_specific_toast() {
    let mut state = live_state();
    let cmd = ApiCommand::Project(ProjectCommand::SyncOrigin {
        project_id: "proj_a".to_string(),
    });

    let cases = [
        (
            BaseSyncOutcome::FastForwarded {
                from: "111".to_string(),
                to: "222".to_string(),
            },
            ToastVariant::Success,
        ),
        (BaseSyncOutcome::UpToDate, ToastVariant::Info),
        (
            BaseSyncOutcome::SkippedDirty { behind: 2 },
            ToastVariant::Info,
        ),
        (
            BaseSyncOutcome::SkippedDiverged {
                ahead: 1,
                behind: 3,
            },
            ToastVariant::Info,
        ),
        (
            BaseSyncOutcome::FetchFailed {
                error: "network down".to_string(),
            },
            ToastVariant::Error,
        ),
    ];

    for (outcome, expected_variant) in cases {
        state.apply_response(
            &cmd,
            ApiResponse::Project(ProjectReply::SyncOrigin(Box::new(ProjectOriginStatus {
                project_id: "proj_a".to_string(),
                origin_url: Some("git@github.com:org/alpha.git".to_string()),
                hub: outcome.clone(),
                workers: Vec::new(),
            }))),
        );
        assert_eq!(
            state.project_origin_status("proj_a").map(|s| &s.hub),
            Some(&outcome)
        );
        assert_eq!(state.status_toast_variant, expected_variant);
        assert!(state.status_toast.is_some());
    }
}

#[test]
fn origin_url_input_submits_set_origin_and_clears_field_on_reply() {
    let mut state = live_state();
    state.apply_action(UiAction::InputChanged {
        id: PROJECT_ORIGIN_URL.to_string(),
        text: "  git@github.com:org/alpha.git  ".to_string(),
    });
    assert_eq!(
        state.project_origin_url(),
        "  git@github.com:org/alpha.git  "
    );

    let effect = state
        .set_project_origin("proj_a")
        .expect("set origin effect");
    let expected_cmd = ProjectCommand::SetOrigin {
        project_id: "proj_a".to_string(),
        body: SetProjectOriginReq {
            origin_url: "git@github.com:org/alpha.git".to_string(),
        },
    };
    assert_eq!(
        effect,
        BackendEffect::Api(Box::new(ApiCommand::Project(expected_cmd.clone())))
    );
    assert!(state.is_setting_project_origin("proj_a"));

    state.apply_response(
        &ApiCommand::Project(expected_cmd),
        ApiResponse::Project(ProjectReply::SetOrigin(Box::new(ProjectOriginStatus {
            project_id: "proj_a".to_string(),
            origin_url: Some("git@github.com:org/alpha.git".to_string()),
            hub: BaseSyncOutcome::UpToDate,
            workers: Vec::new(),
        }))),
    );
    assert!(!state.is_setting_project_origin("proj_a"));
    assert_eq!(state.project_origin_url(), "");
    assert_eq!(state.status_toast_variant, ToastVariant::Success);
    assert_eq!(
        state
            .project_origin_status("proj_a")
            .and_then(|s| s.origin_url.as_deref()),
        Some("git@github.com:org/alpha.git")
    );
}

#[test]
fn behind_origin_pill_respects_selection_and_loading_state() {
    let mut state = live_state();
    state.project_origin_statuses.insert(
        "proj_a".to_string(),
        ProjectOriginStatus {
            project_id: "proj_a".to_string(),
            origin_url: Some("git@github.com:org/alpha.git".to_string()),
            hub: BaseSyncOutcome::UpToDate,
            workers: Vec::new(),
        },
    );
    state.project_origin_statuses.insert(
        "proj_b".to_string(),
        ProjectOriginStatus {
            project_id: "proj_b".to_string(),
            origin_url: Some("git@github.com:org/beta.git".to_string()),
            hub: BaseSyncOutcome::SkippedDirty { behind: 4 },
            workers: Vec::new(),
        },
    );

    let pill = state.behind_origin_pill().expect("fallback to any behind project");
    assert_eq!(pill.project_id, "proj_b");
    assert_eq!(pill.project_name, "Beta");
    assert_eq!(pill.behind, 4);
    assert!(!pill.busy);

    state.selected_project = Some("proj_a".to_string());
    assert!(state.behind_origin_pill().is_none());

    state.selected_project = Some("proj_b".to_string());
    let effect = state.apply_action(UiAction::run(ProjectCommand::SyncOrigin {
        project_id: "proj_b".to_string(),
    }));
    assert!(effect.is_some());

    let loading_pill = state.behind_origin_pill().expect("pill stays visible while syncing");
    assert!(loading_pill.busy);
}

#[test]
fn demo_state_includes_origin_sync_examples() {
    let state = AppState::demo();
    let has_up_to_date = state
        .project_origin_statuses
        .values()
        .any(|s| matches!(s.hub, BaseSyncOutcome::UpToDate));
    let has_behind_two = state
        .project_origin_statuses
        .values()
        .any(|s| matches!(s.hub, BaseSyncOutcome::SkippedDirty { behind: 2 }));
    let has_worker_auth_failed = state
        .project_origin_statuses
        .values()
        .flat_map(|s| &s.workers)
        .any(|(_, sync)| matches!(sync, OriginSync::AuthFailed { .. }));

    assert!(has_up_to_date);
    assert!(has_behind_two);
    assert!(has_worker_auth_failed);
}
