use super::*;

fn hunk(key: &str, path: &str, level: ReviewLevel, verdict: HunkVerdict, rule: Option<&str>) -> ReviewHunk {
    ReviewHunk {
        key: key.to_string(),
        path: path.to_string(),
        level,
        verdict,
        area: "Area".to_string(),
        rule: rule.map(str::to_string),
        patch: "@@ -1 +1 @@\n+x\n".to_string(),
        ..Default::default()
    }
}

fn sample() -> HunkReview {
    use HunkVerdict::*;
    use ReviewLevel::*;
    HunkReview {
        hunks: vec![
            hunk("guard", "a.rs", High, Review, Some("a check was removed")),
            hunk("routine", "b.rs", High, Review, None),
            hunk("vague", "c.rs", Medium, Unranked, None),
            hunk("specific", "c.rs", Medium, Unranked, None),
            hunk("surprise", "d.ts", Low, Skim, None),
            hunk("import", "d.ts", Low, Mechanical, None),
            hunk("missed", "e.rs", Medium, Unranked, None),
        ],
        ..Default::default()
    }
}

fn reply(prompt: &RankingPrompt, entries: &[(&str, &str)], stories: &[(&str, &[&str])]) -> String {
    let id = |key: &str| prompt.ids.iter().find(|(_, (k, _))| k == key).unwrap().0.clone();
    let hunks: Vec<String> = entries.iter().map(|(k, f)| format!("{{\"id\":\"{}\",{f}}}", id(k))).collect();
    let stories: Vec<String> = stories
        .iter()
        .map(|(title, keys)| {
            let ids: Vec<String> = keys.iter().map(|k| format!("\"{}\"", id(k))).collect();
            format!("{{\"title\":\"{title}\",\"summary\":\"s\",\"ids\":[{}]}}", ids.join(","))
        })
        .collect();
    format!("Here you go:\n{{\"hunks\":[{}],\"stories\":[{}]}}", hunks.join(","), stories.join(","))
}

fn ranked(entries: &[(&str, &str)], stories: &[(&str, &[&str])]) -> HunkReview {
    let mut review = sample();
    let prompt = build_prompt(&review, &ChangeIntent::default(), None);
    let ranking = parse_ranking(&reply(&prompt, entries, stories), &prompt).unwrap();
    finish_review(&mut review, Some(&ranking));
    review
}

fn verdict(review: &HunkReview, key: &str) -> HunkVerdict {
    review.hunks.iter().find(|h| h.key == key).unwrap().verdict
}

#[test]
fn the_model_cannot_collapse_a_safety_rule_but_can_explain_away_high() {
    let review = ranked(
        &[
            ("guard", "\"level\":\"low\",\"routine\":\"trust me\""),
            ("routine", "\"routine\":\"Passes the id straight through\""),
        ],
        &[],
    );
    assert_eq!(verdict(&review, "guard"), HunkVerdict::Review);
    assert_eq!(review.hunks[0].level, ReviewLevel::High);
    assert_eq!(verdict(&review, "routine"), HunkVerdict::Skim);
    assert_eq!(review.hunks[1].reason.as_deref(), Some("Passes the id straight through"));
}

#[test]
fn internal_logic_is_shown_only_with_a_specific_check() {
    let review = ranked(
        &[
            ("vague", "\"check\":\"Core logic\""),
            ("specific", "\"check\":\"If the lookup fails, later members are skipped\""),
        ],
        &[],
    );
    assert_eq!(verdict(&review, "vague"), HunkVerdict::Skim);
    assert_eq!(verdict(&review, "specific"), HunkVerdict::Review);
    assert_eq!(verdict(&review, "missed"), HunkVerdict::Unranked);
    assert_eq!(review.state, RankingState::Ranked);
}

#[test]
fn unasked_work_is_shown_and_mechanical_hunks_stay_collapsed() {
    let review = ranked(&[("surprise", "\"off_task\":\"Also renames the button\"")], &[]);
    assert_eq!(verdict(&review, "surprise"), HunkVerdict::Review);
    assert_eq!(review.hunks[4].off_task.as_deref(), Some("Also renames the button"));
    assert_eq!(verdict(&review, "import"), HunkVerdict::Mechanical);
}

#[test]
fn stories_hold_each_hunk_once_and_leave_unranked_ones_outside() {
    let review = ranked(
        &[("specific", "\"check\":\"If the lookup fails, later members are skipped\"")],
        &[("Lookup", &["specific", "vague", "missed"]), ("Again", &["specific"]), ("Quiet", &["surprise"])],
    );
    let keys: Vec<&String> = review.stories.iter().flat_map(|s| &s.hunk_keys).collect();
    let unique: std::collections::HashSet<_> = keys.iter().collect();
    assert_eq!(keys.len(), unique.len());
    assert!(!keys.iter().any(|k| *k == "vague" || *k == "missed"));
    assert!(review.stories.iter().all(|s| s.title != "Again" && s.title != "Quiet"));
    // Review hunks the model left out of every story are still grouped.
    assert!(keys.iter().any(|k| *k == "guard") && keys.iter().any(|k| *k == "routine"));
}

#[test]
fn rules_alone_group_by_area_and_leave_the_rest_unranked() {
    let mut review = sample();
    finish_review(&mut review, None);
    assert_eq!(review.state, RankingState::RulesOnly);
    assert_eq!(review.stories.len(), 1);
    assert_eq!(review.stories[0].hunk_keys, ["guard", "routine"]);
}

#[test]
fn replies_without_usable_json_are_errors() {
    let prompt = build_prompt(&sample(), &ChangeIntent::default(), None);
    assert!(parse_ranking("sorry", &prompt).is_err());
    assert!(parse_ranking("{\"hunks\":[{\"id\":\"h99\"}]}", &prompt).is_err());
}

#[test]
fn the_model_setting_is_split_into_model_and_effort_for_claude() {
    assert_eq!(claude_model_args("sonnet-high"), ["--model", "sonnet", "--effort", "high"]);
    assert_eq!(claude_model_args("claude:opus-orchestrator-max"), ["--model", "opus", "--effort", "max"]);
    assert_eq!(claude_model_args("haiku"), ["--model", "haiku"]);
    assert!(claude_model_args("").is_empty());
}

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
