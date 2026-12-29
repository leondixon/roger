//! Work that outlives a request: the lookup, contacting and testing, sign-in results, and
//! picking cards back up after a restart.

use super::types::{AuthNeed, Candidate, McpSetup, SetupMode, SetupStep, SetupTest};
use super::{catalog, edit_setup, has_values, selected, show_saved, Card, McpSetups};
use crate::app::ServerState;
use crate::mcp::client::{ConnectError, ConnectErrorKind, ToolInfo};
use crate::mcp::oauth::{GrantEvent, GrantSlot, GrantStatus};
use crate::mcp::registry::{McpServerConfig, ServerSecrets, UpsertMcpServerReq};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use tokio::sync::broadcast::error::RecvError;

const RESERVED_IDS: &[&str] = &["roger", "setups", "import", "discover", "sign-in"];

fn failed(message: impl Into<String>) -> ConnectError {
    ConnectError {
        kind: ConnectErrorKind::Failed,
        message: message.into(),
    }
}

/// What one contact with a server returned, and whether anything identified the user.
struct Contact {
    result: Result<Vec<ToolInfo>, ConnectError>,
    identified: bool,
}

/// A server can echo what it was sent, and its words go on the card.
fn scrub(
    result: Result<Vec<ToolInfo>, ConnectError>,
    sent: &[&String],
) -> Result<Vec<ToolInfo>, ConnectError> {
    let hidden: Vec<&str> = sent
        .iter()
        .flat_map(|value| value.split_whitespace().chain([value.as_str()]))
        .filter(|value| value.len() >= 8)
        .collect();
    let clean = |text: String| {
        hidden
            .iter()
            .fold(text, |text, value| text.replace(value, "[hidden]"))
    };
    match result {
        Ok(tools) => Ok(tools
            .into_iter()
            .map(|tool| ToolInfo {
                name: clean(tool.name),
                description: clean(tool.description),
            })
            .collect()),
        Err(error) => Err(ConnectError {
            kind: error.kind,
            message: clean(error.message),
        }),
    }
}

/// The saved server, when the card still points at exactly the same place.
fn unchanged<'a>(
    saved: Option<&'a McpServerConfig>,
    candidate: &Candidate,
) -> Option<&'a McpServerConfig> {
    saved.filter(|s| {
        s.transport == candidate.transport && catalog::display_target(s) == candidate.target
    })
}

/// Plain values already in a server's settings, apart from the ones being replaced.
fn plain_values(
    values: &HashMap<String, String>,
    replaced: &HashMap<String, String>,
) -> HashMap<String, String> {
    values
        .iter()
        .filter(|(name, _)| !replaced.contains_key(*name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn server_id(name: &str, taken: &[McpServerConfig]) -> String {
    let mut slug = String::new();
    for c in name.to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut slug = slug.trim_end_matches('-').to_string();
    if slug.is_empty() {
        slug = "server".into();
    }
    // `roger-*` names are Roger's own built-in servers.
    if slug.starts_with("roger-") || RESERVED_IDS.contains(&slug.as_str()) {
        slug = format!("my-{slug}");
    }
    let free = |id: &str| !taken.iter().any(|s| s.id.eq_ignore_ascii_case(id));
    if free(&slug) {
        return slug;
    }
    (2..)
        .map(|n| format!("{slug}-{n}"))
        .find(|id| free(id))
        .unwrap_or(slug)
}

fn request(candidate: &Candidate, id: String) -> UpsertMcpServerReq {
    UpsertMcpServerReq {
        id,
        name: candidate.name.clone(),
        description: candidate.description.clone(),
        transport: candidate.transport.clone(),
        command: candidate.command.clone(),
        args: candidate.args.clone(),
        url: candidate.url.clone(),
        enabled: true,
        ..Default::default()
    }
}

impl McpSetups {
    /// Listens for sign-in results and resumes the cards left open by the last run. Call once
    /// the app is up.
    pub fn start(&self, state: &ServerState) {
        if self.listening.swap(true, Ordering::SeqCst) {
            return;
        }
        let mut events = self.backend.subscribe();
        let (setups, app) = (self.clone(), state.clone());
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => setups.on_grant(&app, event).await,
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
        self.recover(state);
    }

    /// Keys and sign-ins for open cards lived in memory, so nothing may still rely on them.
    fn recover(&self, state: &ServerState) {
        let mut lookups = Vec::new();
        {
            let mut cards = self.lock();
            for card in cards.iter_mut() {
                let setup = &mut card.setup;
                setup.grant = GrantStatus::None;
                if matches!(setup.test, Some(SetupTest::Running)) {
                    setup.test = None;
                }
                let needed_values = matches!(setup.auth, Some(AuthNeed::SignIn | AuthNeed::Key));
                if setup.mode == SetupMode::Add && needed_values {
                    if matches!(setup.test, Some(SetupTest::Passed { .. })) {
                        setup.test = None;
                    }
                    if setup.step == SetupStep::Access {
                        setup.step = SetupStep::Connect;
                    }
                }
                if setup.step == SetupStep::Lookup {
                    lookups.push((setup.id.clone(), card.generation));
                }
            }
            if let Err(e) = self.persist(&cards) {
                eprintln!("[mcp-setup] {}", e.message());
            }
        }
        for (id, generation) in lookups {
            self.spawn_lookup(state, id, generation);
        }
    }

    pub(super) fn spawn_lookup(&self, state: &ServerState, id: String, generation: u64) {
        let (setups, state) = (self.clone(), state.clone());
        tokio::spawn(async move { setups.lookup(&state, &id, generation).await });
    }

    async fn lookup(&self, state: &ServerState, id: &str, generation: u64) {
        let Some((setup, _)) = self.snapshot(id, generation) else {
            return;
        };
        let term = catalog::clean_term(&setup.query);
        let backend = self.backend.clone();
        let local = tokio::task::spawn_blocking(move || backend.discover_local())
            .await
            .unwrap_or_default();
        let local = catalog::local_candidates(&term, local);
        let (registry, error) = match catalog::search_registry(&self.registry_url, &term).await {
            Ok(servers) => (catalog::rank(&term, servers), None),
            Err(e) => {
                eprintln!("[mcp-setup] {e}");
                (Vec::new(), Some(catalog::REGISTRY_UNREACHABLE.to_string()))
            }
        };
        self.apply(state, id, generation, |card| {
            card.setup.candidates = catalog::merge(local, registry);
            card.setup.selected = card.setup.candidates.first().map(|c| c.id.clone());
            card.setup.lookup_error = error;
            card.setup.step = SetupStep::Address;
        });
    }

    pub(super) fn spawn_probe(&self, state: &ServerState, id: &str, generation: u64) {
        let (setups, state, id) = (self.clone(), state.clone(), id.to_string());
        tokio::spawn(async move { setups.probe(&state, &id, generation).await });
    }

    /// The URL actually contacted: a saved server's own, since the card may hide part of it.
    pub(super) fn connection_url(&self, setup: &McpSetup, candidate: &Candidate) -> String {
        let saved = self.saved_server(setup);
        unchanged(saved.as_ref(), candidate)
            .map_or_else(|| candidate.url.clone(), |s| s.url.clone())
    }

    async fn contact(&self, setup: &McpSetup, draft: &ServerSecrets) -> Contact {
        let not_contacted = |message: &str| Contact {
            result: Err(failed(message)),
            identified: true,
        };
        let Some(candidate) =
            selected(setup).filter(|c| setup.approved_target.as_deref() == Some(c.target.as_str()))
        else {
            return not_contacted("Allow this address or command first.");
        };
        let saved = self.saved_server(setup);
        let same = unchanged(saved.as_ref(), candidate);
        if candidate.id == "saved" && same.is_none() {
            return not_contacted(
                "This server changed since the card opened. Close the card and open it again.",
            );
        }

        if candidate.transport == "stdio" {
            let env = match same {
                Some(server) if !has_values(draft) => match self.backend.resolved_env(server) {
                    Ok(env) => env,
                    Err(e) => {
                        return not_contacted(&format!("Roger couldn't read the saved keys: {e}"))
                    }
                },
                Some(server) => {
                    let mut env = plain_values(&server.env, &draft.env);
                    env.extend(draft.env.clone());
                    env
                }
                None => draft.env.clone(),
            };
            let (command, args) = match same {
                Some(server) => (&server.command, &server.args),
                None => (&candidate.command, &candidate.args),
            };
            let result = self.backend.connect_stdio(command, args, &env).await;
            return Contact {
                result: scrub(result, &env.values().collect::<Vec<_>>()),
                identified: !env.is_empty(),
            };
        }

        if candidate.transport == "sse" {
            return not_contacted("This server uses the older SSE connection, which Roger can't test. Agents can still use it.");
        }
        let url = same.map_or(&candidate.url, |s| &s.url);
        let signed_in = setup.grant == GrantStatus::SignedIn;
        let saved_key = same.filter(|_| !has_values(draft) && !signed_in);
        let mut identified = signed_in || has_values(draft);
        let mut headers = match (saved_key, same) {
            (Some(server), _) => {
                identified |= server.oauth || !server.secret_headers.is_empty();
                match self.backend.resolved_headers(server) {
                    Ok(headers) => headers,
                    Err(e) => {
                        return not_contacted(&format!("Roger couldn't read the saved keys: {e}"))
                    }
                }
            }
            (None, Some(server)) => plain_values(&server.headers, &draft.headers),
            (None, None) => HashMap::new(),
        };
        headers.extend(draft.headers.clone());
        let slot = if signed_in {
            Some(GrantSlot::Draft(setup.id.clone()))
        } else {
            saved_key
                .filter(|s| s.oauth)
                .map(|s| GrantSlot::Server(s.id.clone()))
        };
        let mut force_refresh = false;
        let result = loop {
            if let Some(slot) = &slot {
                match self
                    .backend
                    .access_token(slot.clone(), url, force_refresh)
                    .await
                {
                    Ok(Some(token)) => {
                        headers.insert("Authorization".into(), format!("Bearer {token}"));
                    }
                    Ok(None) => {
                        return not_contacted("You're not signed in any more. Sign in again.")
                    }
                    Err(e) => {
                        return not_contacted(&format!("Roger couldn't use the sign-in: {e}"))
                    }
                }
            }
            let mut result = self.backend.connect_http(url, &headers).await;
            match &mut result {
                Err(e) if slot.is_some() && e.kind == ConnectErrorKind::Refused => {
                    if force_refresh {
                        e.message = "The server refused your sign-in. Try signing in again.".into();
                        break result;
                    }
                    // It may have ended the token early, so renew it once, as the relay does.
                    force_refresh = true;
                }
                _ => break result,
            }
        };
        Contact {
            result: scrub(result, &headers.values().collect::<Vec<_>>()),
            identified,
        }
    }

    async fn probe(&self, state: &ServerState, id: &str, generation: u64) {
        let Some((setup, draft)) = self.snapshot(id, generation) else {
            return;
        };
        let contact = self.contact(&setup, &draft).await;
        let Some(candidate) = selected(&setup) else {
            return;
        };
        let remote = candidate.transport != "stdio";
        let anonymous = !contact.identified;
        let needs_values = anonymous && candidate.inputs.iter().any(|i| i.required);
        match contact.result {
            Ok(_) if needs_values => {
                self.apply(state, id, generation, |card| {
                    card.setup.auth = Some(AuthNeed::Key);
                    card.setup.test = None;
                });
            }
            Ok(tools) if setup.mode == SetupMode::Edit => {
                self.save_tested(state, id, generation, tools).await;
            }
            Ok(tools) => {
                self.apply(state, id, generation, |card| {
                    if anonymous {
                        card.setup.auth = Some(AuthNeed::None);
                    }
                    card.setup.test = Some(SetupTest::Passed { tools });
                    card.setup.step = SetupStep::Access;
                });
            }
            Err(error) => {
                self.apply(state, id, generation, |card| {
                    let needed = match error.kind {
                        ConnectErrorKind::SignInRequired => Some(AuthNeed::SignIn),
                        ConnectErrorKind::Refused => Some(AuthNeed::Key),
                        _ => None,
                    }
                    .filter(|_| remote && anonymous);
                    card.setup.step = SetupStep::Connect;
                    match needed {
                        Some(need) => {
                            card.setup.auth = Some(need);
                            card.setup.test = None;
                        }
                        None => card.setup.test = Some(SetupTest::Failed { error }),
                    }
                });
            }
        }
    }

    /// A passing test on a saved server keeps what changed, then shows the server again.
    async fn save_tested(&self, state: &ServerState, id: &str, generation: u64, tools: Vec<ToolInfo>) {
        let claimed = {
            let mut cards = self.lock();
            cards
                .iter_mut()
                .find(|c| c.setup.id == id && c.generation == generation && !c.busy)
                .map(|card| {
                    card.busy = true;
                    (card.setup.clone(), card.draft.clone())
                })
        };
        let Some((setup, draft)) = claimed else {
            return;
        };
        let saved = self.save_edit(&setup, draft).await;
        self.complete(state, id, |card| match saved {
            Ok(server) => {
                card.reset_connection();
                show_saved(&mut card.setup, &server, self.backend.signed_in(&server.id));
                card.setup.test = Some(SetupTest::Passed { tools });
                card.setup.step = SetupStep::Manage;
            }
            Err(e) => {
                card.setup.test = Some(SetupTest::Failed {
                    error: failed(format!("It works, but Roger couldn't save it: {e}")),
                });
                card.setup.step = SetupStep::Connect;
            }
        });
    }

    async fn save_edit(
        &self,
        setup: &McpSetup,
        draft: ServerSecrets,
    ) -> Result<McpServerConfig, String> {
        let existing = self
            .saved_server(setup)
            .ok_or("This server has been removed. Close the card.")?;
        let candidate = selected(setup).ok_or("Choose an address first.")?;
        let same = unchanged(Some(&existing), candidate);
        let signed_in = setup.grant == GrantStatus::SignedIn;
        if same.is_some() && !has_values(&draft) {
            if !signed_in {
                return Ok(existing);
            }
            // Only the sign-in changed, so the saved settings and keys stay as they are.
            if existing.oauth {
                self.backend.promote(&setup.id, &existing.id).await?;
                return Ok(existing);
            }
        }

        let mut req = request(candidate, existing.id.clone());
        req.name = existing.name.clone();
        req.description = existing.description.clone();
        req.enabled = existing.enabled;
        req.agents = existing.agents.clone();
        req.repos = existing.repos.clone();
        req.oauth = signed_in;
        if let Some(server) = same {
            req.url = server.url.clone();
            req.command = server.command.clone();
            req.args = server.args.clone();
            req.env = plain_values(&server.env, &draft.env);
            req.headers = plain_values(&server.headers, &draft.headers);
        }
        // Moving the sign-in first means a failure leaves the saved server as it was.
        if signed_in {
            self.backend.promote(&setup.id, &existing.id).await?;
        }
        let server = self.backend.save_server(req, draft)?;
        if existing.oauth && !server.oauth {
            self.backend
                .forget(GrantSlot::Server(server.id.clone()))
                .await?;
        }
        Ok(server)
    }

    pub(super) async fn save_new(
        &self,
        setup: &McpSetup,
        draft: ServerSecrets,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpServerConfig, String> {
        let candidate = selected(setup).ok_or("Choose an address first.")?;
        let mut req = request(candidate, server_id(&candidate.name, &self.registry.list()));
        req.agents = agents;
        req.repos = repos;
        req.oauth = setup.grant == GrantStatus::SignedIn;
        let signed_in = req.oauth;
        let server = self.backend.save_server(req, draft)?;
        if signed_in {
            if let Err(e) = self.backend.promote(&setup.id, &server.id).await {
                self.registry.delete(&server.id)?;
                return Err(e);
            }
        }
        Ok(server)
    }

    pub(super) async fn on_grant(&self, state: &ServerState, event: GrantEvent) {
        match event.slot {
            GrantSlot::Draft(id) => self.on_draft_grant(state, &id, event.status).await,
            GrantSlot::Server(id) => {
                if let GrantStatus::Failed { message } = event.status {
                    self.sign_in_expired(state, &id, message);
                }
            }
        }
    }

    async fn on_draft_grant(&self, state: &ServerState, id: &str, status: GrantStatus) {
        let waiting = |card: &Card| {
            card.setup.id == id
                && card.setup.grant == GrantStatus::Waiting
                && card.approved().is_ok()
        };
        let Some((setup, generation)) = self
            .lock()
            .iter()
            .find(|c| waiting(c))
            .map(|c| (c.setup.clone(), c.generation))
        else {
            return;
        };
        match status {
            GrantStatus::SignedIn => {
                let Some(candidate) = selected(&setup) else {
                    return;
                };
                let url = self.connection_url(&setup, candidate);
                // A token for an address chosen earlier doesn't count.
                let token = self
                    .backend
                    .access_token(GrantSlot::Draft(id.to_string()), &url, false)
                    .await;
                if !matches!(token, Ok(Some(_))) {
                    return;
                }
                let mut next = None;
                self.apply(state, id, generation, |card| {
                    card.setup.grant = GrantStatus::SignedIn;
                    card.setup.auth = Some(AuthNeed::SignIn);
                    card.setup.test = Some(SetupTest::Running);
                    card.supersede();
                    next = Some(card.generation);
                });
                if let Some(generation) = next {
                    self.spawn_probe(state, id, generation);
                }
            }
            GrantStatus::Failed { message } => {
                self.apply(state, id, generation, |card| {
                    card.setup.grant = GrantStatus::Failed { message };
                });
            }
            GrantStatus::None | GrantStatus::Waiting => {}
        }
    }

    /// A saved sign-in stopped working: put a card up asking for a new one.
    fn sign_in_expired(&self, state: &ServerState, server_id: &str, message: String) {
        let Some(server) = self.registry.get(server_id).filter(|s| s.oauth) else {
            return;
        };
        let mut cards = self.lock();
        let existing = cards
            .iter()
            .position(|c| c.setup.server.as_ref().is_some_and(|s| s.id == server.id));
        let before = existing.map(|index| cards[index].setup.clone());
        let index = existing.unwrap_or_else(|| {
            let mut setup = edit_setup(
                &server,
                server.name.clone(),
                self.backend.signed_in(&server.id),
            );
            setup.step = SetupStep::Connect;
            cards.push(Card::new(setup));
            cards.len() - 1
        });
        let card = &mut cards[index];
        if card.busy {
            return;
        }
        card.setup.sign_in_expired = true;
        // Agents keep reporting the old sign-in while the user makes a new one, which must
        // not overwrite it.
        let replacing = matches!(
            card.setup.grant,
            GrantStatus::Waiting | GrantStatus::SignedIn
        ) || card.setup.test == Some(SetupTest::Running);
        if !replacing {
            card.setup.grant = GrantStatus::Failed { message };
            // Someone changing the address is left where they are.
            if card.setup.step == SetupStep::Manage && card.approved().is_ok() {
                card.setup.step = SetupStep::Connect;
            }
        }
        if before.as_ref() == Some(&card.setup) {
            return;
        }
        if let Err(e) = self.commit(state, &cards, index) {
            eprintln!("[mcp-setup] {}", e.message());
        }
    }
}
