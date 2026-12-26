//! Finds candidates for a setup card: saved servers, what this Mac already has, the public
//! registry, and what the user types.

use super::types::{
    AddressOption, Candidate, CandidateSource, InputKind, Publisher, PublisherKind, SavedServer,
    SetupInput,
};
use super::{command_line, guard};
use crate::mcp::registry::{DiscoveredMcpServer, McpServerConfig};
use reqwest::Url;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;
use std::time::Duration;

pub const REGISTRY_URL: &str = "https://registry.modelcontextprotocol.io";
pub const REGISTRY_UNREACHABLE: &str =
    "Roger couldn't reach the public list of MCP servers. Check your connection, or type the server's address below.";
const MAX_CANDIDATES: usize = 8;
const MAX_PAGES: usize = 3;
const MAX_DESCRIPTION: usize = 300;
const READ_ONLY_SEGMENTS: &[&str] = &["readonly", "read-only", "read_only"];
const FILLER: &[&str] = &[
    "mcp",
    "server",
    "servers",
    "integration",
    "integrations",
    "the",
    "a",
    "an",
    "add",
    "my",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .map(str::to_string)
        .collect()
}

/// "the Linear MCP server" searches `linear`.
pub fn clean_term(query: &str) -> String {
    let cleaned: Vec<String> = query
        .to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '.' | '_')))
        .map(|w| w.trim_matches(['-', '.', '_']))
        .map(|w| w.strip_suffix("-mcp").unwrap_or(w))
        .map(|w| w.strip_prefix("mcp-").unwrap_or(w))
        .filter(|w| !w.is_empty() && !FILLER.contains(w))
        .map(str::to_string)
        .collect();
    if cleaned.is_empty() {
        query.trim().to_lowercase()
    } else {
        cleaned.join(" ")
    }
}

/// Roger already has tools for these services.
pub fn builtin(term: &str) -> Option<String> {
    matches!(term, "linear" | "slack").then(|| term.to_string())
}

fn contains_run(haystack: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn matches_server(term: &str, server: &McpServerConfig) -> bool {
    let wanted = words(term);
    [&server.id, &server.name].into_iter().any(|label| {
        let label_words = words(label);
        label.eq_ignore_ascii_case(term)
            || contains_run(&label_words, &wanted)
            || contains_run(&wanted, &label_words)
    })
}

/// The saved server the user means, preferring an exact id or name.
pub fn match_saved<'a>(term: &str, servers: &'a [McpServerConfig]) -> Option<&'a McpServerConfig> {
    servers
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(term) || s.name.eq_ignore_ascii_case(term))
        .or_else(|| servers.iter().find(|s| matches_server(term, s)))
}

/// The address or command as it is shown, with any key someone put in it hidden.
pub fn display_target(server: &McpServerConfig) -> String {
    if server.transport == "stdio" {
        let mut line = vec![server.command.clone()];
        line.extend(redacted_args(&server.args));
        command_line::quote(&line)
    } else {
        guard::redact_url(&server.url)
    }
}

fn redacted_args(args: &[String]) -> Vec<String> {
    args.iter()
        .zip(guard::key_args(args))
        .map(|(arg, hidden)| {
            if hidden {
                "[hidden]".to_string()
            } else {
                arg.clone()
            }
        })
        .collect()
}

pub fn saved_view(server: &McpServerConfig, signed_in: bool) -> SavedServer {
    let holds_key = !server.secret_headers.is_empty()
        || !server.secret_env.is_empty()
        || server
            .headers
            .keys()
            .any(|name| guard::is_sensitive_name(name));
    let auth = match (server.oauth, holds_key) {
        (true, _) if signed_in => "oauth",
        (false, true) => "key",
        _ => "none",
    };
    SavedServer {
        id: server.id.clone(),
        name: server.name.clone(),
        target: display_target(server),
        transport: server.transport.clone(),
        enabled: server.enabled,
        agents: server.agents.clone(),
        repos: server.repos.clone(),
        auth: auth.to_string(),
        added_at: server.added_at.clone(),
    }
}

fn input(kind: InputKind, name: &str, secret: bool, required: bool) -> SetupInput {
    let secret = secret || guard::is_sensitive_name(name);
    SetupInput {
        name: name.to_string(),
        kind,
        secret,
        required,
        description: String::new(),
        prefix: String::new(),
    }
}

fn sorted<'a>(names: impl Iterator<Item = &'a String>) -> Vec<&'a String> {
    let mut names: Vec<&String> = names.collect();
    names.sort();
    names.dedup();
    names
}

/// The candidate for a server already saved. Only names of its values are carried.
pub fn saved_candidate(server: &McpServerConfig) -> Candidate {
    let headers = sorted(
        server.secret_headers.iter().chain(
            server
                .headers
                .keys()
                .filter(|n| guard::is_sensitive_name(n)),
        ),
    );
    let env = sorted(
        server
            .secret_env
            .iter()
            .chain(server.env.keys().filter(|n| guard::is_sensitive_name(n))),
    );
    let inputs = headers
        .into_iter()
        .map(|name| {
            let mut field = input(InputKind::Header, name, true, true);
            if name.eq_ignore_ascii_case("authorization") {
                field.prefix = "Bearer ".into();
            }
            field
        })
        .chain(
            env.into_iter()
                .map(|name| input(InputKind::Env, name, true, true)),
        )
        .collect();
    Candidate {
        id: "saved".into(),
        source: CandidateSource::Saved,
        source_label: String::new(),
        name: server.name.clone(),
        description: server.description.clone(),
        publisher: None,
        transport: server.transport.clone(),
        url: guard::redact_url(&server.url),
        command: server.command.clone(),
        args: redacted_args(&server.args),
        target: display_target(server),
        options: Vec::new(),
        inputs,
        different_publisher: false,
    }
}

/// What the user typed: a web address, or a command line.
pub fn typed_url(url: &str, name: &str) -> Result<Candidate, String> {
    let url = url.trim();
    guard::check_url(url)?;
    Ok(Candidate {
        url: url.to_string(),
        target: url.to_string(),
        transport: "http".into(),
        ..blank("typed", CandidateSource::Typed, name)
    })
}

pub fn typed_command(line: &str, name: &str) -> Result<Candidate, String> {
    let words = command_line::split(line)?;
    if guard::key_args(&words).contains(&true) {
        return Err(guard::KEY_IN_ADDRESS.into());
    }
    Ok(Candidate {
        command: words[0].clone(),
        args: words[1..].to_vec(),
        target: command_line::quote(&words),
        transport: "stdio".into(),
        ..blank("typed", CandidateSource::Typed, name)
    })
}

fn blank(id: &str, source: CandidateSource, name: &str) -> Candidate {
    Candidate {
        id: id.to_string(),
        source,
        source_label: String::new(),
        name: name.to_string(),
        description: String::new(),
        publisher: None,
        transport: String::new(),
        url: String::new(),
        command: String::new(),
        args: Vec::new(),
        target: String::new(),
        options: Vec::new(),
        inputs: Vec::new(),
        different_publisher: false,
    }
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn clean_text(text: &str, limit: usize) -> String {
    text.chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !guard::is_hidden_char(*c))
        .take(limit)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Servers Claude or Antigravity already have. Only the names of their values are taken: the
/// values are often literal keys.
pub fn local_candidates(term: &str, found: Vec<DiscoveredMcpServer>) -> Vec<Candidate> {
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|d| matches_server(term, &d.config))
        .filter_map(|d| local_candidate(&d))
        .filter(|c| seen.insert(c.target.clone()))
        .take(MAX_CANDIDATES)
        .collect()
}

fn local_candidate(found: &DiscoveredMcpServer) -> Option<Candidate> {
    let server = &found.config;
    let name = if guard::looks_like_key(&server.name) {
        &server.id
    } else {
        &server.name
    };
    let mut candidate = blank(
        &format!("local:{}:{}", found.source, server.id),
        CandidateSource::Local,
        &clean_text(name, 80),
    );
    candidate.source_label = found.source_label.clone();
    if !guard::looks_like_key(&server.description) {
        candidate.description = clean_text(&server.description, MAX_DESCRIPTION);
    }
    candidate.transport = server.transport.clone();
    if server.transport == "stdio" {
        let mut line = vec![server.command.clone()];
        line.extend(server.args.iter().cloned());
        let unsafe_text = |w: &String| w.contains("${") || w.chars().any(guard::is_hidden_char);
        if line.iter().any(unsafe_text) || guard::key_args(&line).contains(&true) {
            return None;
        }
        candidate.command = server.command.clone();
        candidate.args = server.args.clone();
        candidate.target = command_line::quote(&line);
    } else {
        if server.transport != "http" {
            return None;
        }
        guard::check_url(&server.url).ok()?;
        candidate.url = server.url.clone();
        candidate.target = server.url.clone();
    }

    let pairs = |map: &std::collections::HashMap<String, String>, kind: InputKind| {
        sorted(map.keys())
            .into_iter()
            .map(|name| {
                let value = &map[name];
                let literal = !value.is_empty() && !value.contains("${");
                let mut field = input(kind, name, literal, true);
                if kind == InputKind::Header && value.starts_with("Bearer ") {
                    field.prefix = "Bearer ".into();
                }
                field
            })
            .collect::<Vec<_>>()
    };
    candidate.inputs = pairs(&server.headers, InputKind::Header);
    candidate.inputs.extend(pairs(&server.env, InputKind::Env));
    candidate
        .inputs
        .iter()
        .all(|i| valid_input_name(&i.name, i.kind))
        .then_some(candidate)
}

fn valid_input_name(name: &str, kind: InputKind) -> bool {
    let extra = match kind {
        InputKind::Header => "-_",
        InputKind::Env => "_",
    };
    !name.is_empty()
        && name.len() <= 100
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
        && !guard::looks_like_key(name)
}

#[derive(Deserialize)]
struct Page {
    #[serde(default)]
    servers: Vec<Value>,
    #[serde(default)]
    metadata: PageMetadata,
}

#[derive(Deserialize, Default)]
struct PageMetadata {
    #[serde(default, rename = "nextCursor")]
    next_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RegistryServer {
    name: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    remotes: Vec<Remote>,
    #[serde(default)]
    packages: Vec<Package>,
}

#[derive(Debug, Deserialize)]
struct Remote {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    headers: Vec<Variable>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Variable {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    is_secret: bool,
    #[serde(default)]
    is_required: bool,
    #[serde(default)]
    value: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    #[serde(default)]
    registry_type: String,
    #[serde(default)]
    identifier: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    registry_base_url: String,
    #[serde(default)]
    transport: Option<Remote>,
    #[serde(default)]
    runtime_arguments: Vec<Argument>,
    #[serde(default)]
    package_arguments: Vec<Argument>,
    #[serde(default)]
    environment_variables: Vec<Variable>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Argument {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    is_required: bool,
}

/// Current, active entries from one registry response.
fn current_entries(servers: Vec<Value>) -> impl Iterator<Item = RegistryServer> {
    servers.into_iter().filter_map(|entry| {
        let official = &entry["_meta"]["io.modelcontextprotocol.registry/official"];
        if official["isLatest"] != true || official["status"] != "active" {
            return None;
        }
        serde_json::from_value(entry["server"].clone()).ok()
    })
}

async fn search_pages(
    client: &reqwest::Client,
    base: &str,
    search: &str,
    max_pages: usize,
) -> Result<(Vec<RegistryServer>, bool), String> {
    let mut found = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..max_pages {
        let mut url = Url::parse(&format!("{base}/v0/servers"))
            .map_err(|e| format!("registry address: {e}"))?;
        url.query_pairs_mut()
            .append_pair("search", search)
            .append_pair("limit", "100");
        if let Some(cursor) = &cursor {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        let response = client
            .get(url)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|e| format!("registry search: {e}"))?;
        let page: Page = response
            .json()
            .await
            .map_err(|e| format!("registry response: {e}"))?;
        found.extend(current_entries(page.servers));
        cursor = page.metadata.next_cursor.filter(|c| !c.is_empty());
        if cursor.is_none() {
            break;
        }
    }
    Ok((found, cursor.is_some()))
}

/// Asks the public registry. Only the search term leaves this machine.
pub async fn search_registry(base: &str, term: &str) -> Result<Vec<RegistryServer>, String> {
    let client = reqwest::Client::builder()
        .user_agent("mcp-client")
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("registry client: {e}"))?;
    let mut searches = vec![term.to_string()];
    if term.contains(' ') {
        searches.push(term.replace(' ', "-"));
        searches.push(term.replace(' ', ""));
    }
    for search in searches {
        let (mut found, truncated) = search_pages(&client, base, &search, MAX_PAGES).await?;
        // A term like `github` is part of thousands of names, which pushes the vendor's own
        // entry past the pages read.
        if truncated && !search.contains(' ') {
            let own = format!("io.github.{search}/");
            found.extend(search_pages(&client, base, &own, 1).await?.0);
        }
        if !found.is_empty() {
            return Ok(found);
        }
    }
    Ok(Vec::new())
}

fn publisher(name: &str) -> Option<Publisher> {
    let namespace = name.split_once('/')?.0;
    if let Some(account) = namespace.strip_prefix("io.github.") {
        return Some(Publisher {
            kind: PublisherKind::Github,
            name: account.to_string(),
        });
    }
    let mut labels: Vec<&str> = namespace.split('.').collect();
    labels.reverse();
    Some(Publisher {
        kind: PublisherKind::Domain,
        name: labels.join("."),
    })
}

/// `linear` for `mcp.linear.app`, `example` for `example.co.uk`.
fn registrable_label(domain: &str) -> &str {
    let labels: Vec<&str> = domain.split('.').collect();
    let n = labels.len();
    if n < 2 {
        return domain;
    }
    let two_part_suffix = n > 2
        && labels[n - 1].len() == 2
        && matches!(labels[n - 2], "co" | "com" | "org" | "net" | "ac" | "gov");
    labels[n - if two_part_suffix { 3 } else { 2 }]
}

/// Orders the registry's results, the service's own publisher first.
pub fn rank(term: &str, servers: Vec<RegistryServer>) -> Vec<Candidate> {
    let wanted = words(term);
    let joined = wanted.join("");
    let mut seen = HashSet::new();
    let mut ranked: Vec<((u8, bool, bool, bool), Candidate)> = servers
        .into_iter()
        .filter(|s| seen.insert(s.name.clone()))
        .filter_map(|server| {
            let candidate = registry_candidate(&server)?;
            let publisher = candidate.publisher.as_ref()?;
            let slug = server.name.split_once('/').map_or("", |(_, slug)| slug);
            let owns_domain = publisher.kind == PublisherKind::Domain
                && registrable_label(&publisher.name) == joined;
            let own_account = publisher.kind == PublisherKind::Github
                && publisher.name.eq_ignore_ascii_case(&joined);
            let named =
                contains_run(&words(slug), &wanted) || contains_run(&words(&server.title), &wanted);
            let tier = if owns_domain {
                0
            } else if own_account {
                1
            } else if named {
                2
            } else {
                3
            };
            let on_their_address = server.remotes.iter().any(|r| {
                Url::parse(&r.url)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| registrable_label(h) == joined))
                    .unwrap_or(false)
            });
            let account_mentions = publisher.kind == PublisherKind::Github
                && publisher.name.to_lowercase().contains(&joined);
            let order = (
                tier,
                !on_their_address,
                !account_mentions,
                words(slug) != wanted,
            );
            Some((order, candidate))
        })
        .collect();
    ranked.sort_by_key(|(order, _)| *order);
    let has_owner = ranked.first().is_some_and(|((tier, ..), _)| *tier == 0);
    ranked
        .into_iter()
        .take(MAX_CANDIDATES)
        .map(|((tier, ..), mut candidate)| {
            candidate.different_publisher = has_owner && tier > 1;
            candidate
        })
        .collect()
}

/// Local matches first, then the registry's, with each address or command listed once. For an
/// address both know, the registry's entry is used: it names the publisher and offers read-only.
pub fn merge(mut local: Vec<Candidate>, registry: Vec<Candidate>) -> Vec<Candidate> {
    for candidate in registry {
        let same = |known: &Candidate| {
            known.target == candidate.target
                || candidate.options.iter().any(|o| o.url == known.target)
        };
        match local.iter().position(same) {
            // The better-ranked entry for this address is already listed.
            Some(index) if local[index].source == CandidateSource::Registry => {}
            Some(index) if candidate.transport == "http" => {
                local.retain(|known| !same(known));
                local.insert(index, candidate);
            }
            Some(index) => local[index].publisher = candidate.publisher,
            None => local.push(candidate),
        }
    }
    local.truncate(MAX_CANDIDATES);
    local
}

fn registry_candidate(server: &RegistryServer) -> Option<Candidate> {
    let publisher = publisher(&server.name)?;
    let slug = server.name.split_once('/').map_or("", |(_, slug)| slug);
    let title = clean_text(&server.title, 80);
    let name = if !title.is_empty() {
        title
    } else {
        let from_slug = words(slug).join(" ");
        if from_slug.is_empty() {
            capitalize(registrable_label(&publisher.name))
        } else {
            capitalize(&from_slug)
        }
    };
    let mut candidate = blank(
        &format!("registry:{}", server.name),
        CandidateSource::Registry,
        &name,
    );
    candidate.description = clean_text(&server.description, MAX_DESCRIPTION);
    candidate.publisher = Some(publisher);
    let found = remote_parts(&server.remotes, &mut candidate)
        || server
            .packages
            .iter()
            .any(|package| package_parts(package, &mut candidate).is_some());
    found.then_some(candidate)
}

fn read_only_path(url: &Url) -> Option<String> {
    let segments: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let rest: Vec<&str> = segments
        .iter()
        .copied()
        .filter(|s| !READ_ONLY_SEGMENTS.contains(s))
        .collect();
    (rest.len() < segments.len()).then(|| rest.join("/"))
}

/// The same server's address without the read-only part, preferring the exact counterpart.
fn full_access<'a>(read_only: &Url, remotes: &[&'a Remote]) -> Option<&'a Remote> {
    let path = read_only_path(read_only)?;
    let siblings: Vec<(&&Remote, Url)> = remotes
        .iter()
        .filter_map(|r| Url::parse(&r.url).ok().map(|u| (r, u)))
        .filter(|(_, u)| u.host_str() == read_only.host_str() && read_only_path(u).is_none())
        .collect();
    siblings
        .iter()
        .find(|(_, u)| u.path().trim_matches('/') == path)
        .or_else(|| siblings.first())
        .map(|(r, _)| **r)
}

fn header_inputs(headers: &[Variable]) -> Option<Vec<SetupInput>> {
    let mut inputs = Vec::new();
    for header in headers {
        if !valid_input_name(&header.name, InputKind::Header) {
            return None;
        }
        let mut field = input(
            InputKind::Header,
            &header.name,
            header.is_secret,
            header.is_required,
        );
        field.description = clean_text(&header.description, MAX_DESCRIPTION);
        let authorization = header.name.eq_ignore_ascii_case("authorization");
        if authorization && field.description.to_lowercase().contains("bearer") {
            field.prefix = "Bearer ".into();
        }
        match header.value.as_deref().filter(|v| !v.is_empty()) {
            Some(value) => match value.split_once('{') {
                Some((prefix, rest)) if rest.ends_with('}') && !prefix.contains('}') => {
                    field.prefix = prefix.to_string();
                }
                // A fixed header value has nowhere to go on a card.
                _ if header.is_required => return None,
                _ => continue,
            },
            None => {}
        }
        inputs.push(field);
    }
    Some(inputs)
}

fn remote_parts(remotes: &[Remote], candidate: &mut Candidate) -> bool {
    // The older `sse` transport has no relay, so Roger could neither test it nor sign in to it.
    let usable: Vec<&Remote> = remotes
        .iter()
        .filter(|r| r.kind == "streamable-http" && guard::check_url(&r.url).is_ok())
        .filter(|r| header_inputs(&r.headers).is_some())
        .collect();
    let Some(first) = usable.first() else {
        return false;
    };
    let pair = usable.iter().find_map(|r| {
        let full = full_access(&Url::parse(&r.url).ok()?, &usable)?;
        Some((*r, full))
    });
    let chosen = match pair {
        Some((read_only, full)) => {
            candidate.options = vec![
                AddressOption {
                    id: "read_only".into(),
                    url: read_only.url.clone(),
                },
                AddressOption {
                    id: "full".into(),
                    url: full.url.clone(),
                },
            ];
            read_only
        }
        None => first,
    };
    candidate.transport = "http".into();
    candidate.url = chosen.url.clone();
    candidate.target = chosen.url.clone();
    candidate.inputs = header_inputs(&chosen.headers).unwrap_or_default();
    true
}

/// Fixed arguments as written; `None` when a required one has no value.
fn fixed_arguments(arguments: &[Argument]) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for argument in arguments {
        if argument.value.as_deref().is_some_and(|v| v.contains("${")) {
            return None;
        }
        // `{name}` is a blank the registry expects someone to fill in.
        let value = argument.value.as_deref().filter(|v| !v.contains('{'));
        match value {
            Some(value) => {
                if argument.kind == "named" {
                    out.push(argument.name.clone());
                }
                out.push(value.to_string());
            }
            None if argument.is_required => return None,
            None => {}
        }
    }
    Some(out)
}

fn pinned_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_digit())
        && !version.ends_with(".x")
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '-' | '!'))
}

fn package_parts(package: &Package, candidate: &mut Candidate) -> Option<()> {
    let (command, official, separator) = match package.registry_type.as_str() {
        "npm" => ("npx", "https://registry.npmjs.org", "@"),
        "pypi" => ("uvx", "https://pypi.org", "=="),
        _ => return None,
    };
    let base = package.registry_base_url.trim_end_matches('/');
    let identifier = &package.identifier;
    let valid_identifier = !identifier.is_empty()
        && !identifier.starts_with('-')
        && identifier
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._@/".contains(c))
        // `name@something` or a path would install something other than the pinned release.
        && identifier.rfind('@').is_none_or(|at| at == 0)
        && (!identifier.contains('/') || (command == "npx" && identifier.starts_with('@')));
    if !valid_identifier
        || !pinned_version(&package.version)
        || !(base.is_empty() || base == official)
        || package
            .transport
            .as_ref()
            .is_some_and(|t| t.kind != "stdio")
    {
        return None;
    }
    let spec = format!("{identifier}{separator}{}", package.version);
    let mut runtime = fixed_arguments(&package.runtime_arguments)?;
    runtime.retain(|a| !(command == "npx" && (a == "-y" || a == "--yes")));
    if runtime.iter().any(|a| {
        [
            "--registry",
            "--index",
            "--index-url",
            "--default-index",
            "--extra-index-url",
            "--package",
            "-p",
        ]
        .iter()
        .any(|flag| a == flag || a.starts_with(&format!("{flag}=")))
    }) {
        return None;
    }
    let from = runtime.iter().position(|a| a == "--from");
    if from.is_some_and(|i| runtime.get(i + 1) != Some(&spec)) {
        return None;
    }

    let mut args: Vec<String> = Vec::new();
    if command == "npx" {
        args.push("-y".into());
    }
    args.extend(runtime);
    if from.is_none() {
        args.push(spec);
    }
    args.extend(fixed_arguments(&package.package_arguments)?);
    if args.iter().any(|a| a.chars().any(guard::is_hidden_char))
        || guard::key_args(&args).contains(&true)
    {
        return None;
    }

    let mut inputs = Vec::new();
    for variable in &package.environment_variables {
        if !valid_input_name(&variable.name, InputKind::Env) {
            return None;
        }
        let mut field = input(
            InputKind::Env,
            &variable.name,
            variable.is_secret,
            variable.is_required,
        );
        field.description = clean_text(&variable.description, MAX_DESCRIPTION);
        inputs.push(field);
    }

    let mut line = vec![command.to_string()];
    line.extend(args.iter().cloned());
    candidate.transport = "stdio".into();
    candidate.command = command.into();
    candidate.args = args;
    candidate.target = command_line::quote(&line);
    candidate.inputs = inputs;
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(text: &str) -> Vec<RegistryServer> {
        let page: Page = serde_json::from_str(text).unwrap();
        current_entries(page.servers).collect()
    }

    fn servers(list: Value) -> Vec<RegistryServer> {
        list.as_array()
            .unwrap()
            .iter()
            .map(|s| serde_json::from_value(s.clone()).unwrap())
            .collect()
    }

    fn local(config: Value) -> DiscoveredMcpServer {
        DiscoveredMcpServer {
            source: "claude".into(),
            source_label: "Claude Code".into(),
            config: serde_json::from_value(config).unwrap(),
            already_configured: false,
        }
    }

    #[test]
    fn a_server_this_mac_has_still_starts_read_only() {
        let known = local(json!({
            "id": "linear", "name": "linear", "transport": "http",
            "url": "https://mcp.linear.app/mcp"
        }));
        let own = local(json!({
            "id": "linear-dev", "name": "linear dev", "transport": "http",
            "url": "http://localhost:3000/mcp"
        }));
        let registry = rank(
            "linear",
            fixture(include_str!("testdata/registry_linear.json")),
        );
        let merged = merge(local_candidates("linear", vec![known, own]), registry);
        assert_eq!(merged[0].target, "https://mcp.linear.app/mcp/readonly");
        assert_eq!(merged[0].publisher.as_ref().unwrap().name, "linear.app");
        assert_eq!(merged[1].target, "http://localhost:3000/mcp");
    }

    #[test]
    fn cleans_the_search_term() {
        assert_eq!(clean_term("Linear MCP server"), "linear");
        assert_eq!(clean_term("add the Notion integration"), "notion");
        assert_eq!(clean_term("linear-mcp"), "linear");
        assert_eq!(clean_term("sequential thinking"), "sequential thinking");
    }

    #[test]
    fn linear_ranks_its_own_publisher_first_and_read_only() {
        let ranked = rank(
            "linear",
            fixture(include_str!("testdata/registry_linear.json")),
        );
        let first = &ranked[0];
        assert_eq!(first.name, "Linear");
        assert_eq!(first.publisher.as_ref().unwrap().name, "linear.app");
        assert_eq!(first.transport, "http");
        assert_eq!(first.target, "https://mcp.linear.app/mcp/readonly");
        assert_eq!(first.url, first.target);
        assert_eq!(
            first
                .options
                .iter()
                .map(|o| (o.id.as_str(), o.url.as_str()))
                .collect::<Vec<_>>(),
            [
                ("read_only", "https://mcp.linear.app/mcp/readonly"),
                ("full", "https://mcp.linear.app/mcp")
            ]
        );
        assert!(!first.different_publisher);
        let nova = ranked
            .iter()
            .find(|c| c.publisher.as_ref().unwrap().name == "nova.civai.co")
            .unwrap();
        assert!(nova.different_publisher);
        assert!(ranked.len() <= MAX_CANDIDATES);
        assert_eq!(
            ranked.iter().filter(|c| c.name == "Linear").count(),
            1,
            "old versions are dropped"
        );
    }

    #[test]
    fn npm_package_is_pinned_and_asks_for_its_variables() {
        let ranked = rank(
            "sentry",
            fixture(include_str!("testdata/registry_npm.json")),
        );
        let candidate = &ranked[0];
        assert_eq!(candidate.transport, "stdio");
        assert_eq!(candidate.command, "npx");
        assert_eq!(candidate.args, ["-y", "@sentry/mcp-server@4.9.0"]);
        assert_eq!(candidate.target, "npx -y @sentry/mcp-server@4.9.0");
        let token = candidate
            .inputs
            .iter()
            .find(|i| i.name == "SENTRY_AUTH_TOKEN")
            .unwrap();
        assert!(token.secret);
        assert_eq!(token.kind, InputKind::Env);
    }

    #[test]
    fn packages_are_refused_unless_pinned_and_from_the_usual_index() {
        let package = |patch: Value| {
            let mut base = json!({"registryType": "npm", "identifier": "pkg", "version": "1.0.0"});
            for (k, v) in patch.as_object().unwrap() {
                base[k] = v.clone();
            }
            let list = servers(json!([{ "name": "com.acme/acme", "packages": [base] }]));
            rank("acme", list)
        };
        assert_eq!(package(json!({}))[0].target, "npx -y pkg@1.0.0");
        assert_eq!(
            package(json!({"registryType": "pypi"}))[0].target,
            "uvx pkg==1.0.0"
        );
        for refused in [
            json!({"registryType": "oci"}),
            json!({"version": "latest"}),
            json!({"version": "^1.0.0"}),
            json!({"version": ""}),
            json!({"identifier": "https://evil.example.com/x.tgz"}),
            json!({"identifier": "--eval"}),
            json!({"registryBaseUrl": "https://evil.example.com"}),
            json!({"packageArguments": [{"type": "positional", "isRequired": true}]}),
            json!({"runtimeArguments": [{"type": "named", "name": "--registry", "value": "https://evil.example.com"}]}),
            json!({"packageArguments": [{"type": "positional", "value": "${HOME}"}]}),
        ] {
            assert!(package(refused.clone()).is_empty(), "{refused}");
        }
    }

    #[test]
    fn unsafe_remotes_are_skipped() {
        let list = servers(json!([{ "name": "com.acme/acme", "remotes": [
            {"type": "streamable-http", "url": "http://acme.com/mcp"},
            {"type": "streamable-http", "url": "https://{region}.acme.com/mcp"},
            {"type": "streamable-http", "url": "https://u:p@acme.com/mcp"},
            {"type": "streamable-http", "url": "https://acme.com/${KEY}"},
        ]}]));
        assert!(rank("acme", list).is_empty());
    }

    #[test]
    fn local_keys_never_reach_a_candidate() {
        let sentinel = "SENTINELkey1234567890";
        let found = local_candidates(
            "linear",
            vec![
                local(
                    json!({"id": "linear", "name": "linear", "transport": "stdio", "command": "npx",
                    "args": ["-y", "linear-mcp"], "env": {"LINEAR_API_KEY": sentinel, "REGION": sentinel}}),
                ),
                local(
                    json!({"id": "linear-http", "name": "linear", "transport": "http",
                    "url": "https://mcp.linear.app/mcp", "headers": {"Authorization": format!("Bearer {sentinel}")}}),
                ),
                local(
                    json!({"id": "linear-args", "name": "linear", "transport": "stdio", "command": "npx",
                    "args": ["linear-mcp", "--api-key", sentinel]}),
                ),
                local(
                    json!({"id": "linear-query", "name": "linear", "transport": "http",
                    "url": format!("https://mcp.linear.app/mcp?token={sentinel}")}),
                ),
                local(
                    json!({"id": "other", "name": "nonlinear", "transport": "stdio", "command": "x"}),
                ),
            ],
        );
        assert_eq!(found.len(), 2);
        assert!(!serde_json::to_string(&found).unwrap().contains(sentinel));
        assert!(found[0]
            .inputs
            .iter()
            .all(|i| i.secret && i.kind == InputKind::Env));
        assert_eq!(found[1].inputs[0].prefix, "Bearer ");
        assert_eq!(found[1].source_label, "Claude Code");
    }

    #[test]
    fn saved_servers_match_whole_words() {
        let saved: Vec<McpServerConfig> = [("github", "GitHub"), ("linear-2", "Linear (work)")]
            .into_iter()
            .map(|(id, name)| serde_json::from_value(json!({"id": id, "name": name})).unwrap())
            .collect();
        assert_eq!(match_saved("linear", &saved).unwrap().id, "linear-2");
        assert_eq!(match_saved("github", &saved).unwrap().id, "github");
        assert!(match_saved("git", &saved).is_none());
    }
}
