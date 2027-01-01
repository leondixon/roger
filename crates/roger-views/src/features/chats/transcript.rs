use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, ChatsAction, Color, DocumentsAction, Edges, FontKind, FontWeight, IconKind,
    MdEvent, NativeAction, ObjectFit, Role, Selectable, ShellAction, Size, TextAlign, TextSpan,
    TextStyle, UiAction, Wave,
};
use roger_kit::rich::{highlight_text, reference_hover, StatusMarks};
use roger_kit::{
    label, paragraph, rich::MarkdownView, scroll_area, stick_to_end, virtual_list_around,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{format_tool_activity, Attachment, ToolCallRecord};
use roger_state::features::chats::LiveReply;
use roger_state::logic::plan::decision_chat::streaming_body;
use roger_state::logic::integrations::linear_mentions::{
    issue_preview, tokenize_composer_text, RichSegmentKind,
};
use roger_state::DeckCardKind;
use roger_text::md::{MdOptions, ThreadTicket};

pub(crate) const TRANSCRIPT_SIDE: f32 = 18.0;
const GAP: f32 = 14.0;
const THUMBNAIL: Size = Size::new(240.0, 180.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chat,
    Decision,
}

pub struct Entry<'a> {
    pub id: &'a str,
    pub user: bool,
    pub content: &'a str,
    pub attachments: &'a [Attachment],
    pub tool_calls: &'a [ToolCallRecord],
}

pub struct Transcript<'a> {
    pub id: String,
    pub kind: Kind,
    pub task_id: Option<&'a str>,
    pub chat_id: Option<&'a str>,
    pub entries: Vec<Entry<'a>>,
    pub live: Option<&'a LiveReply>,
    pub error: Option<&'a str>,
    pub retry: Option<UiAction>,
    pub empty: Element,
    pub below: Option<&'a dyn Fn(usize) -> Option<Element>>,
    pub live_below: Option<&'a dyn Fn() -> Option<Element>>,
    pub trailing: Option<&'a dyn Fn() -> Option<Element>>,
}

struct Mentions<'a> {
    marks: StatusMarks<'a>,
    tickets: Vec<ThreadTicket>,
}

#[derive(Clone, Copy)]
enum Row<'a> {
    Entry(usize),
    Prompt(&'a str),
    Streaming(&'a LiveReply),
    LiveBelow,
    Working(&'a LiveReply),
    Interrupted,
    Trailing,
    Error(&'a str),
}

fn shown_text(kind: Kind, reply: &LiveReply) -> &str {
    match kind {
        Kind::Chat => &reply.text,
        Kind::Decision => streaming_body(&reply.text),
    }
}

pub fn transcript(ctx: &RenderCtx<'_>, props: Transcript<'_>) -> Element {
    let entry_count = props.entries.len();
    let mut tail: Vec<Row<'_>> = Vec::with_capacity(4);
    if let Some(reply) = props.live {
        tail.extend(reply.prompt.as_deref().map(Row::Prompt));
        let text = shown_text(props.kind, reply);
        if !text.is_empty() {
            tail.push(Row::Streaming(reply));
        }
        if props.live_below.is_some() {
            tail.push(Row::LiveBelow);
        }
        if reply.interrupted {
            tail.push(Row::Interrupted);
        } else if text.is_empty() || props.kind == Kind::Chat {
            tail.push(Row::Working(reply));
        }
    } else if props.live_below.is_some() {
        tail.push(Row::LiveBelow);
    }
    if props.trailing.is_some() {
        tail.push(Row::Trailing);
    }
    let is_empty = entry_count == 0 && tail.is_empty();
    let error = props
        .error
        .filter(|_| {
            props.live.is_none_or(|reply| reply.interrupted) || props.kind == Kind::Chat
        });
    tail.extend(error.map(Row::Error));

    if is_empty {
        let mut area = scroll_area(ctx.ui, &props.id, ctx.tokens)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .min_h(0.0)
                    .justify(Justify::Center)
                    .padding(Edges::xy(TRANSCRIPT_SIDE, GAP))
                    .gap(GAP),
            )
            .child(props.empty);
        if let Some(error) = error {
            area = area.child(error_row(ctx, error, props.retry.clone()));
        }
        return area;
    }

    let pin = match props.live {
        Some(reply) if reply.prompt.is_some() => format!("sending:{}", reply.started_at_ms),
        _ => props
            .entries
            .iter()
            .rev()
            .find(|e| e.user)
            .map_or_else(String::new, |e| e.id.to_string()),
    };
    let count = entry_count + tail.len();
    let marks = crate::features::status_chips::chat_status_marks(ctx);
    let mentions = Mentions {
        marks: &marks,
        tickets: ctx
            .state
            .thread_tickets()
            .into_iter()
            .map(|(key, thread_id)| ThreadTicket { key, thread_id })
            .collect(),
    };
    let focus_row = ctx
        .ui
        .pending_reveal_texts(&props.id)
        .and_then(|texts| find_matching_entry(&props.entries, texts));
    let mut list = virtual_list_around(
        ctx.ui,
        &props.id,
        count,
        180.0,
        focus_row,
        ctx.tokens,
        |index| {
        let row = if index < entry_count {
            Row::Entry(index)
        } else {
            tail[index - entry_count]
        };
        let (user, content) = match row {
            Row::Entry(at) => {
                let entry = &props.entries[at];
                let below = props.below.and_then(|below| below(at));
                (entry.user, message(ctx, &props, entry, below, &mentions))
            }
            Row::Prompt(text) => (true, prompt(ctx, &props, text)),
            Row::Streaming(reply) => (false, streaming(ctx, &props, reply, &mentions)),
            Row::LiveBelow => {
                let content = props
                    .live_below
                    .and_then(|render| render())
                    .map(|el| reply_column("Proposed threads").child(el))
                    .unwrap_or_else(roger_kit::spacer);
                (false, content)
            }
            Row::Working(reply) => (false, working(ctx, reply)),
            Row::Interrupted => (false, interrupted(ctx)),
            Row::Trailing => {
                let content = props
                    .trailing
                    .and_then(|render| render())
                    .map(|el| reply_column("Side chat updates").child(el))
                    .unwrap_or_else(roger_kit::spacer);
                (false, content)
            }
            Row::Error(error) => (false, error_row(ctx, error, props.retry.clone())),
        };
        let top = if index == 0 { GAP } else { GAP * 0.5 };
        let bottom = if index + 1 == count {
            if props.kind == Kind::Chat {
                GAP * 2.0
            } else {
                GAP
            }
        } else {
            GAP * 0.5
        };
        Element::row(Role::ListItem)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .shrink(0.0)
                    .justify(if user {
                        Justify::End
                    } else {
                        Justify::Start
                    })
                    .padding(Edges::new(top, TRANSCRIPT_SIDE, bottom, TRANSCRIPT_SIDE)),
            )
            .child(content)
    });
    list.style.flex_grow = 1.0;
    list.style.min_height = Dim::Px(0.0);
    let region = props.id.clone();
    stick_to_end(list, ctx.ui, pin)
        .with_label("Messages")
        .selection_region(region)
}

fn user_column(kind: Kind, label: &str) -> Element {
    let mut style = LayoutStyle::column()
        .min_w(0.0)
        .shrink(1.0)
        .gap(6.0)
        .align(Align::End);
    style.max_width = Dim::Percent(if kind == Kind::Chat { 85.0 } else { 80.0 });
    Element::column(Role::Region)
        .with_label(label)
        .with_style(style)
}

fn reply_column(label: &str) -> Element {
    Element::column(Role::Region)
        .with_label(label)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .align(Align::Stretch),
        )
}

fn message(
    ctx: &RenderCtx<'_>,
    props: &Transcript<'_>,
    entry: &Entry<'_>,
    below: Option<Element>,
    mentions: &Mentions<'_>,
) -> Element {
    let key = format!("{}-msg-{}", props.id, entry.id);
    if entry.user {
        let name = match props.kind {
            Kind::Chat => "Your message",
            Kind::Decision => "Your question",
        };
        let mut column = user_column(props.kind, name).with_test_id(key.clone());
        if !entry.attachments.is_empty() {
            column = column.child(attachments(ctx, entry.attachments));
        }
        if !entry.content.is_empty() {
            column = column.child(bubble(ctx, props, &key, entry.content));
        }
        return column;
    }
    let name = match props.kind {
        Kind::Chat => "Side chat reply",
        Kind::Decision => "Assistant response",
    };
    let mut column = reply_column(name).with_test_id(key.clone());
    if props.kind == Kind::Decision && !entry.tool_calls.is_empty() {
        column = column.child(lookups(ctx, entry.tool_calls.len()));
    }
    if !entry.content.is_empty() {
        let mut rendered = markdown(
            ctx,
            &key,
            entry.content,
            false,
            props.task_id,
            props.chat_id,
            mentions,
        );
        if let Some(quote) = ctx.state.features.chats.highlighted_quote.as_deref() {
            highlight_text(&mut rendered, &[quote], ctx.tokens.warning.with_alpha(0.24));
        }
        column = column.child(rendered);
    }
    if !entry.attachments.is_empty() {
        column = column.child(attachments(ctx, entry.attachments));
    }
    if let Some(below) = below {
        column = column.child(below);
    }
    column
}

fn prompt(ctx: &RenderCtx<'_>, props: &Transcript<'_>, text: &str) -> Element {
    let key = format!("{}-pending", props.id);
    user_column(props.kind, "Your message")
        .with_test_id(key.clone())
        .child(bubble(ctx, props, &key, text))
}

fn streaming(
    ctx: &RenderCtx<'_>,
    props: &Transcript<'_>,
    reply: &LiveReply,
    mentions: &Mentions<'_>,
) -> Element {
    let key = format!("{}-live", props.id);
    let name = if reply.interrupted {
        "Interrupted reply"
    } else {
        "Streaming reply"
    };
    let mut column = reply_column(name).with_test_id(key.clone());
    if props.kind == Kind::Decision && !reply.tool_calls.is_empty() {
        column = column.child(lookups(ctx, reply.tool_calls.len()));
    }
    let text = shown_text(props.kind, reply);
    column.child(markdown(
        ctx,
        &key,
        text,
        !reply.interrupted,
        props.task_id,
        props.chat_id,
        mentions,
    ))
}

fn markdown(
    ctx: &RenderCtx<'_>,
    key: &str,
    text: &str,
    streaming: bool,
    task_id: Option<&str>,
    chat_id: Option<&str>,
    mentions: &Mentions<'_>,
) -> Element {
    let view = ctx.state.features.documents.view(key);
    let events = |event: MdEvent| {
        Some(
            DocumentsAction::Event {
                document: key.to_string(),
                task_id: task_id.map(str::to_string),
                chat_id: chat_id.map(str::to_string),
                event,
            }
            .into(),
        )
    };
    let tickets: Vec<ThreadTicket> = mentions
        .tickets
        .iter()
        .filter(|ticket| text.contains(&ticket.key))
        .cloned()
        .collect();
    let markdown = MarkdownView {
        options: MdOptions {
            thread_mentions: Some(&tickets),
            ..MdOptions::default()
        },
        statuses: Some(mentions.marks),
        events: Some(&events),
        state: Some(&view),
        size: 13.5,
        line_height: 1.58,
        ..MarkdownView::new(key)
    };
    if streaming {
        markdown.streaming(text, ctx.tokens)
    } else {
        markdown.view(text, ctx.tokens)
    }
}

fn find_matching_entry(entries: &[Entry<'_>], texts: &[String]) -> Option<usize> {
    let tidy = |text: &str| {
        let words: Vec<&str> = text.split_whitespace().collect();
        words.join(" ").to_lowercase()
    };
    fn strip_quote(text: &str) -> &str {
        let trimmed = text.trim();
        let trimmed = trimmed
            .strip_prefix('“')
            .and_then(|rest| rest.strip_suffix('”'))
            .unwrap_or(trimmed);
        trimmed.trim_end_matches('…').trim_end_matches("...").trim()
    }
    let needles: Vec<String> = texts
        .iter()
        .map(|text| tidy(strip_quote(text.trim().lines().next().unwrap_or_default())))
        .filter(|needle| !needle.is_empty())
        .collect();
    needles
        .iter()
        .find_map(|needle| {
            entries
                .iter()
                .position(|entry| !entry.user && tidy(entry.content).contains(needle))
        })
        .or_else(|| {
            needles.iter().find_map(|needle| {
                entries
                    .iter()
                    .position(|entry| tidy(entry.content).contains(needle))
            })
        })
}

fn bubble(ctx: &RenderCtx<'_>, props: &Transcript<'_>, key: &str, text: &str) -> Element {
    let tokens = ctx.tokens;
    let style = TextStyle {
        font: FontKind::Sans,
        size: 14.0,
        weight: FontWeight::Regular,
        line_height: 1.5,
        color: tokens.text_primary,
        align: TextAlign::Left,
        wrap: true,
    };
    let plain = TextSpan::new("", &style);
    let has_ticket_hint = text
        .as_bytes()
        .windows(2)
        .any(|w| w[0] == b'-' && w[1].is_ascii_digit());
    let issues: Vec<_> = if has_ticket_hint {
        ctx.state
            .linear_issues
            .iter()
            .filter(|issue| !issue.identifier.is_empty() && text.contains(&issue.identifier))
            .filter_map(|issue| ctx.state.linear_issue(&issue.identifier))
            .map(|issue| issue_preview(&issue))
            .collect()
    } else {
        Vec::new()
    };
    let spans = tokenize_composer_text(text, &ctx.state.features.chats.skills, &issues)
        .into_iter()
        .map(|segment| {
            let span = TextSpan {
                text: segment.text.to_string(),
                ..plain.clone()
            };
            match segment.kind {
                RichSegmentKind::Plain => span,
                RichSegmentKind::Linear(issue) => TextSpan {
                    font: FontKind::Mono,
                    weight: FontWeight::SemiBold,
                    color: tokens.accent_text,
                    chip: Some(roger_core::SpanChip {
                        fill: tokens.accent_soft,
                        border: None,
                        radius: 6.0,
                        pad_x: 6.0,
                    }),
                    action: issue
                        .url
                        .clone()
                        .map(|url| UiAction::Native(NativeAction::OpenExternal(url))),
                    hover: Some(reference_hover(&issue.code)),
                    ..span
                },
                RichSegmentKind::Skill(_) => TextSpan {
                    color: tokens.accent_text,
                    weight: FontWeight::Medium,
                    ..span
                },
                RichSegmentKind::Quote(_) => {
                    let plan_decision = ctx
                        .state
                        .selected_deck_card()
                        .filter(|card| card.kind == DeckCardKind::Plan)
                        .and_then(|card| card.decision_id);
                    let jump_region = if plan_decision.is_some() {
                        ctx.state
                            .selected_deck_card()
                            .map(|card| super::card_passage_region(&card.id))
                    } else if let Some(source_id) = props.chat_id.and_then(|id| {
                        ctx.state
                            .standalone_chats
                            .iter()
                            .find(|chat| chat.id == id)
                            .and_then(|chat| {
                                chat.context_items
                                    .iter()
                                    .find(|item| item.kind == "quote" && !item.ref_id.is_empty())
                                    .map(|item| item.ref_id.as_str())
                            })
                    }) {
                        Some(super::passage_region(source_id))
                    } else {
                        Some(props.id.clone())
                    };
                    TextSpan {
                        color: tokens.text_secondary,
                        chip: Some(roger_core::SpanChip {
                            fill: tokens.bg_surface_hover,
                            border: None,
                            radius: 5.0,
                            pad_x: 4.0,
                        }),
                        cmd_action: Some(
                            ChatsAction::JumpToQuote {
                                quote: segment.text.to_string(),
                                region: jump_region,
                                decision_id: plan_decision,
                                artifact_id: None,
                                heading: None,
                            }
                            .into(),
                        ),
                        ..span
                    }
                }
                RichSegmentKind::Link(url) => TextSpan {
                    color: tokens.accent_text,
                    underline: true,
                    action: Some(UiAction::Native(NativeAction::OpenExternal(url.clone()))),
                    href: Some(url),
                    ..span
                },
            }
        })
        .collect();
    let mut words_style = LayoutStyle::default().min_w(0.0).shrink(1.0);
    words_style.max_width = Dim::Percent(100.0);
    let words = Element::rich_text(roger_core::RichText::new(&style, spans))
        .with_style(words_style)
        .with_selectable(Selectable {
            key: key.to_string(),
            brk: BlockBreak::Paragraph,
            ..Selectable::default()
        });
    let mut box_style = LayoutStyle::column()
        .min_w(0.0)
        .shrink(1.0)
        .padding(Edges::xy(12.0, 7.0));
    box_style.max_width = Dim::Percent(100.0);
    Element::column(Role::Region)
        .with_style(box_style)
        .with_background(tokens.bg_surface_active)
        .with_radius(12.0)
        .child(words)
}

fn size_label(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    match bytes as f64 {
        b if b < KB => format!("{bytes} B"),
        b if b < KB * KB => format!("{:.1} KB", b / KB),
        b => format!("{:.1} MB", b / (KB * KB)),
    }
}

fn attachments(ctx: &RenderCtx<'_>, all: &[Attachment]) -> Element {
    let tokens = ctx.tokens;
    let chips = all.iter().map(|attachment| {
        let id = format!("attachment-{}", attachment.id);
        if attachment.is_image {
            let mut style = LayoutStyle::default().shrink(0.0);
            style.width = Dim::Px(THUMBNAIL.width);
            style.height = Dim::Px(THUMBNAIL.height);
            return Element::image(attachment.url.clone(), THUMBNAIL, ObjectFit::Cover)
                .with_test_id(id)
                .with_role(Role::Button)
                .with_label(format!("Preview {}", attachment.original_name))
                .with_style(style)
                .with_radius(10.0)
                .with_focusable(true)
                .with_action(
                    ShellAction::OpenLightbox {
                        images: vec![attachment.clone()],
                        index: 0,
                    }
                    .into(),
                );
        }
        let size = size_label(attachment.size);
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(format!("Save {} ({size})", attachment.original_name))
            .with_style(
                LayoutStyle::row()
                    .gap(6.0)
                    .align(Align::Center)
                    .padding(Edges::xy(10.0, 6.0))
                    .min_w(0.0)
                    .max_w_full(),
            )
            .with_background(tokens.bg_surface_active)
            .with_radius(8.0)
            .with_focusable(true)
            .with_action(UiAction::Native(NativeAction::SaveAttachment {
                url: attachment.url.clone(),
                filename: Some(attachment.original_name.clone()),
            }))
            .child(Element::icon(IconKind::Paperclip, tokens.text_primary, 13.0))
            .child(
                label(
                    attachment.original_name.clone(),
                    tokens.size_xs,
                    FontWeight::Regular,
                    tokens.text_primary,
                )
                .ellipsis(),
            )
            .child(label(
                size,
                tokens.size_2xs,
                FontWeight::Regular,
                tokens.text_muted,
            ))
            .child(Element::icon(IconKind::Download, tokens.text_muted, 12.0))
    });
    let mut style = LayoutStyle::row().gap(6.0).min_w(0.0).max_w_full();
    style.grid_columns = if all.len() > 1 { 2 } else { 0 };
    Element::row(Role::Region)
        .with_style(style)
        .children(chips)
}

fn lookups(ctx: &RenderCtx<'_>, count: usize) -> Element {
    let tokens = ctx.tokens;
    let text = if count == 1 {
        "Checked 1 repo lookup".to_string()
    } else {
        format!("Checked {count} repo lookups")
    };
    let pill = Element::row(Role::Region)
        .with_label(text.clone())
        .with_style(
            LayoutStyle::row()
                .gap(5.0)
                .align(Align::Center)
                .padding(Edges::xy(8.0, 2.0)),
        )
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_pill)
        .child(Element::icon(IconKind::FileSearch, tokens.text_muted, 11.0))
        .child(label(
            text,
            tokens.size_2xs,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    Element::row(Role::Region).child(pill)
}

pub(crate) fn typing_dots(ctx: &RenderCtx<'_>, color: Color) -> Element {
    let radians_per_sec = std::f32::consts::TAU / 1.2;
    let mut row = Element::row(Role::Region)
        .with_test_id("chat-typing-dots")
        .with_style(
            LayoutStyle::row()
                .gap(4.0)
                .align(Align::Center)
                .shrink(0.0),
        );
    for step in 0..3 {
        let wave = Wave {
            mid: 0.575,
            swing: 0.425,
            radians_per_sec,
            phase: -(step as f32) * (std::f32::consts::TAU / 6.0),
        };
        let dot = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0))
            .with_background(color)
            .with_radius(2.5);
        row = row.child(ctx.pulsing(dot, wave));
    }
    row
}

pub(crate) fn typing_indicator(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    activity: Option<&str>,
) -> Element {
    let tokens = ctx.tokens;
    let activity = activity.map(str::trim).filter(|text| !text.is_empty());
    if let Some(text) = activity {
        let dots_top = ((tokens.size_xs * 1.45 - 5.0) * 0.5).max(0.0);
        let mut dots = typing_dots(ctx, tokens.text_secondary);
        dots.style = dots.style.margin(Edges::new(dots_top, 0.0, 0.0, 0.0));
        return Element::row(Role::Status)
            .with_test_id(test_id)
            .with_label(text.to_string())
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(8.0)
                    .align(Align::Start)
                    .padding(Edges::xy(0.0, 4.0))
                    .shrink(0.0),
            )
            .child(dots)
            .child(
                paragraph(text, tokens.size_xs, tokens.text_secondary, 1.45)
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
            );
    }
    let pill = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .padding(Edges::xy(10.0, 8.0))
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(12.0)
        .child(typing_dots(ctx, tokens.text_secondary));
    Element::row(Role::Status)
        .with_test_id(test_id)
        .with_label("Thinking…")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .align(Align::Center)
                .padding(Edges::xy(0.0, 2.0))
                .shrink(0.0),
        )
        .child(pill)
}

fn working(ctx: &RenderCtx<'_>, reply: &LiveReply) -> Element {
    let tool = reply.tool_calls.last().map(format_tool_activity);
    let thought = reply.thoughts.last().map(|thought| thought.trim());
    let activity = tool
        .filter(|title| !title.is_empty())
        .or_else(|| {
            thought
                .filter(|thought| !thought.is_empty())
                .map(|text| text.chars().take(100).collect())
        });
    typing_indicator(ctx, "chat-working", activity.as_deref())
}

pub(crate) fn interrupted(ctx: &RenderCtx<'_>) -> Element {
    let text = "Interrupted. This reply was not finished.";
    Element::row(Role::Region)
        .with_test_id("chat-interrupted")
        .with_label(text)
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::xy(0.0, 4.0)),
        )
        .child(
            Element::text(
                text,
                TextStyle {
                    font: FontKind::Sans,
                    size: ctx.tokens.size_xs,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: ctx.tokens.warning,
                    align: TextAlign::Left,
                    wrap: true,
                },
            )
            .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
        )
}

fn error_row(ctx: &RenderCtx<'_>, error: &str, retry: Option<UiAction>) -> Element {
    let tokens = ctx.tokens;
    let (background, border, _) = roger_kit::Tone::Danger.colors(tokens);
    let mut text = roger_kit::paragraph(error, tokens.size_xs, tokens.text_primary, 1.45);
    text.style.flex_grow = 1.0;
    text.style.min_width = Dim::Px(0.0);
    let mut row = Element::row(Role::Alert)
        .with_test_id("chat-error")
        .with_label(error)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .gap(8.0)
                .align(Align::Center)
                .padding(Edges::xy(12.0, 8.0)),
        )
        .with_background(background)
        .with_border(Border::new(1.0, border))
        .with_radius(tokens.radius_md)
        .child(text);
    if let Some(action) = retry {
        row = row.child(crate::features::widgets::small_button(
            ctx,
            "chat-error-retry",
            "Try again",
            roger_kit::ButtonVariant::Secondary,
            None,
            action,
        ));
    }
    row
}

#[cfg(test)]
#[path = "transcript_tests.rs"]
mod tests;
