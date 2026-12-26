use super::widgets::{column, fill, row, Field, View};
use super::{run, Section};
use roger_core::{FontWeight, IconKind, NativeAction, Secrecy, SettingsAction, UiAction};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::Element;
use roger_protocol::{
    McpCommand, McpServerConfig, McpSignInServer, McpSignInStatus, PatchMcpServerReq,
    NO_REPO_PROJECT_ID,
};
use roger_state::features::settings::field;
use roger_state::logic::integrations::mcp_setup::join_names;

pub(super) fn build(view: &View<'_>) -> Section {
    let actions = vec![view.button(
        "mcp-refresh",
        "Refresh",
        ButtonVariant::Secondary,
        Some(IconKind::Refresh),
        SettingsAction::RefreshMcp,
    )];
    let mut blocks = Vec::new();
    if view.show("mcp-sign-in") {
        blocks.push(sign_ins(view));
    }
    if view.show("mcp-list") {
        blocks.push(configured(view));
    }
    if view.show("mcp-add") {
        blocks.push(card_setup(view));
        blocks.push(form(view));
    }
    if view.show("mcp-discover") {
        blocks.push(discovered(view));
    }
    if view.show("mcp-trust") {
        blocks.push(trusted(view));
    }
    Section { actions, blocks }
}

fn block(view: &View<'_>, entry: &str) -> Element {
    let entry = super::search::entry(entry);
    column(8.0)
        .with_test_id(format!("settings-{}", entry.id))
        .child(view.title(entry.label))
        .child(view.detail(entry.description))
}

fn folder_name(path: &str) -> &str {
    path.split('/').rfind(|part| !part.is_empty()).unwrap_or(path)
}

fn sign_ins(view: &View<'_>) -> Element {
    let state = view.state;
    let check = McpCommand::CheckSignIns {
        chat_id: state.chat.as_ref().map(|chat| chat.id.clone()),
        project_id: state
            .selected_project
            .clone()
            .filter(|id| id != NO_REPO_PROJECT_ID),
    };
    let snapshot = &state.features.settings.mcp_sign_ins;
    let checked = snapshot.workspace_dir.is_some();
    let workspace = snapshot.workspace_dir.as_deref().map_or("", folder_name);
    let text = if checked {
        "Check again"
    } else {
        "Check sign-ins"
    };
    let mut block = block(view, "mcp-sign-in");
    if let Some(error) = state.load_error(check.clone()) {
        block = block.child(view.error(error));
    }
    let button = if state.is_loading(check.clone()) {
        view.disabled_button("mcp-check-sign-ins", "Checking…", ButtonVariant::Secondary)
    } else {
        view.button(
            "mcp-check-sign-ins",
            text,
            ButtonVariant::Secondary,
            Some(IconKind::Lock),
            run(check),
        )
    };
    block = block.child(row(0.0).child(button));
    if !checked {
        return block;
    }
    if snapshot.servers.is_empty() {
        return block.child(view.muted(&format!(
            "No MCP server for {workspace} has asked for a sign-in."
        )));
    }
    block
        .child(view.muted(&format!(
            "Servers in {workspace} ask one at a time: the next appears once you sign in to or skip this one."
        )))
        .children(snapshot.servers.iter().map(|server| sign_in(view, server)))
}

fn sign_in(view: &View<'_>, entry: &McpSignInServer) -> Element {
    let tokens = view.tokens;
    let server = &entry.server;
    let (status, tone) = match entry.status {
        McpSignInStatus::NeedsSignIn => ("Needs sign-in", Tone::Warning),
        McpSignInStatus::SigningIn => ("Waiting for browser", Tone::Neutral),
        McpSignInStatus::SignedIn => ("Signed in", Tone::Success),
        McpSignInStatus::Expired | McpSignInStatus::Unknown => ("Link expired", Tone::Warning),
    };
    let mut header = row(7.0)
        .child(Element::icon(IconKind::Lock, tokens.text_secondary, 14.0))
        .child(label(server, 13.0, FontWeight::SemiBold, tokens.text_strong))
        .child(view.badge(status, tone))
        .child(fill(0.0));
    let start = McpCommand::StartSignIn {
        server: server.clone(),
    };
    let error = view.state.load_error(start.clone());
    let id = format!("mcp-sign-in-{server}");
    match entry.status {
        McpSignInStatus::NeedsSignIn => {
            header = header
                .child(if view.state.is_loading(start.clone()) {
                    view.disabled_button(&id, "Sign in", ButtonVariant::Primary)
                } else {
                    view.button(&id, "Sign in", ButtonVariant::Primary, None, run(start))
                        .with_label(format!("Sign in to {server}"))
                })
                .child(
                    view.button(
                        &format!("mcp-skip-{server}"),
                        "Skip",
                        ButtonVariant::Ghost,
                        None,
                        run(McpCommand::SkipSignIn {
                            server: server.clone(),
                        }),
                    )
                    .with_label(format!("Skip signing in to {server}")),
                );
        }
        McpSignInStatus::SigningIn => {
            let url = view.state.features.settings.sign_in_url.clone();
            let open = url.map_or_else(
                || run(start),
                |url| UiAction::Native(NativeAction::OpenExternal(url)),
            );
            header = header.child(view.button(&id, "Open again", ButtonVariant::Ghost, None, open));
        }
        _ => {}
    }
    let mut card = view.card(&format!("mcp-sign-in-card-{server}")).child(header);
    if entry.status == McpSignInStatus::Expired {
        card = card.child(view.muted("Check again for a fresh sign-in link."));
    }
    card.children(error.map(|error| view.error(error)))
}

fn endpoint(server: &McpServerConfig) -> String {
    if server.transport != "stdio" {
        return server.url.clone();
    }
    let mut line = server.command.clone();
    for arg in &server.args {
        line.push(' ');
        line.push_str(arg);
    }
    line
}

fn key_names<'a>(
    plain: impl Iterator<Item = &'a String>,
    secret: &'a [String],
) -> String {
    let mut names: Vec<&String> = plain.chain(secret).collect();
    names.sort();
    names.dedup();
    let names: Vec<String> = names
        .into_iter()
        .map(|name| {
            if secret.contains(name) {
                format!("{name} (Saved securely)")
            } else {
                name.clone()
            }
        })
        .collect();
    names.join(", ")
}

fn access(view: &View<'_>, server: &McpServerConfig) -> String {
    let agents: Vec<String> = server
        .agents
        .iter()
        .map(|id| {
            let agent = view.state.agents.iter().find(|a| a.id == *id);
            agent.map_or_else(|| id.clone(), |a| a.name.clone())
        })
        .collect();
    let repos: Vec<String> = server
        .repos
        .iter()
        .map(|path| {
            let project = view.state.projects.iter().find(|p| p.path == *path);
            project.map_or_else(|| path.clone(), |p| p.name.clone())
        })
        .collect();
    let mut parts = Vec::new();
    if !agents.is_empty() {
        parts.push(format!("Only for {}", join_names(&agents)));
    }
    if !repos.is_empty() {
        parts.push(format!("Only in {}", join_names(&repos)));
    }
    parts.join(" · ")
}

fn configured(view: &View<'_>) -> Element {
    let state = view.state;
    let mut block = block(view, "mcp-list");
    if state.mcp_servers.is_empty() {
        if let Some(error) = state.load_error(McpCommand::ListServers {}) {
            return block.child(view.error(error));
        }
        if state.is_loading(McpCommand::ListServers {}) {
            return block.child(view.muted("Loading…"));
        }
        return block.child(view.empty(
            "mcp-empty",
            "No MCP servers configured yet",
            Some(
                "Add a server below or import one from your local Claude or Antigravity config. Enabled servers are passed to Roger and every thread.",
            ),
        ));
    }
    block = block.children(state.mcp_servers.iter().map(|server| server_card(view, server)));
    block
}

fn server_card(view: &View<'_>, server: &McpServerConfig) -> Element {
    let tokens = view.tokens;
    let (id, name) = (&server.id, &server.name);
    let key = format!("mcp:{id}");
    let toggle = McpCommand::UpdateServer {
        id: id.clone(),
        body: PatchMcpServerReq {
            enabled: Some(!server.enabled),
            ..Default::default()
        },
    };
    let mut badges = row(6.0).child(view.badge(id.clone(), Tone::Muted));
    badges = badges.child(if server.enabled {
        view.badge("Enabled", Tone::Success)
    } else {
        view.badge("Disabled", Tone::Neutral)
    });
    if server.transport == "sse" {
        badges = badges.child(view.badge("Claude ACP only", Tone::Warning));
    }
    let mut header = row(7.0)
        .child(Element::icon(IconKind::Database, tokens.text_secondary, 15.0))
        .child(label(name, 13.5, FontWeight::SemiBold, tokens.text_strong))
        .child(badges)
        .child(fill(0.0))
        .child(view.switch(
            &format!("mcp-enable-{id}"),
            &format!("Enable {name}"),
            server.enabled,
            run(toggle),
        ))
        .child(view.icon_button(
            &format!("mcp-edit-{id}"),
            &format!("Edit MCP server {name}"),
            IconKind::Edit,
            SettingsAction::EditMcp(id.clone()),
        ));
    if !view.confirming(&key) {
        header = header.child(view.icon_button(
            &format!("mcp-delete-{id}"),
            &format!("Delete MCP server {name}"),
            IconKind::X,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }
    let mut card = view.card(&format!("mcp-{id}")).child(header);
    if view.confirming(&key) {
        card = card.child(view.confirm_bar(
            &format!("mcp-confirm-{id}"),
            &format!(
                "Removes “{name}” from Roger MCP servers. Active ACP sessions reload on the next turn."
            ),
            "Delete server",
            SettingsAction::DeleteMcp(id.clone()),
        ));
    }
    if !server.description.is_empty() {
        card = card.child(view.detail(&server.description));
    }
    card = card.child(
        row(8.0)
            .child(view.badge(server.transport.clone(), Tone::Neutral))
            .child(fill(0.0).child(view.mono(&endpoint(server)))),
    );
    if server.transport == "stdio" {
        let env = key_names(server.env.keys(), &server.secret_env);
        if !env.is_empty() {
            card = card.child(view.muted(&format!("Env: {env}")));
        }
    } else {
        let headers = key_names(server.headers.keys(), &server.secret_headers);
        if !headers.is_empty() {
            card = card.child(view.muted(&format!("Headers: {headers}")));
        }
    }
    if server.oauth {
        card = card.child(view.muted("Signed in through Roger"));
    }
    let access = access(view, server);
    if !access.is_empty() {
        card = card.child(view.muted(&access));
    }
    card
}

fn card_setup(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let name = "Name of a service, such as Linear";
    let button = if draft.card_pending {
        view.disabled_button("mcp-card-setup", "Opening…", ButtonVariant::Secondary)
    } else {
        view.button(
            "mcp-card-setup",
            "Set up with a card",
            ButtonVariant::Secondary,
            None,
            SettingsAction::SetUpWithCard,
        )
    };
    column(6.0)
        .with_test_id("settings-mcp-card")
        .child(view.detail(name))
        .child(
            row(8.0)
                .child(view.field(
                    Field::new(field::MCP_CARD, name, "Linear")
                        .submit(SettingsAction::SetUpWithCard),
                ))
                .child(button),
        )
        .children(draft.card_error.as_deref().map(|error| view.error(error)))
}

fn form(view: &View<'_>) -> Element {
    let draft = &view.state.features.settings.draft;
    let form = &draft.mcp;
    let entry = super::search::entry("mcp-add");
    let editing = form.editing.as_deref();
    let json = form.json && editing.is_none();
    let title = editing.map_or_else(
        || entry.label.to_string(),
        |id| format!("Edit MCP server ({id})"),
    );
    let modes = editing.is_none().then(|| {
        view.segmented(
            "mcp-mode",
            "MCP input mode",
            vec![
                ("Form", false, SettingsAction::SetMcpJson(false).into()),
                ("Paste JSON", true, SettingsAction::SetMcpJson(true).into()),
            ],
            &form.json,
        )
    });
    let mut card = view
        .card("settings-mcp-form")
        .child(view.card_header(IconKind::Plus, &title, modes.into_iter().collect()))
        .child(view.detail(entry.description));
    if let Some(error) = &form.error {
        card = card.child(view.error(error));
    }
    let submit = SettingsAction::SubmitMcp;
    let input = |id, name, placeholder| {
        view.form_row(
            name,
            view.field(Field::new(id, name, placeholder).submit(SettingsAction::SubmitMcp)),
        )
    };
    let lines = |id, name, placeholder| {
        view.form_row(
            name,
            view.field(
                Field::new(id, name, placeholder)
                    .rows(3)
                    .secrecy(Secrecy::Private),
            ),
        )
    };
    if json {
        card = card
            .child(view.detail("mcpServers JSON"))
            .child(
                row(0.0).child(
                    view.field(
                        Field::new(
                            field::MCP_JSON,
                            "mcpServers JSON",
                            "{\n  \"mcpServers\": {\n    \"playwright\": { \"command\": \"npx\", \"args\": [\"@playwright/mcp@latest\"] },\n    \"remote\": { \"type\": \"http\", \"url\": \"https://example.com/mcp\" }\n  }\n}",
                        )
                        .rows(7)
                        .secrecy(Secrecy::Private),
                    ),
                ),
            )
            .child(view.muted(
                "Supports ${ENV_VAR} placeholders expanded from your shell environment at session start.",
            ));
    } else {
        let transport = match form.transport.as_str() {
            "" => "stdio",
            transport => transport,
        };
        card = card.child(match editing {
            Some(id) => view.form_row("Server ID", view.mono(id)),
            None => input(field::MCP_ID, "Server ID", "e.g. playwright"),
        });
        card = card.child(input(
            field::MCP_NAME,
            "Display name",
            "e.g. Playwright MCP",
        ));
        let transports = ["stdio", "http", "sse"]
            .into_iter()
            .map(|value| {
                let name = match value {
                    "http" => "HTTP",
                    "sse" => "SSE",
                    _ => value,
                };
                let action = SettingsAction::SetMcpTransport(value.to_string());
                (name, value, action.into())
            })
            .collect();
        let mut cell = column(4.0).child(view.segmented(
            "mcp-transport",
            "Transport",
            transports,
            &transport,
        ));
        if transport == "sse" {
            cell = cell.child(view.muted("Supported by Claude ACP (skipped on Antigravity ACP)"));
        }
        card = card.child(view.form_row("Transport", cell));
        card = if transport == "stdio" {
            card.child(input(
                field::MCP_COMMAND,
                "Command",
                "e.g. npx or /usr/local/bin/mcp-server",
            ))
            .child(input(
                field::MCP_ARGS,
                "Arguments",
                "Space-separated args (e.g. -y @playwright/mcp@latest)",
            ))
            .child(lines(
                field::MCP_ENV,
                "Environment",
                "One KEY=value per line\nGITHUB_TOKEN=${GITHUB_TOKEN}",
            ))
        } else {
            card.child(input(
                field::MCP_URL,
                "Endpoint URL",
                "https://example.com/mcp",
            ))
            .child(lines(
                field::MCP_HEADERS,
                "HTTP headers",
                "One Header: value per line\nAuthorization: Bearer ${API_TOKEN}",
            ))
        };
        card = card.child(input(
            field::MCP_DESCRIPTION,
            "Description",
            "Optional note",
        ));
    }
    let saving = view.state.is_loading(McpCommand::CreateServer {
        body: Default::default(),
    });
    let action = if json {
        "Import JSON"
    } else if editing.is_some() {
        "Save changes"
    } else {
        "Add MCP Server"
    };
    let cancel = editing.map(|_| {
        view.button(
            "mcp-cancel",
            "Cancel",
            ButtonVariant::Secondary,
            None,
            SettingsAction::ResetMcpForm,
        )
    });
    card.child(
        row(8.0)
            .child(fill(0.0))
            .children(cancel)
            .child(view.submit_button("mcp-submit", action, "Saving…", saving, submit)),
    )
}

fn discovered(view: &View<'_>) -> Element {
    let state = view.state;
    let mut block = block(view, "mcp-discover");
    let found = &state.features.settings.discovered_mcp_servers;
    if let Some(error) = state.load_error(McpCommand::Discover {}) {
        block = block.child(view.error(error));
    }
    if found.is_empty() {
        return block.child(view.muted(if state.is_loading(McpCommand::Discover {}) {
            "Scanning local harness configs…"
        } else {
            "No MCP servers found in Claude Code, Claude Desktop, Claude plugins, Antigravity, or Antigravity plugins."
        }));
    }
    block.children(found.iter().map(|item| {
        let config = &item.config;
        let key = format!("{}-{}", item.source, config.id);
        let mut header = row(7.0)
            .child(label(
                &config.name,
                13.0,
                FontWeight::SemiBold,
                view.tokens.text_strong,
            ))
            .child(view.badge(config.transport.clone(), Tone::Neutral))
            .child(view.badge(item.source_label.clone(), Tone::Neutral))
            .child(fill(0.0));
        header = header.child(if item.already_configured {
            view.badge("In Roger", Tone::Success)
        } else {
            view.button(
                &format!("mcp-import-{key}"),
                "Import",
                ButtonVariant::Secondary,
                None,
                SettingsAction::ImportDiscovered(config.id.clone()),
            )
            .with_label(format!("Import {}", config.name))
        });
        view.card(&format!("mcp-found-{key}"))
            .child(header)
            .child(view.mono(&endpoint(config)))
    }))
}

fn trusted(view: &View<'_>) -> Element {
    let state = view.state;
    let mut block = block(view, "mcp-trust");
    if let Some(error) = state.load_error(McpCommand::ListTrust {}) {
        block = block.child(view.error(error));
    }
    let workspaces = &state.features.settings.trusted_folders;
    if workspaces.is_empty() {
        return block.child(view.muted(
            "No decisions yet. You'll be asked when you open a workspace that declares MCP servers.",
        ));
    }
    block.children(workspaces.iter().map(|workspace| {
        let root = &workspace.root;
        let name = folder_name(root);
        let status = if workspace.trusted == Some(true) {
            view.badge("Trusted", Tone::Success)
        } else {
            view.badge("Not trusted", Tone::Warning)
        };
        let forget = McpCommand::SetWorkspaceTrust {
            root: root.clone(),
            trusted: None,
        };
        view.card(&format!("mcp-trust-{root}"))
            .child(
                row(7.0)
                    .child(label(
                        name,
                        13.0,
                        FontWeight::SemiBold,
                        view.tokens.text_strong,
                    ))
                    .child(status)
                    .child(fill(0.0))
                    .child(
                        view.button(
                            &format!("mcp-forget-{root}"),
                            "Forget",
                            ButtonVariant::Ghost,
                            None,
                            run(forget),
                        )
                        .with_label(format!("Forget {name}")),
                    ),
            )
            .child(view.mono(root))
    }))
}
