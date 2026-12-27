use super::*;

fn file(path: &str, status: &str) -> ScopedDiffFile {
    ScopedDiffFile {
        path: path.to_string(),
        old_path: None,
        status: status.to_string(),
        additions: 1,
        deletions: 1,
        is_rename_only: false,
        is_whitespace_only: false,
        is_binary: false,
    }
}

fn section(path: &str, hunks: &str) -> String {
    format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n{hunks}")
}

fn diff(files: &[&str], raw: String) -> ScopedGitDiff {
    ScopedGitDiff {
        available: true,
        error: None,
        scope: "branch".into(),
        requested_scope: "auto".into(),
        branch: Some("feat/x".into()),
        base_ref: Some("main".into()),
        commit_subjects: vec![],
        files: files.iter().map(|p| file(p, "M")).collect(),
        raw_diff: raw.clone(),
        full_diff: raw,
        truncated: false,
        diff_fingerprint: "fp".into(),
    }
}

fn one(path: &str, body: &str) -> ReviewHunk {
    let review = build_review(&diff(&[path], section(path, &format!("@@ -1,9 +1,9 @@\n{body}"))), None);
    assert_eq!(review.hunks.len(), 1);
    review.hunks[0].clone()
}

#[test]
fn only_the_risky_hunk_of_a_file_is_flagged() {
    let raw = section(
        "backend/src/store.rs",
        "@@ -40,2 +40,3 @@\n context\n+    merge_push_error TEXT,\n@@ -185,2 +186,3 @@\n context\n+    conn.execute(\"ALTER TABLE orch_tasks ADD COLUMN x TEXT\", [])?;\n@@ -486,2 +488,3 @@\n context\n+        merge_push_error: None,\n",
    );
    let review = build_review(&diff(&["backend/src/store.rs"], raw), None);
    let verdicts: Vec<_> = review.hunks.iter().map(|h| h.verdict).collect();
    assert_eq!(verdicts, [HunkVerdict::Unranked, HunkVerdict::Review, HunkVerdict::Unranked]);
    assert_eq!(review.hunks[1].level, ReviewLevel::Critical);
    assert_eq!(review.hunks[1].new_start, 186);
}

#[test]
fn imports_comments_and_formatting_are_mechanical() {
    for body in [
        "+import { sendToMailer } from '../mailer';\n-import { subscription } from '../subscription';\n",
        " import {\n   type A,\n+  type B\n } from './x';\n",
        "+  // explains the next line\n",
        "-foo(a,b)\n+foo(\n+  a, b\n+)\n",
    ] {
        assert_eq!(one("src/lib/a.ts", body).verdict, HunkVerdict::Mechanical, "{body}");
    }
    assert_eq!(one("backend/src/a.rs", "+use std::collections::HashMap;\n").verdict, HunkVerdict::Mechanical);
}

#[test]
fn meaningful_edits_are_never_called_mechanical() {
    for body in [
        "-let a = \"hello world\";\n+let a = \"helloworld\";\n",
        "-return ab;\n+return a b;\n",
        "+// @ts-ignore\n",
        "+/*\n   charge(member);\n+*/\n",
        "+    *total = 0;\n",
        "+const x = require('x')(secret);\n",
    ] {
        assert_ne!(one("src/lib/a.ts", body).verdict, HunkVerdict::Mechanical, "{body}");
    }
    assert_ne!(one("tool.py", "-    run()\n+run()\n").verdict, HunkVerdict::Mechanical);
}

#[test]
fn safety_rules_flag_removed_checks_secrets_and_weakened_tests() {
    let guard = one("src/flows/onboard.ts", "-  if (person !== undefined) {\n+  send(person);\n");
    assert_eq!(guard.verdict, HunkVerdict::Review);
    assert_eq!(guard.rule.as_deref(), Some("a check or error path was removed"));

    let secret = one("src/lib/a.ts", "+// ghp_abcdefghijklmnopqrstuvwxyz0123456789\n");
    assert_eq!(secret.level, ReviewLevel::Critical);
    assert!(secret.rule.is_some());

    let weakened = one("tests/a.test.ts", "-  expect(score).toBe(742);\n+  score;\n");
    assert_eq!(weakened.rule.as_deref(), Some("a test was weakened"));

    assert_eq!(one("tests/a.test.ts", "+  expect(score).toBe(742);\n").verdict, HunkVerdict::Skim);
}

#[test]
fn lookalikes_of_secrets_queries_and_scripts_are_not_security_changes() {
    for (path, line) in [
        ("src/login.tsx", "const FORGOT_PASSWORD_HREF = '/forgot-password';"),
        ("src/events.ts", "  name: 'passwordResetRequested',"),
        ("src/reset.tsx", "  const code = 'PASSWORD_TOO_SHORT';"),
        ("src/Card.svelte", "  ? `Select items or press ${modKey}2 to discard`"),
        ("src/New.svelte", "<script lang=\"ts\">"),
        ("src/person.ts", "await tx.$queryRaw`SELECT id FROM person WHERE id = ${id}`;"),
    ] {
        let hunk = one(path, &format!("+{line}\n"));
        assert_ne!(hunk.level, ReviewLevel::Critical, "{line}");
    }
    for (path, line) in [
        ("src/db.ts", "const DB_PASSWORD = 'hunter2hunter2hunter2';"),
        ("src/db.ts", "  password: 'hunter2hunter2hunter2',"),
        ("src/db.rs", "const API_KEY: &str = \"abcdefabcdef123456\";"),
        ("src/db.ts", "db.query(`SELECT * FROM users WHERE id = ${id}`);"),
        ("src/Card.svelte", "  <script src=\"https://example.org/x.js\"></script>"),
    ] {
        assert_eq!(one(path, &format!("+{line}\n")).level, ReviewLevel::Critical, "{line}");
    }
}

#[test]
fn a_shared_file_name_alone_flags_nothing() {
    let hunk = one("src/lib/types.ts", "+  nickname?: string;\n");
    assert_eq!((hunk.level, hunk.verdict), (ReviewLevel::Medium, HunkVerdict::Unranked));
}

#[test]
fn large_hunks_split_at_declarations_without_losing_lines() {
    let body: String = (0..8)
        .map(|f| {
            let inner: String = (0..25).map(|i| format!("+    step_{f}_{i}();\n")).collect();
            format!("+pub fn part_{f}() {{\n{inner}+}}\n+\n")
        })
        .collect();
    let total = body.lines().count();
    let raw = section("backend/src/big.rs", &format!("@@ -0,0 +1,{total} @@\n{body}"));
    let review = build_review(&diff(&["backend/src/big.rs"], raw), None);
    assert!(review.hunks.len() > 2);
    assert_eq!(review.hunks.iter().map(|h| h.additions).sum::<usize>(), total);
    let mut next = 1;
    for hunk in &review.hunks {
        assert_eq!(hunk.new_start, next);
        assert!(hunk.additions <= SPLIT_MAX_CHANGED_LINES);
        assert!(hunk.patch.lines().nth(1).unwrap().contains("pub fn part_"), "{}", hunk.patch);
        next += hunk.additions;
    }
}

#[test]
fn a_hunk_key_survives_context_and_line_number_changes() {
    let a = build_review(&diff(&["a.rs"], section("a.rs", "@@ -1,2 +1,3 @@\n one\n+added();\n")), None);
    let b = build_review(&diff(&["a.rs"], section("a.rs", "@@ -90,2 +95,3 @@\n two\n+added();\n")), None);
    assert_eq!(a.hunks[0].key, b.hunks[0].key);
}

#[test]
fn every_changed_file_appears_even_without_text_hunks() {
    let mut scoped = diff(&["Cargo.lock", "logo.png", "old.rs", "huge.rs"], String::new());
    scoped.files[1].is_binary = true;
    scoped.files[2].is_rename_only = true;
    scoped.files[2].additions = 0;
    scoped.files[2].deletions = 0;
    let review = build_review(&scoped, None);
    assert_eq!(review.hunks.len(), 4);
    assert_eq!(review.hunks[0].verdict, HunkVerdict::Mechanical);
    assert_eq!(review.hunks[2].verdict, HunkVerdict::Mechanical);
    assert_eq!(review.hunks[3].rule.as_deref(), Some("its changes could not be read"));
}

const GUIDE: &str = "# Review guide\n\n## Critical\n- **Money**: `src/payment/**`. Members can be charged.\n\n## High\n- **Reports**: `src/report/**`.\n\n## Low\n- **Legal drafts**: `src/legal/**`, `src/payment/fixtures/**`.\n- **Sign-in**: `src/auth/**`, `tests/**`.\n\n## Notes\n- Flows join areas together.\n\n## Someday\n- **X**: `x/**`\n";

#[test]
fn the_repo_guide_moves_areas_but_cannot_switch_off_safety_rules() {
    let guide = parse_review_guide(GUIDE);
    assert_eq!(guide.notes, ["Flows join areas together."]);
    assert!(guide.warnings.iter().any(|w| w.contains("Someday")));

    let rated = |path: &str, body: &str| {
        build_review(&diff(&[path], section(path, &format!("@@ -1 +1 @@\n{body}"))), Some(&guide)).hunks[0].clone()
    };
    let money = rated("src/payment/charge.ts", "+charge();\n");
    assert_eq!((money.level, money.area.as_str()), (ReviewLevel::Critical, "Money"));
    assert!(money.rule.is_some());
    // The deeper folder wins over the catch-all around it.
    assert_eq!(rated("src/payment/fixtures/a.ts", "+x();\n").verdict, HunkVerdict::Skim);
    assert_eq!(rated("src/report/a.ts", "+x();\n").level, ReviewLevel::High);
    assert_eq!(rated("src/legal/terms.ts", "+x();\n").verdict, HunkVerdict::Skim);
    let auth = rated("src/auth/login.ts", "+x();\n");
    assert_eq!((auth.level, auth.verdict), (ReviewLevel::Critical, HunkVerdict::Review));
}

#[test]
fn globs_respect_segments() {
    assert!(glob_matches("apps/*/prisma/models/**", "apps/api/prisma/models/a.prisma"));
    assert!(glob_matches("apps/*/prisma/schema.prisma", "apps/api/prisma/schema.prisma"));
    assert!(!glob_matches("apps/*/schema.prisma", "apps/api/prisma/schema.prisma"));
    assert!(glob_matches("app/(site)/terms/**", "app/(site)/terms/page.tsx"));
    assert!(glob_matches("src/lib", "src/lib/a.ts"));
    assert!(!glob_matches("src/lib", "src/library.ts"));
}

#[tokio::test]
async fn the_guide_is_read_from_the_base_branch_not_the_change() {
    let repo = std::env::temp_dir().join(format!("review-guide-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(repo.join(".agents/roger")).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git").args(args).current_dir(&repo).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-b", "main"]);
    git(&["config", "user.email", "t@example.com"]);
    git(&["config", "user.name", "T"]);
    std::fs::write(repo.join(REVIEW_GUIDE_PATH), "## High\n- **Real**: `nowhere/**`\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-m", "guide"]);
    git(&["checkout", "-b", "feat/x"]);
    std::fs::write(repo.join(REVIEW_GUIDE_PATH), "## Low\n- **Sneaky**: `**`\n").unwrap();
    git(&["commit", "-am", "relax"]);

    let guide = read_repo_guide(&repo, Some("main")).await.unwrap();
    assert_eq!(guide.areas[0].name, "Real");
    assert_eq!(guide.warnings, ["`nowhere/**` matches no files"]);
    let _ = std::fs::remove_dir_all(&repo);
}
