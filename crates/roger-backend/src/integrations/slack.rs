//! Slack Web API client acting as the owner: token choice, names, conversations, the DM gate and
//! approval-ready posting.

use crate::db::Database;
use crate::events::EventHub;
use crate::integrations::approval_gate::{ApprovalGate, ApprovalOutcome};
use crate::integrations::external::ExternalIntegrations;
use crate::models::AppSettings;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const PAGE_LIMIT: &str = "200";
const MAX_PAGES: usize = 25;
const NAME_TTL: Duration = Duration::from_secs(3600);
const AUTH_TTL: Duration = Duration::from_secs(3600);
const FAILURE_TTL: Duration = Duration::from_secs(60);
const AUTH_FAILURE_TTL: Duration = Duration::from_secs(30);
const CONVERSATIONS_TTL: Duration = Duration::from_secs(60);
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LOOKUPS_PER_REQUEST: usize = 20;
const MAX_RETRIES: usize = 2;
const MAX_RETRY_WAIT_SECS: u64 = 10;
const MAX_DIRECT_PAGES: usize = 5;
const SYSTEM_SUBTYPES: [&str; 14] = [
    "channel_join",
    "channel_leave",
    "channel_topic",
    "channel_purpose",
    "channel_name",
    "channel_archive",
    "channel_unarchive",
    "group_join",
    "group_leave",
    "group_topic",
    "group_purpose",
    "group_name",
    "group_archive",
    "group_unarchive",
];

const DM_ACCESS_ACTION: &str = "slack.dm_access";
const REFUSED_TOKEN_CODES: [&str; 5] = [
    "invalid_auth",
    "not_authed",
    "token_revoked",
    "token_expired",
    "account_inactive",
];
const NOT_CONFIGURED: &str = "Slack is not configured. Add a Slack user token in Settings → Integrations or set SLACK_USER_TOKEN.";
const DM_REFUSED: &str = "The user did not allow this chat to read Slack direct messages. Do not try again unless the user asks you to.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenKind {
    User,
    Bot,
}

struct SlackToken {
    secret: String,
    kind: TokenKind,
}

/// A user token always wins, so a failing one is reported instead of quietly acting as the bot.
fn choose_token(
    settings: &AppSettings,
    env: impl Fn(&str) -> Option<String>,
) -> Option<SlackToken> {
    let saved = |v: &str| Some(v.trim().to_string()).filter(|s| !s.is_empty());
    let user = saved(&settings.slack_user_token).or_else(|| env("SLACK_USER_TOKEN"));
    if let Some(secret) = user {
        return Some(SlackToken {
            secret,
            kind: TokenKind::User,
        });
    }
    saved(&settings.slack_bot_token)
        .or_else(|| env("SLACK_BOT_TOKEN"))
        .map(|secret| {
            // User tokens saved before the user-token setting existed still sit in the bot slot.
            let kind = if secret.starts_with("xoxp-") {
                TokenKind::User
            } else {
                TokenKind::Bot
            };
            SlackToken { secret, kind }
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Channel,
    PrivateChannel,
    Dm,
    GroupDm,
    Unknown,
}

impl ConversationKind {
    pub fn is_direct(self) -> bool {
        matches!(self, Self::Dm | Self::GroupDm)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Channel => "channel",
            Self::PrivateChannel => "private_channel",
            Self::Dm => "dm",
            Self::GroupDm => "group_dm",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlackChannel {
    pub id: String,
    pub name: String,
    pub topic: String,
    pub member_count: usize,
    pub kind: ConversationKind,
    /// The other person in a DM, which is what a `<@ID>` mention takes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlackMessage {
    pub ts: String,
    pub channel: String,
    pub user: String,
    pub author: String,
    pub is_app: bool,
    pub text: String,
    pub thread_ts: Option<String>,
    pub reply_count: usize,
    pub created_at: String,
}

/// A message as the in-app conversation view shows it; agents never receive these extra fields.
#[derive(Debug, Clone, Serialize)]
pub struct SlackThreadMessage {
    #[serde(flatten)]
    pub message: SlackMessage,
    pub is_self: bool,
    pub has_files: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SlackPostReq {
    pub channel: String,
    pub text: String,
    pub thread_ts: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackAccount {
    pub user: String,
    pub team: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlackStatus {
    pub configured: bool,
    pub token_kind: Option<TokenKind>,
    pub account: Option<SlackAccount>,
    pub error: Option<String>,
}

/// A post resolved to exactly what the user is shown. Approval can change the text and the
/// destination, never the thread.
#[derive(Debug, Clone)]
pub struct PreparedSlackPost {
    pub channel: String,
    pub text: String,
    pub thread_ts: Option<String>,
    pub summary: String,
    pub payload: Value,
    mentions: Vec<SlackMention>,
    pub recipient: SlackRecipient,
}

#[derive(Debug, Clone, Serialize)]
struct SlackMention {
    id: String,
    name: String,
}

/// What to send once the user has approved.
#[derive(Debug, Clone)]
pub struct ApprovedSlackPost {
    pub channel: String,
    pub text: String,
    pub thread_ts: Option<String>,
    /// The new destination's name, when the user picked a different one.
    pub redirected_to: Option<String>,
    /// Where it goes after any change; `None` when nothing was looked up beforehand.
    pub recipient: Option<SlackRecipient>,
    /// The text as a person reads it, with people named instead of their IDs.
    pub shown_text: String,
}

impl ApprovedSlackPost {
    pub fn response(&self, edited: bool, channel: &str, message: &SlackMessage) -> Value {
        let mut response = json!({
            "approved": true,
            "edited": edited,
            "channel": channel,
            "message": message,
        });
        if let Some(to) = &self.redirected_to {
            response["channel_changed"] = json!(true);
            response["sent_to"] = json!(to);
        }
        response
    }
}

#[derive(Debug)]
pub enum SlackReadError {
    Denied(String),
    Failed(String),
}

impl SlackReadError {
    pub fn into_message(self) -> String {
        match self {
            Self::Denied(m) | Self::Failed(m) => m,
        }
    }
}

impl From<String> for SlackReadError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

/// Why a Slack call made for the user's own screens did not work.
#[derive(Debug)]
pub enum SlackFailure {
    BadInput(String),
    RateLimited { message: String, retry_after: u64 },
    Upstream(String),
}

impl SlackFailure {
    pub fn into_message(self) -> String {
        match self {
            Self::BadInput(m) | Self::Upstream(m) | Self::RateLimited { message: m, .. } => m,
        }
    }
}

#[derive(Debug, Clone)]
struct SlackError {
    code: Option<String>,
    message: String,
    retry_after: Option<u64>,
}

impl SlackError {
    fn transport(message: String) -> Self {
        Self {
            code: None,
            message,
            retry_after: None,
        }
    }

    fn is(&self, code: &str) -> bool {
        self.code.as_deref() == Some(code)
    }
}

impl From<SlackError> for String {
    fn from(e: SlackError) -> Self {
        e.message
    }
}

impl From<SlackError> for SlackFailure {
    fn from(e: SlackError) -> Self {
        match e.retry_after {
            Some(retry_after) => Self::RateLimited {
                message: e.message,
                retry_after,
            },
            None => Self::Upstream(e.message),
        }
    }
}

#[derive(Debug, Clone)]
struct SlackAuth {
    user: String,
    user_id: String,
    team: String,
}

#[derive(Debug, Clone)]
struct SlackUser {
    name: String,
    handle: String,
    is_bot: bool,
}

#[derive(Debug, Default)]
struct UserList {
    by_id: HashMap<String, SlackUser>,
    /// The token cannot read users at all, so per-ID fallbacks would fail too.
    denied: bool,
}

struct Cached<T> {
    value: T,
    until: Instant,
}

impl<T: Clone> Cached<T> {
    fn new(value: T, ttl: Duration) -> Self {
        Self {
            value,
            until: Instant::now() + ttl,
        }
    }

    fn fresh(&self) -> Option<T> {
        (Instant::now() < self.until).then(|| self.value.clone())
    }
}

#[derive(Default)]
struct SlackCache {
    token: String,
    auth: Option<Cached<Result<SlackAuth, SlackError>>>,
    users: Option<Cached<Arc<UserList>>>,
    extra_users: HashMap<String, Cached<Option<SlackUser>>>,
    groups: Option<Cached<Arc<HashMap<String, String>>>>,
    bots: HashMap<String, Cached<Option<String>>>,
    channels: Option<Cached<Arc<Vec<Value>>>>,
}

/// Holds the time of the last refusal, so reads that were already waiting share that answer.
type DmLock = Arc<tokio::sync::Mutex<Option<Instant>>>;

#[derive(Default)]
pub(super) struct SlackState {
    cache: Mutex<SlackCache>,
    dm_locks: Mutex<HashMap<String, DmLock>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum NameLookupError {
    Unmatched(String),
    Lookup(SlackError),
}

#[derive(Debug, Clone)]
pub struct SlackRecipient {
    pub id: String,
    pub label: String,
    pub kind: ConversationKind,
}

impl SlackRecipient {
    fn display_name(&self) -> String {
        let label = &self.label;
        match self.kind {
            ConversationKind::Channel | ConversationKind::PrivateChannel => format!("#{label}"),
            ConversationKind::Dm => format!("{label} (DM)"),
            ConversationKind::GroupDm => format!("{label} (group DM)"),
            ConversationKind::Unknown => label.clone(),
        }
    }
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn parse_user(value: &Value) -> Option<(String, SlackUser)> {
    let id = str_field(value, "id")?.to_string();
    let handle = str_field(value, "name").unwrap_or_default().to_string();
    let profile = value.get("profile").unwrap_or(&Value::Null);
    let name = str_field(profile, "display_name")
        .or_else(|| str_field(value, "real_name"))
        .or_else(|| str_field(profile, "real_name"))
        .or_else(|| str_field(value, "name"))?
        .to_string();
    let is_bot = flag(value, "is_bot");
    Some((
        id,
        SlackUser {
            name,
            handle,
            is_bot,
        },
    ))
}

/// `None` when Slack says nothing about what the conversation is.
fn conversation_kind(value: &Value) -> Option<ConversationKind> {
    // Group DMs also carry `is_group`, so the direct kinds are checked first.
    if flag(value, "is_im") {
        Some(ConversationKind::Dm)
    } else if flag(value, "is_mpim") {
        Some(ConversationKind::GroupDm)
    } else if flag(value, "is_group") || (flag(value, "is_channel") && flag(value, "is_private")) {
        Some(ConversationKind::PrivateChannel)
    } else if flag(value, "is_channel") {
        Some(ConversationKind::Channel)
    } else {
        None
    }
}

fn listed_kind(value: &Value) -> ConversationKind {
    conversation_kind(value).unwrap_or(if flag(value, "is_private") {
        ConversationKind::PrivateChannel
    } else {
        ConversationKind::Channel
    })
}

/// Channel names are lowercase, so an uppercase token with a digit can only be an ID.
pub(crate) fn is_slack_id(value: &str, prefixes: &[char]) -> bool {
    value.len() >= 7
        && value.starts_with(prefixes)
        && value.chars().any(|c| c.is_ascii_digit())
        && value
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
}

/// `mpdm-alice--bob--carol-1` -> `["alice", "bob", "carol"]`.
fn group_dm_handles(name: &str) -> Vec<&str> {
    let Some(rest) = name.strip_prefix("mpdm-") else {
        return Vec::new();
    };
    let rest = match rest.rsplit_once('-') {
        Some((head, n)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => head,
        _ => rest,
    };
    rest.split("--").filter(|h| !h.is_empty()).collect()
}

fn ts_parts(ts: &str) -> Option<(i64, u32)> {
    let (secs, fraction) = ts.split_once('.').unwrap_or((ts, ""));
    let micros: String = fraction.chars().chain("000000".chars()).take(6).collect();
    secs.parse().ok().zip(micros.parse().ok())
}

/// Orders Slack ts strings by seconds then microseconds; they lose precision as floats.
pub fn slack_ts_key(ts: &str) -> (i64, u32) {
    ts_parts(ts).unwrap_or_default()
}

pub fn is_slack_ts(ts: &str) -> bool {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    ts.split_once('.')
        .is_some_and(|(secs, fraction)| digits(secs) && digits(fraction))
}

pub fn created_at_from_ts(ts: &str) -> String {
    ts_parts(ts)
        .and_then(|(s, us)| DateTime::<Utc>::from_timestamp(s, us * 1000))
        .map(|t| t.to_rfc3339())
        .unwrap_or_default()
}

/// Rewrites each `<...>` token for which `replace` returns something.
fn replace_tokens(text: &str, mut replace: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('<') {
        let Some(len) = rest[start + 1..].find('>') else {
            break;
        };
        let end = start + 1 + len;
        out.push_str(&rest[..start]);
        match replace(&rest[start + 1..end]) {
            Some(replacement) => out.push_str(&replacement),
            None => out.push_str(&rest[start..=end]),
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

fn split_label(token: &str) -> (&str, Option<&str>) {
    match token.split_once('|') {
        Some((head, label)) => (head, Some(label).filter(|l| !l.is_empty())),
        None => (token, None),
    }
}

fn render_mentions(
    text: &str,
    users: &HashMap<String, SlackUser>,
    groups: &HashMap<String, String>,
) -> String {
    let at = |name: &str| format!("@{}", name.trim_start_matches('@'));
    replace_tokens(text, |token| {
        let (head, label) = split_label(token);
        if let Some(id) = head.strip_prefix('@') {
            users.get(id).map(|u| at(&u.name)).or_else(|| label.map(at))
        } else if let Some(id) = head.strip_prefix("!subteam^") {
            groups.get(id).map(|h| at(h)).or_else(|| label.map(at))
        } else if head.starts_with('#') {
            label.map(|l| format!("#{l}"))
        } else {
            matches!(head, "!here" | "!channel" | "!everyone").then(|| at(&head[1..]))
        }
    })
}

/// `<@ID>` becomes `@Name` for the approval card.
fn show_mentions(text: &str, mentions: &[SlackMention]) -> String {
    replace_tokens(text, |token| {
        let id = split_label(token).0.strip_prefix('@')?;
        let mention = mentions.iter().find(|m| m.id == id)?;
        Some(format!("@{}", mention.name))
    })
}

/// The reverse of `show_mentions`, so the people named on the card are still notified.
fn restore_mentions(text: &str, mentions: &[SlackMention]) -> String {
    let mut longest_first: Vec<&SlackMention> = mentions.iter().collect();
    longest_first.sort_by_key(|m| std::cmp::Reverse(m.name.len()));
    let is_word = |c: char| c.is_alphanumeric() || c == '_';

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        out.push_str(&rest[..at]);
        let after = &rest[at + 1..];
        let mention = longest_first.iter().find(|m| {
            !out.chars().next_back().is_some_and(is_word)
                && after
                    .strip_prefix(m.name.as_str())
                    .is_some_and(|tail| !tail.chars().next().is_some_and(is_word))
        });
        match mention {
            Some(m) => {
                out.push_str(&format!("<@{}>", m.id));
                rest = &after[m.name.len()..];
            }
            None => {
                out.push('@');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Turns Slack's wire format into what a person reads. Mentions must already be rendered.
fn readable_text(text: &str) -> String {
    let linked = replace_tokens(text, |token| {
        let (head, label) = split_label(token);
        let target = match head.strip_prefix("mailto:") {
            Some(address) => address,
            None if head.starts_with("https://") || head.starts_with("http://") => head,
            None => return None,
        };
        Some(match label {
            Some(label) if label != target => format!("{label} ({target})"),
            _ => target.to_string(),
        })
    });
    // Entities are decoded after tokens so typed ones never become links, and `&amp;` comes
    // last so it is decoded only once.
    linked
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// The three characters Slack reads as markup.
fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

impl ExternalIntegrations {
    fn slack_token(&self, settings: &AppSettings) -> Option<SlackToken> {
        choose_token(settings, self.slack_env)
    }

    fn require_slack_token(&self, settings: &AppSettings) -> Result<SlackToken, String> {
        self.slack_token(settings)
            .ok_or_else(|| NOT_CONFIGURED.to_string())
    }

    // ------------------------------------------------------------------------
    // Transport
    // ------------------------------------------------------------------------

    async fn slack_get(
        &self,
        token: &SlackToken,
        method: &str,
        params: &[(&str, String)],
    ) -> Result<Value, SlackError> {
        let request = self
            .http
            .get(format!("{}/{method}", self.slack_api_base))
            .bearer_auth(&token.secret)
            .query(params);
        self.slack_send(method, request).await
    }

    async fn slack_post_json(
        &self,
        token: &SlackToken,
        method: &str,
        body: &Value,
    ) -> Result<Value, SlackError> {
        let request = self
            .http
            .post(format!("{}/{method}", self.slack_api_base))
            .bearer_auth(&token.secret)
            .json(body);
        self.slack_send(method, request).await
    }

    async fn slack_send(
        &self,
        method: &str,
        request: reqwest::RequestBuilder,
    ) -> Result<Value, SlackError> {
        let mut retries = 0;
        loop {
            let attempt = request.try_clone().ok_or_else(|| {
                SlackError::transport(format!("Slack request {method} cannot be sent"))
            })?;
            let response = attempt.send().await.map_err(|e| {
                SlackError::transport(format!("Slack request {method} failed: {e}"))
            })?;
            if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .unwrap_or(1);
                if retries < MAX_RETRIES && wait <= MAX_RETRY_WAIT_SECS {
                    retries += 1;
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                    continue;
                }
                return Err(SlackError {
                    code: Some("ratelimited".to_string()),
                    message: format!("Slack error: ratelimited (try again in {wait}s)"),
                    retry_after: Some(wait),
                });
            }
            let value: Value = response.json().await.map_err(|e| {
                SlackError::transport(format!("Invalid Slack response from {method}: {e}"))
            })?;
            if flag(&value, "ok") {
                return Ok(value);
            }
            let code = str_field(&value, "error").unwrap_or("unknown").to_string();
            let needed = match str_field(&value, "needed") {
                Some(needed) if code == "missing_scope" => format!(" (needed: {needed})"),
                _ => String::new(),
            };
            return Err(SlackError {
                message: format!("Slack error: {code}{needed}"),
                code: Some(code),
                retry_after: None,
            });
        }
    }

    /// Follows cursors to the end; on failure returns what was read along with the error.
    async fn slack_pages(
        &self,
        token: &SlackToken,
        method: &str,
        params: &[(&str, String)],
        key: &str,
    ) -> (Vec<Value>, Option<SlackError>) {
        let (items, _, error) = self
            .slack_pages_up_to(token, method, params, key, MAX_PAGES)
            .await;
        (items, error)
    }

    /// Like `slack_pages`, but also says whether Slack still had more after `max_pages`.
    async fn slack_pages_up_to(
        &self,
        token: &SlackToken,
        method: &str,
        params: &[(&str, String)],
        key: &str,
        max_pages: usize,
    ) -> (Vec<Value>, bool, Option<SlackError>) {
        let mut items = Vec::new();
        let mut cursor = String::new();
        for _ in 0..max_pages {
            let mut query = params.to_vec();
            if !cursor.is_empty() {
                query.push(("cursor", cursor.clone()));
            }
            let value = match self.slack_get(token, method, &query).await {
                Ok(v) => v,
                Err(e) => return (items, false, Some(e)),
            };
            if let Some(page) = value.get(key).and_then(Value::as_array) {
                items.extend(page.iter().cloned());
            }
            cursor = value
                .pointer("/response_metadata/next_cursor")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if cursor.is_empty() {
                break;
            }
        }
        (items, !cursor.is_empty(), None)
    }

    // ------------------------------------------------------------------------
    // Identity and status
    // ------------------------------------------------------------------------

    fn with_slack_cache<T>(&self, token: &str, f: impl FnOnce(&mut SlackCache) -> T) -> T {
        let mut cache = lock(&self.slack.cache);
        if cache.token != token {
            *cache = SlackCache {
                token: token.to_string(),
                ..Default::default()
            };
        }
        f(&mut cache)
    }

    async fn fetch_slack_auth(&self, token: &SlackToken) -> Result<SlackAuth, SlackError> {
        let no_body = json!({});
        let result = tokio::time::timeout(
            AUTH_TIMEOUT,
            self.slack_post_json(token, "auth.test", &no_body),
        )
        .await
        .unwrap_or_else(|_| {
            Err(SlackError::transport(
                "Slack did not respond in time".into(),
            ))
        })
        .map(|v| SlackAuth {
            user: str_field(&v, "user").unwrap_or_default().to_string(),
            user_id: str_field(&v, "user_id").unwrap_or_default().to_string(),
            team: str_field(&v, "team").unwrap_or_default().to_string(),
        });
        let ttl = if result.is_ok() {
            AUTH_TTL
        } else {
            AUTH_FAILURE_TTL
        };
        self.with_slack_cache(&token.secret, |c| {
            c.auth = Some(Cached::new(result.clone(), ttl));
        });
        result
    }

    async fn slack_auth(&self, token: &SlackToken) -> Result<SlackAuth, SlackError> {
        let cached =
            self.with_slack_cache(&token.secret, |c| c.auth.as_ref().and_then(Cached::fresh));
        match cached {
            Some(result) => result,
            None => self.fetch_slack_auth(token).await,
        }
    }

    pub async fn slack_status(&self, settings: &AppSettings) -> SlackStatus {
        let Some(token) = self.slack_token(settings) else {
            return SlackStatus {
                configured: false,
                token_kind: None,
                account: None,
                error: None,
            };
        };
        let (account, error) = match self.slack_auth(&token).await {
            Ok(auth) => (
                Some(SlackAccount {
                    user: auth.user,
                    team: auth.team,
                }),
                None,
            ),
            Err(e) => (None, Some(e.message)),
        };
        SlackStatus {
            configured: true,
            token_kind: Some(token.kind),
            account,
            error,
        }
    }

    /// Fails only when Slack definitively refuses the token; an unreachable Slack must not block saving.
    pub async fn verify_slack_user_token(&self, secret: &str) -> Result<(), String> {
        let token = SlackToken {
            secret: secret.to_string(),
            kind: TokenKind::User,
        };
        match self.fetch_slack_auth(&token).await {
            Err(e) if REFUSED_TOKEN_CODES.iter().any(|code| e.is(code)) => Err(format!(
                "Slack refused that token ({}). Copy the User OAuth Token again from your Slack app and retry.",
                e.code.unwrap_or_default()
            )),
            _ => Ok(()),
        }
    }

    // ------------------------------------------------------------------------
    // Name directory (lookup failures degrade to raw IDs)
    // ------------------------------------------------------------------------

    async fn slack_user_list(&self, token: &SlackToken) -> Arc<UserList> {
        let cached =
            self.with_slack_cache(&token.secret, |c| c.users.as_ref().and_then(Cached::fresh));
        if let Some(list) = cached {
            return list;
        }
        let (members, error) = self
            .slack_pages(
                token,
                "users.list",
                &[("limit", PAGE_LIMIT.to_string())],
                "members",
            )
            .await;
        let list = Arc::new(UserList {
            by_id: members.iter().filter_map(parse_user).collect(),
            denied: error.as_ref().is_some_and(|e| e.is("missing_scope")),
        });
        let ttl = if error.is_none() {
            NAME_TTL
        } else {
            FAILURE_TTL
        };
        self.with_slack_cache(&token.secret, |c| {
            c.users = Some(Cached::new(list.clone(), ttl));
        });
        list
    }

    /// `budget` bounds the `users.info` calls one request can make for people outside `users.list`.
    async fn slack_user(
        &self,
        token: &SlackToken,
        id: &str,
        budget: &mut usize,
    ) -> Option<SlackUser> {
        let list = self.slack_user_list(token).await;
        if let Some(user) = list.by_id.get(id) {
            return Some(user.clone());
        }
        let cached = self.with_slack_cache(&token.secret, |c| {
            c.extra_users.get(id).and_then(Cached::fresh)
        });
        if let Some(user) = cached {
            return user;
        }
        if list.denied || *budget == 0 {
            return None;
        }
        *budget -= 1;
        let user = self
            .slack_get(token, "users.info", &[("user", id.to_string())])
            .await
            .ok()
            .and_then(|v| v.get("user").and_then(parse_user))
            .map(|(_, user)| user);
        let ttl = if user.is_some() {
            NAME_TTL
        } else {
            FAILURE_TTL
        };
        self.with_slack_cache(&token.secret, |c| {
            c.extra_users
                .insert(id.to_string(), Cached::new(user.clone(), ttl));
        });
        user
    }

    async fn slack_group_handles(&self, token: &SlackToken) -> Arc<HashMap<String, String>> {
        let cached =
            self.with_slack_cache(&token.secret, |c| c.groups.as_ref().and_then(Cached::fresh));
        if let Some(groups) = cached {
            return groups;
        }
        let result = self.slack_get(token, "usergroups.list", &[]).await;
        let ttl = if result.is_ok() {
            NAME_TTL
        } else {
            FAILURE_TTL
        };
        let groups: HashMap<String, String> = result
            .ok()
            .and_then(|v| v.get("usergroups").and_then(Value::as_array).cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|g| Some((str_field(g, "id")?.into(), str_field(g, "handle")?.into())))
            .collect();
        let groups = Arc::new(groups);
        self.with_slack_cache(&token.secret, |c| {
            c.groups = Some(Cached::new(groups.clone(), ttl));
        });
        groups
    }

    async fn slack_bot_name(
        &self,
        token: &SlackToken,
        bot_id: &str,
        budget: &mut usize,
    ) -> Option<String> {
        let cached = self.with_slack_cache(&token.secret, |c| {
            c.bots.get(bot_id).and_then(Cached::fresh)
        });
        if let Some(name) = cached {
            return name;
        }
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let name = self
            .slack_get(token, "bots.info", &[("bot", bot_id.to_string())])
            .await
            .ok()
            .and_then(|v| {
                v.pointer("/bot/name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
        let ttl = if name.is_some() {
            NAME_TTL
        } else {
            FAILURE_TTL
        };
        self.with_slack_cache(&token.secret, |c| {
            c.bots
                .insert(bot_id.to_string(), Cached::new(name.clone(), ttl));
        });
        name
    }

    // ------------------------------------------------------------------------
    // Conversations
    // ------------------------------------------------------------------------

    async fn slack_conversation_items(
        &self,
        token: &SlackToken,
        include_direct: bool,
    ) -> Result<Vec<Value>, SlackError> {
        // Bot tokens keep the original channel types so their existing scopes still suffice.
        let (method, types) = match token.kind {
            TokenKind::User if include_direct => (
                "users.conversations",
                "public_channel,private_channel,mpim,im",
            ),
            TokenKind::User => ("users.conversations", "public_channel,private_channel"),
            TokenKind::Bot => ("conversations.list", "public_channel,private_channel"),
        };
        let params = [
            ("types", types.to_string()),
            ("exclude_archived", "true".to_string()),
            ("limit", PAGE_LIMIT.to_string()),
        ];
        let (items, error) = self.slack_pages(token, method, &params, "channels").await;
        match error {
            Some(e) => Err(e),
            None => Ok(items),
        }
    }

    /// The name shown for a conversation, or `None` when its people cannot be identified.
    async fn slack_conversation_label(
        &self,
        token: &SlackToken,
        conversation: &Value,
        kind: ConversationKind,
        budget: &mut usize,
    ) -> Option<String> {
        match kind {
            ConversationKind::Dm => {
                let user = str_field(conversation, "user")?;
                self.slack_user(token, user, budget).await.map(|u| u.name)
            }
            ConversationKind::GroupDm => {
                let handles = group_dm_handles(str_field(conversation, "name")?);
                let owner = self.slack_auth(token).await.map(|a| a.user).ok();
                let users = self.slack_user_list(token).await;
                let by_handle: HashMap<&str, &str> = users
                    .by_id
                    .values()
                    .map(|u| (u.handle.as_str(), u.name.as_str()))
                    .collect();
                let names: Vec<&str> = handles
                    .into_iter()
                    .filter(|h| Some(*h) != owner.as_deref())
                    .map(|h| by_handle.get(h).copied().unwrap_or(h))
                    .collect();
                (!names.is_empty()).then(|| names.join(", "))
            }
            _ => str_field(conversation, "name").map(str::to_string),
        }
    }

    pub async fn list_slack_channels(
        &self,
        settings: &AppSettings,
    ) -> Result<Vec<SlackChannel>, String> {
        let token = self.require_slack_token(settings)?;
        let items = self.slack_conversation_items(&token, true).await?;
        let mut budget = MAX_LOOKUPS_PER_REQUEST;
        let mut channels = Vec::with_capacity(items.len());
        for item in &items {
            let kind = listed_kind(item);
            if kind == ConversationKind::Dm && flag(item, "is_user_deleted") {
                continue;
            }
            let id = str_field(item, "id").unwrap_or_default();
            let name = self
                .slack_conversation_label(&token, item, kind, &mut budget)
                .await
                .or_else(|| str_field(item, "user").map(str::to_string))
                .unwrap_or_else(|| id.to_string());
            channels.push(SlackChannel {
                id: id.to_string(),
                name,
                topic: item
                    .pointer("/topic/value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                member_count: item.get("num_members").and_then(Value::as_u64).unwrap_or(0) as usize,
                kind,
                user_id: (kind == ConversationKind::Dm)
                    .then(|| str_field(item, "user").map(str::to_string))
                    .flatten(),
            });
        }
        channels.sort_by_cached_key(|c| {
            let group = match c.kind {
                ConversationKind::Dm => 2,
                ConversationKind::GroupDm => 1,
                _ => 0,
            };
            (group, c.name.to_lowercase())
        });
        Ok(channels)
    }

    /// Resolves `#name` against the owner's channels only; people's names never become DMs.
    async fn slack_channel_by_name(
        &self,
        token: &SlackToken,
        channel: &str,
    ) -> Result<(String, String, ConversationKind), NameLookupError> {
        let wanted = channel.trim_start_matches('#').to_lowercase();
        let cached = self.with_slack_cache(&token.secret, |c| {
            c.channels.as_ref().and_then(Cached::fresh)
        });
        let items = match cached {
            Some(items) => items,
            None => {
                let items = Arc::new(
                    self.slack_conversation_items(token, false)
                        .await
                        .map_err(NameLookupError::Lookup)?,
                );
                self.with_slack_cache(&token.secret, |c| {
                    c.channels = Some(Cached::new(items.clone(), CONVERSATIONS_TTL));
                });
                items
            }
        };
        let matches: Vec<(String, String, ConversationKind)> = items
            .iter()
            .filter_map(|item| {
                let name = str_field(item, "name")?;
                let kind = listed_kind(item);
                (!kind.is_direct() && name.to_lowercase() == wanted)
                    .then(|| Some((str_field(item, "id")?.to_string(), name.to_string(), kind)))?
            })
            .collect();
        match <[_; 1]>::try_from(matches) {
            Ok([only]) => Ok(only),
            Err(matches) => {
                let problem = if matches.is_empty() {
                    "was not found"
                } else {
                    "is ambiguous"
                };
                Err(NameLookupError::Unmatched(format!(
                    "Slack channel \"{channel}\" {problem} among your channels. Use slack_channels to find its ID."
                )))
            }
        }
    }

    async fn resolve_slack_channel_id(
        &self,
        token: &SlackToken,
        channel: &str,
    ) -> Result<(String, Option<ConversationKind>), String> {
        let channel = channel.trim();
        if channel.is_empty() {
            return Err("Slack channel is required".to_string());
        }
        if is_slack_id(channel, &['C', 'G', 'D']) {
            return Ok((channel.to_string(), None));
        }
        match self.slack_channel_by_name(token, channel).await {
            Ok((id, _, kind)) => Ok((id, Some(kind))),
            Err(NameLookupError::Unmatched(message)) => Err(message),
            Err(NameLookupError::Lookup(e)) => Err(e.message),
        }
    }

    async fn slack_conversation_info(
        &self,
        token: &SlackToken,
        id: &str,
    ) -> Result<Value, SlackError> {
        let value = self
            .slack_get(token, "conversations.info", &[("channel", id.to_string())])
            .await?;
        Ok(value.get("channel").cloned().unwrap_or(Value::Null))
    }

    // ------------------------------------------------------------------------
    // Reading, behind the DM gate for agents
    // ------------------------------------------------------------------------

    /// `agent_chat_id` is `None` for the user's own requests, which are not gated.
    #[allow(clippy::too_many_arguments)]
    pub async fn read_slack_history(
        &self,
        db: &Database,
        events: &EventHub,
        gate: &ApprovalGate,
        agent_chat_id: Option<&str>,
        channel: &str,
        thread_ts: Option<&str>,
        limit: usize,
        settings: &AppSettings,
    ) -> Result<(String, Vec<SlackMessage>), SlackReadError> {
        let token = self.require_slack_token(settings)?;
        if agent_chat_id.is_some_and(|c| c.trim().is_empty()) {
            return Err(SlackReadError::Denied(
                "Slack history can only be read from a chat".to_string(),
            ));
        }
        let (id, known_kind) = self.resolve_slack_channel_id(&token, channel).await?;
        if let Some(chat_id) = agent_chat_id {
            self.gate_slack_read(db, events, gate, chat_id, &token, &id, known_kind)
                .await?;
        }
        let messages = self.slack_history(&token, &id, thread_ts, limit).await?;
        Ok((id, messages))
    }

    /// Ungated read for context the user attached themselves.
    pub async fn get_slack_history(
        &self,
        channel: &str,
        thread_ts: Option<&str>,
        limit: usize,
        settings: &AppSettings,
    ) -> Result<(String, Vec<SlackMessage>), String> {
        let token = self.require_slack_token(settings)?;
        let (id, _) = self.resolve_slack_channel_id(&token, channel).await?;
        let messages = self.slack_history(&token, &id, thread_ts, limit).await?;
        Ok((id, messages))
    }

    #[allow(clippy::too_many_arguments)]
    async fn gate_slack_read(
        &self,
        db: &Database,
        events: &EventHub,
        gate: &ApprovalGate,
        chat_id: &str,
        token: &SlackToken,
        id: &str,
        known_kind: Option<ConversationKind>,
    ) -> Result<(), SlackReadError> {
        if known_kind.is_some_and(|k| !k.is_direct()) {
            return Ok(());
        }
        let is_dm_id = id.starts_with('D');
        if is_dm_id && db.has_approved_approval(chat_id, DM_ACCESS_ACTION)? {
            return Ok(());
        }
        let (kind, info) = match self.slack_conversation_info(token, id).await {
            Ok(info) => {
                let kind = if is_dm_id {
                    Some(ConversationKind::Dm)
                } else {
                    conversation_kind(&info)
                };
                (kind, info)
            }
            Err(_) if is_dm_id => (Some(ConversationKind::Dm), Value::Null),
            // Older bot tokens lack the scope to ask, and could never see the owner's DMs.
            Err(e) if token.kind == TokenKind::Bot && e.is("missing_scope") => return Ok(()),
            Err(e) => return Err(SlackReadError::Failed(format!(
                "Could not confirm whether this conversation is private, so it was not read. {}",
                e.message
            ))),
        };
        let Some(kind) = kind else {
            return Err(SlackReadError::Denied(
                "Could not confirm whether this conversation is private, so it was not read."
                    .to_string(),
            ));
        };
        if !kind.is_direct() || db.has_approved_approval(chat_id, DM_ACCESS_ACTION)? {
            return Ok(());
        }

        let chat_lock = lock(&self.slack.dm_locks)
            .entry(chat_id.to_string())
            .or_default()
            .clone();
        let asked_at = Instant::now();
        let mut last_refusal = chat_lock.lock().await;
        if db.has_approved_approval(chat_id, DM_ACCESS_ACTION)? {
            return Ok(());
        }
        if last_refusal.is_some_and(|refused| refused >= asked_at) {
            return Err(SlackReadError::Denied(DM_REFUSED.to_string()));
        }

        let mut budget = MAX_LOOKUPS_PER_REQUEST;
        let label = self
            .slack_conversation_label(token, &info, kind, &mut budget)
            .await
            .unwrap_or_else(|| id.to_string());
        let outcome = gate
            .request_approval(
                db,
                events,
                Some(chat_id.to_string()),
                "slack",
                DM_ACCESS_ACTION,
                "Let this agent read your Slack direct messages".to_string(),
                json!({
                    "conversation": { "id": id, "label": label, "kind": kind },
                    "scope": "chat",
                }),
            )
            .await?;
        match outcome {
            ApprovalOutcome::Approved { .. } => Ok(()),
            ApprovalOutcome::Rejected { .. } => {
                *last_refusal = Some(Instant::now());
                Err(SlackReadError::Denied(DM_REFUSED.to_string()))
            }
        }
    }

    async fn slack_history(
        &self,
        token: &SlackToken,
        channel_id: &str,
        thread_ts: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SlackMessage>, String> {
        let mut params = vec![
            ("channel", channel_id.to_string()),
            ("limit", limit.clamp(1, 200).to_string()),
        ];
        let method = match thread_ts.filter(|s| !s.trim().is_empty()) {
            Some(ts) => {
                params.push(("ts", ts.to_string()));
                "conversations.replies"
            }
            None => "conversations.history",
        };
        let value = self.slack_get(token, method, &params).await?;
        let raw = value
            .get("messages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(self.format_slack_messages(token, channel_id, &raw).await)
    }

    async fn format_slack_messages(
        &self,
        token: &SlackToken,
        channel_id: &str,
        raw: &[Value],
    ) -> Vec<SlackMessage> {
        let mut user_ids = HashSet::new();
        let mut mentions_group = false;
        for message in raw {
            user_ids.extend(str_field(message, "user").map(str::to_string));
            replace_tokens(str_field(message, "text").unwrap_or_default(), |t| {
                let (head, _) = split_label(t);
                if let Some(id) = head.strip_prefix('@') {
                    user_ids.insert(id.to_string());
                }
                mentions_group |= head.starts_with("!subteam^");
                None
            });
        }

        let mut budget = MAX_LOOKUPS_PER_REQUEST;
        let mut users = HashMap::new();
        for id in user_ids {
            if let Some(user) = self.slack_user(token, &id, &mut budget).await {
                users.insert(id, user);
            }
        }
        let groups = if mentions_group {
            self.slack_group_handles(token).await
        } else {
            Arc::default()
        };

        let mut messages = Vec::with_capacity(raw.len());
        for m in raw {
            let ts = str_field(m, "ts").unwrap_or_default().to_string();
            let user_id = str_field(m, "user");
            let bot_id = str_field(m, "bot_id");
            let username = str_field(m, "username");
            let user = user_id.and_then(|id| users.get(id));
            // A person posting through an app also has a `bot_id`, but stays the author.
            let is_app = str_field(m, "subtype") == Some("bot_message")
                || user.is_some_and(|u| u.is_bot)
                || (user_id.is_none()
                    && (bot_id.is_some() || username.is_some() || m.get("bot_profile").is_some()));
            let author = if is_app {
                let known = m
                    .pointer("/bot_profile/name")
                    .and_then(Value::as_str)
                    .or(username)
                    .map(str::to_string)
                    .or_else(|| user.map(|u| u.name.clone()));
                match (known, bot_id) {
                    (Some(name), _) => name,
                    (None, Some(bot_id)) => self
                        .slack_bot_name(token, bot_id, &mut budget)
                        .await
                        .unwrap_or_else(|| "bot".to_string()),
                    (None, None) => "bot".to_string(),
                }
            } else {
                user.map(|u| u.name.clone())
                    .or_else(|| user_id.map(str::to_string))
                    .unwrap_or_else(|| "bot".to_string())
            };
            messages.push(SlackMessage {
                created_at: created_at_from_ts(&ts),
                ts,
                channel: channel_id.to_string(),
                user: user_id.or(bot_id).unwrap_or("bot").to_string(),
                author,
                is_app,
                text: render_mentions(str_field(m, "text").unwrap_or_default(), &users, &groups),
                thread_ts: str_field(m, "thread_ts").map(str::to_string),
                reply_count: m.get("reply_count").and_then(Value::as_u64).unwrap_or(0) as usize,
            });
        }
        messages
    }

    // ------------------------------------------------------------------------
    // Posting
    // ------------------------------------------------------------------------

    async fn slack_recipient(
        &self,
        token: &SlackToken,
        channel: &str,
    ) -> Result<SlackRecipient, SlackError> {
        let arg = channel.trim();
        if arg.is_empty() {
            return Err(SlackError::transport("Slack channel is required".into()));
        }
        if arg.starts_with('@') {
            return Err(SlackError::transport(
                "Slack people cannot be addressed by name. Use slack_channels to find the DM's ID."
                    .into(),
            ));
        }
        let mut budget = MAX_LOOKUPS_PER_REQUEST;
        let mut retry_after = None;
        let reason = if is_slack_id(arg, &['U', 'W']) {
            match self.slack_user(token, arg, &mut budget).await {
                Some(user) => {
                    return Ok(SlackRecipient {
                        id: arg.to_string(),
                        label: user.name,
                        kind: ConversationKind::Dm,
                    })
                }
                None => format!("Slack user {arg} could not be looked up"),
            }
        } else if is_slack_id(arg, &['C', 'G', 'D']) {
            match self.slack_conversation_info(token, arg).await {
                Ok(info) => {
                    let kind = if arg.starts_with('D') {
                        Some(ConversationKind::Dm)
                    } else {
                        conversation_kind(&info)
                    };
                    let label = match kind {
                        Some(kind) => {
                            self.slack_conversation_label(token, &info, kind, &mut budget)
                                .await
                        }
                        None => None,
                    };
                    match kind.zip(label) {
                        Some((kind, label)) => {
                            return Ok(SlackRecipient {
                                id: arg.to_string(),
                                label,
                                kind,
                            })
                        }
                        None => format!("Slack did not say who is in {arg}"),
                    }
                }
                Err(e) => {
                    retry_after = e.retry_after;
                    e.message
                }
            }
        } else {
            match self.slack_channel_by_name(token, arg).await {
                Ok((id, name, kind)) => {
                    return Ok(SlackRecipient {
                        id,
                        label: name,
                        kind,
                    })
                }
                Err(NameLookupError::Unmatched(message)) => {
                    return Err(SlackError::transport(message))
                }
                Err(NameLookupError::Lookup(e)) => {
                    retry_after = e.retry_after;
                    e.message
                }
            }
        };
        match token.kind {
            TokenKind::User => Err(SlackError {
                code: None,
                message: format!("Could not confirm who this message would be sent to. {reason}"),
                retry_after,
            }),
            TokenKind::Bot => Ok(SlackRecipient {
                id: arg.to_string(),
                label: arg.trim_start_matches('#').to_string(),
                kind: ConversationKind::Unknown,
            }),
        }
    }

    /// People mentioned in `text` whose names are known and unambiguous.
    async fn slack_mentions(&self, token: &SlackToken, text: &str) -> Vec<SlackMention> {
        let mut ids: Vec<String> = Vec::new();
        replace_tokens(text, |t| {
            if let Some(id) = split_label(t).0.strip_prefix('@') {
                if !ids.iter().any(|known| known == id) {
                    ids.push(id.to_string());
                }
            }
            None
        });
        let mut budget = MAX_LOOKUPS_PER_REQUEST;
        let mut mentions = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(user) = self.slack_user(token, &id, &mut budget).await {
                mentions.push(SlackMention {
                    id,
                    name: user.name,
                });
            }
        }
        let mut uses: HashMap<String, usize> = HashMap::new();
        for mention in &mentions {
            *uses.entry(mention.name.clone()).or_default() += 1;
        }
        mentions.retain(|m| uses[&m.name] == 1);
        mentions
    }

    pub async fn approved_slack_post(
        &self,
        post: &PreparedSlackPost,
        approved_payload: &Value,
        settings: &AppSettings,
    ) -> Result<ApprovedSlackPost, String> {
        let text = str_field(approved_payload, "text").unwrap_or(&post.text);
        let shown_text = readable_text(text);
        let text = restore_mentions(text, &post.mentions);
        match str_field(approved_payload, "channel").filter(|c| *c != post.channel) {
            None => Ok(ApprovedSlackPost {
                channel: post.channel.clone(),
                text,
                thread_ts: post.thread_ts.clone(),
                redirected_to: None,
                recipient: Some(post.recipient.clone()),
                shown_text,
            }),
            Some(channel) => {
                let token = self.require_slack_token(settings)?;
                let recipient = self.slack_recipient(&token, channel).await?;
                Ok(ApprovedSlackPost {
                    redirected_to: Some(recipient.display_name()),
                    channel: recipient.id.clone(),
                    text,
                    thread_ts: None,
                    recipient: Some(recipient),
                    shown_text,
                })
            }
        }
    }

    pub async fn prepare_slack_post(
        &self,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
        settings: &AppSettings,
    ) -> Result<PreparedSlackPost, String> {
        if text.trim().is_empty() {
            return Err("Slack message text cannot be empty".to_string());
        }
        let token = self.require_slack_token(settings)?;
        let recipient = self.slack_recipient(&token, channel).await?;
        let name = self
            .slack_auth(&token)
            .await
            .ok()
            .map(|a| a.user)
            .filter(|u| !u.is_empty());
        let who = match (token.kind, &name) {
            (TokenKind::User, _) => "you".to_string(),
            (TokenKind::Bot, Some(name)) => format!("@{name}"),
            (TokenKind::Bot, None) => "the bot".to_string(),
        };
        let to = recipient.display_name();
        let mentions = self.slack_mentions(&token, text).await;
        let thread_ts = thread_ts
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let payload = json!({
            "channel": recipient.id,
            "text": show_mentions(text, &mentions),
            "mentions": mentions,
            "thread_ts": thread_ts,
            "recipient": { "id": recipient.id, "label": recipient.label, "kind": recipient.kind },
            "posting_as": { "name": name, "kind": token.kind },
        });
        Ok(PreparedSlackPost {
            channel: recipient.id.clone(),
            text: text.to_string(),
            thread_ts,
            summary: format!("Post as {who} to {to}"),
            payload,
            mentions,
            recipient,
        })
    }

    pub async fn post_slack_message(
        &self,
        channel: &str,
        text: &str,
        thread_ts: Option<&str>,
        settings: &AppSettings,
    ) -> Result<(String, SlackMessage), String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err("Slack message text cannot be empty".to_string());
        }
        let token = self.require_slack_token(settings)?;
        let thread_ts = thread_ts.map(str::trim).filter(|s| !s.is_empty());
        Ok(self
            .send_slack_message(&token, channel, trimmed, thread_ts, settings)
            .await?)
    }

    async fn send_slack_message(
        &self,
        token: &SlackToken,
        channel: &str,
        trimmed: &str,
        thread_ts: Option<&str>,
        settings: &AppSettings,
    ) -> Result<(String, SlackMessage), SlackError> {
        let mut body = json!({ "channel": channel, "text": trimmed });
        if let Some(ts) = thread_ts {
            body["thread_ts"] = json!(ts);
        }
        let value = self
            .slack_post_json(token, "chat.postMessage", &body)
            .await?;
        let ts = str_field(&value, "ts").unwrap_or_default().to_string();
        let channel = str_field(&value, "channel").unwrap_or(channel).to_string();
        let is_app = token.kind == TokenKind::Bot;
        let author = match value
            .pointer("/message/bot_profile/name")
            .and_then(Value::as_str)
        {
            Some(bot) if is_app => bot.to_string(),
            _ => settings.user_name.clone(),
        };
        let user = value
            .pointer("/message/user")
            .and_then(Value::as_str)
            .unwrap_or(&settings.user_name)
            .to_string();
        Ok((
            channel.clone(),
            SlackMessage {
                created_at: created_at_from_ts(&ts),
                ts,
                channel,
                user,
                author,
                is_app,
                text: trimmed.to_string(),
                thread_ts: thread_ts.map(str::to_string),
                reply_count: 0,
            },
        ))
    }

    // ------------------------------------------------------------------------
    // Watched conversations (the user's own screens, never agents)
    // ------------------------------------------------------------------------

    fn user_slack_token(&self, settings: &AppSettings) -> Result<SlackToken, SlackFailure> {
        self.require_slack_token(settings)
            .map_err(SlackFailure::BadInput)
    }

    /// Everything a watched conversation shows, oldest first. `newer_than` narrows it to a
    /// cheap check for what arrived since.
    pub async fn read_slack_conversation(
        &self,
        channel_id: &str,
        kind: ConversationKind,
        thread_ts: &str,
        newer_than: Option<&str>,
        settings: &AppSettings,
    ) -> Result<Vec<SlackThreadMessage>, SlackFailure> {
        let token = self.user_slack_token(settings)?;
        let owner = self.slack_auth(&token).await?.user_id;
        let raw = if kind.is_direct() {
            self.slack_direct_messages(&token, channel_id, thread_ts, newer_than)
                .await?
        } else {
            self.slack_replies(&token, channel_id, thread_ts, newer_than)
                .await?
        };
        Ok(self
            .format_thread_messages(&token, channel_id, raw, &owner)
            .await)
    }

    /// The message that starts the thread holding `ts`, which is the message itself when unthreaded.
    pub async fn find_slack_root(
        &self,
        channel_id: &str,
        ts: &str,
        settings: &AppSettings,
    ) -> Result<SlackThreadMessage, SlackFailure> {
        let token = self.user_slack_token(settings)?;
        let owner = self.slack_auth(&token).await?.user_id;
        let mut root = self.slack_message(&token, channel_id, ts).await?;
        let parent = str_field(&root, "thread_ts")
            .filter(|parent| Some(*parent) != str_field(&root, "ts"))
            .map(str::to_string);
        if let Some(parent) = parent {
            root = self.slack_message(&token, channel_id, &parent).await?;
        }
        self.format_thread_messages(&token, channel_id, vec![root], &owner)
            .await
            .pop()
            .ok_or_else(|| {
                SlackFailure::BadInput("That link points to a Slack notice, not a message".into())
            })
    }

    pub async fn lookup_slack_recipient(
        &self,
        channel: &str,
        settings: &AppSettings,
    ) -> Result<SlackRecipient, SlackFailure> {
        let token = self.user_slack_token(settings)?;
        Ok(self.slack_recipient(&token, channel).await?)
    }

    pub async fn slack_permalink(
        &self,
        channel_id: &str,
        ts: &str,
        settings: &AppSettings,
    ) -> Result<String, String> {
        let token = self.require_slack_token(settings)?;
        let params = [
            ("channel", channel_id.to_string()),
            ("message_ts", ts.to_string()),
        ];
        let value = self
            .slack_get(&token, "chat.getPermalink", &params)
            .await?;
        str_field(&value, "permalink")
            .map(str::to_string)
            .ok_or_else(|| "Slack returned no permalink".to_string())
    }

    /// A reply the user typed themselves, so it is sent without approval.
    pub async fn send_slack_reply(
        &self,
        channel_id: &str,
        text: &str,
        thread_ts: Option<&str>,
        settings: &AppSettings,
    ) -> Result<SlackThreadMessage, SlackFailure> {
        let token = self.user_slack_token(settings)?;
        let typed = text.trim();
        let (_, mut message) = self
            .send_slack_message(&token, channel_id, &escape_text(typed), thread_ts, settings)
            .await?;
        message.text = typed.to_string();
        Ok(SlackThreadMessage {
            message,
            is_self: true,
            has_files: false,
        })
    }

    async fn slack_replies(
        &self,
        token: &SlackToken,
        channel_id: &str,
        thread_ts: &str,
        oldest: Option<&str>,
    ) -> Result<Vec<Value>, SlackFailure> {
        let mut params = vec![
            ("channel", channel_id.to_string()),
            ("ts", thread_ts.to_string()),
            ("limit", PAGE_LIMIT.to_string()),
        ];
        if let Some(oldest) = oldest {
            params.push(("oldest", oldest.to_string()));
        }
        let (items, truncated, error) = self
            .slack_pages_up_to(
                token,
                "conversations.replies",
                &params,
                "messages",
                MAX_PAGES,
            )
            .await;
        match error {
            Some(e) => Err(e.into()),
            None if truncated => Err(SlackFailure::Upstream(
                "This thread is too long to show here. Open it in Slack.".into(),
            )),
            None => Ok(items),
        }
    }

    /// Messages in a DM from `since` on, including the replies threaded under them.
    async fn slack_direct_messages(
        &self,
        token: &SlackToken,
        channel_id: &str,
        since: &str,
        newer_than: Option<&str>,
    ) -> Result<Vec<Value>, SlackFailure> {
        // With only `oldest`, Slack pages forward from it, so the page cap would drop the newest.
        let latest = Utc::now().timestamp() + 86_400;
        let params = [
            ("channel", channel_id.to_string()),
            ("oldest", since.to_string()),
            ("latest", latest.to_string()),
            ("inclusive", "true".to_string()),
            ("limit", PAGE_LIMIT.to_string()),
        ];
        let (mut messages, _, error) = self
            .slack_pages_up_to(
                token,
                "conversations.history",
                &params,
                "messages",
                MAX_DIRECT_PAGES,
            )
            .await;
        if let Some(e) = error {
            return Err(e.into());
        }
        let threaded: Vec<String> = messages
            .iter()
            .filter(|m| m.get("reply_count").and_then(Value::as_u64).unwrap_or(0) > 0)
            .filter(|m| {
                newer_than
                    .zip(str_field(m, "latest_reply"))
                    .is_none_or(|(seen, latest)| slack_ts_key(latest) > slack_ts_key(seen))
            })
            .filter_map(|m| str_field(m, "ts").map(str::to_string))
            .collect();
        for ts in threaded {
            messages.extend(
                self.slack_replies(token, channel_id, &ts, newer_than)
                    .await?,
            );
        }
        Ok(messages)
    }

    async fn slack_message(
        &self,
        token: &SlackToken,
        channel_id: &str,
        ts: &str,
    ) -> Result<Value, SlackFailure> {
        let params = [
            ("channel", channel_id.to_string()),
            ("ts", ts.to_string()),
            ("limit", PAGE_LIMIT.to_string()),
        ];
        let value = self
            .slack_get(token, "conversations.replies", &params)
            .await?;
        value
            .get("messages")
            .and_then(Value::as_array)
            .and_then(|messages| messages.iter().find(|m| str_field(m, "ts") == Some(ts)))
            .cloned()
            .ok_or_else(|| {
                SlackFailure::BadInput("Slack could not find the message in that link".into())
            })
    }

    async fn format_thread_messages(
        &self,
        token: &SlackToken,
        channel_id: &str,
        mut raw: Vec<Value>,
        owner: &str,
    ) -> Vec<SlackThreadMessage> {
        raw.retain(|m| !str_field(m, "subtype").is_some_and(|s| SYSTEM_SUBTYPES.contains(&s)));
        raw.sort_by_key(|m| slack_ts_key(str_field(m, "ts").unwrap_or_default()));
        raw.dedup_by(|a, b| str_field(a, "ts") == str_field(b, "ts"));
        let messages = self.format_slack_messages(token, channel_id, &raw).await;
        messages
            .into_iter()
            .zip(&raw)
            .map(|(message, m)| SlackThreadMessage {
                message: SlackMessage {
                    text: readable_text(&message.text),
                    ..message
                },
                is_self: str_field(m, "user") == Some(owner),
                has_files: m
                    .get("files")
                    .and_then(Value::as_array)
                    .is_some_and(|files| !files.is_empty()),
            })
            .collect()
    }
}

#[cfg(test)]
pub mod test_stub {
    //! A fake Slack Web API that records every call, so no test reaches slack.com.
    use super::*;
    use axum::{
        body::Bytes,
        extract::{Path, Query, State},
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::any,
        Json, Router,
    };

    #[derive(Debug, Clone)]
    pub struct StubCall {
        pub method: String,
        pub params: HashMap<String, String>,
        pub token: String,
    }

    #[derive(Default)]
    pub struct SlackStub {
        pub calls: Vec<StubCall>,
        pub posted: Vec<Value>,
        /// method -> (error, needed)
        pub failures: HashMap<&'static str, (&'static str, Option<&'static str>)>,
        /// method -> (429 replies left, Retry-After seconds)
        pub rate_limits: HashMap<&'static str, (usize, u64)>,
        pub history: Option<Vec<Value>>,
        /// Splits history and replies into cursor pages of this size.
        pub page_size: Option<usize>,
    }

    impl SlackStub {
        pub fn calls_to(&self, method: &str) -> Vec<StubCall> {
            self.calls
                .iter()
                .filter(|c| c.method == method)
                .cloned()
                .collect()
        }
    }

    pub type Stub = Arc<Mutex<SlackStub>>;

    fn user(id: &str, handle: &str, display: &str, real: &str, bot: bool) -> Value {
        json!({
            "id": id, "name": handle, "real_name": real, "is_bot": bot,
            "profile": { "display_name": display }
        })
    }

    fn channel(id: &str, name: &str, private: bool) -> Value {
        json!({
            "id": id, "name": name, "is_channel": !private, "is_group": private,
            "is_private": private, "num_members": 10, "topic": { "value": "Engineering" }
        })
    }

    fn im(id: &str, user: &str, deleted: bool) -> Value {
        json!({ "id": id, "user": user, "is_im": true, "is_user_deleted": deleted })
    }

    fn conversations() -> Vec<Value> {
        vec![
            im("D01SAM00001", "U02SAM00001", false),
            channel("C01-ENG", "engineering", false),
            im("D02GONE0001", "U09GONE0001", true),
            json!({
                "id": "C09GROUP001", "name": "mpdm-leon--sam--priya-1",
                "is_mpim": true, "is_group": true, "is_private": true
            }),
            channel("C02OPS00001", "Alpha-ops", true),
            im("D03CONN0001", "W01CONNECT1", false),
        ]
    }

    async fn handle(
        State(stub): State<Stub>,
        Path(method): Path<String>,
        Query(mut params): Query<HashMap<String, String>>,
        headers: HeaderMap,
        body: Bytes,
    ) -> Response {
        let posted: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        for (k, v) in posted.as_object().into_iter().flatten() {
            if let Some(v) = v.as_str() {
                params.insert(k.clone(), v.to_string());
            }
        }
        let token = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or_default()
            .to_string();
        let mut stub = stub.lock().unwrap();
        stub.calls.push(StubCall {
            method: method.clone(),
            params: params.clone(),
            token: token.clone(),
        });
        if let Some((left, after)) = stub.rate_limits.get_mut(method.as_str()) {
            if *left > 0 {
                *left -= 1;
                return (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", after.to_string())],
                )
                    .into_response();
            }
        }
        if let Some((error, needed)) = stub.failures.get(method.as_str()) {
            return Json(json!({ "ok": false, "error": error, "needed": needed })).into_response();
        }
        let param = |key: &str| params.get(key).cloned().unwrap_or_default();
        let second_page = !param("cursor").is_empty();
        let reply = match method.as_str() {
            "auth.test" if token == "xoxp-revoked" => {
                json!({ "ok": false, "error": "token_revoked" })
            }
            "auth.test" => {
                let user = if token.starts_with("xoxb-") {
                    "roger"
                } else {
                    "leon"
                };
                let user_id = if token.starts_with("xoxb-") {
                    "U0ROGER0001"
                } else {
                    "U01OWNER001"
                };
                json!({ "ok": true, "user": user, "user_id": user_id, "team": "Acme" })
            }
            "users.list" if !second_page => json!({
                "ok": true,
                "members": [
                    user("U01OWNER001", "leon", "Leon", "Leon D", false),
                    user("U02SAM00001", "sam", "Sam Smith", "Samuel Smith", false),
                ],
                "response_metadata": { "next_cursor": "u2" }
            }),
            "users.list" => json!({
                "ok": true,
                "members": [
                    user("U03PRIYA001", "priya", "", "Priya", false),
                    user("U04BOT00001", "deploybot", "", "Deploy Bot", true),
                ]
            }),
            "users.info" if param("user") == "W01CONNECT1" => {
                json!({ "ok": true, "user": user("W01CONNECT1", "connie", "Connie", "", false) })
            }
            "users.info" => json!({ "ok": false, "error": "user_not_found" }),
            "usergroups.list" => json!({
                "ok": true, "usergroups": [{ "id": "S01DESIGN", "handle": "design" }]
            }),
            "bots.info" => json!({ "ok": true, "bot": { "name": "Looked Up Bot" } }),
            "users.conversations" => {
                let types = param("types");
                let all = conversations();
                let page: Vec<&Value> = all
                    .iter()
                    .skip(if second_page { 3 } else { 0 })
                    .take(3)
                    .filter(|c| types.contains("im") || !(flag(c, "is_im") || flag(c, "is_mpim")))
                    .collect();
                json!({
                    "ok": true,
                    "channels": page,
                    "response_metadata": { "next_cursor": if second_page { "" } else { "c2" } }
                })
            }
            "conversations.list" => json!({
                "ok": true, "channels": [channel("C01-ENG", "engineering", false)]
            }),
            "conversations.info" if param("channel") == "C0NOFLAGS01" => {
                json!({ "ok": true, "channel": { "id": "C0NOFLAGS01" } })
            }
            "conversations.info" => match conversations()
                .into_iter()
                .find(|c| c["id"] == param("channel").as_str())
            {
                Some(found) => json!({ "ok": true, "channel": found }),
                None => json!({ "ok": false, "error": "channel_not_found" }),
            },
            "conversations.history" | "conversations.replies" => {
                let mut messages = stub.history.clone().unwrap_or_else(|| {
                    vec![json!({
                        "ts": "1713000100.000100",
                        "user": "alice",
                        "text": "Hello from stub Slack",
                        "reply_count": 0
                    })]
                });
                messages.extend(stub.posted.clone());
                match params.get("ts") {
                    Some(ts) => {
                        messages.retain(|m| m["ts"] == ts.as_str() || m["thread_ts"] == ts.as_str())
                    }
                    // Like Slack, history leaves thread replies to `conversations.replies`.
                    None => messages
                        .retain(|m| m["thread_ts"].is_null() || m["thread_ts"] == m["ts"]),
                }
                if let Some(oldest) = params.get("oldest") {
                    let inclusive = param("inclusive") == "true";
                    messages.retain(|m| {
                        let at = slack_ts_key(m["ts"].as_str().unwrap_or_default());
                        let from = slack_ts_key(oldest);
                        // Slack repeats a thread's parent even when it is older than `oldest`.
                        at > from
                            || (inclusive && at == from)
                            || params.get("ts").is_some_and(|ts| m["ts"] == ts.as_str())
                    });
                }
                let start: usize = param("cursor").parse().unwrap_or(0);
                let end = stub
                    .page_size
                    .map_or(messages.len(), |size| messages.len().min(start + size));
                let next = if end < messages.len() {
                    end.to_string()
                } else {
                    String::new()
                };
                json!({
                    "ok": true,
                    "messages": messages.get(start..end).unwrap_or_default(),
                    "response_metadata": { "next_cursor": next }
                })
            }
            "chat.getPermalink" => json!({
                "ok": true,
                "permalink": format!(
                    "https://acme.slack.com/archives/{}/p{}",
                    param("channel"),
                    param("message_ts").replace('.', "")
                )
            }),
            "chat.postMessage" => {
                let ts = &format!("{}.000100", 1_713_090_001 + stub.posted.len());
                let mut message = json!({
                    "ts": ts, "user": "test-bot", "text": param("text"), "reply_count": 0
                });
                if let Some(thread) = params.get("thread_ts") {
                    message["thread_ts"] = json!(thread);
                }
                stub.posted.push(message);
                // Posting to a person answers with the DM's own ID.
                let channel = match param("channel").as_str() {
                    "U02SAM00001" => "D01SAM00001".to_string(),
                    other => other.to_string(),
                };
                json!({ "ok": true, "ts": ts, "channel": channel })
            }
            _ => json!({ "ok": false, "error": "unknown_method" }),
        };
        Json(reply).into_response()
    }

    pub fn router(stub: Stub) -> Router {
        Router::new()
            .route("/{method}", any(handle))
            .with_state(stub)
    }

    pub async fn spawn() -> (ExternalIntegrations, Stub, tokio::task::JoinHandle<()>) {
        let stub = Stub::default();
        let app = Router::new().nest("/slack", router(stub.clone()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let ext = ExternalIntegrations::with_base_urls(
            format!("http://{addr}/graphql"),
            format!("http://{addr}/slack"),
        );
        (ext, stub, handle)
    }
}

#[cfg(test)]
mod tests {
    use super::test_stub::{spawn, Stub};
    use super::*;
    use crate::app::AppState;
    use crate::models::{ApprovalDecisionReq, ApprovalRequestRecord, CreateChatReq};
    use crate::runtime::agent_registry::AgentRegistry;
    use tokio::task::JoinHandle;

    fn user_settings() -> AppSettings {
        AppSettings {
            slack_user_token: "xoxp-test".into(),
            ..Default::default()
        }
    }

    fn bot_settings() -> AppSettings {
        AppSettings {
            slack_bot_token: "xoxb-test-token".into(),
            ..Default::default()
        }
    }

    #[test]
    fn test_token_precedence() {
        let env = |name: &str| Some(format!("env-{name}"));
        let chosen = |settings: &AppSettings, env: &dyn Fn(&str) -> Option<String>| {
            let t = choose_token(settings, env).unwrap();
            (t.secret, t.kind)
        };
        let mut settings = AppSettings {
            slack_user_token: "xoxp-saved".into(),
            slack_bot_token: "xoxb-saved".into(),
            ..Default::default()
        };
        assert_eq!(
            chosen(&settings, &env),
            ("xoxp-saved".into(), TokenKind::User)
        );
        settings.slack_user_token.clear();
        assert_eq!(
            chosen(&settings, &env),
            ("env-SLACK_USER_TOKEN".into(), TokenKind::User)
        );
        let bot_env = |name: &str| (name == "SLACK_BOT_TOKEN").then(|| "xoxb-env".to_string());
        assert_eq!(
            chosen(&settings, &bot_env),
            ("xoxb-saved".into(), TokenKind::Bot)
        );
        settings.slack_bot_token.clear();
        assert_eq!(
            chosen(&settings, &bot_env),
            ("xoxb-env".into(), TokenKind::Bot)
        );
        assert!(choose_token(&settings, |_| None).is_none());

        settings.slack_bot_token = "xoxp-legacy".into();
        assert_eq!(
            chosen(&settings, &bot_env),
            ("xoxp-legacy".into(), TokenKind::User)
        );
    }

    #[tokio::test]
    async fn test_failing_user_token_never_falls_back_to_bot() {
        let (ext, stub, handle) = spawn().await;
        stub.lock()
            .unwrap()
            .failures
            .insert("users.conversations", ("invalid_auth", None));
        let settings = AppSettings {
            slack_user_token: "xoxp-test".into(),
            slack_bot_token: "xoxb-test-token".into(),
            ..Default::default()
        };
        let err = ext.list_slack_channels(&settings).await.unwrap_err();
        assert_eq!(err, "Slack error: invalid_auth");
        let calls = stub.lock().unwrap().calls.clone();
        assert!(!calls.is_empty() && calls.iter().all(|c| c.token == "xoxp-test"));
        handle.abort();
    }

    #[tokio::test]
    async fn test_lists_every_page_and_names_direct_messages() {
        let (ext, stub, handle) = spawn().await;
        let channels = ext.list_slack_channels(&user_settings()).await.unwrap();
        let listed: Vec<(&str, ConversationKind)> =
            channels.iter().map(|c| (c.name.as_str(), c.kind)).collect();
        assert_eq!(
            listed,
            vec![
                ("Alpha-ops", ConversationKind::PrivateChannel),
                ("engineering", ConversationKind::Channel),
                ("Sam Smith, Priya", ConversationKind::GroupDm),
                ("Connie", ConversationKind::Dm),
                ("Sam Smith", ConversationKind::Dm),
            ]
        );
        let calls = stub.lock().unwrap().calls_to("users.conversations");
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].params["types"],
            "public_channel,private_channel,mpim,im"
        );
        assert_eq!(calls[0].params["exclude_archived"], "true");
        assert_eq!(calls[1].params["cursor"], "c2");

        let bot = ext.list_slack_channels(&bot_settings()).await.unwrap();
        assert_eq!(bot.len(), 1);
        let calls = stub.lock().unwrap().calls_to("conversations.list");
        assert_eq!(calls[0].params["types"], "public_channel,private_channel");
        assert_eq!(calls[0].params["exclude_archived"], "true");
        handle.abort();
    }

    #[tokio::test]
    async fn test_messages_name_mentions_apps_and_times() {
        let (ext, stub, handle) = spawn().await;
        stub.lock().unwrap().history = Some(vec![
            json!({ "ts": "1713000100.000100", "user": "U02SAM00001", "bot_id": "B0APP",
                "bot_profile": { "name": "Some App" },
                "text": "<@U01OWNER001> <@U03PRIYA001|p> <!subteam^S01DESIGN> <!subteam^S0X|@ops> <#C1|general> <!here> <@UNOPE> <@UGONE|ghost> <https://a.test|link>" }),
            json!({ "ts": "1713000101.0", "user": "U04BOT00001", "bot_id": "B1", "text": "a",
                "bot_profile": { "name": "Deploys" } }),
            json!({ "ts": "1713000102.0", "subtype": "bot_message", "bot_id": "B2",
                "username": "CI", "text": "b" }),
            json!({ "ts": "1713000103.0", "bot_id": "B3", "text": "c" }),
        ]);
        let (_, messages) = ext
            .get_slack_history("C01-ENG", None, 20, &user_settings())
            .await
            .unwrap();
        assert_eq!(
            messages[0].text,
            "@Leon @Priya @design @ops #general @here <@UNOPE> @ghost <https://a.test|link>"
        );
        assert_eq!(messages[0].created_at, "2024-04-13T09:21:40.000100+00:00");
        let authors: Vec<(&str, bool)> = messages
            .iter()
            .map(|m| (m.author.as_str(), m.is_app))
            .collect();
        assert_eq!(
            authors,
            vec![
                ("Sam Smith", false),
                ("Deploys", true),
                ("CI", true),
                ("Looked Up Bot", true),
            ]
        );
        handle.abort();
    }

    #[tokio::test]
    async fn test_name_lookup_failures_degrade_to_raw_ids() {
        let (ext, stub, handle) = spawn().await;
        {
            let mut stub = stub.lock().unwrap();
            stub.failures
                .insert("users.list", ("missing_scope", Some("users:read")));
            stub.history = Some(vec![json!({
                "ts": "1713000100.0", "user": "U02SAM00001", "text": "<@U01OWNER001>"
            })]);
        }
        for _ in 0..2 {
            let (_, messages) = ext
                .get_slack_history("C01-ENG", None, 20, &bot_settings())
                .await
                .unwrap();
            assert_eq!(messages[0].author, "U02SAM00001");
            assert_eq!(messages[0].text, "<@U01OWNER001>");
        }
        let stub = stub.lock().unwrap();
        assert_eq!(stub.calls_to("users.list").len(), 1);
        assert!(stub.calls_to("users.info").is_empty());
        handle.abort();
    }

    #[tokio::test]
    async fn test_channel_names_resolve_to_ids_but_people_do_not() {
        let (ext, stub, handle) = spawn().await;
        let (id, _) = ext
            .get_slack_history("#Engineering", None, 5, &user_settings())
            .await
            .unwrap();
        assert_eq!(id, "C01-ENG");
        assert_eq!(
            stub.lock().unwrap().calls_to("conversations.history")[0].params["channel"],
            "C01-ENG"
        );
        for person in ["sam", "Sam Smith", "@sam", "mpdm-leon--sam--priya-1"] {
            let err = ext
                .get_slack_history(person, None, 5, &user_settings())
                .await
                .unwrap_err();
            assert!(err.contains("slack_channels"), "{err}");
        }
        assert_eq!(
            stub.lock().unwrap().calls_to("conversations.history").len(),
            1
        );
        handle.abort();
    }

    #[tokio::test]
    async fn test_rate_limits_and_missing_scope() {
        let (ext, stub, handle) = spawn().await;
        stub.lock()
            .unwrap()
            .rate_limits
            .insert("users.conversations", (2, 0));
        assert!(ext.list_slack_channels(&user_settings()).await.is_ok());

        stub.lock()
            .unwrap()
            .rate_limits
            .insert("conversations.history", (1, 60));
        let err = ext
            .get_slack_history("C01-ENG", None, 5, &user_settings())
            .await
            .unwrap_err();
        assert!(err.contains("ratelimited"), "{err}");
        assert_eq!(
            stub.lock().unwrap().calls_to("conversations.history").len(),
            1
        );

        stub.lock().unwrap().failures.insert(
            "conversations.history",
            ("missing_scope", Some("im:history")),
        );
        let err = ext
            .get_slack_history("C01-ENG", None, 5, &user_settings())
            .await
            .unwrap_err();
        assert_eq!(err, "Slack error: missing_scope (needed: im:history)");
        handle.abort();
    }

    #[tokio::test]
    async fn test_post_recipient_and_posting_identity() {
        let (ext, stub, handle) = spawn().await;
        let settings = user_settings();
        for (arg, id, kind, summary) in [
            (
                "#engineering",
                "C01-ENG",
                "channel",
                "Post as you to #engineering",
            ),
            (
                "C02OPS00001",
                "C02OPS00001",
                "private_channel",
                "Post as you to #Alpha-ops",
            ),
            (
                "U02SAM00001",
                "U02SAM00001",
                "dm",
                "Post as you to Sam Smith (DM)",
            ),
            (
                "D01SAM00001",
                "D01SAM00001",
                "dm",
                "Post as you to Sam Smith (DM)",
            ),
            (
                "C09GROUP001",
                "C09GROUP001",
                "group_dm",
                "Post as you to Sam Smith, Priya (group DM)",
            ),
        ] {
            let post = ext
                .prepare_slack_post(arg, "hi", None, &settings)
                .await
                .unwrap();
            assert_eq!(post.summary, summary);
            assert_eq!(post.channel, id);
            assert_eq!(post.payload["channel"], id);
            assert_eq!(post.payload["recipient"]["kind"], kind);
            assert_eq!(
                post.payload["posting_as"],
                json!({ "name": "leon", "kind": "user" })
            );
        }
        for unconfirmed in ["C0MISSING01", "U0MISSING01"] {
            let err = ext
                .prepare_slack_post(unconfirmed, "hi", None, &settings)
                .await
                .unwrap_err();
            assert!(err.contains("Could not confirm"), "{err}");
        }

        let post = ext
            .prepare_slack_post("C0MISSING01", "hi", None, &bot_settings())
            .await
            .unwrap();
        assert_eq!(
            post.payload["recipient"],
            json!({ "id": "C0MISSING01", "label": "C0MISSING01", "kind": "unknown" })
        );
        assert_eq!(post.summary, "Post as @roger to C0MISSING01");
        assert!(stub.lock().unwrap().calls_to("chat.postMessage").is_empty());
        handle.abort();
    }

    #[tokio::test]
    async fn test_status_reports_account_and_refusal() {
        let (ext, stub, handle) = spawn().await;
        let status = ext.slack_status(&user_settings()).await;
        assert_eq!(
            serde_json::to_value(&status).unwrap(),
            json!({
                "configured": true, "token_kind": "user",
                "account": { "user": "leon", "team": "Acme" }, "error": null
            })
        );
        ext.slack_status(&user_settings()).await;
        assert_eq!(stub.lock().unwrap().calls_to("auth.test").len(), 1);

        let revoked = AppSettings {
            slack_user_token: "xoxp-revoked".into(),
            ..Default::default()
        };
        let status = ext.slack_status(&revoked).await;
        assert!(status.configured && status.account.is_none());
        assert_eq!(status.error.as_deref(), Some("Slack error: token_revoked"));
        assert!(!ext.slack_status(&AppSettings::default()).await.configured);
        handle.abort();
    }

    // ------------------------------------------------------------------------
    // Through the server
    // ------------------------------------------------------------------------

    struct Server {
        base: String,
        state: AppState,
        stub: Stub,
        handles: [JoinHandle<()>; 2],
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.handles.iter().for_each(JoinHandle::abort);
        }
    }

    async fn server(settings: AppSettings) -> Server {
        let (ext, stub, stub_handle) = spawn().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let db = Database::open_in_memory().unwrap();
        db.save_settings(&settings).unwrap();
        let agents = AgentRegistry::open_in_temp().unwrap();
        let mut state = AppState::new(db, agents, addr.port());
        state.external = ext;
        let app = crate::server::build_app(state.clone(), Arc::new(String::new()));
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Server {
            base: format!("http://{addr}"),
            state,
            stub,
            handles: [handle, stub_handle],
        }
    }

    impl Server {
        fn token(&self, chat_id: &str) -> String {
            self.state
                .session_tokens
                .mint(chat_id, "claude", "/tmp")
                .token
        }

        /// Calls an MCP tool as an agent; returns (is_error, text).
        fn mcp(&self, token: &str, tool: &str, arguments: Value) -> JoinHandle<(bool, String)> {
            let request = reqwest::Client::new()
                .post(format!("{}/mcp/integrations", self.base))
                .bearer_auth(token)
                .json(&json!({
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": { "name": tool, "arguments": arguments }
                }));
            tokio::spawn(async move {
                let value: Value = request.send().await.unwrap().json().await.unwrap();
                (
                    value["result"]["isError"].as_bool().unwrap(),
                    value["result"]["content"][0]["text"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                )
            })
        }

        fn read(&self, token: &str, channel: &str) -> JoinHandle<(bool, String)> {
            self.mcp(token, "slack_history", json!({ "channel": channel }))
        }

        fn http_read(&self, token: Option<&str>, channel: &str) -> JoinHandle<u16> {
            let mut request = reqwest::Client::new().get(format!(
                "{}/api/integrations/slack/channels/{channel}/history",
                self.base
            ));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            tokio::spawn(async move { request.send().await.unwrap().status().as_u16() })
        }

        async fn pending(&self) -> ApprovalRequestRecord {
            for _ in 0..1000 {
                if let Some(record) = self.state.approval_gate.list_pending().await.pop() {
                    return record;
                }
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            panic!("no approval was requested");
        }

        async fn decide(&self, id: &str, decision: &str, edited_payload: Option<Value>) {
            self.state
                .approval_gate
                .resolve(
                    id,
                    ApprovalDecisionReq {
                        decision: decision.into(),
                        edited_payload,
                        reason: None,
                    },
                )
                .await
                .unwrap();
        }

        fn prompts(&self) -> usize {
            self.state.db.list_approval_records(100).unwrap().len()
        }

        fn history_reads(&self) -> usize {
            self.stub
                .lock()
                .unwrap()
                .calls_to("conversations.history")
                .len()
        }
    }

    #[tokio::test]
    async fn test_dm_gate_asks_once_per_chat() {
        let server = server(user_settings()).await;
        let token = server.token("chat-a");

        let read = server.read(&token, "D01SAM00001");
        let prompt = server.pending().await;
        assert_eq!(prompt.action, "slack.dm_access");
        assert_eq!(prompt.source, "slack");
        assert_eq!(prompt.chat_id.as_deref(), Some("chat-a"));
        assert_eq!(
            prompt.payload,
            json!({
                "conversation": { "id": "D01SAM00001", "label": "Sam Smith", "kind": "dm" },
                "scope": "chat"
            })
        );
        assert_eq!(server.history_reads(), 0);
        server.decide(&prompt.id, "approve", None).await;
        assert!(!read.await.unwrap().0);

        // The grant covers every DM and group DM, over both entry points.
        assert!(!server.read(&token, "C09GROUP001").await.unwrap().0);
        assert_eq!(
            server.http_read(Some(&token), "D03CONN0001").await.unwrap(),
            200
        );
        assert_eq!(server.prompts(), 1);
        assert!(server
            .state
            .db
            .has_approved_approval("chat-a", DM_ACCESS_ACTION)
            .unwrap());

        // Another chat asks again; a group DM with a channel-like ID is still gated.
        let other = server.token("chat-b");
        let read = server.http_read(Some(&other), "C09GROUP001");
        let prompt = server.pending().await;
        assert_eq!(prompt.payload["conversation"]["kind"], "group_dm");
        assert_eq!(prompt.payload["conversation"]["label"], "Sam Smith, Priya");
        let reads = server.history_reads();
        server.decide(&prompt.id, "reject", None).await;
        assert_eq!(read.await.unwrap(), 403);
        assert_eq!(server.history_reads(), reads);

        let read = server.read(&other, "D01SAM00001");
        let prompt = server.pending().await;
        server.decide(&prompt.id, "reject", None).await;
        let (is_error, text) = read.await.unwrap();
        assert!(is_error && text.contains("Do not try again"), "{text}");
        assert_eq!(server.prompts(), 3);

        // The user's own requests and ordinary channels are never gated.
        assert_eq!(server.http_read(None, "D01SAM00001").await.unwrap(), 200);
        assert!(!server.read(&other, "#engineering").await.unwrap().0);
        assert!(!server.read(&other, "C02OPS00001").await.unwrap().0);
        assert_eq!(server.prompts(), 3);
    }

    #[tokio::test]
    async fn test_simultaneous_dm_reads_share_one_prompt() {
        let server = server(user_settings()).await;
        for (chat, decision, refused, blocked_elsewhere) in [
            ("chat-yes", "approve", false, true),
            ("chat-no", "reject", true, false),
        ] {
            let token = server.token(chat);
            let before = server.prompts();
            let infos = server
                .stub
                .lock()
                .unwrap()
                .calls_to("conversations.info")
                .len();
            let first = server.read(&token, "D01SAM00001");
            let second = server.read(&token, "D03CONN0001");
            let prompt = server.pending().await;
            while server
                .stub
                .lock()
                .unwrap()
                .calls_to("conversations.info")
                .len()
                < infos + 2
            {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(server.state.approval_gate.list_pending().await.len(), 1);
            if blocked_elsewhere {
                assert!(
                    !server
                        .read(&server.token("chat-free"), "C01-ENG")
                        .await
                        .unwrap()
                        .0
                );
            }
            server.decide(&prompt.id, decision, None).await;
            assert_eq!(first.await.unwrap().0, refused);
            assert_eq!(second.await.unwrap().0, refused);
            assert_eq!(server.prompts(), before + 1);
        }
    }

    #[tokio::test]
    async fn test_dm_gate_fails_closed() {
        let server = server(user_settings()).await;
        let token = server.token("chat-a");
        let (is_error, text) = server.read(&token, "C0NOFLAGS01").await.unwrap();
        assert!(is_error && text.contains("not read"), "{text}");
        server
            .stub
            .lock()
            .unwrap()
            .failures
            .insert("conversations.info", ("missing_scope", Some("mpim:read")));
        let (is_error, text) = server.read(&token, "C09GROUP001").await.unwrap();
        assert!(is_error && text.contains("mpim:read"), "{text}");
        assert!(server.read(&server.token(""), "C01-ENG").await.unwrap().0);
        assert_eq!(server.history_reads(), 0);
        assert_eq!(server.prompts(), 0);
    }

    #[tokio::test]
    async fn test_old_bot_token_without_info_scope_still_reads_channels() {
        let server = server(bot_settings()).await;
        server.stub.lock().unwrap().failures.insert(
            "conversations.info",
            ("missing_scope", Some("channels:read")),
        );
        let token = server.token("chat-a");
        assert!(!server.read(&token, "C01-ENG").await.unwrap().0);
        assert_eq!(server.prompts(), 0);

        let read = server.read(&token, "D01SAM00001");
        let prompt = server.pending().await;
        assert_eq!(prompt.payload["conversation"]["label"], "D01SAM00001");
        server.decide(&prompt.id, "reject", None).await;
        assert!(read.await.unwrap().0);
    }

    #[tokio::test]
    async fn test_approval_can_change_text_but_not_inject_a_thread() {
        let server = server(user_settings()).await;
        let token = server.token("chat-a");
        let edited = json!({ "channel": "C01-ENG", "text": "edited", "thread_ts": "9.9" });

        let post = server.mcp(
            &token,
            "slack_post",
            json!({ "channel": "#engineering", "text": "draft" }),
        );
        let prompt = server.pending().await;
        assert_eq!(prompt.summary, "Post as you to #engineering");
        assert_eq!(prompt.payload["recipient"]["label"], "engineering");
        server
            .decide(&prompt.id, "approve", Some(edited.clone()))
            .await;
        assert!(!post.await.unwrap().0);

        let request = reqwest::Client::new()
            .post(format!("{}/api/integrations/slack/messages", server.base))
            .bearer_auth(&token)
            .json(&json!({ "channel": "engineering", "text": "draft" }));
        let post = tokio::spawn(async move { request.send().await.unwrap().status().as_u16() });
        let prompt = server.pending().await;
        server.decide(&prompt.id, "approve", Some(edited)).await;
        assert_eq!(post.await.unwrap(), 200);

        let sent = server.stub.lock().unwrap().calls_to("chat.postMessage");
        assert_eq!(sent.len(), 2);
        for call in sent {
            assert_eq!(call.params["channel"], "C01-ENG");
            assert_eq!(call.params["text"], "edited");
            assert!(!call.params.contains_key("thread_ts"));
        }
    }

    #[tokio::test]
    async fn test_approval_can_redirect_a_reply_as_a_new_message() {
        let server = server(user_settings()).await;
        let token = server.token("chat-a");
        let post = server.mcp(
            &token,
            "slack_post",
            json!({ "channel": "#engineering", "text": "Hi <@U02SAM00001>", "thread_ts": "1.2" }),
        );
        let prompt = server.pending().await;
        assert_eq!(prompt.payload["text"], "Hi @Sam Smith");
        assert_eq!(
            prompt.payload["mentions"],
            json!([{ "id": "U02SAM00001", "name": "Sam Smith" }])
        );
        let mut edited = prompt.payload.clone();
        edited["channel"] = json!("C02OPS00001");
        server.decide(&prompt.id, "approve", Some(edited)).await;

        let (is_error, text) = post.await.unwrap();
        assert!(!is_error, "{text}");
        let response: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(response["edited"], true);
        assert_eq!(response["channel_changed"], true);
        assert_eq!(response["sent_to"], "#Alpha-ops");

        let sent = server.stub.lock().unwrap().calls_to("chat.postMessage");
        assert_eq!(sent[0].params["channel"], "C02OPS00001");
        assert_eq!(sent[0].params["text"], "Hi <@U02SAM00001>");
        assert!(!sent[0].params.contains_key("thread_ts"));
    }

    #[test]
    fn test_mentions_survive_being_shown_by_name() {
        let mention = |id: &str, name: &str| SlackMention {
            id: id.into(),
            name: name.into(),
        };
        let mentions = [mention("U1", "Kate"), mention("U2", "Kate Cleavely")];
        let raw = "<@U2> and <@U1|kate>, mail a@Kate.com, not @Katelyn <@U9>";
        let shown = show_mentions(raw, &mentions);
        assert_eq!(
            shown,
            "@Kate Cleavely and @Kate, mail a@Kate.com, not @Katelyn <@U9>"
        );
        assert_eq!(
            restore_mentions(&shown, &mentions),
            "<@U2> and <@U1>, mail a@Kate.com, not @Katelyn <@U9>"
        );
    }

    #[tokio::test]
    async fn test_rejection_tells_the_agent_where_attached_files_are() {
        let server = server(user_settings()).await;
        let token = server.token("chat-a");
        let post = server.mcp(
            &token,
            "slack_post",
            json!({ "channel": "#engineering", "text": "draft" }),
        );
        let prompt = server.pending().await;
        let status = reqwest::Client::new()
            .post(format!(
                "{}/api/approvals/{}/respond",
                server.base, prompt.id
            ))
            .json(&json!({
                "decision": "reject",
                "reason": "Use this screenshot",
                "attachments": [{
                    "id": "a1", "filename": "a1.png", "original_name": "shot.png",
                    "mime": "image/png", "size": 1, "url": "/api/attachments/a1.png",
                    "is_image": true, "created_at": "2026-01-01T00:00:00Z"
                }]
            }))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status.as_u16(), 200);
        let (is_error, text) = post.await.unwrap();
        assert!(is_error, "{text}");
        assert!(text.contains("Use this screenshot"), "{text}");
        assert!(text.contains("[Attached files: shot.png ("), "{text}");
        assert!(server.stub.lock().unwrap().calls_to("chat.postMessage").is_empty());
    }

    #[tokio::test]
    async fn test_agents_cannot_attach_slack_context() {
        let server = server(user_settings()).await;
        let chat = server
            .state
            .db
            .create_chat(CreateChatReq::default())
            .unwrap();
        let status = reqwest::Client::new()
            .post(format!("{}/api/chats/{}/messages", server.base, chat.id))
            .bearer_auth(server.token("chat-a"))
            .json(&json!({
                "content": "read this",
                "context_items": [{
                    "id": "ctx", "kind": "slack", "ref_id": "D01SAM00001", "title": "Sam"
                }]
            }))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status.as_u16(), 403);
        assert!(server.stub.lock().unwrap().calls.is_empty());
    }

    #[tokio::test]
    async fn test_settings_only_save_usable_user_tokens() {
        let server = server(bot_settings()).await;
        let client = reqwest::Client::new();
        let patch = |body: Value| {
            let request = client
                .patch(format!("{}/api/settings", server.base))
                .json(&body);
            async move {
                let response = request.send().await.unwrap();
                let status = response.status().as_u16();
                (status, response.json::<Value>().await.unwrap())
            }
        };
        for (body, expected) in [
            (
                json!({ "slack_user_token": "xoxb-secret" }),
                "That's a bot token",
            ),
            (
                json!({ "slack_user_token": "xapp-secret" }),
                "app-level token",
            ),
            (json!({ "slack_user_token": "secret" }), "starts with xoxp-"),
            (
                json!({ "slack_user_token": "xoxp-revoked" }),
                "token_revoked",
            ),
            (
                json!({ "slack_bot_token": "xoxb-secret" }),
                "instead of a bot token",
            ),
        ] {
            let mut body = body;
            body["user_name"] = json!("Not Saved");
            let (status, reply) = patch(body).await;
            let error = reply["error"].as_str().unwrap();
            assert_eq!(status, 400);
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains("secret") && !error.contains("xoxp-revoked"));
        }
        let saved = server.state.db.get_settings().unwrap();
        assert_eq!(saved.slack_user_token, "");
        assert_eq!(saved.slack_bot_token, "xoxb-test-token");
        assert_ne!(saved.user_name, "Not Saved");

        let (status, reply) = patch(json!({
            "slack_user_token": "  xoxp-good  ",
            "slack_bot_token": "xoxb-test-token"
        }))
        .await;
        assert_eq!(status, 200);
        assert_eq!(reply["slack_user_token"], "xoxp-good");

        server
            .stub
            .lock()
            .unwrap()
            .failures
            .insert("auth.test", ("fatal_error", None));
        assert_eq!(
            patch(json!({ "slack_user_token": "xoxp-offline" })).await.0,
            200
        );
        let (status, reply) = patch(json!({ "slack_user_token": "", "slack_bot_token": "" })).await;
        assert_eq!(status, 200);
        assert_eq!(reply["slack_user_token"], "");
        assert_eq!(reply["slack_bot_token"], "");
    }
}
