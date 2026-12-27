#[test]
fn test_db_persistence_for_review_rankings() {
    let db = crate::db::Database::open_in_memory().unwrap();

    db.upsert_review_ranking("chat:1", "key-a", "{\"title\":\"first\"}")
        .unwrap();
    db.upsert_review_ranking("chat:1", "key-a", "{\"title\":\"second\"}")
        .unwrap();
    assert_eq!(
        db.get_review_ranking("chat:1", "key-a").unwrap().as_deref(),
        Some("{\"title\":\"second\"}")
    );
    assert!(db.get_review_ranking("chat:1", "key-b").unwrap().is_none());
    assert!(db.get_review_ranking("task:1", "key-a").unwrap().is_none());
}

#[tokio::test]
async fn test_ranking_runs_the_model_and_reports_a_failing_one() {
    use crate::db::Database;
    use crate::models::PatchSettingsReq;
    use crate::workspace::{change_guide, git_diff, review_ranking};
    use std::fs;
    use uuid::Uuid;

    let temp_dir = std::env::temp_dir().join(format!("roger-guide-http-{}", Uuid::new_v4()));
    let repo_dir = temp_dir.join("repo");
    fs::create_dir_all(&repo_dir).unwrap();

    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "test@roger.local"]);
    git(&["config", "user.name", "Roger Test"]);
    fs::create_dir_all(repo_dir.join("backend/src")).unwrap();
    fs::write(repo_dir.join("backend/src/db.rs"), "fn init() {}\n").unwrap();
    fs::write(repo_dir.join("Cargo.lock"), "lock v1\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "initial"]);

    git(&["checkout", "-b", "feat/http-guide"]);
    fs::write(
        repo_dir.join("backend/src/db.rs"),
        "fn init() {\n    let sql = \"CREATE TABLE IF NOT EXISTS items (id TEXT);\";\n}\n",
    )
    .unwrap();
    fs::write(repo_dir.join("Cargo.lock"), "lock v1\nlock v2\nlock v3\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "Add items table"]);

    let db = Database::open_in_memory().unwrap();
    let fail_script = temp_dir.join("fail-cli.sh");
    fs::write(&fail_script, "#!/bin/sh\nexit 1\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fail_script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let fail_path = fail_script.to_string_lossy().to_string();
    db.patch_settings(PatchSettingsReq {
        antigravity_cli_path: Some(fail_path.clone()),
        claude_cli_path: Some(fail_path),
        ..Default::default()
    })
    .unwrap();

    let scoped = git_diff::capture_scoped_git_diff(
        &repo_dir,
        git_diff::normalize_guide_scope(Some("branch")),
    )
    .await;
    let rated = review_ranking::rate_diff(&repo_dir, &scoped).await;
    let intent = review_ranking::ChangeIntent {
        title: "Add items schema".into(),
        lines: vec!["Commit: Add items table".into()],
    };
    let failed = review_ranking::request_ranking(
        &rated,
        &intent,
        "claude",
        &repo_dir,
        &db.get_settings().unwrap(),
    )
    .await;
    assert!(failed.is_err());

    let ok_script = temp_dir.join("ok-claude.sh");
    fs::write(
        &ok_script,
        r#"#!/bin/sh
cat <<'EOF'
{
  "title": "Add Items SQLite Table",
  "summary": "Introduces the persisted items table in db.rs alongside lockfile refresh.",
  "hunks": [{ "id": "h2", "check": "Creates the items table; confirm it is idempotent." }],
  "stories": [{ "title": "Items table", "summary": "Adds the table.", "ids": ["h2"] }]
}
EOF
"#,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ok_script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    db.patch_settings(PatchSettingsReq {
        claude_cli_path: Some(ok_script.to_string_lossy().to_string()),
        ..Default::default()
    })
    .unwrap();

    let ranking = review_ranking::request_ranking(
        &rated,
        &intent,
        "claude",
        &repo_dir,
        &db.get_settings().unwrap(),
    )
    .await
    .unwrap();
    let mut guide = change_guide::build_deterministic_guide(&scoped, vec![]);
    review_ranking::attach_review(&mut guide, rated, Some(ranking));
    assert_eq!(guide.source, "ai");
    assert_eq!(guide.title, "Add Items SQLite Table");
    assert_eq!(guide.review.state, crate::models::RankingState::Ranked);
    assert_eq!(guide.review.hunks.len(), 2);
    assert_eq!(guide.review.stories[0].title, "Items table");

    let _ = fs::remove_dir_all(&temp_dir);
}
