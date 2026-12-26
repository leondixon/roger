use crate::models::AppSettings;
use chrono::{SecondsFormat, Utc};
use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Bump whenever the indexing algorithm or schema changes materially so cached SQLite
/// indexes automatically refresh on load.
pub const CURRENT_INDEXER_VERSION: u32 = 3;

const MAX_SCAN_DEPTH: usize = 8;
const MAX_SCANNED_FILES: usize = 25_000;
const MAX_SINGLE_REPO_DOMAINS: usize = 24;
const MAX_MONOREPO_DOMAINS: usize = 72;
const MAX_DOMAINS_PER_APP: usize = 18;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "release",
    ".next",
    ".svelte-kit",
    ".nuxt",
    ".venv",
    "venv",
    "__pycache__",
    ".cache",
    ".turbo",
    ".vercel",
    ".husky",
    ".vite-hooks",
    ".api",
    ".claude",
    ".evidence",
    ".scratch",
    ".lanes",
    "coverage",
    "vendor",
    ".idea",
    ".vscode",
    "out",
    "tmp",
    ".parcel-cache",
    "generated",
    "__generated__",
    "logs",
    "playwright-report",
    "test-results",
    "verify-evidence",
    "storybook-static",
];

const MONOREPO_CONTAINERS: &[&str] = &[
    "packages",
    "apps",
    "crates",
    "services",
    "modules",
    "libs",
    "plugins",
    "skills",
    "agents",
];

const EXPLICIT_DOMAIN_ROOTS: &[&str] = &[
    "domains",
    "modules",
    "features",
    "contexts",
    "bounded-contexts",
];

const BACKEND_TRANSPORT_DIRS: &[&str] = &[
    "http",
    "routes",
    "route",
    "router",
    "routers",
    "controllers",
    "controller",
    "handlers",
    "handler",
    "middleware",
    "middlewares",
    "endpoints",
    "api",
    "graphql",
    "rpc",
];

const BACKEND_PLATFORM_DIRS: &[&str] = &[
    "database",
    "db",
    "prisma",
    "migrations",
    "config",
    "configs",
    "errors",
    "error",
    "schemas",
    "schema",
    "types",
    "utils",
    "util",
    "helpers",
    "helper",
    "common",
    "shared",
    "lib",
    "telemetry",
    "logging",
    "logger",
    "audit",
    "email",
    "mail",
    "testing",
    "test",
    "tests",
    "__tests__",
    "mocks",
    "fixtures",
    "constants",
    "env",
    "bin",
    "assets",
    "public",
    "styles",
    "bruno",
];

const FRONTEND_SHELL_COMPONENT_DIRS: &[&str] = &[
    "ui",
    "layout",
    "layouts",
    "app-shell",
    "shell",
    "common",
    "shared",
    "icons",
    "primitives",
    "providers",
    "theme",
];

const FRONTEND_PLUMBING_LIB_DIRS: &[&str] = &[
    "api",
    "utils",
    "util",
    "helpers",
    "hooks",
    "types",
    "constants",
    "config",
    "database",
    "db",
    "generated",
    "schemas",
    "analytics",
    "telemetry",
    "query",
    "http",
    "client",
];

const FRONTEND_SKIP_ROUTE_DIRS: &[&str] = &[
    "api",
    "fonts",
    "font",
    "assets",
    "public",
    "styles",
    "static",
    "images",
    "icons",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoSubmodule {
    pub id: String,
    pub label: String,
    pub path: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoAppNode {
    pub id: String,
    pub label: String,
    pub root_path: String,
    /// `"app" | "package_group" | "infra" | "tooling"`
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub runtime: Option<String>,
    pub file_count: usize,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoAppEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "default_edge_kind")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoDomainNode {
    pub id: String,
    pub label: String,
    /// Visual/architectural layer: `"ui" | "api" | "core" | "data" | "infra" | "docs" | "tools"`
    pub layer: String,
    pub summary: String,
    pub globs: Vec<String>,
    pub entry_points: Vec<String>,
    #[serde(default)]
    pub submodules: Vec<RepoSubmodule>,
    #[serde(default)]
    pub contracts: Vec<String>,
    pub file_count: usize,
    #[serde(default)]
    pub personal_commits_30d: u32,
    #[serde(default)]
    pub total_commits_30d: u32,
    #[serde(default)]
    pub last_touched_at: Option<String>,
    /// Optional owning app container ID when this repo is a monorepo.
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoDomainEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub label: String,
    /// `"dependency" | "data_flow" | "config"`
    #[serde(default = "default_edge_kind")]
    pub kind: String,
}

fn default_edge_kind() -> String {
    "dependency".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectRepoIndex {
    pub project_id: String,
    pub repo_name: String,
    pub repo_path: String,
    pub structural_hash: String,
    pub architecture_summary: String,
    pub domains: Vec<RepoDomainNode>,
    pub edges: Vec<RepoDomainEdge>,
    /// `"config"` when loaded from `.roger/domains.json`, `"ai_refined"` after AI refinement, otherwise `"inferred"`.
    pub source: String,
    pub total_files: usize,
    pub indexed_at: String,
    #[serde(default)]
    pub indexer_version: u32,
    #[serde(default)]
    pub is_monorepo: bool,
    #[serde(default)]
    pub apps: Vec<RepoAppNode>,
    #[serde(default)]
    pub app_edges: Vec<RepoAppEdge>,
}

#[derive(Debug, Deserialize)]
struct DomainsConfigFile {
    #[serde(default)]
    architecture_summary: Option<String>,
    #[serde(default)]
    domains: Vec<DomainConfigEntry>,
    #[serde(default)]
    edges: Vec<DomainConfigEdge>,
}

#[derive(Debug, Deserialize)]
struct DomainConfigEntry {
    id: String,
    label: String,
    #[serde(default)]
    layer: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    globs: Vec<String>,
    #[serde(default)]
    entry_points: Vec<String>,
    #[serde(default)]
    contracts: Vec<String>,
    #[serde(default)]
    app_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DomainConfigEdge {
    from: String,
    to: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    kind: Option<String>,
}

fn sanitize_contracts(raw: &[String], max_items: usize) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    for item in raw {
        let cleaned = truncate_summary(item, 96);
        if cleaned.is_empty() {
            continue;
        }
        let key = cleaned.to_lowercase();
        if seen.insert(key) {
            out.push(cleaned);
            if out.len() >= max_items {
                break;
            }
        }
    }
    out
}

fn infer_domain_contracts(
    repo_path: &Path,
    domain_files: &[String],
    max_contracts: usize,
) -> Vec<String> {
    if max_contracts == 0 || domain_files.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<&String> = domain_files
        .iter()
        .filter(|p| {
            let lower = p.to_lowercase();
            (lower.ends_with(".rs")
                || lower.ends_with(".ts")
                || lower.ends_with(".tsx")
                || lower.ends_with(".sql")
                || lower.ends_with(".proto")
                || lower.ends_with(".graphql"))
                && !lower.contains("_test.")
                && !lower.contains(".test.")
                && !lower.contains(".spec.")
                && !lower.ends_with("_tests.rs")
        })
        .collect();
    ranked.sort_by_key(|p| {
        let lower = p.to_lowercase();
        let priority = if lower.contains("types")
            || lower.contains("schema")
            || lower.contains("models")
            || lower.contains("db.rs")
            || lower.contains("routes")
            || lower.contains("api.")
            || lower.contains("ws.")
            || lower.contains("mcp/")
        {
            0
        } else {
            1
        };
        (priority, p.len(), p.as_str())
    });

    let mut tables: Vec<String> = Vec::new();
    let mut apis: Vec<String> = Vec::new();
    let mut tools: Vec<String> = Vec::new();
    let mut types: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for rel in ranked.into_iter().take(18) {
        let full = repo_path.join(rel);
        let Ok(content) = fs::read_to_string(&full) else {
            continue;
        };
        let snippet = if content.len() > 24_000 {
            match content.char_indices().nth(24_000) {
                Some((idx, _)) => &content[..idx],
                None => content.as_str(),
            }
        } else {
            content.as_str()
        };

        for line in snippet.lines() {
            let trimmed = line.trim();
            if tables.len() < 3 {
                if let Some(name) = extract_sql_table_name(trimmed) {
                    let entry = format!("table: {name}");
                    if seen.insert(entry.to_lowercase()) {
                        tables.push(entry);
                    }
                }
            }
            if apis.len() < 3 {
                if let Some(route) = extract_api_route(trimmed) {
                    let entry = format!("api: {route}");
                    if seen.insert(entry.to_lowercase()) {
                        apis.push(entry);
                    }
                }
            }
            if tools.len() < 3 {
                if let Some(tool) = extract_tool_def_name(trimmed) {
                    let entry = format!("tool: {tool}");
                    if seen.insert(entry.to_lowercase()) {
                        tools.push(entry);
                    }
                }
            }
            if types.len() < 4 {
                if let Some(ty) = extract_exported_contract_type(trimmed) {
                    let entry = format!("type: {ty}");
                    if seen.insert(entry.to_lowercase()) {
                        types.push(entry);
                    }
                }
            }
        }
    }

    let mut combined = Vec::new();
    for bucket in [tables, apis, tools, types] {
        for item in bucket {
            combined.push(item);
            if combined.len() >= max_contracts {
                return combined;
            }
        }
    }
    combined
}

fn extract_sql_table_name(line: &str) -> Option<String> {
    let upper = line.to_uppercase();
    let idx = upper.find("CREATE TABLE")?;
    let rest = line[idx + "CREATE TABLE".len()..].trim_start();
    let rest_upper = rest.to_uppercase();
    let after_exists = if rest_upper.starts_with("IF NOT EXISTS") {
        rest["IF NOT EXISTS".len()..].trim_start()
    } else {
        rest
    };
    let ident: String = after_exists
        .trim_start_matches(['"', '`', '['])
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if ident.len() >= 2 {
        Some(ident)
    } else {
        None
    }
}

fn extract_api_route(line: &str) -> Option<String> {
    if !line.contains(".route(") {
        return None;
    }
    let start = line.find("\"/api/")?;
    let rest = &line[start + 1..];
    let end = rest.find('"')?;
    let route = &rest[..end];
    if route.len() >= 5 && route.len() <= 64 {
        Some(route.to_string())
    } else {
        None
    }
}

fn extract_tool_def_name(line: &str) -> Option<String> {
    let marker = "ToolDef::new(";
    let idx = line.find(marker)?;
    let rest = line[idx + marker.len()..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    let inner = &rest[1..];
    let end = inner.find('"')?;
    let name = &inner[..end];
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        Some(name.to_string())
    } else {
        None
    }
}

fn extract_exported_contract_type(line: &str) -> Option<String> {
    let prefixes = [
        "pub struct ",
        "pub enum ",
        "export interface ",
        "export type ",
    ];
    for prefix in prefixes {
        if let Some(rest) = line.strip_prefix(prefix) {
            let ident: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if ident.len() >= 3
                && ident.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                && !matches!(ident.as_str(), "Props" | "State" | "Error" | "Config")
            {
                return Some(ident);
            }
        }
    }
    None
}

fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn slugify(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "core".to_string()
    } else {
        out
    }
}

fn title_case_word(word: &str) -> String {
    match word.to_ascii_lowercase().as_str() {
        "ui" => "UI".to_string(),
        "api" => "API".to_string(),
        "http" => "HTTP".to_string(),
        "mcp" => "MCP".to_string(),
        "ws" => "WS".to_string(),
        "db" => "DB".to_string(),
        "cli" => "CLI".to_string(),
        "sdk" => "SDK".to_string(),
        "ai" => "AI".to_string(),
        "llm" => "LLM".to_string(),
        "e2e" => "E2E".to_string(),
        "aws" => "AWS".to_string(),
        "qa" => "QA".to_string(),
        "adr" => "ADR".to_string(),
        "oauth" => "OAuth".to_string(),
        "graphql" => "GraphQL".to_string(),
        "sql" => "SQL".to_string(),
        "rpc" => "RPC".to_string(),
        "env" => "Env".to_string(),
        "id" => "ID".to_string(),
        "otp" => "OTP".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(chars.as_str());
                    s
                }
                None => String::new(),
            }
        }
    }
}

fn title_case_segment(seg: &str) -> String {
    let clean = seg.trim_matches(|c| c == '(' || c == ')');
    match clean.to_ascii_lowercase().as_str() {
        "ui" => "UI".to_string(),
        "api" => "API".to_string(),
        "http" => "HTTP API".to_string(),
        "mcp" => "MCP Server".to_string(),
        "ws" => "WebSocket".to_string(),
        "db" => "Database".to_string(),
        "cli" => "CLI".to_string(),
        "sdk" => "SDK".to_string(),
        "ai" => "AI".to_string(),
        "llm" => "LLM".to_string(),
        "e2e" => "E2E".to_string(),
        "src" => "Core Source".to_string(),
        "lib" => "Core Library".to_string(),
        "docs" => "Documentation".to_string(),
        "tests" | "test" | "__tests__" => "Test Suite".to_string(),
        "scripts" => "Scripts & Tooling".to_string(),
        "electron" => "Electron Shell".to_string(),
        "stores" => "State & Stores".to_string(),
        "components" => "Components".to_string(),
        "coordination" => "Coordination".to_string(),
        "workspace" => "Workspace & Git".to_string(),
        "runtime" => "Agent Runtime".to_string(),
        "integrations" => "Integrations".to_string(),
        "sessions" => "Sessions".to_string(),
        "composer" => "Chat & Composer".to_string(),
        "sidebar" => "Sidebar & Nav".to_string(),
        "skills" => "Skills".to_string(),
        "agents" => "Agents".to_string(),
        "prompts" => "Prompts".to_string(),
        "assets" => "Assets".to_string(),
        "public" => "Static Assets".to_string(),
        "infra" | "deploy" | ".github" => "Infrastructure".to_string(),
        "devtools" => "Devtools".to_string(),
        other => other
            .split(|c: char| c == '-' || c == '_' || c == '.' || c == '/')
            .filter(|s| !s.is_empty())
            .map(title_case_word)
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn path_tokens(raw: &str) -> Vec<String> {
    raw.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn infer_layer(path_prefix: &str, files: &[String]) -> String {
    let tokens = path_tokens(path_prefix);
    let has_token = |candidates: &[&str]| tokens.iter().any(|t| candidates.contains(&t.as_str()));

    if has_token(&["doc", "docs", "guide", "guides", "readme", "adr"]) {
        return "docs".to_string();
    }
    if has_token(&[
        "test",
        "tests",
        "e2e",
        "script",
        "scripts",
        "bench",
        "benchmark",
        "tool",
        "tools",
        "tooling",
        "skill",
        "skills",
        "devtools",
        "tester",
        "lint",
        "eslint",
        "bruno",
    ]) {
        return "tools".to_string();
    }
    if has_token(&[
        "electron",
        "infra",
        "infrastructure",
        "deploy",
        "docker",
        "github",
        "build",
        "networking",
        "compute",
        "terraform",
        "pulumi",
        "k8s",
        "config",
    ]) {
        return "infra".to_string();
    }
    if has_token(&[
        "http",
        "api",
        "route",
        "routes",
        "router",
        "mcp",
        "integration",
        "integrations",
        "webhook",
        "webhooks",
        "graphql",
        "rpc",
        "gateway",
        "middleware",
        "controllers",
        "handlers",
    ]) {
        return "api".to_string();
    }
    if has_token(&[
        "db",
        "database",
        "prisma",
        "store",
        "stores",
        "data",
        "model",
        "models",
        "schema",
        "schemas",
        "migration",
        "migrations",
        "storage",
        "event",
        "events",
    ]) {
        return "data".to_string();
    }

    let ui_file_count = files
        .iter()
        .filter(|f| {
            f.ends_with(".svelte")
                || f.ends_with(".tsx")
                || f.ends_with(".jsx")
                || f.ends_with(".vue")
                || f.ends_with(".css")
                || f.ends_with(".html")
        })
        .count();
    if ui_file_count * 3 >= files.len().max(1) {
        return "ui".to_string();
    }

    if has_token(&[
        "component",
        "components",
        "ui",
        "view",
        "views",
        "page",
        "pages",
        "web",
        "frontend",
        "sidebar",
        "composer",
        "design",
        "providers",
    ]) {
        return "ui".to_string();
    }

    "core".to_string()
}

fn normalize_rel_path(rel: &Path) -> String {
    rel.to_string_lossy().replace('\\', "/")
}

fn is_test_or_fixture_file(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    name.ends_with(".test.ts")
        || name.ends_with(".test.tsx")
        || name.ends_with(".test.js")
        || name.ends_with(".spec.ts")
        || name.ends_with(".spec.tsx")
        || name.ends_with(".spec.js")
        || name.ends_with("-fixture.ts")
        || name.ends_with("-test-setup.ts")
        || name.ends_with(".stories.ts")
        || name.ends_with(".stories.tsx")
        || name.ends_with(".d.ts")
        || lower.contains("/__tests__/")
        || lower.contains("/__fixtures__/")
        || lower.contains("/__mocks__/")
}

fn is_code_file(rel: &str) -> bool {
    matches!(
        Path::new(rel).extension().and_then(|e| e.to_str()),
        Some(
            "ts" | "tsx"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "svelte"
                | "vue"
                | "rs"
                | "py"
                | "go"
                | "java"
                | "kt"
                | "rb"
                | "php"
                | "cs"
                | "swift"
        )
    )
}

fn collect_repo_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if files.len() >= MAX_SCANNED_FILES {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
        children.sort();
        for path in children {
            if files.len() >= MAX_SCANNED_FILES {
                break;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if path.is_dir() {
                if IGNORED_DIRS.contains(&name) {
                    continue;
                }
                // Keep `.agents` and `.github` visible if present; skip other hidden dirs.
                if name.starts_with('.') && name != ".agents" && name != ".github" {
                    continue;
                }
                if depth < MAX_SCAN_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if path.is_file() {
                if name == ".DS_Store"
                    || name.ends_with(".lock")
                    || name == "package-lock.json"
                    || name.ends_with(".tsbuildinfo")
                {
                    continue;
                }
                if let Ok(rel) = path.strip_prefix(root) {
                    files.push(normalize_rel_path(rel));
                }
            }
        }
    }

    files.sort();
    files
}

fn match_glob(pattern: &str, rel_path: &str) -> bool {
    let pat = pattern.trim().trim_start_matches("./");
    if pat.is_empty() {
        return false;
    }
    if pat == "*" || pat == "**" || pat == "**/*" {
        return true;
    }
    if let Some(prefix) = pat.strip_suffix("/**") {
        let clean = prefix.trim_end_matches('/');
        return rel_path == clean || rel_path.starts_with(&format!("{clean}/"));
    }
    if let Some(prefix) = pat.strip_suffix("/*") {
        let clean = prefix.trim_end_matches('/');
        if let Some(rest) = rel_path.strip_prefix(&format!("{clean}/")) {
            return !rest.contains('/');
        }
        return false;
    }
    if let Some(prefix) = pat.strip_suffix('/') {
        return rel_path.starts_with(&format!("{prefix}/"));
    }
    if !pat.contains('*') {
        return rel_path == pat || rel_path.starts_with(&format!("{pat}/"));
    }
    let parts: Vec<&str> = pat.split('*').filter(|s| !s.is_empty()).collect();
    let mut cursor = rel_path;
    for part in parts {
        if let Some(idx) = cursor.find(part) {
            cursor = &cursor[idx + part.len()..];
        } else {
            return false;
        }
    }
    true
}

fn glob_specificity(pattern: &str) -> usize {
    let trimmed = pattern.trim().trim_end_matches("/**").trim_end_matches("/*");
    let segments = trimmed.split('/').filter(|s| !s.is_empty()).count();
    segments * 100 + trimmed.len()
}

/// Match a repository-relative path against a list of domain nodes, returning the most specific domain ID.
pub fn match_path_to_domain<'a>(domains: &'a [RepoDomainNode], rel_path: &str) -> Option<&'a str> {
    let normalized = rel_path
        .trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string();
    let mut best: Option<(&'a str, usize)> = None;
    for d in domains {
        for g in &d.globs {
            if match_glob(g, &normalized) {
                let score = glob_specificity(g);
                if best.is_none_or(|(_, s)| score > s) {
                    best = Some((d.id.as_str(), score));
                }
            }
        }
    }
    best.map(|(id, _)| id)
}

fn read_manifest_description(root: &Path) -> Option<String> {
    if let Ok(raw) = fs::read_to_string(root.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(desc) = val.get("description").and_then(|d| d.as_str()) {
                let clean = desc.trim();
                if clean.len() >= 8 {
                    return Some(truncate_summary(clean, 180));
                }
            }
        }
    }
    for rel in ["Cargo.toml", "backend/Cargo.toml"] {
        if let Ok(raw) = fs::read_to_string(root.join(rel)) {
            for line in raw.lines() {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("description") {
                    if let Some((_, val)) = rest.split_once('=') {
                        let clean = val.trim().trim_matches('"').trim_matches('\'').trim();
                        if clean.len() >= 8 {
                            return Some(truncate_summary(clean, 180));
                        }
                    }
                }
            }
        }
    }
    if let Ok(raw) = fs::read_to_string(root.join("README.md")) {
        if let Some(para) = extract_first_markdown_paragraph(&raw) {
            return Some(truncate_summary(&para, 180));
        }
    }
    None
}

fn extract_first_markdown_paragraph(md: &str) -> Option<String> {
    let mut buf = Vec::new();
    let mut in_code = false;
    for line in md.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        if trimmed.is_empty() {
            if !buf.is_empty() {
                break;
            }
            continue;
        }
        if trimmed.starts_with('#')
            || trimmed.starts_with('!')
            || trimmed.starts_with('[')
            || trimmed.starts_with('<')
            || trimmed.starts_with("---")
            || trimmed.starts_with("===")
            || trimmed.starts_with('>')
            || (trimmed.starts_with("**") && trimmed.ends_with("**"))
            || trimmed.ends_with(':')
        {
            continue;
        }
        buf.push(trimmed);
        if buf.len() >= 2 {
            break;
        }
    }
    let joined = buf.join(" ");
    let clean: String = joined.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.len() >= 12 {
        Some(clean)
    } else {
        None
    }
}

fn truncate_summary(text: &str, max_chars: usize) -> String {
    let compact: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = compact.chars().collect();
    if chars.len() <= max_chars {
        compact
    } else {
        let mut s: String = chars[..max_chars.saturating_sub(1)].iter().collect();
        s.push('…');
        s
    }
}

/// Parse optional domain descriptions from `CONTEXT-MAP.md` (e.g.
/// `- Billing, in \`billing\` (...): invoices and payments...`).
fn extract_context_map_hints(root: &Path) -> HashMap<String, String> {
    let mut hints = HashMap::new();
    let Ok(raw) = fs::read_to_string(root.join("CONTEXT-MAP.md")) else {
        return hints;
    };
    let mut in_domains = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("## ") {
            in_domains = trimmed.to_ascii_lowercase().contains("domain");
            continue;
        }
        if !in_domains || !trimmed.starts_with("- ") {
            continue;
        }
        let body = &trimmed[2..];
        let Some((head, desc)) = body.split_once("):")
            .or_else(|| body.split_once(": "))
        else {
            continue;
        };
        let desc_clean = truncate_summary(desc.trim(), 155);
        if desc_clean.len() < 10 {
            continue;
        }
        // Look for explicit backtick folder name like ``in `catalog` ``
        if let Some(start) = head.find('`') {
            if let Some(end_rel) = head[start + 1..].find('`') {
                let dir_name = &head[start + 1..start + 1 + end_rel];
                if !dir_name.is_empty() && !dir_name.contains(' ') {
                    hints.insert(slugify(dir_name), desc_clean.clone());
                }
            }
        }
        // Also index by the leading domain title before `(` or `,`
        let title_part = head
            .split(|c| c == '(' || c == ',')
            .next()
            .unwrap_or("")
            .trim();
        if !title_part.is_empty() {
            hints.entry(slugify(title_part)).or_insert(desc_clean);
        }
    }
    hints
}

fn extract_domain_doc_summary(root: &Path, prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return None;
    }
    let dir = root.join(prefix);
    if let Ok(raw) = fs::read_to_string(dir.join("README.md")) {
        if let Some(para) = extract_first_markdown_paragraph(&raw) {
            return Some(truncate_summary(&para, 150));
        }
    }
    if let Ok(raw) = fs::read_to_string(dir.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(desc) = val.get("description").and_then(|d| d.as_str()) {
                let clean = desc.trim();
                if clean.len() >= 8 {
                    return Some(truncate_summary(clean, 150));
                }
            }
        }
    }
    if let Ok(raw) = fs::read_to_string(dir.join("mod.rs")) {
        let doc_lines: Vec<&str> = raw
            .lines()
            .take(8)
            .filter_map(|l| l.trim().strip_prefix("//!"))
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        if !doc_lines.is_empty() {
            return Some(truncate_summary(&doc_lines.join(" "), 150));
        }
    }
    None
}

fn pick_entry_points(files: &[String], max_entries: usize) -> Vec<String> {
    let mut ranked: Vec<(i32, usize, &String)> = files
        .iter()
        .map(|f| {
            let name = f.rsplit('/').next().unwrap_or(f).to_ascii_lowercase();
            let depth = f.matches('/').count();
            let mut score = 0;
            if is_test_or_fixture_file(f) {
                score -= 25;
            }
            if matches!(
                name.as_str(),
                "mod.rs"
                    | "lib.rs"
                    | "main.rs"
                    | "index.ts"
                    | "index.tsx"
                    | "index.js"
                    | "main.ts"
                    | "main.cjs"
                    | "server.ts"
                    | "app.ts"
                    | "router.ts"
                    | "page.tsx"
                    | "layout.tsx"
                    | "app.svelte"
                    | "package.json"
                    | "cargo.toml"
                    | "pyproject.toml"
                    | "skill.md"
                    | "events.md"
            ) {
                score += 40;
            }
            if name.ends_with("view.svelte")
                || name.ends_with("routes.rs")
                || name.ends_with("store.rs")
                || name.ends_with(".svelte.ts")
                || name.ends_with("runner.rs")
                || name.ends_with("bus.rs")
            {
                score += 25;
            }
            if is_code_file(f) {
                score += 10;
            }
            score -= (depth as i32) * 3;
            (score, f.len(), f)
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(b.2))
    });
    ranked
        .into_iter()
        .take(max_entries)
        .map(|(_, _, f)| f.clone())
        .collect()
}

fn collect_submodules_for_globs(globs: &[String], files: &[String]) -> Vec<RepoSubmodule> {
    let prefixes: Vec<String> = globs
        .iter()
        .map(|g| {
            g.trim()
                .trim_start_matches("./")
                .trim_end_matches("/**")
                .trim_end_matches("/*")
                .trim_end_matches('/')
                .to_string()
        })
        .filter(|p| !p.is_empty() && !p.contains('*'))
        .collect();

    // Multi-glob domain (e.g. unified frontend feature or consolidated platform core):
    // Surface each distinct contributing glob slice if >= 2 globs have files.
    if prefixes.len() >= 2 {
        let mut slice_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
        for f in files {
            let mut best_pref: Option<&String> = None;
            for p in &prefixes {
                if f == p || f.starts_with(&format!("{p}/")) {
                    if best_pref.is_none_or(|cur| p.len() > cur.len()) {
                        best_pref = Some(p);
                    }
                }
            }
            if let Some(p) = best_pref {
                let segs: Vec<&str> = p.split('/').collect();
                // Derive a readable slice label: e.g. `apps/fe/components/auth` -> `Components`, `apps/be/src/http` -> `HTTP API`
                let label = if segs.len() >= 2
                    && matches!(
                        segs[segs.len() - 2].to_ascii_lowercase().as_str(),
                        "components" | "lib" | "app" | "pages" | "routes" | "providers"
                    )
                {
                    let parent = segs[segs.len() - 2].to_ascii_lowercase();
                    match parent.as_str() {
                        "components" => "Components".to_string(),
                        "lib" => "Library".to_string(),
                        "app" | "pages" | "routes" => "Routes".to_string(),
                        "providers" => "Providers".to_string(),
                        _ => title_case_segment(segs[segs.len() - 1]),
                    }
                } else if segs.len() >= 3
                    && segs[segs.len() - 2].starts_with('(')
                    && segs[segs.len() - 2].ends_with(')')
                {
                    "Routes".to_string()
                } else {
                    title_case_segment(segs.last().copied().unwrap_or(p))
                };
                let entry = slice_counts
                    .entry(p.clone())
                    .or_insert_with(|| (label, 0));
                entry.1 += 1;
            }
        }
        if slice_counts.len() >= 2 {
            // Merge duplicate labels (e.g. two route groups under `app/`)
            let mut merged: Vec<RepoSubmodule> = Vec::new();
            let mut by_label: HashMap<String, usize> = HashMap::new();
            for (path, (label, count)) in slice_counts {
                if let Some(&idx) = by_label.get(&label) {
                    merged[idx].file_count += count;
                } else {
                    by_label.insert(label.clone(), merged.len());
                    merged.push(RepoSubmodule {
                        id: slugify(&path),
                        label,
                        path,
                        file_count: count,
                    });
                }
            }
            merged.sort_by(|a, b| {
                b.file_count
                    .cmp(&a.file_count)
                    .then_with(|| a.label.cmp(&b.label))
            });
            merged.truncate(8);
            return merged;
        }
    }

    let primary_prefix = prefixes.first().map(String::as_str).unwrap_or("");
    collect_submodules(primary_prefix, files)
}

fn collect_submodules(prefix: &str, files: &[String]) -> Vec<RepoSubmodule> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let strip = if prefix.is_empty() {
        String::new()
    } else {
        format!("{prefix}/")
    };

    for f in files {
        let rest = if strip.is_empty() {
            f.as_str()
        } else {
            f.strip_prefix(&strip).unwrap_or(f.as_str())
        };
        if let Some((child, _)) = rest.split_once('/') {
            if IGNORED_DIRS.contains(&child) || child.starts_with("__") {
                continue;
            }
            *counts.entry(child.to_string()).or_insert(0) += 1;
        }
    }

    let mut subs: Vec<RepoSubmodule> = counts
        .into_iter()
        .map(|(child, file_count)| {
            let path = if prefix.is_empty() {
                child.clone()
            } else {
                format!("{prefix}/{child}")
            };
            RepoSubmodule {
                id: slugify(&path),
                label: title_case_segment(&child),
                path,
                file_count,
            }
        })
        .collect();
    subs.sort_by(|a, b| {
        b.file_count
            .cmp(&a.file_count)
            .then_with(|| a.label.cmp(&b.label))
    });
    subs.truncate(8);
    subs
}

fn synthesize_domain_summary(
    label: &str,
    layer: &str,
    files: &[String],
    entry_points: &[String],
    submodules: &[RepoSubmodule],
) -> String {
    let mut ext_counts: HashMap<&str, usize> = HashMap::new();
    for f in files {
        if let Some(ext) = Path::new(f).extension().and_then(|e| e.to_str()) {
            *ext_counts.entry(ext).or_insert(0) += 1;
        }
    }
    let top_ext = ext_counts
        .into_iter()
        .max_by_key(|(_, c)| *c)
        .map(|(e, _)| match e {
            "svelte" => "Svelte",
            "ts" | "tsx" => "TypeScript",
            "js" | "cjs" | "mjs" | "jsx" => "JavaScript",
            "rs" => "Rust",
            "py" => "Python",
            "go" => "Go",
            "md" => "Markdown",
            "json" | "toml" | "yaml" | "yml" => "config",
            other => other,
        })
        .unwrap_or("source");

    let layer_role = match layer {
        "ui" => "interface components",
        "api" => "API routes & integrations",
        "data" => "state & persistence",
        "infra" => "infrastructure & packaging",
        "docs" => "architecture docs & guides",
        "tools" => "tests, scripts & tooling",
        _ => "domain modules",
    };

    if !submodules.is_empty() {
        let sub_names: Vec<&str> = submodules.iter().take(4).map(|s| s.label.as_str()).collect();
        return truncate_summary(
            &format!(
                "{top_ext} {layer_role} for {label} ({} files across {}).",
                files.len(),
                sub_names.join(", ")
            ),
            155,
        );
    }
    if !entry_points.is_empty() {
        let entries: Vec<&str> = entry_points
            .iter()
            .take(2)
            .map(|p| p.rsplit('/').next().unwrap_or(p.as_str()))
            .collect();
        return truncate_summary(
            &format!(
                "{top_ext} {layer_role} for {label} ({} files; key: {}).",
                files.len(),
                entries.join(", ")
            ),
            155,
        );
    }
    format!("{top_ext} {layer_role} for {label} ({} files).", files.len())
}

// ============================================================================
// Monorepo Workspace Detection & App Discovery
// ============================================================================

#[derive(Debug, Clone)]
struct DiscoveredWorkspace {
    rel_path: String,
    container: String,
    leaf: String,
    pkg_name: String,
    description: Option<String>,
    runtime: Option<String>,
    workspace_deps: Vec<String>,
    files: Vec<String>,
}

fn parse_package_json_workspaces(root: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(root.join("package.json")) else {
        return Vec::new();
    };
    let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    if let Some(ws) = val.get("workspaces") {
        if let Some(arr) = ws.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    patterns.push(s.to_string());
                }
            }
        } else if let Some(arr) = ws.get("packages").and_then(|p| p.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    patterns.push(s.to_string());
                }
            }
        }
    }
    patterns
}

fn parse_pnpm_workspace_yaml(root: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(root.join("pnpm-workspace.yaml")) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    let mut in_packages = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with("packages:") {
            in_packages = true;
            continue;
        }
        if in_packages {
            if let Some(rest) = trimmed.strip_prefix('-') {
                let pat = rest
                    .trim()
                    .trim_matches('"')
                    .trim_matches('\'')
                    .trim_end_matches('/');
                if !pat.is_empty() {
                    patterns.push(pat.to_string());
                }
            } else if !line.starts_with(' ') && !line.starts_with('\t') {
                in_packages = false;
            }
        }
    }
    patterns
}

fn parse_cargo_workspace_members(root: &Path) -> Vec<String> {
    let Ok(raw) = fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let mut patterns = Vec::new();
    let mut in_workspace = false;
    let mut in_members = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_workspace = trimmed == "[workspace]";
            in_members = false;
            continue;
        }
        if !in_workspace {
            continue;
        }
        if trimmed.starts_with("members") && trimmed.contains('=') {
            in_members = true;
        }
        if in_members {
            // Extract quoted strings on this line
            let mut rest = trimmed;
            while let Some(s) = rest.find('"') {
                let after = &rest[s + 1..];
                if let Some(e) = after.find('"') {
                    let member = &after[..e];
                    if !member.is_empty() {
                        patterns.push(member.to_string());
                    }
                    rest = &after[e + 1..];
                } else {
                    break;
                }
            }
            if trimmed.contains(']') {
                in_members = false;
            }
        }
    }
    patterns
}

fn expand_workspace_patterns(root: &Path, patterns: &[String]) -> Vec<String> {
    let mut included: BTreeSet<String> = BTreeSet::new();
    let mut excluded: HashSet<String> = HashSet::new();

    for raw in patterns {
        let pat = raw.trim().trim_start_matches("./").trim_end_matches('/');
        if pat.is_empty() {
            continue;
        }
        if let Some(neg) = pat.strip_prefix('!') {
            excluded.insert(neg.trim_end_matches("/*").to_string());
            continue;
        }
        if let Some(parent) = pat.strip_suffix("/*") {
            let dir = root.join(parent);
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if !path.is_dir() {
                        continue;
                    }
                    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if name.starts_with('.') || IGNORED_DIRS.contains(&name) {
                        continue;
                    }
                    included.insert(format!("{parent}/{name}"));
                }
            }
        } else if !pat.contains('*') && root.join(pat).is_dir() {
            included.insert(pat.to_string());
        }
    }

    included
        .into_iter()
        .filter(|p| !excluded.contains(p))
        .collect()
}

fn inspect_workspace_manifest(
    root: &Path,
    rel_path: &str,
) -> (String, Option<String>, Option<String>, Vec<String>) {
    let leaf = rel_path.rsplit('/').next().unwrap_or(rel_path).to_string();
    let ws_dir = root.join(rel_path);
    let mut pkg_name = leaf.clone();
    let mut description = None;
    let mut runtime = None;
    let mut deps = Vec::new();

    if let Ok(raw) = fs::read_to_string(ws_dir.join("package.json")) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(n) = val.get("name").and_then(|v| v.as_str()) {
                if !n.trim().is_empty() {
                    pkg_name = n.trim().to_string();
                }
            }
            if let Some(d) = val.get("description").and_then(|v| v.as_str()) {
                let clean = d.trim();
                if clean.len() >= 8 {
                    description = Some(truncate_summary(clean, 160));
                }
            }
            let mut all_dep_names: Vec<String> = Vec::new();
            for field in ["dependencies", "devDependencies", "peerDependencies"] {
                if let Some(obj) = val.get(field).and_then(|v| v.as_object()) {
                    for (k, v) in obj {
                        all_dep_names.push(k.clone());
                        let is_ws = v
                            .as_str()
                            .map(|s| s.starts_with("workspace:") || s.starts_with("file:"))
                            .unwrap_or(false);
                        if is_ws {
                            deps.push(k.clone());
                        }
                    }
                }
            }
            let has_dep = |needle: &str| {
                all_dep_names
                    .iter()
                    .any(|d| d == needle || d.starts_with(&format!("{needle}/")))
            };
            if has_dep("next") {
                runtime = Some("Next.js".to_string());
            } else if has_dep("@sveltejs/kit") {
                runtime = Some("SvelteKit".to_string());
            } else if has_dep("svelte") {
                runtime = Some("Svelte".to_string());
            } else if has_dep("hono") {
                runtime = Some("Hono".to_string());
            } else if has_dep("@modelcontextprotocol/sdk") {
                runtime = Some("MCP".to_string());
            } else if has_dep("@pulumi/pulumi") || has_dep("@pulumi/aws") {
                runtime = Some("Pulumi".to_string());
            } else if has_dep("vitepress") {
                runtime = Some("VitePress".to_string());
            } else if has_dep("express") {
                runtime = Some("Express".to_string());
            } else if has_dep("fastify") {
                runtime = Some("Fastify".to_string());
            } else if has_dep("react") {
                runtime = Some("React".to_string());
            } else if has_dep("playwright") {
                runtime = Some("Playwright".to_string());
            }
        }
    } else if let Ok(raw) = fs::read_to_string(ws_dir.join("Cargo.toml")) {
        runtime = Some("Rust".to_string());
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("name") {
                if let Some((_, val)) = rest.split_once('=') {
                    let clean = val.trim().trim_matches('"');
                    if !clean.is_empty() && pkg_name == leaf {
                        pkg_name = clean.to_string();
                    }
                }
            }
            if let Some(rest) = trimmed.strip_prefix("description") {
                if let Some((_, val)) = rest.split_once('=') {
                    let clean = val.trim().trim_matches('"');
                    if clean.len() >= 8 {
                        description = Some(truncate_summary(clean, 160));
                    }
                }
            }
            if trimmed.contains("path =") {
                if let Some((dep_key, _)) = trimmed.split_once('=') {
                    let clean = dep_key.trim();
                    if !clean.is_empty() {
                        deps.push(clean.to_string());
                    }
                }
            }
        }
    } else if ws_dir.join("pyproject.toml").is_file() {
        runtime = Some("Python".to_string());
    } else if ws_dir.join("go.mod").is_file() {
        runtime = Some("Go".to_string());
    }

    if description.is_none() {
        if let Ok(raw) = fs::read_to_string(ws_dir.join("README.md")) {
            if let Some(para) = extract_first_markdown_paragraph(&raw) {
                description = Some(truncate_summary(&para, 160));
            }
        }
    }

    deps.sort();
    deps.dedup();
    (pkg_name, description, runtime, deps)
}

fn detect_monorepo_workspaces(root: &Path, files: &[String]) -> Option<Vec<DiscoveredWorkspace>> {
    let mut patterns = parse_package_json_workspaces(root);
    patterns.extend(parse_pnpm_workspace_yaml(root));
    patterns.extend(parse_cargo_workspace_members(root));

    let has_explicit_manifest = !patterns.is_empty()
        || root.join("turbo.json").is_file()
        || root.join("nx.json").is_file()
        || root.join("lerna.json").is_file();

    let mut dirs = expand_workspace_patterns(root, &patterns);

    // Convention fallback: `apps/*` or `services/*` with >=2 project directories
    if dirs.is_empty() {
        for container in ["apps", "services"] {
            let parent = root.join(container);
            if !parent.is_dir() {
                continue;
            }
            let Ok(entries) = fs::read_dir(&parent) else {
                continue;
            };
            let mut found = Vec::new();
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                if name.starts_with('.') || IGNORED_DIRS.contains(&name) {
                    continue;
                }
                if p.join("package.json").is_file()
                    || p.join("Cargo.toml").is_file()
                    || p.join("pyproject.toml").is_file()
                    || p.join("go.mod").is_file()
                    || p.join("src").is_dir()
                    || p.join("app").is_dir()
                {
                    found.push(format!("{container}/{name}"));
                }
            }
            if found.len() >= 2 {
                dirs.extend(found);
                // Also include sibling `packages/*` or `infrastructure/*` when apps/* is present
                for extra in ["packages", "libs", "infrastructure", "infra"] {
                    dirs.extend(expand_workspace_patterns(root, &[format!("{extra}/*")]));
                }
            }
        }
    }

    dirs.sort();
    dirs.dedup();

    if dirs.len() < 2 && !has_explicit_manifest {
        return None;
    }

    let mut workspaces = Vec::new();
    for rel_path in dirs {
        let prefix = format!("{rel_path}/");
        let ws_files: Vec<String> = files
            .iter()
            .filter(|f| f.starts_with(&prefix))
            .cloned()
            .collect();
        if ws_files.is_empty() {
            continue;
        }
        let container = rel_path.split('/').next().unwrap_or("").to_ascii_lowercase();
        let leaf = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
        let (pkg_name, description, runtime, workspace_deps) =
            inspect_workspace_manifest(root, &rel_path);
        workspaces.push(DiscoveredWorkspace {
            rel_path,
            container,
            leaf,
            pkg_name,
            description,
            runtime,
            workspace_deps,
            files: ws_files,
        });
    }

    if workspaces.len() >= 2 {
        Some(workspaces)
    } else {
        None
    }
}

fn is_support_app_name(leaf: &str) -> bool {
    let lower = leaf.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "e2e"
            | "docs"
            | "public-docs"
            | "storybook"
            | "visual-tester"
            | "tester"
            | "mcp"
            | "sandbox"
            | "examples"
            | "example"
            | "demo"
            | "demos"
            | "fixtures"
            | "benchmarks"
            | "scripts"
    ) || lower.ends_with("-e2e")
        || lower.starts_with("e2e-")
        || lower.ends_with("-tester")
        || lower.ends_with("-docs")
        || lower.ends_with("-mcp")
        || lower.starts_with("mcp-")
}

fn is_infra_workspace(ws: &DiscoveredWorkspace) -> bool {
    matches!(
        ws.container.as_str(),
        "infrastructure" | "infra" | "terraform" | "pulumi" | "deploy" | "k8s"
    ) || ws.runtime.as_deref() == Some("Pulumi")
}

fn is_package_workspace(ws: &DiscoveredWorkspace) -> bool {
    matches!(ws.container.as_str(), "packages" | "libs" | "shared" | "crates")
}

// ============================================================================
// Architecture-Aware Internal Domain Discovery (Inside Any App)
// ============================================================================

#[derive(Debug, Clone)]
struct CandidateDomainSpec {
    id_hint: String,
    label: String,
    globs: Vec<String>,
    summary_hint: Option<String>,
    layer_hint: Option<String>,
    is_utility: bool,
}

fn strip_app_prefix<'a>(app_root: &str, rel_file: &'a str) -> Option<&'a str> {
    if app_root.is_empty() {
        Some(rel_file)
    } else {
        rel_file.strip_prefix(&format!("{app_root}/"))
    }
}

fn join_rel(app_root: &str, sub: &str) -> String {
    if app_root.is_empty() {
        sub.to_string()
    } else if sub.is_empty() {
        app_root.to_string()
    } else {
        format!("{app_root}/{sub}")
    }
}

/// Discover clean architectural domains inside a single app root (e.g. `apps/backend`
/// or `apps/frontend`). Recognizes explicit domain folders, modular monolith `src/<domain>/`,
/// and feature-unifying Next.js/SvelteKit/React frontend apps rather than latching onto `routes/` or `app/`.
fn discover_app_domains(
    root: &Path,
    app_root: &str,
    app_id: &str,
    app_files: &[String],
    runtime: Option<&str>,
    context_hints: &HashMap<String, String>,
) -> Vec<CandidateDomainSpec> {
    // Index relative paths inside the app
    let local_files: Vec<&str> = app_files
        .iter()
        .filter_map(|f| strip_app_prefix(app_root, f))
        .collect();

    let mut top_dirs: BTreeMap<String, usize> = BTreeMap::new();
    let mut sub_dirs: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
    let mut sub_prod_counts: HashMap<String, BTreeMap<String, usize>> = HashMap::new();

    for lf in &local_files {
        let segs: Vec<&str> = lf.split('/').collect();
        if segs.len() < 2 {
            continue;
        }
        let is_prod = !is_test_or_fixture_file(lf);
        *top_dirs.entry(segs[0].to_string()).or_insert(0) += 1;
        for depth in 1..segs.len().min(4) {
            let parent = segs[..depth].join("/");
            let child = segs[..=depth].join("/");
            *sub_dirs
                .entry(parent.clone())
                .or_default()
                .entry(child.clone())
                .or_insert(0) += 1;
            if is_prod {
                *sub_prod_counts
                    .entry(parent)
                    .or_default()
                    .entry(child)
                    .or_insert(0) += 1;
            }
        }
    }

    // 1. Explicit domain root (`src/domains/*`, `src/modules/*`, `src/features/*`, `src/contexts/*`)
    for container_base in ["src", ""] {
        for domain_root in EXPLICIT_DOMAIN_ROOTS {
            let key = if container_base.is_empty() {
                (*domain_root).to_string()
            } else {
                format!("{container_base}/{domain_root}")
            };
            if let Some(children) = sub_dirs.get(&key) {
                let substantial: Vec<_> = children.iter().filter(|(_, c)| **c >= 1).collect();
                if substantial.len() >= 2 {
                    let mut specs = Vec::new();
                    for (child_local, _) in substantial {
                        let leaf = child_local.rsplit('/').next().unwrap_or(child_local);
                        let full = join_rel(app_root, child_local);
                        specs.push(CandidateDomainSpec {
                            id_hint: format!("{app_id}-{leaf}"),
                            label: title_case_segment(leaf),
                            globs: vec![format!("{full}/**")],
                            summary_hint: context_hints.get(&slugify(leaf)).cloned(),
                            layer_hint: None,
                            is_utility: false,
                        });
                    }
                    // Group sibling transport/routes dirs into one API & Routes shell
                    if let Some(src_children) = sub_dirs.get(container_base) {
                        let mut transport_globs = Vec::new();
                        let mut platform_globs = Vec::new();
                        for (sib, _) in src_children {
                            if sib == &key {
                                continue;
                            }
                            let leaf = sib.rsplit('/').next().unwrap_or(sib).to_ascii_lowercase();
                            let full = join_rel(app_root, sib);
                            if BACKEND_TRANSPORT_DIRS.contains(&leaf.as_str()) {
                                transport_globs.push(format!("{full}/**"));
                            } else if BACKEND_PLATFORM_DIRS.contains(&leaf.as_str()) {
                                platform_globs.push(format!("{full}/**"));
                            } else {
                                specs.push(CandidateDomainSpec {
                                    id_hint: format!("{app_id}-{leaf}"),
                                    label: title_case_segment(&leaf),
                                    globs: vec![format!("{full}/**")],
                                    summary_hint: context_hints.get(&slugify(&leaf)).cloned(),
                                    layer_hint: None,
                                    is_utility: false,
                                });
                            }
                        }
                        if !transport_globs.is_empty() {
                            specs.push(CandidateDomainSpec {
                                id_hint: format!("{app_id}-api-routes"),
                                label: "API & Routes".to_string(),
                                globs: transport_globs,
                                summary_hint: None,
                                layer_hint: Some("api".to_string()),
                                is_utility: true,
                            });
                        }
                        if !platform_globs.is_empty() {
                            specs.push(CandidateDomainSpec {
                                id_hint: format!("{app_id}-platform-core"),
                                label: "Platform & Data Core".to_string(),
                                globs: platform_globs,
                                summary_hint: None,
                                layer_hint: Some("data".to_string()),
                                is_utility: true,
                            });
                        }
                    }
                    return specs;
                }
            }
        }
    }

    // 2. Feature-unifying frontend app (Next.js / SvelteKit / React / Vue with components + app/pages/lib)
    let is_frontend_app = matches!(
        runtime,
        Some("Next.js" | "SvelteKit" | "Svelte" | "React")
    ) || (top_dirs.contains_key("components")
        && (top_dirs.contains_key("app")
            || top_dirs.contains_key("pages")
            || top_dirs.contains_key("lib")))
        || (sub_dirs.get("src").is_some_and(|m| {
            m.contains_key("src/components")
                && (m.contains_key("src/app")
                    || m.contains_key("src/pages")
                    || m.contains_key("src/routes")
                    || m.contains_key("src/lib"))
        }));

    if is_frontend_app {
        let specs = discover_unified_frontend_domains(app_root, app_id, &local_files);
        if specs.len() >= 2 {
            return specs;
        }
    }

    // 3. Modular monolith `src/<domain>/` (e.g. `apps/backend/src`)
    if let Some(src_children) = sub_dirs.get("src") {
        let mut business_dirs: Vec<(&String, usize, usize)> = Vec::new();
        let mut transport_globs: Vec<String> = Vec::new();
        let mut platform_globs: Vec<String> = Vec::new();

        for (child_local, &total_cnt) in src_children {
            let leaf = child_local.rsplit('/').next().unwrap_or(child_local);
            let lower = leaf.to_ascii_lowercase();
            let prod_cnt = sub_prod_counts
                .get("src")
                .and_then(|m| m.get(child_local))
                .copied()
                .unwrap_or(0);
            let full = join_rel(app_root, child_local);

            if BACKEND_TRANSPORT_DIRS.contains(&lower.as_str()) {
                transport_globs.push(format!("{full}/**"));
            } else if BACKEND_PLATFORM_DIRS.contains(&lower.as_str()) {
                platform_globs.push(format!("{full}/**"));
            } else if prod_cnt >= 2 || total_cnt >= 3 || root.join(&full).join("index.ts").is_file() || root.join(&full).join("mod.rs").is_file() {
                business_dirs.push((child_local, prod_cnt, total_cnt));
            } else {
                platform_globs.push(format!("{full}/**"));
            }
        }

        if business_dirs.len() >= 3 {
            business_dirs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(b.0)));
            let mut specs = Vec::new();
            let max_business = MAX_DOMAINS_PER_APP.saturating_sub(2);
            for (child_local, _, _) in business_dirs.into_iter().take(max_business) {
                let leaf = child_local.rsplit('/').next().unwrap_or(child_local);
                let full = join_rel(app_root, child_local);
                specs.push(CandidateDomainSpec {
                    id_hint: format!("{app_id}-{leaf}"),
                    label: title_case_segment(leaf),
                    globs: vec![format!("{full}/**")],
                    summary_hint: context_hints.get(&slugify(leaf)).cloned(),
                    layer_hint: None,
                    is_utility: false,
                });
            }

            if !transport_globs.is_empty() {
                specs.push(CandidateDomainSpec {
                    id_hint: format!("{app_id}-http-api"),
                    label: "HTTP & API Shell".to_string(),
                    globs: transport_globs,
                    summary_hint: None,
                    layer_hint: Some("api".to_string()),
                    is_utility: true,
                });
            }

            if top_dirs.contains_key("prisma") {
                platform_globs.push(format!("{}/**", join_rel(app_root, "prisma")));
            }
            // Catch root files inside `src/` (e.g. `server.ts`, `architecture.test.ts`)
            platform_globs.push(format!("{}/*", join_rel(app_root, "src")));

            if !platform_globs.is_empty() {
                let has_db = platform_globs
                    .iter()
                    .any(|g| g.contains("/database") || g.contains("/prisma") || g.contains("/db"));
                specs.push(CandidateDomainSpec {
                    id_hint: format!("{app_id}-platform-core"),
                    label: if has_db {
                        "Database & Platform Core".to_string()
                    } else {
                        "Platform Core".to_string()
                    },
                    globs: platform_globs,
                    summary_hint: None,
                    layer_hint: Some(if has_db { "data" } else { "core" }.to_string()),
                    is_utility: true,
                });
            }

            return specs;
        }
    }

    // 4. Compact fallback: expand substantial `src/*` or keep app as 1 clean domain
    if let Some(src_children) = sub_dirs.get("src") {
        let substantial: Vec<_> = src_children.iter().filter(|(_, c)| **c >= 2).collect();
        if substantial.len() >= 2 && substantial.len() <= 10 {
            return substantial
                .into_iter()
                .map(|(child_local, _)| {
                    let leaf = child_local.rsplit('/').next().unwrap_or(child_local);
                    let full = join_rel(app_root, child_local);
                    CandidateDomainSpec {
                        id_hint: format!("{app_id}-{leaf}"),
                        label: title_case_segment(leaf),
                        globs: vec![format!("{full}/**")],
                        summary_hint: context_hints.get(&slugify(leaf)).cloned(),
                        layer_hint: None,
                        is_utility: false,
                    }
                })
                .collect();
        }
    }

    vec![CandidateDomainSpec {
        id_hint: app_id.to_string(),
        label: title_case_segment(app_root.rsplit('/').next().unwrap_or(app_id)),
        globs: vec![format!("{app_root}/**")],
        summary_hint: None,
        layer_hint: None,
        is_utility: false,
    }]
}

fn discover_unified_frontend_domains(
    app_root: &str,
    app_id: &str,
    local_files: &[&str],
) -> Vec<CandidateDomainSpec> {
    #[derive(Default)]
    struct FeatureBucket {
        globs: BTreeSet<String>,
        layers_seen: HashSet<&'static str>,
        file_count: usize,
    }

    let mut features: BTreeMap<String, FeatureBucket> = BTreeMap::new();
    let mut shell_globs: BTreeSet<String> = BTreeSet::new();
    let mut plumbing_globs: BTreeSet<String> = BTreeSet::new();
    let mut extra_route_globs: BTreeSet<String> = BTreeSet::new();

    for lf in local_files {
        let segs: Vec<&str> = lf.split('/').collect();
        if segs.len() < 2 {
            continue;
        }
        // Support both root (`components/`, `app/`, `lib/`) and `src/`-prefixed layouts
        let (base_idx, root_kind) = if segs[0] == "src" && segs.len() >= 3 {
            (1usize, segs[1])
        } else {
            (0usize, segs[0])
        };

        let next = segs.get(base_idx + 1).copied().unwrap_or("");
        let next_lower = next.to_ascii_lowercase();
        let has_subdir = segs.len() > base_idx + 2;

        match root_kind {
            "components" => {
                if !has_subdir {
                    shell_globs.insert(format!("{}/*", join_rel(app_root, &segs[..=base_idx].join("/"))));
                    continue;
                }
                let slice_path = join_rel(app_root, &segs[..=base_idx + 1].join("/"));
                if FRONTEND_SHELL_COMPONENT_DIRS.contains(&next_lower.as_str()) {
                    shell_globs.insert(format!("{slice_path}/**"));
                } else {
                    let b = features.entry(slugify(next)).or_default();
                    b.globs.insert(format!("{slice_path}/**"));
                    b.layers_seen.insert("components");
                    b.file_count += 1;
                }
            }
            "lib" => {
                if !has_subdir {
                    plumbing_globs.insert(format!("{}/*", join_rel(app_root, &segs[..=base_idx].join("/"))));
                    continue;
                }
                let slice_path = join_rel(app_root, &segs[..=base_idx + 1].join("/"));
                if FRONTEND_PLUMBING_LIB_DIRS.contains(&next_lower.as_str()) {
                    plumbing_globs.insert(format!("{slice_path}/**"));
                } else {
                    let b = features.entry(slugify(next)).or_default();
                    b.globs.insert(format!("{slice_path}/**"));
                    b.layers_seen.insert("lib");
                    b.file_count += 1;
                }
            }
            "app" | "pages" | "routes" => {
                if !has_subdir {
                    extra_route_globs.insert(format!("{}/*", join_rel(app_root, &segs[..=base_idx].join("/"))));
                    continue;
                }
                // Unwrap Next.js route groups like `app/(app)/catalog/...`
                let (feat_idx, feat_seg) = if next.starts_with('(') && next.ends_with(')') {
                    if segs.len() > base_idx + 3 {
                        (base_idx + 2, segs[base_idx + 2])
                    } else {
                        // File directly inside route group `app/(site)/page.tsx`
                        let grp = next.trim_matches(|c| c == '(' || c == ')');
                        let slice_path = join_rel(app_root, &segs[..=base_idx + 1].join("/"));
                        if grp == "help" {
                            let b = features.entry("help".to_string()).or_default();
                            b.globs.insert(format!("{slice_path}/**"));
                            b.layers_seen.insert("routes");
                            b.file_count += 1;
                        } else {
                            extra_route_globs.insert(format!("{slice_path}/**"));
                        }
                        continue;
                    }
                } else {
                    (base_idx + 1, next)
                };

                let feat_lower = feat_seg.to_ascii_lowercase();
                let slice_path = join_rel(app_root, &segs[..=feat_idx].join("/"));
                if feat_seg.starts_with('[')
                    || feat_seg.starts_with('_')
                    || FRONTEND_SKIP_ROUTE_DIRS.contains(&feat_lower.as_str())
                {
                    if feat_lower == "api" {
                        plumbing_globs.insert(format!("{slice_path}/**"));
                    } else {
                        extra_route_globs.insert(format!("{slice_path}/**"));
                    }
                } else {
                    // Map common auth route aliases (`sign-in`, `login`, `register`) into `auth` if `auth` exists later
                    let slug = slugify(feat_seg);
                    let b = features.entry(slug).or_default();
                    b.globs.insert(format!("{slice_path}/**"));
                    b.layers_seen.insert("routes");
                    b.file_count += 1;
                }
            }
            "providers" => {
                let slice_path = join_rel(app_root, &segs[..=base_idx].join("/"));
                shell_globs.insert(format!("{slice_path}/**"));
            }
            "prisma" => {
                let slice_path = join_rel(app_root, &segs[..=base_idx].join("/"));
                plumbing_globs.insert(format!("{slice_path}/**"));
            }
            "design-sync" => {
                let slice_path = join_rel(app_root, &segs[..=base_idx].join("/"));
                let b = features.entry("design-sync".to_string()).or_default();
                b.globs.insert(format!("{slice_path}/**"));
                b.layers_seen.insert("design");
                b.file_count += 1;
            }
            _ => {}
        }
    }

    // Merge closely related sub-slices into their parent feature when parent already exists
    let alias_merges: &[(&str, &str)] = &[
        ("sign-in", "auth"),
        ("sign-up", "auth"),
        ("login", "auth"),
        ("operator-access", "auth"),
        ("operators", "auth"),
        ("campaign-performance", "campaigns"),
    ];
    for (child_slug, parent_slug) in alias_merges {
        if features.contains_key(*parent_slug) {
            if let Some(child) = features.remove(*child_slug) {
                if let Some(parent) = features.get_mut(*parent_slug) {
                    parent.globs.extend(child.globs);
                    parent.layers_seen.extend(child.layers_seen);
                    parent.file_count += child.file_count;
                }
            }
        }
    }

    // Keep substantial real feature domains; fold tiny 1-3 file marketing/route-only leaves into App Pages
    let mut ranked: Vec<(String, FeatureBucket)> = Vec::new();
    let mut minor_page_globs: BTreeSet<String> = extra_route_globs;

    for (slug, bucket) in features {
        let multi_layer = bucket.layers_seen.len() >= 2;
        let has_components_or_lib =
            bucket.layers_seen.contains("components") || bucket.layers_seen.contains("lib") || bucket.layers_seen.contains("design");
        let is_minor_static = matches!(
            slug.as_str(),
            "about" | "contact" | "legal" | "welcome" | "rejoin" | "home"
        ) && bucket.file_count < 25;

        if !is_minor_static && (multi_layer || (has_components_or_lib && bucket.file_count >= 5) || bucket.file_count >= 12) {
            ranked.push((slug, bucket));
        } else {
            minor_page_globs.extend(bucket.globs);
        }
    }

    ranked.sort_by(|a, b| {
        b.1.layers_seen
            .len()
            .cmp(&a.1.layers_seen.len())
            .then_with(|| b.1.file_count.cmp(&a.1.file_count))
            .then_with(|| a.0.cmp(&b.0))
    });

    let max_features = MAX_DOMAINS_PER_APP.saturating_sub(3).min(12);
    if ranked.len() > max_features {
        for (_, overflow) in ranked.drain(max_features..) {
            minor_page_globs.extend(overflow.globs);
        }
    }

    let mut specs: Vec<CandidateDomainSpec> = ranked
        .into_iter()
        .map(|(slug, bucket)| CandidateDomainSpec {
            id_hint: format!("{app_id}-{slug}"),
            label: title_case_segment(&slug),
            globs: bucket.globs.into_iter().collect(),
            summary_hint: None,
            layer_hint: Some("ui".to_string()),
            is_utility: false,
        })
        .collect();

    if !shell_globs.is_empty() {
        specs.push(CandidateDomainSpec {
            id_hint: format!("{app_id}-ui-shell"),
            label: "UI & App Shell".to_string(),
            globs: shell_globs.into_iter().collect(),
            summary_hint: None,
            layer_hint: Some("ui".to_string()),
            is_utility: true,
        });
    }
    if !plumbing_globs.is_empty() {
        let has_db = plumbing_globs
            .iter()
            .any(|g| g.contains("/database") || g.contains("/prisma"));
        specs.push(CandidateDomainSpec {
            id_hint: format!("{app_id}-api-lib"),
            label: if has_db {
                "API & Data Client".to_string()
            } else {
                "API & Core Lib".to_string()
            },
            globs: plumbing_globs.into_iter().collect(),
            summary_hint: None,
            layer_hint: Some(if has_db { "data" } else { "api" }.to_string()),
            is_utility: true,
        });
    }
    if !minor_page_globs.is_empty() {
        specs.push(CandidateDomainSpec {
            id_hint: format!("{app_id}-pages"),
            label: "Site & Route Pages".to_string(),
            globs: minor_page_globs.into_iter().collect(),
            summary_hint: None,
            layer_hint: Some("ui".to_string()),
            is_utility: true,
        });
    }

    specs
}

// ============================================================================
// Single-Repo (Non-Monorepo) Prefix Discovery
// ============================================================================

fn infer_single_repo_domain_prefixes(files: &[String]) -> Vec<(String, String)> {
    let mut top_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut sub_counts: HashMap<String, BTreeMap<String, usize>> = HashMap::new();

    for f in files {
        let segs: Vec<&str> = f.split('/').collect();
        if segs.len() == 1 {
            continue;
        }
        let top = segs[0].to_string();
        *top_counts.entry(top.clone()).or_insert(0) += 1;
        for depth in 1..segs.len().min(4) {
            let parent = segs[..depth].join("/");
            let child = segs[..=depth].join("/");
            *sub_counts
                .entry(parent)
                .or_default()
                .entry(child)
                .or_insert(0) += 1;
        }
    }

    let mut prefixes: Vec<(String, String)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut add_prefix = |prefix: String, label: String| {
        if seen.insert(prefix.clone()) {
            prefixes.push((prefix, label));
        }
    };

    for (top, count) in &top_counts {
        if *count == 0 {
            continue;
        }
        let top_lower = top.to_ascii_lowercase();

        if MONOREPO_CONTAINERS.contains(&top_lower.as_str()) {
            if let Some(children) = sub_counts.get(top) {
                let substantial: Vec<_> = children.iter().filter(|(_, c)| **c >= 1).collect();
                if substantial.len() >= 2 && substantial.len() <= 10 {
                    for (child, _) in substantial {
                        let leaf = child.rsplit('/').next().unwrap_or(child);
                        add_prefix(child.clone(), title_case_segment(leaf));
                    }
                    continue;
                }
            }
        }

        if top == ".agents" {
            if let Some(children) = sub_counts.get(top) {
                if children.contains_key(".agents/skills") {
                    add_prefix(".agents/skills".to_string(), "Agent Skills".to_string());
                    continue;
                }
            }
        }

        if matches!(top_lower.as_str(), "backend" | "server" | "frontend" | "client" | "web") {
            let src_key = format!("{top}/src");
            if let Some(children) = sub_counts.get(&src_key) {
                let mut expanded = 0;
                for (child, c) in children {
                    let leaf = child.rsplit('/').next().unwrap_or(child);
                    if leaf == "bin" || *c == 0 {
                        continue;
                    }
                    if *c >= 2
                        || matches!(
                            leaf,
                            "http"
                                | "mcp"
                                | "coordination"
                                | "workspace"
                                | "runtime"
                                | "integrations"
                                | "sessions"
                        )
                    {
                        let label = if top_lower == "backend" {
                            format!("Backend · {}", title_case_segment(leaf))
                        } else {
                            title_case_segment(leaf)
                        };
                        add_prefix(child.clone(), label);
                        expanded += 1;
                    }
                }
                if expanded > 0 {
                    add_prefix(
                        src_key,
                        if top_lower == "backend" {
                            "Backend Core & DB".to_string()
                        } else {
                            format!("{} Core", title_case_segment(top))
                        },
                    );
                    continue;
                }
            }
        }

        if top_lower == "src" {
            let lib_key = "src/lib".to_string();
            let comp_key = "src/lib/components".to_string();
            if let Some(lib_children) = sub_counts.get(&lib_key) {
                let mut expanded = false;
                if let Some(comp_children) = sub_counts.get(&comp_key) {
                    for (child, c) in comp_children {
                        let leaf = child.rsplit('/').next().unwrap_or(child);
                        if *c >= 3 && !matches!(leaf, "ui" | "shell" | "drawer" | "message") {
                            let label = match leaf {
                                "orchestrator" => "Orchestrator UI".to_string(),
                                "swarm" => "Swarm UI".to_string(),
                                "settings" => "Settings UI".to_string(),
                                _ => title_case_segment(leaf),
                            };
                            add_prefix(child.clone(), label);
                        }
                    }
                    add_prefix(comp_key.clone(), "UI Components".to_string());
                    expanded = true;
                }
                for (child, c) in lib_children {
                    if child == &comp_key || *c < 2 {
                        continue;
                    }
                    let leaf = child.rsplit('/').next().unwrap_or(child);
                    add_prefix(child.clone(), title_case_segment(leaf));
                    expanded = true;
                }
                if expanded {
                    add_prefix(lib_key, "Frontend Lib & Helpers".to_string());
                    continue;
                }
            }
            if let Some(src_children) = sub_counts.get(top) {
                let substantial: Vec<_> = src_children.iter().filter(|(_, c)| **c >= 2).collect();
                if substantial.len() >= 2 {
                    for (child, _) in substantial {
                        let leaf = child.rsplit('/').next().unwrap_or(child);
                        add_prefix(child.clone(), title_case_segment(leaf));
                    }
                    continue;
                }
            }
        }

        if *count >= 1 {
            add_prefix(top.clone(), title_case_segment(top));
        }
    }

    if prefixes.is_empty() && !files.is_empty() {
        prefixes.push((String::new(), "Root Workspace".to_string()));
    }

    prefixes
}

// ============================================================================
// Real Static Import Edge Inference
// ============================================================================

fn posix_normalize_join(dir: &str, rel_spec: &str) -> String {
    let mut stack: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for part in rel_spec.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            other => stack.push(other),
        }
    }
    stack.join("/")
}

fn extract_import_specifiers(raw: &str, ext: &str) -> Vec<String> {
    let mut specs = Vec::new();
    match ext {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "svelte" | "vue" => {
            for line in raw.lines().take(90) {
                let trimmed = line.trim();
                // Look for `from '...'` / `from "..."` / `import('...')` / `require('...')`
                for marker in ["from '", "from \"", "import('", "import(\"", "require('", "require(\""] {
                    let mut search = trimmed;
                    while let Some(idx) = search.find(marker) {
                        let quote = marker.as_bytes()[marker.len() - 1] as char;
                        let after = &search[idx + marker.len()..];
                        if let Some(end) = after.find(quote) {
                            let spec = after[..end].trim();
                            if !spec.is_empty() {
                                specs.push(spec.to_string());
                            }
                            search = &after[end + 1..];
                        } else {
                            break;
                        }
                    }
                }
            }
        }
        "rs" => {
            for line in raw.lines().take(70) {
                let trimmed = line.trim();
                if let Some(idx) = trimmed.find("crate::") {
                    let after = &trimmed[idx + 7..];
                    let seg: String = after
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !seg.is_empty() {
                        specs.push(format!("crate::{seg}"));
                    }
                }
            }
        }
        "py" => {
            for line in raw.lines().take(70) {
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix("from ") {
                    if let Some((module, _)) = rest.split_once(" import ") {
                        specs.push(format!("py::{}", module.trim()));
                    }
                }
            }
        }
        _ => {}
    }
    specs
}

fn infer_edges(
    root: &Path,
    domains: &[RepoDomainNode],
    files_by_domain: &HashMap<String, Vec<String>>,
    utility_domain_ids: &HashSet<String>,
    pkg_name_to_domain_id: &HashMap<String, String>,
    is_monorepo: bool,
) -> Vec<RepoDomainEdge> {
    let mut edges: Vec<RepoDomainEdge> = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    // Map each domain ID to its app_id for intra-app preference
    let app_by_domain: HashMap<&str, Option<&str>> = domains
        .iter()
        .map(|d| (d.id.as_str(), d.app_id.as_deref()))
        .collect();

    for d in domains {
        let Some(d_files) = files_by_domain.get(&d.id) else {
            continue;
        };
        // Prefer production code files over tests/fixtures when scanning imports
        let mut prod_files: Vec<&String> = d_files
            .iter()
            .filter(|f| is_code_file(f) && !is_test_or_fixture_file(f))
            .collect();
        if prod_files.is_empty() {
            prod_files = d_files.iter().filter(|f| is_code_file(f)).collect();
        }

        let mut ref_counts: HashMap<&str, usize> = HashMap::new();
        for rel in prod_files.into_iter().take(40) {
            let ext = Path::new(rel)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("");
            let Ok(raw) = fs::read_to_string(root.join(rel)) else {
                continue;
            };
            let file_dir = rel.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
            let specs = extract_import_specifiers(&raw, ext);

            for spec in specs {
                if spec.starts_with('.') {
                    let base = posix_normalize_join(file_dir, &spec);
                    let candidates = [
                        base.clone(),
                        format!("{base}.ts"),
                        format!("{base}/index.ts"),
                        format!("{base}.tsx"),
                        format!("{base}.svelte"),
                    ];
                    for cand in &candidates {
                        if let Some(target_id) = match_path_to_domain(domains, cand) {
                            if target_id != d.id.as_str() {
                                *ref_counts.entry(target_id).or_insert(0) += 1;
                            }
                            break;
                        }
                    }
                } else if let Some(rust_mod) = spec.strip_prefix("crate::") {
                    // Find crate src root for this file (e.g. `backend/src`)
                    if let Some(src_pos) = rel.find("/src/") {
                        let crate_src = &rel[..src_pos + 4];
                        let cand = format!("{crate_src}/{rust_mod}/mod.rs");
                        if let Some(target_id) = match_path_to_domain(domains, &cand) {
                            if target_id != d.id.as_str() {
                                *ref_counts.entry(target_id).or_insert(0) += 1;
                            }
                        }
                    }
                } else if let Some(py_mod) = spec.strip_prefix("py::") {
                    let top_mod = py_mod.trim_start_matches('.').split('.').next().unwrap_or("");
                    if !top_mod.is_empty() {
                        if let Some(src_pos) = rel.find("/src/") {
                            let src_root = &rel[..src_pos + 4];
                            let cand = format!("{src_root}/{top_mod}/__init__.py");
                            if let Some(target_id) = match_path_to_domain(domains, &cand) {
                                if target_id != d.id.as_str() {
                                    *ref_counts.entry(target_id).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                } else if let Some(target_id) = pkg_name_to_domain_id.get(&spec) {
                    if target_id.as_str() != d.id.as_str() {
                        *ref_counts.entry(target_id.as_str()).or_insert(0) += 1;
                    }
                } else if spec.starts_with("@/") || spec.starts_with("~/") {
                    // App-local alias `@/components/...` or `@/lib/...`
                    let alias_tail = &spec[2..];
                    // Infer app prefix from current file
                    let app_prefix = d
                        .globs
                        .first()
                        .and_then(|g| {
                            let segs: Vec<&str> = g.split('/').collect();
                            if segs.len() >= 2 && matches!(segs[0], "apps" | "packages" | "services") {
                                Some(format!("{}/{}", segs[0], segs[1]))
                            } else {
                                None
                            }
                        })
                        .unwrap_or_default();
                    let cand = if app_prefix.is_empty() {
                        alias_tail.to_string()
                    } else {
                        format!("{app_prefix}/{alias_tail}")
                    };
                    if let Some(target_id) = match_path_to_domain(domains, &cand) {
                        if target_id != d.id.as_str() {
                            *ref_counts.entry(target_id).or_insert(0) += 1;
                        }
                    }
                }
            }
        }

        let src_app = app_by_domain.get(d.id.as_str()).copied().flatten();
        let mut business_targets: Vec<(&str, usize)> = Vec::new();
        let mut utility_targets: Vec<(&str, usize)> = Vec::new();

        for (target_id, count) in ref_counts {
            // In monorepo mode, keep domain edges intra-app (cross-app relationships live on app_edges!)
            let tgt_app = app_by_domain.get(target_id).copied().flatten();
            if is_monorepo && src_app.is_some() && tgt_app.is_some() && src_app != tgt_app {
                continue;
            }
            if utility_domain_ids.contains(target_id) {
                utility_targets.push((target_id, count));
            } else {
                business_targets.push((target_id, count));
            }
        }

        business_targets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        utility_targets.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));

        let max_out = if d.label.eq_ignore_ascii_case("flows") || d.id.ends_with("-flows") {
            5
        } else {
            3
        };

        let mut picked: Vec<&str> = business_targets
            .into_iter()
            .take(max_out)
            .map(|(id, _)| id)
            .collect();

        // Only link to utility/platform domains if the domain has no business-domain outgoing edges
        if picked.is_empty() {
            picked.extend(utility_targets.into_iter().take(1).map(|(id, _)| id));
        }

        for target_id in picked {
            if seen.insert((d.id.clone(), target_id.to_string())) {
                edges.push(RepoDomainEdge {
                    from: d.id.clone(),
                    to: target_id.to_string(),
                    label: "imports".to_string(),
                    kind: "dependency".to_string(),
                });
            }
        }
    }

    // Only add a gentle fallback layer-flow edge for single-repo projects that had zero static edges
    if !is_monorepo && edges.is_empty() && domains.len() >= 2 {
        let layer_order = ["ui", "api", "core", "data"];
        let mut by_layer: HashMap<&str, Vec<&str>> = HashMap::new();
        for d in domains {
            if matches!(d.layer.as_str(), "ui" | "api" | "core" | "data") {
                by_layer.entry(d.layer.as_str()).or_default().push(d.id.as_str());
            }
        }
        for pair in layer_order.windows(2) {
            if let (Some(f_list), Some(t_list)) = (by_layer.get(pair[0]), by_layer.get(pair[1])) {
                if let (Some(f0), Some(t0)) = (f_list.first(), t_list.first()) {
                    if f0 != t0 && seen.insert(((*f0).to_string(), (*t0).to_string())) {
                        edges.push(RepoDomainEdge {
                            from: (*f0).to_string(),
                            to: (*t0).to_string(),
                            label: "flow".to_string(),
                            kind: "data_flow".to_string(),
                        });
                    }
                }
            }
        }
    }

    edges.truncate(if is_monorepo { 80 } else { 24 });
    edges
}

#[derive(Default)]
struct DomainGitStats {
    personal_commits_30d: u32,
    total_commits_30d: u32,
    last_touched_at: Option<String>,
}

fn collect_git_domain_stats(
    root: &Path,
    domains: &[RepoDomainNode],
) -> HashMap<String, DomainGitStats> {
    let mut stats: HashMap<String, DomainGitStats> = HashMap::new();
    if !root.join(".git").exists() {
        return stats;
    }

    let user_email = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["config", "user.email"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "log",
            "--since=30 days ago",
            "-n",
            "150",
            "--name-only",
            "--format=COMMIT|%aE|%aI",
        ])
        .output()
    else {
        return stats;
    };
    if !output.status.success() {
        return stats;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut cur_is_personal = false;
    let mut cur_date: Option<String> = None;
    let mut cur_commit_domains: HashSet<String> = HashSet::new();
    let mut distinct_authors: HashSet<String> = HashSet::new();

    let flush_commit = |commit_domains: &mut HashSet<String>,
                        is_personal: bool,
                        date: &Option<String>,
                        stats: &mut HashMap<String, DomainGitStats>| {
        for did in commit_domains.drain() {
            let entry = stats.entry(did).or_default();
            entry.total_commits_30d += 1;
            if is_personal {
                entry.personal_commits_30d += 1;
            }
            if entry.last_touched_at.is_none() {
                entry.last_touched_at = date.clone();
            }
        }
    };

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("COMMIT|") {
            flush_commit(&mut cur_commit_domains, cur_is_personal, &cur_date, &mut stats);
            let mut parts = rest.splitn(2, '|');
            let email = parts.next().unwrap_or("").trim().to_ascii_lowercase();
            let date = parts
                .next()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if !email.is_empty() {
                distinct_authors.insert(email.clone());
            }
            cur_is_personal = user_email
                .as_deref()
                .map(|ue| !email.is_empty() && ue == email)
                .unwrap_or(true);
            cur_date = date;
        } else if let Some(did) = match_path_to_domain(domains, trimmed) {
            cur_commit_domains.insert(did.to_string());
        }
    }
    flush_commit(&mut cur_commit_domains, cur_is_personal, &cur_date, &mut stats);

    if distinct_authors.len() == 1 && stats.values().all(|s| s.personal_commits_30d == 0) {
        for entry in stats.values_mut() {
            entry.personal_commits_30d = entry.total_commits_30d;
        }
    }

    stats
}

fn compute_structural_hash(
    domains: &[RepoDomainNode],
    apps: &[RepoAppNode],
    total_files: usize,
    config_raw: Option<&str>,
) -> String {
    let mut payload = String::new();
    payload.push_str(&format!("v:{CURRENT_INDEXER_VERSION}|files:{total_files}\n"));
    for a in apps {
        payload.push_str(&format!("app:{}|{}|{}\n", a.id, a.kind, a.file_count));
    }
    for d in domains {
        payload.push_str(&format!(
            "{}|{}|{}|{}|{}\n",
            d.id,
            d.app_id.as_deref().unwrap_or(""),
            d.file_count,
            d.globs.join(","),
            d.entry_points.join(",")
        ));
    }
    if let Some(cfg) = config_raw {
        payload.push_str("cfg:");
        payload.push_str(cfg);
    }
    let hash = digest(&SHA256, payload.as_bytes());
    hash.as_ref()
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

fn build_monorepo_index_parts(
    repo_path: &Path,
    files: &[String],
    workspaces: Vec<DiscoveredWorkspace>,
) -> (
    Vec<RepoAppNode>,
    Vec<RepoAppEdge>,
    Vec<RepoDomainNode>,
    HashMap<String, Vec<String>>,
    HashSet<String>,
    HashMap<String, String>,
) {
    let context_hints = extract_context_map_hints(repo_path);

    let mut primary_apps: Vec<&DiscoveredWorkspace> = Vec::new();
    let mut package_ws: Vec<&DiscoveredWorkspace> = Vec::new();
    let mut infra_ws: Vec<&DiscoveredWorkspace> = Vec::new();
    let mut tooling_ws: Vec<&DiscoveredWorkspace> = Vec::new();

    for ws in &workspaces {
        if is_infra_workspace(ws) {
            infra_ws.push(ws);
        } else if is_package_workspace(ws) {
            package_ws.push(ws);
        } else if is_support_app_name(&ws.leaf) {
            tooling_ws.push(ws);
        } else {
            // Large apps (>= 55 files) or apps with clear multi-domain src/app structure are primary
            let has_internal_structure = repo_path.join(&ws.rel_path).join("src").is_dir()
                || repo_path.join(&ws.rel_path).join("components").is_dir()
                || repo_path.join(&ws.rel_path).join("app").is_dir();
            if ws.files.len() >= 55 || (has_internal_structure && ws.files.len() >= 12) {
                primary_apps.push(ws);
            } else {
                tooling_ws.push(ws);
            }
        }
    }

    // Safety net: if all apps were small (e.g. small monorepo or fixture), promote non-support apps to primary
    if primary_apps.is_empty() {
        let mut promoted = Vec::new();
        let mut remaining_tooling = Vec::new();
        for ws in tooling_ws {
            if !is_support_app_name(&ws.leaf) {
                promoted.push(ws);
            } else {
                remaining_tooling.push(ws);
            }
        }
        primary_apps = promoted;
        tooling_ws = remaining_tooling;
    }

    primary_apps.sort_by(|a, b| b.files.len().cmp(&a.files.len()).then_with(|| a.leaf.cmp(&b.leaf)));

    let mut apps: Vec<RepoAppNode> = Vec::new();
    let mut raw_nodes: Vec<(CandidateDomainSpec, Option<String>)> = Vec::new();
    let mut pkg_name_to_app_id: HashMap<String, String> = HashMap::new();
    let mut pkg_name_to_domain_id: HashMap<String, String> = HashMap::new();

    // 1. Primary apps: each gets its own spatial app container & expanded internal domains
    for ws in &primary_apps {
        let app_id = format!("app-{}", slugify(&ws.leaf));
        pkg_name_to_app_id.insert(ws.pkg_name.clone(), app_id.clone());
        pkg_name_to_app_id.insert(ws.leaf.clone(), app_id.clone());

        let specs = discover_app_domains(
            repo_path,
            &ws.rel_path,
            &app_id,
            &ws.files,
            ws.runtime.as_deref(),
            &context_hints,
        );
        let summary = ws.description.clone().unwrap_or_else(|| {
            let rt = ws.runtime.as_deref().unwrap_or("Application");
            format!("{rt} workspace at {}", ws.rel_path)
        });
        apps.push(RepoAppNode {
            id: app_id.clone(),
            label: title_case_segment(&ws.leaf),
            root_path: ws.rel_path.clone(),
            kind: "app".to_string(),
            summary,
            runtime: ws.runtime.clone(),
            file_count: ws.files.len(),
            primary: true,
        });
        for spec in specs {
            raw_nodes.push((spec, Some(app_id.clone())));
        }
    }

    // 2. Shared Packages group
    if !package_ws.is_empty() {
        let app_id = "app-packages".to_string();
        let total_pkg_files: usize = package_ws.iter().map(|w| w.files.len()).sum();
        apps.push(RepoAppNode {
            id: app_id.clone(),
            label: "Shared Packages".to_string(),
            root_path: "packages".to_string(),
            kind: "package_group".to_string(),
            summary: format!("{} shared internal libraries & configs", package_ws.len()),
            runtime: None,
            file_count: total_pkg_files,
            primary: false,
        });
        let mut sorted_pkgs = package_ws.clone();
        sorted_pkgs.sort_by(|a, b| b.files.len().cmp(&a.files.len()).then_with(|| a.leaf.cmp(&b.leaf)));
        for ws in sorted_pkgs.into_iter().take(14) {
            pkg_name_to_app_id.insert(ws.pkg_name.clone(), app_id.clone());
            pkg_name_to_app_id.insert(ws.leaf.clone(), app_id.clone());
            let dom_id = slugify(&format!("pkg-{}", ws.leaf));
            pkg_name_to_domain_id.insert(ws.pkg_name.clone(), dom_id.clone());
            raw_nodes.push((
                CandidateDomainSpec {
                    id_hint: dom_id,
                    label: title_case_segment(&ws.leaf),
                    globs: vec![format!("{}/**", ws.rel_path)],
                    summary_hint: ws.description.clone(),
                    layer_hint: None,
                    is_utility: false,
                },
                Some(app_id.clone()),
            ));
        }
    }

    // 3. Infrastructure group
    if !infra_ws.is_empty() {
        let app_id = "app-infrastructure".to_string();
        let total_infra_files: usize = infra_ws.iter().map(|w| w.files.len()).sum();
        let rt = infra_ws.iter().find_map(|w| w.runtime.clone());
        apps.push(RepoAppNode {
            id: app_id.clone(),
            label: "Infrastructure".to_string(),
            root_path: infra_ws[0].container.clone(),
            kind: "infra".to_string(),
            summary: format!("{} cloud & deployment stacks", infra_ws.len()),
            runtime: rt,
            file_count: total_infra_files,
            primary: false,
        });
        for ws in &infra_ws {
            pkg_name_to_app_id.insert(ws.pkg_name.clone(), app_id.clone());
            raw_nodes.push((
                CandidateDomainSpec {
                    id_hint: format!("infra-{}", ws.leaf),
                    label: title_case_segment(&ws.leaf),
                    globs: vec![format!("{}/**", ws.rel_path)],
                    summary_hint: ws.description.clone(),
                    layer_hint: Some("infra".to_string()),
                    is_utility: false,
                },
                Some(app_id.clone()),
            ));
        }
    }

    // 4. Support apps + meaningful workspace tooling/docs (`e2e`, `mcp`, `public-docs`, `docs/`, `.agents/skills`, `scripts/`)
    let mut tooling_specs: Vec<CandidateDomainSpec> = Vec::new();
    let mut tooling_file_count = 0usize;
    let tooling_app_id = "app-tooling".to_string();

    for ws in &tooling_ws {
        pkg_name_to_app_id.insert(ws.pkg_name.clone(), tooling_app_id.clone());
        pkg_name_to_app_id.insert(ws.leaf.clone(), tooling_app_id.clone());
        tooling_file_count += ws.files.len();
        tooling_specs.push(CandidateDomainSpec {
            id_hint: format!("tooling-{}", ws.leaf),
            label: title_case_segment(&ws.leaf),
            globs: vec![format!("{}/**", ws.rel_path)],
            summary_hint: ws.description.clone(),
            layer_hint: None,
            is_utility: false,
        });
    }

    // Add substantial repo-level docs/skills/scripts if present (outside workspace dirs)
    let ws_prefixes: Vec<String> = workspaces.iter().map(|w| format!("{}/", w.rel_path)).collect();
    let mut extra_root_dirs: BTreeMap<String, usize> = BTreeMap::new();
    for f in files {
        if ws_prefixes.iter().any(|p| f.starts_with(p)) {
            continue;
        }
        if let Some((top, rest)) = f.split_once('/') {
            let key = if top == ".agents" && rest.starts_with("skills/") {
                ".agents/skills".to_string()
            } else {
                top.to_string()
            };
            *extra_root_dirs.entry(key).or_insert(0) += 1;
        }
    }
    for (dir, cnt) in extra_root_dirs {
        let lower = dir.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "docs" | ".agents/skills" | "scripts" | ".github"
        ) && cnt >= 3
        {
            tooling_file_count += cnt;
            let label = if lower == ".agents/skills" {
                "Agent Skills".to_string()
            } else if lower == ".github" {
                "CI & Workflows".to_string()
            } else {
                title_case_segment(&dir)
            };
            let layer = if lower == "docs" {
                "docs"
            } else if lower == ".github" {
                "infra"
            } else {
                "tools"
            };
            tooling_specs.push(CandidateDomainSpec {
                id_hint: format!("workspace-{}", slugify(&dir)),
                label,
                globs: vec![format!("{dir}/**")],
                summary_hint: None,
                layer_hint: Some(layer.to_string()),
                is_utility: false,
            });
        }
    }

    if !tooling_specs.is_empty() {
        apps.push(RepoAppNode {
            id: tooling_app_id.clone(),
            label: "Tooling & Support Apps".to_string(),
            root_path: ".".to_string(),
            kind: "tooling".to_string(),
            summary: format!("{} support apps, docs & workspace tooling", tooling_specs.len()),
            runtime: None,
            file_count: tooling_file_count,
            primary: false,
        });
        for spec in tooling_specs {
            raw_nodes.push((spec, Some(tooling_app_id.clone())));
        }
    }

    // Build deduplicated RepoDomainNodes and assign files
    let mut used_ids: HashSet<String> = HashSet::new();
    let mut utility_domain_ids: HashSet<String> = HashSet::new();
    let mut probe_nodes: Vec<(CandidateDomainSpec, RepoDomainNode)> = Vec::new();

    for (spec, app_id) in raw_nodes {
        let base_id = slugify(&spec.id_hint);
        let mut id = base_id.clone();
        let mut n = 2;
        while !used_ids.insert(id.clone()) {
            id = format!("{base_id}-{n}");
            n += 1;
        }
        if spec.is_utility {
            utility_domain_ids.insert(id.clone());
        }
        let node = RepoDomainNode {
            id,
            label: spec.label.clone(),
            layer: spec.layer_hint.clone().unwrap_or_else(|| "core".to_string()),
            summary: spec.summary_hint.clone().unwrap_or_default(),
            globs: spec.globs.clone(),
            entry_points: Vec::new(),
            submodules: Vec::new(),
            contracts: Vec::new(),
            file_count: 0,
            personal_commits_30d: 0,
            total_commits_30d: 0,
            last_touched_at: None,
            app_id,
        };
        probe_nodes.push((spec, node));
    }

    let match_list: Vec<RepoDomainNode> = probe_nodes.iter().map(|(_, n)| n.clone()).collect();
    let mut files_by_domain: HashMap<String, Vec<String>> = HashMap::new();
    for f in files {
        if let Some(did) = match_path_to_domain(&match_list, f) {
            files_by_domain
                .entry(did.to_string())
                .or_default()
                .push(f.clone());
        }
    }

    let mut domains: Vec<RepoDomainNode> = Vec::new();
    for (spec, mut node) in probe_nodes {
        let d_files = files_by_domain.get(&node.id).cloned().unwrap_or_default();
        if d_files.is_empty() {
            continue;
        }
        node.file_count = d_files.len();
        let primary_prefix = node
            .globs
            .first()
            .map(|g| g.trim_end_matches("/**").trim_end_matches("/*"))
            .unwrap_or("");
        if spec.layer_hint.is_none() {
            node.layer = infer_layer(primary_prefix, &d_files);
        }
        node.entry_points = pick_entry_points(&d_files, 4);
        node.submodules = collect_submodules_for_globs(&node.globs, &d_files);
        node.contracts = infer_domain_contracts(repo_path, &d_files, 6);
        if node.summary.trim().is_empty() {
            node.summary = extract_domain_doc_summary(repo_path, primary_prefix).unwrap_or_else(
                || {
                    synthesize_domain_summary(
                        &node.label,
                        &node.layer,
                        &d_files,
                        &node.entry_points,
                        &node.submodules,
                    )
                },
            );
        }
        domains.push(node);
    }

    // Derive real app-to-app edges from workspace dependencies
    let mut app_edge_labels: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for ws in &workspaces {
        let Some(from_app_id) = pkg_name_to_app_id.get(&ws.pkg_name) else {
            continue;
        };
        for dep in &ws.workspace_deps {
            if let Some(to_app_id) = pkg_name_to_app_id.get(dep) {
                if from_app_id != to_app_id {
                    app_edge_labels
                        .entry((from_app_id.clone(), to_app_id.clone()))
                        .or_default()
                        .push(dep.clone());
                }
            }
        }
    }

    let valid_app_ids: HashSet<&str> = apps.iter().map(|a| a.id.as_str()).collect();
    let mut app_edges: Vec<RepoAppEdge> = Vec::new();
    for ((from, to), mut dep_names) in app_edge_labels {
        if !valid_app_ids.contains(from.as_str()) || !valid_app_ids.contains(to.as_str()) {
            continue;
        }
        dep_names.sort();
        dep_names.dedup();
        let label = if dep_names.len() == 1 {
            format!("uses {}", dep_names[0])
        } else if dep_names.len() <= 2 {
            format!("uses {}", dep_names.join(", "))
        } else {
            format!("uses {} (+{})", dep_names[0], dep_names.len() - 1)
        };
        app_edges.push(RepoAppEdge {
            from,
            to,
            label,
            kind: "dependency".to_string(),
        });
    }

    // Keep only apps that actually own at least one domain
    let populated_apps: HashSet<&str> = domains
        .iter()
        .filter_map(|d| d.app_id.as_deref())
        .collect();
    apps.retain(|a| populated_apps.contains(a.id.as_str()));

    (
        apps,
        app_edges,
        domains,
        files_by_domain,
        utility_domain_ids,
        pkg_name_to_domain_id,
    )
}

/// Build a full `ProjectRepoIndex` for a repository path on disk.
/// Supports `.roger/domains.json` overrides, monorepo workspace/app detection,
/// architecture-aware internal domain discovery, real static import edges, and 30-day git ownership.
pub fn build_repo_index(
    project_id: &str,
    repo_name: &str,
    repo_path: &Path,
) -> Result<ProjectRepoIndex, String> {
    if !repo_path.is_dir() {
        return Err(format!(
            "Repository directory does not exist: {}",
            repo_path.display()
        ));
    }

    let files = collect_repo_files(repo_path);
    let total_files = files.len();

    let override_path = repo_path.join(".roger").join("domains.json");
    let config_raw = fs::read_to_string(&override_path).ok();
    let parsed_override = config_raw
        .as_deref()
        .and_then(|raw| serde_json::from_str::<DomainsConfigFile>(raw).ok())
        .filter(|cfg| !cfg.domains.is_empty());

    let mut domains: Vec<RepoDomainNode> = Vec::new();
    let mut files_by_domain: HashMap<String, Vec<String>> = HashMap::new();
    let mut edges: Vec<RepoDomainEdge> = Vec::new();
    let mut apps: Vec<RepoAppNode> = Vec::new();
    let mut app_edges: Vec<RepoAppEdge> = Vec::new();
    let mut is_monorepo = false;
    let source: String;
    let override_arch_summary: Option<String>;

    if let Some(cfg) = parsed_override {
        source = "config".to_string();
        override_arch_summary = cfg.architecture_summary;

        let mut temp_nodes: Vec<RepoDomainNode> = cfg
            .domains
            .into_iter()
            .map(|entry| {
                let id = slugify(&entry.id);
                let globs = if entry.globs.is_empty() {
                    vec![format!("{}/**", entry.id.trim_matches('/'))]
                } else {
                    entry.globs
                };
                RepoDomainNode {
                    id,
                    label: entry.label,
                    layer: entry.layer.unwrap_or_else(|| "core".to_string()),
                    summary: entry.summary.unwrap_or_default(),
                    globs,
                    entry_points: entry.entry_points,
                    submodules: Vec::new(),
                    contracts: sanitize_contracts(&entry.contracts, 8),
                    file_count: 0,
                    personal_commits_30d: 0,
                    total_commits_30d: 0,
                    last_touched_at: None,
                    app_id: entry.app_id,
                }
            })
            .collect();

        for f in &files {
            if let Some(did) = match_path_to_domain(&temp_nodes, f) {
                files_by_domain
                    .entry(did.to_string())
                    .or_default()
                    .push(f.clone());
            }
        }

        for node in &mut temp_nodes {
            let d_files = files_by_domain.get(&node.id).cloned().unwrap_or_default();
            node.file_count = d_files.len();
            if node.entry_points.is_empty() {
                node.entry_points = pick_entry_points(&d_files, 4);
            }
            let primary_prefix = node
                .globs
                .first()
                .map(|g| g.trim_end_matches("/**").trim_end_matches("/*"))
                .unwrap_or("");
            node.submodules = collect_submodules_for_globs(&node.globs, &d_files);
            if node.contracts.is_empty() {
                node.contracts = infer_domain_contracts(repo_path, &d_files, 6);
            }
            if node.summary.trim().is_empty() {
                node.summary =
                    extract_domain_doc_summary(repo_path, primary_prefix).unwrap_or_else(|| {
                        synthesize_domain_summary(
                            &node.label,
                            &node.layer,
                            &d_files,
                            &node.entry_points,
                            &node.submodules,
                        )
                    });
            }
        }

        domains = temp_nodes;
        for e in cfg.edges {
            edges.push(RepoDomainEdge {
                from: slugify(&e.from),
                to: slugify(&e.to),
                label: e.label,
                kind: e.kind.unwrap_or_else(default_edge_kind),
            });
        }
        if edges.is_empty() {
            edges = infer_edges(
                repo_path,
                &domains,
                &files_by_domain,
                &HashSet::new(),
                &HashMap::new(),
                false,
            );
        }
    } else if let Some(workspaces) = detect_monorepo_workspaces(repo_path, &files) {
        source = "inferred".to_string();
        override_arch_summary = None;
        is_monorepo = true;

        let (
            built_apps,
            built_app_edges,
            mut built_domains,
            built_files_by_domain,
            utility_ids,
            pkg_to_dom,
        ) = build_monorepo_index_parts(repo_path, &files, workspaces);

        built_domains.truncate(MAX_MONOREPO_DOMAINS);
        apps = built_apps;
        app_edges = built_app_edges;
        domains = built_domains;
        files_by_domain = built_files_by_domain;

        edges = infer_edges(
            repo_path,
            &domains,
            &files_by_domain,
            &utility_ids,
            &pkg_to_dom,
            true,
        );
    } else {
        source = "inferred".to_string();
        override_arch_summary = None;

        let prefixes = infer_single_repo_domain_prefixes(&files);
        let mut used_ids: HashSet<String> = HashSet::new();
        let mut raw_nodes: Vec<(String, RepoDomainNode)> = Vec::new();

        for (prefix, label) in prefixes {
            let base_id = if prefix.is_empty() {
                "workspace".to_string()
            } else {
                slugify(&prefix)
            };
            let mut id = base_id.clone();
            let mut n = 2;
            while !used_ids.insert(id.clone()) {
                id = format!("{base_id}-{n}");
                n += 1;
            }
            let glob = if prefix.is_empty() {
                "**".to_string()
            } else {
                format!("{prefix}/**")
            };
            raw_nodes.push((
                prefix,
                RepoDomainNode {
                    id,
                    label,
                    layer: "core".to_string(),
                    summary: String::new(),
                    globs: vec![glob],
                    entry_points: Vec::new(),
                    submodules: Vec::new(),
                    contracts: Vec::new(),
                    file_count: 0,
                    personal_commits_30d: 0,
                    total_commits_30d: 0,
                    last_touched_at: None,
                    app_id: None,
                },
            ));
        }

        let probe_nodes: Vec<RepoDomainNode> = raw_nodes.iter().map(|(_, n)| n.clone()).collect();
        let mut root_files: Vec<String> = Vec::new();
        for f in &files {
            if let Some(did) = match_path_to_domain(&probe_nodes, f) {
                files_by_domain
                    .entry(did.to_string())
                    .or_default()
                    .push(f.clone());
            } else {
                root_files.push(f.clone());
            }
        }

        for (prefix, mut node) in raw_nodes {
            let d_files = files_by_domain.get(&node.id).cloned().unwrap_or_default();
            if d_files.is_empty() {
                continue;
            }
            node.file_count = d_files.len();
            node.layer = infer_layer(&prefix, &d_files);
            node.entry_points = pick_entry_points(&d_files, 4);
            node.submodules = collect_submodules(&prefix, &d_files);
            node.contracts = infer_domain_contracts(repo_path, &d_files, 6);
            node.summary = extract_domain_doc_summary(repo_path, &prefix).unwrap_or_else(|| {
                synthesize_domain_summary(
                    &node.label,
                    &node.layer,
                    &d_files,
                    &node.entry_points,
                    &node.submodules,
                )
            });
            domains.push(node);
        }

        if root_files.len() >= 3 && domains.len() < MAX_SINGLE_REPO_DOMAINS {
            let id = if domains.iter().any(|d| d.id == "config-root") {
                "repo-root".to_string()
            } else {
                "config-root".to_string()
            };
            let entry_points = pick_entry_points(&root_files, 4);
            let globs = root_files.iter().take(12).cloned().collect::<Vec<_>>();
            let summary =
                synthesize_domain_summary("Root Config", "infra", &root_files, &entry_points, &[]);
            files_by_domain.insert(id.clone(), root_files.clone());
            domains.push(RepoDomainNode {
                id,
                label: "Root Config".to_string(),
                layer: "infra".to_string(),
                summary,
                globs,
                entry_points,
                submodules: Vec::new(),
                contracts: Vec::new(),
                file_count: root_files.len(),
                personal_commits_30d: 0,
                total_commits_30d: 0,
                last_touched_at: None,
                app_id: None,
            });
        }

        domains.sort_by(|a, b| {
            b.file_count
                .cmp(&a.file_count)
                .then_with(|| a.label.cmp(&b.label))
        });
        domains.truncate(MAX_SINGLE_REPO_DOMAINS);

        let mut utility_ids = HashSet::new();
        utility_ids.insert("config-root".to_string());
        edges = infer_edges(
            repo_path,
            &domains,
            &files_by_domain,
            &utility_ids,
            &HashMap::new(),
            false,
        );
    }

    // Attach 30-day git ownership & cadence per domain
    let git_stats = collect_git_domain_stats(repo_path, &domains);
    for d in &mut domains {
        if let Some(st) = git_stats.get(&d.id) {
            d.personal_commits_30d = st.personal_commits_30d;
            d.total_commits_30d = st.total_commits_30d;
            d.last_touched_at = st.last_touched_at.clone();
        }
    }

    domains.sort_by(|a, b| {
        b.personal_commits_30d
            .cmp(&a.personal_commits_30d)
            .then_with(|| b.total_commits_30d.cmp(&a.total_commits_30d))
            .then_with(|| b.file_count.cmp(&a.file_count))
            .then_with(|| a.label.cmp(&b.label))
    });

    let valid_ids: BTreeSet<&str> = domains.iter().map(|d| d.id.as_str()).collect();
    edges.retain(|e| {
        e.from != e.to && valid_ids.contains(e.from.as_str()) && valid_ids.contains(e.to.as_str())
    });

    let architecture_summary = override_arch_summary
        .or_else(|| read_manifest_description(repo_path))
        .unwrap_or_else(|| {
            if is_monorepo && !apps.is_empty() {
                let app_labels: Vec<&str> = apps.iter().take(4).map(|a| a.label.as_str()).collect();
                truncate_summary(
                    &format!(
                        "{} monorepo with {} apps/groups and {} domains ({}).",
                        repo_name,
                        apps.len(),
                        domains.len(),
                        app_labels.join(", ")
                    ),
                    180,
                )
            } else {
                let top_labels: Vec<&str> =
                    domains.iter().take(4).map(|d| d.label.as_str()).collect();
                truncate_summary(
                    &format!(
                        "{} repository with {} domains ({}).",
                        repo_name,
                        domains.len(),
                        top_labels.join(", ")
                    ),
                    180,
                )
            }
        });

    let structural_hash =
        compute_structural_hash(&domains, &apps, total_files, config_raw.as_deref());

    Ok(ProjectRepoIndex {
        project_id: project_id.to_string(),
        repo_name: repo_name.to_string(),
        repo_path: repo_path.to_string_lossy().to_string(),
        structural_hash,
        architecture_summary,
        domains,
        edges,
        source,
        total_files,
        indexed_at: now_rfc3339(),
        indexer_version: CURRENT_INDEXER_VERSION,
        is_monorepo,
        apps,
        app_edges,
    })
}

// ============================================================================
// Optional On-Demand AI Refinement Pass
// ============================================================================

#[derive(Debug, Deserialize)]
struct AiRefinementPayload {
    #[serde(default)]
    architecture_summary: Option<String>,
    #[serde(default)]
    apps: Vec<AiAppRefinement>,
    #[serde(default)]
    domains: Vec<AiDomainRefinement>,
    #[serde(default)]
    edges: Vec<AiEdgeRefinement>,
}

#[derive(Debug, Deserialize)]
struct AiAppRefinement {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AiDomainRefinement {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    layer: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    contracts: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct AiEdgeRefinement {
    from: String,
    to: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    kind: Option<String>,
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end > start {
        Some(&trimmed[start..=end])
    } else {
        None
    }
}

fn apply_ai_refinement(mut index: ProjectRepoIndex, payload: AiRefinementPayload) -> ProjectRepoIndex {
    if let Some(summary) = payload
        .architecture_summary
        .map(|s| truncate_summary(&s, 180))
        .filter(|s| s.len() >= 10)
    {
        index.architecture_summary = summary;
    }

    let app_updates: HashMap<String, AiAppRefinement> = payload
        .apps
        .into_iter()
        .map(|a| (a.id.clone(), a))
        .collect();
    for app in &mut index.apps {
        if let Some(upd) = app_updates.get(&app.id) {
            if let Some(lbl) = upd.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                app.label = truncate_summary(lbl, 48);
            }
            if let Some(sum) = upd.summary.as_deref().map(str::trim).filter(|s| s.len() >= 8) {
                app.summary = truncate_summary(sum, 160);
            }
        }
    }

    let valid_layers = ["ui", "api", "core", "data", "infra", "docs", "tools"];
    let dom_updates: HashMap<String, AiDomainRefinement> = payload
        .domains
        .into_iter()
        .map(|d| (d.id.clone(), d))
        .collect();
    for dom in &mut index.domains {
        if let Some(upd) = dom_updates.get(&dom.id) {
            if let Some(lbl) = upd.label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                dom.label = truncate_summary(lbl, 48);
            }
            if let Some(layer) = upd.layer.as_deref().map(str::trim) {
                if valid_layers.contains(&layer) {
                    dom.layer = layer.to_string();
                }
            }
            if let Some(sum) = upd.summary.as_deref().map(str::trim).filter(|s| s.len() >= 10) {
                dom.summary = truncate_summary(sum, 165);
            }
            if let Some(ref contracts) = upd.contracts {
                let cleaned = sanitize_contracts(contracts, 8);
                if !cleaned.is_empty() {
                    dom.contracts = cleaned;
                }
            }
        }
    }

    // Optionally add semantic edges returned by the LLM (preserving existing verified edges)
    let valid_ids: HashSet<&str> = index.domains.iter().map(|d| d.id.as_str()).collect();
    let mut existing_pairs: HashSet<(String, String)> = index
        .edges
        .iter()
        .map(|e| (e.from.clone(), e.to.clone()))
        .collect();
    for e in payload.edges {
        if e.from != e.to
            && valid_ids.contains(e.from.as_str())
            && valid_ids.contains(e.to.as_str())
            && existing_pairs.insert((e.from.clone(), e.to.clone()))
        {
            let kind = e
                .kind
                .as_deref()
                .filter(|k| matches!(*k, "dependency" | "data_flow" | "config"))
                .unwrap_or("dependency")
                .to_string();
            index.edges.push(RepoDomainEdge {
                from: e.from,
                to: e.to,
                label: e
                    .label
                    .as_deref()
                    .map(|s| truncate_summary(s, 32))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "uses".to_string()),
                kind,
            });
        }
    }

    index.source = "ai_refined".to_string();
    index.indexed_at = now_rfc3339();
    index
}

/// Optional on-demand LLM refinement of an already-built `ProjectRepoIndex`.
/// Refines labels, architectural layers, crisp summaries, and semantic edges while preserving
/// every deterministic ID, glob pattern, app membership, file count, and git ownership metric.
pub async fn refine_repo_index_with_llm(
    base_index: ProjectRepoIndex,
    repo_path: &Path,
    settings: &AppSettings,
) -> Result<ProjectRepoIndex, String> {
    let mut prompt_lines = Vec::new();
    prompt_lines.push(format!(
        "Repository: {} (is_monorepo: {}, total_files: {})",
        base_index.repo_name, base_index.is_monorepo, base_index.total_files
    ));
    prompt_lines.push(format!("Current summary: {}", base_index.architecture_summary));

    if let Ok(ctx_map) = fs::read_to_string(repo_path.join("CONTEXT-MAP.md")) {
        let snippet: String = ctx_map.chars().take(1800).collect();
        prompt_lines.push(format!("\nCONTEXT-MAP.md excerpt:\n{snippet}"));
    } else if let Ok(readme) = fs::read_to_string(repo_path.join("README.md")) {
        let snippet: String = readme.chars().take(1200).collect();
        prompt_lines.push(format!("\nREADME.md excerpt:\n{snippet}"));
    }

    if !base_index.apps.is_empty() {
        prompt_lines.push("\nApps:".to_string());
        for a in &base_index.apps {
            prompt_lines.push(format!(
                "- id=`{}` label=\"{}\" kind={} root=`{}` files={} summary=\"{}\"",
                a.id, a.label, a.kind, a.root_path, a.file_count, a.summary
            ));
        }
    }

    prompt_lines.push("\nDomains:".to_string());
    for d in base_index.domains.iter().take(60) {
        let subs: Vec<&str> = d.submodules.iter().take(5).map(|s| s.label.as_str()).collect();
        prompt_lines.push(format!(
            "- id=`{}` app=`{}` label=\"{}\" layer={} files={} globs=[{}] subs=[{}] summary=\"{}\"",
            d.id,
            d.app_id.as_deref().unwrap_or(""),
            d.label,
            d.layer,
            d.file_count,
            d.globs.iter().take(3).cloned().collect::<Vec<_>>().join(", "),
            subs.join(", "),
            d.summary
        ));
    }

    let system_prompt = "You are a software architect refining a repository's domain map. \
Return ONLY a valid JSON object matching: \
{\"architecture_summary\":\"...\",\"apps\":[{\"id\":\"...\",\"label\":\"...\",\"summary\":\"...\"}],\
\"domains\":[{\"id\":\"...\",\"label\":\"...\",\"layer\":\"ui|api|core|data|infra|docs|tools\",\"summary\":\"...\",\"contracts\":[\"...\"]}],\
\"edges\":[{\"from\":\"<domain_id>\",\"to\":\"<domain_id>\",\"label\":\"...\",\"kind\":\"dependency|data_flow|config\"}]}. \
Keep IDs verbatim from the input. Keep labels concise (2-4 words), summaries plain-English (<=140 chars), \
and contracts to 1-5 key data contracts owned by each domain (tables, APIs, events, shared types, <=80 chars each). \
Do NOT invent IDs or wrap JSON in markdown fences.";

    let user_prompt = prompt_lines.join("\n");

    let Some((raw, _provider, _model)) =
        crate::coordination::orchestrator::activity_summary::run_fast_summarizer(
            repo_path,
            system_prompt,
            &user_prompt,
            settings,
        )
        .await
    else {
        return Err(
            "No AI provider configured for refinement (configure Antigravity, Gemini API key, or Claude CLI)."
                .to_string(),
        );
    };

    let json_slice = extract_json_object(&raw)
        .ok_or_else(|| "AI refinement did not return a JSON object".to_string())?;
    let payload: AiRefinementPayload = serde_json::from_str(json_slice)
        .map_err(|e| format!("Failed to parse AI refinement JSON: {e}"))?;

    Ok(apply_ai_refinement(base_index, payload))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeFileChanges {
    pub modified_files: Vec<String>,
    pub added_files: Vec<String>,
}

/// Collect modified/untracked AND newly added relative file paths inside a git worktree.
pub fn list_worktree_file_changes(
    worktree_path: &Path,
    base_branch: Option<&str>,
) -> WorktreeFileChanges {
    let mut changes = WorktreeFileChanges::default();
    if !worktree_path.is_dir() {
        return changes;
    }

    if let Ok(output) = Command::new("git")
        .arg("-C")
        .arg(worktree_path)
        .args(["status", "--porcelain", "-uall"])
        .output()
    {
        if output.status.success() {
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if line.len() < 4 {
                    continue;
                }
                let status_code = &line[..2];
                let raw = line[3..].trim();
                let path_str = raw.rsplit(" -> ").next().unwrap_or(raw).trim_matches('"');
                if path_str.is_empty() {
                    continue;
                }
                let normalized = path_str.replace('\\', "/");
                changes.modified_files.push(normalized.clone());
                if status_code == "??" || status_code.contains('A') {
                    changes.added_files.push(normalized);
                }
            }
        }
    }

    if let Some(base) = base_branch.map(str::trim).filter(|s| !s.is_empty()) {
        let range = format!("{base}...HEAD");
        if let Ok(output) = Command::new("git")
            .arg("-C")
            .arg(worktree_path)
            .args(["diff", "--name-only", "--diff-filter=A", &range])
            .output()
        {
            if output.status.success() {
                for line in String::from_utf8_lossy(&output.stdout).lines() {
                    let trimmed = line.trim().trim_matches('"');
                    if !trimmed.is_empty() {
                        let normalized = trimmed.replace('\\', "/");
                        changes.modified_files.push(normalized.clone());
                        changes.added_files.push(normalized);
                    }
                }
            }
        }
    }

    changes.modified_files.sort();
    changes.modified_files.dedup();
    changes.added_files.sort();
    changes.added_files.dedup();
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn make_temp_repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roger-repo-index-{name}-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(root: &Path, rel: &str, content: &str) {
        let full = root.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, content).unwrap();
    }

    #[test]
    fn infers_domains_for_structured_single_repo_and_ignores_artifacts() {
        let root = make_temp_repo("structured");
        write_file(
            &root,
            "package.json",
            r#"{"name":"demo","description":"Demo workspace with Svelte frontend and Rust backend"}"#,
        );
        for f in [
            "src/lib/components/orchestrator/A.svelte",
            "src/lib/components/orchestrator/B.svelte",
            "src/lib/components/orchestrator/C.svelte",
            "src/lib/stores/app.svelte.ts",
            "src/lib/stores/orchestrator.svelte.ts",
            "backend/src/http/mod.rs",
            "backend/src/http/projects.rs",
            "backend/src/coordination/mod.rs",
            "backend/src/coordination/swarm/engine.rs",
            "backend/src/coordination/orchestrator/runner.rs",
            // Artifact noise that MUST be ignored
            "verify-evidence/run1/shot.png",
            "playwright-report/index.html",
            "test-results/fail/trace.zip",
            "logs/app.log",
        ] {
            write_file(&root, f, "// sample\n");
        }

        let idx = build_repo_index("proj_1", "demo", &root).unwrap();
        assert_eq!(idx.source, "inferred");
        assert_eq!(idx.indexer_version, CURRENT_INDEXER_VERSION);
        assert!(!idx.is_monorepo);
        assert!(idx.apps.is_empty());
        assert!(idx.architecture_summary.contains("Demo workspace"));
        assert!(idx.domains.iter().any(|d| d.label == "Orchestrator UI"));
        assert!(idx.domains.iter().any(|d| d.label == "State & Stores"));
        assert!(idx.domains.iter().any(|d| d.label == "Backend · HTTP API"));

        // Rust backend coordination submodules should NOT be mislabeled "Swarm UI" or "Orchestrator UI"
        let coord = idx
            .domains
            .iter()
            .find(|d| d.id == "backend-src-coordination")
            .unwrap();
        assert!(coord.submodules.iter().any(|s| s.label == "Swarm"));
        assert!(coord.submodules.iter().any(|s| s.label == "Orchestrator"));
        assert!(!coord.submodules.iter().any(|s| s.label.contains("UI")));

        // Ephemeral artifact directories must not show up as domains
        assert!(!idx.domains.iter().any(|d| d.id.contains("verify-evidence")));
        assert!(!idx.domains.iter().any(|d| d.id.contains("playwright")));
        assert!(!idx.domains.iter().any(|d| d.id.contains("logs")));

        let matched = match_path_to_domain(&idx.domains, "backend/src/http/projects.rs");
        assert!(matched.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn word_boundary_layer_inference_does_not_misclassify_sandbox_as_data() {
        assert_ne!(infer_layer("sandbox", &["sandbox/run.sh".to_string()]), "data");
        assert_eq!(infer_layer("database", &["database/client.ts".to_string()]), "data");
        assert_eq!(
            infer_layer("infrastructure/networking", &["infrastructure/networking/vpc.ts".to_string()]),
            "infra"
        );
    }

    #[test]
    fn monorepo_expands_backend_src_domains_unifies_frontend_and_groups_packages() {
        let root = make_temp_repo("monorepo");
        write_file(
            &root,
            "package.json",
            r#"{
                "name": "example-monorepo",
                "description": "Modular monorepo for shop platform",
                "workspaces": { "packages": ["apps/*", "packages/*", "infrastructure/*"] }
            }"#,
        );
        write_file(
            &root,
            "CONTEXT-MAP.md",
            "# Context Map\n\n## Domains\n- Product catalog, in `catalog`: supplier product imports and prices\n- Onboarding: first-run setup for new users\n",
        );

        // Backend app with real domains under src/ PLUS thin routes/http + generated prisma
        write_file(
            &root,
            "apps/backend/package.json",
            r#"{"name":"backend","description":"Modular monolith API","dependencies":{"hono":"^4","@repo/shared-types":"workspace:*"}}"#,
        );
        write_file(&root, "apps/backend/src/catalog/index.ts", "import { getPerson } from '../identity';\nexport const x = getPerson;\n");
        write_file(&root, "apps/backend/src/catalog/suppliers/pull.ts", "export const pull = () => 1;\n");
        write_file(&root, "apps/backend/src/catalog/pricing/pull.ts", "export const price = () => 1;\n");
        write_file(&root, "apps/backend/src/identity/index.ts", "export const getPerson = () => 1;\n");
        write_file(&root, "apps/backend/src/identity/person/repo.ts", "export const p = 1;\n");
        write_file(&root, "apps/backend/src/onboarding/index.ts", "import { getPerson } from '../identity';\nexport const ob = getPerson;\n");
        write_file(&root, "apps/backend/src/onboarding/start.ts", "export const s = 1;\n");
        write_file(&root, "apps/backend/src/flows/complete.ts", "import { ob } from '../onboarding';\nimport { x } from '../catalog';\nexport const c = [ob, x];\n");
        write_file(&root, "apps/backend/src/flows/index.ts", "export * from './complete';\n");
        write_file(&root, "apps/backend/src/routes/index.ts", "export const routes = [];\n");
        write_file(&root, "apps/backend/src/http/app.ts", "export const app = {};\n");
        write_file(&root, "apps/backend/src/database/client.ts", "export const db = {};\n");
        write_file(&root, "apps/backend/src/errors/index.ts", "export class AppError {}\n");
        write_file(&root, "apps/backend/src/generated/prisma/index.ts", "// generated\n");

        // Frontend Next.js app with components/ + lib/ + app/(app)/
        write_file(
            &root,
            "apps/web/package.json",
            r#"{"name":"web","description":"Customer web app","dependencies":{"next":"16","react":"19","backend":"workspace:*","@repo/http":"workspace:*"}}"#,
        );
        write_file(&root, "apps/web/components/catalog/ProductCard.tsx", "export const P = () => null;\n");
        write_file(&root, "apps/web/components/catalog/Alerts.tsx", "export const A = () => null;\n");
        write_file(&root, "apps/web/lib/catalog/queries.ts", "export const q = 1;\n");
        write_file(&root, "apps/web/app/(app)/catalog/page.tsx", "export default function P() {}\n");
        write_file(&root, "apps/web/components/auth/LoginForm.tsx", "export const L = () => null;\n");
        write_file(&root, "apps/web/lib/auth/session.ts", "export const s = 1;\n");
        write_file(&root, "apps/web/app/auth/page.tsx", "export default function A() {}\n");
        write_file(&root, "apps/web/components/ui/Button.tsx", "export const B = () => null;\n");
        write_file(&root, "apps/web/providers/query/Provider.tsx", "export const Q = () => null;\n");
        write_file(&root, "apps/web/lib/api/client.ts", "export const c = 1;\n");
        write_file(&root, "apps/web/app/api/health/route.ts", "export const GET = () => {};\n");
        write_file(&root, "apps/web/app/about/page.tsx", "export default function Ab() {}\n");

        // Support app
        write_file(&root, "apps/e2e/package.json", r#"{"name":"e2e","dependencies":{"playwright":"1"}}"#);
        write_file(&root, "apps/e2e/src/run.ts", "export const r = 1;\n");

        // 12 shared packages (> 10 to verify old cutoff bug is fixed)
        for i in 1..=12 {
            let name = if i == 1 {
                "shared-types".to_string()
            } else if i == 2 {
                "http".to_string()
            } else {
                format!("pkg-{i}")
            };
            write_file(
                &root,
                &format!("packages/{name}/package.json"),
                &format!(r#"{{"name":"@repo/{name}"}}"#),
            );
            write_file(&root, &format!("packages/{name}/src/index.ts"), "export const v = 1;\n");
        }

        // Infrastructure stacks
        write_file(&root, "infrastructure/database/package.json", r#"{"name":"infra-db","dependencies":{"@pulumi/aws":"7"}}"#);
        write_file(&root, "infrastructure/database/index.ts", "export const db = 1;\n");
        write_file(&root, "infrastructure/networking/package.json", r#"{"name":"infra-net","dependencies":{"@pulumi/aws":"7"}}"#);
        write_file(&root, "infrastructure/networking/index.ts", "export const vpc = 1;\n");

        let idx = build_repo_index("proj_mono", "monorepo", &root).unwrap();
        assert!(idx.is_monorepo);
        assert_eq!(idx.indexer_version, CURRENT_INDEXER_VERSION);

        // Separate app containers exist
        assert!(idx.apps.iter().any(|a| a.id == "app-backend" && a.primary));
        assert!(idx.apps.iter().any(|a| a.id == "app-web" && a.primary));
        assert!(idx.apps.iter().any(|a| a.id == "app-packages" && a.kind == "package_group"));
        assert!(idx.apps.iter().any(|a| a.id == "app-infrastructure" && a.kind == "infra"));
        assert!(idx.apps.iter().any(|a| a.id == "app-tooling" && a.kind == "tooling"));

        // Backend domains come from real src/* domains (not just routes), and generated/prisma is ignored
        let be_domains: Vec<&RepoDomainNode> = idx
            .domains
            .iter()
            .filter(|d| d.app_id.as_deref() == Some("app-backend"))
            .collect();
        assert!(be_domains.iter().any(|d| d.label == "Catalog"));
        assert!(be_domains.iter().any(|d| d.label == "Identity"));
        assert!(be_domains.iter().any(|d| d.label == "Onboarding"));
        assert!(be_domains.iter().any(|d| d.label == "Flows"));
        assert!(!be_domains.iter().any(|d| d.id.contains("generated")));

        // Catalog picked up CONTEXT-MAP.md description and Suppliers/Pricing submodules
        let catalog = be_domains.iter().find(|d| d.label == "Catalog").unwrap();
        assert!(catalog.summary.contains("supplier product imports"));
        assert!(catalog.submodules.iter().any(|s| s.label == "Suppliers"));
        assert!(catalog.submodules.iter().any(|s| s.label == "Pricing"));

        // Frontend unified Catalog & Auth across components/ + lib/ + app/
        let web_catalog = idx
            .domains
            .iter()
            .find(|d| d.app_id.as_deref() == Some("app-web") && d.label == "Catalog")
            .unwrap();
        assert!(web_catalog.globs.len() >= 3);
        assert_eq!(
            match_path_to_domain(&idx.domains, "apps/web/app/(app)/catalog/page.tsx"),
            Some(web_catalog.id.as_str())
        );

        // Packages (>10) expanded into Shared Packages
        let pkg_domains: Vec<_> = idx
            .domains
            .iter()
            .filter(|d| d.app_id.as_deref() == Some("app-packages"))
            .collect();
        assert_eq!(pkg_domains.len(), 12);

        // Real workspace app_edges exist: web -> backend, web -> packages, backend -> packages
        assert!(idx.app_edges.iter().any(|e| e.from == "app-web" && e.to == "app-backend"));
        assert!(idx.app_edges.iter().any(|e| e.from == "app-backend" && e.to == "app-packages"));

        // Real intra-backend import edges exist: flows -> onboarding, flows -> catalog, catalog -> identity
        let flows = be_domains.iter().find(|d| d.label == "Flows").unwrap();
        let onboarding = be_domains.iter().find(|d| d.label == "Onboarding").unwrap();
        let identity = be_domains.iter().find(|d| d.label == "Identity").unwrap();
        assert!(idx.edges.iter().any(|e| e.from == flows.id && e.to == onboarding.id));
        assert!(idx.edges.iter().any(|e| e.from == flows.id && e.to == catalog.id));
        assert!(idx.edges.iter().any(|e| e.from == catalog.id && e.to == identity.id));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn monorepo_explicit_src_domains_beats_sibling_src_routes() {
        let root = make_temp_repo("explicit-domains");
        write_file(
            &root,
            "package.json",
            r#"{"name":"acme","workspaces":["apps/*"]}"#,
        );
        write_file(&root, "apps/api/package.json", r#"{"name":"api"}"#);
        write_file(&root, "apps/api/src/domains/billing/service.ts", "export const b = 1;\n");
        write_file(&root, "apps/api/src/domains/users/service.ts", "export const u = 1;\n");
        write_file(&root, "apps/api/src/routes/billing.ts", "export const rb = 1;\n");
        write_file(&root, "apps/api/src/routes/users.ts", "export const ru = 1;\n");
        write_file(&root, "apps/worker/package.json", r#"{"name":"worker"}"#);
        write_file(&root, "apps/worker/src/index.ts", "export const w = 1;\n");

        let idx = build_repo_index("proj_exp", "acme", &root).unwrap();
        assert!(idx.is_monorepo);
        assert!(idx.domains.iter().any(|d| d.app_id.as_deref() == Some("app-api") && d.label == "Billing"));
        assert!(idx.domains.iter().any(|d| d.app_id.as_deref() == Some("app-api") && d.label == "Users"));
        assert!(idx.domains.iter().any(|d| d.app_id.as_deref() == Some("app-api") && d.label == "API & Routes"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn respects_roger_domains_json_override() {
        let root = make_temp_repo("override");
        write_file(&root, "services/billing/webhooks.ts", "export const ok = 1;\n");
        write_file(&root, "services/checkout/api.ts", "export const pay = 2;\n");
        write_file(
            &root,
            ".roger/domains.json",
            r#"{
                "architecture_summary": "Payments platform microservices",
                "domains": [
                    { "id": "billing", "label": "Billing Webhooks", "layer": "api", "summary": "Stripe webhook handlers", "globs": ["services/billing/**"] },
                    { "id": "checkout", "label": "Checkout API", "layer": "core", "summary": "Checkout session flow", "globs": ["services/checkout/**"] }
                ],
                "edges": [
                    { "from": "checkout", "to": "billing", "label": "webhooks" }
                ]
            }"#,
        );

        let idx = build_repo_index("proj_pay", "payments-service", &root).unwrap();
        assert_eq!(idx.source, "config");
        assert_eq!(idx.indexer_version, CURRENT_INDEXER_VERSION);
        assert_eq!(idx.architecture_summary, "Payments platform microservices");
        assert_eq!(idx.domains.len(), 2);
        assert_eq!(idx.edges.len(), 1);
        assert_eq!(idx.edges[0].from, "checkout");
        assert_eq!(idx.edges[0].to, "billing");
        assert_eq!(
            match_path_to_domain(&idx.domains, "services/billing/webhooks.ts"),
            Some("billing")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn applies_ai_refinement_without_breaking_ids_or_globs() {
        let root = make_temp_repo("ai-refine");
        write_file(&root, "src/billing/index.ts", "export const a = 1;\n");
        write_file(&root, "src/billing/stripe.ts", "export const b = 2;\n");
        write_file(&root, "src/users/index.ts", "export const u = 1;\n");
        write_file(&root, "src/users/repo.ts", "export const r = 2;\n");

        let base = build_repo_index("proj_ai", "acme", &root).unwrap();
        let billing_id = base.domains.iter().find(|d| d.label == "Billing").unwrap().id.clone();
        let users_id = base.domains.iter().find(|d| d.label == "Users").unwrap().id.clone();

        let payload: AiRefinementPayload = serde_json::from_str(&format!(
            r#"{{
                "architecture_summary": "Acme subscription and account backend",
                "domains": [
                    {{"id": "{billing_id}", "label": "Billing & Subscriptions", "layer": "core", "summary": "Manages Stripe subscriptions and invoices."}}
                ],
                "edges": [
                    {{"from": "{billing_id}", "to": "{users_id}", "label": "looks up user", "kind": "data_flow"}}
                ]
            }}"#
        ))
        .unwrap();

        let refined = apply_ai_refinement(base.clone(), payload);
        assert_eq!(refined.source, "ai_refined");
        assert_eq!(refined.architecture_summary, "Acme subscription and account backend");
        let billing = refined.domains.iter().find(|d| d.id == billing_id).unwrap();
        assert_eq!(billing.label, "Billing & Subscriptions");
        assert_eq!(billing.globs, base.domains.iter().find(|d| d.id == billing_id).unwrap().globs);
        assert!(refined.edges.iter().any(|e| e.from == billing_id && e.to == users_id && e.label == "looks up user"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn lists_worktree_added_and_modified_files() {
        let root = make_temp_repo("wt-changes");
        Command::new("git").arg("-C").arg(&root).args(["init"]).output().unwrap();
        Command::new("git").arg("-C").arg(&root).args(["config", "user.email", "dev@example.com"]).output().unwrap();
        Command::new("git").arg("-C").arg(&root).args(["config", "user.name", "Dev"]).output().unwrap();
        write_file(&root, "backend/src/integrations/mod.rs", "// base\n");
        Command::new("git").arg("-C").arg(&root).args(["add", "."]).output().unwrap();
        Command::new("git").arg("-C").arg(&root).args(["commit", "-m", "init"]).output().unwrap();

        write_file(&root, "backend/src/integrations/mod.rs", "// updated\npub mod github;\n");
        write_file(&root, "backend/src/integrations/github.rs", "pub fn sync() {}\n");

        let changes = list_worktree_file_changes(&root, None);
        assert!(changes.modified_files.contains(&"backend/src/integrations/mod.rs".to_string()));
        assert!(changes.modified_files.contains(&"backend/src/integrations/github.rs".to_string()));
        assert_eq!(changes.added_files, vec!["backend/src/integrations/github.rs".to_string()]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn infers_domain_contracts_from_sql_routes_tools_and_types() {
        let root = make_temp_repo("contracts-infer");
        write_file(
            &root,
            "backend/src/billing/schema.sql",
            "CREATE TABLE IF NOT EXISTS invoices (\n  id TEXT PRIMARY KEY\n);\n",
        );
        write_file(
            &root,
            "backend/src/billing/routes.rs",
            "pub fn router() { app.route(\"/api/billing/invoices\", get(list)); }\n",
        );
        write_file(
            &root,
            "backend/src/billing/tools.rs",
            "pub fn tools() { ToolDef::new(\"invoice_export\", \"desc\", json!({})); }\n",
        );
        write_file(
            &root,
            "backend/src/billing/types.rs",
            "pub struct InvoiceRecord {\n  pub id: String,\n}\nexport interface InvoiceSummary {\n  id: string;\n}\n",
        );

        let idx = build_repo_index("proj_contracts", "billing-app", &root).unwrap();
        let billing = idx
            .domains
            .iter()
            .find(|d| d.globs.iter().any(|g| g.contains("billing")))
            .expect("billing domain should exist");
        assert!(billing.contracts.contains(&"table: invoices".to_string()));
        assert!(billing.contracts.contains(&"api: /api/billing/invoices".to_string()));
        assert!(billing.contracts.contains(&"tool: invoice_export".to_string()));
        assert!(billing.contracts.contains(&"type: InvoiceRecord".to_string()));
        assert!(billing.contracts.contains(&"type: InvoiceSummary".to_string()));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn roger_domains_json_overrides_contracts() {
        let root = make_temp_repo("contracts-override");
        write_file(
            &root,
            "services/billing/schema.sql",
            "CREATE TABLE inferred_invoices (id TEXT);\n",
        );
        write_file(
            &root,
            ".roger/domains.json",
            r#"{
                "domains": [
                    {
                        "id": "billing",
                        "label": "Billing",
                        "layer": "core",
                        "summary": "Billing domain",
                        "globs": ["services/billing/**"],
                        "contracts": ["table: canonical_invoices", "event: invoice.paid"]
                    }
                ]
            }"#,
        );

        let idx = build_repo_index("proj_override", "billing", &root).unwrap();
        assert_eq!(idx.domains.len(), 1);
        assert_eq!(
            idx.domains[0].contracts,
            vec![
                "table: canonical_invoices".to_string(),
                "event: invoice.paid".to_string(),
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ai_refinement_updates_domain_contracts() {
        let root = make_temp_repo("contracts-ai");
        write_file(&root, "src/billing/index.ts", "export const a = 1;\n");
        write_file(&root, "src/billing/stripe.ts", "export interface StripeInvoice { id: string; }\n");
        write_file(&root, "src/users/index.ts", "export const u = 1;\n");
        write_file(&root, "src/users/repo.ts", "export const r = 2;\n");

        let base = build_repo_index("proj_ai_c", "acme", &root).unwrap();
        let billing_id = base.domains.iter().find(|d| d.label == "Billing").unwrap().id.clone();

        let payload: AiRefinementPayload = serde_json::from_str(&format!(
            r#"{{
                "domains": [
                    {{
                        "id": "{billing_id}",
                        "contracts": ["table: invoices", "event: billing.settled", "table: invoices"]
                    }}
                ]
            }}"#
        ))
        .unwrap();

        let refined = apply_ai_refinement(base, payload);
        let billing = refined.domains.iter().find(|d| d.id == billing_id).unwrap();
        assert_eq!(
            billing.contracts,
            vec![
                "table: invoices".to_string(),
                "event: billing.settled".to_string(),
            ]
        );

        let _ = fs::remove_dir_all(&root);
    }
}
