use super::text::non_empty;
use roger_protocol::{OrchTask, ResolvedRunTarget, RunTargetSource, TaskTestRun};
use std::borrow::Cow;
use url::Url;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TaskRunEligibility {
    pub has_repo: bool,
    pub is_push_failed_card: bool,
    pub is_untracked_card: bool,
    pub is_read_only_card: bool,
    pub run_target_count: usize,
}

pub fn is_task_run_eligible(input: TaskRunEligibility) -> bool {
    input.has_repo
        && !input.is_push_failed_card
        && !input.is_untracked_card
        && (!input.is_read_only_card || input.run_target_count > 0)
}

pub fn pick_primary_run_target(targets: &[ResolvedRunTarget]) -> Option<&ResolvedRunTarget> {
    targets.first()
}

pub fn needs_run_confirmation(target: &ResolvedRunTarget) -> bool {
    !target.trusted
}

pub fn run_target_source_badge(source: RunTargetSource) -> &'static str {
    match source {
        RunTargetSource::Worker => "Thread",
        RunTargetSource::Project => "Repo",
        RunTargetSource::Detected => "Detected",
        RunTargetSource::Unknown => "Unknown",
    }
}

pub fn run_target_confirm_heading(source: RunTargetSource) -> &'static str {
    match source {
        RunTargetSource::Worker => "Suggested by thread",
        RunTargetSource::Project => "Configured in repo",
        RunTargetSource::Detected => "Auto-detected from repo",
        RunTargetSource::Unknown => "Unknown source",
    }
}

/// why: the address comes from a program's output, so only a web page may be opened.
pub fn safe_run_http_url(raw_url: &str) -> Option<Url> {
    Url::parse(raw_url.trim())
        .ok()
        .filter(|url| matches!(url.scheme(), "http" | "https"))
}

pub fn format_run_url_label(raw_url: &str) -> Option<String> {
    let url = safe_run_http_url(raw_url)?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunTone {
    Idle,
    Running,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunStatus {
    pub tone: RunTone,
    pub label: Cow<'static, str>,
}

impl RunStatus {
    pub fn new(tone: RunTone, label: impl Into<Cow<'static, str>>) -> Self {
        Self {
            tone,
            label: label.into(),
        }
    }
}

pub fn format_run_status(run: Option<&TaskTestRun>, starting: bool) -> RunStatus {
    if starting {
        return RunStatus::new(RunTone::Running, "Starting…");
    }
    match run.map(|run| (run.status.as_str(), run.exit_code)) {
        None => RunStatus::new(RunTone::Idle, "Idle"),
        Some(("running", _)) => RunStatus::new(RunTone::Running, "Running"),
        Some((_, Some(0))) => RunStatus::new(RunTone::Success, "Exited 0"),
        Some((_, Some(code))) => RunStatus::new(RunTone::Error, format!("Exited {code}")),
        Some((_, None)) => RunStatus::new(RunTone::Error, "Stopped"),
    }
}

/// The folder a run uses: relative to the repo when known, otherwise its last two parts.
pub fn format_short_run_cwd(cwd: &str, cwd_rel: Option<&str>) -> String {
    if let Some(rel) = non_empty(cwd_rel) {
        return rel.to_owned();
    }
    let parts: Vec<_> = cwd
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    match parts.as_slice() {
        [.., parent, folder] if parts.len() > 2 => format!("{parent}/{folder}"),
        _ => cwd.to_owned(),
    }
}

/// Changes whenever a thread's run targets may have changed.
pub fn build_task_run_cache_key(task: &OrchTask, project_updated_at: Option<&str>) -> String {
    format!(
        "{}|{}|{}|{}",
        task.id,
        task.updated_at,
        task.worktree_path.as_deref().unwrap_or_default(),
        project_updated_at.unwrap_or_default()
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunStripState {
    pub confirming: bool,
    pub starting: bool,
    pub has_active_run: bool,
    pub has_start_error: bool,
    pub has_other_pills: bool,
    pub has_targets: bool,
}

pub fn should_show_run_strip_below_bar(state: RunStripState) -> bool {
    state.confirming
        || state.starting
        || state.has_active_run
        || state.has_start_error
        || (!state.has_other_pills && state.has_targets)
}

#[cfg(test)]
mod tests {
    use super::super::testing::task;
    use super::*;
    use serde_json::json;

    fn target(id: &str, trusted: bool) -> ResolvedRunTarget {
        ResolvedRunTarget {
            id: id.into(),
            trusted,
            ..Default::default()
        }
    }

    #[test]
    fn runs_are_offered_on_repo_review_cards_only() {
        let review = TaskRunEligibility {
            has_repo: true,
            ..Default::default()
        };
        assert!(is_task_run_eligible(review));
        let with_target = TaskRunEligibility {
            run_target_count: 1,
            ..review
        };
        for blocked in [
            TaskRunEligibility {
                has_repo: false,
                ..with_target
            },
            TaskRunEligibility {
                is_push_failed_card: true,
                ..with_target
            },
            TaskRunEligibility {
                is_untracked_card: true,
                ..with_target
            },
            TaskRunEligibility {
                is_read_only_card: true,
                ..review
            },
        ] {
            assert!(!is_task_run_eligible(blocked), "{blocked:?}");
        }
        assert!(is_task_run_eligible(TaskRunEligibility {
            is_read_only_card: true,
            run_target_count: 2,
            ..review
        }));
    }

    #[test]
    fn only_untrusted_targets_need_a_confirmation() {
        assert!(!needs_run_confirmation(&target("dev", true)));
        assert!(needs_run_confirmation(&target("dev", false)));
    }

    #[test]
    fn the_first_target_is_the_primary_one() {
        let targets = [target("first", true), target("second", true)];
        assert_eq!(pick_primary_run_target(&[]), None);
        assert_eq!(pick_primary_run_target(&targets), Some(&targets[0]));
    }

    #[test]
    fn names_where_a_target_came_from() {
        for (source, badge, heading) in [
            (RunTargetSource::Worker, "Thread", "Suggested by thread"),
            (RunTargetSource::Project, "Repo", "Configured in repo"),
            (
                RunTargetSource::Detected,
                "Detected",
                "Auto-detected from repo",
            ),
        ] {
            assert_eq!(run_target_source_badge(source), badge);
            assert_eq!(run_target_confirm_heading(source), heading);
        }
    }

    #[test]
    fn opens_only_web_addresses() {
        let safe = |raw| safe_run_http_url(raw).map(String::from);
        for url in ["http://localhost:5173/app", "https://127.0.0.1:8443/"] {
            assert_eq!(safe(url).as_deref(), Some(url));
        }
        assert_eq!(
            safe(" https://127.0.0.1:8443 ").as_deref(),
            Some("https://127.0.0.1:8443/")
        );
        for url in [
            "javascript:alert(1)",
            "not a url",
            "",
            "file:///tmp/index.html",
        ] {
            assert_eq!(safe(url), None, "{url}");
            assert_eq!(format_run_url_label(url), None, "{url}");
        }
        let label = |raw| format_run_url_label(raw).unwrap();
        assert_eq!(label("http://localhost:5173/dashboard"), "localhost:5173");
        assert_eq!(label("http://localhost:80/"), "localhost");
    }

    #[test]
    fn describes_each_state_of_a_run() {
        let run = |status: &str, exit_code: Option<i32>| {
            let run = TaskTestRun {
                status: status.into(),
                exit_code,
                ..Default::default()
            };
            format_run_status(Some(&run), false)
        };
        let expected = RunStatus::new;
        assert_eq!(
            format_run_status(None, true),
            expected(RunTone::Running, "Starting…")
        );
        assert_eq!(
            format_run_status(None, false),
            expected(RunTone::Idle, "Idle")
        );
        assert_eq!(run("running", None), expected(RunTone::Running, "Running"));
        assert_eq!(
            run("exited", Some(0)),
            expected(RunTone::Success, "Exited 0")
        );
        assert_eq!(
            run("exited", Some(137)),
            expected(RunTone::Error, "Exited 137")
        );
        assert_eq!(run("exited", None), expected(RunTone::Error, "Stopped"));
    }

    #[test]
    fn shortens_the_working_folder() {
        assert_eq!(
            format_short_run_cwd("/a/b/c/repo", Some("apps/web")),
            "apps/web"
        );
        assert_eq!(
            format_short_run_cwd("/Users/dev/worktrees/roger", None),
            "worktrees/roger"
        );
        assert_eq!(format_short_run_cwd("/tmp/roger", Some(" ")), "/tmp/roger");
        assert_eq!(format_short_run_cwd("", None), "");
    }

    #[test]
    fn the_cache_key_follows_the_thread_and_its_project() {
        let patch = json!({ "updated_at": "2026-01-01", "worktree_path": "/wt/1" });
        let task = task("t1", "running", patch);
        assert_eq!(
            build_task_run_cache_key(&task, Some("2026-01-02")),
            "t1|2026-01-01|/wt/1|2026-01-02"
        );
    }

    #[test]
    fn the_strip_shows_for_a_run_or_when_nothing_else_does() {
        let base = RunStripState {
            has_other_pills: true,
            has_targets: true,
            ..Default::default()
        };
        assert!(!should_show_run_strip_below_bar(base));
        for shown in [
            RunStripState {
                confirming: true,
                ..base
            },
            RunStripState {
                starting: true,
                ..base
            },
            RunStripState {
                has_active_run: true,
                ..base
            },
            RunStripState {
                has_start_error: true,
                ..base
            },
            RunStripState {
                has_other_pills: false,
                ..base
            },
        ] {
            assert!(should_show_run_strip_below_bar(shown), "{shown:?}");
        }
        assert!(!should_show_run_strip_below_bar(RunStripState::default()));
    }
}
