use super::shell::{body, footer, head_with_controls, prose, row, CardButton};
use crate::features::widgets::{banner, loading};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, DocumentsAction, Edges, FontKind, FontWeight, IconKind, MdEvent, Role,
    Secrecy, TerminalCardAction, TextAlign, TextStyle, UiAction,
};
use roger_kit::code::CodeBlock;
use roger_kit::{badge, divider, hstack, label, text_field, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{BlockDelivery, BlockRun, TerminalCard, TerminalCardStatus, TerminalEndReason};
use roger_state::fields::{terminal_env_name_field, terminal_env_value_field};
use roger_state::DeckCard;

struct Card<'a, 'b> {
    ctx: &'a RenderCtx<'b>,
    card: &'a TerminalCard,
    busy: bool,
}

pub fn build_terminal_card(
    ctx: &RenderCtx<'_>,
    base: Element,
    deck: &DeckCard,
    index: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let term_card = deck
        .id
        .strip_prefix("terminal_card:")
        .and_then(|id| ctx.state.terminal_card(id));
    let Some(term_card) = term_card else {
        return base;
    };
    let busy = ctx.state.terminal_card_busy(&term_card.id);
    let draft = ctx.state.terminal_card_draft(&term_card.id);

    let view = Card {
        ctx,
        card: term_card,
        busy,
    };

    let machine = if term_card.machine_name.trim().is_empty() {
        "Local"
    } else {
        term_card.machine_name.as_str()
    };
    let (status_label, status_tone) = status_badge(&term_card.state);
    let details = vec![
        badge(machine, Tone::Neutral, tokens),
        badge(status_label, status_tone, tokens),
    ];

    let mut content = body(ctx, &format!("terminal-card-body-{}", term_card.id));

    if let Some(strip) = view.summary_strip() {
        content = content.child(strip);
    }

    if let Some(error) = ctx.state.terminal_card_error(term_card) {
        if !matches!(
            term_card.state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::Failed,
                ..
            }
        ) {
            content = content.child(banner(
                ctx,
                &format!("terminal-card-error:{}", term_card.id),
                Tone::Danger,
                "",
                &error,
                Vec::new(),
            ));
        }
    }

    content = content.child(view.main_area(machine));

    let can_handover = matches!(
        term_card.state,
        TerminalCardStatus::Live { .. }
            | TerminalCardStatus::Reconnecting { .. }
            | TerminalCardStatus::Ended { .. }
    );

    if can_handover && !term_card.handed_over_keys.is_empty() {
        content = content.child(view.shared_keys_row());
    }

    if can_handover && draft.handover_open {
        content = content.child(view.handover_drawer());
    }

    let left = view.footer_left();
    let right = view.footer_right(draft.handover_open);

    base.child(head_with_controls(
        ctx,
        "Terminal",
        tokens.accent_text,
        details,
        None,
        (index, total),
    ))
    .child(divider(tokens))
    .child(content)
    .child(divider(tokens))
    .child(footer(left, right))
}

fn status_badge(state: &TerminalCardStatus) -> (&'static str, Tone) {
    match state {
        TerminalCardStatus::Ready => ("Ready", Tone::Neutral),
        TerminalCardStatus::Connecting => ("Connecting…", Tone::Warning),
        TerminalCardStatus::Live { .. } => ("● Live", Tone::Success),
        TerminalCardStatus::Reconnecting { .. } => ("Reconnecting…", Tone::Warning),
        TerminalCardStatus::Ended { .. } => ("Ended", Tone::Muted),
        TerminalCardStatus::Unknown => ("Unknown", Tone::Muted),
    }
}

fn end_reason_copy(reason: TerminalEndReason, exit_code: Option<i32>, error: Option<&str>) -> (Tone, String) {
    match reason {
        TerminalEndReason::Exited => {
            let text = match exit_code {
                Some(0) => "Shell exited (code 0).".to_string(),
                Some(code) => format!("Shell exited with code {code}."),
                None => "Shell exited.".to_string(),
            };
            let tone = if exit_code == Some(0) {
                Tone::Neutral
            } else {
                Tone::Warning
            };
            (tone, text)
        }
        TerminalEndReason::EndedByUser => (Tone::Neutral, "Ended by user.".to_string()),
        TerminalEndReason::Idle => (Tone::Warning, "Timed out after inactivity.".to_string()),
        TerminalEndReason::LinkLost => (Tone::Warning, "Connection lost.".to_string()),
        TerminalEndReason::RogerRestarted => (Tone::Neutral, "Roger restarted.".to_string()),
        TerminalEndReason::Failed => {
            let detail = error
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|e| format!("Failed: {e}"))
                .unwrap_or_else(|| "Terminal failed to start.".to_string());
            (Tone::Danger, detail)
        }
        TerminalEndReason::Unknown => (Tone::Neutral, "Terminal session ended.".to_string()),
    }
}

impl Card<'_, '_> {
    fn action(&self, action: TerminalCardAction) -> UiAction {
        CardsAction::TerminalCard {
            card_id: self.card.id.clone(),
            action,
        }
        .into()
    }

    fn summary_strip(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let reason = self.card.reason.trim();
        let source = self
            .card
            .source_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let command = self
            .card
            .command
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        let block = self.card.block.as_deref();

        if reason.is_empty() && source.is_none() && command.is_none() && block.is_none() {
            return None;
        }

        let mut col = Element::column(Role::Region)
            .with_test_id(format!("terminal-card-summary:{}", self.card.id))
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0));

        if !reason.is_empty() {
            col = col.child(prose(
                reason,
                13.0,
                FontWeight::Medium,
                tokens.text_primary,
            ));
        }

        if let Some(source_title) = source {
            let lead = if block.is_some() {
                "From"
            } else {
                "Asked for by"
            };
            col = col.child(prose(
                format!("{lead}: {source_title}"),
                11.5,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }

        if let Some(cmd) = command {
            let cmd_box = Element::column(Role::Region)
                .with_test_id(format!("terminal-card-command:{}", self.card.id))
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(Edges::xy(12.0, 9.0))
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_sm)
                .child(Element::text(
                    format!("$ {cmd}"),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 12.0,
                        weight: FontWeight::Medium,
                        line_height: 1.45,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ));
            col = col.child(cmd_box);
        }

        if let Some(block) = block {
            col = col.children(self.folder_line()).child(self.code_block(block));
            if block.delivery == BlockDelivery::Paste
                && matches!(self.card.state, TerminalCardStatus::Live { .. })
            {
                col = col.child(prose(
                    "Press Enter in the terminal to run it.",
                    12.0,
                    FontWeight::Medium,
                    tokens.text_secondary,
                ));
            }
        }

        Some(col)
    }

    fn folder_line(&self) -> Option<Element> {
        let folder = self.card.folder.as_deref()?;
        Some(prose(
            format!("Folder: {folder}"),
            11.5,
            FontWeight::Regular,
            self.ctx.tokens.text_muted,
        ))
    }

    fn code_block(&self, block: &BlockRun) -> Element {
        let key = format!("terminal-card-block:{}", self.card.id);
        let view = self.ctx.state.features.documents.view(&key);
        let event = |event| {
            UiAction::from(DocumentsAction::Event {
                document: key.clone(),
                task_id: self.card.source_task_id.clone(),
                chat_id: None,
                event,
            })
        };
        CodeBlock {
            lang: &block.lang,
            code: &block.code,
            expanded: view.expanded.contains(&key),
            copied: view.copied.as_deref() == Some(key.as_str()),
            scroll_x: view.scroll.get(&key).copied().unwrap_or(0.0),
            on_copy: Some(event(MdEvent::CopyCode {
                block: key.clone(),
                code: block.code.clone(),
            })),
            on_toggle: Some(event(MdEvent::ToggleBlock(key.clone()))),
            ..CodeBlock::new(&key)
        }
        .view(self.ctx.tokens)
    }

    fn main_area(&self, machine: &str) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let id = &self.card.id;

        match &self.card.state {
            TerminalCardStatus::Ready => {
                let target_desc = match self
                    .card
                    .account
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(account) => format!("{machine} ({account})"),
                    None => machine.to_string(),
                };
                let has_command = self
                    .card
                    .command
                    .as_deref()
                    .map(str::trim)
                    .is_some_and(|s| !s.is_empty());
                let body_text = if has_command {
                    format!(
                        "Press Start to open a live interactive shell on {target_desc} and run the command above."
                    )
                } else {
                    format!("Press Start to open a live interactive shell on {target_desc}.")
                };

                Element::column(Role::Region)
                    .with_test_id(format!("terminal-card-ready:{id}"))
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::xy(14.0, 14.0))
                            .gap(8.0)
                            .shrink(0.0),
                    )
                    .with_background(tokens.bg_elevated)
                    .with_border(Border::new(1.0, tokens.border_subtle))
                    .with_radius(tokens.radius_md)
                    .child(
                        hstack(8.0)
                            .with_style(
                                LayoutStyle::row().gap(8.0).align(Align::Center).shrink(0.0),
                            )
                            .child(Element::icon(IconKind::Terminal, tokens.accent_text, 15.0))
                            .child(label(
                                format!("Ready to connect to {machine}"),
                                13.0,
                                FontWeight::SemiBold,
                                tokens.text_strong,
                            )),
                    )
                    .child(prose(
                        body_text,
                        12.5,
                        FontWeight::Regular,
                        tokens.text_secondary,
                    ))
            }
            TerminalCardStatus::Connecting => Element::column(Role::Region)
                .with_test_id(format!("terminal-card-connecting:{id}"))
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .min_h(160.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(tokens.radius_md)
                .child(loading(
                    ctx,
                    &format!("terminal-card-loading:{id}"),
                    &format!("Connecting to {machine}…"),
                )),
            TerminalCardStatus::Live { terminal_id } => self.terminal_frame(terminal_id, false),
            TerminalCardStatus::Reconnecting { terminal_id } => {
                self.terminal_frame(terminal_id, true)
            }
            TerminalCardStatus::Ended { reason, exit_code } => {
                let (tone, message) =
                    end_reason_copy(*reason, *exit_code, self.card.error.as_deref());
                banner(
                    ctx,
                    &format!("terminal-card-ended:{id}"),
                    tone,
                    "Session ended",
                    &message,
                    Vec::new(),
                )
            }
            TerminalCardStatus::Unknown => banner(
                ctx,
                &format!("terminal-card-unknown:{id}"),
                Tone::Neutral,
                "",
                "Terminal state unavailable.",
                Vec::new(),
            ),
        }
    }

    fn terminal_frame(&self, terminal_id: &str, reconnecting: bool) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let min_height = if ctx.state.terminal_card_draft(&self.card.id).handover_open {
            180.0
        } else {
            360.0
        };
        let mut frame = Element::column(Role::Region)
            .with_test_id(format!("terminal-card-frame:{}", self.card.id))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .min_h(min_height)
                    .grow(1.0)
                    .clip(),
            )
            .with_background(tokens.bg_sidebar)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(tokens.radius_md);

        if reconnecting {
            frame = frame.child(banner(
                ctx,
                &format!("terminal-card-reconnecting:{}", self.card.id),
                Tone::Warning,
                "",
                "Reconnecting to terminal session…",
                Vec::new(),
            ));
        }

        frame.child(crate::features::inspector::terminal::view(ctx, terminal_id))
    }

    fn shared_keys_row(&self) -> Element {
        let tokens = self.ctx.tokens;
        let mut pills = Element::row(Role::Region)
            .with_test_id(format!("terminal-card-shared-keys:{}", self.card.id))
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .gap(6.0)
                    .shrink(0.0),
            );
        for key in &self.card.handed_over_keys {
            pills = pills.child(badge(format!("Shared: {key}"), Tone::Success, tokens));
        }
        pills
    }

    fn handover_drawer(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let id = &self.card.id;
        let name_field_id = terminal_env_name_field(id);
        let value_field_id = terminal_env_value_field(id);
        let name_val = ctx.state.terminal_env_name(id);
        let value_val = ctx.state.terminal_env_value(id);

        let name_input = self.field_box(
            &format!("terminal-card-env-name:{id}"),
            "Variable name",
            &name_field_id,
            name_val,
            "e.g. BW_SESSION",
            Secrecy::Open,
        );
        let value_input = self.field_box(
            &format!("terminal-card-env-value:{id}"),
            "Value",
            &value_field_id,
            value_val,
            "Paste secret value",
            Secrecy::Masked,
        );

        let submit_id = format!("terminal-card-handover-submit:{id}");
        let cancel_id = format!("terminal-card-handover-cancel:{id}");

        let controls = row()
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .justify(Justify::End)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .child(
                CardButton::new(
                    &cancel_id,
                    "Cancel",
                    self.action(TerminalCardAction::ToggleHandOver),
                )
                .variant(ButtonVariant::Ghost)
                .enabled(!self.busy)
                .build(ctx),
            )
            .child(
                CardButton::new(
                    &submit_id,
                    "Share with agents",
                    self.action(TerminalCardAction::SubmitHandOver),
                )
                .variant(ButtonVariant::Primary)
                .icon(IconKind::KeyRound)
                .enabled(!self.busy)
                .build(ctx),
            );

        Element::column(Role::Region)
            .with_test_id(format!("terminal-card-handover-drawer:{id}"))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(12.0, 10.0))
                    .gap(10.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_medium))
            .with_radius(tokens.radius_md)
            .child(label(
                "Share environment variable with agents on this machine",
                12.0,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().w_full().gap(10.0).shrink(0.0))
                    .child(
                        Element::column(Role::Region)
                            .with_style(LayoutStyle::column().grow(1.0).min_w(0.0))
                            .child(name_input),
                    )
                    .child(
                        Element::column(Role::Region)
                            .with_style(LayoutStyle::column().grow(1.5).min_w(0.0))
                            .child(value_input),
                    ),
            )
            .child(controls)
    }

    fn field_box(
        &self,
        wrapper_test_id: &str,
        title: &str,
        field_id: &str,
        value: &str,
        placeholder: &str,
        secrecy: Secrecy,
    ) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let editor = text_field(
            ctx.ui,
            field_id,
            FieldProps {
                value: Some(value),
                placeholder,
                size: tokens.size_sm,
                on_submit: (!self.busy).then(|| self.action(TerminalCardAction::SubmitHandOver)),
                secrecy,
                ..Default::default()
            },
            tokens,
        )
        .with_label(title)
        .with_disabled(self.busy);
        let border = if !self.busy && ctx.is_focused(field_id) {
            tokens.accent_border
        } else {
            tokens.border_medium
        };
        let input_box = Element::column(Role::Region)
            .with_test_id(wrapper_test_id)
            .with_style(LayoutStyle::column().w_full().px(8.0).py(6.0).shrink(0.0))
            .with_background(tokens.bg_composer)
            .with_border(Border::new(1.0, border))
            .with_radius(tokens.radius_sm)
            .child(editor);
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
            .child(label(title, 11.0, FontWeight::SemiBold, tokens.text_muted))
            .child(input_box)
    }

    fn footer_left(&self) -> Vec<Element> {
        let tokens = self.ctx.tokens;
        let Some(account) = self
            .card
            .account
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Vec::new();
        };
        vec![Element::text(
            account,
            TextStyle {
                font: FontKind::Mono,
                size: 11.5,
                weight: FontWeight::Regular,
                line_height: 1.3,
                color: tokens.text_muted,
                align: TextAlign::Left,
                wrap: false,
            },
        )
        .with_style(LayoutStyle::default().shrink(0.0))]
    }

    fn footer_right(&self, handover_open: bool) -> Vec<Element> {
        let ctx = self.ctx;
        let id = &self.card.id;
        let start_id = format!("terminal-card-start:{id}");
        let end_id = format!("terminal-card-end:{id}");
        let done_id = format!("terminal-card-done:{id}");
        let dismiss_id = format!("terminal-card-dismiss:{id}");
        let handover_id = format!("terminal-card-handover-toggle:{id}");

        let share_btn = CardButton::new(
            &handover_id,
            if handover_open {
                "Hide share"
            } else {
                "Share key…"
            },
            self.action(TerminalCardAction::ToggleHandOver),
        )
        .variant(ButtonVariant::Ghost)
        .icon(IconKind::KeyRound)
        .enabled(!self.busy)
        .build(ctx);

        match &self.card.state {
            TerminalCardStatus::Ready => vec![
                CardButton::new(
                    &dismiss_id,
                    "Dismiss",
                    self.action(TerminalCardAction::Dismiss),
                )
                .variant(ButtonVariant::Ghost)
                .enabled(!self.busy)
                .build(ctx),
                CardButton::new(&start_id, "Start", self.action(TerminalCardAction::Start))
                    .variant(ButtonVariant::Primary)
                    .icon(IconKind::Play)
                    .enabled(!self.busy)
                    .build(ctx),
            ],
            TerminalCardStatus::Connecting => vec![CardButton::new(
                &dismiss_id,
                "Dismiss",
                self.action(TerminalCardAction::Dismiss),
            )
            .variant(ButtonVariant::Ghost)
            .enabled(!self.busy)
            .build(ctx)],
            TerminalCardStatus::Live { .. } | TerminalCardStatus::Reconnecting { .. } => vec![
                share_btn,
                CardButton::new(&end_id, "End", self.action(TerminalCardAction::End))
                    .variant(ButtonVariant::Secondary)
                    .icon(IconKind::Square)
                    .enabled(!self.busy)
                    .build(ctx),
                CardButton::new(&done_id, "Done", self.action(TerminalCardAction::Done))
                    .variant(ButtonVariant::Primary)
                    .icon(IconKind::Check)
                    .enabled(!self.busy)
                    .build(ctx),
            ],
            TerminalCardStatus::Ended { .. } | TerminalCardStatus::Unknown => vec![
                share_btn,
                CardButton::new(
                    &start_id,
                    "Start again",
                    self.action(TerminalCardAction::Start),
                )
                .variant(ButtonVariant::Secondary)
                .icon(IconKind::Refresh)
                .enabled(!self.busy)
                .build(ctx),
                CardButton::new(&done_id, "Done", self.action(TerminalCardAction::Done))
                    .variant(ButtonVariant::Primary)
                    .icon(IconKind::Check)
                    .enabled(!self.busy)
                    .build(ctx),
            ],
        }
    }
}
