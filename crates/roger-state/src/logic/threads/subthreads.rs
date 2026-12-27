use super::text::{locale_cmp_numeric, utf16_len, utf16_prefix};
use super::thread_blocking::is_thread_blocked;
use super::time::parse_ms;
use crate::logic::review::checks::{review_checks, ReviewCheckItem, ReviewCheckTone};
use crate::logic::review::review_card::DiffSizeStats;
use roger_protocol::{GitDiffResponse, OrchArtifact, OrchTask, OrchTaskStatus, TaskTestRun};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SubthreadState {
    Ready,
    Updating,
    Asking,
    Stopped,
    Failed,
}

/// why: Paused only because its sub-threads are still going, so it reads as Working. On hold wins.
pub fn is_waiting_on_subthreads(task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Paused
        && task.unfinished_subthreads > 0
        && !task.waits_held
        && !is_thread_blocked(task)
}

pub fn parent_of<'a>(
    task: &OrchTask,
    task_by_id: impl FnOnce(&str) -> Option<&'a OrchTask>,
) -> Option<&'a OrchTask> {
    let parent_id = task.parent_task_id.as_deref().filter(|id| !id.is_empty())?;
    task_by_id(parent_id)
}

/// why: a mixed team's lead merges its writers' work and carries on without being asked.
pub fn is_writer_thread(task: &OrchTask) -> bool {
    task.task_class.as_deref() == Some("writer")
}

pub fn is_open_subthread(task: &OrchTask) -> bool {
    task.acknowledged_at.as_deref().is_none_or(str::is_empty)
        && task.status != OrchTaskStatus::Cancelled
}

pub fn open_subthreads<'a>(subs: &[&'a OrchTask]) -> Vec<&'a OrchTask> {
    subs.iter()
        .copied()
        .filter(|task| is_open_subthread(task))
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SubthreadGroups<'a> {
    pub top_level: Vec<&'a OrchTask>,
    pub by_parent: HashMap<&'a str, Vec<&'a OrchTask>>,
}

pub fn group_subthreads<'a>(
    tasks: impl IntoIterator<Item = &'a OrchTask>,
) -> SubthreadGroups<'a> {
    let tasks: Vec<&OrchTask> = tasks.into_iter().collect();
    let ids: HashSet<&str> = tasks.iter().map(|task| task.id.as_str()).collect();
    let mut groups = SubthreadGroups::default();
    for task in tasks {
        match task.parent_task_id.as_deref().filter(|id| ids.contains(id)) {
            Some(parent_id) => groups.by_parent.entry(parent_id).or_default().push(task),
            None => groups.top_level.push(task),
        }
    }
    for subs in groups.by_parent.values_mut() {
        subs.sort_by_cached_key(|task| parse_ms(&task.created_at));
        for same_time in
            subs.chunk_by_mut(|a, b| parse_ms(&a.created_at) == parse_ms(&b.created_at))
        {
            same_time.sort_by(|a, b| locale_cmp_numeric(&a.title, &b.title));
        }
    }
    groups
}

pub fn subthread_state(task: &OrchTask) -> SubthreadState {
    match task.status {
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => SubthreadState::Ready,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => SubthreadState::Asking,
        OrchTaskStatus::Paused => SubthreadState::Stopped,
        OrchTaskStatus::Failed | OrchTaskStatus::Cancelled => SubthreadState::Failed,
        _ => SubthreadState::Updating,
    }
}

pub fn subthread_state_label(task: &OrchTask, has_card: bool) -> &'static str {
    match task.status {
        OrchTaskStatus::Cancelled => "Cancelled",
        OrchTaskStatus::Failed => "Failed",
        _ if task
            .acknowledged_at
            .as_deref()
            .is_some_and(|at| !at.is_empty()) =>
        {
            "Closed"
        }
        OrchTaskStatus::NeedsApproval => "Needs approval",
        OrchTaskStatus::NeedsDecision => "Has a question",
        _ if has_card => "Needs approval",
        OrchTaskStatus::Completed | OrchTaskStatus::ReadyToShip => "Ready",
        OrchTaskStatus::Paused => "Stopped",
        OrchTaskStatus::Queued => "Queued",
        OrchTaskStatus::Testing => "Testing",
        _ => "Building",
    }
}

fn count_state(subs: &[&OrchTask], state: SubthreadState) -> usize {
    subs.iter()
        .filter(|task| subthread_state(task) == state)
        .count()
}

pub fn describe_group_progress(parent: &OrchTask, open_subs: &[&OrchTask]) -> String {
    let unsettled = count_state(open_subs, SubthreadState::Updating)
        + count_state(open_subs, SubthreadState::Asking);
    if parent.status == OrchTaskStatus::Running && unsettled == 0 {
        return if open_subs.iter().any(|task| is_writer_thread(task)) {
            "Checking the work".into()
        } else {
            "Comparing results".into()
        };
    }
    let ready = count_state(open_subs, SubthreadState::Ready);
    format!("{ready} of {} ready", open_subs.len())
}

pub fn describe_result_counts(subs: &[&OrchTask]) -> String {
    [
        (SubthreadState::Ready, "ready"),
        (SubthreadState::Updating, "updating"),
        (SubthreadState::Asking, "waiting for you"),
        (SubthreadState::Stopped, "stopped"),
        (SubthreadState::Failed, "failed"),
    ]
    .into_iter()
    .map(|(state, word)| (count_state(subs, state), word))
    .filter(|(count, _)| *count > 0)
    .map(|(count, word)| format!("{count} {word}"))
    .collect::<Vec<_>>()
    .join(", ")
}

fn shared_prefix_len(titles: &[&str]) -> usize {
    let [first, rest @ ..] = titles else { return 0 };
    if rest.is_empty() {
        return 0;
    }
    let common = first
        .char_indices()
        .find(|(index, c)| rest.iter().any(|title| !title[*index..].starts_with(*c)))
        .map_or(first.len(), |(index, _)| index);
    let shared = first[..common].rfind(' ').map_or(0, |space| space + 1);
    if titles.iter().any(|title| title.len() <= shared) {
        0
    } else {
        shared
    }
}

pub fn short_subthread_names<'a>(subs: &[&'a OrchTask]) -> Vec<&'a str> {
    let titles: Vec<&str> = subs.iter().map(|task| task.title.trim()).collect();
    let shared = shared_prefix_len(&titles);
    titles.into_iter().map(|title| &title[shared..]).collect()
}

fn leading_letter(name: &str) -> Option<&str> {
    let bytes = name.as_bytes();
    let len = match bytes {
        [b'A'..=b'Z', ..] => 1,
        [b'0'..=b'9', b'0'..=b'9', ..] => 2,
        [b'0'..=b'9', ..] => 1,
        _ => return None,
    };
    let rest = name[len..].strip_prefix(['.', ':', ')'])?;
    rest.starts_with(char::is_whitespace).then(|| &name[..len])
}

pub fn button_name(name: &str) -> String {
    if let Some(letter) = leading_letter(name) {
        return letter.to_owned();
    }
    if utf16_len(name) > 28 {
        format!("{}…", utf16_prefix(name, 27).trim_end())
    } else {
        name.to_owned()
    }
}

fn picked_label(verb: &str, empty: &str, names: &[&str]) -> String {
    match names {
        [] => empty.to_owned(),
        [one] => format!("{verb} with {}", button_name(one)),
        [one, two] => format!("{verb} with {} and {}", button_name(one), button_name(two)),
        _ => format!("{verb} with {} picked", names.len()),
    }
}

pub fn continue_label(names: &[&str]) -> String {
    picked_label("Continue", "Pick one to continue", names)
}

pub fn plan_label(names: &[&str]) -> String {
    picked_label("Plan", "Draft plan", names)
}

pub fn pick_result_artifact<'a>(newest_first: &[&'a OrchArtifact]) -> Option<&'a OrchArtifact> {
    newest_first
        .iter()
        .find(|artifact| is_page(artifact) || is_picture(artifact))
        .or(newest_first.first())
        .copied()
}

pub fn is_page(artifact: &OrchArtifact) -> bool {
    matches!(artifact.kind.as_str(), "mockup" | "design")
}

pub fn is_picture(artifact: &OrchArtifact) -> bool {
    artifact.kind == "image"
}

pub fn summary_line(summary: &str) -> String {
    let line = summary
        .split('\n')
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    line.trim_start_matches(|c: char| c.is_whitespace() || "#>*-".contains(c))
        .replace("**", "")
        .replace("__", "")
        .replace('`', "")
        .trim()
        .to_owned()
}

pub struct CompareFactInput<'a> {
    pub task: &'a OrchTask,
    pub has_card: bool,
    pub model_label: String,
    pub now_ms: i64,
    pub diff: Option<&'a GitDiffResponse>,
    pub run: Option<&'a TaskTestRun>,
    pub artifact_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareFactRow {
    pub key: &'static str,
    pub label: &'static str,
    pub values: [String; 2],
}

pub fn format_run_duration(elapsed_ms: i64) -> Option<String> {
    if elapsed_ms <= 0 {
        return None;
    }
    if elapsed_ms < 1_000 {
        return Some("<1s".to_string());
    }
    let total_secs = elapsed_ms / 1_000;
    if total_secs < 60 {
        return Some(format!("{total_secs}s"));
    }
    let total_mins = total_secs / 60;
    let secs = total_secs % 60;
    if total_mins < 60 {
        return Some(if secs == 0 {
            format!("{total_mins}m")
        } else {
            format!("{total_mins}m {secs}s")
        });
    }
    let hours = total_mins / 60;
    let mins = total_mins % 60;
    Some(if mins == 0 {
        format!("{hours}h")
    } else {
        format!("{hours}h {mins}m")
    })
}

fn task_run_duration(task: &OrchTask, now_ms: i64) -> Option<String> {
    let start = parse_ms(&task.created_at)?;
    let end = if task.status.is_active() {
        now_ms
    } else {
        parse_ms(&task.updated_at)?
    };
    format_run_duration(end - start)
}

fn format_diff_fact(diff: Option<&GitDiffResponse>) -> Option<String> {
    let stats = diff.and_then(DiffSizeStats::from_diff)?;
    let noun = if stats.files == 1 { "file" } else { "files" };
    Some(format!(
        "{} {noun} (+{} -{})",
        stats.files, stats.additions, stats.deletions
    ))
}

fn format_check_item(item: &ReviewCheckItem) -> String {
    if item.detail.is_empty() {
        return item.label.clone();
    }
    let needs_passed = item.tone == ReviewCheckTone::Success
        && item.detail != "passed"
        && !item.detail.starts_with("exit 0");
    if needs_passed {
        format!("{} · passed ({})", item.label, item.detail)
    } else {
        format!("{} · {}", item.label, item.detail)
    }
}

fn format_checks_fact(task: &OrchTask, run: Option<&TaskTestRun>) -> Option<String> {
    let items = review_checks(task, run);
    if items.is_empty() {
        return None;
    }
    Some(
        items
            .iter()
            .map(format_check_item)
            .collect::<Vec<_>>()
            .join(", "),
    )
}

fn push_optional_row(
    rows: &mut Vec<CompareFactRow>,
    key: &'static str,
    label: &'static str,
    pair: [Option<String>; 2],
) {
    let [a, b] = pair;
    if a.is_none() && b.is_none() {
        return;
    }
    rows.push(CompareFactRow {
        key,
        label,
        values: [
            a.unwrap_or_else(|| "—".to_string()),
            b.unwrap_or_else(|| "—".to_string()),
        ],
    });
}

pub fn build_compare_fact_rows(pair: [CompareFactInput<'_>; 2]) -> Vec<CompareFactRow> {
    let [a, b] = pair;
    let mut rows = Vec::new();
    push_optional_row(
        &mut rows,
        "status",
        "Status",
        [
            Some(subthread_state_label(a.task, a.has_card).to_string()),
            Some(subthread_state_label(b.task, b.has_card).to_string()),
        ],
    );
    let model = |input: &CompareFactInput<'_>| {
        let trimmed = input.model_label.trim();
        if !trimmed.is_empty() {
            Some(trimmed.to_string())
        } else {
            let fallback = input.task.model.trim();
            (!fallback.is_empty()).then(|| fallback.to_string())
        }
    };
    push_optional_row(&mut rows, "model", "Model", [model(&a), model(&b)]);
    push_optional_row(
        &mut rows,
        "ran",
        "Ran",
        [
            task_run_duration(a.task, a.now_ms),
            task_run_duration(b.task, b.now_ms),
        ],
    );
    push_optional_row(
        &mut rows,
        "files",
        "Files",
        [format_diff_fact(a.diff), format_diff_fact(b.diff)],
    );
    push_optional_row(
        &mut rows,
        "checks",
        "Checks",
        [
            format_checks_fact(a.task, a.run),
            format_checks_fact(b.task, b.run),
        ],
    );
    if a.artifact_count > 0 || b.artifact_count > 0 {
        rows.push(CompareFactRow {
            key: "artifacts",
            label: "Artifacts",
            values: [a.artifact_count.to_string(), b.artifact_count.to_string()],
        });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::super::testing::{ids, merge, task};
    use super::super::thread_blocking::block_candidates;
    use super::super::threads_hud::{
        classify_thread_group, select_threads_hud_state, ThreadHudGroup, ThreadsHudOptions,
    };
    use super::super::time::parse_ms;
    use super::*;
    use serde_json::{json, Value};

    fn sub(id: &str, status: &str, patch: Value) -> OrchTask {
        let mut value = json!({ "parent_task_id": "parent" });
        merge(&mut value, patch);
        task(id, status, value)
    }

    fn now() -> i64 {
        parse_ms("2026-12-23T18:00:00Z").unwrap()
    }

    #[test]
    fn six_subthreads_take_one_place_in_the_list_in_the_order_they_were_started() {
        let mut tasks: Vec<_> = ["F", "E", "D", "C", "B", "A"]
            .map(|id| sub(id, "running", json!({})))
            .into();
        tasks.push(task(
            "parent",
            "paused",
            json!({ "unfinished_subthreads": 6 }),
        ));
        let groups = group_subthreads(&tasks);
        assert_eq!(ids(&groups.top_level), ["parent"]);
        assert_eq!(
            ids(&groups.by_parent["parent"]),
            ["A", "B", "C", "D", "E", "F"]
        );
        let a = tasks.iter().find(|t| t.id == "A").unwrap();
        let parent = parent_of(a, |id| tasks.iter().find(|t| t.id == id));
        assert_eq!(parent.map(|t| t.id.as_str()), Some("parent"));
    }

    #[test]
    fn older_subthreads_come_first() {
        let tasks = [
            task("parent", "paused", json!({})),
            sub(
                "A",
                "running",
                json!({ "created_at": "2026-12-23T17:59:30Z" }),
            ),
            sub("B", "running", json!({})),
        ];
        assert_eq!(
            ids(&group_subthreads(&tasks).by_parent["parent"]),
            ["B", "A"]
        );
    }

    #[test]
    fn a_subthread_whose_parent_is_gone_is_a_normal_thread() {
        let tasks = [sub("A", "completed", json!({}))];
        assert_eq!(ids(&group_subthreads(&tasks).top_level), ["A"]);
    }

    #[test]
    fn closed_and_cancelled_subthreads_are_no_longer_open() {
        let subs = [
            sub("A", "completed", json!({})),
            sub(
                "B",
                "completed",
                json!({ "acknowledged_at": "2026-12-23T17:59:30Z" }),
            ),
            sub("C", "cancelled", json!({})),
            sub("D", "failed", json!({})),
        ];
        assert_eq!(
            ids(&open_subthreads(&subs.iter().collect::<Vec<_>>())),
            ["A", "D"]
        );
    }

    #[test]
    fn a_waiting_parent_reads_as_working_and_takes_one_row() {
        let waiting = [task(
            "parent",
            "paused",
            json!({ "unfinished_subthreads": 2 }),
        )];
        assert!(is_waiting_on_subthreads(&waiting[0]));
        assert_eq!(
            classify_thread_group(&waiting[0], None),
            ThreadHudGroup::Working
        );
        let hud = select_threads_hud_state(&waiting, &ThreadsHudOptions::at(now()));
        assert_eq!(hud.visible.working.len(), 1);
        assert_eq!(hud.visible.paused.len(), 0);
    }

    #[test]
    fn a_waiting_parent_reads_as_paused_once_the_user_stops_it() {
        let held = task(
            "parent",
            "paused",
            json!({ "unfinished_subthreads": 2, "waits_held": true }),
        );
        assert!(!is_waiting_on_subthreads(&held));
        assert_eq!(classify_thread_group(&held, None), ThreadHudGroup::Paused);
    }

    #[test]
    fn a_parent_says_how_many_are_ready_then_that_it_is_comparing() {
        let waiting = task("parent", "paused", json!({ "unfinished_subthreads": 2 }));
        let running = task("parent", "running", json!({ "unfinished_subthreads": 2 }));
        let a = sub("A", "completed", json!({}));
        let b = sub("B", "running", json!({}));
        let failed = sub("B", "failed", json!({}));
        assert_eq!(describe_group_progress(&waiting, &[&a, &b]), "1 of 2 ready");
        assert_eq!(
            describe_group_progress(&running, &[&a, &failed]),
            "Comparing results"
        );
    }

    #[test]
    fn a_parent_says_it_is_checking_the_work_when_the_subthreads_are_writers() {
        let writer = sub("A", "completed", json!({ "task_class": "writer" }));
        assert!(is_writer_thread(&writer));
        assert!(!is_writer_thread(&sub("B", "completed", json!({}))));
        let running = task("parent", "running", json!({ "unfinished_subthreads": 2 }));
        assert_eq!(
            describe_group_progress(&running, &[&writer]),
            "Checking the work"
        );
    }

    #[test]
    fn result_counts_leave_out_what_there_is_none_of() {
        let subs = [
            sub("A", "completed", json!({})),
            sub("B", "ready_to_ship", json!({})),
            sub("C", "running", json!({})),
            sub("D", "failed", json!({})),
        ];
        assert_eq!(
            describe_result_counts(&subs.iter().collect::<Vec<_>>()),
            "2 ready, 1 updating, 1 failed"
        );
    }

    #[test]
    fn a_running_subthread_with_a_card_is_waiting_for_approval() {
        let running = sub("A", "running", json!({}));
        assert_eq!(subthread_state_label(&running, true), "Needs approval");
        assert_eq!(subthread_state_label(&running, false), "Building");
        let asking = sub("A", "needs_decision", json!({}));
        assert_eq!(subthread_state_label(&asking, true), "Has a question");
    }

    fn named(titles: &[&str]) -> Vec<String> {
        let subs: Vec<_> = titles
            .iter()
            .map(|title| sub("x", "completed", json!({ "title": title })))
            .collect();
        short_subthread_names(&subs.iter().collect::<Vec<_>>())
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn names_drop_the_words_every_title_starts_with() {
        assert_eq!(
            named(&["Orbit view mock A: 3D solar", "Orbit view mock B: Station"]),
            ["A: 3D solar", "B: Station"]
        );
    }

    #[test]
    fn names_are_never_cut_inside_a_word_or_down_to_nothing() {
        assert_eq!(named(&["Station", "Stationary"]), ["Station", "Stationary"]);
        assert_eq!(
            named(&["Fix login", "Fix login page"]),
            ["login", "login page"]
        );
        assert_eq!(named(&["Same title", "Same title"]), ["title", "title"]);
        assert_eq!(named(&["Only one"]), ["Only one"]);
        assert_eq!(named(&["Vue é un", "Vue è deux"]), ["é un", "è deux"]);
    }

    #[test]
    fn buttons_use_the_letter_when_there_is_one() {
        assert_eq!(continue_label(&[]), "Pick one to continue");
        assert_eq!(continue_label(&["A. Solar"]), "Continue with A");
        assert_eq!(
            continue_label(&["A. Solar", "C. Table"]),
            "Continue with A and C"
        );
        assert_eq!(
            continue_label(&["A. x", "B. x", "C. x"]),
            "Continue with 3 picked"
        );
        assert_eq!(
            continue_label(&["Solar system"]),
            "Continue with Solar system"
        );

        assert_eq!(plan_label(&[]), "Draft plan");
        assert_eq!(plan_label(&["A. Solar"]), "Plan with A");
        assert_eq!(plan_label(&["A. Solar", "C. Table"]), "Plan with A and C");
        assert_eq!(plan_label(&["A. x", "B. x", "C. x"]), "Plan with 3 picked");
        assert_eq!(plan_label(&["Solar system"]), "Plan with Solar system");
    }

    #[test]
    fn long_button_names_are_cut() {
        assert_eq!(button_name("12) Twelve"), "12");
        assert_eq!(
            button_name("A solar system with nine planets"),
            "A solar system with nine pl…"
        );
    }

    #[test]
    fn a_result_is_shown_by_its_mockup_even_when_a_document_is_newer() {
        let art = |id: &str, kind: &str| OrchArtifact {
            id: id.into(),
            kind: kind.into(),
            ..Default::default()
        };
        let (notes, page) = (art("notes", "doc"), art("page", "mockup"));
        let picked = |list: &[&OrchArtifact]| pick_result_artifact(list).map(|a| a.id.clone());
        assert_eq!(picked(&[&notes, &page]).as_deref(), Some("page"));
        assert_eq!(picked(&[&notes]).as_deref(), Some("notes"));
        assert_eq!(picked(&[]), None);
    }

    #[test]
    fn a_summary_is_shortened_to_its_first_line_without_markdown() {
        assert_eq!(
            summary_line("\n## **Solar** looks good.\n\n- detail"),
            "Solar looks good."
        );
    }

    #[test]
    fn a_parent_on_hold_reads_as_blocked_not_as_working() {
        let parent = task(
            "parent",
            "paused",
            json!({
                "unfinished_subthreads": 2,
                "blocked_by": [{ "task_id": "other", "title": "other", "outcome": null }]
            }),
        );
        assert!(!is_waiting_on_subthreads(&parent));
        assert_eq!(
            classify_thread_group(&parent, None),
            ThreadHudGroup::Blocked
        );
    }

    #[test]
    fn subthreads_can_neither_wait_nor_be_waited_for() {
        let tasks = [
            task("parent", "paused", json!({})),
            sub("A", "running", json!({})),
            task("other", "running", json!({})),
        ];
        assert!(block_candidates(&tasks, "A", &[], now()).is_empty());
        assert_eq!(
            ids(&block_candidates(&tasks, "parent", &[], now())),
            ["other"]
        );
    }

    #[test]
    fn compare_fact_rows_align_both_sides_and_omit_rows_absent_on_both() {
        let a = sub(
            "A",
            "completed",
            json!({
                "model": "claude-opus-4-6",
                "created_at": "2026-12-23T17:50:00Z",
                "updated_at": "2026-12-23T17:52:14Z",
                "loop_config": { "mode": "shell_check", "verify_command": "cargo test" },
                "loop_state": {
                    "iteration": 1,
                    "phase": "stopped",
                    "last_check": { "iteration": 1, "passed": true, "exit_code": 0, "duration_ms": 1800 }
                }
            }),
        );
        let b = sub(
            "B",
            "ready_to_ship",
            json!({
                "model": "claude-sonnet-4-6",
                "created_at": "2026-12-23T17:50:00Z",
                "updated_at": "2026-12-23T17:50:48Z"
            }),
        );
        let diff_a = GitDiffResponse {
            available: true,
            files: vec![
                roger_protocol::GitDiffFile {
                    path: "src/a.rs".into(),
                    additions: 40,
                    deletions: 12,
                    ..Default::default()
                },
                roger_protocol::GitDiffFile {
                    path: "src/b.rs".into(),
                    additions: 5,
                    deletions: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let rows = build_compare_fact_rows([
            CompareFactInput {
                task: &a,
                has_card: false,
                model_label: "Claude Opus 4.6".into(),
                now_ms: now(),
                diff: Some(&diff_a),
                run: None,
                artifact_count: 3,
            },
            CompareFactInput {
                task: &b,
                has_card: false,
                model_label: "Claude Sonnet 4.6".into(),
                now_ms: now(),
                diff: None,
                run: None,
                artifact_count: 0,
            },
        ]);
        let pairs: Vec<_> = rows
            .iter()
            .map(|r| (r.key, r.values[0].as_str(), r.values[1].as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("status", "Ready", "Ready"),
                ("model", "Claude Opus 4.6", "Claude Sonnet 4.6"),
                ("ran", "2m 14s", "48s"),
                ("files", "2 files (+45 -14)", "—"),
                ("checks", "cargo test · passed (1.8s)", "—"),
                ("artifacts", "3", "0"),
            ]
        );

        let bare_a = sub(
            "A",
            "completed",
            json!({ "model": "", "created_at": "", "updated_at": "" }),
        );
        let bare_b = sub(
            "B",
            "failed",
            json!({ "model": "", "created_at": "", "updated_at": "" }),
        );
        let bare = build_compare_fact_rows([
            CompareFactInput {
                task: &bare_a,
                has_card: false,
                model_label: String::new(),
                now_ms: now(),
                diff: None,
                run: None,
                artifact_count: 0,
            },
            CompareFactInput {
                task: &bare_b,
                has_card: false,
                model_label: String::new(),
                now_ms: now(),
                diff: None,
                run: None,
                artifact_count: 0,
            },
        ]);
        let bare_keys: Vec<_> = bare.iter().map(|r| r.key).collect();
        assert_eq!(bare_keys, vec!["status"]);
    }
}
