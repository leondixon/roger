use roger_protocol::OrchArtifact;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write;

const MAX_JSON_SUITE_DEPTH: usize = 32;
const MAX_PROMPT_FAILURES: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestResultsFormat {
    Json,
    JunitXml,
    CargoTest,
    Unparsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TestCaseStatus {
    Passed,
    Failed,
    Skipped,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TestResultsFilter {
    Failed,
    Skipped,
    Passed,
    #[default]
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCase {
    pub id: usize,
    pub name: String,
    pub suite: Option<String>,
    pub status: TestCaseStatus,
    pub duration_ms: Option<u64>,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub message: Option<String>,
    pub output: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestCounts {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub other: usize,
}

impl TestCounts {
    pub fn total(&self) -> usize {
        self.passed + self.failed + self.skipped + self.other
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DeclaredCounts {
    total: Option<usize>,
    passed: Option<usize>,
    failed: Option<usize>,
    skipped: Option<usize>,
}

impl DeclaredCounts {
    fn is_empty(&self) -> bool {
        self.total.is_none()
            && self.passed.is_none()
            && self.failed.is_none()
            && self.skipped.is_none()
    }

    fn implied_total(&self) -> Option<usize> {
        if let Some(total) = self.total {
            return Some(total);
        }
        if self.passed.is_none() && self.failed.is_none() && self.skipped.is_none() {
            return None;
        }
        Some(self.passed.unwrap_or(0) + self.failed.unwrap_or(0) + self.skipped.unwrap_or(0))
    }

    fn implied_passed(&self) -> Option<usize> {
        if let Some(passed) = self.passed {
            return Some(passed);
        }
        let total = self.total?;
        Some(total.saturating_sub(self.failed.unwrap_or(0) + self.skipped.unwrap_or(0)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TestOutcome {
    Passed,
    Failed,
    Skipped,
    Empty,
    Unparsed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedTestResults {
    pub format: TestResultsFormat,
    pub suite: Option<String>,
    pub command: Option<String>,
    pub duration_ms: Option<u64>,
    pub counts: TestCounts,
    pub count_note: Option<String>,
    pub outcome: TestOutcome,
    pub cases: Vec<TestCase>,
    pub unparsed_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestResultRow {
    SuiteHeader {
        name: String,
        passed: usize,
        failed: usize,
        skipped: usize,
    },
    Case(usize),
}

impl ParsedTestResults {
    pub fn save_extension(&self) -> &'static str {
        match self.format {
            TestResultsFormat::Json => "json",
            TestResultsFormat::JunitXml => "xml",
            TestResultsFormat::CargoTest | TestResultsFormat::Unparsed => "txt",
        }
    }

    pub fn default_filter(&self) -> TestResultsFilter {
        if self.counts.failed > 0 || self.cases.iter().any(|c| c.status == TestCaseStatus::Failed) {
            TestResultsFilter::Failed
        } else {
            TestResultsFilter::All
        }
    }

    pub fn pill_summary(&self) -> String {
        match self.outcome {
            TestOutcome::Failed => {
                if self.counts.passed > 0 {
                    format!("{} failed, {} passed", self.counts.failed, self.counts.passed)
                } else {
                    format!("{} failed", self.counts.failed)
                }
            }
            TestOutcome::Passed => format!("{} passed", self.counts.passed),
            TestOutcome::Skipped => format!("{} skipped", self.counts.skipped),
            TestOutcome::Empty | TestOutcome::Unparsed => "No tests found".to_string(),
        }
    }

    pub fn failing_preview(&self, limit: usize) -> (Vec<&str>, usize) {
        let mut names = Vec::with_capacity(limit);
        let mut total = 0usize;
        for case in &self.cases {
            if case.status == TestCaseStatus::Failed {
                if names.len() < limit {
                    names.push(case.name.as_str());
                }
                total += 1;
            }
        }
        let more = total.saturating_sub(names.len());
        (names, more)
    }

    pub fn failed_cases_count(&self) -> usize {
        self.cases
            .iter()
            .filter(|c| c.status == TestCaseStatus::Failed)
            .count()
    }
}

pub fn parse_test_results(raw: &str) -> ParsedTestResults {
    let stripped = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let trimmed = stripped.trim();
    if trimmed.is_empty() {
        return ParsedTestResults {
            format: TestResultsFormat::Unparsed,
            suite: None,
            command: None,
            duration_ms: None,
            counts: TestCounts::default(),
            count_note: None,
            outcome: TestOutcome::Empty,
            cases: Vec::new(),
            unparsed_reason: None,
        };
    }

    if trimmed.starts_with('{') {
        if let Some(parsed) = parse_json_results(trimmed) {
            return parsed;
        }
    }

    if trimmed.starts_with('<') {
        if let Some(parsed) = parse_junit_xml(trimmed) {
            return parsed;
        }
    }

    if let Some(parsed) = parse_cargo_test(stripped) {
        return parsed;
    }

    unparsed_results("Could not read as JSON, JUnit XML, or cargo test output.")
}

fn unparsed_results(reason: &str) -> ParsedTestResults {
    ParsedTestResults {
        format: TestResultsFormat::Unparsed,
        suite: None,
        command: None,
        duration_ms: None,
        counts: TestCounts::default(),
        count_note: None,
        outcome: TestOutcome::Unparsed,
        cases: Vec::new(),
        unparsed_reason: Some(reason.to_string()),
    }
}

fn reconcile_counts(
    cases: &[TestCase],
    declared: Option<DeclaredCounts>,
    cases_explicitly_empty: bool,
    declared_failed_flag: bool,
) -> (TestCounts, Option<String>, TestOutcome) {
    let mut listed = TestCounts::default();
    for case in cases {
        match case.status {
            TestCaseStatus::Passed => listed.passed += 1,
            TestCaseStatus::Failed => listed.failed += 1,
            TestCaseStatus::Skipped => listed.skipped += 1,
            TestCaseStatus::Unknown => listed.other += 1,
        }
    }
    let declared = declared.filter(|d| !d.is_empty());

    if !cases.is_empty() {
        let mut counts = listed;
        if let Some(d) = declared {
            if let Some(dp) = d.implied_passed() {
                counts.passed = counts.passed.min(dp);
            }
            if let Some(dt) = d.implied_total() {
                counts.passed = counts.passed.min(dt);
            }
            if let Some(df) = d.failed {
                if counts.failed == 0 && df > 0 {
                    counts.failed = df;
                }
            }
        }
        let note = discrepancy_note(&listed, declared);
        let outcome = if counts.failed > 0 || declared_failed_flag {
            TestOutcome::Failed
        } else if counts.passed > 0 {
            TestOutcome::Passed
        } else if counts.skipped > 0 {
            TestOutcome::Skipped
        } else {
            TestOutcome::Empty
        };
        return (counts, note, outcome);
    }

    let Some(d) = declared else {
        let outcome = if declared_failed_flag {
            TestOutcome::Failed
        } else {
            TestOutcome::Empty
        };
        return (TestCounts::default(), None, outcome);
    };

    if cases_explicitly_empty {
        let dt = d.implied_total().unwrap_or(0);
        let note = (dt > 0).then(|| format!("0 of {dt} listed"));
        let failed = d.failed.unwrap_or(0);
        let skipped = d.skipped.unwrap_or(0);
        let counts = TestCounts {
            passed: 0,
            failed,
            skipped,
            other: 0,
        };
        let outcome = if failed > 0 || declared_failed_flag {
            TestOutcome::Failed
        } else if skipped > 0 {
            TestOutcome::Skipped
        } else {
            TestOutcome::Empty
        };
        return (counts, note, outcome);
    }

    let passed = d.implied_passed().unwrap_or(0);
    let failed = d.failed.unwrap_or(0);
    let skipped = d.skipped.unwrap_or(0);
    let counts = TestCounts {
        passed,
        failed,
        skipped,
        other: 0,
    };
    let outcome = if failed > 0 || declared_failed_flag {
        TestOutcome::Failed
    } else if passed > 0 {
        TestOutcome::Passed
    } else if skipped > 0 {
        TestOutcome::Skipped
    } else {
        TestOutcome::Empty
    };
    (counts, None, outcome)
}

fn discrepancy_note(listed: &TestCounts, declared: Option<DeclaredCounts>) -> Option<String> {
    let d = declared?;
    let listed_total = listed.total();
    if let Some(dt) = d.implied_total() {
        if listed_total < dt {
            return Some(format!("{listed_total} of {dt} listed"));
        }
        if listed_total > dt {
            return Some(format!("{listed_total} listed, {dt} declared"));
        }
    }
    let differs = d.passed.is_some_and(|p| p != listed.passed)
        || d.failed.is_some_and(|f| f != listed.failed)
        || d.skipped.is_some_and(|s| s != listed.skipped);
    differs.then(|| "Declared counts differ from listed cases".to_string())
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn raw_non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
}

fn value_as_usize(value: Option<&Value>) -> Option<usize> {
    let v = value?;
    if let Some(n) = v.as_u64() {
        return usize::try_from(n).ok();
    }
    if let Some(n) = v.as_i64() {
        return usize::try_from(n).ok();
    }
    if let Some(s) = v.as_str() {
        return s.trim().parse::<usize>().ok();
    }
    None
}

fn value_as_u64_ms(value: Option<&Value>) -> Option<u64> {
    let v = value?;
    if let Some(n) = v.as_u64() {
        return Some(n);
    }
    if let Some(n) = v.as_f64() {
        if n.is_finite() && n >= 0.0 {
            return Some(n.round() as u64);
        }
    }
    if let Some(s) = v.as_str() {
        if let Ok(n) = s.trim().parse::<f64>() {
            if n.is_finite() && n >= 0.0 {
                return Some(n.round() as u64);
            }
        }
    }
    None
}

fn parse_status(raw: Option<&str>) -> TestCaseStatus {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return TestCaseStatus::Unknown;
    };
    match raw.to_ascii_lowercase().as_str() {
        "passed" | "pass" | "ok" | "success" => TestCaseStatus::Passed,
        "failed" | "fail" | "error" | "errored" | "failure" | "timed_out" | "timeout" => {
            TestCaseStatus::Failed
        }
        "skipped" | "skip" | "ignored" | "pending" | "disabled" | "xfailed" => {
            TestCaseStatus::Skipped
        }
        _ => TestCaseStatus::Unknown,
    }
}

fn split_file_line(file: Option<String>, line: Option<u32>) -> (Option<String>, Option<u32>) {
    if line.is_some() {
        return (file, line);
    }
    let Some(raw) = file else {
        return (None, None);
    };
    if let Some((path, rest)) = raw.rsplit_once(':') {
        if !path.is_empty() && !path.ends_with(':') {
            if let Ok(parsed_line) = rest.parse::<u32>() {
                if parsed_line > 0 {
                    return (Some(path.to_string()), Some(parsed_line));
                }
            }
        }
    }
    (Some(raw), None)
}

fn join_suite(parent: Option<&str>, child: Option<&str>) -> Option<String> {
    match (
        parent.map(str::trim).filter(|s| !s.is_empty()),
        child.map(str::trim).filter(|s| !s.is_empty()),
    ) {
        (Some(p), Some(c)) if p == c => Some(p.to_string()),
        (Some(p), Some(c)) => Some(format!("{p} / {c}")),
        (Some(p), None) => Some(p.to_string()),
        (None, Some(c)) => Some(c.to_string()),
        (None, None) => None,
    }
}

fn parse_json_results(raw: &str) -> Option<ParsedTestResults> {
    let root: Value = serde_json::from_str(raw).ok()?;
    let obj = root.as_object()?;
    let has_shape = obj.contains_key("cases")
        || obj.contains_key("suites")
        || obj.contains_key("passed")
        || obj.contains_key("failed")
        || obj.contains_key("skipped");
    if !has_shape {
        return None;
    }
    if let Some(cases_val) = obj.get("cases") {
        if !cases_val.is_array() && !cases_val.is_null() {
            return None;
        }
    }

    let root_suite = non_empty_str(obj.get("suite")).or_else(|| non_empty_str(obj.get("name")));
    let command = non_empty_str(obj.get("command"));
    let duration_ms = value_as_u64_ms(obj.get("duration_ms"));
    let declared = DeclaredCounts {
        total: value_as_usize(obj.get("total")),
        passed: value_as_usize(obj.get("passed")),
        failed: value_as_usize(obj.get("failed")),
        skipped: value_as_usize(obj.get("skipped")),
    };

    let mut cases = Vec::new();
    let cases_explicitly_empty = obj
        .get("cases")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
        && obj
            .get("suites")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);

    collect_json_suite(obj, root_suite.as_deref(), 0, &mut cases);

    let (counts, count_note, outcome) = reconcile_counts(
        &cases,
        (!declared.is_empty()).then_some(declared),
        cases_explicitly_empty,
        false,
    );

    Some(ParsedTestResults {
        format: TestResultsFormat::Json,
        suite: root_suite,
        command,
        duration_ms,
        counts,
        count_note,
        outcome,
        cases,
        unparsed_reason: None,
    })
}

fn collect_json_suite(
    obj: &serde_json::Map<String, Value>,
    current_suite: Option<&str>,
    depth: usize,
    out: &mut Vec<TestCase>,
) {
    if depth > MAX_JSON_SUITE_DEPTH {
        return;
    }
    if let Some(arr) = obj.get("cases").and_then(Value::as_array) {
        for entry in arr {
            let Some(case_obj) = entry.as_object() else {
                continue;
            };
            let name = non_empty_str(case_obj.get("name"))
                .unwrap_or_else(|| format!("test {}", out.len() + 1));
            let case_suite = non_empty_str(case_obj.get("suite"));
            let suite = match (current_suite, case_suite.as_deref()) {
                (Some(parent), Some(child)) if depth > 0 => join_suite(Some(parent), Some(child)),
                (_, Some(child)) => Some(child.to_string()),
                (Some(parent), None) => Some(parent.to_string()),
                (None, None) => None,
            };
            let status = parse_status(case_obj.get("status").and_then(Value::as_str));
            let duration_ms = value_as_u64_ms(case_obj.get("duration_ms"));
            let raw_file = non_empty_str(case_obj.get("file"));
            let raw_line = value_as_usize(case_obj.get("line"))
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0);
            let (file, line) = split_file_line(raw_file, raw_line);
            let message = raw_non_empty_str(case_obj.get("message"));
            let output = raw_non_empty_str(case_obj.get("output"));
            let id = out.len();
            out.push(TestCase {
                id,
                name,
                suite,
                status,
                duration_ms,
                file,
                line,
                message,
                output,
            });
        }
    }
    if let Some(suites) = obj.get("suites").and_then(Value::as_array) {
        for nested in suites {
            let Some(nested_obj) = nested.as_object() else {
                continue;
            };
            let child_name = non_empty_str(nested_obj.get("suite"))
                .or_else(|| non_empty_str(nested_obj.get("name")));
            let next_suite = join_suite(current_suite, child_name.as_deref());
            collect_json_suite(nested_obj, next_suite.as_deref(), depth + 1, out);
        }
    }
}

fn unescape_xml(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => entity[1..].parse::<u32>().ok().and_then(char::from_u32),
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn parse_xml_seconds_ms(value: Option<&str>) -> Option<u64> {
    let raw = value?.trim();
    if raw.is_empty() {
        return None;
    }
    let secs = raw.replace(',', "").parse::<f64>().ok()?;
    if secs.is_finite() && secs >= 0.0 {
        Some((secs * 1000.0).round() as u64)
    } else {
        None
    }
}

fn parse_xml_usize(value: Option<&str>) -> Option<usize> {
    value?.trim().parse::<usize>().ok()
}

fn parse_xml_attrs(raw: &str) -> Vec<(String, String)> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    let mut attrs = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] == b'/' {
            break;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        if i == name_start {
            i += 1;
            continue;
        }
        let name = raw[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        let val = if quote == b'"' || quote == b'\'' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let slice = &raw[val_start..i];
            if i < bytes.len() {
                i += 1;
            }
            unescape_xml(slice)
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            unescape_xml(&raw[val_start..i])
        };
        attrs.push((name, val));
    }
    attrs
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

struct OpenTestCase {
    name: String,
    suite: Option<String>,
    status: TestCaseStatus,
    duration_ms: Option<u64>,
    file: Option<String>,
    line: Option<u32>,
    message: Option<String>,
    output: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseChildKind {
    Failure,
    Skipped,
    SystemOut,
    SystemErr,
}

fn find_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    let mut quote: u8 = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b'>' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_junit_xml(raw: &str) -> Option<ParsedTestResults> {
    let bytes = raw.as_bytes();
    let mut pos = 0usize;
    let mut saw_junit_root = false;
    let mut root_suite_name: Option<String> = None;
    let mut suite_stack: Vec<Option<String>> = Vec::new();
    let mut suite_depth = 0usize;
    let mut root_declared: Option<DeclaredCounts> = None;
    let mut top_suites_declared = DeclaredCounts::default();
    let mut root_duration_ms: Option<u64> = None;
    let mut top_suites_duration_ms = 0u64;
    let mut saw_top_suite_duration = false;

    let mut cases: Vec<TestCase> = Vec::new();
    let mut current_case: Option<OpenTestCase> = None;
    let mut current_child: Option<(CaseChildKind, String)> = None;
    let mut child_text = String::new();

    while pos < bytes.len() {
        let Some(rel_lt) = raw[pos..].find('<') else {
            if current_child.is_some() {
                child_text.push_str(&unescape_xml(&raw[pos..]));
            }
            break;
        };
        if rel_lt > 0 && current_child.is_some() {
            child_text.push_str(&unescape_xml(&raw[pos..pos + rel_lt]));
        }
        pos += rel_lt;
        let rest = &raw[pos..];

        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => {
                    pos += end + 3;
                    continue;
                }
                None => break,
            }
        }
        if let Some(after_cdata) = rest.strip_prefix("<![CDATA[") {
            match after_cdata.find("]]>") {
                Some(end) => {
                    if current_child.is_some() {
                        child_text.push_str(&after_cdata[..end]);
                    }
                    pos += 9 + end + 3;
                    continue;
                }
                None => {
                    if current_child.is_some() {
                        child_text.push_str(after_cdata);
                    }
                    break;
                }
            }
        }
        if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(end) => {
                    pos += end + 2;
                    continue;
                }
                None => break,
            }
        }
        if rest.starts_with("<!") {
            match find_tag_end(bytes, pos + 2) {
                Some(end) => {
                    pos = end + 1;
                    continue;
                }
                None => break,
            }
        }

        let Some(tag_end) = find_tag_end(bytes, pos + 1) else {
            break;
        };
        let inside = raw[pos + 1..tag_end].trim();
        pos = tag_end + 1;
        if inside.is_empty() {
            continue;
        }

        if let Some(closing) = inside.strip_prefix('/') {
            let tag = closing.trim().to_ascii_lowercase();
            let local = tag.rsplit(':').next().unwrap_or(&tag);
            if let Some((kind, ref open_tag)) = current_child {
                if open_tag == local {
                    if let Some(tc) = current_case.as_mut() {
                        apply_junit_child_text(tc, kind, &child_text);
                    }
                    child_text.clear();
                    current_child = None;
                    continue;
                }
            }
            if local == "testcase" {
                if let Some(tc) = current_case.take() {
                    cases.push(finalize_junit_case(cases.len(), tc));
                }
            } else if local == "testsuite" && suite_depth > 0 {
                suite_depth -= 1;
                suite_stack.pop();
            }
            continue;
        }

        let self_closing = inside.ends_with('/');
        let tag_body = if self_closing {
            inside[..inside.len() - 1].trim_end()
        } else {
            inside
        };
        let name_end = tag_body
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(tag_body.len());
        let raw_tag = tag_body[..name_end].to_ascii_lowercase();
        let local = raw_tag.rsplit(':').next().unwrap_or(&raw_tag);
        let attrs = parse_xml_attrs(&tag_body[name_end..]);

        if !saw_junit_root {
            if matches!(local, "testsuites" | "testsuite") {
                saw_junit_root = true;
            } else {
                return None;
            }
        }

        match local {
            "testsuites" => {
                if root_suite_name.is_none() {
                    root_suite_name = attr(&attrs, "name")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                }
                let d = extract_junit_declared(&attrs);
                if !d.is_empty() {
                    root_declared = Some(d);
                }
                if let Some(ms) = parse_xml_seconds_ms(attr(&attrs, "time")) {
                    root_duration_ms = Some(ms);
                }
            }
            "testsuite" => {
                let name = attr(&attrs, "name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                if suite_depth == 0 {
                    if root_suite_name.is_none() {
                        root_suite_name = name.clone();
                    }
                    let d = extract_junit_declared(&attrs);
                    if !d.is_empty() {
                        merge_declared(&mut top_suites_declared, d);
                    }
                    if let Some(ms) = parse_xml_seconds_ms(attr(&attrs, "time")) {
                        top_suites_duration_ms += ms;
                        saw_top_suite_duration = true;
                    }
                }
                if !self_closing {
                    suite_depth += 1;
                    suite_stack.push(name);
                }
            }
            "testcase" => {
                if let Some(prev) = current_case.take() {
                    cases.push(finalize_junit_case(cases.len(), prev));
                }
                let name = attr(&attrs, "name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("test {}", cases.len() + 1));
                let classname = attr(&attrs, "classname")
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let suite_path = build_suite_path(&suite_stack, classname);
                let duration_ms = parse_xml_seconds_ms(attr(&attrs, "time"));
                let raw_file = attr(&attrs, "file")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                let raw_line = parse_xml_usize(attr(&attrs, "line"))
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|&n| n > 0);
                let (file, line) = split_file_line(raw_file, raw_line);
                let status = match attr(&attrs, "status") {
                    Some(raw_status) => parse_status(Some(raw_status)),
                    None => TestCaseStatus::Passed,
                };
                let tc = OpenTestCase {
                    name,
                    suite: suite_path,
                    status,
                    duration_ms,
                    file,
                    line,
                    message: None,
                    output: String::new(),
                };
                if self_closing {
                    cases.push(finalize_junit_case(cases.len(), tc));
                } else {
                    current_case = Some(tc);
                }
            }
            "failure" | "error" => {
                if let Some(tc) = current_case.as_mut() {
                    tc.status = TestCaseStatus::Failed;
                    if let Some(msg) = attr(&attrs, "message")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if tc.message.is_none() {
                            tc.message = Some(msg.to_string());
                        }
                    } else if let Some(kind_attr) = attr(&attrs, "type")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if tc.message.is_none() {
                            tc.message = Some(kind_attr.to_string());
                        }
                    }
                    if !self_closing {
                        child_text.clear();
                        current_child = Some((CaseChildKind::Failure, local.to_string()));
                    }
                }
            }
            "skipped" => {
                if let Some(tc) = current_case.as_mut() {
                    if tc.status != TestCaseStatus::Failed {
                        tc.status = TestCaseStatus::Skipped;
                    }
                    if let Some(msg) = attr(&attrs, "message")
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        if tc.message.is_none() {
                            tc.message = Some(msg.to_string());
                        }
                    }
                    if !self_closing {
                        child_text.clear();
                        current_child = Some((CaseChildKind::Skipped, local.to_string()));
                    }
                }
            }
            "system-out" if current_case.is_some() && !self_closing => {
                child_text.clear();
                current_child = Some((CaseChildKind::SystemOut, local.to_string()));
            }
            "system-err" if current_case.is_some() && !self_closing => {
                child_text.clear();
                current_child = Some((CaseChildKind::SystemErr, local.to_string()));
            }
            _ => {}
        }
    }

    if !saw_junit_root {
        return None;
    }

    let declared = root_declared
        .or_else(|| (!top_suites_declared.is_empty()).then_some(top_suites_declared));
    let duration_ms = root_duration_ms.or_else(|| saw_top_suite_duration.then_some(top_suites_duration_ms));

    let (counts, count_note, outcome) = reconcile_counts(&cases, declared, false, false);

    Some(ParsedTestResults {
        format: TestResultsFormat::JunitXml,
        suite: root_suite_name,
        command: None,
        duration_ms,
        counts,
        count_note,
        outcome,
        cases,
        unparsed_reason: None,
    })
}

fn extract_junit_declared(attrs: &[(String, String)]) -> DeclaredCounts {
    let total = parse_xml_usize(attr(attrs, "tests"));
    let failures = parse_xml_usize(attr(attrs, "failures"));
    let errors = parse_xml_usize(attr(attrs, "errors"));
    let failed = match (failures, errors) {
        (Some(f), Some(e)) => Some(f + e),
        (Some(f), None) => Some(f),
        (None, Some(e)) => Some(e),
        (None, None) => None,
    };
    let skipped_attr = parse_xml_usize(attr(attrs, "skipped"));
    let disabled_attr = parse_xml_usize(attr(attrs, "disabled"));
    let skipped = match (skipped_attr, disabled_attr) {
        (Some(s), Some(d)) => Some(s + d),
        (Some(s), None) => Some(s),
        (None, Some(d)) => Some(d),
        (None, None) => None,
    };
    DeclaredCounts {
        total,
        passed: None,
        failed,
        skipped,
    }
}

fn merge_declared(acc: &mut DeclaredCounts, next: DeclaredCounts) {
    if let Some(t) = next.total {
        acc.total = Some(acc.total.unwrap_or(0) + t);
    }
    if let Some(f) = next.failed {
        acc.failed = Some(acc.failed.unwrap_or(0) + f);
    }
    if let Some(s) = next.skipped {
        acc.skipped = Some(acc.skipped.unwrap_or(0) + s);
    }
}

fn build_suite_path(stack: &[Option<String>], classname: Option<&str>) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for entry in stack.iter().flatten() {
        let trimmed = entry.trim();
        if !trimmed.is_empty() && parts.last().copied() != Some(trimmed) {
            parts.push(trimmed);
        }
    }
    if let Some(cn) = classname.map(str::trim).filter(|s| !s.is_empty()) {
        if parts.last().copied() != Some(cn) {
            parts.push(cn);
        }
    }
    (!parts.is_empty()).then(|| parts.join(" / "))
}

fn apply_junit_child_text(tc: &mut OpenTestCase, kind: CaseChildKind, raw_text: &str) {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return;
    }
    match kind {
        CaseChildKind::Failure => {
            if tc.message.is_none() {
                if let Some(first) = trimmed.lines().find(|l| !l.trim().is_empty()) {
                    tc.message = Some(first.trim().to_string());
                }
            }
            if !tc.output.is_empty() {
                tc.output.push_str("\n\n");
            }
            tc.output.push_str(trimmed);
        }
        CaseChildKind::Skipped => {
            if tc.message.is_none() {
                tc.message = Some(trimmed.to_string());
            }
        }
        CaseChildKind::SystemOut | CaseChildKind::SystemErr => {
            if !tc.output.is_empty() {
                tc.output.push_str("\n\n");
            }
            tc.output.push_str(trimmed);
        }
    }
}

fn finalize_junit_case(id: usize, mut tc: OpenTestCase) -> TestCase {
    if tc.file.is_none() && !tc.output.is_empty() {
        if let Some((file, line)) = extract_file_line_from_text(&tc.output) {
            tc.file = Some(file);
            tc.line = Some(line);
        }
    }
    let output = (!tc.output.is_empty()).then_some(tc.output);
    TestCase {
        id,
        name: tc.name,
        suite: tc.suite,
        status: tc.status,
        duration_ms: tc.duration_ms,
        file: tc.file,
        line: tc.line,
        message: tc.message,
        output,
    }
}

fn strip_ansi(line: &str) -> std::borrow::Cow<'_, str> {
    if !line.contains('\x1b') {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    std::borrow::Cow::Owned(out)
}

fn parse_cargo_binary_header(trimmed: &str) -> Option<String> {
    if let Some(rest) = trimmed.strip_prefix("Running ") {
        let rest = rest.trim();
        if let Some(after_unit) = rest.strip_prefix("unittests ") {
            let (path, bin) = split_parens_tail(after_unit);
            let crate_name = bin.and_then(cargo_binary_crate_name);
            return Some(match (crate_name, path) {
                (Some(krate), Some(p)) => format!("{krate} ({p})"),
                (Some(krate), None) => krate,
                (None, Some(p)) => p.to_string(),
                (None, None) => rest.to_string(),
            });
        }
        let (path, bin) = split_parens_tail(rest);
        if let Some(p) = path {
            return Some(p.to_string());
        }
        if let Some(krate) = bin.and_then(cargo_binary_crate_name) {
            return Some(krate);
        }
        return Some(rest.to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("Doc-tests ") {
        let name = rest.trim();
        if !name.is_empty() {
            return Some(format!("Doc-tests {name}"));
        }
    }
    None
}

fn split_parens_tail(text: &str) -> (Option<&str>, Option<&str>) {
    if let Some(open) = text.rfind('(') {
        if text.ends_with(')') {
            let head = text[..open].trim();
            let tail = text[open + 1..text.len() - 1].trim();
            return (
                (!head.is_empty()).then_some(head),
                (!tail.is_empty()).then_some(tail),
            );
        }
    }
    let trimmed = text.trim();
    ((!trimmed.is_empty()).then_some(trimmed), None)
}

fn cargo_binary_crate_name(path: &str) -> Option<String> {
    let base = path.rsplit(['/', '\\']).next()?.trim();
    if base.is_empty() {
        return None;
    }
    let stem = base.strip_suffix(".exe").unwrap_or(base);
    if let Some((prefix, hash)) = stem.rsplit_once('-') {
        if !prefix.is_empty()
            && hash.len() >= 8
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(prefix.to_string());
        }
    }
    Some(stem.to_string())
}

fn parse_cargo_test_line(trimmed: &str) -> Option<(String, TestCaseStatus, Option<u64>)> {
    let rest = trimmed.strip_prefix("test ")?;
    let (name_part, status_part) = rest.rsplit_once(" ... ")?;
    let name = name_part.trim();
    if name.is_empty() {
        return None;
    }
    let status_trimmed = status_part.trim();
    let (status_head, duration_ms) = extract_trailing_seconds(status_trimmed);
    let status = if status_head == "ok" {
        TestCaseStatus::Passed
    } else if status_head == "FAILED" {
        TestCaseStatus::Failed
    } else if status_head == "ignored" || status_head.starts_with("ignored,") {
        TestCaseStatus::Skipped
    } else if status_head.starts_with("bench:") {
        TestCaseStatus::Passed
    } else {
        return None;
    };
    Some((name.to_string(), status, duration_ms))
}

fn extract_trailing_seconds(text: &str) -> (&str, Option<u64>) {
    if let Some(rest) = text.strip_suffix("s)") {
        if let Some(open) = rest.rfind(" (") {
            let num = &rest[open + 2..];
            if let Ok(secs) = num.parse::<f64>() {
                if secs.is_finite() && secs >= 0.0 {
                    return (rest[..open].trim(), Some((secs * 1000.0).round() as u64));
                }
            }
        }
    }
    (text, None)
}

struct CargoSummaryLine {
    failed_flag: bool,
    passed: usize,
    failed: usize,
    ignored: usize,
    duration_ms: Option<u64>,
}

fn parse_cargo_summary_line(trimmed: &str) -> Option<CargoSummaryLine> {
    let rest = trimmed.strip_prefix("test result: ")?;
    let (failed_flag, body) = if let Some(after) = rest.strip_prefix("ok.") {
        (false, after)
    } else {
        (true, rest.strip_prefix("FAILED.")?)
    };
    let mut passed = None;
    let mut failed = None;
    let mut ignored = 0usize;
    let mut duration_ms = None;
    for part in body.split(';') {
        let p = part.trim();
        if let Some(num) = p.strip_suffix(" passed") {
            passed = num.trim().parse::<usize>().ok();
        } else if let Some(num) = p.strip_suffix(" failed") {
            failed = num.trim().parse::<usize>().ok();
        } else if let Some(num) = p.strip_suffix(" ignored") {
            if let Ok(n) = num.trim().parse::<usize>() {
                ignored = n;
            }
        } else if let Some(after) = p.strip_prefix("finished in ") {
            if let Some(num) = after.trim().strip_suffix('s') {
                if let Ok(secs) = num.trim().parse::<f64>() {
                    if secs.is_finite() && secs >= 0.0 {
                        duration_ms = Some((secs * 1000.0).round() as u64);
                    }
                }
            }
        }
    }
    Some(CargoSummaryLine {
        failed_flag,
        passed: passed?,
        failed: failed?,
        ignored,
        duration_ms,
    })
}

fn is_cargo_running_header(trimmed: &str) -> bool {
    let Some(rest) = trimmed.strip_prefix("running ") else {
        return false;
    };
    let Some(num) = rest
        .strip_suffix(" tests")
        .or_else(|| rest.strip_suffix(" test"))
    else {
        return false;
    };
    !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())
}

fn parse_cargo_failure_header(trimmed: &str) -> Option<String> {
    let rest = trimmed.strip_prefix("---- ")?;
    let name = rest
        .strip_suffix(" stdout ----")
        .or_else(|| rest.strip_suffix(" stderr ----"))?
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

fn extract_panic_info(output: &str) -> (Option<String>, Option<String>, Option<u32>) {
    let mut file = None;
    let mut line_num = None;
    let mut message = None;
    let lines: Vec<&str> = output.lines().collect();
    for (idx, &raw) in lines.iter().enumerate() {
        let trimmed = raw.trim();
        if let Some(after) = trimmed.split_once("panicked at ").map(|(_, r)| r) {
            if let Some(quoted) = after.strip_prefix('\'') {
                if let Some((msg, loc)) = quoted.rsplit_once("', ") {
                    if !msg.is_empty() {
                        message = Some(msg.to_string());
                    }
                    if let Some((f, l)) = parse_file_line_token(loc) {
                        file = Some(f);
                        line_num = Some(l);
                    }
                }
            } else {
                let loc = after.trim_end_matches(':');
                if let Some((f, l)) = parse_file_line_token(loc) {
                    file = Some(f);
                    line_num = Some(l);
                }
                let mut parts = Vec::new();
                for next in lines.iter().skip(idx + 1).take(3) {
                    let t = next.trim();
                    if t.is_empty() || t.starts_with("note: run with `RUST_BACKTRACE") {
                        break;
                    }
                    parts.push(t);
                }
                if !parts.is_empty() {
                    message = Some(parts.join(" "));
                }
            }
            break;
        }
    }
    if file.is_none() {
        if let Some((f, l)) = extract_file_line_from_text(output) {
            file = Some(f);
            line_num = Some(l);
        }
    }
    if message.is_none() {
        if let Some(first) = lines
            .iter()
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with("note: run with `RUST_BACKTRACE"))
        {
            message = Some(first.to_string());
        }
    }
    (message, file, line_num)
}

fn parse_file_line_token(token: &str) -> Option<(String, u32)> {
    let clean = token.trim().trim_matches(|c| matches!(c, '(' | ')' | ',' | ':'));
    let mut parts = clean.rsplitn(3, ':');
    let last = parts.next()?;
    let second = parts.next()?;
    let rest = parts.next();
    let (path, line_str) = match rest {
        Some(path) if last.bytes().all(|b| b.is_ascii_digit()) && second.bytes().all(|b| b.is_ascii_digit()) => {
            (path, second)
        }
        _ if last.bytes().all(|b| b.is_ascii_digit()) => {
            let path = match rest {
                Some(prefix) => &clean[..prefix.len() + 1 + second.len()],
                None => second,
            };
            (path, last)
        }
        _ => return None,
    };
    let line = line_str.parse::<u32>().ok().filter(|&n| n > 0)?;
    if !looks_like_source_path(path) {
        return None;
    }
    Some((path.to_string(), line))
}

fn looks_like_source_path(path: &str) -> bool {
    if path.is_empty() || path.contains(' ') || path.starts_with("http://") || path.starts_with("https://") {
        return false;
    }
    let Some((_, ext)) = path.rsplit_once('.') else {
        return false;
    };
    !ext.is_empty() && ext.len() <= 8 && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn extract_file_line_from_text(text: &str) -> Option<(String, u32)> {
    for line in text.lines() {
        for word in line.split_whitespace() {
            let trimmed = word.trim_matches(|c| matches!(c, '(' | ')' | '[' | ']' | ',' | ';' | '\'' | '"'));
            if let Some((path, num)) = parse_file_line_token(trimmed) {
                return Some((path, num));
            }
        }
    }
    None
}

fn parse_cargo_test(raw: &str) -> Option<ParsedTestResults> {
    let mut cases: Vec<TestCase> = Vec::new();
    let mut current_suite: Option<String> = None;
    let mut saw_cargo_marker = false;
    let mut saw_summary = false;
    let mut declared = DeclaredCounts::default();
    let mut declared_failed_flag = false;
    let mut total_duration_ms = 0u64;
    let mut saw_duration = false;

    let mut failed_index_in_suite: HashMap<String, usize> = HashMap::new();
    let mut failed_index_global: HashMap<String, usize> = HashMap::new();
    let mut capturing: Option<(String, String)> = None;

    let flush_capture = |capturing: &mut Option<(String, String)>,
                         cases: &mut [TestCase],
                         suite_map: &HashMap<String, usize>,
                         global_map: &HashMap<String, usize>| {
        let Some((name, buf)) = capturing.take() else {
            return;
        };
        let trimmed = buf.trim();
        if trimmed.is_empty() {
            return;
        }
        let target_idx = suite_map
            .get(&name)
            .or_else(|| global_map.get(&name))
            .copied();
        let Some(idx) = target_idx else {
            return;
        };
        let case = &mut cases[idx];
        let (msg, file, line) = extract_panic_info(trimmed);
        if case.message.is_none() {
            case.message = msg;
        }
        if case.file.is_none() {
            case.file = file;
            case.line = line;
        }
        match case.output.as_mut() {
            Some(existing) => {
                existing.push_str("\n\n");
                existing.push_str(trimmed);
            }
            None => {
                case.output = Some(trimmed.to_string());
            }
        }
    };

    for raw_line in raw.lines() {
        let clean = strip_ansi(raw_line);
        let trimmed = clean.trim();

        if let Some(suite) = parse_cargo_binary_header(trimmed) {
            flush_capture(
                &mut capturing,
                &mut cases,
                &failed_index_in_suite,
                &failed_index_global,
            );
            failed_index_in_suite.clear();
            current_suite = Some(suite);
            continue;
        }

        if is_cargo_running_header(trimmed) {
            flush_capture(
                &mut capturing,
                &mut cases,
                &failed_index_in_suite,
                &failed_index_global,
            );
            saw_cargo_marker = true;
            continue;
        }

        if let Some(summary) = parse_cargo_summary_line(trimmed) {
            flush_capture(
                &mut capturing,
                &mut cases,
                &failed_index_in_suite,
                &failed_index_global,
            );
            saw_cargo_marker = true;
            saw_summary = true;
            declared_failed_flag |= summary.failed_flag;
            declared.passed = Some(declared.passed.unwrap_or(0) + summary.passed);
            declared.failed = Some(declared.failed.unwrap_or(0) + summary.failed);
            declared.skipped = Some(declared.skipped.unwrap_or(0) + summary.ignored);
            if let Some(ms) = summary.duration_ms {
                total_duration_ms += ms;
                saw_duration = true;
            }
            continue;
        }

        if let Some(fail_name) = parse_cargo_failure_header(trimmed) {
            flush_capture(
                &mut capturing,
                &mut cases,
                &failed_index_in_suite,
                &failed_index_global,
            );
            capturing = Some((fail_name, String::new()));
            continue;
        }

        if trimmed == "failures:" {
            flush_capture(
                &mut capturing,
                &mut cases,
                &failed_index_in_suite,
                &failed_index_global,
            );
            continue;
        }

        if let Some((_, ref mut buf)) = capturing {
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(clean.as_ref());
            continue;
        }

        if let Some((name, status, duration_ms)) = parse_cargo_test_line(trimmed) {
            saw_cargo_marker = true;
            let id = cases.len();
            if status == TestCaseStatus::Failed {
                failed_index_in_suite.insert(name.clone(), id);
                failed_index_global.insert(name.clone(), id);
            }
            let suite = current_suite.clone().or_else(|| {
                name.rsplit_once("::")
                    .map(|(prefix, _)| prefix.to_string())
            });
            cases.push(TestCase {
                id,
                name,
                suite,
                status,
                duration_ms,
                file: None,
                line: None,
                message: None,
                output: None,
            });
        }
    }

    flush_capture(
        &mut capturing,
        &mut cases,
        &failed_index_in_suite,
        &failed_index_global,
    );

    if !saw_cargo_marker {
        return None;
    }

    let declared_opt = saw_summary.then_some(declared);
    let (counts, count_note, outcome) =
        reconcile_counts(&cases, declared_opt, false, declared_failed_flag);

    Some(ParsedTestResults {
        format: TestResultsFormat::CargoTest,
        suite: None,
        command: Some("cargo test".to_string()),
        duration_ms: saw_duration.then_some(total_duration_ms),
        counts,
        count_note,
        outcome,
        cases,
        unparsed_reason: None,
    })
}

pub fn build_test_result_rows(
    parsed: &ParsedTestResults,
    filter: TestResultsFilter,
    query: &str,
) -> Vec<TestResultRow> {
    let needle = query.trim().to_ascii_lowercase();
    let matches_case = |case: &TestCase| {
        let status_ok = match filter {
            TestResultsFilter::Failed => case.status == TestCaseStatus::Failed,
            TestResultsFilter::Skipped => case.status == TestCaseStatus::Skipped,
            TestResultsFilter::Passed => case.status == TestCaseStatus::Passed,
            TestResultsFilter::All => true,
        };
        if !status_ok {
            return false;
        }
        if needle.is_empty() {
            return true;
        }
        case.name.to_ascii_lowercase().contains(&needle)
            || case
                .suite
                .as_deref()
                .is_some_and(|s| s.to_ascii_lowercase().contains(&needle))
            || case
                .file
                .as_deref()
                .is_some_and(|f| f.to_ascii_lowercase().contains(&needle))
            || case
                .message
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().contains(&needle))
    };

    let has_any_suite = parsed.cases.iter().any(|c| c.suite.is_some());
    let mut group_order: Vec<String> = Vec::new();
    let mut group_indices: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(usize, usize, usize, Vec<usize>)> = Vec::new();

    for (idx, case) in parsed.cases.iter().enumerate() {
        if !matches_case(case) {
            continue;
        }
        let key = case
            .suite
            .as_deref()
            .or(parsed.suite.as_deref())
            .unwrap_or("Tests")
            .to_string();
        let group_idx = match group_indices.get(&key) {
            Some(&existing) => existing,
            None => {
                let next = groups.len();
                group_order.push(key.clone());
                group_indices.insert(key, next);
                groups.push((0, 0, 0, Vec::new()));
                next
            }
        };
        let entry = &mut groups[group_idx];
        match case.status {
            TestCaseStatus::Passed => entry.0 += 1,
            TestCaseStatus::Failed => entry.1 += 1,
            TestCaseStatus::Skipped => entry.2 += 1,
            TestCaseStatus::Unknown => {}
        }
        entry.3.push(idx);
    }

    let emit_headers = has_any_suite || groups.len() > 1 || parsed.suite.is_some();
    let total_cases: usize = groups.iter().map(|g| g.3.len()).sum();
    let mut rows = Vec::with_capacity(total_cases + if emit_headers { groups.len() } else { 0 });
    for (name, (passed, failed, skipped, case_ids)) in group_order.into_iter().zip(groups) {
        if emit_headers {
            rows.push(TestResultRow::SuiteHeader {
                name,
                passed,
                failed,
                skipped,
            });
        }
        for idx in case_ids {
            rows.push(TestResultRow::Case(idx));
        }
    }
    rows
}

pub fn format_failures_prompt(artifact: &OrchArtifact, parsed: &ParsedTestResults) -> String {
    let version = artifact.version.max(1);
    let failing: Vec<&TestCase> = parsed
        .cases
        .iter()
        .filter(|c| c.status == TestCaseStatus::Failed)
        .collect();
    let total = failing.len();
    let noun = if total == 1 { "failure" } else { "failures" };
    let mut out = format!(
        "Fix {total} test {noun} from **\"{}\"** (`{}`, v{version}):\n\n",
        artifact.title, artifact.id
    );
    if let Some(command) = parsed.command.as_deref().filter(|c| !c.trim().is_empty()) {
        let _ = writeln!(out, "- Command: `{}`\n", command.trim());
    }
    for (index, case) in failing.iter().take(MAX_PROMPT_FAILURES).enumerate() {
        let location = match (&case.file, case.line) {
            (Some(file), Some(line)) => format!(" (`{file}:{line}`)"),
            (Some(file), None) => format!(" (`{file}`)"),
            _ => String::new(),
        };
        let suite = case
            .suite
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| format!("{s} · "))
            .unwrap_or_default();
        let _ = writeln!(out, "{}. **{suite}{}**{location}", index + 1, case.name);
        if let Some(msg) = case.message.as_deref().map(str::trim).filter(|m| !m.is_empty()) {
            let single_line = msg.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
            let _ = writeln!(out, "   {single_line}");
        }
    }
    if total > MAX_PROMPT_FAILURES {
        let more = total - MAX_PROMPT_FAILURES;
        let _ = writeln!(out, "\n…and {more} more failing tests.");
    }
    out
}

pub fn normalize_check_command(command: &str) -> String {
    command
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_canonical_json_with_counts_duration_command_and_unknown_fields() {
        let input = r#"{
            "suite": "cart",
            "command": "npm test",
            "duration_ms": 1420,
            "passed": 2,
            "failed": 1,
            "skipped": 1,
            "extra_root_field": {"ignored": true},
            "cases": [
                {
                    "name": "applies PIXEL10",
                    "suite": "discounts",
                    "status": "passed",
                    "duration_ms": 12,
                    "unknown_case_field": 99
                },
                {
                    "name": "free delivery after discount",
                    "suite": "discounts",
                    "status": "failed",
                    "duration_ms": 28,
                    "file": "src/cart.js",
                    "line": 22,
                    "message": "expected 2.95, got 0",
                    "output": "AssertionError: expected 2.95, got 0\n  at src/cart.js:22"
                },
                {
                    "name": "handles expired coupon",
                    "suite": "discounts",
                    "status": "skipped"
                },
                {
                    "name": "mystery status does not break parser",
                    "status": "quarantined"
                }
            ]
        }"#;
        let parsed = parse_test_results(input);
        assert_eq!(parsed.format, TestResultsFormat::Json);
        assert_eq!(parsed.suite.as_deref(), Some("cart"));
        assert_eq!(parsed.command.as_deref(), Some("npm test"));
        assert_eq!(parsed.duration_ms, Some(1420));
        assert_eq!(parsed.outcome, TestOutcome::Failed);
        assert_eq!(parsed.counts.passed, 1);
        assert_eq!(parsed.counts.failed, 1);
        assert_eq!(parsed.counts.skipped, 1);
        assert_eq!(parsed.counts.other, 1);
        assert_eq!(parsed.pill_summary(), "1 failed, 1 passed");
        assert_eq!(parsed.cases[1].file.as_deref(), Some("src/cart.js"));
        assert_eq!(parsed.cases[1].line, Some(22));
        assert_eq!(parsed.cases[3].status, TestCaseStatus::Unknown);
    }

    #[test]
    fn parses_nested_json_suites() {
        let input = r#"{
            "suite": "store",
            "suites": [
                {
                    "name": "basket",
                    "cases": [{"name": "adds item", "status": "passed"}],
                    "suites": [
                        {
                            "name": "discounts",
                            "cases": [{"name": "applies code", "status": "passed"}]
                        }
                    ]
                }
            ]
        }"#;
        let parsed = parse_test_results(input);
        assert_eq!(parsed.outcome, TestOutcome::Passed);
        assert_eq!(parsed.counts.passed, 2);
        assert_eq!(parsed.cases[0].suite.as_deref(), Some("store / basket"));
        assert_eq!(
            parsed.cases[1].suite.as_deref(),
            Some("store / basket / discounts")
        );
    }

    #[test]
    fn reconciles_disagreeing_declared_counts_and_never_inflates_passes() {
        let fewer_listed = r#"{
            "passed": 14,
            "failed": 0,
            "cases": [
                {"name": "t1", "status": "passed"},
                {"name": "t2", "status": "passed"}
            ]
        }"#;
        let parsed = parse_test_results(fewer_listed);
        assert_eq!(parsed.counts.passed, 2);
        assert_eq!(parsed.count_note.as_deref(), Some("2 of 14 listed"));

        let fewer_declared = r#"{
            "passed": 1,
            "failed": 0,
            "cases": [
                {"name": "t1", "status": "passed"},
                {"name": "t2", "status": "passed"}
            ]
        }"#;
        let parsed = parse_test_results(fewer_declared);
        assert_eq!(parsed.counts.passed, 1);
        assert_eq!(parsed.count_note.as_deref(), Some("2 listed, 1 declared"));

        let empty_cases_claimed_passed = r#"{
            "passed": 14,
            "failed": 0,
            "cases": []
        }"#;
        let parsed = parse_test_results(empty_cases_claimed_passed);
        assert_eq!(parsed.counts.passed, 0);
        assert_eq!(parsed.outcome, TestOutcome::Empty);
        assert_eq!(parsed.pill_summary(), "No tests found");
        assert_eq!(parsed.count_note.as_deref(), Some("0 of 14 listed"));
    }

    #[test]
    fn never_reports_passed_for_empty_zero_or_unreadable_input() {
        for raw in [
            "",
            "   \n\t ",
            "not test results at all",
            "{broken json",
            r#"{"foo": "bar"}"#,
            r#"{"passed": 0, "failed": 0, "cases": []}"#,
            r#"<notjunit><item/></notjunit>"#,
            r#"<testsuite name="empty" tests="0" failures="0"/>"#,
            "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n",
        ] {
            let parsed = parse_test_results(raw);
            assert_ne!(parsed.outcome, TestOutcome::Passed, "for input: {raw:?}");
            assert_eq!(parsed.pill_summary(), "No tests found", "for input: {raw:?}");
        }
    }

    #[test]
    fn parses_junit_xml_with_nested_suites_cdata_and_escaped_entities() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <testsuites name="all" tests="4" failures="1" errors="0" skipped="1" time="1.25">
            <!-- comment to ignore -->
            <testsuite name="api" tests="4" failures="1" skipped="1" time="1.25">
                <testsuite name="auth">
                    <testcase name="validates &quot;bearer&quot; &amp; &lt;token&gt;" classname="jwt" time="0.042"/>
                    <testcase name="rejects expired &#x27;key&#x27;" classname="jwt" file="src/auth.rs" line="88" time="0.105">
                        <failure message="expected 401 &lt; 500 &amp; ok" type="AssertionError"><![CDATA[assert_eq!(status, 401)
left: 200 & <raw>
right: 401]]></failure>
                        <system-out>token=abc&amp;def</system-out>
                    </testcase>
                    <testcase name="refresh rotation" classname="jwt" time="0.0">
                        <skipped message="waiting for oauth&#10;v2"/>
                    </testcase>
                    <testcase name="health check" time="0.01"/>
                </testsuite>
            </testsuite>
        </testsuites>"#;
        let parsed = parse_test_results(xml);
        assert_eq!(parsed.format, TestResultsFormat::JunitXml);
        assert_eq!(parsed.save_extension(), "xml");
        assert_eq!(parsed.duration_ms, Some(1250));
        assert_eq!(parsed.outcome, TestOutcome::Failed);
        assert_eq!(parsed.counts.passed, 2);
        assert_eq!(parsed.counts.failed, 1);
        assert_eq!(parsed.counts.skipped, 1);
        assert_eq!(parsed.count_note, None);
        assert_eq!(parsed.cases[0].name, "validates \"bearer\" & <token>");
        assert_eq!(parsed.cases[0].suite.as_deref(), Some("api / auth / jwt"));
        assert_eq!(parsed.cases[0].duration_ms, Some(42));
        assert_eq!(parsed.cases[1].name, "rejects expired 'key'");
        assert_eq!(parsed.cases[1].file.as_deref(), Some("src/auth.rs"));
        assert_eq!(parsed.cases[1].line, Some(88));
        assert_eq!(
            parsed.cases[1].message.as_deref(),
            Some("expected 401 < 500 & ok")
        );
        let out = parsed.cases[1].output.as_deref().unwrap();
        assert!(out.contains("left: 200 & <raw>"));
        assert!(out.contains("token=abc&def"));
        assert_eq!(parsed.cases[2].status, TestCaseStatus::Skipped);
        assert_eq!(
            parsed.cases[2].message.as_deref(),
            Some("waiting for oauth\nv2")
        );
        assert_eq!(parsed.cases[3].suite.as_deref(), Some("api / auth"));
    }

    #[test]
    fn parses_multi_binary_cargo_test_output_with_ansi_and_panics() {
        let log = "\
   Compiling roger-state v0.1.0 (/repo)
    Finished `test` profile [optimized + debuginfo] target(s) in 0.80s
     Running unittests src/lib.rs (target/debug/deps/roger_state-1a2b3c4d5e6f)

running 3 tests
test logic::a::passes ... \x1b[32mok\x1b[0m
test logic::a::skipped_one ... \x1b[33mignored, slow\x1b[0m
test logic::b::fails ... \x1b[31mFAILED\x1b[0m

failures:

---- logic::b::fails stdout ----

thread 'logic::b::fails' panicked at crates/roger-state/src/logic/b.rs:42:9:
assertion `left == right` failed
  left: 1
 right: 2
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    logic::b::fails

test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.04s

     Running tests/integration.rs (target/debug/deps/integration-abcdef123456)

running 2 tests
test end_to_end ... ok
test another_ok ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.16s

   Doc-tests roger_state

running 1 test
test crates/roger-state/src/lib.rs - foo (line 10) ... ok

test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.30s
";
        let parsed = parse_test_results(log);
        assert_eq!(parsed.format, TestResultsFormat::CargoTest);
        assert_eq!(parsed.save_extension(), "txt");
        assert_eq!(parsed.outcome, TestOutcome::Failed);
        assert_eq!(parsed.counts.passed, 4);
        assert_eq!(parsed.counts.failed, 1);
        assert_eq!(parsed.counts.skipped, 1);
        assert_eq!(parsed.duration_ms, Some(500));
        assert_eq!(parsed.cases.len(), 6);
        assert_eq!(
            parsed.cases[0].suite.as_deref(),
            Some("roger_state (src/lib.rs)")
        );
        assert_eq!(
            parsed.cases[2].file.as_deref(),
            Some("crates/roger-state/src/logic/b.rs")
        );
        assert_eq!(parsed.cases[2].line, Some(42));
        assert!(parsed.cases[2]
            .message
            .as_deref()
            .unwrap()
            .contains("assertion `left == right` failed"));
        assert_eq!(
            parsed.cases[3].suite.as_deref(),
            Some("tests/integration.rs")
        );
        assert_eq!(
            parsed.cases[5].suite.as_deref(),
            Some("Doc-tests roger_state")
        );
    }

    #[test]
    fn handles_truncated_junit_and_truncated_cargo_test_safely() {
        let truncated_xml = r#"<testsuite name="unit" tests="14" failures="0">
            <testcase name="a"/>
            <testcase name="b"/>
            <testcase name="c" tim"#;
        let parsed = parse_test_results(truncated_xml);
        assert_eq!(parsed.format, TestResultsFormat::JunitXml);
        assert_eq!(parsed.counts.passed, 2);
        assert_eq!(parsed.count_note.as_deref(), Some("2 of 14 listed"));

        let truncated_cargo = "running 10 tests\ntest a ... ok\ntest b ... FAILED\n";
        let parsed = parse_test_results(truncated_cargo);
        assert_eq!(parsed.format, TestResultsFormat::CargoTest);
        assert_eq!(parsed.outcome, TestOutcome::Failed);
        assert_eq!(parsed.counts.passed, 1);
        assert_eq!(parsed.counts.failed, 1);

        let truncated_json = r#"{"passed": 14, "cases": [{"name": "a", "status": "pas"#;
        let parsed = parse_test_results(truncated_json);
        assert_eq!(parsed.format, TestResultsFormat::Unparsed);
        assert_eq!(parsed.outcome, TestOutcome::Unparsed);
        assert_eq!(parsed.pill_summary(), "No tests found");
    }

    #[test]
    fn parses_20000_cases_in_all_three_formats() {
        let mut json_buf = String::from(r#"{"suite":"scale","passed":19995,"failed":5,"cases":["#);
        for i in 0..20_000usize {
            if i > 0 {
                json_buf.push(',');
            }
            let status = if i < 5 { "failed" } else { "passed" };
            let suite = i / 500;
            let _ = write!(
                json_buf,
                r#"{{"name":"case_{i}","suite":"suite_{suite}","status":"{status}"}}"#
            );
        }
        json_buf.push_str("]}");
        let parsed_json = parse_test_results(&json_buf);
        assert_eq!(parsed_json.cases.len(), 20_000);
        assert_eq!(parsed_json.counts.passed, 19_995);
        assert_eq!(parsed_json.counts.failed, 5);
        let rows = build_test_result_rows(&parsed_json, TestResultsFilter::All, "");
        assert_eq!(rows.len(), 20_040);

        let mut xml_buf = String::from(r#"<testsuite name="scale" tests="20000" failures="3">"#);
        for i in 0..20_000usize {
            if i < 3 {
                let _ = write!(
                    xml_buf,
                    r#"<testcase name="x_{i}" classname="s"><failure message="boom"/></testcase>"#
                );
            } else {
                let _ = write!(xml_buf, r#"<testcase name="x_{i}" classname="s"/>"#);
            }
        }
        xml_buf.push_str("</testsuite>");
        let parsed_xml = parse_test_results(&xml_buf);
        assert_eq!(parsed_xml.cases.len(), 20_000);
        assert_eq!(parsed_xml.counts.passed, 19_997);
        assert_eq!(parsed_xml.counts.failed, 3);

        let mut cargo_buf = String::from("running 20000 tests\n");
        for i in 0..20_000usize {
            let status = if i < 2 { "FAILED" } else { "ok" };
            let _ = writeln!(cargo_buf, "test mod_{}::case_{i} ... {status}", i / 1000);
        }
        cargo_buf.push_str("test result: FAILED. 19998 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.50s\n");
        let parsed_cargo = parse_test_results(&cargo_buf);
        assert_eq!(parsed_cargo.cases.len(), 20_000);
        assert_eq!(parsed_cargo.counts.passed, 19_998);
        assert_eq!(parsed_cargo.counts.failed, 2);
    }

    #[test]
    fn formats_failures_prompt_with_locations_and_messages() {
        let artifact: OrchArtifact = serde_json::from_value(json!({
            "id": "oart_t1",
            "task_id": "otask_1",
            "kind": "test_results",
            "title": "Cart tests",
            "version": 2
        }))
        .unwrap();
        let parsed = parse_test_results(
            r#"{
                "command": "cargo test -p cart",
                "cases": [
                    {
                        "name": "applies_code",
                        "suite": "discounts",
                        "status": "failed",
                        "file": "src/cart.rs",
                        "line": 42,
                        "message": "left != right"
                    },
                    {
                        "name": "ok_case",
                        "status": "passed"
                    }
                ]
            }"#,
        );
        let prompt = format_failures_prompt(&artifact, &parsed);
        assert!(prompt.contains("Fix 1 test failure"));
        assert!(prompt.contains("Cart tests"));
        assert!(prompt.contains("cargo test -p cart"));
        assert!(prompt.contains("discounts · applies_code"));
        assert!(prompt.contains("src/cart.rs:42"));
        assert!(prompt.contains("left != right"));
    }

    #[test]
    fn failing_preview_caps_at_three_and_counts_remaining() {
        let parsed = parse_test_results(
            r#"{
                "cases": [
                    {"name": "f1", "status": "failed"},
                    {"name": "f2", "status": "failed"},
                    {"name": "f3", "status": "failed"},
                    {"name": "f4", "status": "failed"},
                    {"name": "f5", "status": "failed"},
                    {"name": "p1", "status": "passed"}
                ]
            }"#,
        );
        let (names, more) = parsed.failing_preview(3);
        assert_eq!(names, ["f1", "f2", "f3"]);
        assert_eq!(more, 2);
    }

    #[test]
    fn handles_all_skipped_summary_only_and_malformed_xml() {
        let skipped = parse_test_results(
            r#"{"cases": [{"name": "a", "status": "skipped"}, {"name": "b", "status": "ignored"}]}"#,
        );
        assert_eq!(skipped.outcome, TestOutcome::Skipped);
        assert_eq!(skipped.pill_summary(), "2 skipped");

        let summary_only = parse_test_results(r#"{"passed": 12, "failed": 0, "duration_ms": 400}"#);
        assert_eq!(summary_only.outcome, TestOutcome::Passed);
        assert_eq!(summary_only.counts.passed, 12);
        assert_eq!(summary_only.pill_summary(), "12 passed");

        let cut_xml = r#"<testsuite name="broken" tests="5""#;
        let parsed = parse_test_results(cut_xml);
        assert_eq!(parsed.format, TestResultsFormat::Unparsed);
        assert_eq!(parsed.outcome, TestOutcome::Unparsed);
        assert_eq!(parsed.pill_summary(), "No tests found");

        let old_panic = "\
running 1 test
test legacy_fail ... FAILED

failures:

---- legacy_fail stdout ----
thread 'legacy_fail' panicked at 'boom happened', src/legacy.rs:19:5

failures:
    legacy_fail

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
";
        let parsed = parse_test_results(old_panic);
        assert_eq!(parsed.cases[0].file.as_deref(), Some("src/legacy.rs"));
        assert_eq!(parsed.cases[0].line, Some(19));
        assert_eq!(parsed.cases[0].message.as_deref(), Some("boom happened"));
    }

    #[test]
    fn filters_and_groups_rows_by_suite_and_query() {
        let parsed = parse_test_results(
            r#"{
                "cases": [
                    {"name": "alpha_ok", "suite": "cart", "status": "passed"},
                    {"name": "beta_fail", "suite": "cart", "status": "failed", "message": "bad coupon"},
                    {"name": "gamma_skip", "suite": "checkout", "status": "skipped"}
                ]
            }"#,
        );
        assert_eq!(parsed.default_filter(), TestResultsFilter::Failed);
        let failed = build_test_result_rows(&parsed, TestResultsFilter::Failed, "");
        assert_eq!(failed.len(), 2);
        assert!(matches!(&failed[0], TestResultRow::SuiteHeader { name, failed: 1, .. } if name == "cart"));
        assert_eq!(failed[1], TestResultRow::Case(1));

        let by_msg = build_test_result_rows(&parsed, TestResultsFilter::All, "coupon");
        assert_eq!(by_msg.len(), 2);
        assert_eq!(by_msg[1], TestResultRow::Case(1));
    }
}
