//! MCP setup cards: find a server, have the user allow its exact address or command, connect,
//! and choose who gets it.

mod backend;
mod background;
pub mod catalog;
pub mod command_line;
mod flow;
mod guard;
pub mod routes;
pub mod tool;
pub use roger_mcp::setup::types;

#[cfg(test)]
mod tests;

use crate::coordination::orchestrator::types::OrchEvent;
use crate::app::ServerState;
use crate::mcp::oauth::{GrantStatus, McpOAuth};
use crate::mcp::registry::{McpRegistry, McpServerConfig, ServerSecrets};
use backend::{Backend, Live};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard};
use types::{AuthNeed, Candidate, McpSetup, McpSetupUpdate, SetupMode, SetupStep};

const MAX_QUERY: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetupError {
    NotFound(String),
    Invalid(String),
    Conflict(String),
    Failed(String),
}

impl SetupError {
    pub fn message(&self) -> &str {
        match self {
            Self::NotFound(m) | Self::Invalid(m) | Self::Conflict(m) | Self::Failed(m) => m,
        }
    }

    fn gone() -> Self {
        Self::NotFound("That setup card has already been closed.".into())
    }
}

struct Card {
    setup: McpSetup,
    /// Raised whenever work already running for this card must be ignored.
    generation: u64,
    /// Keys typed into this card. In memory only.
    draft: ServerSecrets,
    /// Being saved or removed: nothing else may change it until that ends.
    busy: bool,
}

impl Card {
    fn new(setup: McpSetup) -> Self {
        Self {
            setup,
            generation: 0,
            draft: ServerSecrets::default(),
            busy: false,
        }
    }

    fn selected(&self) -> Option<&Candidate> {
        selected(&self.setup)
    }

    fn approved(&self) -> Result<&Candidate, SetupError> {
        self.selected()
            .filter(|c| self.setup.approved_target.as_deref() == Some(c.target.as_str()))
            .ok_or_else(|| SetupError::Conflict("Allow this address or command first.".into()))
    }

    fn supersede(&mut self) {
        self.generation += 1;
    }

    /// Forgets everything tied to the current address: approval, keys, sign-in and test.
    fn reset_connection(&mut self) {
        self.setup.approved_target = None;
        self.setup.auth = None;
        self.setup.grant = GrantStatus::None;
        self.setup.test = None;
        self.setup.sign_in_expired = false;
        self.draft = ServerSecrets::default();
        self.supersede();
    }
}

fn selected(setup: &McpSetup) -> Option<&Candidate> {
    let id = setup.selected.as_deref()?;
    setup.candidates.iter().find(|c| c.id == id)
}

fn has_values(secrets: &ServerSecrets) -> bool {
    !secrets.headers.is_empty() || !secrets.env.is_empty()
}

/// What opens a card, from Roger's tool or the UI.
#[derive(Debug, Default)]
pub struct OpenRequest {
    pub query: String,
    pub edit: bool,
    pub server_id: Option<String>,
    pub confirm_remove: bool,
    pub request_text: Option<String>,
    pub suggested_repo: Option<String>,
    /// An address or command the user wrote themselves.
    pub address: Option<String>,
}

#[derive(Clone)]
pub struct McpSetups {
    registry: McpRegistry,
    backend: Arc<dyn Backend>,
    registry_url: Arc<str>,
    path: Arc<PathBuf>,
    cards: Arc<Mutex<Vec<Card>>>,
    listening: Arc<AtomicBool>,
}

impl McpSetups {
    pub fn open(data_dir: &Path, registry: McpRegistry, oauth: McpOAuth) -> Self {
        let backend = Arc::new(Live {
            registry: registry.clone(),
            oauth,
        });
        Self::with_backend(data_dir, registry, backend, catalog::REGISTRY_URL)
    }

    fn with_backend(
        data_dir: &Path,
        registry: McpRegistry,
        backend: Arc<dyn Backend>,
        registry_url: &str,
    ) -> Self {
        let path = data_dir.join("mcp_setups.json");
        let cards = load(&path).into_iter().map(Card::new).collect();
        Self {
            registry,
            backend,
            registry_url: registry_url.into(),
            path: Arc::new(path),
            cards: Arc::new(Mutex::new(cards)),
            listening: Arc::default(),
        }
    }

    /// Open cards, oldest first.
    pub fn list(&self) -> Vec<McpSetup> {
        self.lock().iter().map(|c| c.setup.clone()).collect()
    }

    pub fn get(&self, id: &str) -> Option<McpSetup> {
        self.lock()
            .iter()
            .find(|c| c.setup.id == id)
            .map(|c| c.setup.clone())
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Card>> {
        // A panic elsewhere must not take every card down with it.
        self.cards
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn persist(&self, cards: &[Card]) -> Result<(), SetupError> {
        let setups: Vec<&McpSetup> = cards.iter().map(|c| &c.setup).collect();
        write_private(&self.path, &setups)
            .map_err(|e| SetupError::Failed(format!("Roger couldn't save the setup card: {e}")))
    }

    fn publish(state: &ServerState, setup_id: &str, setup: Option<McpSetup>) {
        state.orchestrator.publish_event(
            state,
            OrchEvent::McpSetupUpdated {
                update: McpSetupUpdate {
                    setup_id: setup_id.to_string(),
                    setup,
                },
            },
        );
    }

    /// Persists and announces card `index`. Called with the lock held, so events stay in order.
    fn commit(
        &self,
        state: &ServerState,
        cards: &[Card],
        index: usize,
    ) -> Result<McpSetup, SetupError> {
        self.persist(cards)?;
        let setup = cards[index].setup.clone();
        Self::publish(state, &setup.id, Some(setup.clone()));
        Ok(setup)
    }

    /// A change the user asked for. `change` must check everything before it mutates.
    fn change<T>(
        &self,
        state: &ServerState,
        id: &str,
        change: impl FnOnce(&mut Card) -> Result<T, SetupError>,
    ) -> Result<(McpSetup, T), SetupError> {
        let mut cards = self.lock();
        let index = idle_index(&cards, id)?;
        let out = change(&mut cards[index])?;
        Ok((self.commit(state, &cards, index)?, out))
    }

    /// The result of background work, dropped when the card moved on since it started.
    fn apply(
        &self,
        state: &ServerState,
        id: &str,
        generation: u64,
        apply: impl FnOnce(&mut Card),
    ) -> bool {
        let mut cards = self.lock();
        let Some(index) = cards
            .iter()
            .position(|c| c.setup.id == id && c.generation == generation && !c.busy)
        else {
            return false;
        };
        apply(&mut cards[index]);
        if let Err(e) = self.commit(state, &cards, index) {
            eprintln!("[mcp-setup] {}", e.message());
        }
        true
    }

    /// Ends the work a card was busy with and shows its outcome.
    fn complete(
        &self,
        state: &ServerState,
        id: &str,
        apply: impl FnOnce(&mut Card),
    ) -> Option<McpSetup> {
        let mut cards = self.lock();
        let index = cards.iter().position(|c| c.setup.id == id)?;
        cards[index].busy = false;
        apply(&mut cards[index]);
        if let Err(e) = self.commit(state, &cards, index) {
            eprintln!("[mcp-setup] {}", e.message());
        }
        Some(cards[index].setup.clone())
    }

    /// A card as background work sees it, while it is still the one that work started for.
    fn snapshot(&self, id: &str, generation: u64) -> Option<(McpSetup, ServerSecrets)> {
        self.lock()
            .iter()
            .find(|c| c.setup.id == id && c.generation == generation)
            .map(|c| (c.setup.clone(), c.draft.clone()))
    }

    fn close(&self, state: &ServerState, id: &str) -> Result<(), SetupError> {
        let mut cards = self.lock();
        cards.retain(|c| c.setup.id != id);
        self.persist(&cards)?;
        Self::publish(state, id, None);
        Ok(())
    }

    fn release(&self, id: &str) {
        if let Some(card) = self.lock().iter_mut().find(|c| c.setup.id == id) {
            card.busy = false;
        }
    }

    fn saved_server(&self, setup: &McpSetup) -> Option<McpServerConfig> {
        self.registry.get(&setup.server.as_ref()?.id)
    }

    fn saved_names(&self) -> String {
        let names: Vec<String> = self.registry.list().into_iter().map(|s| s.name).collect();
        if names.is_empty() {
            "There are no saved MCP servers yet.".into()
        } else {
            format!("Saved MCP servers: {}.", names.join(", "))
        }
    }

    /// Opens a card, or returns the one already open for the same server.
    pub fn open_card(&self, state: &ServerState, req: OpenRequest) -> Result<McpSetup, SetupError> {
        let edit = req.edit || req.confirm_remove;
        let by_id = req
            .server_id
            .as_deref()
            .map(|id| {
                self.registry.get(id).ok_or_else(|| {
                    SetupError::NotFound(format!("That server isn't saved. {}", self.saved_names()))
                })
            })
            .transpose()?;
        let query = match &by_id {
            Some(server) if req.query.trim().is_empty() => server.name.clone(),
            _ => clean_query(&req.query)?,
        };
        let term = catalog::clean_term(&query);
        let saved = by_id.or_else(|| catalog::match_saved(&term, &self.registry.list()).cloned());
        if saved.is_none() && edit {
            return Err(SetupError::NotFound(format!(
                "No saved MCP server matches that name. {}",
                self.saved_names()
            )));
        }

        let typed = req
            .address
            .as_deref()
            .map(|address| {
                let name = match &saved {
                    Some(server) => server.name.clone(),
                    None => catalog::capitalize(&term),
                };
                if address.starts_with("https://") || address.starts_with("http://") {
                    catalog::typed_url(address, &name)
                } else {
                    catalog::typed_command(address, &name)
                }
            })
            .transpose()
            .map_err(SetupError::Invalid)?;
        if let Some(server) = saved {
            return self.open_edit(state, &server, query, req, typed);
        }

        let mut cards = self.lock();
        let existing = cards.iter().position(|c| {
            c.setup.mode == SetupMode::Add && catalog::clean_term(&c.setup.query) == term
        });
        if let Some(index) = existing {
            let card = &mut cards[index];
            let new_address = typed
                .filter(|t| !card.busy && card.selected().is_none_or(|c| c.target != t.target));
            let Some(typed) = new_address else {
                return Ok(card.setup.clone());
            };
            choose_typed(card, typed);
            return self.commit(state, &cards, index);
        }

        let mut setup = new_setup(SetupMode::Add, SetupStep::Lookup, query);
        setup.request_text = req.request_text;
        setup.suggested_repo = req.suggested_repo;
        setup.builtin = catalog::builtin(&term);
        let mut card = Card::new(setup);
        let needs_lookup = typed.is_none();
        if let Some(typed) = typed {
            choose_typed(&mut card, typed);
        }
        let id = card.setup.id.clone();
        cards.push(card);
        let index = cards.len() - 1;
        let setup = self.commit(state, &cards, index)?;
        drop(cards);
        if needs_lookup {
            self.spawn_lookup(state, id, 0);
        }
        Ok(setup)
    }

    fn open_edit(
        &self,
        state: &ServerState,
        server: &McpServerConfig,
        query: String,
        req: OpenRequest,
        typed: Option<Candidate>,
    ) -> Result<McpSetup, SetupError> {
        // An address other than the saved one is a change the user still has to allow.
        let typed = typed.filter(|t| t.target != catalog::display_target(server));
        let mut cards = self.lock();
        let existing = cards
            .iter()
            .position(|c| c.setup.server.as_ref().is_some_and(|s| s.id == server.id));
        let index = match existing {
            Some(index) => {
                let card = &mut cards[index];
                if card.busy || (!req.confirm_remove && typed.is_none()) {
                    return Ok(card.setup.clone());
                }
                if req.confirm_remove {
                    card.setup.confirm_remove = true;
                    card.setup.step = SetupStep::Manage;
                }
                index
            }
            None => {
                let mut setup = edit_setup(server, query, self.backend.signed_in(&server.id));
                setup.request_text = req.request_text;
                setup.suggested_repo = req.suggested_repo;
                setup.confirm_remove = req.confirm_remove;
                cards.push(Card::new(setup));
                cards.len() - 1
            }
        };
        if let Some(typed) = typed {
            choose_typed(&mut cards[index], typed);
        }
        self.commit(state, &cards, index)
    }
}

fn idle_index(cards: &[Card], id: &str) -> Result<usize, SetupError> {
    let index = cards
        .iter()
        .position(|c| c.setup.id == id)
        .ok_or_else(SetupError::gone)?;
    if cards[index].busy {
        return Err(SetupError::Conflict(
            "Roger is still saving this one. Try again in a moment.".into(),
        ));
    }
    Ok(index)
}

fn clean_query(raw: &str) -> Result<String, SetupError> {
    let query = raw
        .chars()
        .filter(|c| c.is_whitespace() || !guard::is_hidden_char(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if query.is_empty() {
        return Err(SetupError::Invalid("Say which MCP server you want.".into()));
    }
    if guard::looks_like_key(&query) {
        return Err(SetupError::Invalid(guard::KEY_IN_ADDRESS.into()));
    }
    Ok(query.chars().take(MAX_QUERY).collect())
}

fn new_setup(mode: SetupMode, step: SetupStep, query: String) -> McpSetup {
    McpSetup {
        id: format!("mcps-{}", uuid::Uuid::new_v4()),
        mode,
        step,
        query,
        request_text: None,
        candidates: Vec::new(),
        selected: None,
        lookup_error: None,
        builtin: None,
        approved_target: None,
        auth: None,
        grant: GrantStatus::None,
        test: None,
        suggested_repo: None,
        server: None,
        sign_in_expired: false,
        confirm_remove: false,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

/// Points a card on a saved server at that server's current settings. It was allowed when it
/// was saved, so it can be tested and signed in to without allowing it again.
fn show_saved(setup: &mut McpSetup, server: &McpServerConfig, signed_in: bool) {
    let candidate = catalog::saved_candidate(server);
    let view = catalog::saved_view(server, signed_in);
    setup.approved_target = (!candidate.target.contains("${")).then(|| candidate.target.clone());
    setup.auth = match view.auth.as_str() {
        _ if server.oauth => Some(AuthNeed::SignIn),
        "key" => Some(AuthNeed::Key),
        _ => None,
    };
    setup.selected = Some(candidate.id.clone());
    setup.candidates = vec![candidate];
    setup.server = Some(view);
}

fn edit_setup(server: &McpServerConfig, query: String, signed_in: bool) -> McpSetup {
    let mut setup = new_setup(SetupMode::Edit, SetupStep::Manage, query);
    setup.builtin = catalog::builtin(&catalog::clean_term(&server.name));
    show_saved(&mut setup, server, signed_in);
    setup
}

fn runs_same_program(a: &Candidate, b: &Candidate) -> bool {
    fn package(args: &[String]) -> Option<&str> {
        let spec = args.iter().find(|arg| !arg.starts_with('-'))?;
        let name = spec.split("==").next().unwrap_or(spec);
        Some(match name.rfind('@') {
            Some(at) if at > 0 => &name[..at],
            _ => name,
        })
    }
    a.transport == "stdio"
        && b.transport == "stdio"
        && a.command == b.command
        && package(&a.args) == package(&b.args)
}

fn choose_typed(card: &mut Card, mut typed: Candidate) {
    // An edited command still needs the values the original asked for.
    if let Some(edited) = card
        .selected()
        .filter(|c| runs_same_program(c, &typed))
    {
        typed.inputs = edited.inputs.clone();
    }
    card.reset_connection();
    card.setup.candidates.retain(|c| c.id != typed.id);
    card.setup.selected = Some(typed.id.clone());
    card.setup.candidates.push(typed);
    card.setup.step = SetupStep::Address;
}

fn load(path: &Path) -> Vec<McpSetup> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|e| {
        eprintln!("[mcp-setup] ignoring unreadable {}: {e}", path.display());
        Vec::new()
    })
}

fn write_private(path: &Path, setups: &[&McpSetup]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(setups).map_err(|e| e.to_string())?;
    let temp = path.with_extension("json.tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&temp)
        .and_then(|mut file| file.write_all(&json))
        .and_then(|()| fs::rename(&temp, path))
        .map_err(|e| format!("write {}: {e}", path.display()))
}
