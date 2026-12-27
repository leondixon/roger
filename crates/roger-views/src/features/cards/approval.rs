use super::head::{artifacts_footer, request_head};
use super::note::note_composer;
use crate::features::composer::Composer;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, ApprovalField, Border, CardsAction, Color, CursorKind, Edges, FontKind, FontWeight,
    IconKind, RichText, Role, SpanChip, SubmitKey, TextAlign, TextSpan, TextStyle, UiAction,
    UiCommand,
};
use roger_kit::{
    button_with_kbd, divider, hstack, label, menu, mono_line, paragraph, popover, scroll_area,
    spacer, text_field, ButtonVariant, FieldProps, MenuItem,
};
use roger_layout::{Align, Element, LayoutStyle, Placement};
use roger_protocol::{ApprovalRequestRecord, SlackChannel, SlackCommand};
use roger_state::features::cards::approval::{
    approval_reject_draft, approval_revise_draft, APPROVAL_REASON, APPROVAL_REVISION,
    APPROVAL_SEARCH,
};
use roger_state::features::cards::{approval_field, ApprovalForm};
use roger_state::logic::integrations::slack::{
    conversation_name, describe_dm_access, describe_post, group_channels, pinged_names, read_people,
};
use roger_state::logic::integrations::slack_mrkdwn::{
    parse_slack_mrkdwn, SlackBlock, SlackBlockKind, SlackInline, SlackMark,
};
use roger_state::DeckCard;
use std::ops::RangeInclusive;

const DESTINATIONS: &str = "appr-destinations";
const STATUSES: [&str; 6] = [
    "Backlog",
    "Todo",
    "In Progress",
    "In Review",
    "Done",
    "Canceled",
];
const PRIORITIES: [&str; 5] = ["Urgent", "High", "Medium", "Low", "None"];

struct Card<'a> {
    ctx: &'a RenderCtx<'a>,
    approval: &'a ApprovalRequestRecord,
    form: ApprovalForm<'a>,
    busy: bool,
}

struct Field<'a> {
    name: &'a str,
    value: &'a str,
    label: &'a str,
    placeholder: &'a str,
    lines: RangeInclusive<usize>,
    submit: Option<UiAction>,
}

fn disabled(element: Element) -> Element {
    element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
}

impl Card<'_> {
    fn id(&self) -> String {
        self.approval.id.clone()
    }

    fn button(
        &self,
        test_id: &str,
        text: impl Into<String>,
        variant: ButtonVariant,
        icon: Option<IconKind>,
        kbd: Option<&str>,
        action: UiAction,
    ) -> Element {
        let button = button_with_kbd(
            test_id,
            text,
            variant,
            icon,
            None,
            kbd,
            action,
            self.ctx.is_hovered(test_id),
            self.ctx.is_focused(test_id),
            self.ctx.tokens,
        );
        if self.busy {
            disabled(button)
        } else {
            button
        }
    }

    fn dropdown(
        &self,
        test_id: &str,
        text: impl Into<String>,
        action: UiAction,
    ) -> Element {
        let button = button_with_kbd(
            test_id,
            text,
            ButtonVariant::Secondary,
            None,
            Some(IconKind::ChevronDown),
            None,
            action,
            self.ctx.is_hovered(test_id),
            self.ctx.is_focused(test_id),
            self.ctx.tokens,
        );
        if self.busy {
            disabled(button)
        } else {
            button
        }
    }

    fn muted(&self, text: impl Into<String>, size: f32) -> Element {
        paragraph(text, size, self.ctx.tokens.text_muted, 1.45)
    }

    fn body_text(&self, text: impl Into<String>) -> Element {
        paragraph(text, 13.0, self.ctx.tokens.text_primary, 1.45)
    }

    fn field(&self, field: Field<'_>) -> Element {
        let tokens = self.ctx.tokens;
        let id = approval_field(&self.approval.id, field.name);
        let multiline = *field.lines.end() > 1;
        let submit_key = if field.submit.is_some() {
            SubmitKey::Enter
        } else {
            SubmitKey::CmdEnter
        };
        let editor = text_field(
            self.ctx.ui,
            &id,
            FieldProps {
                value: Some(field.value),
                placeholder: field.placeholder,
                size: 13.0,
                lines: field.lines,
                submit_key,
                on_submit: field.submit,
                ..FieldProps::default()
            },
            tokens,
        )
        .with_label(field.label);
        let border = if self.ctx.ui.is_focused(&id) {
            tokens.accent_border
        } else {
            Color::TRANSPARENT
        };
        let mut style = LayoutStyle::row()
            .w_full()
            .px(if multiline { 14.0 } else { 9.0 })
            .py(if multiline { 12.0 } else { 6.0 })
            .shrink(0.0);
        if multiline {
            style = style.min_h(180.0);
        }
        Element::row(Role::Region)
            .with_style(style)
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, border))
            .with_radius(7.0)
            .child(editor)
    }

    fn revert_chip(&self, field: ApprovalField, what: &str) -> Option<Element> {
        if !self.form.edited.contains(&field) {
            return None;
        }
        let test_id = format!("appr-revert-{}", what.replace(' ', "-"));
        let revert = self
            .button(
                &test_id,
                "Revert",
                ButtonVariant::Ghost,
                Some(IconKind::RotateCcw),
                None,
                CardsAction::RevertApprovalField {
                    approval_id: self.id(),
                    field,
                }
                .into(),
            )
            .with_label(format!("Revert {what} to the agent's original"));
        Some(
            hstack(4.0)
                .child(label(
                    "Edited ·",
                    11.0,
                    FontWeight::Medium,
                    self.ctx.tokens.accent_text,
                ))
                .child(revert),
        )
    }

    fn label_row(&self, text: &str, field: ApprovalField, what: &str) -> Element {
        let row = hstack(8.0).child(label(
            text,
            11.5,
            FontWeight::Medium,
            self.ctx.tokens.text_muted,
        ));
        match self.revert_chip(field, what) {
            Some(chip) => row.child(chip),
            None => row,
        }
    }

    fn shows_source(&self) -> bool {
        self.ctx
            .state
            .approval_draft(&self.approval.id)
            .is_some_and(|draft| draft.shows_source)
    }

    fn header(&self) -> Element {
        let tokens = self.ctx.tokens;
        let (source_icon, source_text) = if self.approval.source == "slack" {
            (IconKind::Hash, "Slack")
        } else {
            (IconKind::Ticket, "Linear")
        };
        let source_pill = Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .h(20.0)
                    .px(7.0)
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface_hover)
            .with_radius(999.0)
            .child(Element::icon(source_icon, tokens.text_secondary, 11.0))
            .child(label(
                source_text,
                11.0,
                FontWeight::Medium,
                tokens.text_secondary,
            ));
        let action_pill = Element::row(Role::Badge)
            .with_style(
                LayoutStyle::row()
                    .h(20.0)
                    .px(7.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface_hover)
            .with_radius(999.0)
            .child(mono_line(
                self.approval.action.as_str(),
                10.5,
                tokens.text_secondary,
            ));
        let row = hstack(6.0)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(source_pill)
            .child(action_pill);
        if !self.form.is_post {
            return row;
        }
        let shown = self.shows_source();
        let tab = |test_id: &str, text: &str, source: bool| {
            let active = shown == source;
            let hovered = self.ctx.is_hovered(test_id);
            Element::row(Role::Tab)
                .with_test_id(test_id)
                .with_label(text)
                .with_selected(active)
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_action(
                    CardsAction::ShowSlackSource {
                        approval_id: self.id(),
                        source,
                    }
                    .into(),
                )
                .with_style(
                    LayoutStyle::row()
                        .h(22.0)
                        .px(9.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if active {
                    tokens.bg_elevated
                } else if hovered {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_radius(4.0)
                .child(label(
                    text,
                    11.0,
                    if active {
                        FontWeight::Medium
                    } else {
                        FontWeight::Regular
                    },
                    if active {
                        tokens.text_strong
                    } else {
                        tokens.text_muted
                    },
                ))
        };
        row.child(spacer()).child(
            Element::row(Role::TabList)
                .with_label("Message view")
                .with_style(
                    LayoutStyle::row()
                        .p(2.0)
                        .gap(2.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface)
                .with_radius(6.0)
                .arrow_navigation(true)
                .child(tab("appr-view-formatted", "Formatted", false))
                .child(tab("appr-view-raw", "Raw", true)),
        )
    }

    fn destination_label(&self) -> String {
        match self.form.destination {
            Some(channel) => {
                let recipient = serde_json::json!({
                    "recipient": { "label": channel.name, "kind": channel.kind }
                });
                describe_post(&recipient).to
            }
            None => describe_post(&self.approval.payload).to,
        }
    }

    fn envelope_row(&self, name: &str, value: Element) -> Element {
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_h(34.0)
                    .gap(10.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(
                label(name, 13.0, FontWeight::Regular, self.ctx.tokens.text_muted)
                    .with_style(LayoutStyle::default().w(36.0).shrink(0.0)),
            )
            .child(value)
    }

    fn envelope(&self) -> Element {
        let tokens = self.ctx.tokens;
        let post = describe_post(&self.approval.payload);
        let mut envelope = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().px(14.0).shrink(0.0));
        if let Some(from) = post.from {
            let from = label(from.clone(), 13.0, FontWeight::Regular, tokens.text_primary)
                .with_test_id("appr-from")
                .with_label(from);
            envelope = envelope
                .child(self.envelope_row("From", from))
                .child(divider(tokens));
        }
        let to = self.destination_label();
        let hovered = !self.busy
            && (self.ctx.is_hovered("appr-destination")
                || self.ctx.ui.popovers.is_open(DESTINATIONS));
        let mut trigger = Element::row(Role::Button)
            .with_test_id("appr-destination")
            .with_label(format!("Change destination, currently {to}"))
            .with_action(
                CardsAction::OpenDestinations {
                    approval_id: self.id(),
                    popover: DESTINATIONS.to_string(),
                    anchor: "appr-destination".to_string(),
                }
                .into(),
            )
            .with_disabled(self.busy)
            .with_focusable(!self.busy)
            .with_cursor(if self.busy {
                CursorKind::Default
            } else {
                CursorKind::Pointer
            })
            .with_style(
                LayoutStyle::row()
                    .px(6.0)
                    .py(3.0)
                    .margin(Edges::new(0.0, 0.0, 0.0, -6.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            })
            .with_radius(tokens.radius_sm)
            .child(label(to, 13.0, FontWeight::Regular, tokens.text_primary))
            .child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 11.0));
        if self.busy {
            trigger = trigger.with_effects(0.5, 0.0, 0.0);
        }
        let mut value = hstack(6.0)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(6.0)
                    .align(Align::Center),
            )
            .child(trigger);
        if post.is_reply {
            let how = if self.form.destination.is_some() {
                "Sends as a new message"
            } else {
                "Reply in thread"
            };
            value = value.child(
                label(
                    format!("· {how}"),
                    13.0,
                    FontWeight::Regular,
                    tokens.text_muted,
                )
                .with_test_id("appr-reply")
                .with_label(how),
            );
        }
        if let Some(chip) = self.revert_chip(ApprovalField::Destination, "destination") {
            value = value.child(spacer()).child(chip);
        }
        envelope
            .child(self.envelope_row("To", value))
            .child(divider(tokens))
    }

    fn push_slack_spans(
        &self,
        inlines: &[SlackInline],
        base: &TextStyle,
        bold: bool,
        italic: bool,
        strike: bool,
        out: &mut Vec<TextSpan>,
    ) {
        let tokens = self.ctx.tokens;
        for inline in inlines {
            match inline {
                SlackInline::Text(text) => {
                    let mut span = TextSpan::new(text.clone(), base);
                    if bold {
                        span.weight = FontWeight::SemiBold;
                    }
                    span.italic = italic;
                    span.strike = strike;
                    out.push(span);
                }
                SlackInline::Code(code) => {
                    let mut span = TextSpan::new(code.clone(), base);
                    span.font = FontKind::Mono;
                    span.size = 12.0;
                    span.chip = Some(SpanChip {
                        fill: tokens.bg_surface_hover,
                        border: None,
                        radius: 4.0,
                        pad_x: 3.0,
                    });
                    out.push(span);
                }
                SlackInline::Styled { mark, children } => {
                    self.push_slack_spans(
                        children,
                        base,
                        bold || *mark == SlackMark::Bold,
                        italic || *mark == SlackMark::Italic,
                        strike || *mark == SlackMark::Strike,
                        out,
                    );
                }
                SlackInline::Link { shown, .. } => {
                    let mut span = TextSpan::new(shown.clone(), base);
                    span.color = tokens.accent_text;
                    if bold {
                        span.weight = FontWeight::SemiBold;
                    }
                    span.italic = italic;
                    span.strike = strike;
                    out.push(span);
                }
                SlackInline::Mention { shown, .. } => {
                    let mut span = TextSpan::new(shown.clone(), base);
                    span.color = tokens.accent_text;
                    span.chip = Some(SpanChip {
                        fill: tokens.accent_soft,
                        border: None,
                        radius: 4.0,
                        pad_x: 3.0,
                    });
                    out.push(span);
                }
            }
        }
    }

    fn slack_block(&self, block: &SlackBlock) -> Element {
        let tokens = self.ctx.tokens;
        let base = TextStyle {
            font: FontKind::Sans,
            size: 14.0,
            weight: FontWeight::Regular,
            line_height: 1.55,
            color: tokens.text_primary,
            align: TextAlign::Left,
            wrap: true,
        };
        if block.kind == SlackBlockKind::Code {
            return Element::column(Role::CodeBlock)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .margin(Edges::xy(0.0, 4.0))
                        .padding(Edges::xy(10.0, 8.0))
                        .shrink(0.0),
                )
                .with_background(tokens.bg_surface_hover)
                .with_radius(8.0)
                .child(Element::text(
                    block.shown_text(),
                    TextStyle {
                        font: FontKind::Mono,
                        size: 12.0,
                        weight: FontWeight::Regular,
                        line_height: 1.5,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                ));
        }
        let mut spans = Vec::new();
        self.push_slack_spans(&block.inlines, &base, false, false, false, &mut spans);
        let blank = spans.is_empty() || spans.iter().all(|s| s.text.is_empty());
        if blank {
            return Element::container(Role::Region)
                .with_style(LayoutStyle::default().w_full().h(14.0 * 1.55).shrink(0.0));
        }
        let rich = Element::rich_text(RichText::new(&base, spans));
        match block.kind {
            SlackBlockKind::Quote => Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().gap(9.0).shrink(0.0))
                .child(
                    Element::container(Role::Region)
                        .with_style(LayoutStyle::default().w(3.0).shrink(0.0))
                        .with_background(tokens.border_medium)
                        .with_radius(999.0),
                )
                .child(rich.with_style(LayoutStyle::default().grow(1.0).min_w(0.0))),
            SlackBlockKind::List => Element::row(Role::Region)
                .with_style(LayoutStyle::row().w_full().shrink(0.0))
                .child(rich.with_style(LayoutStyle::default().grow(1.0).min_w(0.0))),
            SlackBlockKind::Line | SlackBlockKind::Code => rich,
        }
    }

    fn message(&self) -> Element {
        if self.shows_source() {
            return Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().p(10.0).shrink(0.0))
                .child(self.field(Field {
                    name: "text",
                    value: self.form.text,
                    label: "Message text",
                    placeholder: "Message text",
                    lines: 3..=10,
                    submit: None,
                }));
        }
        let people = read_people(&self.approval.payload["mentions"]);
        let blocks = parse_slack_mrkdwn(self.form.text, &people);
        let mut col = Element::column(Role::Button)
            .with_test_id("appr-preview")
            .with_label("Edit message text")
            .with_value(self.form.text.to_string())
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .min_h(180.0)
                    .padding(Edges::xy(14.0, 12.0))
                    .gap(0.0)
                    .shrink(0.0),
            )
            .with_action(
                CardsAction::ShowSlackSource {
                    approval_id: self.id(),
                    source: true,
                }
                .into(),
            )
            .with_disabled(self.busy)
            .with_focusable(!self.busy)
            .with_cursor(if self.busy {
                CursorKind::Default
            } else {
                CursorKind::Text
            })
            .with_tooltip("Edit the message");
        for block in &blocks {
            col = col.child(self.slack_block(block));
        }
        col
    }

    fn unconfirmed(&self, id: &str) -> Element {
        let tokens = self.ctx.tokens;
        let warning = format!(
            "Roger couldn't confirm who receives this. Check the ID {id} before approving."
        );
        Element::row(Role::Alert)
            .with_test_id("appr-unconfirmed")
            .with_label(warning.clone())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(10.0)
                    .py(8.0)
                    .gap(8.0)
                    .shrink(0.0),
            )
            .with_background(tokens.warning.with_alpha(0.12))
            .with_border(Border::new(1.0, tokens.warning.with_alpha(0.5)))
            .with_radius(8.0)
            .child(Element::icon(IconKind::AlertTriangle, tokens.warning, 13.0))
            .child(paragraph(warning, 12.0, tokens.text_primary, 1.4))
    }

    fn slack_post(&self, mut body: Element) -> Element {
        let tokens = self.ctx.tokens;
        let post = describe_post(&self.approval.payload);
        if let Some(id) = post
            .unconfirmed_id
            .filter(|_| self.form.destination.is_none())
        {
            body = body.child(self.unconfirmed(&id));
        }
        let people = read_people(&self.approval.payload["mentions"]);
        let pinged = pinged_names(self.form.text, &people);
        let revert = self.revert_chip(ApprovalField::Text, "message text");
        let text_edited = self.form.edited.contains(&ApprovalField::Text);
        let bg = if text_edited {
            Color::rgba(
                (tokens.bg_elevated.r + tokens.accent_color.r * 0.12).min(1.0),
                (tokens.bg_elevated.g + tokens.accent_color.g * 0.12).min(1.0),
                (tokens.bg_elevated.b + tokens.accent_color.b * 0.12).min(1.0),
                1.0,
            )
        } else {
            tokens.bg_elevated
        };
        let mut letter = Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0).clip())
            .with_background(bg)
            .with_radius(tokens.radius_lg)
            .child(self.envelope())
            .child(self.message());
        if !pinged.is_empty() || revert.is_some() {
            let mut foot = Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .padding(Edges::xy(14.0, 6.0))
                        .gap(8.0)
                        .align(Align::Center)
                        .shrink(0.0),
                );
            if !pinged.is_empty() {
                let notifies = format!("Notifies {}", pinged.join(", "));
                foot = foot.child(
                    label(
                        notifies.clone(),
                        11.0,
                        FontWeight::Regular,
                        self.ctx.tokens.text_muted,
                    )
                    .with_test_id("appr-notifies")
                    .with_label(notifies),
                );
            }
            if let Some(chip) = revert {
                foot = foot.child(spacer()).child(chip);
            }
            letter = letter.child(divider(tokens)).child(foot);
        }
        body.child(letter)
    }

    fn choice(
        &self,
        field: ApprovalField,
        what: &str,
        value: &str,
        options: &[&str],
    ) -> (Element, Option<Element>) {
        let name = what.to_lowercase();
        let button_id = format!("appr-{name}");
        let menu_id = format!("appr-{name}-menu");
        let shown = if value.is_empty() {
            "(unchanged)"
        } else {
            value
        };
        let trigger = self
            .dropdown(
                &button_id,
                shown,
                UiAction::Ui(UiCommand::TogglePopover {
                    id: menu_id.clone(),
                    anchor: AnchorTo::Node(button_id.clone()),
                }),
            )
            .with_label(format!("{what}: {shown}"));
        let extra = Some(value).filter(|value| !value.is_empty() && !options.contains(value));
        let items = std::iter::once("")
            .chain(options.iter().copied())
            .chain(extra)
            .enumerate()
            .map(|(index, option)| {
                let text = if option.is_empty() {
                    "(unchanged)"
                } else {
                    option
                };
                MenuItem::new(
                    format!("appr-{name}-{index}"),
                    text,
                    CardsAction::SetApprovalChoice {
                        approval_id: self.id(),
                        field,
                        value: option.to_string(),
                    }
                    .into(),
                )
                .checked(option == value)
            })
            .collect();
        let column = Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(4.0).shrink(0.0))
            .child(self.label_row(what, field, &name))
            .child(hstack(0.0).child(trigger));
        let list = menu(
            self.ctx.ui,
            &menu_id,
            Placement::default(),
            items,
            self.ctx.tokens,
        );
        (column, list)
    }

    fn linear(&self, mut body: Element) -> Element {
        let payload = &self.approval.payload;
        let issue = ["issue_id", "id"]
            .iter()
            .find_map(|key| payload.get(*key)?.as_str());
        if let Some(issue) = issue {
            body = body.child(
                hstack(6.0).child(self.muted("Issue:", 11.5)).child(
                    Element::row(Role::Badge)
                        .with_test_id("appr-issue")
                        .with_label(issue)
                        .with_style(
                            LayoutStyle::row()
                                .padding(Edges::xy(6.0, 2.0))
                                .align(Align::Center)
                                .shrink(0.0),
                        )
                        .with_background(self.ctx.tokens.bg_surface_hover)
                        .with_radius(4.0)
                        .child(mono_line(issue, 11.5, self.ctx.tokens.text_primary)),
                ),
            );
        }
        if self.form.is_comment {
            body = body
                .child(self.label_row("Comment body", ApprovalField::Body, "comment body"))
                .child(self.field(Field {
                    name: "body",
                    value: self.form.body,
                    label: "Comment body",
                    placeholder: "Comment body",
                    lines: 3..=10,
                    submit: None,
                }));
        }
        if !self.form.is_update {
            return body;
        }
        let (status, status_menu) = self.choice(
            ApprovalField::Status,
            "Status",
            &self.form.status,
            &STATUSES,
        );
        let (priority, priority_menu) = self.choice(
            ApprovalField::Priority,
            "Priority",
            &self.form.priority,
            &PRIORITIES,
        );
        body = body.child(
            hstack(16.0)
                .with_style(LayoutStyle::row().gap(16.0).shrink(0.0))
                .child(status)
                .child(priority),
        );
        for list in [status_menu, priority_menu].into_iter().flatten() {
            body = body.child(list);
        }
        if payload.get("title").is_some() {
            body = body
                .child(self.label_row("Title", ApprovalField::Title, "title"))
                .child(self.field(Field {
                    name: "title",
                    value: self.form.title,
                    label: "Title",
                    placeholder: "Title",
                    lines: 1..=1,
                    submit: None,
                }));
        }
        body
    }

    fn pick(&self, channel: &SlackChannel) -> UiAction {
        CardsAction::PickDestination {
            approval_id: self.id(),
            popover: DESTINATIONS.to_string(),
            channel: Box::new(channel.clone()),
        }
        .into()
    }

    fn destination_row(&self, channel: &SlackChannel, selected: &str) -> Element {
        let tokens = self.ctx.tokens;
        let test_id = format!("appr-channel-{}", channel.id);
        let chosen = channel.id == selected || channel.user_id.as_deref() == Some(selected);
        let name = conversation_name(&channel.name, channel.kind);
        let mut row = Element::row(Role::ListItem)
            .with_test_id(test_id.clone())
            .with_label(name.clone())
            .with_selected(chosen)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .px(8.0)
                    .py(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_sm)
            .with_action(self.pick(channel))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .child(label(name, 12.5, FontWeight::Regular, tokens.text_primary));
        if self.ctx.is_hovered(&test_id) {
            row = row.with_background(tokens.bg_surface_hover);
        } else if chosen {
            row = row.with_background(tokens.bg_selected);
        }
        row
    }

    fn destination_panel(&self) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let search_id = approval_field(&self.approval.id, APPROVAL_SEARCH);
        let query = ctx.state.field_text(&search_id);
        let wanted = query.trim().trim_start_matches(['#', '@']).to_lowercase();
        let selected = self
            .form
            .destination
            .map(|channel| channel.id.as_str())
            .or_else(|| self.approval.payload["channel"].as_str())
            .unwrap_or_default();
        let groups: Vec<_> = group_channels(&ctx.state.features.slack.channels)
            .into_iter()
            .map(|group| {
                let matching: Vec<_> = group
                    .channels
                    .into_iter()
                    .filter(|channel| channel.name.to_lowercase().contains(&wanted))
                    .collect();
                (group.label, matching)
            })
            .filter(|(_, matching)| !matching.is_empty())
            .collect();
        let first = groups.first().and_then(|(_, matching)| matching.first());
        let search = self.field(Field {
            name: APPROVAL_SEARCH,
            value: query,
            label: "Search Slack conversations",
            placeholder: "Search channels and people",
            lines: 1..=1,
            submit: first.map(|channel| self.pick(channel)),
        });
        let mut panel = Element::column(Role::Dialog)
            .with_label("Choose where to post")
            .with_style(LayoutStyle::column().w(280.0).p(8.0).gap(6.0))
            .child(search);
        let command = SlackCommand::Channels {};
        if ctx.state.is_loading(command.clone()) {
            panel = panel.child(
                Element::row(Role::Status)
                    .with_style(LayoutStyle::row().gap(6.0).align(Align::Center).shrink(0.0))
                    .child(Element::icon(IconKind::Loader2, tokens.text_muted, 12.0))
                    .child(self.muted("Loading your conversations", 12.0)),
            );
        } else if let Some(error) = ctx.state.load_error(command) {
            panel = panel
                .child(paragraph(error, 12.0, tokens.danger, 1.4))
                .child(hstack(0.0).child(self.button(
                    "appr-destinations-retry",
                    "Retry",
                    ButtonVariant::Ghost,
                    None,
                    None,
                    UiAction::run(SlackCommand::Channels {}),
                )));
        } else if groups.is_empty() {
            panel = panel.child(self.muted("No conversations match", 12.0));
        }
        let mut list = scroll_area(ctx.ui, "appr-destination-list", tokens)
            .with_role(Role::List)
            .with_label("Slack conversations")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .max_h(240.0)
                    .min_h(0.0)
                    .clip(),
            );
        for (group, matching) in groups {
            list = list.child(
                label(group, 10.5, FontWeight::SemiBold, tokens.text_muted)
                    .with_style(LayoutStyle::default().padding(Edges::xy(6.0, 4.0))),
            );
            for channel in matching {
                list = list.child(self.destination_row(channel, selected));
            }
        }
        panel.child(list.arrow_navigation(false))
    }

    fn reason(&self) -> Element {
        let id = approval_field(&self.approval.id, APPROVAL_REASON);
        let draft = approval_reject_draft(&self.approval.id);
        let props = Composer {
            field: &id,
            draft: &draft,
            value: self.ctx.state.field_text(&id),
            placeholder: "Tell the agent why… (⏎ confirm · Esc cancel)",
            lines: 1..=6,
            submit: CardsAction::RejectRequest(self.id()).into(),
            send_label: "Confirm rejection",
            stop: None,
            catch_all: false,
        };
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().gap(4.0).shrink(0.0))
            .child(self.muted("Rejection reason (optional)", 11.5))
            .child(note_composer(self.ctx, &props, false))
    }

    fn revision(&self) -> Element {
        let id = approval_field(&self.approval.id, APPROVAL_REVISION);
        let draft = approval_revise_draft(&self.approval.id);
        let props = Composer {
            field: &id,
            draft: &draft,
            value: self.ctx.state.field_text(&id),
            placeholder: "Ask for changes to this message… (optional)",
            lines: 1..=6,
            submit: CardsAction::SendBackSlackPost(self.id()).into(),
            send_label: "Ask for changes",
            stop: None,
            catch_all: false,
        };
        note_composer(self.ctx, &props, true)
    }

    fn rejecting_toggle(&self, rejecting: bool) -> UiAction {
        CardsAction::SetRejecting {
            approval_id: self.id(),
            rejecting,
        }
        .into()
    }

    fn actions(&self, rejecting: bool) -> Element {
        let mut row = Element::row(Role::Region)
            .with_test_id("appr-actions")
            .with_label("Approval actions")
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(8.0)
                    .align(Align::Center)
                    .shrink(0.0),
            );
        if rejecting {
            let reason_draft = approval_reject_draft(&self.approval.id);
            let reason_uploading = self
                .ctx
                .state
                .features
                .composer
                .extras
                .get(&reason_draft)
                .is_some_and(|extras| {
                    extras
                        .attachments
                        .iter()
                        .any(|file| matches!(file.state, roger_state::features::composer::UploadState::Uploading))
                });
            let mut confirm = self.button(
                "appr-confirm-reject",
                "Confirm reject",
                ButtonVariant::Danger,
                Some(IconKind::X),
                None,
                CardsAction::RejectRequest(self.id()).into(),
            );
            if reason_uploading {
                confirm = confirm.with_disabled(true).with_effects(0.5, 0.0, 0.0);
            }
            row = row.child(confirm).child(self.button(
                "appr-cancel-reject",
                "Cancel",
                ButtonVariant::Ghost,
                None,
                None,
                self.rejecting_toggle(false),
            ));
        } else {
            let approve = if self.form.is_dm_access {
                "Allow for this agent"
            } else if self.form.edited.is_empty() {
                "Approve once"
            } else {
                "Approve edited · once"
            };
            row = row
                .child(self.button(
                    "appr-approve",
                    approve,
                    ButtonVariant::Primary,
                    Some(IconKind::Check),
                    Some("↵"),
                    CardsAction::ApproveRequest(self.id()).into(),
                ))
                .child(self.button(
                    "appr-reject",
                    "Reject",
                    ButtonVariant::Secondary,
                    Some(IconKind::X),
                    Some("⎋"),
                    self.rejecting_toggle(true),
                ));
        }
        let count = self.form.edited.len();
        let hint = if count > 0 {
            let fields = if count == 1 { "field" } else { "fields" };
            format!("{count} {fields} edited — your changes will be sent")
        } else if rejecting {
            return row;
        } else if self.form.is_dm_access {
            "Remembered for this agent.".to_string()
        } else {
            "Runs this one action. Nothing is saved for next time.".to_string()
        };
        row.child(
            label(
                hint.clone(),
                11.0,
                FontWeight::Regular,
                self.ctx.tokens.text_muted,
            )
            .with_test_id("appr-hint")
            .with_label(hint),
        )
    }

    fn payload(&self, body: Element) -> Element {
        let tokens = self.ctx.tokens;
        let json = self
            .ctx
            .state
            .approval_draft(&self.approval.id)
            .and_then(|draft| draft.payload_json.as_deref());
        let chevron = if json.is_some() {
            IconKind::ChevronDown
        } else {
            IconKind::ChevronRight
        };
        let toggle = button_with_kbd(
            "appr-payload",
            "Payload JSON",
            ButtonVariant::Ghost,
            Some(chevron),
            None,
            None,
            CardsAction::TogglePayload(self.id()).into(),
            self.ctx.is_hovered("appr-payload"),
            self.ctx.is_focused("appr-payload"),
            tokens,
        );
        let body = body.child(hstack(0.0).child(toggle));
        let Some(json) = json else {
            return body;
        };
        body.child(
            Element::column(Role::Region)
                .with_test_id("appr-payload-json")
                .with_value(json.to_string())
                .with_style(LayoutStyle::column().w_full().p(10.0).shrink(0.0).clip())
                .with_background(tokens.bg_surface_hover)
                .with_radius(8.0)
                .child(Element::text(
                    json,
                    TextStyle {
                        font: FontKind::Mono,
                        size: 11.5,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.text_primary,
                        align: TextAlign::Left,
                        wrap: true,
                    },
                )),
        )
    }
}

pub fn build_approval_card<'a>(
    ctx: &'a RenderCtx<'a>,
    base: Element,
    deck_card: &DeckCard,
    active_idx: usize,
    total: usize,
) -> Element {
    let tokens = ctx.tokens;
    let approval = deck_card
        .id
        .strip_prefix("approval:")
        .and_then(|id| ctx.state.waiting_approvals().find(|a| a.id == id));
    let Some(approval) = approval else {
        return base;
    };
    let card = Card {
        ctx,
        approval,
        form: ctx.state.approval_form(approval),
        busy: ctx.state.is_answering_approval(&approval.id),
    };
    let task = ctx.state.task_by_id(&deck_card.task_id);
    let rejecting = ctx
        .state
        .approval_draft(&approval.id)
        .is_some_and(|draft| draft.rejecting);

    let mut body = scroll_area(ctx.ui, "appr-body", tokens)
        .with_label(format!("Approval request: {}", approval.summary))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(1.0)
                .min_h(0.0)
                .px(22.0)
                .py(18.0)
                .gap(12.0)
                .clip(),
        )
        .child(card.header());
    if !card.form.is_post {
        body = body.child(
            paragraph(approval.summary.as_str(), 15.0, tokens.text_strong, 1.4)
                .with_test_id("appr-summary")
                .with_label(approval.summary.as_str()),
        );
    }
    if card.form.is_dm_access {
        body = body
            .child(card.body_text(describe_dm_access(&approval.payload)))
            .child(card.body_text(
                "Allowing lets this agent read all your DMs and group DMs from now on. Other agents still have to ask.",
            ));
    }
    if card.form.is_post {
        body = card.slack_post(body);
    }
    if card.form.is_comment || card.form.is_update {
        body = card.linear(body);
    }
    if rejecting {
        body = body.child(card.reason());
    } else if card.form.is_post {
        body = body.child(card.revision());
    }
    body = body.child(card.actions(rejecting));
    body = card.payload(body);
    if card.form.is_post {
        let picker = popover(ctx.ui, DESTINATIONS, Placement::default(), tokens, || {
            card.destination_panel()
        });
        if let Some(picker) = picker {
            body = body.child(picker);
        }
    }

    let mut element = base
        .child(request_head(
            ctx,
            "Approval",
            task,
            approval.chat_id.as_deref(),
            &approval.summary,
            (active_idx, total),
        ))
        .children(
            task.and_then(|task| crate::features::status_chips::relations_strip(ctx, task, false)),
        )
        .child(divider(tokens))
        .child(body);
    if let Some(footer) = task.and_then(|task| artifacts_footer(ctx, task)) {
        element = element.child(divider(tokens)).child(footer);
    }

    // why: Escape rejects only from inside the card and never from a field being typed in.
    let focused = ctx.ui.focus.focused_test_id.as_deref().unwrap_or_default();
    let in_reason = rejecting && focused == approval_field(&approval.id, APPROVAL_REASON);
    if focused.starts_with("appr-") || in_reason {
        element = element.on_escape(card.rejecting_toggle(!rejecting));
    }
    element
}
