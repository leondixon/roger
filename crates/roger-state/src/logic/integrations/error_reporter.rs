use super::redaction::redact;
use super::text::{
    collapse_whitespace, contains_any_word, contains_ignore_case, is_word_byte, non_empty,
    utf16_len, utf16_prefix,
};
use roger_core::DevBackendState;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const SETTLE_MS: i64 = 1000;
const MEMORY_MS: i64 = 30_000;
const THROTTLE_MS: i64 = 5000;
const RELOAD_GRACE_MS: i64 = 3000;
const HOT_UPDATE_GRACE_MS: i64 = 5000;
const API_CALLS_KEPT: usize = 20;
const CONSOLE_LINES_KEPT: usize = 30;
const BACKEND_LINES_SENT: usize = 100;
const QUEUE_MAX: usize = 50;
const MESSAGE_MAX: usize = 2000;
const STACK_MAX: usize = 6000;
const CONSOLE_LINE_MAX: usize = 1000;
/// Shorter texts ("Error", "Failed") must match exactly, or they would swallow unrelated messages.
const CONTAINMENT_MIN: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevErrorSource {
    #[default]
    Js,
    Promise,
    Api,
    Media,
    Mermaid,
    Toast,
    Alert,
    BackendCrash,
    WindowCrash,
}

impl DevErrorSource {
    fn is_displayed(self) -> bool {
        matches!(self, Self::Toast | Self::Alert)
    }

    /// A rejection is often just an un-awaited request, so expected failures apply to it too.
    fn is_suppressible(self) -> bool {
        self.is_displayed() || self == Self::Promise
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DevScreenshotRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevErrorApiCall {
    pub method: String,
    pub path: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevConsoleLevel {
    Error,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevErrorConsoleLine {
    pub level: DevConsoleLevel,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DevErrorReport {
    pub source: DevErrorSource,
    pub message: String,
    pub stack: Option<String>,
    pub component: Option<String>,
    pub view: Option<String>,
    pub url: Option<String>,
    pub status: Option<u16>,
    pub task_id: Option<String>,
    pub artifact_id: Option<String>,
    pub artifact_kind: Option<String>,
    pub artifact_path: Option<String>,
    pub displayed_as: Vec<String>,
    pub api_calls: Vec<DevErrorApiCall>,
    pub console: Vec<DevErrorConsoleLine>,
    pub backend_log: Vec<String>,
    pub backend_stale: bool,
    pub screenshot_png_base64: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DevErrorOutcome {
    Started,
    Repeat,
    Cooldown,
    Muted,
    GaveUp,
    Limited,
    Disabled,
    Ignored,
    NoProject,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevErrorReportResponse {
    pub outcome: DevErrorOutcome,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub occurrences: u64,
    #[serde(default)]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ErrorContext {
    pub task_id: Option<String>,
    pub artifact_id: Option<String>,
    pub artifact_kind: Option<String>,
    pub artifact_path: Option<String>,
    pub rect: Option<DevScreenshotRect>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ErrorSignal {
    pub source: DevErrorSource,
    pub message: String,
    pub stack: Option<String>,
    pub component: Option<String>,
    pub url: Option<String>,
    pub status: Option<u16>,
    pub context: ErrorContext,
}

/// What is on screen when an error appears.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ErrorScene {
    pub view: Option<String>,
    /// Context for signals that carry none, such as API failures and toasts.
    pub ambient: ErrorContext,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiCall {
    pub method: String,
    pub path: String,
    pub status: Option<u16>,
    pub duration_ms: u64,
    pub message: Option<String>,
}

pub fn is_visual_problem(source: DevErrorSource, component: Option<&str>, message: &str) -> bool {
    match source {
        DevErrorSource::Mermaid | DevErrorSource::Media => true,
        DevErrorSource::Alert | DevErrorSource::Js => {
            component.is_some_and(is_content_renderer) || is_content_message(message)
        }
        _ => false,
    }
}

fn is_content_renderer(component: &str) -> bool {
    let Some(path) = component.strip_suffix(".svelte") else {
        return false;
    };
    let name = path
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or_default();
    name.ends_with("FileContentView")
        || ["Markdown", "Mermaid", "Artifact", "Design", "Document"]
            .iter()
            .any(|part| name.contains(part))
}

fn is_content_message(message: &str) -> bool {
    contains_any_word(message, &["parse", "parsed", "parser", "parsing"])
        || [
            "render",
            "syntax",
            "malformed",
            "unexpected token",
            "invalid json",
        ]
        .iter()
        .any(|part| contains_ignore_case(message, part))
}

pub fn is_ignored_runtime_error(name: &str, message: &str) -> bool {
    name == "AbortError"
        || message.contains("ResizeObserver loop")
        || matches!(message, "Script error" | "Script error.")
}

fn is_network_drop(text: &str) -> bool {
    ["failed to fetch", "networkerror", "aborterror"]
        .iter()
        .any(|part| contains_ignore_case(text, part))
        || contains_any_word(text, &["load failed", "aborted"])
}

/// The segments after `prefix`, when `path` starts with it.
fn segments_after<'a>(path: &'a str, prefix: &str) -> Option<std::str::Split<'a, char>> {
    Some(path.strip_prefix(prefix)?.split('/'))
}

fn is_artifact_load(path: &str) -> bool {
    let artifact = segments_after(path, "/api/orchestrator/artifacts/").is_some_and(|mut rest| {
        rest.next().is_some_and(|id| !id.is_empty()) && rest.next().is_some()
    });
    let task_file = segments_after(path, "/api/orchestrator/tasks/").is_some_and(|mut rest| {
        rest.next().is_some_and(|id| !id.is_empty())
            && matches!(rest.next(), Some("file" | "image"))
    });
    artifact || task_file
}

/// True for a failure worth reporting, rather than one the app expects now and then.
pub fn is_reportable_api_failure(method: &str, path: &str, status: Option<u16>) -> bool {
    let Some(status) = status else {
        return false;
    };
    let is_integration = segments_after(path, "/api/integrations/")
        .is_some_and(|mut rest| matches!(rest.next(), Some("linear" | "slack")));
    // why: 502 here means Slack itself failed, and the panel polls it in the background.
    let is_slack_outage = status == 502 && path.starts_with("/api/orchestrator/slack-threads");
    if is_integration || is_slack_outage {
        return false;
    }
    status >= 500 || (method == "GET" && is_artifact_load(path))
}

fn id_after(url: &str, prefix: &str) -> Option<String> {
    let rest = &url[url.find(prefix)? + prefix.len()..];
    let id = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    non_empty(id).map(str::to_string)
}

pub fn context_from_url(url: &str) -> ErrorContext {
    ErrorContext {
        task_id: id_after(url, "/api/orchestrator/tasks/"),
        artifact_id: id_after(url, "/api/orchestrator/artifacts/"),
        ..ErrorContext::default()
    }
}

fn component_in_stack(stack: &str) -> Option<String> {
    stack.match_indices("src/").find_map(|(start, _)| {
        let path = &stack[start..];
        let is_path = |b: u8| is_word_byte(b) || matches!(b, b'.' | b'/' | b'-');
        let len = path.bytes().take_while(|b| is_path(*b)).count();
        let end = path[..len].rfind(".svelte")?;
        (end > "src/".len()).then(|| path[..end + ".svelte".len()].to_string())
    })
}

fn covers(text: &str, part: &str) -> bool {
    text == part || (utf16_len(part) >= CONTAINMENT_MIN && text.contains(part))
}

fn is_same_text(a: &str, b: &str) -> bool {
    let (a, b) = (collapse_whitespace(a), collapse_whitespace(b));
    covers(&a, &b) || covers(&b, &a)
}

fn clean(text: &str, max: usize) -> String {
    utf16_prefix(&redact(text), max).trim().to_string()
}

fn before_query(url: &str) -> &str {
    url.split('?').next().unwrap_or_default()
}

fn fill<T>(target: &mut Option<T>, other: Option<T>) {
    if target.is_none() {
        *target = other;
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
struct PendingError {
    report: DevErrorReport,
    capture_id: Option<u64>,
}

impl PendingError {
    fn merge(&mut self, other: PendingError) {
        let (target, other_report) = (&mut self.report, other.report);
        fill(&mut target.stack, other_report.stack);
        fill(&mut target.component, other_report.component);
        fill(&mut target.url, other_report.url);
        fill(&mut target.status, other_report.status);
        fill(&mut target.task_id, other_report.task_id);
        fill(&mut target.artifact_id, other_report.artifact_id);
        fill(&mut target.artifact_kind, other_report.artifact_kind);
        fill(&mut target.artifact_path, other_report.artifact_path);
        fill(&mut self.capture_id, other.capture_id);
    }
}

/// One failure usually surfaces several ways (500, then toast, then banner); collapse them.
fn fold_errors(errors: Vec<PendingError>) -> Vec<PendingError> {
    let (shown, mut hidden): (Vec<_>, Vec<_>) = errors
        .into_iter()
        .partition(|error| error.report.source.is_displayed());
    // why: API last, so an unhandled API error keeps its stack and source.
    hidden.sort_by_key(|error| error.report.source == DevErrorSource::Api);
    let mut causes: Vec<PendingError> = Vec::new();
    for error in hidden {
        match causes
            .iter_mut()
            .find(|cause| cause.report.message == error.report.message)
        {
            Some(same) => same.merge(error),
            None => causes.push(error),
        }
    }

    let has_cause = !causes.is_empty();
    for error in shown {
        let message = error.report.message.clone();
        let same = causes
            .iter()
            .position(|cause| is_same_text(&cause.report.message, &message))
            .or(has_cause.then_some(0));
        let Some(at) = same else {
            causes.push(error);
            continue;
        };
        let target = &mut causes[at];
        target.merge(error);
        let displayed = &mut target.report.displayed_as;
        let is_news = has_cause || message != target.report.message;
        if is_news && !displayed.contains(&message) {
            displayed.push(message);
        }
    }
    causes
}

/// A screenshot to take straight away, before the screen moves on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaptureRequest {
    pub id: u64,
    pub rect: Option<DevScreenshotRect>,
}

/// A report ready to send once the screenshot and backend log it needs have been collected.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedReport {
    /// The `CaptureRequest` whose screenshot belongs to this report.
    pub capture_id: Option<u64>,
    report: DevErrorReport,
}

impl PreparedReport {
    pub fn finish(mut self, backend_log: &[String], screenshot: Option<String>) -> DevErrorReport {
        let recent = &backend_log[backend_log.len().saturating_sub(BACKEND_LINES_SENT)..];
        self.report.backend_log = recent.iter().map(|line| redact(line)).collect();
        self.report.screenshot_png_base64 = screenshot;
        self.report
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReporterNotice {
    GaveUp,
    NoProject,
}

impl ReporterNotice {
    pub fn text(self) -> &'static str {
        match self {
            Self::GaveUp => "This error came back after two fixes",
            Self::NoProject => "Auto-fix is off: this checkout isn't a project in Roger",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    /// Errors are held until dev mode is confirmed.
    #[default]
    Pending,
    Enabled,
    Disabled,
}

/// Decides which errors are worth a report. The caller sends the reports and owns the clock.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ErrorReporter {
    phase: Phase,
    backend_state: Option<DevBackendState>,
    quiet_until: i64,
    settles_at: Option<i64>,
    queue: Vec<PendingError>,
    expected: BTreeMap<String, i64>,
    sent: BTreeMap<String, i64>,
    last_seen: BTreeMap<(DevErrorSource, String), i64>,
    gave_up: BTreeSet<String>,
    has_warned: bool,
    has_shown_no_project: bool,
    api_calls: VecDeque<DevErrorApiCall>,
    console: VecDeque<DevErrorConsoleLine>,
    captures: u64,
}

fn push_capped<T>(ring: &mut VecDeque<T>, item: T, max: usize) {
    ring.push_back(item);
    if ring.len() > max {
        ring.pop_front();
    }
}

impl ErrorReporter {
    fn is_suppressed_text(&self, message: &str, now_ms: i64) -> bool {
        let text = collapse_whitespace(message);
        let live = |memory: &BTreeMap<String, i64>, matches: &dyn Fn(&str) -> bool| {
            memory
                .iter()
                .any(|(known, expiry)| *expiry > now_ms && matches(known))
        };
        is_network_drop(&text)
            || live(&self.expected, &|known| covers(&text, known))
            || live(&self.sent, &|known| is_same_text(&text, known))
    }

    fn forget_expired(&mut self, now_ms: i64) {
        self.expected.retain(|_, expiry| *expiry > now_ms);
        self.sent.retain(|_, expiry| *expiry > now_ms);
        self.last_seen
            .retain(|_, seen| now_ms - *seen < THROTTLE_MS);
    }

    pub fn report(
        &mut self,
        signal: ErrorSignal,
        scene: &ErrorScene,
        now_ms: i64,
    ) -> Option<CaptureRequest> {
        let is_quiet =
            self.backend_state == Some(DevBackendState::Reloading) || now_ms < self.quiet_until;
        if self.phase == Phase::Disabled || is_quiet || self.queue.len() >= QUEUE_MAX {
            return None;
        }
        let source = signal.source;
        let message = clean(&signal.message, MESSAGE_MAX);
        self.forget_expired(now_ms);
        if message.is_empty()
            || (source.is_suppressible() && self.is_suppressed_text(&message, now_ms))
        {
            return None;
        }
        let throttle_key = (source, message.clone());
        if self.last_seen.contains_key(&throttle_key) {
            return None;
        }
        self.last_seen.insert(throttle_key, now_ms);

        let own = &signal.context;
        let has_context = own.task_id.is_some() || own.artifact_id.is_some() || own.rect.is_some();
        let context = if has_context { own } else { &scene.ambient };
        let stack = signal.stack.as_deref().and_then(non_empty);
        let stack = stack.map(|stack| clean(stack, STACK_MAX));
        let component = signal
            .component
            .or_else(|| stack.as_deref().and_then(component_in_stack));
        let capture = is_visual_problem(source, component.as_deref(), &message).then(|| {
            self.captures += 1;
            CaptureRequest {
                id: self.captures,
                rect: context.rect,
            }
        });
        self.queue.push(PendingError {
            capture_id: capture.map(|capture| capture.id),
            report: DevErrorReport {
                source,
                message,
                stack,
                component,
                view: scene.view.clone(),
                url: signal.url.as_deref().map(|url| redact(before_query(url))),
                status: signal.status,
                task_id: context.task_id.clone(),
                artifact_id: context.artifact_id.clone(),
                artifact_kind: context.artifact_kind.clone(),
                artifact_path: context.artifact_path.as_deref().map(redact),
                ..DevErrorReport::default()
            },
        });
        let has_lapsed = |at| self.phase == Phase::Pending && at <= now_ms;
        if self.settles_at.is_none_or(has_lapsed) {
            self.settles_at = Some(now_ms + SETTLE_MS);
        }
        capture
    }

    pub fn record_api_call(&mut self, call: &ApiCall, scene: &ErrorScene, now_ms: i64) {
        let path = before_query(&call.path);
        if self.phase == Phase::Disabled || path.starts_with("/api/dev/error-reports") {
            return;
        }
        let kept = DevErrorApiCall {
            method: call.method.clone(),
            path: redact(path),
            status: call.status,
            duration_ms: call.duration_ms,
        };
        push_capped(&mut self.api_calls, kept, API_CALLS_KEPT);
        if call.status.is_some_and(|status| status < 400) {
            return;
        }
        let message = call.message.clone().unwrap_or_else(|| {
            let status = call.status.map_or("null".to_string(), |s| s.to_string());
            format!("{status} {path}")
        });
        if !is_reportable_api_failure(&call.method, path, call.status) {
            let text = collapse_whitespace(&clean(&message, MESSAGE_MAX));
            self.expected.insert(text, now_ms + MEMORY_MS);
            return;
        }
        let signal = ErrorSignal {
            source: DevErrorSource::Api,
            message,
            url: Some(path.to_string()),
            status: call.status,
            context: context_from_url(path),
            ..ErrorSignal::default()
        };
        self.report(signal, scene, now_ms);
    }

    pub fn record_console(&mut self, level: DevConsoleLevel, message: &str) {
        let line = DevErrorConsoleLine {
            level,
            message: clean(message, CONSOLE_LINE_MAX),
        };
        push_capped(&mut self.console, line, CONSOLE_LINES_KEPT);
    }

    pub fn set_backend_state(&mut self, state: DevBackendState, now_ms: i64) {
        if self.backend_state == Some(DevBackendState::Reloading)
            && state != DevBackendState::Reloading
        {
            self.quiet_until = self.quiet_until.max(now_ms + RELOAD_GRACE_MS);
        }
        self.backend_state = Some(state);
    }

    pub fn note_hot_update(&mut self, now_ms: i64) {
        self.quiet_until = self.quiet_until.max(now_ms + HOT_UPDATE_GRACE_MS);
    }

    /// Call `take_due` afterwards: errors held since startup may be ready.
    pub fn enable(&mut self) {
        if self.phase == Phase::Pending {
            self.phase = Phase::Enabled;
        }
    }

    pub fn disable(&mut self) {
        self.phase = Phase::Disabled;
        self.queue.clear();
        self.settles_at = None;
    }

    /// When `take_due` next has something to do.
    pub fn due_at(&self) -> Option<i64> {
        self.settles_at.filter(|_| self.phase == Phase::Enabled)
    }

    pub fn take_due(&mut self, now_ms: i64) -> Vec<PreparedReport> {
        if self.due_at().is_none_or(|at| at > now_ms) {
            return Vec::new();
        }
        self.settles_at = None;
        self.forget_expired(now_ms);
        let mut batch = std::mem::take(&mut self.queue);
        batch.retain(|error| {
            !error.report.source.is_suppressible()
                || !self.is_suppressed_text(&error.report.message, now_ms)
        });
        fold_errors(batch)
            .into_iter()
            .map(|mut error| {
                let report = &mut error.report;
                for text in std::iter::once(&report.message).chain(&report.displayed_as) {
                    self.sent
                        .insert(collapse_whitespace(text), now_ms + MEMORY_MS);
                }
                report.api_calls = self.api_calls.iter().cloned().collect();
                report.console = self.console.iter().cloned().collect();
                report.backend_stale = self.backend_state == Some(DevBackendState::Stale);
                PreparedReport {
                    capture_id: error.capture_id,
                    report: error.report,
                }
            })
            .collect()
    }

    pub fn handle_response(&mut self, response: &DevErrorReportResponse) -> Option<ReporterNotice> {
        match response.outcome {
            DevErrorOutcome::GaveUp => self
                .gave_up
                .insert(response.signature.clone())
                .then_some(ReporterNotice::GaveUp),
            DevErrorOutcome::NoProject => {
                let is_first = !std::mem::replace(&mut self.has_shown_no_project, true);
                is_first.then_some(ReporterNotice::NoProject)
            }
            _ => None,
        }
    }

    /// The warning to log, the first time a report cannot be sent.
    pub fn handle_send_failure(&mut self) -> Option<&'static str> {
        let is_first = !std::mem::replace(&mut self.has_warned, true);
        is_first.then_some("Auto-fix: could not send an error report")
    }
}

#[cfg(test)]
mod tests {
    use super::DevErrorSource::{Alert, Api, Js, Media, Mermaid, Promise, Toast};
    use super::*;

    struct Harness {
        reporter: ErrorReporter,
        now: i64,
        sent: Vec<DevErrorReport>,
        captures: Vec<CaptureRequest>,
    }

    impl Harness {
        fn pending() -> Self {
            Self {
                reporter: ErrorReporter::default(),
                now: 1_000_000,
                sent: Vec::new(),
                captures: Vec::new(),
            }
        }

        fn new() -> Self {
            let mut harness = Self::pending();
            harness.reporter.enable();
            harness
        }

        fn scene() -> ErrorScene {
            ErrorScene {
                view: Some("orchestrator".to_string()),
                ..ErrorScene::default()
            }
        }

        fn signal(&mut self, signal: ErrorSignal) {
            let capture = self.reporter.report(signal, &Self::scene(), self.now);
            self.captures.extend(capture);
        }

        fn report(&mut self, source: DevErrorSource, message: &str) {
            self.signal(ErrorSignal {
                source,
                message: message.to_string(),
                ..ErrorSignal::default()
            });
        }

        fn call(&mut self, method: &str, status: Option<u16>, path: &str, message: Option<&str>) {
            let call = ApiCall {
                method: method.to_string(),
                path: path.to_string(),
                status,
                duration_ms: 5,
                message: message.map(str::to_string),
            };
            self.reporter
                .record_api_call(&call, &Self::scene(), self.now);
        }

        fn get(&mut self, status: Option<u16>, path: &str, message: &str) {
            self.call("GET", status, path, Some(message));
        }

        fn advance(&mut self, ms: i64) {
            self.now += ms;
            let log = ["GET /api/x?token=abc".to_string()];
            for prepared in self.reporter.take_due(self.now) {
                let screenshot = prepared.capture_id.map(|id| format!("png{id}"));
                self.sent.push(prepared.finish(&log, screenshot));
            }
        }

        fn messages(&self) -> Vec<&str> {
            self.sent.iter().map(|r| r.message.as_str()).collect()
        }
    }

    #[test]
    fn one_failure_shown_three_ways_is_one_report() {
        let mut h = Harness::new();
        h.get(Some(500), "/api/chats?limit=5", "database is locked");
        h.report(Toast, "database is locked");
        h.report(Alert, "Couldn't load chats");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        let report = &h.sent[0];
        assert_eq!(report.source, Api);
        assert_eq!(report.message, "database is locked");
        assert_eq!(report.url.as_deref(), Some("/api/chats"));
        assert_eq!(report.status, Some(500));
        assert_eq!(report.view.as_deref(), Some("orchestrator"));
        assert_eq!(
            report.displayed_as,
            ["database is locked", "Couldn't load chats"]
        );
        assert_eq!(report.backend_log, ["GET /api/x"]);
    }

    #[test]
    fn repeats_are_dropped_for_thirty_seconds() {
        let mut h = Harness::new();
        h.report(Toast, "Failed to save artifact");
        h.report(Alert, "Failed to save artifact");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        h.advance(6000);
        h.report(Toast, "Thread: Failed to save artifact");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        h.advance(30_000);
        h.report(Toast, "Failed to save artifact");
        h.advance(1000);
        assert_eq!(h.sent.len(), 2);
    }

    #[test]
    fn expected_failures_never_report() {
        let mut h = Harness::new();
        h.get(Some(404), "/api/chats/c1", "chat was not found");
        h.get(
            Some(502),
            "/api/integrations/linear/issues",
            "Linear is unavailable",
        );
        h.get(None, "/api/projects", "socket hang up");
        h.report(Toast, "chat was not found");
        h.report(Alert, "Couldn't load: Linear is unavailable");
        h.report(Toast, "socket hang up");
        h.report(Toast, "TypeError: Failed to fetch");
        h.advance(1000);
        assert!(h.sent.is_empty());
        assert!(!is_reportable_api_failure(
            "GET",
            "/api/orchestrator/slack-threads/1",
            Some(502)
        ));
    }

    #[test]
    fn a_failed_artifact_load_does_report() {
        let mut h = Harness::new();
        h.get(
            Some(404),
            "/api/orchestrator/artifacts/oart_1/content",
            "artifact file missing",
        );
        h.get(
            Some(400),
            "/api/orchestrator/tasks/otask_1/file?path=a",
            "outside the worktree",
        );
        h.call(
            "POST",
            Some(404),
            "/api/orchestrator/artifacts/oart_2/content",
            Some("not saved"),
        );
        h.advance(1000);
        let ids: Vec<_> = h
            .sent
            .iter()
            .map(|r| (r.artifact_id.as_deref(), r.task_id.as_deref()))
            .collect();
        assert_eq!(ids, [(Some("oart_1"), None), (None, Some("otask_1"))]);
    }

    #[test]
    fn expected_rejections_are_ignored() {
        let mut h = Harness::new();
        h.report(Promise, "Failed to fetch");
        h.call(
            "POST",
            Some(409),
            "/api/orchestrator/tasks/t1/merge",
            Some("merge is blocked"),
        );
        h.report(Promise, "merge is blocked");
        h.advance(1000);
        assert!(h.sent.is_empty());
    }

    #[test]
    fn a_late_rejection_does_not_report_its_failure_again() {
        let mut h = Harness::new();
        h.get(Some(500), "/api/chats", "database is locked");
        h.advance(1000);
        h.advance(6000);
        h.report(Promise, "database is locked");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
    }

    #[test]
    fn a_failure_and_its_rejection_fold_together() {
        let mut h = Harness::new();
        h.get(Some(500), "/api/chats", "database is locked");
        h.signal(ErrorSignal {
            source: Promise,
            message: "database is locked".to_string(),
            stack: Some("at load".to_string()),
            ..ErrorSignal::default()
        });
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        assert_eq!(h.sent[0].source, Promise);
        assert_eq!(h.sent[0].stack.as_deref(), Some("at load"));
        assert_eq!(h.sent[0].url.as_deref(), Some("/api/chats"));
        assert_eq!(h.sent[0].status, Some(500));
    }

    #[test]
    fn a_backend_reload_silences_errors_until_just_after() {
        let mut h = Harness::new();
        h.reporter
            .set_backend_state(DevBackendState::Reloading, h.now);
        h.report(Js, "during reload");
        h.reporter.set_backend_state(DevBackendState::Clean, h.now);
        h.advance(2000);
        h.report(Js, "just after reload");
        h.advance(1500);
        h.report(Js, "later");
        h.advance(1000);
        assert_eq!(h.messages(), ["later"]);
    }

    #[test]
    fn a_hot_update_silences_errors_for_five_seconds() {
        let mut h = Harness::new();
        h.reporter.note_hot_update(h.now);
        h.advance(4000);
        h.report(Js, "during update");
        h.advance(2000);
        h.report(Js, "after update");
        h.advance(1000);
        assert_eq!(h.messages(), ["after update"]);
    }

    #[test]
    fn the_same_error_is_sent_at_most_every_five_seconds() {
        let mut h = Harness::new();
        h.report(Js, "boom");
        h.advance(1000);
        h.report(Js, "boom");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        h.advance(4000);
        h.report(Js, "boom");
        h.advance(1000);
        assert_eq!(h.sent.len(), 2);
    }

    #[test]
    fn harmless_runtime_errors_are_ignored() {
        assert!(is_ignored_runtime_error("AbortError", "stopped"));
        assert!(is_ignored_runtime_error(
            "Error",
            "ResizeObserver loop limit exceeded"
        ));
        assert!(is_ignored_runtime_error("", "Script error."));
        assert!(!is_ignored_runtime_error(
            "TypeError",
            "x is not a function"
        ));
    }

    #[test]
    fn only_visual_problems_need_a_screenshot() {
        let file = Some("src/lib/components/FileContentView.svelte");
        assert!(is_visual_problem(Mermaid, None, "x"));
        assert!(is_visual_problem(Media, None, "x"));
        assert!(is_visual_problem(Alert, file, "x"));
        assert!(is_visual_problem(Js, None, "Unexpected token < in JSON"));
        assert!(is_visual_problem(Alert, None, "Malformed table"));
        assert!(!is_visual_problem(Js, None, "x is not a function"));
        assert!(!is_visual_problem(Api, file, "failed to parse"));
        assert!(!is_visual_problem(Toast, None, "failed to render"));
    }

    #[test]
    fn screenshots_are_asked_for_when_the_problem_appears() {
        let mut h = Harness::new();
        let rect = DevScreenshotRect {
            x: 1.0,
            y: 2.0,
            width: 3.0,
            height: 4.0,
        };
        h.signal(ErrorSignal {
            source: Mermaid,
            message: "Parse error on line 2".to_string(),
            context: ErrorContext {
                rect: Some(rect),
                ..ErrorContext::default()
            },
            ..ErrorSignal::default()
        });
        h.report(Js, "x is not a function");
        assert_eq!(
            h.captures,
            [CaptureRequest {
                id: 1,
                rect: Some(rect)
            }]
        );
        h.advance(1000);
        let screenshots: Vec<_> = h
            .sent
            .iter()
            .map(|r| r.screenshot_png_base64.as_deref())
            .collect();
        assert_eq!(screenshots, [Some("png1"), None]);
    }

    #[test]
    fn the_component_is_read_from_the_stack() {
        assert_eq!(
            component_in_stack("at x (http://h/src/lib/a-b/View.svelte:1:2)").as_deref(),
            Some("src/lib/a-b/View.svelte")
        );
        assert_eq!(component_in_stack("at src/a.ts"), None);
    }

    #[test]
    fn a_report_carries_recent_calls_and_console_lines() {
        let mut h = Harness::new();
        for i in 0..25 {
            h.call("GET", Some(200), &format!("/api/chats/{i}?token=abc"), None);
        }
        h.call(
            "POST",
            Some(500),
            "/api/dev/error-reports",
            Some("rejected"),
        );
        for i in 0..35 {
            h.reporter
                .record_console(DevConsoleLevel::Warn, &format!("line {i} Bearer secret"));
        }
        h.report(Js, "boom");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
        assert_eq!(h.sent[0].api_calls.len(), 20);
        assert_eq!(h.sent[0].api_calls[19].path, "/api/chats/24");
        assert_eq!(h.sent[0].console.len(), 30);
        assert_eq!(h.sent[0].console[0].message, "line 5 Bearer [redacted]");
    }

    #[test]
    fn each_notice_shows_once() {
        let mut reporter = ErrorReporter::default();
        let answer = |outcome, signature: &str| DevErrorReportResponse {
            outcome,
            signature: signature.to_string(),
            ..DevErrorReportResponse::default()
        };
        let gave_up = answer(DevErrorOutcome::GaveUp, "sig");
        assert_eq!(
            reporter.handle_response(&gave_up),
            Some(ReporterNotice::GaveUp)
        );
        assert_eq!(reporter.handle_response(&gave_up), None);
        assert_eq!(
            reporter.handle_response(&answer(DevErrorOutcome::NoProject, "s0")),
            Some(ReporterNotice::NoProject)
        );
        assert_eq!(
            reporter.handle_response(&answer(DevErrorOutcome::NoProject, "s1")),
            None
        );
        assert_eq!(
            reporter.handle_response(&answer(DevErrorOutcome::Started, "s2")),
            None
        );
        assert!(reporter.handle_send_failure().is_some());
        assert_eq!(reporter.handle_send_failure(), None);
    }

    #[test]
    fn errors_wait_for_dev_mode_and_stop_with_it() {
        let mut h = Harness::pending();
        h.report(Js, "boot error");
        h.advance(1000);
        assert!(h.sent.is_empty());
        assert_eq!(h.reporter.due_at(), None);
        h.reporter.enable();
        h.advance(0);
        assert_eq!(h.messages(), ["boot error"]);
        h.reporter.disable();
        h.report(Js, "too late");
        h.advance(1000);
        assert_eq!(h.sent.len(), 1);
    }
}
