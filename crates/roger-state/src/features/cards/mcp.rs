use crate::logic::integrations::mcp_setup::{
    access_payload, access_ready, agent_choices, connect_view, filled_values, initial_access,
    is_safe_auth_url, key_fields, primary_action, repo_choices, selected_candidate, setup_name,
    setup_view, AccessSelection, ConnectView, McpSetupForm, PrimaryAction, SignInMethod,
};
use crate::{AppState, BackendEffect};
use roger_core::{McpCardAction, McpEditing, NativeAction};
use roger_protocol::{
    McpCandidateSource, McpCommand, McpSetup, McpSetupCustomBody, McpSetupMode, McpSetupStep,
};
use std::collections::{BTreeMap, HashMap};

const VALUE: &str = "mcp-value:";
const ADDRESS: &str = "";
pub fn mcp_value_field(setup_id: &str, name: &str) -> String {
    format!("{VALUE}{setup_id}:{name}")
}

pub fn mcp_address_field(setup_id: &str) -> String {
    mcp_value_field(setup_id, ADDRESS)
}
#[derive(Clone, Default)]
struct Typed(BTreeMap<(String, String), String>);

impl std::fmt::Debug for Typed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Typed({} fields)", self.0.len())
    }
}

#[derive(Debug, Clone, Default)]
pub struct McpCards {
    drafts: HashMap<String, McpCardDraft>,
    typed: Typed,
}

#[derive(Debug, Clone, Default)]
pub struct McpCardDraft {
    custom: Option<bool>,
    pub others: bool,
    pub use_key: bool,
    pub add_anyway: bool,
    access: Option<AccessSelection>,
    pub all_tools: bool,
    pub editing: Option<McpEditing>,
    removing: Option<bool>,
    auth_url: Option<String>,
    sent: Option<Sent>,
    notice: Option<String>,
}

#[derive(Debug, Clone)]
struct Sent {
    command: McpCommand,
    screen: Screen,
}

type Screen = (McpSetupStep, Option<ConnectView>);

fn setup_of(command: &McpCommand) -> Option<&str> {
    match command {
        McpCommand::SelectCandidate { id, .. }
        | McpCommand::SetCustom { id, .. }
        | McpCommand::Approve { id, .. }
        | McpCommand::ConnectOAuth { id }
        | McpCommand::ConnectValues { id, .. }
        | McpCommand::Test { id }
        | McpCommand::Finish { id, .. }
        | McpCommand::Back { id, .. }
        | McpCommand::SetAccess { id, .. }
        | McpCommand::SignOut { id }
        | McpCommand::Remove { id }
        | McpCommand::DismissSetup { id } => Some(id),
        _ => None,
    }
}

impl AppState {
    pub fn mcp_setup(&self, id: &str) -> Option<&McpSetup> {
        let setups = &self.features.settings.mcp_setups;
        setups.iter().find(|setup| setup.id == id)
    }

    pub fn mcp_draft(&self, id: &str) -> McpCardDraft {
        let drafts = &self.features.cards.mcp.drafts;
        drafts.get(id).cloned().unwrap_or_default()
    }

    pub fn mcp_typed(&self, setup_id: &str, name: &str) -> &str {
        let key = (setup_id.to_string(), name.to_string());
        let typed = &self.features.cards.mcp.typed.0;
        typed.get(&key).map_or("", String::as_str)
    }

    pub(crate) fn type_in_mcp_field(&mut self, field: &str, text: String) -> bool {
        let Some((setup_id, name)) = field
            .strip_prefix(VALUE)
            .and_then(|rest| rest.split_once(':'))
        else {
            return false;
        };
        let key = (setup_id.to_string(), name.to_string());
        self.features.cards.mcp.typed.0.insert(key, text);
        true
    }

    pub(crate) fn forget_mcp_card(&mut self, setup_id: &str) {
        let cards = &mut self.features.cards.mcp;
        cards.drafts.remove(setup_id);
        cards.typed.0.retain(|(id, _), _| id != setup_id);
    }

    pub fn mcp_view(&self, setup: &McpSetup) -> McpSetupStep {
        setup_view(setup, self.mcp_draft(&setup.id).add_anyway)
    }

    fn mcp_screen(&self, setup: &McpSetup) -> Screen {
        let view = self.mcp_view(setup);
        let stage = (view == McpSetupStep::Connect).then(|| connect_view(setup));
        (view, stage)
    }
    pub fn mcp_busy(&self, setup_id: &str) -> Option<McpCommand> {
        let sent = self
            .features
            .cards
            .mcp
            .drafts
            .get(setup_id)?
            .sent
            .as_ref()?;
        self.is_loading(sent.command.clone())
            .then(|| sent.command.clone())
    }
    pub fn mcp_error(&self, setup: &McpSetup) -> Option<String> {
        let draft = self.features.cards.mcp.drafts.get(&setup.id)?;
        let sent = draft.sent.as_ref()?;
        if sent.screen != self.mcp_screen(setup) {
            return None;
        }
        draft
            .notice
            .clone()
            .or_else(|| self.load_error(sent.command.clone()).map(str::to_string))
    }

    fn mcp_changing_saved(setup: &McpSetup) -> bool {
        setup.mode == McpSetupMode::Edit
            && selected_candidate(setup).is_some_and(|c| c.source == McpCandidateSource::Saved)
    }

    pub fn mcp_custom_open(&self, setup: &McpSetup) -> bool {
        let draft = self.mcp_draft(&setup.id);
        let open = draft
            .custom
            .unwrap_or_else(|| Self::mcp_changing_saved(setup));
        open || setup.candidates.is_empty()
    }

    pub fn mcp_custom_text<'a>(&'a self, setup: &'a McpSetup) -> &'a str {
        let prefilled = self.mcp_draft(&setup.id).custom.is_none()
            && Self::mcp_changing_saved(setup)
            && !self
                .features
                .cards
                .mcp
                .typed
                .0
                .contains_key(&(setup.id.clone(), ADDRESS.to_string()));
        match selected_candidate(setup) {
            Some(candidate) if prefilled => &candidate.target,
            _ => self.mcp_typed(&setup.id, ADDRESS),
        }
    }
    pub fn mcp_access(&self, setup: &McpSetup) -> AccessSelection {
        if let Some(access) = self.mcp_draft(&setup.id).access {
            return access;
        }
        let repos = repo_choices(setup, &self.projects);
        let paths: Vec<&str> = repos.iter().map(|repo| repo.path.as_str()).collect();
        initial_access(setup, &paths, &self.mcp_agent_ids(setup))
    }

    fn mcp_agent_ids(&self, setup: &McpSetup) -> Vec<String> {
        agent_choices(setup, &self.agents)
            .into_iter()
            .map(|agent| agent.id)
            .collect()
    }

    fn mcp_values(&self, setup: &McpSetup) -> BTreeMap<String, String> {
        key_fields(setup)
            .into_iter()
            .map(|field| {
                let value = self.mcp_typed(&setup.id, &field.name).to_string();
                (field.name, value)
            })
            .collect()
    }

    pub fn mcp_primary(&self, setup: &McpSetup) -> Option<PrimaryAction> {
        let draft = self.mcp_draft(&setup.id);
        let form = McpSetupForm {
            custom_text: self
                .mcp_custom_open(setup)
                .then(|| self.mcp_custom_text(setup).to_string()),
            method: Some(if draft.use_key {
                SignInMethod::Key
            } else {
                SignInMethod::Browser
            }),
            values: self.mcp_values(setup),
            access: Some(self.mcp_access(setup)),
            agent_ids: self.mcp_agent_ids(setup),
            add_anyway: draft.add_anyway,
        };
        primary_action(setup, &form)
    }

    fn mcp_edit(&mut self, setup_id: &str) -> &mut McpCardDraft {
        let drafts = &mut self.features.cards.mcp.drafts;
        drafts.entry(setup_id.to_string()).or_default()
    }

    fn mcp_send(&mut self, setup: &McpSetup, command: McpCommand) -> Option<BackendEffect> {
        if self.mcp_busy(&setup.id).is_some() {
            return None;
        }
        let mut kept = command.clone();
        if let McpCommand::ConnectValues { values, .. } = &mut kept {
            values.clear();
        }
        let screen = self.mcp_screen(setup);
        let effect = self.request(command)?;
        let draft = self.mcp_edit(&setup.id);
        draft.sent = Some(Sent {
            command: kept,
            screen,
        });
        draft.notice = None;
        Some(effect)
    }

    pub(crate) fn apply_mcp_card(
        &mut self,
        setup_id: &str,
        action: McpCardAction,
    ) -> Option<BackendEffect> {
        let setup = self.mcp_setup(setup_id)?.clone();
        let id = setup.id.clone();
        match action {
            McpCardAction::Dismiss => {
                return self.mcp_send(&setup, McpCommand::DismissSetup { id })
            }
            McpCardAction::Select {
                candidate_id,
                option_id,
            } => {
                let command = McpCommand::SelectCandidate {
                    id,
                    candidate_id,
                    option_id,
                };
                return self.mcp_send(&setup, command);
            }
            McpCardAction::EditAddress => {
                let text = selected_candidate(&setup)
                    .filter(|candidate| candidate.transport == "stdio")
                    .map(|candidate| candidate.target.clone())
                    .unwrap_or_default();
                self.type_in_mcp_field(&mcp_address_field(&id), text);
                self.mcp_edit(&id).custom = Some(true);
            }
            McpCardAction::CancelAddress => {
                let draft = self.mcp_edit(&id);
                draft.custom = Some(false);
                draft.sent = None;
                draft.notice = None;
            }
            McpCardAction::UseAddress => {
                let text = self.mcp_custom_text(&setup).trim().to_string();
                if text.is_empty() {
                    return None;
                }
                let scheme = text.to_ascii_lowercase();
                let body = if scheme.starts_with("http://") || scheme.starts_with("https://") {
                    McpSetupCustomBody::Url { url: text }
                } else {
                    McpSetupCustomBody::CommandLine { command_line: text }
                };
                return self.mcp_send(&setup, McpCommand::SetCustom { id, body });
            }
            McpCardAction::ShowOthers => self.mcp_edit(&id).others = true,
            McpCardAction::Allow { target } => {
                return self.mcp_send(&setup, McpCommand::Approve { id, target })
            }
            McpCardAction::UseKey(use_key) => self.mcp_edit(&id).use_key = use_key,
            McpCardAction::SignIn => return self.mcp_send(&setup, McpCommand::ConnectOAuth { id }),
            McpCardAction::OpenAgain => {
                return match self.mcp_draft(&id).auth_url {
                    Some(url) => Some(BackendEffect::Native(NativeAction::OpenExternal(url))),
                    None => self.mcp_send(&setup, McpCommand::ConnectOAuth { id }),
                };
            }
            McpCardAction::Connect => {
                let values = filled_values(&key_fields(&setup), &self.mcp_values(&setup));
                if values.is_empty() || self.mcp_primary(&setup).is_none_or(|p| p.disabled) {
                    return None;
                }
                let command = McpCommand::ConnectValues {
                    id: id.clone(),
                    values: values.into_iter().collect(),
                };
                let effect = self.mcp_send(&setup, command)?;
                // why: a key is kept only until it has been sent.
                let typed = &mut self.features.cards.mcp.typed.0;
                typed.retain(|(setup_id, _), _| *setup_id != id);
                return Some(effect);
            }
            McpCardAction::Retest => return self.mcp_send(&setup, McpCommand::Test { id }),
            McpCardAction::Back(step) => {
                return self.mcp_send(&setup, McpCommand::Back { id, step })
            }
            McpCardAction::AddAnyway(add) => self.mcp_edit(&id).add_anyway = add,
            McpCardAction::ToggleRepo(path) => {
                let mut access = self.mcp_access(&setup);
                toggle(&mut access.repos, path);
                self.mcp_edit(&id).access = Some(access);
            }
            McpCardAction::ToggleAllRepos => {
                let mut access = self.mcp_access(&setup);
                access.all_repos = !access.all_repos;
                self.mcp_edit(&id).access = Some(access);
            }
            McpCardAction::ToggleAgent(agent) => {
                let mut access = self.mcp_access(&setup);
                toggle(&mut access.agents, agent);
                self.mcp_edit(&id).access = Some(access);
            }
            McpCardAction::ToggleTools => {
                let draft = self.mcp_edit(&id);
                draft.all_tools = !draft.all_tools;
            }
            McpCardAction::Finish => {
                let access = self.mcp_access(&setup);
                let agents = self.mcp_agent_ids(&setup);
                if !access_ready(&access, &agents) {
                    return None;
                }
                let mut body = access_payload(&access, &agents);
                let add_anyway = self.mcp_draft(&id).add_anyway;
                body.allow_failed =
                    (add_anyway && setup.step == McpSetupStep::Connect).then_some(true);
                return self.mcp_send(&setup, McpCommand::Finish { id, body });
            }
            McpCardAction::Change(editing) => {
                let draft = self.mcp_edit(&id);
                draft.editing = Some(editing);
                draft.access = None;
            }
            McpCardAction::CancelChange => {
                let draft = self.mcp_edit(&id);
                draft.editing = None;
                draft.access = None;
            }
            McpCardAction::SaveAccess => {
                let access = self.mcp_access(&setup);
                let agents = self.mcp_agent_ids(&setup);
                if !access_ready(&access, &agents) {
                    return None;
                }
                let body = access_payload(&access, &agents);
                return self.mcp_send(&setup, McpCommand::SetAccess { id, body });
            }
            McpCardAction::SignOut => return self.mcp_send(&setup, McpCommand::SignOut { id }),
            McpCardAction::AskRemove => self.mcp_edit(&id).removing = Some(true),
            McpCardAction::KeepServer => self.mcp_edit(&id).removing = Some(false),
            McpCardAction::Remove => return self.mcp_send(&setup, McpCommand::Remove { id }),
        }
        None
    }

    pub fn mcp_confirming_remove(&self, setup: &McpSetup) -> bool {
        self.mcp_draft(&setup.id)
            .removing
            .unwrap_or(setup.confirm_remove)
    }

    pub(crate) fn mcp_replied(&mut self, command: &McpCommand) {
        let Some(id) = setup_of(command).map(str::to_string) else {
            return;
        };
        match command {
            McpCommand::SetCustom { .. } => {
                self.mcp_edit(&id).custom = Some(false);
                let key = (id, ADDRESS.to_string());
                self.features.cards.mcp.typed.0.remove(&key);
            }
            McpCommand::SelectCandidate { .. } => self.mcp_edit(&id).others = false,
            McpCommand::SetAccess { .. } => {
                let draft = self.mcp_edit(&id);
                draft.editing = None;
                draft.access = None;
                self.enqueue(McpCommand::ListServers {});
            }
            McpCommand::Finish { .. } | McpCommand::Remove { .. } => {
                let name = self.mcp_setup(&id).map(|s| setup_name(s).to_string());
                if let Some(name) = name {
                    let verb = if matches!(command, McpCommand::Finish { .. }) {
                        "Added"
                    } else {
                        "Removed"
                    };
                    self.set_success_toast(format!("{verb} {name}"));
                }
                self.forget_mcp_setup(&id);
            }
            _ => {}
        }
    }

    pub(crate) fn mcp_signing_in(&mut self, setup_id: &str, url: &str) {
        if is_safe_auth_url(url) {
            self.mcp_edit(setup_id).auth_url = Some(url.to_string());
            let open = NativeAction::OpenExternal(url.to_string());
            self.pending_effects.push(BackendEffect::Native(open));
        } else {
            self.mcp_edit(setup_id).notice = Some(
                "Roger won’t open that sign-in page because its address isn’t secure.".to_string(),
            );
        }
    }
    pub(crate) fn mcp_failed(&mut self, command: &McpCommand, status: Option<u16>) -> bool {
        let Some(id) = setup_of(command).map(str::to_string) else {
            return false;
        };
        let Some(setup) = self.mcp_setup(&id) else {
            return false;
        };
        if matches!(command, McpCommand::Approve { .. }) && status == Some(409) {
            let noun = match selected_candidate(setup) {
                Some(candidate) if candidate.transport == "stdio" => "command",
                _ => "address",
            };
            self.mcp_edit(&id).notice = Some(format!("The {noun} changed. Check it again."));
            self.enqueue(McpCommand::ListSetups {});
        }
        true
    }
}

fn toggle(list: &mut Vec<String>, value: String) {
    if let Some(at) = list.iter().position(|other| *other == value) {
        list.remove(at);
    } else {
        list.push(value);
    }
}
