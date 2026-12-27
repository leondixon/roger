use crate::client::ApiError;
use crate::logic::threads::test_results::{
    build_test_result_rows, format_failures_prompt, parse_test_results, ParsedTestResults,
    TestCase, TestCaseStatus, TestResultRow,
};
use crate::{AppState, BackendEffect};
use roger_core::{NativeAction, TestResultsAction, TestResultsFilter};
use roger_protocol::{ApiCommand, OrchArtifact, SendTaskMessageBody, TaskCommand};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const TEST_RESULTS_FILTER_FIELD: &str = "test-results-filter";

#[derive(Debug, Clone)]
struct CachedTestResults {
    source_len: usize,
    head: [u8; 64],
    tail: [u8; 64],
    parsed: Arc<ParsedTestResults>,
}

#[derive(Debug, Clone)]
struct CachedTestRows {
    artifact_id: String,
    source_len: usize,
    head: [u8; 64],
    tail: [u8; 64],
    filter: TestResultsFilter,
    query: String,
    rows: Arc<Vec<TestResultRow>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SentTestFailures {
    artifact_id: String,
    count: usize,
    content: String,
}

fn source_fingerprint(source: &str) -> (usize, [u8; 64], [u8; 64]) {
    let bytes = source.as_bytes();
    let mut head = [0u8; 64];
    let mut tail = [0u8; 64];
    let head_len = bytes.len().min(64);
    head[..head_len].copy_from_slice(&bytes[..head_len]);
    let tail_start = bytes.len().saturating_sub(64);
    let tail_len = bytes.len() - tail_start;
    tail[..tail_len].copy_from_slice(&bytes[tail_start..]);
    (bytes.len(), head, tail)
}

impl CachedTestResults {
    fn new(source: &str, parsed: ParsedTestResults) -> Self {
        let (source_len, head, tail) = source_fingerprint(source);
        Self {
            source_len,
            head,
            tail,
            parsed: Arc::new(parsed),
        }
    }

    fn matches(&self, source: &str) -> bool {
        let (source_len, head, tail) = source_fingerprint(source);
        self.source_len == source_len && self.head == head && self.tail == tail
    }
}

impl CachedTestRows {
    fn matches(
        &self,
        artifact_id: &str,
        source: &str,
        filter: TestResultsFilter,
        query: &str,
    ) -> bool {
        if self.artifact_id != artifact_id || self.filter != filter || self.query != query {
            return false;
        }
        let (source_len, head, tail) = source_fingerprint(source);
        self.source_len == source_len && self.head == head && self.tail == tail
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TestResultsState {
    #[serde(skip)]
    cache: HashMap<String, CachedTestResults>,
    #[serde(skip)]
    rows_cache: Option<CachedTestRows>,
    filters: HashMap<String, TestResultsFilter>,
    toggled: HashMap<String, HashSet<usize>>,
    active_artifact: Option<String>,
    query: String,
    sent_failures: Option<SentTestFailures>,
}

impl TestResultsState {
    pub(crate) fn clear_cache(&mut self) {
        self.cache.clear();
        self.rows_cache = None;
    }
}

impl AppState {
    pub fn parsed_test_results<'a>(
        &'a self,
        artifact: &OrchArtifact,
    ) -> Option<Cow<'a, ParsedTestResults>> {
        if artifact.kind != "test_results" {
            return None;
        }
        let source = self.artifact_text(&artifact.id)?;
        if let Some(cached) = self
            .features
            .artifacts
            .test_results
            .cache
            .get(&artifact.id)
        {
            if cached.matches(source) {
                return Some(Cow::Borrowed(cached.parsed.as_ref()));
            }
        }
        Some(Cow::Owned(parse_test_results(source)))
    }

    pub fn parsed_test_results_from<'a>(
        &'a self,
        artifact_id: &str,
        source: &str,
    ) -> Cow<'a, ParsedTestResults> {
        if let Some(cached) = self
            .features
            .artifacts
            .test_results
            .cache
            .get(artifact_id)
        {
            if cached.matches(source) {
                return Cow::Borrowed(cached.parsed.as_ref());
            }
        }
        Cow::Owned(parse_test_results(source))
    }

    pub fn test_results_filter(
        &self,
        artifact_id: &str,
        parsed: &ParsedTestResults,
    ) -> TestResultsFilter {
        self.features
            .artifacts
            .test_results
            .filters
            .get(artifact_id)
            .copied()
            .unwrap_or_else(|| parsed.default_filter())
    }

    pub fn test_results_query(&self) -> &str {
        &self.features.artifacts.test_results.query
    }

    pub fn is_test_case_open(&self, artifact_id: &str, case: &TestCase) -> bool {
        let default_open = case.status == TestCaseStatus::Failed;
        let flipped = self
            .features
            .artifacts
            .test_results
            .toggled
            .get(artifact_id)
            .is_some_and(|set| set.contains(&case.id));
        default_open ^ flipped
    }

    pub fn is_sending_test_failures(&self, artifact_id: &str) -> bool {
        self.features
            .artifacts
            .test_results
            .sent_failures
            .as_ref()
            .is_some_and(|sent| sent.artifact_id == artifact_id)
    }

    pub fn test_result_rows<'a>(
        &'a self,
        artifact_id: &str,
        source: &str,
        parsed: &ParsedTestResults,
        filter: TestResultsFilter,
    ) -> Cow<'a, [TestResultRow]> {
        let query = self.features.artifacts.test_results.query.as_str();
        if let Some(cached) = &self.features.artifacts.test_results.rows_cache {
            if cached.matches(artifact_id, source, filter, query) {
                return Cow::Borrowed(cached.rows.as_slice());
            }
        }
        Cow::Owned(build_test_result_rows(parsed, filter, query))
    }

    pub(crate) fn sync_test_results(&mut self, artifact_id: &str) {
        let is_test = self
            .artifacts
            .iter()
            .find(|a| a.id == artifact_id)
            .is_some_and(|a| a.kind == "test_results");
        if !is_test {
            self.features
                .artifacts
                .test_results
                .cache
                .remove(artifact_id);
            return;
        }
        let Some(source) = self.artifact_text(artifact_id).map(str::to_string) else {
            self.features
                .artifacts
                .test_results
                .cache
                .remove(artifact_id);
            return;
        };
        let needs_parse = self
            .features
            .artifacts
            .test_results
            .cache
            .get(artifact_id)
            .is_none_or(|cached| !cached.matches(&source));
        if needs_parse {
            let parsed = parse_test_results(&source);
            let cache = &mut self.features.artifacts.test_results.cache;
            if cache.len() >= 8 && !cache.contains_key(artifact_id) {
                cache.clear();
            }
            cache.insert(
                artifact_id.to_string(),
                CachedTestResults::new(&source, parsed),
            );
        }
        if self.features.artifacts.open.as_deref() == Some(artifact_id) {
            self.refresh_test_result_rows(artifact_id);
        }
    }

    pub(crate) fn reset_test_results_on_switch(&mut self, artifact_id: &str) {
        if self.features.artifacts.test_results.active_artifact.as_deref() != Some(artifact_id) {
            self.features.artifacts.test_results.active_artifact = Some(artifact_id.to_string());
            self.features.shell.fields.remove(TEST_RESULTS_FILTER_FIELD);
            self.features.artifacts.test_results.query.clear();
            self.features.artifacts.test_results.rows_cache = None;
        }
    }

    pub(crate) fn sync_test_results_filter(&mut self) {
        let Some(open_id) = self.features.artifacts.open.clone() else {
            return;
        };
        let is_test = self
            .artifacts
            .iter()
            .find(|a| a.id == open_id)
            .is_some_and(|a| a.kind == "test_results");
        if !is_test {
            return;
        }
        let typed = self.field_text(TEST_RESULTS_FILTER_FIELD).trim().to_string();
        if typed != self.features.artifacts.test_results.query {
            self.features.artifacts.test_results.query = typed;
            self.refresh_test_result_rows(&open_id);
        } else if self.features.artifacts.test_results.rows_cache.is_none() {
            self.refresh_test_result_rows(&open_id);
        }
    }

    fn refresh_test_result_rows(&mut self, artifact_id: &str) {
        let Some(source) = self.artifact_text(artifact_id).map(str::to_string) else {
            return;
        };
        let parsed = self
            .features
            .artifacts
            .test_results
            .cache
            .get(artifact_id)
            .filter(|c| c.matches(&source))
            .map(|c| Arc::clone(&c.parsed));
        let Some(parsed) = parsed else {
            return;
        };
        let filter = self.test_results_filter(artifact_id, &parsed);
        let query = self.features.artifacts.test_results.query.clone();
        if let Some(cached) = &self.features.artifacts.test_results.rows_cache {
            if cached.matches(artifact_id, &source, filter, &query) {
                return;
            }
        }
        let rows = build_test_result_rows(&parsed, filter, &query);
        let (source_len, head, tail) = source_fingerprint(&source);
        self.features.artifacts.test_results.rows_cache = Some(CachedTestRows {
            artifact_id: artifact_id.to_string(),
            source_len,
            head,
            tail,
            filter,
            query,
            rows: Arc::new(rows),
        });
    }

    pub(crate) fn apply_test_results(&mut self, action: TestResultsAction) -> Option<BackendEffect> {
        match action {
            TestResultsAction::SetFilter {
                artifact_id,
                filter,
            } => {
                self.features
                    .artifacts
                    .test_results
                    .filters
                    .insert(artifact_id.clone(), filter);
                self.refresh_test_result_rows(&artifact_id);
                None
            }
            TestResultsAction::ToggleCase {
                artifact_id,
                case_id,
            } => {
                let set = self
                    .features
                    .artifacts
                    .test_results
                    .toggled
                    .entry(artifact_id)
                    .or_default();
                if !set.remove(&case_id) {
                    set.insert(case_id);
                }
                None
            }
            TestResultsAction::CopyCase {
                artifact_id,
                case_id,
            } => {
                let source = self.artifact_text(&artifact_id)?.to_string();
                let parsed = self.parsed_test_results_from(&artifact_id, &source);
                let case = parsed.cases.iter().find(|c| c.id == case_id)?;
                let mut parts = Vec::new();
                if let Some(msg) = case.message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
                    parts.push(msg);
                }
                if let Some(out) = case.output.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                    if parts.first().copied() != Some(out) {
                        parts.push(out);
                    }
                }
                let text = if parts.is_empty() {
                    case.name.clone()
                } else {
                    parts.join("\n\n")
                };
                self.mark_copied(format!("test-case-{artifact_id}-{case_id}"));
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            TestResultsAction::SendFailures(artifact_id) => self.send_test_failures(artifact_id),
        }
    }

    fn send_test_failures(&mut self, artifact_id: String) -> Option<BackendEffect> {
        if self.features.artifacts.test_results.sent_failures.is_some() {
            return None;
        }
        let artifact = self
            .artifacts
            .iter()
            .find(|a| a.id == artifact_id)?
            .clone();
        let source = self.artifact_text(&artifact_id)?.to_string();
        let parsed = self.parsed_test_results_from(&artifact_id, &source);
        let count = parsed.failed_cases_count();
        if count == 0 {
            return None;
        }
        let content = format_failures_prompt(&artifact, &parsed);
        let noun = if count == 1 { "failure" } else { "failures" };
        if self.connection.is_demo() {
            self.set_info_toast(format!("Demo: would send {count} {noun} to thread"));
            return None;
        }
        let effect = self.request(TaskCommand::Send {
            task_id: artifact.task_id,
            body: SendTaskMessageBody {
                content: content.clone(),
                attachments: Vec::new(),
                requested_node_id: None,
            },
        });
        if effect.is_some() {
            self.features.artifacts.test_results.sent_failures = Some(SentTestFailures {
                artifact_id,
                count,
                content,
            });
        }
        effect
    }

    pub(crate) fn test_results_message_sent(&mut self, content: &str) {
        let Some(sent) = self
            .features
            .artifacts
            .test_results
            .sent_failures
            .take_if(|sent| sent.content == content)
        else {
            return;
        };
        let count = sent.count;
        let noun = if count == 1 { "failure" } else { "failures" };
        self.set_success_toast(format!("Sent {count} {noun} to thread"));
    }

    pub(crate) fn test_results_command_failed(
        &mut self,
        command: &ApiCommand,
        error: &ApiError,
    ) -> bool {
        let ApiCommand::Task(TaskCommand::Send { body, .. }) = command else {
            return false;
        };
        let ours = self
            .features
            .artifacts
            .test_results
            .sent_failures
            .take_if(|sent| sent.content == body.content);
        if ours.is_none() {
            return false;
        }
        self.set_error_toast_no_autofix(format!(
            "Couldn't send the failures: {}",
            error.message
        ));
        true
    }
}
