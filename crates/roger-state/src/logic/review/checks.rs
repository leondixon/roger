use crate::logic::threads::test_results::{
    normalize_check_command, ParsedTestResults, TestResultsFormat,
};
use roger_protocol::{
    LoopMode, LoopPhase, LoopStopReason, OrchLoopCheckResult, OrchLoopConfig, OrchLoopState,
    OrchTask, OrchTaskStatus, TaskTestRun,
};

const MAX_COMMAND_CHARS: usize = 28;
const MAX_TAIL_CHARS: usize = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewCheckTone {
    Success,
    Danger,
    Warning,
    Accent,
    Neutral,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewCheckTarget {
    Activity,
    Run,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewCheckItem {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub tooltip: String,
    pub tone: ReviewCheckTone,
    pub target: ReviewCheckTarget,
}

pub fn review_checks(task: &OrchTask, run: Option<&TaskTestRun>) -> Vec<ReviewCheckItem> {
    let mut items = Vec::new();
    if let Some(item) = loop_check_item(task.loop_config.as_ref(), task.loop_state.as_ref()) {
        items.push(item);
    }
    if let Some(run) = run {
        items.push(test_run_item(run));
    }
    if items.is_empty() && task.status == OrchTaskStatus::Testing {
        items.push(ReviewCheckItem {
            id: "testing".to_string(),
            label: "Final checks".to_string(),
            detail: "running".to_string(),
            tooltip: "Final checks are running — click to view Activity".to_string(),
            tone: ReviewCheckTone::Accent,
            target: ReviewCheckTarget::Activity,
        });
    }
    items
}

pub fn dedup_checks_against_test_results(
    items: Vec<ReviewCheckItem>,
    task: &OrchTask,
    run: Option<&TaskTestRun>,
    test_results: &[&ParsedTestResults],
) -> Vec<ReviewCheckItem> {
    if test_results.is_empty() {
        return items;
    }
    let test_commands: Vec<String> = test_results
        .iter()
        .filter_map(|parsed| parsed.command.as_deref())
        .map(normalize_check_command)
        .filter(|cmd| !cmd.is_empty())
        .collect();
    let has_cargo_test = test_results
        .iter()
        .any(|parsed| parsed.format == TestResultsFormat::CargoTest);

    let matches_test = |raw_cmd: Option<&str>| -> bool {
        let Some(cmd) = raw_cmd.map(normalize_check_command).filter(|c| !c.is_empty()) else {
            return false;
        };
        if test_commands.iter().any(|tc| tc == &cmd) {
            return true;
        }
        has_cargo_test && (cmd == "cargo test" || cmd.starts_with("cargo test "))
    };

    items
        .into_iter()
        .filter(|item| {
            if item.tone == ReviewCheckTone::Accent {
                return true;
            }
            if item.id == "loop-check" {
                let verify = task
                    .loop_config
                    .as_ref()
                    .and_then(|c| c.verify_command.as_deref());
                return !matches_test(verify);
            }
            if item.id.starts_with("run-") {
                let run_cmd = run.map(|r| r.command.as_str());
                return !matches_test(run_cmd);
            }
            true
        })
        .collect()
}

pub fn format_check_duration(duration_ms: u64) -> String {
    if duration_ms < 1000 {
        format!("{duration_ms}ms")
    } else if duration_ms < 60_000 {
        format!("{:.1}s", duration_ms as f64 / 1000.0)
    } else {
        let total_secs = duration_ms / 1000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        if secs == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {secs}s")
        }
    }
}

pub fn compact_command_label(command: &str) -> String {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let first_line = trimmed.lines().next().unwrap_or(trimmed).trim();
    match first_line.char_indices().nth(MAX_COMMAND_CHARS) {
        Some((end, _)) => format!("{}…", first_line[..end].trim_end()),
        None => first_line.to_string(),
    }
}

fn loop_check_item(
    config: Option<&OrchLoopConfig>,
    state: Option<&OrchLoopState>,
) -> Option<ReviewCheckItem> {
    let state = state?;
    let label = loop_check_label(config);
    if let Some(check) = state.last_check.as_ref() {
        return Some(completed_loop_check_item(label, config, check));
    }
    if state.phase == LoopPhase::Checking {
        let iter = state.iteration.max(1);
        return Some(ReviewCheckItem {
            id: "loop-check".to_string(),
            label,
            detail: format!("checking #{iter}"),
            tooltip: format!("Verification check running (iteration {iter}) — click to view Activity"),
            tone: ReviewCheckTone::Accent,
            target: ReviewCheckTarget::Activity,
        });
    }
    if state.phase == LoopPhase::Stopped {
        let (detail, tone, reason) = match state.stop_reason {
            Some(LoopStopReason::CheckTimeout) => (
                "timed out".to_string(),
                ReviewCheckTone::Warning,
                "Verification check timed out",
            ),
            Some(LoopStopReason::TurnError) => (
                "error".to_string(),
                ReviewCheckTone::Danger,
                "Loop stopped on turn error",
            ),
            Some(LoopStopReason::RepeatedFailure) => (
                "failed".to_string(),
                ReviewCheckTone::Danger,
                "Stopped after repeated identical failure",
            ),
            Some(LoopStopReason::MaxIterations) => (
                "cap".to_string(),
                ReviewCheckTone::Warning,
                "Stopped at max iterations",
            ),
            _ => return None,
        };
        return Some(ReviewCheckItem {
            id: "loop-check".to_string(),
            label,
            detail,
            tooltip: format!("{reason} — click to view Activity"),
            tone,
            target: ReviewCheckTarget::Activity,
        });
    }
    None
}

fn loop_check_label(config: Option<&OrchLoopConfig>) -> String {
    if let Some(command) = config
        .and_then(|c| c.verify_command.as_deref())
        .map(compact_command_label)
        .filter(|c| !c.is_empty())
    {
        return command;
    }
    match config.map(|c| c.mode) {
        Some(LoopMode::SelfCheck) => "Self-check".to_string(),
        _ => "Loop check".to_string(),
    }
}

fn completed_loop_check_item(
    label: String,
    config: Option<&OrchLoopConfig>,
    check: &OrchLoopCheckResult,
) -> ReviewCheckItem {
    let duration = (check.duration_ms > 0).then(|| format_check_duration(check.duration_ms));
    let (status_text, tone) = if check.passed {
        ("passed".to_string(), ReviewCheckTone::Success)
    } else if check.timed_out {
        ("timed out".to_string(), ReviewCheckTone::Warning)
    } else {
        let text = match check.exit_code {
            Some(code) => format!("exit {code}"),
            None => "failed".to_string(),
        };
        (text, ReviewCheckTone::Danger)
    };
    let detail = match (check.passed, duration.as_deref()) {
        (true, Some(dur)) => dur.to_string(),
        (true, None) => status_text.clone(),
        (false, Some(dur)) => format!("{status_text} · {dur}"),
        (false, None) => status_text.clone(),
    };
    let mut tooltip = String::new();
    if let Some(command) = config
        .and_then(|c| c.verify_command.as_deref())
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        tooltip.push_str(command);
        tooltip.push('\n');
    }
    let iter = check.iteration.max(1);
    match duration.as_deref() {
        Some(dur) => tooltip.push_str(&format!("Iteration {iter}: {status_text} ({dur})")),
        None => tooltip.push_str(&format!("Iteration {iter}: {status_text}")),
    }
    let tail = check.output_tail.trim();
    if !tail.is_empty() {
        let excerpt = match tail.char_indices().nth(MAX_TAIL_CHARS) {
            Some((end, _)) => format!("{}…", tail[..end].trim_end()),
            None => tail.to_string(),
        };
        tooltip.push_str("\n\n");
        tooltip.push_str(&excerpt);
    }
    ReviewCheckItem {
        id: "loop-check".to_string(),
        label,
        detail,
        tooltip,
        tone,
        target: ReviewCheckTarget::Activity,
    }
}

fn test_run_item(run: &TaskTestRun) -> ReviewCheckItem {
    let label = if !run.label.trim().is_empty() {
        compact_command_label(&run.label)
    } else {
        let cmd = compact_command_label(&run.command);
        if cmd.is_empty() {
            "Test run".to_string()
        } else {
            cmd
        }
    };
    let (detail, tone) = match (run.status.as_str(), run.exit_code) {
        ("running", _) => ("running".to_string(), ReviewCheckTone::Accent),
        (_, Some(0)) => ("exit 0".to_string(), ReviewCheckTone::Success),
        (_, Some(code)) => (format!("exit {code}"), ReviewCheckTone::Danger),
        ("exited", None) => ("exited".to_string(), ReviewCheckTone::Neutral),
        (other, None) if !other.trim().is_empty() => {
            (other.trim().to_string(), ReviewCheckTone::Neutral)
        }
        _ => ("run".to_string(), ReviewCheckTone::Neutral),
    };
    let mut tooltip = if run.command.trim().is_empty() {
        label.clone()
    } else {
        run.command.trim().to_string()
    };
    tooltip.push_str(&format!("\nStatus: {detail} — click to open Run logs"));
    ReviewCheckItem {
        id: format!("run-{}", run.id),
        label,
        detail,
        tooltip,
        tone,
        target: ReviewCheckTarget::Run,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_task() -> OrchTask {
        OrchTask {
            id: "otask_1".to_string(),
            status: OrchTaskStatus::ReadyToShip,
            ..OrchTask::default()
        }
    }

    #[test]
    fn empty_when_no_checks_or_runs() {
        let task = base_task();
        assert!(review_checks(&task, None).is_empty());
    }

    #[test]
    fn formats_passed_loop_check_with_command_and_duration() {
        let mut task = base_task();
        task.loop_config = Some(OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("cargo test -p roger-state".to_string()),
            ..OrchLoopConfig::default()
        });
        task.loop_state = Some(OrchLoopState {
            iteration: 2,
            phase: LoopPhase::Stopped,
            stop_reason: Some(LoopStopReason::Passed),
            last_check: Some(OrchLoopCheckResult {
                iteration: 2,
                passed: true,
                exit_code: Some(0),
                duration_ms: 1840,
                output_tail: "test result: ok. 42 passed".to_string(),
                ..OrchLoopCheckResult::default()
            }),
            ..OrchLoopState::default()
        });
        let checks = review_checks(&task, None);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].label, "cargo test -p roger-state");
        assert_eq!(checks[0].detail, "1.8s");
        assert_eq!(checks[0].tone, ReviewCheckTone::Success);
        assert_eq!(checks[0].target, ReviewCheckTarget::Activity);
        assert!(checks[0].tooltip.contains("42 passed"));
    }

    #[test]
    fn formats_failed_and_timed_out_loop_checks() {
        let mut task = base_task();
        task.loop_config = Some(OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("npm test".to_string()),
            ..OrchLoopConfig::default()
        });
        task.loop_state = Some(OrchLoopState {
            iteration: 3,
            phase: LoopPhase::Stopped,
            last_check: Some(OrchLoopCheckResult {
                iteration: 3,
                passed: false,
                exit_code: Some(2),
                duration_ms: 650,
                output_tail: "FAIL src/app.test.ts".to_string(),
                ..OrchLoopCheckResult::default()
            }),
            ..OrchLoopState::default()
        });
        let failed = review_checks(&task, None);
        assert_eq!(failed[0].tone, ReviewCheckTone::Danger);
        assert_eq!(failed[0].detail, "exit 2 · 650ms");

        task.loop_state.as_mut().unwrap().last_check.as_mut().unwrap().timed_out = true;
        task.loop_state.as_mut().unwrap().last_check.as_mut().unwrap().duration_ms = 120_000;
        let timed_out = review_checks(&task, None);
        assert_eq!(timed_out[0].tone, ReviewCheckTone::Warning);
        assert_eq!(timed_out[0].detail, "timed out · 2m");
    }

    #[test]
    fn combines_loop_check_and_test_run() {
        let mut task = base_task();
        task.loop_config = Some(OrchLoopConfig {
            mode: LoopMode::SelfCheck,
            ..OrchLoopConfig::default()
        });
        task.loop_state = Some(OrchLoopState {
            iteration: 1,
            phase: LoopPhase::Stopped,
            last_check: Some(OrchLoopCheckResult {
                iteration: 1,
                passed: true,
                duration_ms: 0,
                ..OrchLoopCheckResult::default()
            }),
            ..OrchLoopState::default()
        });
        let run = TaskTestRun {
            id: "run_1".to_string(),
            label: "Dev tests".to_string(),
            command: "cargo test".to_string(),
            status: "exited".to_string(),
            exit_code: Some(1),
            ..TaskTestRun::default()
        };
        let checks = review_checks(&task, Some(&run));
        assert_eq!(checks.len(), 2);
        assert_eq!(checks[0].label, "Self-check");
        assert_eq!(checks[0].detail, "passed");
        assert_eq!(checks[1].label, "Dev tests");
        assert_eq!(checks[1].detail, "exit 1");
        assert_eq!(checks[1].tone, ReviewCheckTone::Danger);
        assert_eq!(checks[1].target, ReviewCheckTarget::Run);
    }

    #[test]
    fn shows_testing_chip_when_task_is_testing_without_other_checks() {
        let mut task = base_task();
        task.status = OrchTaskStatus::Testing;
        let checks = review_checks(&task, None);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].label, "Final checks");
        assert_eq!(checks[0].tone, ReviewCheckTone::Accent);
    }

    #[test]
    fn truncates_long_commands_cleanly() {
        let short = compact_command_label("cargo clippy --workspace --all-targets -- -D warnings");
        assert!(short.ends_with('…'));
        assert!(short.chars().count() <= MAX_COMMAND_CHARS + 1);
    }

    #[test]
    fn deduplicates_loop_check_and_run_matching_test_results_command() {
        let mut task = base_task();
        task.loop_config = Some(OrchLoopConfig {
            mode: LoopMode::ShellCheck,
            verify_command: Some("npm test".to_string()),
            ..OrchLoopConfig::default()
        });
        task.loop_state = Some(OrchLoopState {
            iteration: 1,
            phase: LoopPhase::Stopped,
            last_check: Some(OrchLoopCheckResult {
                iteration: 1,
                passed: true,
                exit_code: Some(0),
                duration_ms: 900,
                ..OrchLoopCheckResult::default()
            }),
            ..OrchLoopState::default()
        });
        let run = TaskTestRun {
            id: "r1".to_string(),
            label: "Tests".to_string(),
            command: "npm test".to_string(),
            status: "exited".to_string(),
            exit_code: Some(0),
            ..TaskTestRun::default()
        };
        let parsed = crate::logic::threads::test_results::parse_test_results(
            r#"{"command": "npm test", "cases": [{"name": "a", "status": "passed"}]}"#,
        );
        let checks = review_checks(&task, Some(&run));
        assert_eq!(checks.len(), 2);
        let deduped = dedup_checks_against_test_results(checks, &task, Some(&run), &[&parsed]);
        assert!(deduped.is_empty());

        let clippy_run = TaskTestRun {
            id: "r2".to_string(),
            label: "Clippy".to_string(),
            command: "cargo clippy".to_string(),
            status: "exited".to_string(),
            exit_code: Some(0),
            ..TaskTestRun::default()
        };
        let checks = review_checks(&task, Some(&clippy_run));
        let deduped =
            dedup_checks_against_test_results(checks, &task, Some(&clippy_run), &[&parsed]);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].label, "Clippy");
    }
}
