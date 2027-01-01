use super::ProjectWriteError;
use super::super::Database;
use roger_backend_models::models::{CreateChatReq, CreateProjectReq, UpdateProjectReq};

#[test]
fn test_project_crud_and_unlink_on_delete() {
    let db = Database::open_in_memory().unwrap();
    let proj = db
        .create_project(CreateProjectReq {
            name: "Roger".into(),
            description: "Main repo".into(),
            path: Some("/tmp/roger".into()),
            github: None,
            color: "#1884fc".into(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    let chat = db
        .create_chat(CreateChatReq {
            title: Some("Repo chat".into()),
            model: None,
            project_id: Some(proj.id.clone()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(chat.project_id.as_deref(), Some(proj.id.as_str()));

    assert!(db.delete_project(&proj.id).unwrap());
    let reloaded = db.get_chat(&chat.id).unwrap().unwrap();
    assert_eq!(reloaded.project_id, None);
}

#[test]
fn create_and_update_project_ticket_prefix_validation_and_conflicts() {
    let db = Database::open_in_memory().unwrap();
    let roger = db
        .create_project(CreateProjectReq {
            name: "roger".into(),
            description: String::new(),
            path: None,
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: None,
            linear_project_ids: None,
            ticket_prefix: None,
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(roger.ticket_prefix, "ROGER");

    let custom = db
        .create_project(CreateProjectReq {
            name: "custom".into(),
            description: String::new(),
            path: None,
            github: None,
            color: String::new(),
            default_use_worktree: None,
            auto_push_on_merge: None,
            auto_merge_base: None,
            linear_team_keys: Some(vec!["ENG".into()]),
            linear_project_ids: None,
            ticket_prefix: Some(" eng ".into()),
            run_commands: None,
            default_node_id: None,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(custom.ticket_prefix, "ENG");

    let invalid = db.create_project(CreateProjectReq {
        name: "bad".into(),
        description: String::new(),
        path: None,
        github: None,
        color: String::new(),
        default_use_worktree: None,
        auto_push_on_merge: None,
        linear_team_keys: None,
        linear_project_ids: None,
        ticket_prefix: Some("R".into()),
        run_commands: None,
        default_node_id: None,
        ..Default::default()
    });
    assert!(matches!(invalid, Err(ProjectWriteError::Invalid(_))));

    let conflict = db.create_project(CreateProjectReq {
        name: "dup".into(),
        description: String::new(),
        path: None,
        github: None,
        color: String::new(),
        default_use_worktree: None,
        auto_push_on_merge: None,
        linear_team_keys: None,
        linear_project_ids: None,
        ticket_prefix: Some("roger".into()),
        run_commands: None,
        default_node_id: None,
        ..Default::default()
    });
    assert!(matches!(conflict, Err(ProjectWriteError::Conflict(_))));

    let empty_update = db.update_project(
        &custom.id,
        UpdateProjectReq {
            ticket_prefix: Some("   ".into()),
            ..Default::default()
        },
    );
    assert!(matches!(empty_update, Err(ProjectWriteError::Invalid(_))));

    let conflict_update = db.update_project(
        &custom.id,
        UpdateProjectReq {
            ticket_prefix: Some("ROGER".into()),
            ..Default::default()
        },
    );
    assert!(matches!(
        conflict_update,
        Err(ProjectWriteError::Conflict(_))
    ));

    let renamed = db
        .update_project(
            &custom.id,
            UpdateProjectReq {
                ticket_prefix: Some("cstm".into()),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(renamed.ticket_prefix, "CSTM");
}

#[test]
fn project_auto_merge_base_defaults_true_and_round_trips_false() {
    let db = Database::open_in_memory().unwrap();
    let default_proj = db
        .create_project(CreateProjectReq {
            name: "DefaultBaseSync".into(),
            ..Default::default()
        })
        .unwrap();
    assert!(default_proj.auto_merge_base);
    assert!(db.get_project(&default_proj.id).unwrap().unwrap().auto_merge_base);

    let updated = db
        .update_project(
            &default_proj.id,
            UpdateProjectReq {
                auto_merge_base: Some(false),
                ..Default::default()
            },
        )
        .unwrap()
        .unwrap();
    assert!(!updated.auto_merge_base);
    assert!(!db.get_project(&default_proj.id).unwrap().unwrap().auto_merge_base);

    let explicit_false = db
        .create_project(CreateProjectReq {
            name: "NoAutoMergeBase".into(),
            auto_merge_base: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert!(!explicit_false.auto_merge_base);
    assert!(!db.get_project(&explicit_false.id).unwrap().unwrap().auto_merge_base);
}
