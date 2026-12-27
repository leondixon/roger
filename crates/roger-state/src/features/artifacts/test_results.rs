use crate::logic::threads::test_results::{parse_test_results, ParsedTestResults};
use crate::AppState;
use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone)]
struct CachedTestResults {
    source_len: usize,
    head: [u8; 64],
    tail: [u8; 64],
    parsed: Arc<ParsedTestResults>,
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TestResultsState {
    #[serde(skip)]
    cache: HashMap<String, CachedTestResults>,
}

impl TestResultsState {
    pub(crate) fn clear_cache(&mut self) {
        self.cache.clear();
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
        if let Some(cached) = self
            .features
            .artifacts
            .test_results
            .cache
            .get(artifact_id)
        {
            if cached.matches(&source) {
                return;
            }
        }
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
}
