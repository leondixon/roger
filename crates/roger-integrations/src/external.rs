use crate::path_env::{augmented_path_os, find_executable_in_augmented_path};
use crate::slack::{SlackState, SlackStatus};
use roger_backend_models::events::{CoreEvent, CoreEventPublisher};
use roger_backend_models::models::{AppSettings, AttachedContextItem, BrowserScreenshot};
use roger_db::Database;
use roger_workspace::git_diff;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::process::Command;
use uuid::Uuid;

const PLAYWRIGHT_READY_MARKER: &str = ".chromium-ready";
const PLAYWRIGHT_BROWSER_MISSING: &str = "Executable doesn't exist";
const BROWSER_CAPTURE_CACHE_TTL: Duration = Duration::from_secs(60);

static BROWSER_CAPTURE_AVAILABILITY_CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> =
    OnceLock::new();

pub use roger_protocol::{
    ExternalServiceStatus, LinearComment, LinearIssueAssignee, LinearIssueRelation,
    LinearIssueScope, LinearIssueState, LinearViewer, LinearWorkspace,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearIssue {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub priority: String,
    pub assignee: String,
    #[serde(default)]
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub assignee_email: Option<String>,
    pub labels: Vec<String>,
    pub url: String,
    pub comments: Vec<LinearComment>,
    pub updated_at: String,
    /// The workflow state's type ("started", "completed", …), where the query asks for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_color: Option<String>,
    #[serde(default)]
    pub relations: Vec<LinearIssueRelation>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinearIssueParentRef {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub state_name: String,
    pub state_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearAssignedIssue {
    pub id: String,
    pub identifier: String,
    pub title: String,
    pub url: String,
    pub updated_at: String,
    pub priority: u8,
    pub priority_label: String,
    pub state: LinearIssueState,
    pub team_key: String,
    pub assignee: Option<LinearIssueAssignee>,
    pub project: Option<LinearIssueProject>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub relations: Vec<LinearIssueRelation>,
    #[serde(default)]
    pub parent: Option<LinearIssueParentRef>,
    #[serde(default)]
    pub children: Vec<LinearIssueParentRef>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearIssueProject {
    pub id: String,
    pub name: String,
    pub initiatives: Vec<LinearIssueInitiative>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearIssueInitiative {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinearAssignedIssues {
    pub issues: Vec<LinearAssignedIssue>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinearErrorCode {
    NotConfigured,
    Auth,
    RateLimited,
    Upstream,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinearError {
    #[serde(rename = "error")]
    pub message: String,
    pub code: LinearErrorCode,
}

impl LinearError {
    fn new(code: LinearErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

// `duplicate` is its own state type in Linear, not a flavour of `canceled`.
// why: Linear rejects any query costing over 10,000 points, and nested lists multiply by the page
// size, so adding a list here means shrinking the page.
macro_rules! linear_pane_issue_connection {
    () => {
        r#"(
            first: 40,
            after: $after,
            orderBy: updatedAt,
            filter: { state: { type: { nin: ["completed","canceled","duplicate"] } } }
        ) {
            pageInfo { hasNextPage endCursor }
            nodes {
                id
                identifier
                title
                url
                updatedAt
                priority
                priorityLabel
                state { name type position color }
                team { key }
                assignee { id name }
                project { id name initiatives(first: 10) { nodes { id name } } }
                labels(first: 10) { nodes { name } }
                relations(first: 20) { nodes { id type relatedIssue { id identifier title state { name type } } } }
                inverseRelations(first: 20) { nodes { id type issue { id identifier title state { name type } } } }
                parent { id identifier title state { name type } }
                children(first: 20) { nodes { id identifier title state { name type } } }
            }
        }"#
    };
}

const LINEAR_ASSIGNED_ISSUES_QUERY: &str = concat!(
    "query AssignedIssues($after: String) { viewer { assignedIssues",
    linear_pane_issue_connection!(),
    " } }"
);

const LINEAR_ALL_ISSUES_QUERY: &str = concat!(
    "query AllIssues($after: String) { issues",
    linear_pane_issue_connection!(),
    " }"
);

/// why: bounds the time and API quota one refresh costs, at 2,000 issues of 40 a page.
const LINEAR_PANE_MAX_PAGES: usize = 50;

// Archived issues are included: a card may link one long after Linear has archived it.
const LINEAR_ISSUES_BY_IDENTIFIER_QUERY: &str = r#"
    query IssuesByIdentifier($filter: IssueFilter!) {
        issues(first: 50, includeArchived: true, filter: $filter) {
            nodes {
                id
                identifier
                title
                description
                priorityLabel
                url
                updatedAt
                state { name type color }
                assignee { name }
                labels(first: 10) { nodes { name } }
                relations(first: 20) {
                    nodes {
                        id
                        type
                        relatedIssue {
                            id
                            identifier
                            title
                            state { name type }
                        }
                    }
                }
                inverseRelations(first: 20) {
                    nodes {
                        id
                        type
                        issue {
                            id
                            identifier
                            title
                            state { name type }
                        }
                    }
                }
            }
        }
    }
"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedIssuesConnection {
    page_info: AssignedIssuesPageInfo,
    nodes: Vec<AssignedIssueNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedIssuesPageInfo {
    has_next_page: bool,
    end_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedIssueNode {
    id: String,
    identifier: String,
    title: String,
    url: String,
    updated_at: String,
    // GraphQL Float, so `2.0` is as valid as `2`.
    priority: f64,
    priority_label: String,
    state: LinearIssueState,
    team: AssignedIssueTeam,
    assignee: Option<LinearIssueAssignee>,
    project: Option<AssignedIssueProject>,
    #[serde(default)]
    labels: Option<AssignedIssueLabelsConnection>,
    #[serde(default)]
    relations: Option<AssignedIssueRelationsConnection>,
    #[serde(default)]
    inverse_relations: Option<AssignedIssueInverseRelationsConnection>,
    #[serde(default)]
    parent: Option<AssignedIssueRefNode>,
    #[serde(default)]
    children: Option<AssignedIssueChildrenConnection>,
}

#[derive(Deserialize, Default)]
struct AssignedIssueLabelsConnection {
    #[serde(default)]
    nodes: Vec<AssignedIssueLabelNode>,
}

#[derive(Deserialize)]
struct AssignedIssueLabelNode {
    name: String,
}

#[derive(Deserialize, Default)]
struct AssignedIssueRelationsConnection {
    #[serde(default)]
    nodes: Vec<AssignedIssueRelationNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedIssueRelationNode {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "type")]
    relation_type: String,
    #[serde(default)]
    related_issue: Option<AssignedIssueRefNode>,
}

#[derive(Deserialize, Default)]
struct AssignedIssueInverseRelationsConnection {
    #[serde(default)]
    nodes: Vec<AssignedIssueInverseRelationNode>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignedIssueInverseRelationNode {
    #[serde(default)]
    id: String,
    #[serde(default, rename = "type")]
    relation_type: String,
    #[serde(default)]
    issue: Option<AssignedIssueRefNode>,
}

#[derive(Deserialize, Default)]
struct AssignedIssueChildrenConnection {
    #[serde(default)]
    nodes: Vec<AssignedIssueRefNode>,
}

#[derive(Deserialize)]
struct AssignedIssueRefNode {
    #[serde(default)]
    id: String,
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    state: Option<AssignedIssueRefState>,
}

#[derive(Deserialize, Default)]
struct AssignedIssueRefState {
    #[serde(default)]
    name: String,
    #[serde(default, rename = "type")]
    state_type: String,
}

impl From<AssignedIssueRefNode> for LinearIssueParentRef {
    fn from(node: AssignedIssueRefNode) -> Self {
        let state = node.state.unwrap_or_default();
        Self {
            id: node.id,
            identifier: node.identifier,
            title: node.title,
            state_name: state.name,
            state_type: state.state_type,
        }
    }
}

#[derive(Deserialize)]
struct AssignedIssueTeam {
    key: String,
}

#[derive(Deserialize)]
struct AssignedIssueProject {
    id: String,
    name: String,
    initiatives: AssignedIssueInitiatives,
}

#[derive(Deserialize)]
struct AssignedIssueInitiatives {
    nodes: Vec<LinearIssueInitiative>,
}

impl From<AssignedIssueProject> for LinearIssueProject {
    fn from(project: AssignedIssueProject) -> Self {
        Self {
            id: project.id,
            name: project.name,
            initiatives: project.initiatives.nodes,
        }
    }
}

impl From<AssignedIssueNode> for LinearAssignedIssue {
    fn from(node: AssignedIssueNode) -> Self {
        let labels = node
            .labels
            .map(|c| c.nodes.into_iter().map(|l| l.name).collect())
            .unwrap_or_default();
        let mut relations = Vec::new();
        if let Some(conn) = node.relations {
            for rel in conn.nodes {
                if let Some(target) = rel.related_issue {
                    let state = target.state.unwrap_or_default();
                    relations.push(LinearIssueRelation {
                        id: rel.id,
                        relation_type: rel.relation_type,
                        issue_id: target.id,
                        issue_identifier: target.identifier,
                        issue_title: target.title,
                        issue_state_name: state.name,
                        issue_state_type: state.state_type,
                        inverse: false,
                    });
                }
            }
        }
        if let Some(conn) = node.inverse_relations {
            for rel in conn.nodes {
                if let Some(target) = rel.issue {
                    let state = target.state.unwrap_or_default();
                    relations.push(LinearIssueRelation {
                        id: rel.id,
                        relation_type: rel.relation_type,
                        issue_id: target.id,
                        issue_identifier: target.identifier,
                        issue_title: target.title,
                        issue_state_name: state.name,
                        issue_state_type: state.state_type,
                        inverse: true,
                    });
                }
            }
        }
        let parent = node.parent.map(LinearIssueParentRef::from);
        let children = node
            .children
            .map(|c| c.nodes.into_iter().map(LinearIssueParentRef::from).collect())
            .unwrap_or_default();
        Self {
            id: node.id,
            identifier: node.identifier,
            title: node.title,
            url: node.url,
            updated_at: node.updated_at,
            priority: node.priority as u8,
            priority_label: node.priority_label,
            state: node.state,
            team_key: node.team.key,
            assignee: node.assignee,
            project: node.project.map(Into::into),
            labels,
            relations,
            parent,
            children,
        }
    }
}

fn deserialize_optional_string_or_number<'de, D>(
    deserializer: D,
) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<Value>::deserialize(deserializer)?;
    Ok(match opt {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s),
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(other) => Some(other.to_string()),
    })
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LinearUpdateReq {
    pub title: Option<String>,
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_string_or_number")]
    pub priority: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinearCommentReq {
    pub body: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BrowserCaptureReq {
    pub url: String,
    pub title: Option<String>,
    pub source_path: Option<String>,
    pub chat_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserServiceStatus {
    pub playwright_available: bool,
    pub installing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binary_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExternalIntegrationsStatus {
    pub linear: ExternalServiceStatus,
    pub slack: SlackStatus,
    pub browser: BrowserServiceStatus,
}

fn env_non_empty(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn managed_playwright_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("playwright")
}

fn managed_playwright_binary(data_dir: &Path) -> PathBuf {
    managed_playwright_dir(data_dir)
        .join("node_modules")
        .join(".bin")
        .join("playwright")
}

fn find_system_chromium() -> Option<PathBuf> {
    for candidate in ["chromium", "chromium-browser", "google-chrome"] {
        if let Some(path) = find_executable_in_augmented_path(candidate) {
            return Some(path);
        }
    }
    None
}

#[cfg(target_os = "linux")]
async fn playwright_screenshot_with_executable(
    pw: &Path,
    chromium_path: &Path,
    url: &str,
    dest: &Path,
) -> Result<(), String> {
    let runtime = find_executable_in_augmented_path("node")
        .or_else(|| find_executable_in_augmented_path("bun"))
        .ok_or_else(|| "Neither node nor bun found on PATH".to_string())?;
    let script = r#"
const { chromium } = require('playwright');
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.ROGER_CHROMIUM_PATH });
  try {
    const page = await browser.newPage();
    await page.goto(process.env.ROGER_CAPTURE_URL, { waitUntil: 'load' });
    await page.screenshot({ path: process.env.ROGER_CAPTURE_DEST });
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
"#;
    let mut cmd = Command::new(&runtime);
    cmd.arg("-e")
        .arg(script)
        .env("PATH", augmented_path_os())
        .env("ROGER_CHROMIUM_PATH", chromium_path)
        .env("ROGER_CAPTURE_URL", url)
        .env("ROGER_CAPTURE_DEST", dest)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(node_modules) = pw.parent().and_then(Path::parent) {
        if node_modules.file_name().and_then(|n| n.to_str()) == Some("node_modules") {
            let node_path = match env::var_os("NODE_PATH") {
                Some(existing) if !existing.is_empty() => {
                    let mut combined = node_modules.as_os_str().to_os_string();
                    combined.push(":");
                    combined.push(existing);
                    combined
                }
                _ => node_modules.as_os_str().to_os_string(),
            };
            cmd.env("NODE_PATH", node_path);
        }
    }
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| "system chromium screenshot timed out after 30s".to_string())?
        .map_err(|e| format!("failed to launch system chromium via playwright: {e}"))?;
    if out.status.success() && dest.is_file() {
        Ok(())
    } else {
        Err(summarize_command_error("playwright system chromium", &out))
    }
}

fn has_bundled_playwright_chromium(data_dirs: &[PathBuf]) -> bool {
    for dir in data_dirs {
        if managed_playwright_dir(dir).join(PLAYWRIGHT_READY_MARKER).is_file() {
            return true;
        }
    }
    let mut cache_dirs = Vec::new();
    if let Some(custom) = env_non_empty("PLAYWRIGHT_BROWSERS_PATH") {
        cache_dirs.push(PathBuf::from(custom));
    }
    if let Some(cache) = dirs::cache_dir() {
        cache_dirs.push(cache.join("ms-playwright"));
    }
    if let Some(home) = dirs::home_dir() {
        cache_dirs.push(home.join(".cache").join("ms-playwright"));
        cache_dirs.push(home.join("Library").join("Caches").join("ms-playwright"));
    }
    for dir in cache_dirs {
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_str()
                    .is_some_and(|n| n.starts_with("chromium"))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn check_browser_capture_available() -> bool {
    let has_js_runtime = find_executable_in_augmented_path("node").is_some()
        || find_executable_in_augmented_path("bun").is_some();
    if !has_js_runtime {
        return false;
    }

    let mut data_dirs = Vec::new();
    if let Some(base) = dirs::data_dir() {
        data_dirs.push(base.join("Clankers"));
        data_dirs.push(base.join("roger-worker"));
    }
    let has_playwright = data_dirs
        .iter()
        .any(|dir| find_playwright_binary(Some(dir)).is_some())
        || find_playwright_binary(None).is_some();
    if !has_playwright {
        return false;
    }

    has_bundled_playwright_chromium(&data_dirs) || find_system_chromium().is_some()
}

pub fn is_browser_capture_available() -> bool {
    let cache = BROWSER_CAPTURE_AVAILABILITY_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((captured_at, available)) = *guard {
            if captured_at.elapsed() < BROWSER_CAPTURE_CACHE_TTL {
                return available;
            }
        }
    }
    let available = check_browser_capture_available();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), available));
    }
    available
}

fn find_playwright_binary(data_dir: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = data_dir {
        let managed_dir = managed_playwright_dir(dir);
        let managed_bin = managed_playwright_binary(dir);
        if managed_bin.is_file() && managed_dir.join(PLAYWRIGHT_READY_MARKER).is_file() {
            return Some(managed_bin);
        }
    }
    if let Some(bin) = find_executable_in_augmented_path("playwright") {
        return Some(bin);
    }
    if let Ok(cwd) = env::current_dir() {
        let local_bin = cwd.join("node_modules").join(".bin").join("playwright");
        if local_bin.is_file() {
            return Some(local_bin);
        }
    }
    None
}

async fn install_playwright_chromium(pw: &Path) -> Result<(), String> {
    let mut cmd = Command::new(pw);
    cmd.args(["install", "chromium"])
        .env("PATH", augmented_path_os())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(300), cmd.output())
        .await
        .map_err(|_| "Timed out downloading Chromium for Playwright after 300s.".to_string())?
        .map_err(|e| format!("Failed to run playwright install chromium: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(summarize_command_error("Playwright Chromium install", &out))
    }
}

async fn run_playwright_screenshot(
    pw: &Path,
    url: &str,
    dest: &Path,
    options: &[&str],
) -> Result<(), ScreenshotFailure> {
    let mut cmd = Command::new(pw);
    cmd.arg("screenshot")
        .args(options)
        .arg(url)
        .arg(dest)
        .env("PATH", augmented_path_os())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.output())
        .await
        .map_err(|_| ScreenshotFailure::other("playwright screenshot timed out after 30s"))?
        .map_err(|e| {
            ScreenshotFailure::other(format!("failed to start playwright ({}): {e}", pw.display()))
        })?;
    if out.status.success() && dest.is_file() {
        Ok(())
    } else {
        Err(ScreenshotFailure {
            message: summarize_command_error("playwright screenshot", &out),
            browser_missing: output_has_missing_browser(&out),
        })
    }
}

struct ScreenshotFailure {
    message: String,
    browser_missing: bool,
}

impl ScreenshotFailure {
    fn other(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            browser_missing: false,
        }
    }
}

fn output_has_missing_browser(out: &std::process::Output) -> bool {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    stderr.contains(PLAYWRIGHT_BROWSER_MISSING) || stdout.contains(PLAYWRIGHT_BROWSER_MISSING)
}

type ChromiumRestoreRx = tokio::sync::watch::Receiver<Option<Result<(), String>>>;

struct ChromiumRestoreGuard {
    restores: Arc<Mutex<HashMap<PathBuf, ChromiumRestoreRx>>>,
    pw: PathBuf,
}

impl Drop for ChromiumRestoreGuard {
    fn drop(&mut self) {
        self.restores
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.pw);
    }
}

struct AtomicFlagReset(Arc<AtomicBool>);
impl Drop for AtomicFlagReset {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn summarize_command_error(label: &str, out: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    // why: Playwright ends its errors with a boxed hint and Node stack frames, which would hide the error itself.
    let is_box = |trimmed: &str| trimmed.starts_with(['╔', '║', '╚']);
    let is_stack_noise = |trimmed: &str| {
        trimmed.starts_with("at ") || trimmed.starts_with("Node.js v")
    };
    let is_detail = |l: &&str| {
        let trimmed = l.trim();
        !trimmed.is_empty() && !is_box(trimmed) && !is_stack_noise(trimmed)
    };
    let is_non_box = |l: &&str| {
        let trimmed = l.trim();
        !trimmed.is_empty() && !is_box(trimmed)
    };
    fn missing_line(text: &str) -> Option<&str> {
        text.lines()
            .find(|l| l.contains(PLAYWRIGHT_BROWSER_MISSING))
    }
    let detail = missing_line(&stderr)
        .or_else(|| missing_line(&stdout))
        .or_else(|| stderr.lines().rev().find(is_detail))
        .or_else(|| stdout.lines().rev().find(is_detail))
        .or_else(|| stderr.lines().rev().find(is_non_box))
        .or_else(|| stdout.lines().rev().find(is_non_box))
        .map(str::trim)
        .unwrap_or("");
    if detail.is_empty() {
        format!("{label} failed (exit status {})", out.status)
    } else {
        format!("{label} failed: {detail}")
    }
}

const LINEAR_ASSIGNED_CACHE_TTL: Duration = Duration::from_secs(60);

struct CachedLinearAssigned {
    issues: LinearAssignedIssues,
    fetched_at: String,
    inserted_at: Instant,
}

fn linear_cache_key(api_key: &str, scope: LinearIssueScope) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    api_key.hash(&mut hasher);
    let scope_str = match scope {
        LinearIssueScope::Me => "me",
        LinearIssueScope::All => "all",
    };
    format!("{scope_str}:{}:{:016x}", api_key.len(), hasher.finish())
}

fn pick_linear_state_id(states: &[Value], target_status: &str) -> Option<String> {
    let needle = target_status.trim();
    if needle.is_empty() {
        return None;
    }
    if let Some(id) = states
        .iter()
        .find(|s| {
            s.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.trim().eq_ignore_ascii_case(needle))
        })
        .and_then(|s| s.get("id").and_then(Value::as_str))
    {
        return Some(id.to_string());
    }
    states
        .iter()
        .filter(|s| {
            s.get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.trim().eq_ignore_ascii_case(needle))
        })
        .min_by(|a, b| {
            let pa = a
                .get("position")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY);
            let pb = b
                .get("position")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY);
            pa.total_cmp(&pb)
        })
        .and_then(|s| s.get("id").and_then(Value::as_str))
        .map(str::to_string)
}

#[derive(Clone)]
pub struct ExternalIntegrations {
    pub(super) http: reqwest::Client,
    linear_graphql_url: String,
    pub(super) slack_api_base: String,
    pub(super) slack: Arc<SlackState>,
    pub(super) slack_env: fn(&str) -> Option<String>,
    data_dir: Option<PathBuf>,
    playwright_installing: Arc<AtomicBool>,
    playwright_last_error: Arc<Mutex<Option<String>>>,
    chromium_restores: Arc<Mutex<HashMap<PathBuf, ChromiumRestoreRx>>>,
    linear_assigned_cache: Arc<Mutex<HashMap<String, CachedLinearAssigned>>>,
}

impl Default for ExternalIntegrations {
    fn default() -> Self {
        Self::new()
    }
}

impl ExternalIntegrations {
    pub fn new() -> Self {
        let mut s = Self::with_base_urls("https://api.linear.app/graphql", "https://slack.com/api");
        s.slack_env = env_non_empty;
        s
    }

    pub fn with_data_dir(data_dir: PathBuf) -> Self {
        Self::with_data_dir_and_urls(data_dir, None)
    }

    pub fn with_data_dir_and_urls(
        data_dir: PathBuf,
        base_urls: Option<(String, String)>,
    ) -> Self {
        let mut s = match base_urls {
            Some((linear, slack)) => Self::with_base_urls(linear, slack),
            None => Self::new(),
        };
        s.data_dir = Some(data_dir);
        s
    }

    pub fn with_base_urls(
        linear_graphql_url: impl Into<String>,
        slack_api_base: impl Into<String>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            http,
            linear_graphql_url: linear_graphql_url.into(),
            slack_api_base: slack_api_base.into().trim_end_matches('/').to_string(),
            slack: Arc::default(),
            // Ambient Slack credentials are only ever sent to the real Slack.
            slack_env: |_| None,
            data_dir: None,
            playwright_installing: Arc::new(AtomicBool::new(false)),
            playwright_last_error: Arc::new(Mutex::new(None)),
            chromium_restores: Arc::new(Mutex::new(HashMap::new())),
            linear_assigned_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn find_playwright_binary(&self) -> Option<PathBuf> {
        find_playwright_binary(self.data_dir.as_deref())
    }

    pub fn linear_api_key(settings: &AppSettings) -> Option<String> {
        let from_settings = settings.linear_api_key.trim();
        if !from_settings.is_empty() {
            return Some(from_settings.to_string());
        }
        env_non_empty("LINEAR_API_KEY")
    }

    pub async fn status(&self, settings: &AppSettings) -> ExternalIntegrationsStatus {
        let linear_key = Self::linear_api_key(settings).is_some();
        let slack = self.slack_status(settings).await;
        let pw_bin = self.find_playwright_binary();
        let installing = self.playwright_installing.load(Ordering::SeqCst);
        let last_error = self
            .playwright_last_error
            .lock()
            .ok()
            .and_then(|g| g.clone());
        ExternalIntegrationsStatus {
            linear: ExternalServiceStatus {
                configured: linear_key,
            },
            slack,
            browser: BrowserServiceStatus {
                playwright_available: pw_bin.is_some(),
                installing,
                binary_path: pw_bin.map(|p| p.to_string_lossy().to_string()),
                last_error,
            },
        }
    }

    pub async fn install_playwright(
        &self,
        settings: &AppSettings,
    ) -> Result<ExternalIntegrationsStatus, String> {
        if self
            .playwright_installing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Playwright installation is already in progress.".to_string());
        }
        let _guard = AtomicFlagReset(self.playwright_installing.clone());
        if let Ok(mut err) = self.playwright_last_error.lock() {
            *err = None;
        }

        let result = self.install_playwright_inner().await;
        if let Err(ref e) = result {
            if let Ok(mut err) = self.playwright_last_error.lock() {
                *err = Some(e.clone());
            }
            return Err(e.clone());
        }

        drop(_guard);
        Ok(self.status(settings).await)
    }

    async fn install_playwright_inner(&self) -> Result<(), String> {
        let base_data_dir = self
            .data_dir
            .clone()
            .or_else(|| dirs::data_dir().map(|d| d.join("Clankers")))
            .ok_or_else(|| "Could not determine application data directory.".to_string())?;
        let pw_dir = managed_playwright_dir(&base_data_dir);
        tokio::fs::create_dir_all(&pw_dir)
            .await
            .map_err(|e| format!("Failed to create Playwright directory: {e}"))?;

        let pkg_json = pw_dir.join("package.json");
        if !pkg_json.is_file() {
            tokio::fs::write(
                &pkg_json,
                "{\"name\":\"roger-playwright\",\"private\":true}\n",
            )
            .await
            .map_err(|e| format!("Failed to write package.json: {e}"))?;
        }

        let marker = pw_dir.join(PLAYWRIGHT_READY_MARKER);
        let _ = tokio::fs::remove_file(&marker).await;

        let aug_path = augmented_path_os();
        let npm_bin = find_executable_in_augmented_path("npm");
        let bun_bin = find_executable_in_augmented_path("bun");

        let (pkg_mgr, pkg_args): (PathBuf, Vec<&str>) = if let Some(npm) = npm_bin {
            (
                npm,
                vec!["install", "--no-audit", "--no-fund", "playwright"],
            )
        } else if let Some(bun) = bun_bin {
            (bun, vec!["add", "playwright"])
        } else {
            return Err(
                "Could not find npm or bun on PATH. Install Node.js (or Bun) and try again."
                    .to_string(),
            );
        };

        let mut install_cmd = Command::new(&pkg_mgr);
        install_cmd
            .args(&pkg_args)
            .current_dir(&pw_dir)
            .env("PATH", &aug_path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let pkg_out = tokio::time::timeout(Duration::from_secs(180), install_cmd.output())
            .await
            .map_err(|_| "Timed out installing playwright package after 180s.".to_string())?
            .map_err(|e| format!("Failed to run {}: {e}", pkg_mgr.display()))?;
        if !pkg_out.status.success() {
            return Err(summarize_command_error("Playwright package install", &pkg_out));
        }

        let pw_bin = managed_playwright_binary(&base_data_dir);
        if !pw_bin.is_file() {
            return Err(format!(
                "Playwright binary was not found at {} after install.",
                pw_bin.display()
            ));
        }

        self.restore_playwright_chromium(&pw_bin).await?;

        tokio::fs::write(&marker, format!("{}\n", Utc::now().to_rfc3339()))
            .await
            .map_err(|e| format!("Failed to mark Playwright ready: {e}"))?;

        Ok(())
    }

    // ========================================================================
    // Linear
    // ========================================================================

    pub async fn list_linear_issues(
        &self,
        query: Option<&str>,
        status: Option<&str>,
        settings: &AppSettings,
    ) -> Result<Vec<LinearIssue>, String> {
        let (_, issues) = self
            .list_linear_issues_with_viewer(query, status, settings)
            .await?;
        Ok(issues)
    }

    pub async fn list_linear_issues_with_viewer(
        &self,
        query: Option<&str>,
        status: Option<&str>,
        settings: &AppSettings,
    ) -> Result<(Option<LinearViewer>, Vec<LinearIssue>), String> {
        let api_key = Self::linear_api_key(settings)
            .ok_or("Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.")?;
        let (gql, variables) = build_linear_issues_graphql(query, status);
        let payload = if variables.as_object().is_some_and(|m| !m.is_empty()) {
            json!({ "query": gql, "variables": variables })
        } else {
            json!({ "query": gql })
        };
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("Linear request failed: {e}"))?;
        let body: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Linear response: {e}"))?;
        if let Some(errs) = body.get("errors") {
            return Err(format!("Linear GraphQL error: {errs}"));
        }
        let viewer = body.pointer("/data/viewer").and_then(|v| {
            let id = v.get("id").and_then(Value::as_str)?.trim().to_string();
            if id.is_empty() {
                return None;
            }
            Some(LinearViewer {
                id,
                name: v
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                email: v
                    .get("email")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            })
        });
        let st = status.unwrap_or("").trim().to_ascii_lowercase();
        let mut seen_ids = std::collections::HashSet::new();
        let mut issues = Vec::new();
        for pointer in [
            "/data/exactIssues/nodes",
            "/data/filteredIssues/nodes",
            "/data/searchIssues/nodes",
            "/data/issues/nodes",
        ] {
            if let Some(nodes) = body.pointer(pointer).and_then(Value::as_array) {
                for node in nodes {
                    let issue = parse_linear_issue_node(node);
                    let dedup_key = if !issue.id.is_empty() {
                        issue.id.clone()
                    } else {
                        issue.identifier.clone()
                    };
                    if !dedup_key.is_empty() && !seen_ids.insert(dedup_key) {
                        continue;
                    }
                    if !st.is_empty() && !issue.status.to_ascii_lowercase().contains(&st) {
                        continue;
                    }
                    issues.push(issue);
                }
            }
        }
        Ok((viewer, issues))
    }

    /// The open issues the Linear pane lists, following Linear's cursor up to the page cap.
    pub async fn list_open_linear_issues(
        &self,
        scope: LinearIssueScope,
        settings: &AppSettings,
    ) -> Result<LinearAssignedIssues, LinearError> {
        let api_key = Self::linear_api_key(settings).ok_or_else(|| {
            LinearError::new(
                LinearErrorCode::NotConfigured,
                "Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.",
            )
        })?;
        self.list_open_linear_issues_with_key(&api_key, scope).await
    }

    pub async fn list_open_linear_issues_cached(
        &self,
        api_key: &str,
        scope: LinearIssueScope,
        force_refresh: bool,
    ) -> Result<(LinearAssignedIssues, String), LinearError> {
        let trimmed_key = api_key.trim();
        if trimmed_key.is_empty() {
            return Err(LinearError::new(
                LinearErrorCode::NotConfigured,
                "Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.",
            ));
        }
        let cache_key = linear_cache_key(trimmed_key, scope);
        if !force_refresh {
            if let Ok(cache) = self.linear_assigned_cache.lock() {
                if let Some(entry) = cache.get(&cache_key) {
                    if entry.inserted_at.elapsed() < LINEAR_ASSIGNED_CACHE_TTL {
                        return Ok((entry.issues.clone(), entry.fetched_at.clone()));
                    }
                }
            }
        }
        match self.list_open_linear_issues_with_key(trimmed_key, scope).await {
            Ok(issues) => {
                let fetched_at = Utc::now().to_rfc3339();
                if let Ok(mut cache) = self.linear_assigned_cache.lock() {
                    cache.insert(
                        cache_key,
                        CachedLinearAssigned {
                            issues: issues.clone(),
                            fetched_at: fetched_at.clone(),
                            inserted_at: Instant::now(),
                        },
                    );
                }
                Ok((issues, fetched_at))
            }
            Err(err) => {
                if err.code == LinearErrorCode::RateLimited && !force_refresh {
                    if let Ok(cache) = self.linear_assigned_cache.lock() {
                        if let Some(stale) = cache.get(&cache_key) {
                            return Ok((stale.issues.clone(), stale.fetched_at.clone()));
                        }
                    }
                }
                Err(err)
            }
        }
    }

    pub fn invalidate_linear_cache(&self) {
        if let Ok(mut cache) = self.linear_assigned_cache.lock() {
            cache.clear();
        }
    }

    async fn list_open_linear_issues_with_key(
        &self,
        api_key: &str,
        scope: LinearIssueScope,
    ) -> Result<LinearAssignedIssues, LinearError> {
        let query = match scope {
            LinearIssueScope::Me => LINEAR_ASSIGNED_ISSUES_QUERY,
            LinearIssueScope::All => LINEAR_ALL_ISSUES_QUERY,
        };
        let mut issues: Vec<LinearAssignedIssue> = Vec::new();
        let mut seen = HashSet::new();
        let mut after: Option<String> = None;
        for _ in 0..LINEAR_PANE_MAX_PAGES {
            let resp = self
                .http
                .post(&self.linear_graphql_url)
                .header("Authorization", api_key)
                .json(&json!({ "query": query, "variables": { "after": after } }))
                .send()
                .await
                .map_err(|e| {
                    LinearError::new(
                        LinearErrorCode::Upstream,
                        format!("Linear request failed: {e}"),
                    )
                })?;
            let status = resp.status();
            let body = resp.json::<Value>().await;
            let page = parse_issue_page(scope, status, body)?;
            // An issue updated mid-walk can move across a page boundary and arrive twice.
            issues.extend(
                page.nodes
                    .into_iter()
                    .filter(|node| seen.insert(node.id.clone()))
                    .map(LinearAssignedIssue::from),
            );
            if !page.page_info.has_next_page {
                return Ok(LinearAssignedIssues {
                    issues,
                    truncated: false,
                });
            }
            after = Some(page.page_info.end_cursor.ok_or_else(|| {
                LinearError::new(
                    LinearErrorCode::Upstream,
                    "Invalid Linear response: missing pageInfo.endCursor",
                )
            })?);
        }
        Ok(LinearAssignedIssues {
            issues,
            truncated: true,
        })
    }

    pub async fn get_linear_workspace(
        &self,
        settings: &AppSettings,
    ) -> Result<LinearWorkspace, LinearError> {
        let api_key = Self::linear_api_key(settings).ok_or_else(|| {
            LinearError::new(
                LinearErrorCode::NotConfigured,
                "Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.",
            )
        })?;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({ "query": LINEAR_WORKSPACE_QUERY }))
            .send()
            .await
            .map_err(|e| {
                LinearError::new(
                    LinearErrorCode::Upstream,
                    format!("Linear request failed: {e}"),
                )
            })?;
        let status = resp.status();
        let body = resp.json::<Value>().await;
        parse_workspace_response(status, body)
    }

    /// At most 50 identifiers such as `ABC-123`. Those the workspace does not have are absent
    /// from the result.
    pub async fn get_linear_issues_by_identifier(
        &self,
        identifiers: &[String],
        settings: &AppSettings,
    ) -> Result<Vec<LinearIssue>, LinearError> {
        let api_key = Self::linear_api_key(settings).ok_or_else(|| {
            LinearError::new(
                LinearErrorCode::NotConfigured,
                "Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.",
            )
        })?;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({
                "query": LINEAR_ISSUES_BY_IDENTIFIER_QUERY,
                "variables": { "filter": linear_identifier_filter(identifiers) },
            }))
            .send()
            .await
            .map_err(|e| {
                LinearError::new(
                    LinearErrorCode::Upstream,
                    format!("Linear request failed: {e}"),
                )
            })?;
        let status = resp.status();
        let body = resp.json::<Value>().await;
        parse_issues_by_identifier_response(status, body)
    }

    pub async fn get_linear_issue(
        &self,
        id_or_identifier: &str,
        settings: &AppSettings,
    ) -> Result<LinearIssue, String> {
        let target = id_or_identifier.trim();
        let api_key = Self::linear_api_key(settings)
            .ok_or("Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.")?;
        let gql = r#"
            query GetIssue($id: String!) {
                issue(id: $id) {
                    id
                    identifier
                    title
                    description
                    priorityLabel
                    url
                    updatedAt
                    state { name type color }
                    assignee { name }
                    labels { nodes { name } }
                    relations(first: 20) {
                        nodes {
                            id
                            type
                            relatedIssue {
                                id
                                identifier
                                title
                                state { name type }
                            }
                        }
                    }
                    inverseRelations(first: 20) {
                        nodes {
                            id
                            type
                            issue {
                                id
                                identifier
                                title
                                state { name type }
                            }
                        }
                    }
                    comments(first: 30) {
                        nodes {
                            id
                            body
                            createdAt
                            user { name }
                        }
                    }
                }
            }
        "#;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({ "query": gql, "variables": { "id": target } }))
            .send()
            .await
            .map_err(|e| format!("Linear request failed: {e}"))?;
        let body: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Linear response: {e}"))?;
        if let Some(node) = body.pointer("/data/issue").filter(|v| !v.is_null()) {
            return Ok(parse_linear_issue_node(node));
        }
        Err(format!("Linear issue '{target}' not found"))
    }

    pub async fn add_linear_comment(
        &self,
        id_or_identifier: &str,
        body_text: &str,
        settings: &AppSettings,
    ) -> Result<LinearComment, String> {
        let trimmed = body_text.trim();
        if trimmed.is_empty() {
            return Err("Comment body cannot be empty".to_string());
        }
        let target = id_or_identifier.trim();
        let api_key = Self::linear_api_key(settings)
            .ok_or("Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.")?;
        let issue = self.get_linear_issue(target, settings).await?;
        let gql = r#"
            mutation CreateComment($issueId: String!, $body: String!) {
                commentCreate(input: { issueId: $issueId, body: $body }) {
                    success
                    comment {
                        id
                        body
                        createdAt
                        user { name }
                    }
                }
            }
        "#;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({
                "query": gql,
                "variables": { "issueId": issue.id, "body": trimmed }
            }))
            .send()
            .await
            .map_err(|e| format!("Linear request failed: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Linear response: {e}"))?;
        let node = val
            .pointer("/data/commentCreate/comment")
            .ok_or_else(|| format!("Failed to create Linear comment: {val}"))?;
        Ok(LinearComment {
            id: node
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            author: node
                .pointer("/user/name")
                .and_then(Value::as_str)
                .unwrap_or("Unknown")
                .to_string(),
            body: node
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or(trimmed)
                .to_string(),
            created_at: node
                .get("createdAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    pub async fn update_linear_issue(
        &self,
        id_or_identifier: &str,
        req: LinearUpdateReq,
        settings: &AppSettings,
    ) -> Result<LinearIssue, String> {
        let target = id_or_identifier.trim();
        let api_key = Self::linear_api_key(settings)
            .ok_or("Linear API key is not configured. Add a Linear API key in Settings → Integrations or set LINEAR_API_KEY.")?;
        let existing = self.get_linear_issue(target, settings).await?;
        let mut input = serde_json::Map::new();
        if let Some(t) = req.title.filter(|s| !s.trim().is_empty()) {
            input.insert("title".into(), Value::String(t));
        }
        if let Some(d) = req.description {
            input.insert("description".into(), Value::String(d));
        }
        if let Some(p) = req.priority.as_deref() {
            let pnum = match p.trim().to_ascii_lowercase().as_str() {
                "urgent" | "1" => Some(1),
                "high" | "2" => Some(2),
                "medium" | "3" => Some(3),
                "low" | "4" => Some(4),
                _ => None,
            };
            if let Some(n) = pnum {
                input.insert("priority".into(), json!(n));
            }
        }
        if let Some(status_str) = req.status.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let state_id = self
                .resolve_linear_state_id(&api_key, &existing.id, status_str)
                .await?;
            input.insert("stateId".into(), Value::String(state_id));
        }
        let gql = r#"
            mutation UpdateIssue($id: String!, $input: IssueUpdateInput!) {
                issueUpdate(id: $id, input: $input) {
                    success
                    issue {
                        id
                        identifier
                        title
                        description
                        priorityLabel
                        url
                        updatedAt
                        state { name }
                        assignee { name }
                        labels { nodes { name } }
                        comments(first: 20) {
                            nodes { id body createdAt user { name } }
                        }
                    }
                }
            }
        "#;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({
                "query": gql,
                "variables": { "id": existing.id, "input": Value::Object(input) }
            }))
            .send()
            .await
            .map_err(|e| format!("Linear update failed: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Linear response: {e}"))?;
        let node = val
            .pointer("/data/issueUpdate/issue")
            .ok_or_else(|| format!("Linear update error: {val}"))?;
        self.invalidate_linear_cache();
        Ok(parse_linear_issue_node(node))
    }

    async fn resolve_linear_state_id(
        &self,
        api_key: &str,
        issue_id: &str,
        target_status: &str,
    ) -> Result<String, String> {
        let gql = r#"
            query GetIssueTeamStates($id: String!) {
                issue(id: $id) {
                    team {
                        states {
                            nodes { id name type position }
                        }
                    }
                }
            }
        "#;
        let resp = self
            .http
            .post(&self.linear_graphql_url)
            .header("Authorization", api_key)
            .json(&json!({
                "query": gql,
                "variables": { "id": issue_id }
            }))
            .send()
            .await
            .map_err(|e| format!("Linear request failed: {e}"))?;
        let val: Value = resp
            .json()
            .await
            .map_err(|e| format!("Invalid Linear response: {e}"))?;
        if let Some(errs) = val.get("errors") {
            return Err(format!("Linear GraphQL error: {errs}"));
        }
        let states = val
            .pointer("/data/issue/team/states/nodes")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("Linear issue team states missing for '{issue_id}'"))?;
        pick_linear_state_id(states, target_status)
            .ok_or_else(|| format!("Linear status '{target_status}' not found in issue team states"))
    }

    // ========================================================================
    // Browser Screenshot Capture
    // ========================================================================

    async fn restore_playwright_chromium(&self, pw: &Path) -> Result<(), String> {
        // why: Run in a shared spawned task so a cancelled HTTP request never kills the download mid-flight
        // and concurrent requests do not race on the same ms-playwright cache.
        let mut rx = {
            let mut restores = self
                .chromium_restores
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = restores.get(pw) {
                existing.clone()
            } else {
                let (tx, rx) = tokio::sync::watch::channel(None);
                restores.insert(pw.to_path_buf(), rx.clone());
                let pw_owned = pw.to_path_buf();
                let restores_map = Arc::clone(&self.chromium_restores);
                tokio::spawn(async move {
                    let _guard = ChromiumRestoreGuard {
                        restores: restores_map,
                        pw: pw_owned.clone(),
                    };
                    let result = install_playwright_chromium(&pw_owned).await;
                    let _ = tx.send(Some(result));
                });
                rx
            }
        };
        let result = rx
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "Playwright Chromium install stopped unexpectedly".to_string())?
            .as_ref()
            .cloned()
            .expect("wait_for ensured Some");
        result
    }

    pub async fn playwright_screenshot(
        &self,
        url: &str,
        dest: &Path,
        options: &[&str],
    ) -> Result<(), String> {
        let pw = self
            .find_playwright_binary()
            .ok_or_else(|| "Playwright is not installed".to_string())?;
        let Err(primary_err) = run_playwright_screenshot(&pw, url, dest, options).await else {
            return Ok(());
        };

        #[cfg(target_os = "linux")]
        if let Some(chromium_path) = find_system_chromium() {
            if playwright_screenshot_with_executable(&pw, &chromium_path, url, dest)
                .await
                .is_ok()
            {
                return Ok(());
            }
        }

        // why: The ready marker outlives the browser, which sits in a system cache that cleaners empty.
        let managed = self
            .data_dir
            .as_deref()
            .is_some_and(|dir| pw == managed_playwright_binary(dir));
        if managed && primary_err.browser_missing {
            self.restore_playwright_chromium(&pw).await?;
            return run_playwright_screenshot(&pw, url, dest, options)
                .await
                .map_err(|e| e.message);
        }

        Err(primary_err.message)
    }

    pub async fn capture_browser_screenshot(
        &self,
        db: &Database,
        events: &dyn CoreEventPublisher,
        req: BrowserCaptureReq,
    ) -> Result<BrowserScreenshot, String> {
        let page_url = req.url.trim().to_string();
        if page_url.is_empty() {
            return Err("url is required".to_string());
        }
        let id = format!("shot-{}", Uuid::new_v4());
        let filename = format!("{id}.png");
        let dest = db.attachments_dir.join(&filename);
        let title = req
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&page_url)
            .to_string();

        let source_path = req
            .source_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let saved = match source_path {
            Some(src) if !Path::new(src).is_file() => {
                return Err(format!("source_path is not an existing file: {src}"));
            }
            Some(src) => tokio::fs::copy(src, &dest)
                .await
                .map(|_| ())
                .map_err(|e| format!("Failed to copy screenshot file: {e}")),
            None => self
                .playwright_screenshot(&page_url, &dest, &[])
                .await
                .map_err(|e| format!("No screenshot of {page_url}: {e}")),
        };
        if let Err(e) = saved {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(e);
        }

        let shot = BrowserScreenshot {
            id,
            chat_id: req
                .chat_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            page_url,
            title,
            filename: filename.clone(),
            path: dest.to_string_lossy().to_string(),
            url: format!("/api/attachments/{filename}"),
            created_at: Utc::now().to_rfc3339(),
        };

        db.save_screenshot(&shot)?;
        events.publish_core(CoreEvent::BrowserScreenshot(shot.clone()));
        Ok(shot)
    }

    // ========================================================================
    // Context Pre-Fetch Block for Prompts
    // ========================================================================

    pub async fn fetch_context_prompt_block(
        &self,
        items: &[AttachedContextItem],
        workspace_dir: Option<&Path>,
        settings: &AppSettings,
    ) -> String {
        if items.is_empty() {
            return String::new();
        }
        let mut sections: Vec<String> = Vec::new();
        for item in items {
            match item.kind.trim().to_ascii_lowercase().as_str() {
                "linear" => {
                    if let Ok(issue) = self.get_linear_issue(&item.ref_id, settings).await {
                        let mut lines = vec![
                            format!("### Linear Issue: {} — {}", issue.identifier, issue.title),
                            format!(
                                "Status: {} | Priority: {} | Assignee: {}",
                                issue.status, issue.priority, issue.assignee
                            ),
                        ];
                        if !issue.labels.is_empty() {
                            lines.push(format!("Labels: {}", issue.labels.join(", ")));
                        }
                        if !issue.url.is_empty() {
                            lines.push(format!("URL: {}", issue.url));
                        }
                        if !issue.description.trim().is_empty() {
                            lines.push(format!("\nDescription:\n{}", issue.description.trim()));
                        }
                        if !issue.comments.is_empty() {
                            lines.push("\nComments:".to_string());
                            for c in &issue.comments {
                                lines.push(format!("- [{}] {}: {}", c.created_at, c.author, c.body));
                            }
                        }
                        sections.push(lines.join("\n"));
                    } else {
                        sections.push(format!(
                            "### Linear Issue: {} — {}\n{}",
                            item.ref_id, item.title, item.snippet
                        ));
                    }
                }
                "slack" => {
                    let thread_ts_meta = item
                        .metadata
                        .as_ref()
                        .and_then(|m| m.get("thread_ts"))
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    let (channel_ref, thread_ts) = if let Some((ch, ts)) = item.ref_id.split_once(':')
                    {
                        (ch, Some(ts))
                    } else {
                        (item.ref_id.as_str(), thread_ts_meta.as_deref())
                    };
                    if let Ok((ch_id, msgs)) = self
                        .get_slack_history(channel_ref, thread_ts, 30, settings)
                        .await
                    {
                        let mut lines = vec![format!(
                            "### Slack Channel: {} ({}){}",
                            item.title,
                            ch_id,
                            thread_ts
                                .map(|ts| format!(" — thread {ts}"))
                                .unwrap_or_default()
                        )];
                        for m in msgs {
                            lines.push(format!("- [{}] {}: {}", m.created_at, m.author, m.text));
                        }
                        sections.push(lines.join("\n"));
                    } else {
                        sections.push(format!(
                            "### Slack: {} ({})\n{}",
                            item.title, item.ref_id, item.snippet
                        ));
                    }
                }
                "diff" => {
                    if let Some(dir) = workspace_dir {
                        let diff = git_diff::capture_git_diff(dir).await;
                        let mut lines = vec![format!(
                            "### Git Diff ({}): {}",
                            diff.branch.as_deref().unwrap_or("detached"),
                            diff.summary
                        )];
                        if !diff.files.is_empty() {
                            for f in &diff.files {
                                lines.push(format!(
                                    "- [{}] {} (+{}/-{})",
                                    f.status, f.path, f.additions, f.deletions
                                ));
                            }
                        }
                        if !diff.raw_diff.trim().is_empty() {
                            let snippet: String = diff.raw_diff.chars().take(12_000).collect();
                            lines.push(format!("\n```diff\n{snippet}\n```"));
                        }
                        sections.push(lines.join("\n"));
                    } else {
                        sections.push(format!("### Git Diff: {}\n{}", item.title, item.snippet));
                    }
                }
                "quote" => {
                    let quoted = item
                        .snippet
                        .lines()
                        .map(|line| format!("> {line}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    sections.push(format!("### Quoted Excerpt\n{quoted}"));
                }
                "side_chat" => {
                    sections.push(format!(
                        "### Side Chat Outcome: {}\n{}",
                        item.title, item.snippet
                    ));
                }
                "doc_comments" => {
                    sections.push(format_doc_comments_context_item(item));
                }
                "thread" => {
                    let mut lines = vec![format!(
                        "### Orchestrator Thread: {} (task_id: `{}`)",
                        item.title, item.ref_id
                    )];
                    if !item.subtitle.trim().is_empty() {
                        lines.push(format!("Summary: {}", item.subtitle.trim()));
                    }
                    if !item.snippet.trim().is_empty() {
                        lines.push(item.snippet.trim().to_string());
                    }
                    sections.push(lines.join("\n"));
                }
                _ => {
                    sections.push(format!(
                        "### Context ({}): {}\n{}",
                        item.kind, item.title, item.snippet
                    ));
                }
            }
        }
        format!("<attached_context>\n{}\n</attached_context>", sections.join("\n\n"))
    }
}

fn format_doc_comments_context_item(item: &AttachedContextItem) -> String {
    let meta = item.metadata.as_ref();
    let file_path = meta
        .and_then(|m| m.get("file_path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let display_path = meta
        .and_then(|m| m.get("display_path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let label = display_path
        .or(file_path)
        .or_else(|| {
            let s = item.subtitle.trim();
            if s.is_empty() { None } else { Some(s) }
        })
        .or_else(|| {
            let r = item.ref_id.trim();
            if r.is_empty() { None } else { Some(r) }
        })
        .unwrap_or_else(|| item.title.trim());

    let mut lines: Vec<String> = Vec::new();
    if !label.is_empty() {
        lines.push(format!("### Inline Review Comments on `{label}`"));
    } else {
        lines.push(format!("### Inline Review Comments: {}", item.title));
    }
    if let Some(fp) = file_path {
        if display_path.is_some_and(|dp| dp != fp) {
            lines.push(format!("File path: `{fp}`"));
        }
    }
    if !label.is_empty() {
        lines.push(format!(
            "Note: These are inline review comments on `{label}` in the workspace. Address each comment when refining the document."
        ));
    } else {
        lines.push(
            "Note: These are inline review comments on the referenced markdown document in the workspace. Address each comment when refining the document."
                .to_string(),
        );
    }

    let comments = meta
        .and_then(|m| m.get("comments"))
        .and_then(Value::as_array)
        .filter(|arr| !arr.is_empty());

    if let Some(arr) = comments {
        for (idx, c) in arr.iter().enumerate() {
            let heading = c
                .get("heading")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let line_start = c.get("line_start").and_then(Value::as_i64);
            let line_end = c.get("line_end").and_then(Value::as_i64);
            let quote = c
                .get("quote")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            let body = c
                .get("body")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");

            let mut loc_parts: Vec<String> = Vec::new();
            if let Some(h) = heading {
                loc_parts.push(format!("Section: {h}"));
            }
            match (line_start, line_end) {
                (Some(s), Some(e)) if e > s => loc_parts.push(format!("Lines {s}-{e}")),
                (Some(s), _) => loc_parts.push(format!("Line {s}")),
                (None, Some(e)) => loc_parts.push(format!("Line {e}")),
                (None, None) => {}
            }

            let num = idx + 1;
            if loc_parts.is_empty() {
                lines.push(format!("\n{num}."));
            } else {
                lines.push(format!("\n{num}. [{}]", loc_parts.join(" | ")));
            }
            if !quote.is_empty() {
                for qline in quote.lines() {
                    lines.push(format!("   > {qline}"));
                }
            }
            if !body.is_empty() {
                let mut body_lines = body.lines();
                if let Some(first) = body_lines.next() {
                    lines.push(format!("   Feedback: {first}"));
                    for rest in body_lines {
                        lines.push(format!("   {rest}"));
                    }
                }
            }
        }
    } else if !item.snippet.trim().is_empty() {
        lines.push(String::new());
        lines.push(item.snippet.trim().to_string());
    }

    lines.join("\n")
}

const LINEAR_WORKSPACE_QUERY: &str =
    "query { organization { urlKey } teams(first: 250) { nodes { key } } }";

fn linear_response_body(
    status: reqwest::StatusCode,
    body: Result<Value, reqwest::Error>,
) -> Result<Value, LinearError> {
    let errors = body
        .as_ref()
        .ok()
        .and_then(|b| b.get("errors"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let has_code = |code: &str| {
        errors
            .iter()
            .any(|e| e.pointer("/extensions/code").and_then(Value::as_str) == Some(code))
    };
    // Status and error codes go first: a throttled or rejected reply may not be JSON at all.
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS || has_code("RATELIMITED") {
        return Err(LinearError::new(
            LinearErrorCode::RateLimited,
            "Linear rate limit reached",
        ));
    }
    if status == reqwest::StatusCode::UNAUTHORIZED || has_code("AUTHENTICATION_ERROR") {
        return Err(LinearError::new(
            LinearErrorCode::Auth,
            "Linear rejected the API key",
        ));
    }
    let upstream = |message: String| LinearError::new(LinearErrorCode::Upstream, message);
    if !errors.is_empty() {
        let messages: Vec<&str> = errors
            .iter()
            .filter_map(|e| e.get("message").and_then(Value::as_str))
            .collect();
        return Err(upstream(format!(
            "Linear GraphQL error (HTTP {status}): {}",
            messages.join("; ")
        )));
    }
    if !status.is_success() {
        return Err(upstream(format!("Linear returned HTTP {status}")));
    }
    body.map_err(|e| upstream(format!("Invalid Linear response: {e}")))
}

fn parse_workspace_response(
    status: reqwest::StatusCode,
    body: Result<Value, reqwest::Error>,
) -> Result<LinearWorkspace, LinearError> {
    let body = linear_response_body(status, body)?;
    let missing = |field: &str| {
        LinearError::new(
            LinearErrorCode::Upstream,
            format!("Invalid Linear response: missing {field}"),
        )
    };
    let url_key = body
        .pointer("/data/organization/urlKey")
        .and_then(Value::as_str)
        .ok_or_else(|| missing("organization.urlKey"))?;
    let teams = body
        .pointer("/data/teams/nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| missing("teams.nodes"))?;
    Ok(LinearWorkspace {
        url_key: url_key.to_string(),
        team_keys: teams
            .iter()
            .filter_map(|team| team.get("key").and_then(Value::as_str))
            .map(str::to_string)
            .collect(),
    })
}

fn parse_issue_page(
    scope: LinearIssueScope,
    status: reqwest::StatusCode,
    body: Result<Value, reqwest::Error>,
) -> Result<AssignedIssuesConnection, LinearError> {
    let body = linear_response_body(status, body)?;
    let upstream = |message: String| LinearError::new(LinearErrorCode::Upstream, message);
    let (pointer, field) = match scope {
        LinearIssueScope::Me => ("/data/viewer/assignedIssues", "viewer.assignedIssues"),
        LinearIssueScope::All => ("/data/issues", "issues"),
    };
    let connection = body
        .pointer(pointer)
        .ok_or_else(|| upstream(format!("Invalid Linear response: missing {field}")))?;
    AssignedIssuesConnection::deserialize(connection)
        .map_err(|e| upstream(format!("Invalid Linear response: {e}")))
}

fn linear_identifier_filter(identifiers: &[String]) -> Value {
    let mut teams: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for (team, number) in identifiers.iter().filter_map(|id| id.split_once('-')) {
        if let Ok(number) = number.parse() {
            teams.entry(team).or_default().push(number);
        }
    }
    let by_team: Vec<Value> = teams
        .into_iter()
        .map(|(team, numbers)| {
            json!({ "team": { "key": { "eq": team } }, "number": { "in": numbers } })
        })
        .collect();
    json!({ "or": by_team })
}

fn parse_issues_by_identifier_response(
    status: reqwest::StatusCode,
    body: Result<Value, reqwest::Error>,
) -> Result<Vec<LinearIssue>, LinearError> {
    let body = linear_response_body(status, body)?;
    let missing = |field: &str| {
        LinearError::new(
            LinearErrorCode::Upstream,
            format!("Invalid Linear response: missing {field}"),
        )
    };
    body.pointer("/data/issues/nodes")
        .and_then(Value::as_array)
        .ok_or_else(|| missing("issues.nodes"))?
        .iter()
        .map(|node| {
            for field in ["id", "identifier", "title", "url", "updatedAt", "state/name", "state/type"] {
                if node.pointer(&format!("/{field}")).and_then(Value::as_str).is_none() {
                    return Err(missing(&format!("issue {field}")));
                }
            }
            Ok(parse_linear_issue_node(node))
        })
        .collect()
}

fn parse_linear_issue_node(node: &Value) -> LinearIssue {
    let labels = node
        .pointer("/labels/nodes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.get("name").and_then(Value::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let comments = node
        .pointer("/comments/nodes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|c| LinearComment {
                    id: c.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    author: c
                        .pointer("/user/name")
                        .and_then(Value::as_str)
                        .unwrap_or("Unknown")
                        .into(),
                    body: c.get("body").and_then(Value::as_str).unwrap_or("").into(),
                    created_at: c
                        .get("createdAt")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                })
                .collect()
        })
        .unwrap_or_default();

    let mut relations = Vec::new();
    if let Some(arr) = node.pointer("/relations/nodes").and_then(Value::as_array) {
        for rel in arr {
            if let Some(target) = rel.get("relatedIssue").filter(|v| !v.is_null()) {
                relations.push(LinearIssueRelation {
                    id: rel.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    relation_type: rel.get("type").and_then(Value::as_str).unwrap_or("").into(),
                    issue_id: target.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    issue_identifier: target
                        .get("identifier")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_title: target
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_state_name: target
                        .pointer("/state/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_state_type: target
                        .pointer("/state/type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    inverse: false,
                });
            }
        }
    }
    if let Some(arr) = node
        .pointer("/inverseRelations/nodes")
        .and_then(Value::as_array)
    {
        for rel in arr {
            if let Some(target) = rel.get("issue").filter(|v| !v.is_null()) {
                relations.push(LinearIssueRelation {
                    id: rel.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    relation_type: rel.get("type").and_then(Value::as_str).unwrap_or("").into(),
                    issue_id: target.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    issue_identifier: target
                        .get("identifier")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_title: target
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_state_name: target
                        .pointer("/state/name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    issue_state_type: target
                        .pointer("/state/type")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .into(),
                    inverse: true,
                });
            }
        }
    }

    LinearIssue {
        id: node.get("id").and_then(Value::as_str).unwrap_or("").into(),
        identifier: node
            .get("identifier")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        title: node
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        description: node
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        status: node
            .pointer("/state/name")
            .and_then(Value::as_str)
            .unwrap_or("Unknown")
            .into(),
        priority: node
            .get("priorityLabel")
            .and_then(Value::as_str)
            .unwrap_or("None")
            .into(),
        assignee: node
            .pointer("/assignee/name")
            .and_then(Value::as_str)
            .unwrap_or("Unassigned")
            .into(),
        assignee_id: node
            .pointer("/assignee/id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        assignee_email: node
            .pointer("/assignee/email")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        labels,
        url: node.get("url").and_then(Value::as_str).unwrap_or("").into(),
        comments,
        updated_at: node
            .get("updatedAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        status_type: node
            .pointer("/state/type")
            .and_then(Value::as_str)
            .map(str::to_string),
        status_color: node
            .pointer("/state/color")
            .and_then(Value::as_str)
            .map(str::to_string),
        relations,
    }
}

const LINEAR_ISSUE_FIELDS: &str = r#"
    id
    identifier
    title
    description
    priorityLabel
    url
    updatedAt
    state { name }
    assignee { id name email }
    labels(first: 10) { nodes { name } }
    comments(first: 10) {
        nodes {
            id
            body
            createdAt
            user { name }
        }
    }
"#;

#[derive(Debug, PartialEq, Eq)]
enum LinearQueryShape<'a> {
    Empty,
    Identifier { team_key: &'a str, number: u64 },
    TeamPrefix { team_key: &'a str },
    Number(u64),
    WordOrTeam(&'a str),
    Text(&'a str),
}

fn is_linear_team_key_candidate(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 10
        && s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn classify_linear_query(q: &str) -> LinearQueryShape<'_> {
    let trimmed = q.trim();
    if trimmed.is_empty() {
        return LinearQueryShape::Empty;
    }
    if let Some((prefix, suffix)) = trimmed.split_once('-') {
        if !suffix.contains('-') && is_linear_team_key_candidate(prefix) {
            if suffix.is_empty() {
                return LinearQueryShape::TeamPrefix { team_key: prefix };
            }
            if suffix.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(number) = suffix.parse::<u64>() {
                    return LinearQueryShape::Identifier {
                        team_key: prefix,
                        number,
                    };
                }
            }
        }
    }
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        if let Ok(number) = trimmed.parse::<u64>() {
            return LinearQueryShape::Number(number);
        }
    }
    if is_linear_team_key_candidate(trimmed) {
        return LinearQueryShape::WordOrTeam(trimmed);
    }
    LinearQueryShape::Text(trimmed)
}

fn combine_linear_filters(a: Option<Value>, b: Option<Value>) -> Option<Value> {
    match (a, b) {
        (None, None) => None,
        (Some(f), None) | (None, Some(f)) => Some(f),
        (Some(fa), Some(fb)) => Some(json!({ "and": [fa, fb] })),
    }
}

fn number_prefix_clauses(num: u64) -> Vec<Value> {
    let mut clauses = vec![json!({ "number": { "eq": num } })];
    if num == 0 {
        return clauses;
    }
    // Match numeric prefixes up to 5-digit issue numbers (e.g. `64` -> 64, 640..649, 6400..6499, 64000..64999).
    let mut pow10: u64 = 10;
    while let (Some(lo), Some(hi)) = (num.checked_mul(pow10), num.checked_add(1).and_then(|n| n.checked_mul(pow10))) {
        if lo > 99_999 {
            break;
        }
        clauses.push(json!({ "number": { "gte": lo, "lt": hi } }));
        match pow10.checked_mul(10) {
            Some(next) => pow10 = next,
            None => break,
        }
    }
    clauses
}

fn build_linear_issues_graphql(query: Option<&str>, status: Option<&str>) -> (String, Value) {
    let q = query.unwrap_or("").trim();
    let st = status.unwrap_or("").trim();
    let status_filter = if st.is_empty() {
        None
    } else {
        Some(json!({ "state": { "name": { "containsIgnoreCase": st } } }))
    };

    match classify_linear_query(q) {
        LinearQueryShape::Empty => {
            if let Some(filter) = status_filter {
                let gql = format!(
                    r#"
                    query ListIssues($filter: IssueFilter) {{
                        viewer {{ id name email }}
                        issues(first: 50, orderBy: updatedAt, filter: $filter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, json!({ "filter": filter }))
            } else {
                let gql = format!(
                    r#"
                    query ListIssues {{
                        viewer {{ id name email }}
                        issues(first: 50, orderBy: updatedAt) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, json!({}))
            }
        }
        LinearQueryShape::TeamPrefix { team_key } => {
            let team_filter = json!({ "team": { "key": { "eqIgnoreCase": team_key } } });
            let filter = combine_linear_filters(Some(team_filter), status_filter).unwrap_or_else(|| json!({}));
            let gql = format!(
                r#"
                query ListIssues($filter: IssueFilter) {{
                    viewer {{ id name email }}
                    issues(first: 50, orderBy: updatedAt, filter: $filter) {{
                        nodes {{ {LINEAR_ISSUE_FIELDS} }}
                    }}
                }}
                "#
            );
            (gql, json!({ "filter": filter }))
        }
        LinearQueryShape::Identifier { team_key, number } => {
            let team_clause = json!({ "team": { "key": { "eqIgnoreCase": team_key } } });
            let exact_filter = combine_linear_filters(
                combine_linear_filters(Some(team_clause.clone()), Some(json!({ "number": { "eq": number } }))),
                status_filter.clone(),
            )
            .unwrap_or_else(|| json!({}));
            let prefix_clauses = number_prefix_clauses(number);
            let mut vars = serde_json::Map::new();
            vars.insert("term".into(), json!(q));
            vars.insert("exactFilter".into(), exact_filter);

            let (status_decl, status_arg) = if let Some(sf) = status_filter.clone() {
                vars.insert("statusFilter".into(), sf);
                (", $statusFilter: IssueFilter", ", filter: $statusFilter")
            } else {
                ("", "")
            };

            if prefix_clauses.len() > 1 {
                let prefix_filter = combine_linear_filters(
                    combine_linear_filters(Some(team_clause), Some(json!({ "or": prefix_clauses }))),
                    status_filter,
                )
                .unwrap_or_else(|| json!({}));
                vars.insert("filteredFilter".into(), prefix_filter);
                let gql = format!(
                    r#"
                    query SearchIssues($term: String!, $exactFilter: IssueFilter, $filteredFilter: IssueFilter{status_decl}) {{
                        viewer {{ id name email }}
                        exactIssues: issues(first: 5, filter: $exactFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        filteredIssues: issues(first: 50, orderBy: updatedAt, filter: $filteredFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        searchIssues(term: $term, first: 25{status_arg}) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, Value::Object(vars))
            } else {
                let gql = format!(
                    r#"
                    query SearchIssues($term: String!, $exactFilter: IssueFilter{status_decl}) {{
                        viewer {{ id name email }}
                        exactIssues: issues(first: 5, filter: $exactFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        searchIssues(term: $term, first: 25{status_arg}) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, Value::Object(vars))
            }
        }
        LinearQueryShape::Number(number) => {
            let exact_filter = combine_linear_filters(
                Some(json!({ "number": { "eq": number } })),
                status_filter.clone(),
            )
            .unwrap_or_else(|| json!({}));
            let prefix_clauses = number_prefix_clauses(number);
            let mut vars = serde_json::Map::new();
            vars.insert("term".into(), json!(q));
            vars.insert("exactFilter".into(), exact_filter);

            let (status_decl, status_arg) = if let Some(sf) = status_filter.clone() {
                vars.insert("statusFilter".into(), sf);
                (", $statusFilter: IssueFilter", ", filter: $statusFilter")
            } else {
                ("", "")
            };

            if prefix_clauses.len() > 1 {
                let prefix_filter = combine_linear_filters(
                    Some(json!({ "or": prefix_clauses })),
                    status_filter,
                )
                .unwrap_or_else(|| json!({}));
                vars.insert("filteredFilter".into(), prefix_filter);
                let gql = format!(
                    r#"
                    query SearchIssues($term: String!, $exactFilter: IssueFilter, $filteredFilter: IssueFilter{status_decl}) {{
                        viewer {{ id name email }}
                        exactIssues: issues(first: 10, orderBy: updatedAt, filter: $exactFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        filteredIssues: issues(first: 50, orderBy: updatedAt, filter: $filteredFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        searchIssues(term: $term, first: 25{status_arg}) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, Value::Object(vars))
            } else {
                let gql = format!(
                    r#"
                    query SearchIssues($term: String!, $exactFilter: IssueFilter{status_decl}) {{
                        viewer {{ id name email }}
                        exactIssues: issues(first: 10, orderBy: updatedAt, filter: $exactFilter) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                        searchIssues(term: $term, first: 25{status_arg}) {{
                            nodes {{ {LINEAR_ISSUE_FIELDS} }}
                        }}
                    }}
                    "#
                );
                (gql, Value::Object(vars))
            }
        }
        LinearQueryShape::WordOrTeam(word) => {
            let filtered_filter = combine_linear_filters(
                Some(json!({
                    "or": [
                        { "team": { "key": { "eqIgnoreCase": word } } },
                        { "title": { "containsIgnoreCase": word } }
                    ]
                })),
                status_filter.clone(),
            )
            .unwrap_or_else(|| json!({}));
            let mut vars = serde_json::Map::new();
            vars.insert("term".into(), json!(word));
            vars.insert("filteredFilter".into(), filtered_filter);
            let (status_decl, status_arg) = if let Some(sf) = status_filter {
                vars.insert("statusFilter".into(), sf);
                (", $statusFilter: IssueFilter", ", filter: $statusFilter")
            } else {
                ("", "")
            };
            let gql = format!(
                r#"
                query SearchIssues($term: String!, $filteredFilter: IssueFilter{status_decl}) {{
                    viewer {{ id name email }}
                    filteredIssues: issues(first: 25, orderBy: updatedAt, filter: $filteredFilter) {{
                        nodes {{ {LINEAR_ISSUE_FIELDS} }}
                    }}
                    searchIssues(term: $term, first: 50{status_arg}) {{
                        nodes {{ {LINEAR_ISSUE_FIELDS} }}
                    }}
                }}
                "#
            );
            (gql, Value::Object(vars))
        }
        LinearQueryShape::Text(text) => {
            let filtered_filter = combine_linear_filters(
                Some(json!({ "title": { "containsIgnoreCase": text } })),
                status_filter.clone(),
            )
            .unwrap_or_else(|| json!({}));
            let mut vars = serde_json::Map::new();
            vars.insert("term".into(), json!(text));
            vars.insert("filteredFilter".into(), filtered_filter);
            let (status_decl, status_arg) = if let Some(sf) = status_filter {
                vars.insert("statusFilter".into(), sf);
                (", $statusFilter: IssueFilter", ", filter: $statusFilter")
            } else {
                ("", "")
            };
            let gql = format!(
                r#"
                query SearchIssues($term: String!, $filteredFilter: IssueFilter{status_decl}) {{
                    viewer {{ id name email }}
                    filteredIssues: issues(first: 25, orderBy: updatedAt, filter: $filteredFilter) {{
                        nodes {{ {LINEAR_ISSUE_FIELDS} }}
                    }}
                    searchIssues(term: $term, first: 50{status_arg}) {{
                        nodes {{ {LINEAR_ISSUE_FIELDS} }}
                    }}
                }}
                "#
            );
            (gql, Value::Object(vars))
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[expect(clippy::unwrap_used, reason = "test stub server")]
pub mod test_stub {
    use super::*;
    use crate::slack::test_stub as slack_stub;
    use axum::{extract::State, routing::post, Json, Router};
    use std::sync::{Arc, RwLock};
    use tokio::net::TcpListener;

    #[derive(Default)]
    struct StubState {
        comments: Vec<Value>,
    }

    async fn linear_graphql(
        State(state): State<Arc<RwLock<StubState>>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let query = body.get("query").and_then(Value::as_str).unwrap_or("");
        let vars = body.get("variables").cloned().unwrap_or_else(|| json!({}));

        if query.contains("commentCreate") {
            let text = vars
                .pointer("/body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let comment = json!({
                "id": format!("c-{}", Uuid::new_v4()),
                "body": text,
                "createdAt": Utc::now().to_rfc3339(),
                "user": { "name": "Test User" }
            });
            state.write().unwrap().comments.push(comment.clone());
            return Json(json!({
                "data": { "commentCreate": { "success": true, "comment": comment } }
            }));
        }

        let mut comments = vec![json!({
            "id": "c-1",
            "body": "Initial comment",
            "createdAt": "2026-04-12T09:15:00Z",
            "user": { "name": "Alice" }
        })];
        comments.extend(state.read().unwrap().comments.clone());

        let issue = json!({
            "id": "lin-eng-101",
            "identifier": "ENG-101",
            "title": "Test Linear Issue",
            "description": "Issue description",
            "priorityLabel": "High",
            "url": "https://linear.app/test/issue/ENG-101",
            "updatedAt": "2026-04-12T10:00:00Z",
            "state": { "name": "In Progress" },
            "assignee": { "name": "Alice" },
            "labels": { "nodes": [{ "name": "backend" }] },
            "comments": { "nodes": comments }
        });
        if query.contains("issueUpdate") {
            let mut updated = issue.clone();
            if let Some(obj) = updated.as_object_mut() {
                if let Some(title) = vars.pointer("/input/title").and_then(Value::as_str) {
                    obj.insert("title".into(), json!(title));
                }
                if let Some(desc) = vars.pointer("/input/description").and_then(Value::as_str) {
                    obj.insert("description".into(), json!(desc));
                }
            }
            return Json(json!({
                "data": { "issueUpdate": { "success": true, "issue": updated } }
            }));
        }
        let abc_644 = json!({
            "id": "lin-abc-644",
            "identifier": "ABC-644",
            "title": "Let visitors submit contact requests and receive confirmation",
            "description": "Visitors must be able to submit a contact request from the site.",
            "priorityLabel": "No priority",
            "url": "https://linear.app/test/issue/ABC-644",
            "updatedAt": "2026-04-10T10:00:00Z",
            "state": { "name": "In Progress" },
            "assignee": { "name": "Leon" },
            "labels": { "nodes": [{ "name": "website" }] },
            "comments": { "nodes": [] }
        });
        let abc_642 = json!({
            "id": "lin-abc-642",
            "identifier": "ABC-642",
            "title": "Add FAQ accordion section",
            "description": "Show expandable answers on landing page.",
            "priorityLabel": "Medium",
            "url": "https://linear.app/test/issue/ABC-642",
            "updatedAt": "2026-04-11T10:00:00Z",
            "state": { "name": "Done" },
            "assignee": { "name": "Leon" },
            "labels": { "nodes": [{ "name": "website" }] },
            "comments": { "nodes": [] }
        });
        let all_issues = [issue.clone(), abc_642.clone(), abc_644.clone()];

        fn issue_matches_filter(node: &Value, filter: &Value) -> bool {
            let Some(obj) = filter.as_object() else {
                return true;
            };
            if let Some(and_list) = obj.get("and").and_then(Value::as_array) {
                if !and_list.iter().all(|sub| issue_matches_filter(node, sub)) {
                    return false;
                }
            }
            if let Some(or_list) = obj.get("or").and_then(Value::as_array) {
                if !or_list.iter().any(|sub| issue_matches_filter(node, sub)) {
                    return false;
                }
            }
            let ident = node.get("identifier").and_then(Value::as_str).unwrap_or("");
            let (team_key, num_val) = ident
                .split_once('-')
                .map(|(t, n)| (t, n.parse::<u64>().ok()))
                .unwrap_or(("", None));
            if let Some(want_team) = filter
                .pointer("/team/key/eqIgnoreCase")
                .and_then(Value::as_str)
            {
                if !team_key.eq_ignore_ascii_case(want_team) {
                    return false;
                }
            }
            if let Some(num_cmp) = obj.get("number").and_then(Value::as_object) {
                let Some(n) = num_val else { return false };
                if let Some(eq) = num_cmp.get("eq").and_then(Value::as_u64) {
                    if n != eq {
                        return false;
                    }
                }
                if let Some(gte) = num_cmp.get("gte").and_then(Value::as_u64) {
                    if n < gte {
                        return false;
                    }
                }
                if let Some(lt) = num_cmp.get("lt").and_then(Value::as_u64) {
                    if n >= lt {
                        return false;
                    }
                }
            }
            if let Some(want_title) = filter
                .pointer("/title/containsIgnoreCase")
                .and_then(Value::as_str)
            {
                let title = node.get("title").and_then(Value::as_str).unwrap_or("");
                if !title
                    .to_ascii_lowercase()
                    .contains(&want_title.to_ascii_lowercase())
                {
                    return false;
                }
            }
            if let Some(want_state) = filter
                .pointer("/state/name/containsIgnoreCase")
                .and_then(Value::as_str)
            {
                let state_name = node
                    .pointer("/state/name")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if !state_name
                    .to_ascii_lowercase()
                    .contains(&want_state.to_ascii_lowercase())
                {
                    return false;
                }
            }
            true
        }

        if query.contains("query GetIssue") {
            let id = vars.get("id").and_then(Value::as_str).unwrap_or("");
            if let Some(found) = all_issues.iter().find(|it| {
                it.get("identifier")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case(id))
                    || it
                        .get("id")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case(id))
            }) {
                return Json(json!({ "data": { "issue": found } }));
            }
            return Json(json!({ "data": { "issue": Value::Null } }));
        }

        if query.contains("query SearchIssues") {
            let mut data = serde_json::Map::new();
            if let Some(ef) = vars.get("exactFilter") {
                let matched: Vec<Value> = all_issues
                    .iter()
                    .filter(|it| issue_matches_filter(it, ef))
                    .cloned()
                    .collect();
                data.insert("exactIssues".into(), json!({ "nodes": matched }));
            }
            if let Some(ff) = vars.get("filteredFilter") {
                let matched: Vec<Value> = all_issues
                    .iter()
                    .filter(|it| issue_matches_filter(it, ff))
                    .cloned()
                    .collect();
                data.insert("filteredIssues".into(), json!({ "nodes": matched }));
            }
            let term = vars
                .get("term")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            let status_filter = vars.get("statusFilter");
            let search_matched: Vec<Value> = all_issues
                .iter()
                .filter(|it| {
                    if let Some(sf) = status_filter {
                        if !issue_matches_filter(it, sf) {
                            return false;
                        }
                    }
                    let ident = it
                        .get("identifier")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let title = it
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let desc = it
                        .get("description")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    ident.contains(&term) || title.contains(&term) || desc.contains(&term)
                })
                .cloned()
                .collect();
            data.insert("searchIssues".into(), json!({ "nodes": search_matched }));
            return Json(json!({ "data": Value::Object(data) }));
        }

        if let Some(filter) = vars.get("filter") {
            let matched: Vec<Value> = all_issues
                .iter()
                .filter(|it| issue_matches_filter(it, filter))
                .cloned()
                .collect();
            return Json(json!({ "data": { "issues": { "nodes": matched } } }));
        }

        // Default unfiltered page returns only the most recently updated issue (simulating top-50 window).
        Json(json!({ "data": { "issues": { "nodes": [issue] } } }))
    }

    /// Answers every GraphQL request with one fixed reply and records what was sent.
    pub async fn spawn_linear_reply_stub(
        status: u16,
        reply: impl Into<String>,
    ) -> (
        ExternalIntegrations,
        Arc<RwLock<Vec<Value>>>,
        tokio::task::JoinHandle<()>,
    ) {
        spawn_linear_sequence_stub(status, vec![reply.into()]).await
    }

    /// Like `spawn_linear_reply_stub`, with one reply per request; the last one repeats.
    pub async fn spawn_linear_sequence_stub(
        status: u16,
        replies: Vec<String>,
    ) -> (
        ExternalIntegrations,
        Arc<RwLock<Vec<Value>>>,
        tokio::task::JoinHandle<()>,
    ) {
        let status = axum::http::StatusCode::from_u16(status).unwrap();
        let requests = Arc::new(RwLock::new(Vec::new()));
        let seen = requests.clone();
        let app = Router::new().route(
            "/graphql",
            post(move |Json(body): Json<Value>| async move {
                let mut seen = seen.write().unwrap();
                let reply = replies[seen.len().min(replies.len() - 1)].clone();
                seen.push(body);
                (status, reply)
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let ext = ExternalIntegrations::with_base_urls(
            format!("http://{addr}/graphql"),
            format!("http://{addr}/slack"),
        );
        (ext, requests, handle)
    }

    pub async fn spawn_external_api_stub() -> (ExternalIntegrations, tokio::task::JoinHandle<()>) {
        let state = Arc::new(RwLock::new(StubState::default()));
        let app = Router::new()
            .route("/graphql", post(linear_graphql))
            .with_state(state)
            .nest("/slack", slack_stub::router(Default::default()));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let ext = ExternalIntegrations::with_base_urls(
            format!("http://{addr}/graphql"),
            format!("http://{addr}/slack"),
        );
        (ext, handle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_unconfigured_linear_and_slack_return_errors() {
        let ext = ExternalIntegrations::with_base_urls(
            "http://127.0.0.1:1/graphql",
            "http://127.0.0.1:1/slack",
        );
        let settings = AppSettings::default();
        if env_non_empty("LINEAR_API_KEY").is_none() {
            let err = ext.list_linear_issues(None, None, &settings).await.unwrap_err();
            assert!(err.contains("not configured"));
        }
        let err = ext.list_slack_channels(&settings).await.unwrap_err();
        assert!(err.contains("Slack is not configured"));
    }

    #[tokio::test]
    async fn test_linear_slack_and_context_prefetch() {
        let (ext, stub_handle) = test_stub::spawn_external_api_stub().await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            slack_bot_token: "xoxb-test-token".into(),
            ..Default::default()
        };

        let issues = ext.list_linear_issues(None, None, &settings).await.unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].identifier, "ENG-101");

        let eng101 = ext.get_linear_issue("ENG-101", &settings).await.unwrap();
        assert_eq!(eng101.identifier, "ENG-101");
        assert!(!eng101.comments.is_empty());

        let comment = ext
            .add_linear_comment("ENG-101", "Looks great!", &settings)
            .await
            .unwrap();
        assert_eq!(comment.body, "Looks great!");

        let channels = ext.list_slack_channels(&settings).await.unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].id, "C01-ENG");

        let (ch_id, msgs) = ext
            .get_slack_history("C01-ENG", None, 20, &settings)
            .await
            .unwrap();
        assert_eq!(ch_id, "C01-ENG");
        assert!(!msgs.is_empty());

        let block = ext
            .fetch_context_prompt_block(
                &[
                    AttachedContextItem {
                        id: "ctx-1".into(),
                        kind: "linear".into(),
                        ref_id: "ENG-101".into(),
                        title: "ENG-101".into(),
                        subtitle: String::new(),
                        url: None,
                        snippet: String::new(),
                        metadata: None,
                    },
                    AttachedContextItem {
                        id: "ctx-2".into(),
                        kind: "slack".into(),
                        ref_id: "C01-ENG:1713000100.000100".into(),
                        title: "#engineering".into(),
                        subtitle: String::new(),
                        url: None,
                        snippet: String::new(),
                        metadata: None,
                    },
                ],
                None,
                &settings,
            )
            .await;
        assert!(block.contains("<attached_context>"));
        assert!(block.contains("ENG-101"));
        assert!(block.contains("Looks great!"));
        assert!(block.contains("1713000100.000100"));
        assert!(block.contains("</attached_context>"));

        stub_handle.abort();
    }

    fn assert_nothing_saved(db: &Database) {
        let rows: i64 = db
            .with_conn(|conn| {
                conn.query_row("SELECT COUNT(*) FROM screenshots", [], |r| r.get(0))
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(rows, 0);
        assert_eq!(std::fs::read_dir(&db.attachments_dir).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn test_browser_capture_rejects_missing_source_path() {
        let ext = ExternalIntegrations::new();
        let db = Database::open_in_memory().unwrap();
        let events = roger_backend_models::events::CoreEventHub::new();
        let mut published = events.subscribe();
        let missing = std::env::temp_dir().join(format!("roger-missing-{}.png", Uuid::new_v4()));

        let err = ext
            .capture_browser_screenshot(
                &db,
                &events,
                BrowserCaptureReq {
                    url: "https://example.com".into(),
                    title: None,
                    source_path: Some(missing.to_string_lossy().to_string()),
                    chat_id: None,
                },
            )
            .await
            .unwrap_err();

        assert!(err.contains("source_path is not an existing file"), "{err}");
        assert_nothing_saved(&db);
        assert!(published.try_recv().is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_browser_capture_reports_playwright_failure_and_saves_nothing() {
        use std::os::unix::fs::PermissionsExt;

        let tmp_data = std::env::temp_dir().join(format!("roger-pw-fail-{}", Uuid::new_v4()));
        let bin = managed_playwright_binary(&tmp_data);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(
            managed_playwright_dir(&tmp_data).join(PLAYWRIGHT_READY_MARKER),
            "ready\n",
        )
        .unwrap();
        std::fs::write(
            &bin,
            "#!/bin/sh\nwhile [ $# -gt 1 ]; do shift; done\necho partial > \"$1\"\necho 'page did not load' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ext = ExternalIntegrations::with_data_dir(tmp_data.clone());
        let db = Database::open_in_memory().unwrap();
        let events = roger_backend_models::events::CoreEventHub::new();
        let mut published = events.subscribe();

        let err = ext
            .capture_browser_screenshot(
                &db,
                &events,
                BrowserCaptureReq {
                    url: "https://example.com".into(),
                    title: None,
                    source_path: None,
                    chat_id: None,
                },
            )
            .await
            .unwrap_err();

        assert!(err.contains("page did not load"), "{err}");
        assert_nothing_saved(&db);
        assert!(published.try_recv().is_err());
        let _ = std::fs::remove_dir_all(&tmp_data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_screenshot_restores_a_managed_browser_deleted_after_install() {
        use std::os::unix::fs::PermissionsExt;

        let tmp_data = std::env::temp_dir().join(format!("roger-pw-gone-{}", Uuid::new_v4()));
        let bin = managed_playwright_binary(&tmp_data);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(
            managed_playwright_dir(&tmp_data).join(PLAYWRIGHT_READY_MARKER),
            "ready\n",
        )
        .unwrap();
        std::fs::write(
            &bin,
            r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = install ]; then
  [ -f "$here/offline" ] && { echo 'download failed' >&2; exit 1; }
  touch "$here/chromium"
  exit 0
fi
if [ ! -f "$here/chromium" ]; then
  echo "Error: command.parse: Executable doesn't exist at /cache/chrome-headless-shell" >&2
  echo '╔═════════════════════════════╗' >&2
  echo '║ npx playwright install      ║' >&2
  echo '╚═════════════════════════════╝' >&2
  exit 1
fi
while [ $# -gt 1 ]; do shift; done
echo picture > "$1"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ext = ExternalIntegrations::with_data_dir(tmp_data.clone());
        let dest = tmp_data.join("shot.png");
        let offline = bin.with_file_name("offline");

        std::fs::write(&offline, "").unwrap();
        let err = ext
            .playwright_screenshot("https://example.com", &dest, &[])
            .await
            .unwrap_err();
        assert!(err.contains("download failed"), "{err}");

        std::fs::remove_file(&offline).unwrap();
        ext.playwright_screenshot("https://example.com", &dest, &[])
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "picture\n");
        let _ = std::fs::remove_dir_all(&tmp_data);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_screenshot_restore_handles_stack_trace_deduplicates_and_survives_cancel() {
        use std::os::unix::fs::PermissionsExt;

        let tmp_data = std::env::temp_dir().join(format!("roger-pw-race-{}", Uuid::new_v4()));
        let bin = managed_playwright_binary(&tmp_data);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(
            managed_playwright_dir(&tmp_data).join(PLAYWRIGHT_READY_MARKER),
            "ready\n",
        )
        .unwrap();
        let installs_log = bin.with_file_name("installs.log");
        std::fs::write(
            &bin,
            r#"#!/bin/sh
here=$(dirname "$0")
if [ "$1" = install ]; then
  echo install >> "$here/installs.log"
  sleep 0.25
  touch "$here/chromium"
  exit 0
fi
if [ ! -f "$here/chromium" ]; then
  echo "Error: browserType.launch: Executable doesn't exist at /cache/chrome-headless-shell" >&2
  echo '╔═════════════════════════════╗' >&2
  echo '║ npx playwright install      ║' >&2
  echo '╚═════════════════════════════╝' >&2
  echo '    at /playwright/lib/cli/program.js:244:7' >&2
  echo 'Node.js v22.12.0' >&2
  exit 1
fi
while [ $# -gt 1 ]; do shift; done
echo picture > "$1"
"#,
        )
        .unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let ext = ExternalIntegrations::with_data_dir(tmp_data.clone());
        let dest_cancel = tmp_data.join("cancel.png");
        let cancelled = tokio::time::timeout(
            Duration::from_millis(80),
            ext.playwright_screenshot("https://example.com", &dest_cancel, &[]),
        )
        .await;
        assert!(cancelled.is_err());

        let dest_a = tmp_data.join("a.png");
        let dest_b = tmp_data.join("b.png");
        let (res_a, res_b) = tokio::join!(
            ext.playwright_screenshot("https://example.com", &dest_a, &[]),
            ext.playwright_screenshot("https://example.com", &dest_b, &[]),
        );
        res_a.unwrap();
        res_b.unwrap();
        assert_eq!(std::fs::read_to_string(&dest_a).unwrap(), "picture\n");
        assert_eq!(std::fs::read_to_string(&dest_b).unwrap(), "picture\n");

        let installs = std::fs::read_to_string(&installs_log).unwrap();
        assert_eq!(installs.lines().count(), 1, "{installs}");
        let _ = std::fs::remove_dir_all(&tmp_data);
    }

    #[tokio::test]
    async fn test_browser_capture_writes_png_and_persists() {
        let ext = ExternalIntegrations::new();
        let db = Database::open_in_memory().unwrap();
        let events = roger_backend_models::events::CoreEventHub::new();
        let source = std::env::temp_dir().join(format!("roger-source-{}.png", Uuid::new_v4()));
        std::fs::write(&source, b"\x89PNG\r\n\x1a\n").unwrap();

        let shot = ext
            .capture_browser_screenshot(
                &db,
                &events,
                BrowserCaptureReq {
                    url: "https://example.com".into(),
                    title: Some("Example Page".into()),
                    source_path: Some(source.to_string_lossy().to_string()),
                    chat_id: Some("chat-99".into()),
                },
            )
            .await
            .unwrap();
        assert_eq!(shot.page_url, "https://example.com");
        assert!(Path::new(&shot.path).is_file());
        let bytes = std::fs::read(&shot.path).unwrap();
        assert_eq!(&bytes[..4], &[0x89, 0x50, 0x4E, 0x47]);

        let saved_for: String = db
            .with_conn(|conn| {
                conn.query_row("SELECT chat_id FROM screenshots WHERE id = ?1", [&shot.id], |r| r.get(0))
                    .map_err(|e| e.to_string())
            })
            .unwrap();
        assert_eq!(saved_for, "chat-99");
        let _ = std::fs::remove_file(&source);
    }

    #[tokio::test]
    async fn test_doc_comments_prompt_block_formatting() {
        let ext = ExternalIntegrations::new();
        let settings = AppSettings::default();

        // Structured metadata path
        let block = ext
            .fetch_context_prompt_block(
                &[AttachedContextItem {
                    id: "ctx-doc-1".into(),
                    kind: "doc_comments".into(),
                    ref_id: "docs/spec-audit.md".into(),
                    title: "spec-audit.md (2 comments)".into(),
                    subtitle: "docs/spec-audit.md".into(),
                    url: None,
                    snippet: "fallback snippet".into(),
                    metadata: Some(json!({
                        "file_path": "/Users/alice/repo/docs/spec-audit.md",
                        "display_path": "docs/spec-audit.md",
                        "comments": [
                            {
                                "quote": "We poll every 100ms.",
                                "heading": "Sync Strategy",
                                "line_start": 12,
                                "line_end": 16,
                                "body": "Switch to event-driven push instead of tight polling.\n### Keep section formatting intact\nAlso note backpressure."
                            },
                            {
                                "quote": "",
                                "heading": null,
                                "line_start": 40,
                                "line_end": 40,
                                "body": "Add a rollback plan section."
                            }
                        ]
                    })),
                }],
                None,
                &settings,
            )
            .await;

        assert!(block.contains("<attached_context>"));
        assert!(block.contains("</attached_context>"));
        assert!(block.contains("Inline Review Comments on `docs/spec-audit.md`"));
        assert!(block.contains("File path: `/Users/alice/repo/docs/spec-audit.md`"));
        assert!(block.contains("Section: Sync Strategy | Lines 12-16"));
        assert!(block.contains("> We poll every 100ms."));
        assert!(block.contains("   Feedback: Switch to event-driven push instead of tight polling."));
        assert!(block.contains("\n   ### Keep section formatting intact\n   Also note backpressure."));
        assert!(
            !block.contains("\n### Keep section formatting intact"),
            "multi-line comment body must not start at column 0"
        );
        assert!(block.contains("2. [Line 40]"));
        assert!(block.contains("   Feedback: Add a rollback plan section."));
        assert!(block.contains(
            "Note: These are inline review comments on `docs/spec-audit.md` in the workspace. Address each comment when refining the document."
        ));

        // Fallback when metadata is missing
        let fallback = ext
            .fetch_context_prompt_block(
                &[AttachedContextItem {
                    id: "ctx-doc-2".into(),
                    kind: "doc_comments".into(),
                    ref_id: "SPEC.md".into(),
                    title: "SPEC.md (1 comment)".into(),
                    subtitle: "SPEC.md".into(),
                    url: None,
                    snippet: "Line 5: Clarify auth flow.".into(),
                    metadata: None,
                }],
                None,
                &settings,
            )
            .await;
        assert!(fallback.contains("Inline Review Comments on `SPEC.md`"));
        assert!(fallback.contains("on `SPEC.md` in the workspace"));
        assert!(fallback.contains("Line 5: Clarify auth flow."));
    }

    #[tokio::test]
    async fn test_managed_playwright_detection_requires_chromium_marker() {
        let tmp_data = std::env::temp_dir().join(format!("roger-pw-test-{}", Uuid::new_v4()));
        let bin_path = managed_playwright_binary(&tmp_data);
        std::fs::create_dir_all(bin_path.parent().unwrap()).unwrap();
        std::fs::write(&bin_path, "#!/bin/sh\necho playwright\n").unwrap();

        let mut ext = ExternalIntegrations::with_data_dir(tmp_data.clone());
        // `status` must not send a token from this machine to Slack.
        ext.slack_env = |_| None;
        let settings = AppSettings::default();

        // Without .chromium-ready marker, managed install is not considered ready
        assert_ne!(
            ext.find_playwright_binary().as_deref(),
            Some(bin_path.as_path()),
            "partial install without marker should not be selected"
        );

        // With .chromium-ready marker, managed install is preferred and reported ready
        std::fs::write(
            managed_playwright_dir(&tmp_data).join(PLAYWRIGHT_READY_MARKER),
            "ready\n",
        )
        .unwrap();
        assert_eq!(
            ext.find_playwright_binary().as_deref(),
            Some(bin_path.as_path())
        );
        let status = ext.status(&settings).await;
        assert!(status.browser.playwright_available);
        assert!(!status.browser.installing);
        assert_eq!(
            status.browser.binary_path.as_deref(),
            Some(bin_path.to_string_lossy().as_ref())
        );

        let _ = std::fs::remove_dir_all(&tmp_data);
    }

    #[test]
    fn test_classify_linear_query_and_prefix_ranges() {
        assert_eq!(classify_linear_query("  "), LinearQueryShape::Empty);
        assert_eq!(
            classify_linear_query("abc-644"),
            LinearQueryShape::Identifier {
                team_key: "abc",
                number: 644
            }
        );
        assert_eq!(
            classify_linear_query("ABC-"),
            LinearQueryShape::TeamPrefix { team_key: "ABC" }
        );
        assert_eq!(classify_linear_query("644"), LinearQueryShape::Number(644));
        assert_eq!(
            classify_linear_query("abc"),
            LinearQueryShape::WordOrTeam("abc")
        );
        assert_eq!(
            classify_linear_query("contact requests"),
            LinearQueryShape::Text("contact requests")
        );

        let clauses_64 = number_prefix_clauses(64);
        assert_eq!(clauses_64.len(), 4);
        assert_eq!(clauses_64[0], json!({ "number": { "eq": 64 } }));
        assert_eq!(clauses_64[1], json!({ "number": { "gte": 640, "lt": 650 } }));
        assert_eq!(clauses_64[2], json!({ "number": { "gte": 6400, "lt": 6500 } }));
        assert_eq!(
            clauses_64[3],
            json!({ "number": { "gte": 64000, "lt": 65000 } })
        );
    }

    #[tokio::test]
    async fn test_linear_filtered_and_narrowed_queries() {
        let (ext, stub_handle) = test_stub::spawn_external_api_stub().await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        // Unfiltered default window only includes ENG-101, not older ABC-644 / ABC-642.
        let recent = ext.list_linear_issues(None, None, &settings).await.unwrap();
        assert_eq!(recent.len(), 1);
        assert_eq!(recent[0].identifier, "ENG-101");

        // Team prefix `abc-` narrows server-side to ABC issues outside the default window.
        let abc_team = ext
            .list_linear_issues(Some("abc-"), None, &settings)
            .await
            .unwrap();
        let abc_ids: Vec<&str> = abc_team.iter().map(|i| i.identifier.as_str()).collect();
        assert!(abc_ids.contains(&"ABC-644"));
        assert!(abc_ids.contains(&"ABC-642"));
        assert!(!abc_ids.contains(&"ENG-101"));

        // Partial identifier prefix `abc-64` matches ABC-642 and ABC-644 via numeric range filter.
        let abc_64 = ext
            .list_linear_issues(Some("abc-64"), None, &settings)
            .await
            .unwrap();
        let abc_64_ids: Vec<&str> = abc_64.iter().map(|i| i.identifier.as_str()).collect();
        assert!(abc_64_ids.contains(&"ABC-644"));
        assert!(abc_64_ids.contains(&"ABC-642"));

        // Exact identifier `abc-644` narrows directly to ABC-644.
        let abc_644 = ext
            .list_linear_issues(Some("abc-644"), None, &settings)
            .await
            .unwrap();
        assert_eq!(abc_644.len(), 1);
        assert_eq!(abc_644[0].identifier, "ABC-644");

        // Pure number `644` also finds ABC-644.
        let by_num = ext
            .list_linear_issues(Some("644"), None, &settings)
            .await
            .unwrap();
        assert_eq!(by_num.len(), 1);
        assert_eq!(by_num[0].identifier, "ABC-644");

        // Keyword search finds ABC-644 by title/description outside the default window.
        let by_word = ext
            .list_linear_issues(Some("contact"), None, &settings)
            .await
            .unwrap();
        assert_eq!(by_word.len(), 1);
        assert_eq!(by_word[0].identifier, "ABC-644");

        // Combining query + status filter narrows cleanly.
        let abc_done = ext
            .list_linear_issues(Some("abc-64"), Some("Done"), &settings)
            .await
            .unwrap();
        assert_eq!(abc_done.len(), 1);
        assert_eq!(abc_done[0].identifier, "ABC-642");

        stub_handle.abort();
    }

    fn assigned_issue_node(identifier: &str, state_type: &str, priority: Value) -> Value {
        json!({
            "id": format!("lin-{identifier}"),
            "identifier": identifier,
            "title": format!("Title {identifier}"),
            "url": format!("https://linear.app/test/issue/{identifier}"),
            "updatedAt": "2026-04-12T10:00:00.000Z",
            "priority": priority,
            "priorityLabel": "No priority",
            "state": { "name": "Some State", "type": state_type, "position": 1.5, "color": "#f2c94c" },
            "team": { "key": "ENG" },
            "project": null
        })
    }

    fn assigned_issues_reply(nodes: Vec<Value>, has_next_page: bool) -> String {
        json!({
            "data": { "viewer": { "assignedIssues": {
                "pageInfo": { "hasNextPage": has_next_page, "endCursor": "cursor-1" },
                "nodes": nodes
            } } }
        })
        .to_string()
    }

    fn all_issues_reply(nodes: Vec<Value>, end_cursor: Option<&str>) -> String {
        json!({
            "data": { "issues": {
                "pageInfo": { "hasNextPage": end_cursor.is_some(), "endCursor": end_cursor },
                "nodes": nodes
            } }
        })
        .to_string()
    }

    #[tokio::test]
    async fn test_all_linear_issues_follows_cursors_and_maps_assignees() {
        let mut theirs = assigned_issue_node("ENG-1", "started", json!(1));
        theirs["assignee"] = json!({ "id": "user-2", "name": "Sam Example" });
        let moved = assigned_issue_node("ENG-2", "backlog", json!(2));
        let mut unassigned = assigned_issue_node("OPS-1", "unstarted", json!(0));
        unassigned["assignee"] = Value::Null;
        let (ext, requests, handle) = test_stub::spawn_linear_sequence_stub(
            200,
            vec![
                all_issues_reply(vec![theirs, moved.clone()], Some("cursor-1")),
                all_issues_reply(vec![moved, unassigned], None),
            ],
        )
        .await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let all = ext
            .list_open_linear_issues(LinearIssueScope::All, &settings)
            .await
            .unwrap();

        assert!(!all.truncated);
        let listed: Vec<(&str, Option<&str>)> = all
            .issues
            .iter()
            .map(|i| {
                (
                    i.identifier.as_str(),
                    i.assignee.as_ref().map(|a| a.name.as_str()),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("ENG-1", Some("Sam Example")),
                ("ENG-2", None),
                ("OPS-1", None)
            ]
        );
        let sent = requests.read().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0]["variables"]["after"], Value::Null);
        assert_eq!(sent[1]["variables"]["after"], "cursor-1");
        let query = sent[0]["query"].as_str().unwrap();
        assert!(!query.contains("viewer"));
        assert!(query.contains(r#"nin: ["completed","canceled","duplicate"]"#));
        handle.abort();
    }

    fn linear_selection_cost<'a>(
        tokens: &mut std::iter::Peekable<impl Iterator<Item = &'a str>>,
    ) -> f64 {
        let mut cost = 0.0;
        while let Some(token) = tokens.next() {
            if token == "}" {
                break;
            }
            let mut page_size = None;
            if tokens.next_if_eq(&"(").is_some() {
                while let Some(arg) = tokens.next().filter(|arg| *arg != ")") {
                    if arg == "first" {
                        page_size = tokens.nth(1).and_then(|n| n.parse::<f64>().ok());
                    }
                }
            }
            cost += if tokens.next_if_eq(&"{").is_none() {
                0.1
            } else {
                let inner = linear_selection_cost(tokens);
                page_size.map_or(1.0 + inner, |size| size * inner)
            };
        }
        cost
    }

    fn linear_query_complexity(query: &str) -> f64 {
        let selection = query.split_once('{').unwrap().1;
        let spaced = ["(", ")", "{", "}", ":", ","]
            .iter()
            .fold(selection.to_string(), |q, c| q.replace(c, &format!(" {c} ")));
        linear_selection_cost(&mut spaced.split_whitespace().peekable()).ceil()
    }

    #[test]
    fn test_linear_pane_queries_stay_within_the_complexity_limit() {
        let documented_example =
            "query { user { createdIssues(first: 50) { nodes { id title createdAt } } } }";
        assert_eq!(linear_query_complexity(documented_example), 66.0);
        for query in [LINEAR_ASSIGNED_ISSUES_QUERY, LINEAR_ALL_ISSUES_QUERY] {
            let complexity = linear_query_complexity(query);
            assert!(complexity <= 10_000.0, "complexity {complexity}");
        }
    }

    #[tokio::test]
    async fn test_linear_issue_pages_stop_at_the_cap() {
        let reply = all_issues_reply(
            vec![assigned_issue_node("ENG-1", "started", json!(1))],
            Some("more"),
        );
        let (ext, requests, handle) = test_stub::spawn_linear_reply_stub(200, reply).await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let all = ext
            .list_open_linear_issues(LinearIssueScope::All, &settings)
            .await
            .unwrap();

        assert!(all.truncated);
        assert_eq!(requests.read().unwrap().len(), LINEAR_PANE_MAX_PAGES);
        handle.abort();
    }

    #[tokio::test]
    async fn test_linear_workspace_maps_url_key_and_team_keys() {
        let reply = json!({ "data": {
            "organization": { "urlKey": "acme" },
            "teams": { "nodes": [{ "key": "ENG" }, { "key": "ABC" }] }
        } })
        .to_string();
        let (ext, _requests, handle) = test_stub::spawn_linear_reply_stub(200, reply).await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let workspace = ext.get_linear_workspace(&settings).await.unwrap();

        assert_eq!(workspace.url_key, "acme");
        assert_eq!(workspace.team_keys, ["ENG", "ABC"]);
        handle.abort();
    }

    #[tokio::test]
    async fn test_assigned_linear_issues_maps_fields_and_filters_closed_states() {
        let mut in_initiative = assigned_issue_node("ENG-1", "started", json!(0));
        in_initiative["project"] = json!({
            "id": "proj-1",
            "name": "Project One",
            "initiatives": { "nodes": [{ "id": "init-1", "name": "Initiative One" }] }
        });
        let mut without_initiative = assigned_issue_node("ENG-2", "backlog", json!(2.0));
        without_initiative["project"] = json!({
            "id": "proj-2",
            "name": "Project Two",
            "initiatives": { "nodes": [] }
        });
        let reply = assigned_issues_reply(
            vec![
                in_initiative,
                without_initiative,
                assigned_issue_node("ENG-3", "triage", json!(4)),
            ],
            true,
        );
        let (ext, requests, handle) = test_stub::spawn_linear_reply_stub(200, reply).await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let assigned = ext
            .list_open_linear_issues(LinearIssueScope::Me, &settings)
            .await
            .unwrap();

        assert!(assigned.truncated);
        assert_eq!(
            serde_json::to_value(&assigned.issues[0]).unwrap(),
            json!({
                "id": "lin-ENG-1",
                "identifier": "ENG-1",
                "title": "Title ENG-1",
                "url": "https://linear.app/test/issue/ENG-1",
                "updated_at": "2026-04-12T10:00:00.000Z",
                "priority": 0,
                "priority_label": "No priority",
                "state": { "name": "Some State", "type": "started", "position": 1.5, "color": "#f2c94c" },
                "team_key": "ENG",
                "assignee": null,
                "project": {
                    "id": "proj-1",
                    "name": "Project One",
                    "initiatives": [{ "id": "init-1", "name": "Initiative One" }]
                },
                "labels": [],
                "relations": [],
                "parent": null,
                "children": []
            })
        );
        let projects: Vec<Value> = assigned.issues[1..]
            .iter()
            .map(|i| serde_json::to_value(&i.project).unwrap())
            .collect();
        assert_eq!(
            projects,
            [
                json!({ "id": "proj-2", "name": "Project Two", "initiatives": [] }),
                Value::Null
            ]
        );
        let mapped: Vec<(&str, &str, u8)> = assigned
            .issues
            .iter()
            .map(|i| {
                (
                    i.identifier.as_str(),
                    i.state.state_type.as_str(),
                    i.priority,
                )
            })
            .collect();
        assert_eq!(
            mapped,
            [
                ("ENG-1", "started", 0),
                ("ENG-2", "backlog", 2),
                ("ENG-3", "triage", 4)
            ]
        );
        let sent = requests.read().unwrap()[0]["query"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(sent.contains(r#"nin: ["completed","canceled","duplicate"]"#));
        handle.abort();

        let (ext, _, handle) =
            test_stub::spawn_linear_reply_stub(200, assigned_issues_reply(Vec::new(), false)).await;
        let assigned = ext
            .list_open_linear_issues(LinearIssueScope::Me, &settings)
            .await
            .unwrap();
        assert!(assigned.issues.is_empty());
        assert!(!assigned.truncated);
        handle.abort();
    }

    #[tokio::test]
    async fn test_assigned_linear_issues_error_codes() {
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };
        if env_non_empty("LINEAR_API_KEY").is_none() {
            let err = ExternalIntegrations::new()
                .list_open_linear_issues(LinearIssueScope::Me, &AppSettings::default())
                .await
                .unwrap_err();
            assert_eq!(err.code, LinearErrorCode::NotConfigured);
            assert!(err.message.contains("not configured"));
        }

        let graphql_error = |code: &str| {
            json!({ "errors": [{ "message": "Query failed", "extensions": { "code": code } }] })
                .to_string()
        };
        let cases = [
            (
                401,
                graphql_error("AUTHENTICATION_ERROR"),
                LinearErrorCode::Auth,
                "rejected the API key",
            ),
            (
                400,
                graphql_error("RATELIMITED"),
                LinearErrorCode::RateLimited,
                "rate limit",
            ),
            (
                429,
                "Too Many Requests".to_string(),
                LinearErrorCode::RateLimited,
                "rate limit",
            ),
            (
                400,
                graphql_error("INPUT_ERROR"),
                LinearErrorCode::Upstream,
                "Query failed",
            ),
            (
                200,
                graphql_error("INTERNAL_SERVER_ERROR"),
                LinearErrorCode::Upstream,
                "Query failed",
            ),
            (
                503,
                "<html>down</html>".to_string(),
                LinearErrorCode::Upstream,
                "503",
            ),
            (
                200,
                "not json".to_string(),
                LinearErrorCode::Upstream,
                "Invalid Linear response",
            ),
            (
                200,
                json!({ "data": { "viewer": null } }).to_string(),
                LinearErrorCode::Upstream,
                "assignedIssues",
            ),
            (
                200,
                json!({ "data": { "viewer": {} } }).to_string(),
                LinearErrorCode::Upstream,
                "assignedIssues",
            ),
            (
                200,
                assigned_issues_reply(vec![json!({ "id": "partial" })], false),
                LinearErrorCode::Upstream,
                "missing field",
            ),
        ];
        for (status, reply, code, message) in cases {
            let (ext, _, handle) = test_stub::spawn_linear_reply_stub(status, reply.clone()).await;
            let err = ext
                .list_open_linear_issues(LinearIssueScope::Me, &settings)
                .await
                .unwrap_err();
            assert_eq!(err.code, code, "HTTP {status} {reply}");
            assert!(
                err.message.contains(message),
                "HTTP {status}: {}",
                err.message
            );
            assert!(!err.message.contains("lin_test_key"));
            handle.abort();
        }

        let unreachable = ExternalIntegrations::with_base_urls("http://127.0.0.1:1/graphql", "");
        let err = unreachable
            .list_open_linear_issues(LinearIssueScope::Me, &settings)
            .await
            .unwrap_err();
        assert_eq!(err.code, LinearErrorCode::Upstream);
        assert!(err.message.contains("Linear request failed"));
    }

    #[tokio::test]
    async fn test_assigned_linear_issues_parses_relations_hierarchy_and_labels() {
        let mut node = assigned_issue_node("ENG-10", "started", json!(2));
        node["labels"] = json!({ "nodes": [{ "name": "backend" }, { "name": "urgent" }] });
        node["relations"] = json!({
            "nodes": [
                {
                    "id": "rel-1",
                    "type": "blocks",
                    "relatedIssue": {
                        "id": "lin-ENG-11",
                        "identifier": "ENG-11",
                        "title": "Downstream",
                        "state": { "name": "Todo", "type": "unstarted" }
                    }
                },
                {
                    "id": "rel-null",
                    "type": "related",
                    "relatedIssue": null
                }
            ]
        });
        node["inverseRelations"] = json!({
            "nodes": [
                {
                    "id": "rel-2",
                    "type": "blocks",
                    "issue": {
                        "id": "lin-ENG-9",
                        "identifier": "ENG-9",
                        "title": "Upstream",
                        "state": { "name": "In Progress", "type": "started" }
                    }
                }
            ]
        });
        node["parent"] = json!({
            "id": "lin-ENG-1",
            "identifier": "ENG-1",
            "title": "Parent epic",
            "state": { "name": "Backlog", "type": "backlog" }
        });
        node["children"] = json!({
            "nodes": [
                {
                    "id": "lin-ENG-12",
                    "identifier": "ENG-12",
                    "title": "Child task",
                    "state": { "name": "Todo", "type": "unstarted" }
                }
            ]
        });
        let (ext, _, handle) =
            test_stub::spawn_linear_reply_stub(200, all_issues_reply(vec![node], None)).await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let result = ext
            .list_open_linear_issues(LinearIssueScope::All, &settings)
            .await
            .unwrap();
        assert_eq!(result.issues.len(), 1);
        let issue = &result.issues[0];
        assert_eq!(issue.labels, vec!["backend", "urgent"]);
        assert_eq!(issue.relations.len(), 2);
        assert!(!issue.relations[0].inverse);
        assert_eq!(issue.relations[0].relation_type, "blocks");
        assert_eq!(issue.relations[0].issue_identifier, "ENG-11");
        assert!(issue.relations[1].inverse);
        assert_eq!(issue.relations[1].issue_identifier, "ENG-9");
        assert_eq!(
            issue.parent.as_ref().map(|p| p.identifier.as_str()),
            Some("ENG-1")
        );
        assert_eq!(issue.children.len(), 1);
        assert_eq!(issue.children[0].identifier, "ENG-12");
        handle.abort();
    }

    #[tokio::test]
    async fn test_list_open_linear_issues_cached_ttl_force_and_ratelimit_fallback() {
        let reply = all_issues_reply(vec![assigned_issue_node("ENG-1", "started", json!(1))], None);
        let (ext, requests, handle) = test_stub::spawn_linear_reply_stub(200, reply).await;

        let (first, fetched_at_1) = ext
            .list_open_linear_issues_cached("lin_key_1", LinearIssueScope::All, false)
            .await
            .unwrap();
        assert_eq!(first.issues.len(), 1);
        assert_eq!(requests.read().unwrap().len(), 1);

        let (second, fetched_at_2) = ext
            .list_open_linear_issues_cached("lin_key_1", LinearIssueScope::All, false)
            .await
            .unwrap();
        assert_eq!(second.issues.len(), 1);
        assert_eq!(fetched_at_1, fetched_at_2);
        assert_eq!(requests.read().unwrap().len(), 1);

        ext.list_open_linear_issues_cached("lin_key_1", LinearIssueScope::All, true)
            .await
            .unwrap();
        assert_eq!(requests.read().unwrap().len(), 2);

        ext.invalidate_linear_cache();
        ext.list_open_linear_issues_cached("lin_key_1", LinearIssueScope::All, false)
            .await
            .unwrap();
        assert_eq!(requests.read().unwrap().len(), 3);
        handle.abort();

        let (ext_rl, _, handle_rl) = test_stub::spawn_linear_sequence_stub(
            200,
            vec![
                all_issues_reply(vec![assigned_issue_node("ENG-5", "started", json!(1))], None),
                json!({ "errors": [{ "message": "Limited", "extensions": { "code": "RATELIMITED" } }] })
                    .to_string(),
            ],
        )
        .await;
        let (initial, _) = ext_rl
            .list_open_linear_issues_cached("lin_key_rl", LinearIssueScope::All, false)
            .await
            .unwrap();
        assert_eq!(initial.issues[0].identifier, "ENG-5");
        let cache_key = linear_cache_key("lin_key_rl", LinearIssueScope::All);
        {
            let mut cache = ext_rl.linear_assigned_cache.lock().unwrap();
            if let Some(entry) = cache.get_mut(&cache_key) {
                entry.inserted_at = Instant::now() - Duration::from_secs(120);
            }
        }
        let (stale, _) = ext_rl
            .list_open_linear_issues_cached("lin_key_rl", LinearIssueScope::All, false)
            .await
            .unwrap();
        assert_eq!(stale.issues[0].identifier, "ENG-5");
        let forced_err = ext_rl
            .list_open_linear_issues_cached("lin_key_rl", LinearIssueScope::All, true)
            .await
            .unwrap_err();
        assert_eq!(forced_err.code, LinearErrorCode::RateLimited);
        handle_rl.abort();
    }

    #[test]
    fn test_pick_linear_state_id_prefers_exact_name_then_lowest_position_type() {
        let states = vec![
            json!({ "id": "st-review", "name": "In Review", "type": "started", "position": 3.0 }),
            json!({ "id": "st-prog", "name": "In Progress", "type": "started", "position": 2.0 }),
            json!({ "id": "st-todo", "name": "Todo", "type": "unstarted", "position": 1.0 }),
            json!({ "id": "st-done", "name": "Done", "type": "completed", "position": 4.0 }),
        ];
        assert_eq!(
            pick_linear_state_id(&states, "in review").as_deref(),
            Some("st-review")
        );
        assert_eq!(
            pick_linear_state_id(&states, "started").as_deref(),
            Some("st-prog")
        );
        assert_eq!(
            pick_linear_state_id(&states, "completed").as_deref(),
            Some("st-done")
        );
        assert_eq!(pick_linear_state_id(&states, "canceled"), None);
    }

    #[tokio::test]
    async fn test_update_linear_issue_resolves_and_sends_state_id() {
        let get_issue_reply = json!({
            "data": {
                "issue": {
                    "id": "issue-42",
                    "identifier": "ENG-42",
                    "title": "Test",
                    "description": "",
                    "priorityLabel": "High",
                    "url": "https://linear.app/test/issue/ENG-42",
                    "updatedAt": "2026-04-12T10:00:00.000Z",
                    "state": { "name": "Todo" },
                    "assignee": { "name": "Robin" },
                    "labels": { "nodes": [] },
                    "comments": { "nodes": [] }
                }
            }
        })
        .to_string();
        let team_states_reply = json!({
            "data": {
                "issue": {
                    "team": {
                        "states": {
                            "nodes": [
                                { "id": "st-2", "name": "In Review", "type": "started", "position": 3.0 },
                                { "id": "st-1", "name": "In Progress", "type": "started", "position": 2.0 }
                            ]
                        }
                    }
                }
            }
        })
        .to_string();
        let update_reply = json!({
            "data": {
                "issueUpdate": {
                    "success": true,
                    "issue": {
                        "id": "issue-42",
                        "identifier": "ENG-42",
                        "title": "Test",
                        "description": "",
                        "priorityLabel": "High",
                        "url": "https://linear.app/test/issue/ENG-42",
                        "updatedAt": "2026-04-12T10:01:00.000Z",
                        "state": { "name": "In Progress" },
                        "assignee": { "name": "Robin" },
                        "labels": { "nodes": [] },
                        "comments": { "nodes": [] }
                    }
                }
            }
        })
        .to_string();

        let (ext, requests, handle) = test_stub::spawn_linear_sequence_stub(
            200,
            vec![get_issue_reply, team_states_reply, update_reply],
        )
        .await;
        let settings = AppSettings {
            linear_api_key: "lin_test_key".into(),
            ..Default::default()
        };

        let updated = ext
            .update_linear_issue(
                "ENG-42",
                LinearUpdateReq {
                    status: Some("started".into()),
                    ..Default::default()
                },
                &settings,
            )
            .await
            .unwrap();
        assert_eq!(updated.status, "In Progress");
        let sent = requests.read().unwrap();
        assert_eq!(sent.len(), 3);
        assert!(sent[1]["query"]
            .as_str()
            .unwrap()
            .contains("query GetIssueTeamStates"));
        assert_eq!(sent[2]["variables"]["input"]["stateId"], "st-1");
        handle.abort();
    }
}
