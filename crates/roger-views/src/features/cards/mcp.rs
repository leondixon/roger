use super::shell::{body, footer, head_with_controls, heading, prose, row, CardButton};
use crate::features::widgets::banner;
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, CursorKind, FontWeight, IconKind, McpCardAction, McpEditing, Role,
    Secrecy, UiAction,
};
use roger_kit::{divider, label, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{
    McpAuthNeed, McpCommand, McpGrantStatus, McpSavedServer, McpSetup, McpSetupCandidate,
    McpSetupMode, McpSetupStep, McpSetupTest,
};
use roger_state::features::cards::mcp::{mcp_address_field, mcp_value_field};
use roger_state::logic::integrations::mcp_setup::{
    access_ready, agent_choices, builtin_note, connect_error_text, connect_view, credential_need,
    host_of, join_names, key_fields, pinned_version, publisher_line, repo_choices,
    selected_candidate, setup_name, split_command, split_target, step_trail, ConnectView,
    CredentialNeed, PrimaryActionId, TrailState,
};
use roger_state::DeckCard;

struct Card<'a, 'b> {
    ctx: &'a RenderCtx<'b>,
    setup: &'a McpSetup,
    name: &'a str,
    busy: Option<McpCommand>,
}

pub fn build_mcp_setup_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let setup = deck
        .id
        .strip_prefix("mcp_setup:")
        .and_then(|id| ctx.state.mcp_setup(id));
    let Some(setup) = setup else {
        return base;
    };
    let card = Card {
        ctx,
        setup,
        name: setup_name(setup),
        busy: ctx.state.mcp_busy(&setup.id),
    };
    let view = ctx.state.mcp_view(setup);

    let details = vec![
        label(card.name, 11.0, FontWeight::Medium, tokens.text_primary).ellipsis(),
    ];
    let mut content = body(ctx, &format!("mcp-body-{}", setup.id));
    if let Some(asked) = setup.request_text.as_deref().filter(|t| !t.is_empty()) {
        content = content.child(card.note(format!("You asked: “{asked}”")));
    }
    let (parts, left, right) = match (view, &setup.server) {
        (McpSetupStep::Address, _) => card.address(),
        (McpSetupStep::Connect, _) => card.connect(),
        (McpSetupStep::Access, _) => card.access(),
        (McpSetupStep::Manage, Some(server)) => card.manage(server),
        _ => card.lookup(),
    };
    content = content.children(parts);
    if let Some(error) = ctx.state.mcp_error(setup) {
        content = content.child(banner(
            ctx,
            "mcp-error",
            Tone::Danger,
            "",
            &error,
            Vec::new(),
        ));
    }

    base.child(head_with_controls(
        ctx,
        "MCP setup",
        tokens.accent_text,
        details,
        Some(card.trail(view)),
        (index, total),
    ))
    .child(divider(tokens))
    .child(content)
    .child(divider(tokens))
    .child(footer(left, right))
}

struct McpOption<'a> {
    id: &'a str,
    title: &'a str,
    hint: &'a str,
    checked: bool,
    enabled: bool,
    radio: bool,
    action: McpCardAction,
}

type Step = (Vec<Element>, Vec<Element>, Vec<Element>);

impl Card<'_, '_> {
    fn action(&self, action: McpCardAction) -> UiAction {
        CardsAction::Mcp {
            setup_id: self.setup.id.clone(),
            action,
        }
        .into()
    }

    fn button(&self, id: &str, text: impl Into<String>, action: McpCardAction) -> Element {
        CardButton::new(id, text, self.action(action))
            .enabled(self.busy.is_none())
            .build(self.ctx)
    }

    fn primary(&self, id: &str, text: &str, action: McpCardAction, ready: bool) -> Element {
        CardButton::new(id, text, self.action(action))
            .variant(ButtonVariant::Primary)
            .enabled(ready && self.busy.is_none())
            .build(self.ctx)
    }

    fn ghost(&self, id: &str, text: impl Into<String>, action: McpCardAction) -> Element {
        CardButton::new(id, text, self.action(action))
            .variant(ButtonVariant::Ghost)
            .enabled(self.busy.is_none())
            .build(self.ctx)
    }

    fn not_now(&self) -> Element {
        self.ghost("mcp-not-now", "Not now", McpCardAction::Dismiss)
    }

    fn note(&self, text: impl Into<String>) -> Element {
        prose(text, 12.0, FontWeight::Regular, self.ctx.tokens.text_muted)
    }

    fn text(&self, text: impl Into<String>) -> Element {
        prose(
            text,
            12.5,
            FontWeight::Regular,
            self.ctx.tokens.text_primary,
        )
    }

    fn warn(&self, strong: &str, rest: &str) -> Element {
        prose(
            format!("{strong} {rest}"),
            12.0,
            FontWeight::Medium,
            self.ctx.tokens.warning,
        )
    }

    fn title(&self, text: impl Into<String>) -> Element {
        heading(self.ctx, &text.into())
    }

    fn subtitle(&self, text: &str) -> Element {
        label(text, 11.0, FontWeight::SemiBold, self.ctx.tokens.text_muted)
    }

    fn trail(&self, view: McpSetupStep) -> Element {
        let tokens = self.ctx.tokens;
        let mut trail = Element::row(Role::List).with_label("Steps").with_style(
            LayoutStyle::row()
                .align(Align::Center)
                .gap(10.0)
                .shrink(0.0),
        );
        for step in step_trail(self.setup, view) {
            let (ink, spoken) = match step.state {
                TrailState::Done => (tokens.success, format!("Done: {}", step.label)),
                TrailState::Current => (tokens.text_strong, step.label.to_string()),
                TrailState::Todo => (tokens.text_muted, step.label.to_string()),
            };
            let mut item = Element::row(Role::ListItem)
                .with_label(spoken)
                .with_selected(step.state == TrailState::Current)
                .with_style(LayoutStyle::row().align(Align::Center).gap(3.0));
            if step.state == TrailState::Done {
                item = item.child(Element::icon(IconKind::Check, ink, 11.0));
            }
            trail = trail.child(item.child(label(step.label, 11.0, FontWeight::Medium, ink)));
        }
        trail
    }
    fn option(
        &self,
        id: &str,
        title: &str,
        hint: &str,
        checked: bool,
        enabled: bool,
        action: McpCardAction,
    ) -> Element {
        self.render_option(McpOption {
            id,
            title,
            hint,
            checked,
            enabled,
            radio: true,
            action,
        })
    }

    fn checkbox_option(
        &self,
        id: &str,
        title: &str,
        hint: &str,
        checked: bool,
        enabled: bool,
        action: McpCardAction,
    ) -> Element {
        self.render_option(McpOption {
            id,
            title,
            hint,
            checked,
            enabled,
            radio: false,
            action,
        })
    }

    fn render_option(&self, opt: McpOption<'_>) -> Element {
        let McpOption {
            id,
            title,
            hint,
            checked,
            enabled,
            radio,
            action,
        } = opt;
        let tokens = self.ctx.tokens;
        let live = enabled && self.busy.is_none();
        let active = live && (self.ctx.is_hovered(id) || self.ctx.is_focused(id));
        let mut words = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .gap(2.0),
            )
            .child(
                label(title, 12.5, FontWeight::Medium, tokens.text_primary).ellipsis(),
            );
        if !hint.is_empty() {
            words = words.child(self.note(hint));
        }
        let mark = if radio {
            let dot = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(14.0)
                        .h(14.0)
                        .align(Align::Center)
                        .justify(roger_layout::Justify::Center)
                        .shrink(0.0),
                )
                .with_radius(7.0);
            if checked {
                dot.with_background(tokens.accent_color).child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
                        .with_background(tokens.text_on_accent)
                        .with_radius(2.5),
                )
            } else {
                dot.with_border(Border::new(1.5, tokens.text_muted))
            }
        } else {
            let box_el = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(14.0)
                        .h(14.0)
                        .align(Align::Center)
                        .justify(roger_layout::Justify::Center)
                        .shrink(0.0),
                )
                .with_radius(4.0);
            if checked {
                box_el
                    .with_background(tokens.accent_color)
                    .child(Element::icon(IconKind::Check, tokens.text_on_accent, 10.0))
            } else {
                box_el.with_border(Border::new(1.5, tokens.text_muted))
            }
        };
        let bg = if checked {
            tokens.accent_soft
        } else if active {
            tokens.bg_surface_hover
        } else {
            tokens.bg_surface
        };
        let option = Element::row(Role::Switch)
            .with_test_id(id)
            .with_label(title)
            .with_value(hint)
            .with_checked(Some(checked))
            .with_disabled(!enabled)
            .with_focusable(enabled)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(10.0)
                    .align(Align::Start)
                    .px(12.0)
                    .py(10.0)
                    .min_w(0.0)
                    .shrink(0.0)
                    .clip(),
            )
            .with_radius(tokens.radius_md)
            .with_border(Border::new(
                1.0,
                if checked {
                    tokens.accent_border
                } else {
                    tokens.border_medium
                },
            ))
            .with_background(bg)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .padding(roger_core::Edges::new(2.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(mark),
            )
            .child(words);
        if live {
            option.with_action(self.action(action))
        } else {
            option
        }
    }

    fn field(
        &self,
        id: &str,
        name: &str,
        value: &str,
        placeholder: &str,
        secrecy: Secrecy,
        submit: McpCardAction,
    ) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let field = text_field(
            ctx.ui,
            id,
            FieldProps {
                value: Some(value),
                placeholder,
                size: tokens.size_sm,
                on_submit: Some(self.action(submit)),
                secrecy,
                ..Default::default()
            },
            tokens,
        )
        .with_label(name);
        let border = if ctx.is_focused(id) {
            tokens.accent_border
        } else {
            tokens.border_medium
        };
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(field)
    }

    fn working_row(&self, text: impl Into<String>) -> Element {
        let tokens = self.ctx.tokens;
        Element::row(Role::Status)
            .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
            .child(Element::icon(IconKind::Loader2, tokens.text_secondary, 13.0))
            .child(self.text(text))
    }

    fn lookup(&self) -> Step {
        let parts = vec![self.working_row(format!("Looking for {}…", self.name))];
        (parts, vec![self.not_now()], Vec::new())
    }

    fn address(&self) -> Step {
        let (ctx, setup, name) = (self.ctx, self.setup, self.name);
        let candidate = selected_candidate(setup);
        let is_command = candidate.is_some_and(|c| c.transport == "stdio");
        let noun = if is_command { "command" } else { "address" };
        let custom = ctx.state.mcp_custom_open(setup);
        let primary = ctx.state.mcp_primary(setup);
        let changing = setup.mode == McpSetupMode::Edit
            && candidate.is_some_and(|c| c.source == roger_protocol::McpCandidateSource::Saved);

        let title = if setup.candidates.is_empty() {
            format!("I couldn't find a {name} server")
        } else if custom && changing {
            format!("Change the {noun}")
        } else if custom {
            format!("Use another {noun}")
        } else if candidate.is_none() {
            format!("Which {name} server do you want?")
        } else if is_command {
            "Allow this command to run on your Mac?".to_string()
        } else {
            format!("Is this the {name} server you want?")
        };
        let lead = if custom {
            "Enter its https address, or the command that starts it.".to_string()
        } else if candidate.is_none() {
            "Choose one to see exactly where it goes.".to_string()
        } else if is_command {
            format!("{name} runs as a program here, with the same access to your files as you.")
        } else {
            "Roger will connect to this address once you allow it.".to_string()
        };
        let mut parts = vec![self.title(title), self.note(lead)];
        if let Some(error) = setup.lookup_error.as_deref() {
            parts.push(banner(
                ctx,
                "mcp-lookup-error",
                Tone::Warning,
                "",
                error,
                Vec::new(),
            ));
        }

        if custom {
            parts.push(self.subtitle("Address or command"));
            parts.push(self.field(
                &mcp_address_field(&setup.id),
                "Address or command",
                ctx.state.mcp_custom_text(setup),
                "https://example.com/mcp",
                Secrecy::Open,
                McpCardAction::UseAddress,
            ));
        } else if let Some(candidate) = candidate {
            parts.extend(self.candidate(candidate, is_command, noun));
        }

        let others: Vec<&McpSetupCandidate> = setup
            .candidates
            .iter()
            .filter(|c| Some(&c.id) != setup.selected.as_ref())
            .collect();
        if !custom && !others.is_empty() {
            if ctx.state.mcp_draft(&setup.id).others || candidate.is_none() {
                parts.push(self.subtitle("Other matches"));
                for other in &others {
                    parts.push(self.other(other));
                }
            } else {
                let flagged: Vec<String> = others
                    .iter()
                    .filter(|c| c.different_publisher)
                    .map(|c| other_title(c))
                    .collect();
                let count = if others.len() == 1 {
                    "1 other match".to_string()
                } else {
                    format!("{} other matches", others.len())
                };
                let text = if flagged.is_empty() {
                    format!("{count}.")
                } else {
                    let official = candidate
                        .filter(|c| !c.different_publisher)
                        .and_then(|c| c.publisher.as_ref())
                        .filter(|p| p.kind == roger_protocol::McpPublisherKind::Domain)
                        .map(|p| format!("on {}", p.name))
                        .unwrap_or_else(|| format!("published by {name}"));
                    let (matches, verb, negated) = if flagged.len() == 1 {
                        ("match", "mentions", "isn’t")
                    } else {
                        ("matches", "mention", "aren’t")
                    };
                    format!(
                        "{} other {matches}, from a different company: {} {verb} {name}, but {negated} {official}.",
                        flagged.len(),
                        flagged.join(", ")
                    )
                };
                let show = if others.len() == 1 {
                    "Show it"
                } else {
                    "Show them"
                };
                parts.push(self.note(text));
                parts.push(row().child(self.ghost(
                    "mcp-show-others",
                    show,
                    McpCardAction::ShowOthers,
                )));
            }
        }

        let mut right = Vec::new();
        if custom {
            if !setup.candidates.is_empty() {
                right.push(self.button(
                    "mcp-cancel-address",
                    "Cancel",
                    McpCardAction::CancelAddress,
                ));
            }
        } else {
            let text = if is_command {
                "Edit command"
            } else {
                "Use another address"
            };
            right.push(self.button("mcp-edit-address", text, McpCardAction::EditAddress));
        }
        if let Some(primary) = primary {
            let action = match primary.id {
                PrimaryActionId::Custom => Some(McpCardAction::UseAddress),
                _ => candidate.map(|c| McpCardAction::Allow {
                    target: c.target.clone(),
                }),
            };
            if let Some(action) = action {
                right.push(self.primary("mcp-primary", &primary.label, action, !primary.disabled));
            }
        }
        (parts, vec![self.not_now()], right)
    }

    fn candidate(
        &self,
        candidate: &McpSetupCandidate,
        is_command: bool,
        noun: &str,
    ) -> Vec<Element> {
        let (ctx, setup, name) = (self.ctx, self.setup, self.name);
        let tokens = ctx.tokens;
        let shown = if is_command {
            split_command(&candidate.target)
                .iter()
                .map(|piece| piece.text)
                .collect::<String>()
        } else {
            let parts = split_target(&candidate.target);
            format!("{}{}{}", parts.before, parts.host, parts.after)
        };
        let mut parts = vec![Element::column(Role::Region)
            .with_test_id("mcp-target")
            .with_label(shown.clone())
            .with_style(LayoutStyle::column().w_full().px(10.0).py(8.0).shrink(0.0))
            .with_background(tokens.bg_elevated)
            .with_radius(tokens.radius_sm)
            .child(prose(shown, 12.0, FontWeight::Medium, tokens.text_strong))];

        let mut line = String::new();
        if let Some(publisher) = publisher_line(candidate) {
            line = publisher.lead;
            if let Some(by) = publisher.name {
                line = format!("{line} {by}.");
            }
        }
        if let Some(version) = pinned_version(&candidate.args).filter(|_| is_command) {
            line = format!("{line} Fixed to version {version}, so it can’t update itself.");
        }
        parts.push(self.note(line));

        let current = candidate
            .options
            .iter()
            .find(|option| option.url == candidate.url)
            .map(|option| option.id.as_str());
        if !candidate.options.is_empty() {
            parts.push(self.subtitle("What agents can do"));
            for option in &candidate.options {
                let (title, hint) = if option.id == "read_only" {
                    (
                        "Read only",
                        format!("Uses the read-only address {name} publishes"),
                    )
                } else {
                    let path = split_target(&option.url).after;
                    let path = if path.is_empty() { "/" } else { path };
                    (
                        "Read and write",
                        format!("Changes the address to {path}. Agents can also create and change things in {name}"),
                    )
                };
                parts.push(self.option(
                    &format!("mcp-option-{}", option.id),
                    title,
                    &hint,
                    current == Some(option.id.as_str()),
                    true,
                    McpCardAction::Select {
                        candidate_id: candidate.id.clone(),
                        option_id: Some(option.id.clone()),
                    },
                ));
            }
        }
        if !candidate.inputs.is_empty() {
            parts.push(self.subtitle("It asks for"));
            for input in &candidate.inputs {
                let kind = if input.secret { "Secret" } else { "Setting" };
                let line = format!("{kind}: {} {}", input.name, input.description);
                parts.push(self.text(line.trim_end()));
            }
            parts.push(self.note("You fill these in on the next step."));
        }
        if candidate.different_publisher {
            parts.push(self.warn(
                "From a different company.",
                &format!("It mentions {name}, but isn’t published by {name}. Check the {noun} before you allow it."),
            ));
        }
        if is_command {
            parts.push(self.warn(
                "Only continue if you trust the publisher.",
                "Roger hasn’t checked what this program does.",
            ));
        }
        if candidate.options.is_empty() || current == Some("full") {
            parts.push(self.note(
                "Agents can make changes with this server without asking you when they run in bypass mode.",
            ));
        }
        if let Some(note) = builtin_note(setup.builtin.as_deref(), name) {
            parts.push(self.note(note));
        }
        parts
    }

    fn other(&self, other: &McpSetupCandidate) -> Element {
        let mut hint = publisher_line(other).map_or_else(String::new, |line| match line.name {
            Some(name) => format!("{} {name}.", line.lead),
            None => line.lead,
        });
        if other.different_publisher {
            hint = format!("{hint} From a different company");
        }
        self.option(
            &format!("mcp-match-{}", other.id),
            &other_title(other),
            &hint,
            false,
            true,
            McpCardAction::Select {
                candidate_id: other.id.clone(),
                option_id: None,
            },
        )
    }

    fn connect(&self) -> Step {
        let (ctx, setup, name) = (self.ctx, self.setup, self.name);
        let candidate = selected_candidate(setup);
        let host = candidate
            .filter(|c| !c.url.is_empty())
            .map_or(name, |c| host_of(&c.url));
        let view = connect_view(setup);
        let need = (view == ConnectView::Form)
            .then(|| credential_need(setup))
            .flatten();
        let draft = ctx.state.mcp_draft(&setup.id);
        let show_keys = need == Some(CredentialNeed::Key)
            || (need == Some(CredentialNeed::SignIn) && draft.use_key);
        let fields = key_fields(setup);
        let failure = match &setup.test {
            Some(McpSetupTest::Failed { error }) => Some(error),
            _ => None,
        };
        let passed = matches!(setup.test, Some(McpSetupTest::Passed { .. }));

        let title = if setup.sign_in_expired && view != ConnectView::Testing {
            format!("Sign in to {name} again")
        } else {
            match (view, need) {
                (ConnectView::Contacting, _) => format!("Connecting to {name}"),
                (ConnectView::Testing, _) => format!("Testing {name}"),
                (ConnectView::Waiting, _) => format!("Sign in to {name}"),
                _ if failure.is_some() => format!("{name} didn’t connect"),
                (_, Some(CredentialNeed::SignIn)) => {
                    format!("How should agents sign in to {name}?")
                }
                (_, Some(CredentialNeed::Key)) if fields.len() == 1 => {
                    format!("{name} needs an API key")
                }
                (_, Some(CredentialNeed::Key)) => format!("{name} needs a few details"),
                _ => format!("{name} is connected"),
            }
        };
        let mut parts = vec![self.title(title)];
        if view == ConnectView::Form {
            if setup.sign_in_expired {
                parts.push(self.note("The saved sign-in stopped working."));
            } else if failure.is_none() && setup.auth == Some(McpAuthNeed::SignIn) {
                parts.push(self.note(format!("{host} answered and needs you to sign in.")));
            }
        }

        match view {
            ConnectView::Contacting => parts.push(self.working_row(format!("Contacting {host}…"))),
            ConnectView::Testing => {
                parts.push(self.working_row("Checking the connection and listing tools…"));
            }
            ConnectView::Waiting => {
                parts.push(self.working_row("Waiting for you to finish in the browser"));
                parts.push(row().child(self.button(
                    "mcp-open-again",
                    "Open again",
                    McpCardAction::OpenAgain,
                )));
            }
            ConnectView::Form | ConnectView::Result => {
                if let McpGrantStatus::Failed { message } = &setup.grant {
                    if !setup.sign_in_expired {
                        parts.push(banner(
                            ctx,
                            "mcp-grant-error",
                            Tone::Danger,
                            "",
                            message,
                            Vec::new(),
                        ));
                    }
                }
                if let Some(failure) = failure {
                    let text = connect_error_text(failure.kind);
                    let detail = format!("{} {}", text.fix, failure.message);
                    parts.push(banner(
                        ctx,
                        "mcp-test-error",
                        Tone::Danger,
                        text.title,
                        detail.trim_end(),
                        Vec::new(),
                    ));
                } else if passed {
                    parts.push(self.text("Connected."));
                }
                if need == Some(CredentialNeed::SignIn) {
                    let site = candidate
                        .and_then(|c| c.publisher.as_ref())
                        .filter(|p| p.kind == roger_protocol::McpPublisherKind::Domain)
                        .map_or(host, |p| p.name.as_str());
                    parts.push(self.option(
                        "mcp-method-browser",
                        "Sign in with your browser",
                        &format!("Opens {site}. You come back here when it’s done."),
                        !draft.use_key,
                        true,
                        McpCardAction::UseKey(false),
                    ));
                    parts.push(self.option(
                        "mcp-method-key",
                        "Use an API key",
                        &format!("Paste a key you created in {name}"),
                        draft.use_key,
                        true,
                        McpCardAction::UseKey(true),
                    ));
                }
                if show_keys {
                    for field in &fields {
                        let optional = if field.required { "" } else { " (optional)" };
                        let secrecy = if field.secret {
                            Secrecy::Masked
                        } else {
                            Secrecy::Open
                        };
                        parts.push(self.subtitle(&format!("{}{optional}", field.label)));
                        parts.push(self.field(
                            &mcp_value_field(&setup.id, &field.name),
                            &field.label,
                            ctx.state.mcp_typed(&setup.id, &field.name),
                            "",
                            secrecy,
                            McpCardAction::Connect,
                        ));
                        if !field.description.is_empty() {
                            parts.push(self.note(field.description.as_str()));
                        }
                    }
                    let what = if fields.iter().any(|f| f.secret) {
                        "keys"
                    } else {
                        "these"
                    };
                    parts.push(self.note(format!(
                        "Roger keeps {what} encrypted on this Mac. They never appear in messages or logs."
                    )));
                } else if need == Some(CredentialNeed::SignIn) {
                    let agents: Vec<String> = ctx
                        .state
                        .agents
                        .iter()
                        .filter(|a| a.enabled)
                        .map(|a| a.name.clone())
                        .collect();
                    let who = if agents.is_empty() {
                        "every agent".to_string()
                    } else {
                        join_names(&agents)
                    };
                    let tokens = ctx.tokens;
                    parts.push(
                        Element::column(Role::Region)
                            .with_style(
                                LayoutStyle::column()
                                    .w_full()
                                    .px(12.0)
                                    .py(10.0)
                                    .shrink(0.0),
                            )
                            .with_background(tokens.bg_surface_hover.with_alpha(0.55))
                            .with_border(Border::new(1.0, tokens.border_subtle))
                            .with_radius(tokens.radius_md)
                            .child(self.note(format!(
                                "Works for {who}. Roger keeps the sign-in encrypted on this Mac and adds it to each request itself, so agents and logs never see it."
                            ))),
                    );
                }
            }
        }

        let left = if setup.mode == McpSetupMode::Edit {
            vec![self.not_now()]
        } else {
            vec![self.ghost(
                "mcp-back",
                "Back",
                McpCardAction::Back(McpSetupStep::Address),
            )]
        };
        let mut right = Vec::new();
        let settled = matches!(view, ConnectView::Form | ConnectView::Result);
        if failure.is_some() && settled {
            if setup.mode == McpSetupMode::Add {
                right.push(self.ghost(
                    "mcp-add-anyway",
                    "Add anyway",
                    McpCardAction::AddAnyway(true),
                ));
            }
            if view == ConnectView::Form {
                right.push(self.button("mcp-try-again", "Try again", McpCardAction::Retest));
            }
        } else if passed && view == ConnectView::Form {
            right.push(self.button("mcp-continue", "Continue", McpCardAction::Retest));
        }
        if let Some(primary) = ctx.state.mcp_primary(setup) {
            let action = match primary.id {
                PrimaryActionId::SignIn => McpCardAction::SignIn,
                PrimaryActionId::Values => McpCardAction::Connect,
                _ => McpCardAction::Retest,
            };
            right.push(self.primary("mcp-primary", &primary.label, action, !primary.disabled));
        }
        (parts, left, right)
    }

    fn access(&self) -> Step {
        let (ctx, setup, name) = (self.ctx, self.setup, self.name);
        let draft = ctx.state.mcp_draft(&setup.id);
        let skipped = draft.add_anyway && setup.step == McpSetupStep::Connect;
        let mut parts = vec![self.title(format!("Who should be able to use {name}?"))];
        if let Some(McpSetupTest::Passed { tools }) = &setup.test {
            let first: Vec<String> = tools.iter().take(3).map(|t| t.name.clone()).collect();
            let summary = match tools.len() {
                0 => format!("{name} offers no tools."),
                1 => format!("{name} offers 1 tool, {}.", first[0]),
                many => format!(
                    "{name} offers {many} tools, including {}.",
                    join_names(&first)
                ),
            };
            parts.push(self.text(format!("Connected. {summary}")));
            if !tools.is_empty() {
                let text = if draft.all_tools { "Hide" } else { "See all" };
                parts.push(row().child(self.ghost("mcp-tools", text, McpCardAction::ToggleTools)));
                if draft.all_tools {
                    for tool in tools {
                        parts.push(self.note(tool.name.as_str()));
                    }
                }
            }
        } else if skipped {
            parts.push(self.warn(
                "Not checked.",
                &format!("The connection test failed, so {name} may not work."),
            ));
        }
        parts.extend(self.repos());
        parts.extend(self.agents());

        let primary = ctx.state.mcp_primary(setup);
        let need = if primary.as_ref().is_some_and(|p| p.disabled) {
            "Choose at least one repo and one agent. "
        } else {
            ""
        };
        parts.push(self.note(format!(
            "{need}Running threads pick it up on their next turn."
        )));

        let back = if skipped {
            McpCardAction::AddAnyway(false)
        } else {
            McpCardAction::Back(McpSetupStep::Connect)
        };
        let left = vec![self.ghost("mcp-back", "Back", back)];
        let right = primary
            .map(|primary| {
                self.primary(
                    "mcp-primary",
                    &primary.label,
                    McpCardAction::Finish,
                    !primary.disabled,
                )
            })
            .into_iter()
            .collect();
        (parts, left, right)
    }

    fn repos(&self) -> Vec<Element> {
        let selection = self.ctx.state.mcp_access(self.setup);
        let mut parts = vec![self.subtitle("Repos")];
        for repo in repo_choices(self.setup, &self.ctx.state.projects) {
            let hint = if repo.suggested {
                "Selected in the launcher"
            } else {
                ""
            };
            parts.push(self.checkbox_option(
                &format!("mcp-repo-{}", repo.path),
                &repo.label,
                hint,
                !selection.all_repos && selection.repos.contains(&repo.path),
                !selection.all_repos,
                McpCardAction::ToggleRepo(repo.path.clone()),
            ));
        }
        parts.push(self.checkbox_option(
            "mcp-all-repos",
            "All repos",
            "Including ones you add later",
            selection.all_repos,
            true,
            McpCardAction::ToggleAllRepos,
        ));
        parts
    }

    fn agents(&self) -> Vec<Element> {
        let selection = self.ctx.state.mcp_access(self.setup);
        let mut parts = vec![self.subtitle("Agents")];
        for agent in agent_choices(self.setup, &self.ctx.state.agents) {
            parts.push(self.checkbox_option(
                &format!("mcp-agent-{}", agent.id),
                &agent.label,
                "",
                selection.agents.contains(&agent.id),
                true,
                McpCardAction::ToggleAgent(agent.id.clone()),
            ));
        }
        parts
    }

    fn manage(&self, server: &McpSavedServer) -> Step {
        let (ctx, setup, name) = (self.ctx, self.setup, self.name);
        let draft = ctx.state.mcp_draft(&setup.id);
        let is_command = server.transport == "stdio";
        let selection = ctx.state.mcp_access(setup);
        let repos = repo_choices(setup, &ctx.state.projects);
        let agents = agent_choices(setup, &ctx.state.agents);
        let agent_ids: Vec<String> = agents.iter().map(|a| a.id.clone()).collect();
        let saved_repos = if server.repos.is_empty() {
            "All repos".to_string()
        } else {
            server
                .repos
                .iter()
                .map(|path| {
                    let known = repos.iter().find(|r| &r.path == path);
                    known.map_or(path.as_str(), |r| r.label.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let saved_agents = if server.agents.is_empty() {
            "All agents".to_string()
        } else {
            server
                .agents
                .iter()
                .map(|id| {
                    let known = agents.iter().find(|a| &a.id == id);
                    known.map_or(id.as_str(), |a| a.label.as_str())
                })
                .collect::<Vec<_>>()
                .join(", ")
        };

        let mut parts = vec![self.title(name)];
        if let Some(added) = server.added_at.as_deref().and_then(added_on) {
            parts.push(self.note(added));
        }
        let noun = if is_command { "command" } else { "address" };
        let kind = if is_command { "Command" } else { "Address" };
        parts.push(
            self.fact(
                kind,
                &server.target,
                Some(
                    self.ghost(
                        "mcp-change-address",
                        "Change",
                        McpCardAction::Back(McpSetupStep::Address),
                    )
                    .with_label(format!("Change {noun}")),
                ),
            ),
        );

        let has_inputs = selected_candidate(setup).is_some_and(|c| !c.inputs.is_empty());
        let replace = McpCardAction::Back(McpSetupStep::Connect);
        let (label_text, value, change) = match server.auth.as_str() {
            "oauth" => (
                "Sign-in",
                "Signed in with your browser",
                Some(("Sign out", McpCardAction::SignOut)),
            ),
            "key" => ("API key", "Saved securely", Some(("Replace key", replace))),
            _ if setup.auth == Some(McpAuthNeed::None) && !has_inputs => {
                ("Sign-in", "Not needed", None)
            }
            _ if setup.auth == Some(McpAuthNeed::Key) || is_command => {
                ("API key", "None saved", Some(("Add key", replace)))
            }
            _ => ("Sign-in", "Not signed in", Some(("Sign in", replace))),
        };
        let change = change.map(|(text, action)| self.ghost("mcp-credential", text, action));
        parts.push(self.fact(label_text, value, change));

        for (editing, title, summary, id, spoken) in [
            (
                McpEditing::Repos,
                "Repos",
                &saved_repos,
                "mcp-change-repos",
                "Change repos",
            ),
            (
                McpEditing::Agents,
                "Agents",
                &saved_agents,
                "mcp-change-agents",
                "Change agents",
            ),
        ] {
            if draft.editing == Some(editing) {
                parts.extend(match editing {
                    McpEditing::Repos => self.repos(),
                    McpEditing::Agents => self.agents(),
                });
                parts.push(
                    row()
                        .child(self.ghost(
                            "mcp-cancel-change",
                            "Cancel",
                            McpCardAction::CancelChange,
                        ))
                        .child(self.primary(
                            "mcp-save-access",
                            "Save",
                            McpCardAction::SaveAccess,
                            access_ready(&selection, &agent_ids),
                        )),
                );
            } else {
                let change = self
                    .ghost(id, "Change", McpCardAction::Change(editing))
                    .with_label(spoken);
                parts.push(self.fact(title, summary, Some(change)));
            }
        }

        match &setup.test {
            Some(McpSetupTest::Running) => parts.push(self.text("Testing the connection…")),
            Some(McpSetupTest::Passed { tools }) => {
                let count = match tools.len() {
                    1 => "1 tool".to_string(),
                    many => format!("{many} tools"),
                };
                parts.push(self.text(format!("Connected. {name} offers {count}.")));
            }
            Some(McpSetupTest::Failed { error }) => {
                let text = connect_error_text(error.kind);
                parts.push(banner(
                    ctx,
                    "mcp-test-error",
                    Tone::Danger,
                    text.title,
                    text.fix,
                    Vec::new(),
                ));
            }
            _ => {}
        }
        parts.push(self.note(format!(
            "If you change the {noun}, you’ll allow the new one and sign in again."
        )));

        if ctx.state.mcp_confirming_remove(setup) {
            let question = Element::column(Role::Region)
                .with_label(format!("Remove {name}?"))
                .with_style(
                    LayoutStyle::column()
                        .gap(2.0)
                        .shrink(1.0)
                        .min_w(0.0)
                        .max_w_full(),
                )
                .child(
                    label(
                        format!("Remove {name}?"),
                        12.0,
                        FontWeight::SemiBold,
                        ctx.tokens.text_strong,
                    )
                    .ellipsis(),
                )
                .child(self.note(
                    "Agents lose it on their next turn. Its saved keys and sign-in are deleted.",
                ));
            let right = vec![
                self.ghost("mcp-keep", "Cancel", McpCardAction::KeepServer),
                CardButton::new(
                    "mcp-remove-confirm",
                    "Remove",
                    self.action(McpCardAction::Remove),
                )
                .variant(ButtonVariant::Danger)
                .enabled(self.busy.is_none())
                .build(ctx),
            ];
            return (parts, vec![question], right);
        }
        let left = vec![CardButton::new(
            "mcp-remove",
            format!("Remove {name}"),
            self.action(McpCardAction::AskRemove),
        )
        .variant(ButtonVariant::Danger)
        .enabled(self.busy.is_none())
        .build(ctx)];
        let right = vec![
            CardButton::new(
                "mcp-test",
                "Test connection",
                self.action(McpCardAction::Retest),
            )
            .enabled(self.busy.is_none() && setup.test != Some(McpSetupTest::Running))
            .build(ctx),
            self.primary("mcp-done", "Done", McpCardAction::Dismiss, true),
        ];
        (parts, left, right)
    }

    fn fact(&self, title: &str, value: &str, change: Option<Element>) -> Element {
        let tokens = self.ctx.tokens;
        let mut fact = row()
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w(80.0).shrink(0.0))
                    .child(label(title, 11.0, FontWeight::SemiBold, tokens.text_muted)),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().grow(1.0).shrink(1.0).min_w(0.0).clip())
                    .child(label(value, 12.0, FontWeight::Regular, tokens.text_primary).ellipsis()),
            );
        if let Some(change) = change {
            fact = fact.child(change);
        }
        fact
    }
}

fn other_title(other: &McpSetupCandidate) -> String {
    if other.transport == "stdio" {
        other.target.clone()
    } else {
        host_of(&other.target).to_string()
    }
}
fn added_on(at: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut date = at.get(..10)?.split('-').skip(1);
    let month: usize = date.next()?.parse().ok()?;
    let day: u8 = date.next()?.parse().ok()?;
    Some(format!(
        "Added {day} {}",
        MONTHS.get(month.checked_sub(1)?)?
    ))
}
