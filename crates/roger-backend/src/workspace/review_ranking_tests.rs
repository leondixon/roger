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
