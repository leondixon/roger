//! What the user does on a card.

use super::types::{
    AuthNeed, Candidate, CandidateSource, InputKind, McpSetup, SavedServer, SetupInput, SetupMode,
    SetupStep, SetupTest,
};
use super::{catalog, choose_typed, guard, idle_index, show_saved, Card, McpSetups, SetupError};
use crate::app::ServerState;
use crate::mcp::oauth::{GrantSlot, GrantStatus};
use crate::mcp::registry::ServerSecrets;
use std::collections::HashMap;

const NOT_ASKED: &str = "Roger didn't ask for that value.";

fn invalid(message: &str) -> SetupError {
    SetupError::Invalid(message.into())
}

fn conflict(message: &str) -> SetupError {
    SetupError::Conflict(message.into())
}

fn is_remote(transport: &str) -> bool {
    matches!(transport, "http" | "sse")
}

/// Saved-server actions only make sense on a card that was opened on one.
fn saved_id(card: &Card) -> Result<String, SetupError> {
    match (&card.setup.mode, &card.setup.server) {
        (SetupMode::Edit, Some(server)) => Ok(server.id.clone()),
        _ => Err(conflict("This server hasn't been added yet.")),
    }
}

/// What the connect step may be sent: the declared inputs, or a key for an address that
/// declares none.
fn accepted_inputs(candidate: &Candidate) -> Vec<SetupInput> {
    if candidate.inputs.is_empty() && is_remote(&candidate.transport) {
        vec![SetupInput {
            name: "Authorization".into(),
            kind: InputKind::Header,
            secret: true,
            required: true,
            description: String::new(),
            prefix: "Bearer ".into(),
        }]
    } else {
        candidate.inputs.clone()
    }
}

fn with_prefix(input: &SetupInput, value: &str) -> String {
    let has_prefix = value
        .to_ascii_lowercase()
        .starts_with(&input.prefix.to_ascii_lowercase());
    // `Basic …` or another scheme the user typed themselves.
    let has_scheme = input.name.eq_ignore_ascii_case("authorization") && value.contains(' ');
    if has_prefix || has_scheme {
        value.to_string()
    } else {
        format!("{}{value}", input.prefix)
    }
}

fn read_values(
    candidate: &Candidate,
    mut values: HashMap<String, String>,
) -> Result<ServerSecrets, SetupError> {
    let mut secrets = ServerSecrets::default();
    for input in accepted_inputs(candidate) {
        let value = values.remove(&input.name).unwrap_or_default();
        let value = value.trim();
        if value.is_empty() {
            if input.required {
                return Err(SetupError::Invalid(format!(
                    "Enter a value for {}.",
                    input.name
                )));
            }
            continue;
        }
        if value.chars().any(char::is_control) {
            return Err(SetupError::Invalid(format!(
                "The value for {} has a line break in it. Copy it again.",
                input.name
            )));
        }
        let map = match input.kind {
            InputKind::Header => &mut secrets.headers,
            InputKind::Env => &mut secrets.env,
        };
        map.insert(input.name.clone(), with_prefix(&input, value));
    }
    if !values.is_empty() {
        return Err(invalid(NOT_ASKED));
    }
    Ok(secrets)
}

impl McpSetups {
    async fn forget_draft(&self, id: &str) {
        if let Err(e) = self.backend.forget(GrantSlot::Draft(id.to_string())).await {
            eprintln!("[mcp-setup] couldn't forget a sign-in: {e}");
        }
    }

    pub async fn select(
        &self,
        state: &ServerState,
        id: &str,
        candidate_id: &str,
        option_id: Option<&str>,
    ) -> Result<McpSetup, SetupError> {
        let (setup, ()) = self.change(state, id, |card| {
            let index = card
                .setup
                .candidates
                .iter()
                .position(|c| c.id == candidate_id)
                .ok_or_else(|| invalid("That choice is no longer on the card."))?;
            let url = option_id
                .map(|option| {
                    card.setup.candidates[index]
                        .options
                        .iter()
                        .find(|o| o.id == option)
                        .map(|o| o.url.clone())
                        .ok_or_else(|| invalid("That choice is no longer on the card."))
                })
                .transpose()?;
            if let Some(url) = url {
                card.setup.candidates[index].target = url.clone();
                card.setup.candidates[index].url = url;
            }
            card.reset_connection();
            card.setup.selected = Some(candidate_id.to_string());
            card.setup.step = SetupStep::Address;
            Ok(())
        })?;
        self.forget_draft(id).await;
        Ok(setup)
    }

    pub async fn custom(
        &self,
        state: &ServerState,
        id: &str,
        url: Option<&str>,
        command_line: Option<&str>,
    ) -> Result<McpSetup, SetupError> {
        let (setup, ()) = self.change(state, id, |card| {
            let name = match &card.setup.server {
                Some(server) => server.name.clone(),
                None => catalog::capitalize(&catalog::clean_term(&card.setup.query)),
            };
            let typed = match (url, command_line) {
                (Some(url), None) => catalog::typed_url(url, &name),
                (None, Some(line)) => catalog::typed_command(line, &name),
                _ => Err("Enter either an address or a command.".to_string()),
            }
            .map_err(SetupError::Invalid)?;
            choose_typed(card, typed);
            Ok(())
        })?;
        self.forget_draft(id).await;
        Ok(setup)
    }

    pub async fn approve(
        &self,
        state: &ServerState,
        id: &str,
        target: &str,
    ) -> Result<McpSetup, SetupError> {
        let saved = self.get(id).and_then(|s| self.saved_server(&s));
        let (setup, probe) = self.change(state, id, |card| {
            let candidate = card
                .selected()
                .ok_or_else(|| conflict("Choose an address first."))?
                .clone();
            if candidate.target != target {
                return Err(conflict(
                    "The address changed while you were looking. Check it and allow it again.",
                ));
            }
            match candidate.source {
                CandidateSource::Saved => {}
                _ if is_remote(&candidate.transport) => {
                    guard::check_url(&candidate.url).map_err(SetupError::Invalid)?
                }
                _ if target.contains("${") => {
                    return Err(invalid("Roger doesn't fill in ${…} placeholders."))
                }
                _ => {}
            }
            let unchanged = saved.as_ref().is_some_and(|server| {
                server.transport == candidate.transport && catalog::display_target(server) == target
            });
            card.reset_connection();
            card.setup.approved_target = Some(target.to_string());
            card.setup.step = SetupStep::Connect;
            let probe = if is_remote(&candidate.transport) {
                true
            } else {
                card.setup.auth = Some(if candidate.inputs.is_empty() {
                    AuthNeed::None
                } else {
                    AuthNeed::Key
                });
                candidate.inputs.is_empty() || unchanged
            };
            if probe {
                card.setup.test = Some(SetupTest::Running);
            }
            Ok(probe.then_some(card.generation))
        })?;
        self.forget_draft(id).await;
        if let Some(generation) = probe {
            self.spawn_probe(state, id, generation);
        }
        Ok(setup)
    }

    pub async fn connect_oauth(
        &self,
        state: &ServerState,
        id: &str,
    ) -> Result<(String, McpSetup), SetupError> {
        let (_, (url, generation)) = self.change(state, id, |card| {
            let candidate = card.approved()?;
            if !is_remote(&candidate.transport) {
                return Err(invalid("A command on this Mac has no browser sign-in."));
            }
            let url = self.connection_url(&card.setup, candidate);
            card.draft = ServerSecrets::default();
            card.setup.grant = GrantStatus::Waiting;
            card.setup.test = None;
            card.setup.auth = Some(AuthNeed::SignIn);
            card.setup.step = SetupStep::Connect;
            card.supersede();
            Ok((url, card.generation))
        })?;
        match self
            .backend
            .begin(GrantSlot::Draft(id.to_string()), &url)
            .await
        {
            Ok(auth_url) => {
                let setup = self.get(id).ok_or_else(SetupError::gone)?;
                Ok((auth_url, setup))
            }
            Err(e) => {
                let message = format!("Roger couldn't start the sign-in: {e}");
                self.apply(state, id, generation, |card| {
                    card.setup.grant = GrantStatus::Failed {
                        message: message.clone(),
                    };
                });
                Err(SetupError::Invalid(message))
            }
        }
    }

    pub async fn connect_values(
        &self,
        state: &ServerState,
        id: &str,
        values: HashMap<String, String>,
    ) -> Result<McpSetup, SetupError> {
        let (setup, generation) = self.change(state, id, |card| {
            let candidate = card.approved()?;
            if matches!(card.setup.step, SetupStep::Lookup | SetupStep::Address) {
                return Err(conflict("Allow this address or command first."));
            }
            card.draft = read_values(candidate, values)?;
            card.setup.grant = GrantStatus::None;
            if matches!(card.setup.auth, None | Some(AuthNeed::None)) {
                card.setup.auth = Some(AuthNeed::Key);
            }
            card.setup.test = Some(SetupTest::Running);
            card.setup.step = SetupStep::Connect;
            card.supersede();
            Ok(card.generation)
        })?;
        self.forget_draft(id).await;
        self.spawn_probe(state, id, generation);
        Ok(setup)
    }

    pub async fn test(&self, state: &ServerState, id: &str) -> Result<McpSetup, SetupError> {
        let saved = self.get(id).and_then(|s| self.saved_server(&s));
        let (setup, generation) = self.change(state, id, |card| {
            let candidate = card.approved()?;
            if matches!(card.setup.step, SetupStep::Lookup | SetupStep::Address) {
                return Err(conflict("Allow this address or command first."));
            }
            let missing_values = !is_remote(&candidate.transport)
                && saved.is_none()
                && candidate.inputs.iter().any(|i| i.required)
                && !super::has_values(&card.draft);
            if missing_values {
                return Err(conflict("Enter the values the server asks for first."));
            }
            card.setup.test = Some(SetupTest::Running);
            if card.setup.step == SetupStep::Access {
                card.setup.step = SetupStep::Connect;
            }
            card.supersede();
            Ok(card.generation)
        })?;
        self.spawn_probe(state, id, generation);
        Ok(setup)
    }

    pub async fn back(
        &self,
        state: &ServerState,
        id: &str,
        step: SetupStep,
    ) -> Result<McpSetup, SetupError> {
        let (setup, ()) = self.change(state, id, |card| {
            match step {
                SetupStep::Address => {
                    card.reset_connection();
                    card.setup.step = SetupStep::Address;
                }
                SetupStep::Connect => {
                    card.approved()?;
                    card.setup.step = SetupStep::Connect;
                }
                _ => return Err(invalid("The card can't go back to that step.")),
            }
            Ok(())
        })?;
        if step == SetupStep::Address {
            self.forget_draft(id).await;
        }
        Ok(setup)
    }

    /// Checks agents and repos against what exists. `kept` are repos the server already has.
    fn check_access(
        state: &ServerState,
        agents: Vec<String>,
        repos: Vec<String>,
        kept: &[String],
    ) -> Result<(Vec<String>, Vec<String>), SetupError> {
        let projects = state.db.list_projects().map_err(SetupError::Failed)?;
        if agents.iter().any(|a| state.agents.get(a).is_none()) {
            return Err(invalid("One of those agents no longer exists."));
        }
        let known = |repo: &String| {
            kept.contains(repo)
                || projects
                    .iter()
                    .any(|p| !p.path.is_empty() && &p.path == repo)
        };
        if !repos.iter().all(known) {
            return Err(invalid(
                "One of those repos is no longer a project in Roger.",
            ));
        }
        let unique = |mut list: Vec<String>| {
            list.sort();
            list.dedup();
            list
        };
        Ok((unique(agents), unique(repos)))
    }

    /// Takes a card for work that must not be interleaved with anything else.
    fn claim<T>(
        &self,
        id: &str,
        check: impl FnOnce(&Card) -> Result<T, SetupError>,
    ) -> Result<(T, McpSetup, ServerSecrets), SetupError> {
        let mut cards = self.lock();
        let index = idle_index(&cards, id)?;
        let out = check(&cards[index])?;
        let card = &mut cards[index];
        card.busy = true;
        // Whatever was still running is now ignored.
        card.supersede();
        if card.setup.test == Some(SetupTest::Running) {
            card.setup.test = None;
        }
        Ok((out, card.setup.clone(), card.draft.clone()))
    }

    pub async fn finish(
        &self,
        state: &ServerState,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
        allow_failed: bool,
    ) -> Result<SavedServer, SetupError> {
        let (agents, repos) = Self::check_access(state, agents, repos, &[])?;
        let ((), setup, draft) = self.claim(id, |card| {
            if card.setup.mode != SetupMode::Add {
                return Err(conflict("This server is already added."));
            }
            card.approved()?;
            if !matches!(card.setup.step, SetupStep::Connect | SetupStep::Access) {
                return Err(conflict("Allow this address or command first."));
            }
            match card.setup.test {
                Some(SetupTest::Running) => Err(conflict("Roger is still testing it.")),
                Some(SetupTest::Passed { .. }) => Ok(()),
                _ if allow_failed => Ok(()),
                _ => Err(conflict("The test hasn't passed yet.")),
            }
        })?;
        match self.save_new(&setup, draft, agents, repos).await {
            Ok(server) => {
                self.close(state, id)?;
                Ok(catalog::saved_view(
                    &server,
                    self.backend.signed_in(&server.id),
                ))
            }
            Err(e) => {
                self.release(id);
                Err(SetupError::Failed(format!(
                    "Roger couldn't add the server: {e}"
                )))
            }
        }
    }

    pub async fn access(
        &self,
        state: &ServerState,
        id: &str,
        agents: Vec<String>,
        repos: Vec<String>,
    ) -> Result<McpSetup, SetupError> {
        let kept = self
            .get(id)
            .and_then(|s| s.server)
            .map(|s| s.repos)
            .unwrap_or_default();
        let (agents, repos) = Self::check_access(state, agents, repos, &kept)?;
        let (setup, ()) = self.change(state, id, |card| {
            let server_id = saved_id(card)?;
            let server = self
                .backend
                .set_access(&server_id, agents, repos)
                .map_err(SetupError::Failed)?;
            card.setup.server = Some(catalog::saved_view(
                &server,
                self.backend.signed_in(&server.id),
            ));
            Ok(())
        })?;
        Ok(setup)
    }

    pub async fn sign_out(&self, state: &ServerState, id: &str) -> Result<McpSetup, SetupError> {
        let (server_id, _, _) = self.claim(id, saved_id)?;
        let signed_out = match self.backend.sign_out(&server_id) {
            Ok(server) => self
                .backend
                .forget(GrantSlot::Server(server_id))
                .await
                .map(|()| server),
            Err(e) => Err(e),
        };
        let server = match signed_out {
            Ok(server) => server,
            Err(e) => {
                self.release(id);
                return Err(SetupError::Failed(e));
            }
        };
        let setup = self
            .complete(state, id, |card| {
                card.reset_connection();
                show_saved(&mut card.setup, &server, self.backend.signed_in(&server.id));
                card.setup.step = SetupStep::Manage;
            })
            .ok_or_else(SetupError::gone)?;
        self.forget_draft(id).await;
        Ok(setup)
    }

    pub async fn remove(&self, state: &ServerState, id: &str) -> Result<(), SetupError> {
        let (server_id, _, _) = self.claim(id, saved_id)?;
        let removed = match self.registry.delete(&server_id) {
            Ok(_) => self.backend.forget(GrantSlot::Server(server_id)).await,
            Err(e) => Err(e),
        };
        if let Err(e) = removed {
            self.release(id);
            return Err(SetupError::Failed(format!(
                "Roger couldn't remove the server: {e}"
            )));
        }
        self.forget_draft(id).await;
        self.close(state, id)
    }

    pub async fn dismiss(&self, state: &ServerState, id: &str) -> Result<(), SetupError> {
        idle_index(&self.lock(), id)?;
        self.close(state, id)?;
        self.forget_draft(id).await;
        Ok(())
    }
}
