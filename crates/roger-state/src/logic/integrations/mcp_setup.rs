use super::text::{contains_ignore_case, is_word_byte, non_empty, starts_with_ignore_case};
use roger_protocol::{
    AgentStatusView, McpAccessBody, McpAuthNeed, McpCandidateSource, McpConnectErrorKind,
    McpGrantStatus, McpPublisherKind, McpSetup, McpSetupCandidate, McpSetupMode, McpSetupStep,
    McpSetupTest, Project,
};
use std::collections::BTreeMap;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectView {
    Contacting,
    Testing,
    Waiting,
    Form,
    Result,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialNeed {
    SignIn,
    Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInMethod {
    Browser,
    Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyField {
    pub name: String,
    pub label: String,
    pub secret: bool,
    pub required: bool,
    pub description: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessSelection {
    pub all_repos: bool,
    pub repos: Vec<String>,
    pub agents: Vec<String>,
}

/// What the person has entered on the card so far.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McpSetupForm {
    /// Set while the address or command input is showing.
    pub custom_text: Option<String>,
    pub method: Option<SignInMethod>,
    pub values: BTreeMap<String, String>,
    pub access: Option<AccessSelection>,
    pub agent_ids: Vec<String>,
    /// Chosen after a failed test; moves on to Access without one.
    pub add_anyway: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryActionId {
    Custom,
    Allow,
    SignIn,
    Values,
    Test,
    Finish,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryAction {
    pub id: PrimaryActionId,
    pub label: String,
    pub disabled: bool,
}

fn is_command(candidate: Option<&McpSetupCandidate>) -> bool {
    candidate.is_some_and(|c| c.transport == "stdio")
}

fn test_failed(setup: &McpSetup) -> bool {
    matches!(setup.test, Some(McpSetupTest::Failed { .. }))
}

pub fn selected_candidate(setup: &McpSetup) -> Option<&McpSetupCandidate> {
    let selected = setup.selected.as_deref()?;
    setup.candidates.iter().find(|c| c.id == selected)
}

pub fn setup_name(setup: &McpSetup) -> &str {
    setup
        .server
        .as_ref()
        .and_then(|server| non_empty(&server.name))
        .or_else(|| non_empty(setup.query.trim()))
        .or_else(|| selected_candidate(setup).and_then(|c| non_empty(&c.name)))
        .unwrap_or("MCP server")
}

pub fn setup_view(setup: &McpSetup, add_anyway: bool) -> McpSetupStep {
    match setup.step {
        McpSetupStep::Connect if add_anyway && test_failed(setup) => McpSetupStep::Access,
        McpSetupStep::Manage if setup.sign_in_expired => McpSetupStep::Connect,
        step => step,
    }
}

pub fn credential_need(setup: &McpSetup) -> Option<CredentialNeed> {
    if setup.auth == Some(McpAuthNeed::Key) {
        return Some(CredentialNeed::Key);
    }
    let candidate = selected_candidate(setup);
    // why: going back to Connect on a saved server contacts nothing, so there is no answer to wait for.
    let saved_without_credentials = setup.mode == McpSetupMode::Edit
        && setup.step == McpSetupStep::Connect
        && setup.auth.is_none()
        && setup.test.is_none();
    let test_wants_sign_in = matches!(
        &setup.test,
        Some(McpSetupTest::Failed { error }) if error.kind == McpConnectErrorKind::SignInRequired
    );
    let wants_sign_in = saved_without_credentials
        || setup.sign_in_expired
        || setup.auth == Some(McpAuthNeed::SignIn)
        || test_wants_sign_in;
    if wants_sign_in && !is_command(candidate) {
        return Some(CredentialNeed::SignIn);
    }
    candidate
        .is_some_and(|c| !c.inputs.is_empty())
        .then_some(CredentialNeed::Key)
}

pub fn connect_view(setup: &McpSetup) -> ConnectView {
    let unanswered = setup.auth.is_none() && !is_command(selected_candidate(setup));
    if setup.test == Some(McpSetupTest::Running) {
        return if unanswered {
            ConnectView::Contacting
        } else {
            ConnectView::Testing
        };
    }
    if setup.grant == McpGrantStatus::Waiting {
        return ConnectView::Waiting;
    }
    let untested = setup.test.is_none() && !setup.sign_in_expired;
    if untested && setup.grant == McpGrantStatus::SignedIn {
        return ConnectView::Testing;
    }
    if untested && unanswered && setup.mode == McpSetupMode::Add {
        return ConnectView::Contacting;
    }
    if credential_need(setup).is_some() {
        ConnectView::Form
    } else if setup.test.is_some() {
        ConnectView::Result
    } else {
        ConnectView::Testing
    }
}

pub fn key_fields(setup: &McpSetup) -> Vec<KeyField> {
    let label = |name: &str| {
        if name == "Authorization" {
            "API key".to_string()
        } else {
            name.to_string()
        }
    };
    let inputs = selected_candidate(setup).map_or(&[][..], |c| &c.inputs);
    if inputs.is_empty() {
        return vec![KeyField {
            name: "Authorization".to_string(),
            label: label("Authorization"),
            secret: true,
            required: true,
            description: String::new(),
        }];
    }
    inputs
        .iter()
        .map(|input| KeyField {
            name: input.name.clone(),
            label: label(&input.name),
            secret: input.secret,
            required: input.required,
            description: input.description.clone(),
        })
        .collect()
}

pub fn filled_values(
    fields: &[KeyField],
    values: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    fields
        .iter()
        .filter_map(|field| {
            let value = non_empty(values.get(&field.name)?.trim())?;
            Some((field.name.clone(), value.to_string()))
        })
        .collect()
}

fn values_ready(fields: &[KeyField], values: &BTreeMap<String, String>) -> bool {
    let filled = filled_values(fields, values);
    !filled.is_empty()
        && fields
            .iter()
            .all(|f| !f.required || filled.contains_key(&f.name))
}

fn trim_slash(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" => &path[..path.len().min(1)],
        trimmed => trimmed,
    }
}

pub fn initial_access(
    setup: &McpSetup,
    project_paths: &[&str],
    agent_ids: &[String],
) -> AccessSelection {
    if let Some(server) = &setup.server {
        return AccessSelection {
            all_repos: server.repos.is_empty(),
            repos: server.repos.clone(),
            agents: if server.agents.is_empty() {
                agent_ids.to_vec()
            } else {
                server.agents.clone()
            },
        };
    }
    let suggested = setup.suggested_repo.as_deref().and_then(|suggested| {
        project_paths
            .iter()
            .find(|path| trim_slash(path) == trim_slash(suggested))
    });
    AccessSelection {
        all_repos: project_paths.is_empty(),
        repos: suggested.map(|path| path.to_string()).into_iter().collect(),
        agents: agent_ids.to_vec(),
    }
}

pub fn access_ready(access: &AccessSelection, agent_ids: &[String]) -> bool {
    (access.all_repos || !access.repos.is_empty())
        && (agent_ids.is_empty() || !access.agents.is_empty())
}

/// An empty list means every repo or agent, including ones added later.
pub fn access_payload(access: &AccessSelection, agent_ids: &[String]) -> McpAccessBody {
    McpAccessBody {
        agents: if agent_ids.iter().all(|id| access.agents.contains(id)) {
            Vec::new()
        } else {
            access.agents.clone()
        },
        repos: if access.all_repos {
            Vec::new()
        } else {
            access.repos.clone()
        },
        allow_failed: None,
    }
}

pub fn primary_action(setup: &McpSetup, form: &McpSetupForm) -> Option<PrimaryAction> {
    use PrimaryActionId::{Allow, Custom, Done, Finish, SignIn, Test, Values};
    let action = |id, label: &str, disabled| {
        Some(PrimaryAction {
            id,
            label: label.to_string(),
            disabled,
        })
    };
    let name = setup_name(setup);
    match setup_view(setup, form.add_anyway) {
        McpSetupStep::Lookup | McpSetupStep::Unknown => None,
        McpSetupStep::Address => {
            if let Some(text) = &form.custom_text {
                return action(Custom, "Use this", text.trim().is_empty());
            }
            let candidate = selected_candidate(setup)?;
            let label = if is_command(Some(candidate)) {
                "Allow this command"
            } else {
                "Allow this address"
            };
            action(Allow, label, false)
        }
        McpSetupStep::Connect => {
            let need = match connect_view(setup) {
                ConnectView::Form => credential_need(setup),
                ConnectView::Result => None,
                _ => return None,
            };
            match need {
                Some(CredentialNeed::SignIn) if form.method != Some(SignInMethod::Key) => {
                    action(SignIn, &format!("Sign in to {name}"), false)
                }
                Some(_) => action(
                    Values,
                    "Connect",
                    !values_ready(&key_fields(setup), &form.values),
                ),
                None if matches!(setup.test, Some(McpSetupTest::Passed { .. })) => {
                    action(Test, "Continue", false)
                }
                None => action(Test, "Try again", false),
            }
        }
        McpSetupStep::Access => action(
            Finish,
            &format!("Add {name}"),
            !form
                .access
                .as_ref()
                .is_some_and(|access| access_ready(access, &form.agent_ids)),
        ),
        McpSetupStep::Manage => action(Done, "Done", false),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrailState {
    Done,
    Current,
    Todo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrailStep {
    pub label: &'static str,
    pub state: TrailState,
}

pub fn step_trail(setup: &McpSetup, view: McpSetupStep) -> Vec<TrailStep> {
    if view == McpSetupStep::Manage {
        return vec![TrailStep {
            label: "Connected",
            state: TrailState::Done,
        }];
    }
    let first = if is_command(selected_candidate(setup)) {
        "Command"
    } else {
        "Address"
    };
    let labels = [first, "Connect", "Access"];
    let shown = if setup.mode == McpSetupMode::Edit {
        2
    } else {
        3
    };
    let current = match view {
        McpSetupStep::Connect => 1,
        McpSetupStep::Access => 2,
        _ => 0,
    };
    labels
        .into_iter()
        .take(shown)
        .enumerate()
        .map(|(index, label)| TrailStep {
            label,
            state: match index.cmp(&current) {
                std::cmp::Ordering::Less => TrailState::Done,
                std::cmp::Ordering::Equal => TrailState::Current,
                std::cmp::Ordering::Greater => TrailState::Todo,
            },
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TargetParts<'a> {
    pub before: &'a str,
    pub host: &'a str,
    pub after: &'a str,
}

fn authority_start(url: &str) -> Option<usize> {
    let scheme = url.find("://")?;
    let bytes = &url.as_bytes()[..scheme];
    let valid = bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(b));
    valid.then_some(scheme + "://".len())
}

fn host_len(text: &str) -> usize {
    if text.starts_with('[') {
        if let Some(close) = text.find(']') {
            return close + 1;
        }
    }
    text.find(['/', '?', '#', '\\', ':', '@'])
        .unwrap_or(text.len())
}

/// Splits a URL around its host, so the card can show who it really goes to.
pub fn split_target(url: &str) -> TargetParts<'_> {
    let whole = TargetParts {
        before: url,
        host: "",
        after: "",
    };
    let Some(start) = authority_start(url) else {
        return whole;
    };
    // why: backslashes end the authority for browsers, so they can't be part of the userinfo or host.
    let authority = &url[start..];
    let authority = &authority[..authority
        .find(['/', '?', '#', '\\'])
        .unwrap_or(authority.len())];
    let after_userinfo = authority.rmatch_indices('@').map(|(at, _)| at + 1);
    for offset in after_userinfo.chain([0]) {
        let host_start = start + offset;
        let len = host_len(&url[host_start..]);
        if len > 0 {
            return TargetParts {
                before: &url[..host_start],
                host: &url[host_start..host_start + len],
                after: &url[host_start + len..],
            };
        }
    }
    whole
}

pub fn host_of(url: &str) -> &str {
    non_empty(split_target(url).host).unwrap_or(url)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandPiece<'a> {
    pub text: &'a str,
    pub strong: bool,
}

/// The command line in pieces that join back to it, marking the program and the package.
pub fn split_command(target: &str) -> Vec<CommandPiece<'_>> {
    let mut pieces = Vec::new();
    let mut rest = target;
    let mut is_program = true;
    let mut package_marked = false;
    while let Some(first) = rest.chars().next() {
        let is_space = first.is_whitespace();
        let end = rest
            .find(|c: char| c.is_whitespace() != is_space)
            .unwrap_or(rest.len());
        let (text, tail) = rest.split_at(end);
        rest = tail;
        let strong = if is_space {
            false
        } else if std::mem::take(&mut is_program) {
            true
        } else {
            let is_package = !package_marked && !text.starts_with('-');
            package_marked |= is_package;
            is_package
        };
        pieces.push(CommandPiece { text, strong });
    }
    pieces
}

fn is_exact_version(version: &str) -> bool {
    let (numbers, tag) = match version.split_once('-') {
        Some((numbers, tag)) => (numbers, Some(tag)),
        None => (version, None),
    };
    let parts: Vec<&str> = numbers.split('.').collect();
    matches!(parts.len(), 2 | 3)
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && tag
            .is_none_or(|tag| !tag.is_empty() && tag.bytes().all(|b| is_word_byte(b) || b == b'.'))
}

fn arg_version(arg: &str) -> Option<&str> {
    let unscoped = arg.strip_prefix('@').unwrap_or(arg);
    let name_end = unscoped.find(|c: char| c == '@' || c == '=' || c.is_whitespace())?;
    let after = &unscoped[name_end..];
    let version = after
        .strip_prefix('@')
        .or_else(|| after.strip_prefix("=="))
        .filter(|_| name_end > 0)?;
    let version = version.strip_prefix('v').unwrap_or(version);
    is_exact_version(version).then_some(version)
}

pub fn pinned_version(args: &[String]) -> Option<&str> {
    args.iter()
        .filter(|arg| !arg.starts_with('-'))
        .find_map(|arg| arg_version(arg))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublisherLine {
    pub lead: String,
    pub name: Option<String>,
}

pub fn publisher_line(candidate: &McpSetupCandidate) -> Option<PublisherLine> {
    let what = if is_command(Some(candidate)) {
        "command"
    } else {
        "address"
    };
    let line = |lead: String| PublisherLine { lead, name: None };
    Some(match candidate.source {
        McpCandidateSource::Local => line(format!(
            "Found in your {} settings.",
            non_empty(&candidate.source_label).unwrap_or("local")
        )),
        McpCandidateSource::Typed => line(format!("You entered this {what}.")),
        McpCandidateSource::Saved => line(format!("The {what} saved now.")),
        McpCandidateSource::Registry => match &candidate.publisher {
            None => line("Listed in the public MCP registry.".to_string()),
            Some(publisher) => PublisherLine {
                lead: format!(
                    "Listed in the public MCP registry by {}",
                    if publisher.kind == McpPublisherKind::Domain {
                        "the owner of"
                    } else {
                        "the GitHub account"
                    }
                ),
                name: Some(publisher.name.clone()),
            },
        },
        McpCandidateSource::Unknown => return None,
    })
}

pub fn builtin_note(builtin: Option<&str>, name: &str) -> Option<String> {
    match builtin? {
        "linear" => Some("Roger can already list, read, comment on and update Linear issues without this. Add it if you also want projects, documents and cycles.".to_string()),
        "slack" => Some(format!("Roger can already list channels, read history and post to Slack without this. Add it if you need more from {name}.")),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectErrorText {
    pub title: &'static str,
    pub fix: &'static str,
}

pub fn connect_error_text(kind: McpConnectErrorKind) -> ConnectErrorText {
    let (title, fix) = match kind {
        McpConnectErrorKind::Unreachable => (
            "Roger couldn't reach the server.",
            "Check the address and your internet connection.",
        ),
        McpConnectErrorKind::SignInRequired => {
            ("The server needs you to sign in.", "Sign in below.")
        }
        McpConnectErrorKind::Refused => (
            "The server refused the connection.",
            "Check the API key, or sign in again.",
        ),
        McpConnectErrorKind::CommandNotFound => (
            "The command wasn't found on this Mac.",
            "Install the program it starts with, or change the command.",
        ),
        McpConnectErrorKind::TimedOut => (
            "The server took too long to answer.",
            "Try again in a moment.",
        ),
        McpConnectErrorKind::NotMcp => (
            "It answered, but not as an MCP server.",
            "Check that the address or command is the right one.",
        ),
        McpConnectErrorKind::Failed | McpConnectErrorKind::Unknown => {
            ("The connection test failed.", "Try again.")
        }
    };
    ConnectErrorText { title, fix }
}

/// Sign-in pages must be https; plain http is only for a server on this Mac.
pub fn is_safe_auth_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|parsed| match parsed.scheme() {
        "https" => true,
        "http" => matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")),
        _ => false,
    })
}

const TOKEN_PREFIXES: [&str; 11] = [
    "lin_api_",
    "sk-",
    "ghp_",
    "gho_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "xapp-",
    "ntn_",
    "glpat-",
    "secret_",
];

fn run_of(bytes: &[u8], allowed: impl Fn(u8) -> bool) -> &[u8] {
    let len = bytes.iter().take_while(|b| allowed(**b)).count();
    &bytes[..len]
}

fn is_token_byte(b: u8) -> bool {
    is_word_byte(b) || b == b'-'
}

fn starts_with_secret(text: &[u8]) -> bool {
    for prefix in TOKEN_PREFIXES {
        let Some(rest) = text.strip_prefix(prefix.as_bytes()) else {
            continue;
        };
        let found = if prefix == "secret_" {
            let run = run_of(rest, |b| b.is_ascii_alphanumeric());
            run.len() >= 16 && run.iter().any(u8::is_ascii_digit)
        } else {
            let run = run_of(rest, is_token_byte);
            run.len() >= 10
                && run
                    .iter()
                    .any(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        };
        if found {
            return true;
        }
    }
    if let Some(rest) = text.strip_prefix(b"AKIA") {
        let run = run_of(rest, is_word_byte);
        return run.len() == 16
            && run
                .iter()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase());
    }
    if let Some(rest) = text.strip_prefix(b"AIza") {
        return run_of(rest, is_token_byte).len() >= 30;
    }
    if let Some(rest) = text.strip_prefix(b"eyJ") {
        let header = run_of(rest, is_token_byte);
        return header.len() >= 8
            && rest[header.len()..]
                .strip_prefix(b".")
                .is_some_and(|payload| run_of(payload, is_token_byte).len() >= 4);
    }
    if text.len() > 6 && text[..6].eq_ignore_ascii_case(b"bearer") {
        let rest = &text[6..];
        let value = rest.trim_ascii_start();
        return value.len() < rest.len()
            && run_of(value, |b| {
                b.is_ascii_alphanumeric() || b"._~+/=-".contains(&b)
            })
            .len()
                >= 16;
    }
    false
}

fn word_starts(text: &str) -> impl Iterator<Item = usize> + '_ {
    let bytes = text.as_bytes();
    (0..bytes.len())
        .filter(|&at| is_word_byte(bytes[at]) && (at == 0 || !is_word_byte(bytes[at - 1])))
}

fn contains_uuid(token: &[u8]) -> bool {
    const LEN: usize = 36;
    token.windows(LEN).any(|window| {
        window.iter().enumerate().all(|(at, b)| {
            if matches!(at, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    })
}

fn looks_random(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.len() < 32 || !bytes.iter().all(|b| is_token_byte(*b) || *b == b'+') {
        return false;
    }
    let is_git_sha = matches!(bytes.len(), 40 | 64) && bytes.iter().all(u8::is_ascii_hexdigit);
    if is_git_sha || contains_uuid(bytes) {
        return false;
    }
    // why: slugs and branch names mix letters and digits too, but only across short words.
    token.split(['_', '+', '-']).any(|run| {
        run.len() >= 12
            && run.bytes().any(|b| b.is_ascii_alphabetic())
            && run.bytes().any(|b| b.is_ascii_digit())
    })
}

fn is_url(word: &str) -> bool {
    authority_start(word).is_some_and(|start| start < word.len())
}

fn without_url(word: &str) -> &str {
    word_starts(word)
        .find(|&at| is_url(&word[at..]))
        .map_or(word, |at| &word[..at])
}

pub fn looks_like_secret(text: &str) -> bool {
    word_starts(text).any(|at| starts_with_secret(&text.as_bytes()[at..]))
        || text
            .split_whitespace()
            .map(without_url)
            .flat_map(|word| word.split(|c: char| "\"'`()<>[]{},;=:|".contains(c)))
            .any(|token| {
                looks_random(
                    token
                        .trim_start_matches('.')
                        .trim_end_matches(['.', '!', '?']),
                )
            })
}

fn mentions_api_key(text: &str) -> bool {
    text.char_indices()
        .filter(|(at, _)| starts_with_ignore_case(&text[*at..], "api"))
        .any(|(at, _)| {
            let rest = &text[at + "api".len()..];
            let joined = rest
                .strip_prefix(|c: char| c.is_whitespace() || c == '_' || c == '-')
                .unwrap_or(rest);
            starts_with_ignore_case(joined, "key")
        })
}

pub fn is_mcp_secret_message(text: &str) -> bool {
    (contains_ignore_case(text, "mcp")
        || contains_ignore_case(text, "integration")
        || mentions_api_key(text))
        && looks_like_secret(text)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoChoice {
    pub path: String,
    pub label: String,
    pub suggested: bool,
}

pub fn repo_choices(setup: &McpSetup, projects: &[Project]) -> Vec<RepoChoice> {
    let suggested = setup.suggested_repo.as_deref().map(trim_slash);
    let mut choices: Vec<RepoChoice> = projects
        .iter()
        .map(|project| RepoChoice {
            path: project.path.clone(),
            label: project.name.clone(),
            suggested: Some(trim_slash(&project.path)) == suggested,
        })
        .collect();
    // why: a saved repo that is no longer a project still has to be visible to be kept or removed.
    let saved = setup.server.as_ref().map_or(&[][..], |s| &s.repos);
    choices.extend(
        saved
            .iter()
            .filter(|path| {
                !projects
                    .iter()
                    .any(|project| trim_slash(&project.path) == trim_slash(path))
            })
            .map(|path| RepoChoice {
                path: path.clone(),
                label: path.clone(),
                suggested: false,
            }),
    );
    choices.sort_by_key(|choice| !choice.suggested);
    choices
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentChoice {
    pub id: String,
    pub label: String,
}

pub fn agent_choices(setup: &McpSetup, agents: &[AgentStatusView]) -> Vec<AgentChoice> {
    let choice = |id: &str, label: &str| AgentChoice {
        id: id.to_string(),
        label: label.to_string(),
    };
    let enabled = agents.iter().filter(|a| a.enabled);
    let saved = setup.server.as_ref().map_or(&[][..], |s| &s.agents);
    enabled
        .map(|a| choice(&a.id, &a.name))
        .chain(
            saved
                .iter()
                .filter(|id| !agents.iter().any(|a| a.enabled && a.id == **id))
                .map(|id| {
                    let known = agents.iter().find(|a| a.id == *id);
                    choice(id, known.map_or(id, |a| &a.name))
                }),
        )
        .collect()
}

pub fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{McpConnectError, McpPublisher, McpSavedServer};

    const URL_TARGET: &str = "https://mcp.linear.app/mcp/readonly";

    fn candidate() -> McpSetupCandidate {
        McpSetupCandidate {
            id: "c1".to_string(),
            source: McpCandidateSource::Registry,
            name: "Linear".to_string(),
            publisher: Some(McpPublisher {
                kind: McpPublisherKind::Domain,
                name: "linear.app".to_string(),
            }),
            transport: "http".to_string(),
            url: URL_TARGET.to_string(),
            target: URL_TARGET.to_string(),
            ..McpSetupCandidate::default()
        }
    }

    fn command() -> McpSetupCandidate {
        McpSetupCandidate {
            transport: "stdio".to_string(),
            url: String::new(),
            target: "npx x".to_string(),
            ..candidate()
        }
    }

    fn setup(step: McpSetupStep) -> McpSetup {
        McpSetup {
            id: "s1".to_string(),
            step,
            query: "Linear".to_string(),
            candidates: vec![candidate()],
            selected: Some("c1".to_string()),
            suggested_repo: Some("/code/roger".to_string()),
            ..McpSetup::default()
        }
    }

    fn connecting(auth: Option<McpAuthNeed>) -> McpSetup {
        McpSetup {
            auth,
            ..setup(McpSetupStep::Connect)
        }
    }

    fn action_id(setup: &McpSetup, form: &McpSetupForm) -> Option<PrimaryActionId> {
        primary_action(setup, form).map(|action| action.id)
    }

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    fn failed(kind: McpConnectErrorKind) -> Option<McpSetupTest> {
        Some(McpSetupTest::Failed {
            error: McpConnectError {
                kind,
                message: String::new(),
            },
        })
    }

    #[test]
    fn flags_pasted_keys() {
        for secret in [
            "lin_api_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6",
            "sk-proj-Ab12Cd34Ef56Gh78",
            "ghp_16C7e42F292c6912E7710c838347Ae178B4a",
            "github_pat_11ABCDEFG0123456789_abcdefgh",
            "xoxb-1234567890-ABCDEFabcdef",
            "ntn_4f9aB2c8D1e7F3a6B5c0",
            // why: split so GitHub push protection does not mistake this fake token for a real one.
            concat!("glpat-", "Ab12Cd34Ef56Gh78Ij90"),
            "AKIAIOSFODNN7EXAMPLE",
            "AIzaSyD-1234567890abcdefghijklmnopqrstuv",
            "Bearer abcdefgh12345678",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
            "key: 9f8Ab2Cd4Ef6Gh8Ij0Kl2Mn4Op6Qr8St0",
            "secret_abcdefgh12345678",
            "鍵はlin_api_a1B2c3D4e5F6g7H8i9J0です",
        ] {
            assert!(looks_like_secret(secret), "{secret}");
        }
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "I want a Linear MCP",
            "see https://mcp.linear.app/mcp/a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6",
            "(https://mcp.linear.app/mcp/a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6)",
            "the file is src/lib/components/orchestrator/McpSetupAccessStep2.svelte",
            "task otask_86435728-ba3b-4eeb-acc8-f67adc01343e",
            "revert 4541130a9c0e1b2d3f4a5b6c7d8e9f0a1b2c3d4e",
            "finish ABC-1234 on fix/reject-missing-project-folders-v2",
            "branch reject-missing-project-folders-2026-12-23",
            "run the task-management integration",
        ] {
            assert!(!looks_like_secret(text), "{text}");
        }
    }

    #[test]
    fn only_blocks_messages_about_mcp_or_keys() {
        let key = "lin_api_a1B2c3D4e5F6g7H8i9J0";
        assert!(is_mcp_secret_message(&format!(
            "add the Linear MCP with {key}"
        )));
        assert!(is_mcp_secret_message(&format!("LINEAR_API_KEY={key}")));
        assert!(!is_mcp_secret_message(&format!("rotate {key}")));
        assert!(!is_mcp_secret_message("I want a Linear MCP"));
    }

    #[test]
    fn the_real_host_is_picked_out() {
        for (url, host) in [
            (URL_TARGET, "mcp.linear.app"),
            ("https://linear.app@evil.example/mcp", "evil.example"),
            ("https://a@linear.app@evil.example/mcp", "evil.example"),
            ("https://evil.example\\@linear.app/mcp", "evil.example"),
            ("http://[::1]:8080/mcp", "[::1]"),
            ("https://例え.jp/mcp", "例え.jp"),
            ("not a url", ""),
        ] {
            let parts = split_target(url);
            assert_eq!(parts.host, host);
            assert_eq!(
                format!("{}{}{}", parts.before, parts.host, parts.after),
                url
            );
        }
        assert_eq!(host_of("npx x"), "npx x");
    }

    #[test]
    fn a_command_line_stays_whole_with_its_program_and_package_marked() {
        let target = "npx -y '@acme/notes-mcp@1.4.2'  --root /tmp";
        let parts = split_command(target);
        assert_eq!(parts.iter().map(|p| p.text).collect::<String>(), target);
        let strong: Vec<_> = parts.iter().filter(|p| p.strong).map(|p| p.text).collect();
        assert_eq!(strong, ["npx", "'@acme/notes-mcp@1.4.2'"]);
        for (package, version) in [
            ("@acme/notes-mcp@1.4.2", Some("1.4.2")),
            ("@acme/notes-mcp@latest", None),
            ("notes==v2.0-beta.1", Some("2.0-beta.1")),
            ("notes", None),
        ] {
            assert_eq!(pinned_version(&strings(&["-y", package])), version);
        }
    }

    #[test]
    fn only_https_or_local_sign_in_pages_open() {
        assert!(is_safe_auth_url("https://linear.app/oauth"));
        assert!(is_safe_auth_url("http://127.0.0.1:9000/oauth"));
        assert!(is_safe_auth_url("http://[::1]:9000/oauth"));
        assert!(!is_safe_auth_url("http://linear.app/oauth"));
        assert!(!is_safe_auth_url("javascript:alert(1)"));
    }

    #[test]
    fn allows_an_address_or_a_command() {
        let address = setup(McpSetupStep::Address);
        let label = |setup: &McpSetup| {
            primary_action(setup, &McpSetupForm::default())
                .unwrap()
                .label
        };
        assert_eq!(label(&address), "Allow this address");
        let with_command = McpSetup {
            candidates: vec![command()],
            ..address.clone()
        };
        assert_eq!(label(&with_command), "Allow this command");
        let typing = McpSetupForm {
            custom_text: Some(" ".to_string()),
            ..McpSetupForm::default()
        };
        assert_eq!(
            primary_action(&address, &typing),
            Some(PrimaryAction {
                id: PrimaryActionId::Custom,
                label: "Use this".to_string(),
                disabled: true,
            })
        );
    }

    #[test]
    fn connects_according_to_what_the_server_asked_for() {
        let sign_in = connecting(Some(McpAuthNeed::SignIn));
        assert_eq!(connect_view(&connecting(None)), ConnectView::Contacting);
        assert_eq!(connect_view(&sign_in), ConnectView::Form);
        let waiting = McpSetup {
            grant: McpGrantStatus::Waiting,
            ..sign_in.clone()
        };
        assert_eq!(connect_view(&waiting), ConnectView::Waiting);
        let running = McpSetup {
            test: Some(McpSetupTest::Running),
            ..sign_in.clone()
        };
        assert_eq!(connect_view(&running), ConnectView::Testing);
        assert_eq!(
            action_id(&sign_in, &McpSetupForm::default()),
            Some(PrimaryActionId::SignIn)
        );

        let key = connecting(Some(McpAuthNeed::Key));
        let empty = primary_action(&key, &McpSetupForm::default()).unwrap();
        assert_eq!((empty.id, empty.disabled), (PrimaryActionId::Values, true));
        let filled = McpSetupForm {
            values: BTreeMap::from([("Authorization".to_string(), "x".to_string())]),
            ..McpSetupForm::default()
        };
        let ready = primary_action(&key, &filled).unwrap();
        assert_eq!((ready.id, ready.disabled), (PrimaryActionId::Values, false));
    }

    #[test]
    fn a_saved_server_without_credentials_offers_a_sign_in() {
        let saved = McpSetup {
            mode: McpSetupMode::Edit,
            ..connecting(None)
        };
        assert_eq!(connect_view(&saved), ConnectView::Form);
        assert_eq!(
            action_id(&saved, &McpSetupForm::default()),
            Some(PrimaryActionId::SignIn)
        );
        let by_key = McpSetupForm {
            method: Some(SignInMethod::Key),
            ..McpSetupForm::default()
        };
        assert_eq!(action_id(&saved, &by_key), Some(PrimaryActionId::Values));
    }

    #[test]
    fn contacting_until_the_server_has_answered() {
        for mode in [McpSetupMode::Add, McpSetupMode::Edit] {
            let running = McpSetup {
                mode,
                test: Some(McpSetupTest::Running),
                ..connecting(None)
            };
            assert_eq!(connect_view(&running), ConnectView::Contacting);
            let answered = McpSetup {
                auth: Some(McpAuthNeed::SignIn),
                ..running
            };
            assert_eq!(connect_view(&answered), ConnectView::Testing);
        }
        let local = McpSetup {
            candidates: vec![command()],
            test: Some(McpSetupTest::Running),
            ..connecting(None)
        };
        assert_eq!(connect_view(&local), ConnectView::Testing);
    }

    #[test]
    fn an_expired_sign_in_is_asked_for_again() {
        let expired = McpSetup {
            mode: McpSetupMode::Edit,
            sign_in_expired: true,
            ..setup(McpSetupStep::Manage)
        };
        assert_eq!(
            action_id(&expired, &McpSetupForm::default()),
            Some(PrimaryActionId::SignIn)
        );
    }

    #[test]
    fn every_repo_and_agent_is_sent_as_empty_lists() {
        let agent_ids = strings(&["claude", "agy"]);
        let everything = AccessSelection {
            all_repos: true,
            repos: strings(&["/a"]),
            agents: agent_ids.clone(),
        };
        assert_eq!(
            access_payload(&everything, &agent_ids),
            McpAccessBody::default()
        );
        let some = AccessSelection {
            all_repos: false,
            repos: strings(&["/a"]),
            agents: strings(&["agy"]),
        };
        assert_eq!(
            access_payload(&some, &agent_ids),
            McpAccessBody {
                agents: strings(&["agy"]),
                repos: strings(&["/a"]),
                allow_failed: None,
            }
        );
    }

    #[test]
    fn adding_anyway_moves_a_failed_test_to_access() {
        let refused = McpSetup {
            test: failed(McpConnectErrorKind::Refused),
            ..connecting(Some(McpAuthNeed::None))
        };
        assert_eq!(setup_view(&refused, false), McpSetupStep::Connect);
        assert_eq!(connect_view(&refused), ConnectView::Result);
        let retry = primary_action(&refused, &McpSetupForm::default()).unwrap();
        assert_eq!(retry.label, "Try again");
        let form = McpSetupForm {
            add_anyway: true,
            access: Some(initial_access(&refused, &["/code/roger/", "/x"], &[])),
            ..McpSetupForm::default()
        };
        assert_eq!(form.access.as_ref().unwrap().repos, ["/code/roger/"]);
        assert_eq!(
            primary_action(&refused, &form),
            Some(PrimaryAction {
                id: PrimaryActionId::Finish,
                label: "Add Linear".to_string(),
                disabled: false,
            })
        );
        let trail = step_trail(&refused, setup_view(&refused, true));
        assert_eq!(
            trail.iter().map(|s| (s.label, s.state)).collect::<Vec<_>>(),
            [
                ("Address", TrailState::Done),
                ("Connect", TrailState::Done),
                ("Access", TrailState::Current)
            ]
        );
    }

    #[test]
    fn a_saved_server_keeps_repos_and_agents_that_are_gone() {
        let saved = McpSetup {
            server: Some(McpSavedServer {
                repos: strings(&["/code/gone", "/code/roger/"]),
                agents: strings(&["agy", "removed"]),
                ..McpSavedServer::default()
            }),
            ..setup(McpSetupStep::Access)
        };
        let project = |name: &str, path: &str| Project {
            name: name.to_string(),
            path: path.to_string(),
            ..Project::default()
        };
        let repos = repo_choices(
            &saved,
            &[
                project("vision-web", "/code/vision-web"),
                project("roger", "/code/roger"),
            ],
        );
        assert_eq!(
            repos
                .iter()
                .map(|r| (r.label.as_str(), r.suggested))
                .collect::<Vec<_>>(),
            [
                ("roger", true),
                ("vision-web", false),
                ("/code/gone", false)
            ]
        );
        let agent = |id: &str, name: &str, enabled| AgentStatusView {
            id: id.to_string(),
            name: name.to_string(),
            enabled,
            ..AgentStatusView::default()
        };
        let agents = agent_choices(
            &saved,
            &[
                agent("claude", "Claude", true),
                agent("agy", "Antigravity", false),
            ],
        );
        assert_eq!(
            agents.iter().map(|a| a.label.as_str()).collect::<Vec<_>>(),
            ["Claude", "Antigravity", "removed"]
        );
    }

    #[test]
    fn copy_names_the_publisher_and_joins_names() {
        let line = publisher_line(&candidate()).unwrap();
        assert_eq!(
            line.lead,
            "Listed in the public MCP registry by the owner of"
        );
        assert_eq!(line.name.as_deref(), Some("linear.app"));
        assert_eq!(join_names(&strings(&["a", "b", "c"])), "a, b and c");
        assert_eq!(join_names(&strings(&["a"])), "a");
        assert_eq!(join_names(&[]), "");
        assert!(builtin_note(Some("slack"), "Slack MCP")
            .unwrap()
            .ends_with("more from Slack MCP."));
        assert_eq!(builtin_note(None, "x"), None);
    }
}
