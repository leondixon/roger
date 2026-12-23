//! Roger's `mcp_setup_open`: opens a card from what the user asked in the Orchestrator.

use super::types::SetupMode;
use super::{guard, OpenRequest};
use crate::http::{AppState, AuthContext};
use crate::mcp::server::protocol::{arg_required_str, arg_str, ToolOutput};
use serde_json::{json, Value};

const MAX_REQUEST_TEXT: usize = 160;
/// The launcher puts the chosen project on the first line of what it sends.
const PROJECT_PREFIX: &str = "[Target project: ";

/// Splits the launcher's project line from what the user wrote.
fn split_project(content: &str) -> (Option<&str>, &str) {
    let Some((line, rest)) = content
        .strip_prefix(PROJECT_PREFIX)
        .map(|c| c.split_once('\n').unwrap_or((c, "")))
    else {
        return (None, content);
    };
    let project_id = line
        .trim_end()
        .strip_suffix(")]")
        .and_then(|l| l.rsplit_once("(project_id: "))
        .map(|(_, id)| id);
    (project_id, rest)
}

/// Whether the user wrote `address` itself, not just something containing it.
fn wrote(message: &str, address: &str) -> bool {
    let opens = |c: char| c.is_whitespace() || "`'\"(<[:".contains(c);
    let closes = |c: char| c.is_whitespace() || "`'\")>]".contains(c);
    message.match_indices(address).any(|(start, _)| {
        let before = message[..start].chars().next_back();
        let mut after = message[start + address.len()..].chars();
        let ends = match after.next() {
            None => true,
            Some(c) if closes(c) => true,
            // Sentence punctuation, but not the dot in a longer host name.
            Some('.' | ',' | ';' | '!' | '?') => after.next().is_none_or(char::is_whitespace),
            Some(_) => false,
        };
        before.is_none_or(opens) && ends
    })
}

fn request_text(message: &str) -> Option<String> {
    let line = message.split_whitespace().collect::<Vec<_>>().join(" ");
    (!line.is_empty() && !guard::looks_like_key(&line))
        .then(|| line.chars().take(MAX_REQUEST_TEXT).collect())
}

pub fn open(state: &AppState, auth: &AuthContext, args: &Value) -> ToolOutput {
    match open_card(state, auth, args) {
        Ok(out) => ToolOutput::ok_json(&out),
        Err(e) => ToolOutput::err(e),
    }
}

fn open_card(state: &AppState, auth: &AuthContext, args: &Value) -> Result<Value, String> {
    let name = arg_required_str(args, &["name"])?;
    let action = arg_str(args, "action").unwrap_or_else(|| "add".into());
    if !matches!(action.as_str(), "add" | "change" | "remove") {
        return Err("action must be 'add', 'change' or 'remove'".into());
    }

    let chat = match auth {
        AuthContext::AgentSession(info) => state.db.get_chat(&info.chat_id)?,
        AuthContext::UiClient => None,
    };
    let message = match &chat {
        Some(chat) => state
            .db
            .list_messages(&chat.id)?
            .into_iter()
            .rev()
            .find(|m| m.role == "user" && !m.hidden),
        None => None,
    };
    let (launcher_project, written) = message
        .as_ref()
        .map(|m| split_project(&m.content))
        .unwrap_or_default();
    let written = written.trim();

    let address = arg_str(args, "address");
    if let Some(address) = &address {
        if guard::looks_like_key(address) || guard::url_carries_key(address) {
            return Err("The address holds what looks like a key. Call this again without `address`; the user adds keys on the card.".into());
        }
        if !wrote(written, address) {
            return Err("`address` must be copied exactly from the user's last message. Call this again without it.".into());
        }
    }

    let project_id = launcher_project
        .map(str::to_string)
        .or_else(|| chat.as_ref().and_then(|c| c.project_id.clone()));
    let suggested_repo = match project_id {
        Some(id) => state
            .db
            .get_project(&id)?
            .map(|p| p.path)
            .filter(|p| !p.is_empty()),
        None => None,
    };

    let setup = state
        .mcp_setups
        .open_card(
            state,
            OpenRequest {
                query: name,
                edit: action != "add",
                confirm_remove: action == "remove",
                request_text: request_text(written),
                suggested_repo,
                address,
                ..Default::default()
            },
        )
        .map_err(|e| e.message().to_string())?;

    let status = match (&setup.server, setup.mode) {
        (Some(server), SetupMode::Edit) => format!(
            "The card for your {} MCP server is open in the card deck.",
            server.name
        ),
        _ => format!(
            "A setup card for the {} MCP server is in the card deck; finish it there.",
            setup.query
        ),
    };
    Ok(json!({ "opened": true, "status": status }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_must_be_written_by_the_user() {
        let message = "add https://mcp.linear.app.evil.com/mcp, or `npx -y pkg`. Try https://a.example.com/mcp.";
        assert!(wrote(message, "https://mcp.linear.app.evil.com/mcp"));
        assert!(wrote(message, "npx -y pkg"));
        assert!(wrote(message, "https://a.example.com/mcp"));
        assert!(!wrote(message, "https://mcp.linear.app"));
        assert!(!wrote(message, "https://mcp.linear.app/mcp"));
        assert!(!wrote(message, "mcp.linear.app.evil.com/mcp"));
    }

    #[test]
    fn launcher_project_line_is_split_off() {
        assert_eq!(
            split_project("[Target project: App (beta) (project_id: proj-1)]\n\nadd linear"),
            (Some("proj-1"), "\nadd linear")
        );
        assert_eq!(split_project("add linear"), (None, "add linear"));
    }
}
