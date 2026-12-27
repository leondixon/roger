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
