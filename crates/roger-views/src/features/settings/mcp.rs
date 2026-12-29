use super::widgets::{column, fill, row, wrapping_row, BtnSize, Field, View};
use super::{run, Section};
use roger_core::{FontWeight, IconKind, Secrecy, SettingsAction};
use roger_kit::{label, ButtonVariant, Tone};
use roger_layout::{Align, Element, LayoutStyle};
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
    column(10.0)
        .with_test_id(format!("settings-{}", entry.id))
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
        .child(
            column(2.0)
                .child(view.title(entry.label))
                .child(view.detail(entry.description)),
        )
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
            Some(IconKind::KeyRound),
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
        .child(
            column(8.0)
                .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
                .children(snapshot.servers.iter().map(|server| sign_in(view, server))),
        )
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
    let start = McpCommand::StartSignIn {
        server: server.clone(),
    };
    let error = view.state.load_error(start.clone());
    let id = format!("mcp-sign-in-{server}");
    let mut actions = Vec::new();
    match entry.status {
        McpSignInStatus::NeedsSignIn => {
            actions.push(if view.state.is_loading(start.clone()) {
                view.disabled_button(&id, "Sign in", ButtonVariant::Primary)
            } else {
                view.button(
                    &id,
                    "Sign in",
                    ButtonVariant::Primary,
                    Some(IconKind::ExternalLink),
                    run(start),
                )
                .with_label(format!("Sign in to {server}"))
            });
            actions.push(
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
            actions.push(view.button(
                &id,
                "Open again",
                ButtonVariant::Ghost,
                Some(IconKind::ExternalLink),
                run(start),
            ));
        }
        _ => {}
    }
    let header = view.card_header_titled(
        IconKind::KeyRound,
        label(server, 13.5, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
        vec![view.status_badge(tone, status)],
        actions,
    );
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
        return block.child(view.empty_with_icon(
            "mcp-empty",
            Some(IconKind::Server),
            "No MCP servers configured yet",
            Some(
                "Add a server below or import one from your local Claude or Antigravity config. Enabled servers are passed to Roger and every thread.",
            ),
        ));
    }
    block = block.child(
        column(8.0)
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .children(state.mcp_servers.iter().map(|server| server_card(view, server))),
    );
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
    let mut badges = vec![
        view.pill_badge(id.clone(), Tone::Neutral, true),
        if server.enabled {
            view.status_badge(Tone::Success, "Enabled")
        } else {
            view.status_badge(Tone::Neutral, "Disabled")
        },
    ];
    if server.transport == "sse" {
        badges.push(view.status_badge(Tone::Warning, "Claude ACP only"));
    }
    let mut actions = vec![
        view.switch(
            &format!("mcp-enable-{id}"),
            &format!("Enable {name}"),
            server.enabled,
            run(toggle),
        ),
        view.icon_button(
            &format!("mcp-edit-{id}"),
            &format!("Edit MCP server {name}"),
            IconKind::Edit,
            SettingsAction::EditMcp(id.clone()),
        ),
    ];
    if !view.confirming(&key) {
        actions.push(view.danger_icon_button(
            &format!("mcp-delete-{id}"),
            &format!("Delete MCP server {name}"),
            IconKind::Trash2,
            SettingsAction::Confirm(Some(key.clone())),
        ));
    }
    let header = view.card_header_titled(
        IconKind::Server,
        label(name, 13.5, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
        badges,
        actions,
    );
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
        card = card.child(view.card_detail(&server.description));
    }
    card = card.child(
        row(8.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .shrink(0.0),
            )
            .child(view.pill_badge(server.transport.clone(), Tone::Neutral, true))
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
        view.disabled_button_sized(
            "mcp-card-setup",
            "Opening…",
            ButtonVariant::Secondary,
            BtnSize::Md,
            false,
        )
    } else {
        view.button_md(
            "mcp-card-setup",
            "Set up with a card",
            ButtonVariant::Secondary,
            None,
            SettingsAction::SetUpWithCard,
        )
    };
    column(10.0)
        .with_test_id("settings-mcp-card")
        .with_style(LayoutStyle::column().w_full().gap(10.0).shrink(0.0))
        .child(view.text_lh(
            name,
            12.0,
            FontWeight::Medium,
            1.45,
            view.tokens.text_secondary,
        ))
        .child(
            row(8.0)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .gap(8.0)
                        .align(Align::Center)
                        .min_w(0.0)
                        .shrink(0.0),
                )
                .child(view.field(
                    Field::new(field::MCP_CARD, name, "Linear")
                        .submit(SettingsAction::SetUpWithCard),
                ))
                .child(button),
        )
        .children(draft.card_error.as_ref().map(|error| view.form_error("mcp-card", error)))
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
        view.segmented_xs(
            "mcp-mode",
            "MCP input mode",
            vec![
                ("Form", false, SettingsAction::SetMcpJson(false).into()),
                ("Paste JSON", true, SettingsAction::SetMcpJson(true).into()),
            ],
            &form.json,
        )
    });
    let mut card = view.card("settings-mcp-form").child(view.card_header_desc(
        IconKind::Plus,
        &title,
        entry.description,
        modes.into_iter().collect(),
    ));
    if let Some(error) = &form.error {
        card = card.child(view.form_error("mcp", error));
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
                    .mono()
                    .secrecy(Secrecy::Private),
            ),
        )
    };
    if json {
        card = card
            .child(
                column(6.0)
                    .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0))
                    .child(label(
                        "mcpServers JSON",
                        12.0,
                        FontWeight::Medium,
                        view.tokens.text_secondary,
                    ))
                    .child(row(0.0).child(view.field(
                        Field::new(
                            field::MCP_JSON,
                            "mcpServers JSON",
                            "{\n  \"mcpServers\": {\n    \"playwright\": { \"command\": \"npx\", \"args\": [\"@playwright/mcp@latest\"] },\n    \"remote\": { \"type\": \"http\", \"url\": \"https://example.com/mcp\" }\n  }\n}",
                        )
                        .rows(7)
                        .mono()
                        .secrecy(Secrecy::Private),
                    )))
                    .child(view.muted(
                        "Supports ${ENV_VAR} placeholders expanded from your shell environment at session start.",
                    )),
            );
    } else {
        let transport = match form.transport.as_str() {
            "" => "stdio",
            transport => transport,
        };
        let mut grid =
            column(8.0).with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));
        grid = grid.child(match editing {
            Some(id) => view.form_row("Server ID", view.mono(id)),
            None => input(field::MCP_ID, "Server ID", "e.g. playwright"),
        });
        grid = grid.child(input(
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
        let mut cell = wrapping_row(8.0).child(view.segmented_xs(
            "mcp-transport",
            "Transport",
            transports,
            &transport,
        ));
        if transport == "sse" {
            cell = cell.child(
                fill(0.0)
                    .with_style(
                        LayoutStyle::column()
                            .grow(1.0)
                            .shrink(1.0)
                            .min_w(0.0)
                            .max_w_full(),
                    )
                    .child(view.muted("Supported by Claude ACP (skipped on Antigravity ACP)")),
            );
        }
        grid = grid.child(view.form_row("Transport", cell));
        grid = if transport == "stdio" {
            grid.child(input(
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
            grid.child(input(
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
        grid = grid.child(input(
            field::MCP_DESCRIPTION,
            "Description",
            "Optional note",
        ));
        card = card.child(grid);
    }
    let saving = view.state.is_loading(McpCommand::CreateServer {
        body: Default::default(),
    }) || view.state.is_loading(McpCommand::Import {
        payload: Default::default(),
    });
    let action = if json {
        "Import JSON"
    } else if editing.is_some() {
        "Save changes"
    } else {
        "Add MCP Server"
    };
    let cancel = editing.map(|_| {
        view.btn_sized(
            "mcp-cancel",
            "Cancel",
            ButtonVariant::Secondary,
            BtnSize::Md,
            None,
            SettingsAction::ResetMcpForm,
            true,
        )
    });
    card.child(
        row(8.0)
            .child(fill(0.0))
            .children(cancel)
            .child(view.submit_button_icon(
                "mcp-submit",
                action,
                "Saving…",
                Some(if json { IconKind::Upload } else { IconKind::Plus }),
                saving,
                submit,
            )),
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
    block.child(
        column(8.0)
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .children(found.iter().map(|item| {
                let config = &item.config;
                let key = format!("{}-{}", item.source, config.id);
                let importing = state.is_loading(McpCommand::Import {
                    payload: Default::default(),
                }) || state.is_loading(McpCommand::CreateServer {
                    body: Default::default(),
                });
                let action = if item.already_configured {
                    view.status_badge(Tone::Success, "In Roger")
                } else {
                    let mut btn = view
                        .card_button(
                            &format!("mcp-import-{key}"),
                            "Import",
                            ButtonVariant::Secondary,
                            Some(IconKind::Download),
                            SettingsAction::ImportDiscovered(config.id.clone()),
                        )
                        .with_label(format!("Import {}", config.name));
                    if importing {
                        btn = btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
                    }
                    btn
                };
                let header = view.card_header_titled(
                    IconKind::Download,
                    label(
                        &config.name,
                        13.5,
                        FontWeight::SemiBold,
                        view.tokens.text_strong,
                    )
                    .ellipsis(),
                    vec![
                        view.pill_badge(config.transport.clone(), Tone::Neutral, true),
                        view.pill_badge(item.source_label.clone(), Tone::Neutral, false),
                    ],
                    vec![action],
                );
                view.card(&format!("mcp-found-{key}"))
                    .child(header)
                    .child(view.mono(&endpoint(config)))
            })),
    )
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
            "No decisions yet. You'll be asked when you open a folder that declares MCP servers.",
        ));
    }
    block.child(
        column(8.0)
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
            .children(workspaces.iter().map(|workspace| {
                let root = &workspace.root;
                let name = folder_name(root);
                let status = if workspace.trusted == Some(true) {
                    view.status_badge(Tone::Success, "Trusted")
                } else {
                    view.status_badge(Tone::Warning, "Not trusted")
                };
                let forget = McpCommand::SetWorkspaceTrust {
                    root: root.clone(),
                    trusted: None,
                };
                let forgetting = state.is_loading(forget.clone());
                let mut forget_btn = view
                    .button(
                        &format!("mcp-forget-{root}"),
                        "Forget",
                        ButtonVariant::Ghost,
                        None,
                        run(forget),
                    )
                    .with_label(format!("Forget {name}"));
                if forgetting {
                    forget_btn = forget_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
                }
                let header = view.card_header_titled(
                    IconKind::Server,
                    label(name, 13.5, FontWeight::SemiBold, view.tokens.text_strong).ellipsis(),
                    vec![status],
                    vec![forget_btn],
                );
                view.card(&format!("mcp-trust-{root}"))
                    .child(header)
                    .child(view.mono(root))
            })),
    )
}
