use super::head::{badge_item};
use super::card_header::{card_header, CardHeader};
use super::shell::{body, footer, prose, row, CardButton};
use super::thread::follow_up_dock;
use crate::features::widgets::{banner, loading};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, CardsAction, DocumentsAction, Edges, FontKind, FontWeight, IconKind, MdEvent, Role,
    Secrecy, TerminalCardAction, TextAlign, TextStyle, UiAction,
};
use roger_kit::code::CodeBlock;
use roger_kit::{
    badge, divider, hstack, label, scroll_area, text_field, wrapping_row, ButtonVariant,
    FieldProps, Tone,
};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_protocol::{
    BlockDelivery, BlockRun, TerminalCard, TerminalCardOrigin, TerminalCardStatus,
    TerminalEndReason, USER_TERMINAL_IDLE_SECS,
};
use roger_state::fields::{terminal_env_name_field, terminal_env_value_field};
use roger_state::logic::threads::status_ref_text::strip_status_refs;
use roger_state::DeckCard;

struct Card<'a, 'b> {
    ctx: &'a RenderCtx<'b>,
    card: &'a TerminalCard,
    busy: bool,
    handover_open: bool,
    frame_min_height: f32,
}

pub(crate) fn machine_label(card: &TerminalCard) -> &str {
    if card.machine_name.trim().is_empty() {
        "Local"
    } else {
        card.machine_name.as_str()
    }
}

pub(crate) fn session_body(ctx: &RenderCtx<'_>, card: &TerminalCard) -> Element {
    let view = Card::new(ctx, card, 240.0, 160.0);
    let mut content = scroll_area(
        ctx.ui,
        &format!("terminal-pane-body:{}", card.id),
        ctx.tokens,
    )
    .with_style(
        LayoutStyle::column()
            .w_full()
            .grow(1.0)
            .shrink(1.0)
            .min_h(0.0)
            .px(22.0)
            .py(12.0)
            .gap(10.0)
            .clip(),
    );
    if card.origin == TerminalCardOrigin::Agent {
        content = content.child(view.thread_summary());
    } else if card.block.is_some() {
        content = content.children(view.summary_strip());
    }
    content
        .children(view.error_banner())
        .child(view.main_area(machine_label(card)))
        .children(view.handover_parts())
}

pub(crate) fn session_footer(ctx: &RenderCtx<'_>, card: &TerminalCard) -> Option<Element> {
    let view = Card::new(ctx, card, 240.0, 160.0);
    let mut right = Vec::new();
    if view.can_hand_over() {
        right.push(view.share_button());
    }
    if matches!(
        card.state,
        TerminalCardStatus::Ready
            | TerminalCardStatus::Ended { .. }
            | TerminalCardStatus::Unknown
    ) {
        right.push(view.start_button());
    }
    let left = view.footer_left();
    (!left.is_empty() || !right.is_empty()).then(|| footer(left, right))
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
    let view = Card::new(ctx, term_card, 360.0, 180.0);

    let machine = machine_label(term_card);
    let (status_label, status_tone) = status_badge(&term_card.state);
    let mut content = body(ctx, &format!("terminal-card-body-{}", term_card.id));

    if let Some(strip) = view.summary_strip() {
        content = content.child(strip);
    }

    content = content
        .children(view.error_banner())
        .child(view.main_area(machine))
        .children(view.handover_parts());

    let left = view.footer_left();
    let right = view.footer_right();
    let task = term_card
        .source_task_id
        .as_deref()
        .and_then(|id| ctx.state.task_by_id(id));

    let mut card = base
        .child({
            let mut header =
                CardHeader::new(ctx, deck, "Terminal", tokens.accent_text, (index, total));
            header.extras.extend([
                badge_item(machine, Tone::Neutral, tokens),
                badge_item(status_label, status_tone, tokens),
            ]);
            card_header(ctx, header)
        })
        .child(divider(tokens))
        .child(content)
        .child(divider(tokens));
    if let Some(task) = task {
        card = card.child(follow_up_dock(ctx, task));
    }
    card.child(footer(left, right))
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

fn end_reason_copy(
    reason: TerminalEndReason,
    origin: TerminalCardOrigin,
    exit_code: Option<i32>,
    error: Option<&str>,
) -> (Tone, String) {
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
        TerminalEndReason::Idle if origin == TerminalCardOrigin::User => (
            Tone::Warning,
            format!(
                "Stopped after {} hours without use.",
                USER_TERMINAL_IDLE_SECS / 3600
            ),
        ),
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

impl<'a, 'b> Card<'a, 'b> {
    fn new(
        ctx: &'a RenderCtx<'b>,
        card: &'a TerminalCard,
        frame_height: f32,
        frame_height_sharing: f32,
    ) -> Self {
        let handover_open = ctx.state.terminal_card_draft(&card.id).handover_open;
        Self {
            ctx,
            card,
            busy: ctx.state.terminal_card_busy(&card.id),
            handover_open,
            frame_min_height: if handover_open {
                frame_height_sharing
            } else {
                frame_height
            },
        }
    }

    fn can_hand_over(&self) -> bool {
        matches!(
            self.card.state,
            TerminalCardStatus::Live { .. }
                | TerminalCardStatus::Reconnecting { .. }
                | TerminalCardStatus::Ended { .. }
        )
    }

    fn error_banner(&self) -> Option<Element> {
        if matches!(
            self.card.state,
            TerminalCardStatus::Ended {
                reason: TerminalEndReason::Failed,
                ..
            }
        ) {
            return None;
        }
        let error = self.ctx.state.terminal_card_error(self.card)?;
        Some(banner(
            self.ctx,
            &format!("terminal-card-error:{}", self.card.id),
            Tone::Danger,
            "",
            &error,
            Vec::new(),
        ))
    }

    fn handover_parts(&self) -> Vec<Element> {
        let mut parts = Vec::new();
        if !self.card.expected_keys.is_empty() {
            parts.push(self.expected_keys_row());
        }
        if !self.can_hand_over() {
            return parts;
        }
        if !self.card.handed_over_keys.is_empty() {
            parts.push(self.shared_keys_row());
        }
        if self.handover_open {
            parts.push(self.handover_drawer());
        }
        parts
    }

    fn action(&self, action: TerminalCardAction) -> UiAction {
        CardsAction::TerminalCard {
            card_id: self.card.id.clone(),
            action,
        }
        .into()
    }

    fn reason(&self) -> Option<Element> {
        let reason = self.card.reason.trim();
        (!reason.is_empty()).then(|| {
            prose(
                reason,
                13.0,
                FontWeight::Medium,
                self.ctx.tokens.text_primary,
            )
        })
    }

    fn asked_for_by(&self) -> Option<Element> {
        let source = self.card.source_title.as_deref()?.trim();
        let lead = if self.card.block.is_some() {
            "From"
        } else {
            "Asked for by"
        };
        (!source.is_empty()).then(|| {
            prose(
                format!("{lead}: {}", strip_status_refs(source)),
                11.5,
                FontWeight::Regular,
                self.ctx.tokens.text_muted,
            )
        })
    }

    fn command_box(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let cmd = self.card.command.as_deref()?.trim();
        (!cmd.is_empty()).then(|| {
            Element::column(Role::Region)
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
                ))
        })
    }

    fn summary_column(&self) -> Element {
        Element::column(Role::Region)
            .with_test_id(format!("terminal-card-summary:{}", self.card.id))
            .with_style(LayoutStyle::column().w_full().gap(8.0).shrink(0.0))
    }

    fn summary_strip(&self) -> Option<Element> {
        let parts: Vec<Element> = [self.reason(), self.asked_for_by(), self.command_box()]
            .into_iter()
            .flatten()
            .chain(self.block_parts())
            .collect();
        (!parts.is_empty()).then(|| self.summary_column().children(parts))
    }

    fn block_parts(&self) -> Vec<Element> {
        let Some(block) = self.card.block.as_deref() else {
            return Vec::new();
        };
        let mut parts: Vec<Element> = self.folder_line().into_iter().collect();
        parts.push(self.code_block(block));
        if block.delivery == BlockDelivery::Paste
            && matches!(self.card.state, TerminalCardStatus::Live { .. })
        {
            parts.push(prose(
                "Press Enter in the terminal to run it.",
                12.0,
                FontWeight::Medium,
                self.ctx.tokens.text_secondary,
            ));
        }
        parts
    }

    fn thread_summary(&self) -> Element {
        let asked = Element::column(Role::Region)
            .with_style(LayoutStyle::column().grow(1.0).shrink(1.0).min_w(0.0))
            .children(self.asked_for_by());
        let mut line = row().child(asked);
        if !matches!(
            self.card.state,
            TerminalCardStatus::Ready | TerminalCardStatus::Connecting
        ) {
            line = line.child(self.done_button());
        }
        self.summary_column()
            .child(line)
            .children(self.reason())
            .children(self.command_box())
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
                                LayoutStyle::row()
                                    .w_full()
                                    .gap(8.0)
                                    .align(Align::Center)
                                    .min_w(0.0)
                                    .shrink(0.0),
                            )
                            .child(Element::icon(IconKind::Terminal, tokens.accent_text, 15.0))
                            .child(
                                label(
                                    format!("Ready to connect to {machine}"),
                                    13.0,
                                    FontWeight::SemiBold,
                                    tokens.text_strong,
                                )
                                .ellipsis(),
                            ),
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
                let output = roger_state::features::cards::terminal::terminal_card_session_id(self.card)
                    .map(|terminal_id| self.terminal_frame(terminal_id, false));
                let (tone, message) = end_reason_copy(
                    *reason,
                    self.card.origin,
                    *exit_code,
                    self.card.error.as_deref(),
                );
                let ended = banner(
                    ctx,
                    &format!("terminal-card-ended:{id}"),
                    tone,
                    "Session ended",
                    &message,
                    Vec::new(),
                );
                match output {
                    Some(output) => Element::column(Role::Region)
                        .with_style(LayoutStyle::column().w_full().grow(1.0).gap(10.0))
                        .child(ended)
                        .child(output),
                    None => ended,
                }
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
        let mut frame = Element::column(Role::Region)
            .with_test_id(format!("terminal-card-frame:{}", self.card.id))
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .min_h(self.frame_min_height)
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

    fn expected_keys_row(&self) -> Element {
        let tokens = self.ctx.tokens;
        let waiting: Vec<&str> = self
            .card
            .expected_keys
            .iter()
            .filter(|key| !self.card.passed_keys.contains(key))
            .map(String::as_str)
            .collect();
        let thread = self
            .card
            .source_title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or("the asking thread");
        let mut column = Element::column(Role::Region)
            .with_test_id(format!("terminal-card-expected-keys:{}", self.card.id))
            .with_style(LayoutStyle::column().w_full().gap(6.0).shrink(0.0));
        if !waiting.is_empty() {
            column = column.child(prose(
                format!(
                    "When the command writes {}, Roger passes it straight to “{thread}” and no other chat.",
                    waiting.join(", ")
                ),
                12.5,
                FontWeight::Regular,
                tokens.text_secondary,
            ));
        }
        if !self.card.passed_keys.is_empty() {
            let mut pills = wrapping_row(6.0);
            pills.style = pills.style.w_full().shrink(0.0);
            for key in &self.card.passed_keys {
                pills = pills.child(badge(format!("Passed: {key}"), Tone::Success, tokens));
            }
            column = column.child(pills);
        }
        column
    }

    fn shared_keys_row(&self) -> Element {
        let tokens = self.ctx.tokens;
        let mut pills =
            wrapping_row(6.0).with_test_id(format!("terminal-card-shared-keys:{}", self.card.id));
        pills.style = pills.style.w_full().shrink(0.0);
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
                "Share with every chat on this machine",
                12.0,
                FontWeight::SemiBold,
                tokens.text_primary,
            ))
            .child(prose(
                "Kept in memory until Roger restarts there. To keep a key, save it to the vault instead.",
                12.0,
                FontWeight::Regular,
                tokens.text_muted,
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
        .ellipsis()]
    }

    fn share_button(&self) -> Element {
        let id = format!("terminal-card-handover-toggle:{}", self.card.id);
        CardButton::new(
            &id,
            if self.handover_open {
                "Hide share"
            } else {
                "Share key…"
            },
            self.action(TerminalCardAction::ToggleHandOver),
        )
        .variant(ButtonVariant::Ghost)
        .icon(IconKind::KeyRound)
        .enabled(!self.busy)
        .build(self.ctx)
    }

    fn start_button(&self) -> Element {
        let id = format!("terminal-card-start:{}", self.card.id);
        let (text, variant, icon) = if matches!(self.card.state, TerminalCardStatus::Ready) {
            ("Start", ButtonVariant::Primary, IconKind::Play)
        } else {
            ("Start again", ButtonVariant::Secondary, IconKind::Refresh)
        };
        CardButton::new(&id, text, self.action(TerminalCardAction::Start))
            .variant(variant)
            .icon(icon)
            .enabled(!self.busy)
            .build(self.ctx)
    }

    fn done_button(&self) -> Element {
        let id = format!("terminal-card-done:{}", self.card.id);
        CardButton::new(&id, "Done", self.action(TerminalCardAction::Done))
            .variant(ButtonVariant::Primary)
            .icon(IconKind::Check)
            .enabled(!self.busy)
            .build(self.ctx)
    }

    fn footer_right(&self) -> Vec<Element> {
        let ctx = self.ctx;
        let id = &self.card.id;
        let end_id = format!("terminal-card-end:{id}");
        let dismiss_id = format!("terminal-card-dismiss:{id}");
        let dismiss = || {
            CardButton::new(
                &dismiss_id,
                "Dismiss",
                self.action(TerminalCardAction::Dismiss),
            )
            .variant(ButtonVariant::Ghost)
            .enabled(!self.busy)
            .build(ctx)
        };

        match &self.card.state {
            TerminalCardStatus::Ready => vec![dismiss(), self.start_button()],
            TerminalCardStatus::Connecting => vec![dismiss()],
            TerminalCardStatus::Live { .. } | TerminalCardStatus::Reconnecting { .. } => vec![
                self.share_button(),
                CardButton::new(&end_id, "End", self.action(TerminalCardAction::End))
                    .variant(ButtonVariant::Secondary)
                    .icon(IconKind::Square)
                    .enabled(!self.busy)
                    .build(ctx),
                self.done_button(),
            ],
            TerminalCardStatus::Ended { .. } | TerminalCardStatus::Unknown => vec![
                self.share_button(),
                self.start_button(),
                self.done_button(),
            ],
        }
    }
}
