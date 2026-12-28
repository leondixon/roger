use super::brand::{brand_logo, side_chat_effort_controls, side_chat_model_popover};
use super::{thread_proposal_list, transcript, Entry, Kind, Transcript};
use crate::features::cards::box_composer;
use crate::features::composer::{Composer, Stop};
use crate::features::widgets::{icon_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, ChatsAction, Color, CursorKind, Edges, FontWeight, IconKind,
    InspectorAction, InspectorTab, Role, ScrollAxis, ThemeMode, UiAction, UiCommand,
};
use roger_kit::{
    button, divider, label, popover, scroll_area, scroll_axis, scroll_into_view, spacer,
    ButtonVariant,
};
use roger_layout::{Align, Dim, Element, ElementKind, LayoutStyle, Placement, Side};
use roger_protocol::{OrchStandaloneChat, StreamTarget};
use roger_state::features::chats::ARCHIVED_CHATS_POPOVER;
use roger_state::fields::{chat_field, standalone_tab};
use roger_state::logic::integrations::models::{
    build_side_chat_model_options, build_unified_model_families, format_task_model_label,
    resolve_side_chat_effort_picker, resolve_side_chat_model_display, strip_effort_label_suffix,
};
use roger_state::logic::plan::standalone_chats::STANDALONE_CHAT_STARTERS;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

const ARCHIVED_BUTTON: &str = "standalone-archived";
const MODEL_BUTTON: &str = "standalone-model";
const MODEL_MENU: &str = "standalone-model-menu";
const EFFORT_BUTTON: &str = "standalone-effort";
const EFFORT_MENU: &str = "standalone-effort-menu";

pub fn passage_region(chat_id: &str) -> String {
    format!("standalone-messages:{chat_id}")
}

pub fn standalone_card(ctx: &RenderCtx<'_>, mut base: Element) -> Element {
    base.style.height = Dim::Px((ctx.viewport.height * 0.66).clamp(420.0, 680.0));
    base.style.max_height = Dim::Percent(100.0);
    base.style.flex_shrink = 1.0;
    let base = base
        .with_label("Standalone chat")
        .on_escape(ChatsAction::SetStandaloneOpen(false).into());
    let Some(chat) = ctx.state.active_standalone_chat() else {
        return base.child(crate::features::widgets::loading(
            ctx,
            "standalone-opening",
            "Opening chat",
        ));
    };
    let target = StreamTarget::StandaloneChat {
        chat_id: chat.id.clone(),
    };
    let replying = ctx.state.features.chats.live_reply(&target).is_some();
    let is_open = chat.status == roger_protocol::OrchStandaloneChatStatus::Open;
    let mut card = base
        .child(topbar(ctx, chat, replying))
        .child(divider(ctx.tokens))
        .children(context_strip(ctx, chat))
        .children(quote_banner(ctx, chat))
        .child(messages(ctx, chat, &target));
    if is_open {
        card = card
            .child(divider(ctx.tokens))
            .child(input(ctx, chat, &target, replying));
    }
    card.child(divider(ctx.tokens))
        .child(footer(ctx, chat, replying))
}

fn xs_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    text: impl Into<String>,
    variant: ButtonVariant,
    icon: Option<IconKind>,
    action: UiAction,
) -> Element {
    let mut el = button(
        test_id,
        text,
        variant,
        icon,
        action,
        ctx.is_hovered(test_id),
        ctx.is_focused(test_id),
        ctx.tokens,
    );
    el.style.height = Dim::Px(22.0);
    el.style.padding = Edges::xy(8.0, 0.0);
    el.style.gap = 4.0;
    el = el.with_radius(6.0);
    for child in &mut el.children {
        match &mut child.kind {
            ElementKind::Text { style, .. } => {
                style.size = 11.0;
                style.line_height = 14.0 / 11.0;
            }
            ElementKind::Icon { size, .. } => {
                *size = 13.0;
            }
            _ => {}
        }
    }
    el
}

fn topbar(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat, replying: bool) -> Element {
    let tokens = ctx.tokens;
    let area = scroll_area(ctx.ui, "standalone-tabs", tokens);
    let mut tabs = scroll_into_view(
        scroll_axis(area, ScrollAxis::Horizontal),
        standalone_tab(&chat.id),
    )
        .with_role(Role::TabList)
        .with_label("Standalone chats")
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .shrink(1.0)
                .min_w(0.0)
                .gap(10.0)
                .align(Align::Stretch)
                .clip(),
        )
        .arrow_navigation(true);
    if let Some(scroll) = tabs.interact_mut().scroll.as_mut() {
        scroll.thumb = Color::TRANSPARENT;
    }
    for tab in ctx.state.open_standalone_chats() {
        let selected = tab.id == chat.id;
        let title = strip_status_refs(&tab.title).into_owned();
        let streaming = StreamTarget::StandaloneChat {
            chat_id: tab.id.clone(),
        };
        let test_id = standalone_tab(&tab.id);
        let hovered = ctx.is_hovered(&test_id);
        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let weight = if selected {
            FontWeight::SemiBold
        } else {
            FontWeight::Medium
        };
        let mut label_row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .align(Align::Center)
                    .gap(6.0)
                    .min_w(0.0)
                    .shrink(1.0)
                    .clip(),
            );
        if ctx.state.features.chats.live_reply(&streaming).is_some() {
            label_row = label_row.child(Element::icon(IconKind::Loader2, tokens.accent_text, 9.0));
        }
        label_row = label_row.child(label(title.clone(), 11.0, weight, fg).ellipsis());
        let underline = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w_full().h(2.0).shrink(0.0))
            .with_background(if selected {
                tokens.accent_color
            } else {
                Color::TRANSPARENT
            });
        let mut tab_el = Element::column(Role::Tab)
            .with_test_id(&test_id)
            .with_label(title.clone())
            .with_tooltip(title)
            .with_selected(selected)
            .with_action(UiAction::SelectStandaloneChat(tab.id.clone()))
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(
                LayoutStyle::column()
                    .padding(Edges::new(10.0, 2.0, 0.0, 2.0))
                    .gap(8.0)
                    .align(Align::Stretch)
                    .shrink(0.0)
                    .clip(),
            )
            .child(label_row)
            .child(underline);
        tab_el.style.max_width = Dim::Px(156.0);
        tabs = tabs.child(tab_el);
    }
    tabs = tabs.child(
        Element::row(Role::Region)
            .with_style(LayoutStyle::row().align(Align::Center).shrink(0.0))
            .child(icon_button(
                ctx,
                "standalone-new-tab",
                "New chat tab",
                IconKind::Plus,
                ChatsAction::NewStandaloneTab.into(),
            )),
    );
    let bar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(40.0)
                .shrink(0.0)
                .padding(Edges::new(0.0, 12.0, 0.0, 18.0))
                .gap(10.0)
                .align(Align::Center),
        )
        .child(tabs);

    let archived = ctx.state.archived_standalone_chats();
    let mut controls = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::Center).gap(4.0).shrink(0.0));
    if !archived.is_empty() {
        let count = archived.len();
        let open = ctx.ui.popovers.anchor(ARCHIVED_CHATS_POPOVER).is_some();
        let hovered = ctx.is_hovered(ARCHIVED_BUTTON);
        let focused = ctx.is_focused(ARCHIVED_BUTTON);
        let active = open || hovered;
        let fg = if active {
            tokens.text_strong
        } else {
            tokens.text_muted
        };
        let border = if focused {
            tokens.focus_ring
        } else if active {
            tokens.border_medium
        } else {
            tokens.border_subtle
        };
        controls = controls.child(
            Element::row(Role::Button)
                .with_test_id(ARCHIVED_BUTTON)
                .with_label(format!("Archived chats ({count})"))
                .with_tooltip("View archived chats")
                .with_action(UiAction::Ui(UiCommand::TogglePopover {
                    id: ARCHIVED_CHATS_POPOVER.into(),
                    anchor: AnchorTo::Node(ARCHIVED_BUTTON.into()),
                }))
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .h(24.0)
                        .px(7.0)
                        .gap(4.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if active {
                    tokens.bg_surface_hover
                } else {
                    Color::TRANSPARENT
                })
                .with_border(Border::new(1.0, border))
                .with_radius(6.0)
                .child(Element::icon(IconKind::Archive, fg, 12.0))
                .child(label(count.to_string(), 11.0, FontWeight::Medium, fg)),
        );
        let placement = Placement {
            side: Side::Bottom,
            align: Align::End,
            offset: 4.0,
        };
        controls = controls.children(popover(
            ctx.ui,
            ARCHIVED_CHATS_POPOVER,
            placement,
            tokens,
            || archived_list(ctx, &archived),
        ));
    }
    if chat.status == roger_protocol::OrchStandaloneChatStatus::Open {
        let mut archive = icon_button(
            ctx,
            "standalone-archive",
            "Archive chat",
            IconKind::Archive,
            UiAction::ArchiveStandaloneChat(chat.id.clone()),
        );
        if replying {
            archive = archive.with_disabled(true).with_effects(0.5, 0.0, 0.0);
        }
        controls = controls.child(archive);
    }
    controls = controls.child(
        icon_button(
            ctx,
            "standalone-close",
            "Close chat",
            IconKind::X,
            ChatsAction::SetStandaloneOpen(false).into(),
        )
        .with_tooltip("Close chat (Esc)"),
    );
    bar.child(controls)
}

fn archived_list(ctx: &RenderCtx<'_>, archived: &[&OrchStandaloneChat]) -> Element {
    let tokens = ctx.tokens;
    let mut list = scroll_area(ctx.ui, "standalone-archived-rows", tokens)
        .with_style(LayoutStyle::column().w_full().gap(2.0).clip());
    list.style.max_height = Dim::Px(260.0);
    for chat in archived {
        let title = strip_status_refs(&chat.title).into_owned();
        let count = chat.messages.len();
        let noun = if count == 1 { "message" } else { "messages" };
        let words = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .gap(1.0),
            )
            .child(
                label(
                    title.clone(),
                    tokens.size_xs,
                    FontWeight::Medium,
                    tokens.text_primary,
                )
                .ellipsis(),
            )
            .child(text_line(
                format!("{count} {noun}"),
                tokens.size_2xs,
                tokens.text_muted,
            ));
        list = list.child(
            Element::row(Role::ListItem)
                .with_test_id(format!("standalone-archived-row-{}", chat.id))
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .px(8.0)
                        .py(5.0)
                        .gap(6.0)
                        .align(Align::Center)
                        .clip(),
                )
                .child(words)
                .child(
                    icon_button(
                        ctx,
                        &format!("standalone-restore-{}", chat.id),
                        &format!("Restore {title}"),
                        IconKind::RotateCcw,
                        UiAction::RestoreStandaloneChat(chat.id.clone()),
                    )
                    .with_tooltip("Restore chat"),
                )
                .child(
                    icon_button(
                        ctx,
                        &format!("standalone-delete-{}", chat.id),
                        &format!("Delete {title}"),
                        IconKind::Trash2,
                        UiAction::DiscardStandaloneChat(chat.id.clone()),
                    )
                    .with_tooltip("Delete archived chat"),
                ),
        );
    }
    Element::column(Role::Dialog)
        .with_label("Archived chats")
        .with_style(LayoutStyle::column().w(280.0).p(4.0).gap(4.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(8.0).py(3.0))
                .child(
                    label(
                        "ARCHIVED CHATS",
                        tokens.size_2xs,
                        FontWeight::SemiBold,
                        tokens.text_muted,
                    )
                    .with_letter_spacing_em(0.03),
                ),
        )
        .child(list)
}

fn context_strip(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Option<Element> {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let mut pills = Vec::new();
    let chip = |test_id: String, text: String, name: String, icon, action: UiAction| {
        let hovered = ctx.is_hovered(&test_id);
        let fg = if hovered {
            tokens.text_strong
        } else {
            tokens.text_secondary
        };
        let mut style = LayoutStyle::row()
            .h(22.0)
            .px(8.0)
            .gap(5.0)
            .align(Align::Center)
            .shrink(0.0)
            .clip();
        style.max_width = Dim::Px(220.0);
        Element::row(Role::Button)
            .with_test_id(test_id)
            .with_label(name.clone())
            .with_tooltip(name)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_style(style)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_elevated
            })
            .with_border(Border::new(
                1.0,
                if hovered {
                    tokens.border_medium
                } else {
                    tokens.border_subtle
                },
            ))
            .with_radius(999.0)
            .child(Element::icon(icon, fg, 10.0))
            .child(label(text, tokens.size_xs, FontWeight::Medium, fg).ellipsis())
    };
    let project = chat
        .project_id
        .as_deref()
        .and_then(|id| state.projects.iter().find(|project| project.id == id));
    if let Some(project) = project {
        let lead = (!project.color.is_empty())
            .then(|| Color::parse_css(&project.color).ok())
            .flatten()
            .map(|color| {
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(color)
                    .with_radius(3.0)
            })
            .unwrap_or_else(|| Element::icon(IconKind::Folder, tokens.text_muted, 10.0));
        pills.push(
            Element::row(Role::Badge)
                .with_test_id("standalone-project")
                .with_label(format!("Project: {}", project.name))
                .with_style(
                    LayoutStyle::row()
                        .h(22.0)
                        .px(8.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_border(Border::new(1.0, tokens.border_subtle))
                .with_radius(999.0)
                .child(lead)
                .child(label(
                    project.name.clone(),
                    tokens.size_xs,
                    FontWeight::Medium,
                    tokens.text_secondary,
                )),
        );
    }
    let threads = chat
        .context_items
        .iter()
        .filter(|item| item.kind == "thread");
    for item in threads {
        let task = state.task_by_id(&item.ref_id);
        let title = strip_status_refs(task.map_or(&item.title, |task| &task.title)).into_owned();
        pills.push(chip(
            format!("standalone-thread-{}", item.ref_id),
            title.clone(),
            format!("Open thread: {title}"),
            IconKind::MessageSquare,
            UiAction::OpenInspector {
                task_id: item.ref_id.clone(),
                tab: InspectorTab::Activity,
            },
        ));
    }
    let mut seen: Vec<&str> = Vec::new();
    for id in chat.messages.iter().flat_map(|m| &m.artifact_ids) {
        if seen.contains(&id.as_str()) {
            continue;
        }
        seen.push(id);
        let Some(artifact) = state.artifacts.iter().find(|a| a.id == *id) else {
            continue;
        };
        let title = strip_status_refs(&artifact.title).into_owned();
        pills.push(chip(
            format!("standalone-artifact-{id}"),
            title.clone(),
            format!("Open artifact: {title}"),
            IconKind::FileText,
            InspectorAction::ShowArtifact(artifact.id.clone()).into(),
        ));
    }
    (!pills.is_empty()).then(|| {
        let style = LayoutStyle::row()
            .w_full()
            .shrink(0.0)
            .px(18.0)
            .py(8.0)
            .gap(6.0)
            .align(Align::Center)
            .clip();
        let row = Element::row(Role::Region)
            .with_test_id("standalone-context")
            .with_label("Chat context")
            .with_style(style)
            .with_background(tokens.text_primary.with_alpha(0.02))
            .children(pills);
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(row)
            .child(divider(tokens))
    })
}

fn quote_context(chat: &OrchStandaloneChat) -> Option<&roger_protocol::AttachedContextItem> {
    chat.context_items
        .iter()
        .find(|item| item.kind == "quote" && !item.snippet.trim().is_empty())
}

fn quote_banner(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Option<Element> {
    let item = quote_context(chat)?;
    let tokens = ctx.tokens;
    let quote_underline = match tokens.theme {
        ThemeMode::Dark => Color::from_rgba8(217, 155, 82, 199),
        ThemeMode::Light => Color::from_rgba8(158, 101, 29, 173),
    };
    let strip_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.02),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.02),
    };
    let source_open = !item.ref_id.is_empty()
        && item.ref_id != chat.id
        && ctx
            .state
            .open_standalone_chats()
            .into_iter()
            .any(|open| open.id == item.ref_id);
    let source_title = strip_status_refs(&item.title).into_owned();
    let heading = if source_title.trim().is_empty() {
        "Quoted passage".to_string()
    } else {
        source_title
    };
    let mut header = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .align(Align::Center)
                .gap(8.0)
                .shrink(0.0),
        )
        .child(label(
            heading.clone(),
            11.0,
            FontWeight::Medium,
            tokens.text_secondary,
        ))
        .child(spacer());
    if source_open {
        let back_id = "standalone-quote-source";
        let hovered = ctx.is_hovered(back_id);
        let fg = if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        header = header.child(
            Element::row(Role::Button)
                .with_test_id(back_id)
                .with_label(format!("Back to {heading}"))
                .with_tooltip("Switch back to the source chat")
                .with_style(
                    LayoutStyle::row()
                        .align(Align::Center)
                        .gap(4.0)
                        .shrink(0.0),
                )
                .with_action(UiAction::SelectStandaloneChat(item.ref_id.clone()))
                .with_focusable(true)
                .with_focused(ctx.is_focused(back_id))
                .with_cursor(CursorKind::Pointer)
                .child(label("Back to chat", 11.0, FontWeight::Medium, fg))
                .child(Element::icon(IconKind::ArrowUpRight, fg, 11.0)),
        );
    }
    let strip = Element::column(Role::Region)
        .with_test_id("standalone-quote-banner")
        .with_label(format!("Quoted from {heading}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::xy(18.0, 10.0))
                .gap(6.0)
                .shrink(0.0),
        )
        .with_background(strip_bg)
        .child(header)
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().align(Align::Start).shrink(0.0))
                .child(
                    Element::column(Role::Region)
                        .with_style(LayoutStyle::column().w_full().shrink(0.0))
                        .child(wrapped(
                            format!("“{}”", item.snippet.trim()),
                            12.0,
                            tokens.text_primary,
                        ))
                        .child(
                            Element::container(Role::Region)
                                .with_style(LayoutStyle::default().w_full().h(1.5).shrink(0.0))
                                .with_background(quote_underline),
                        ),
                ),
        );
    Some(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(strip)
            .child(divider(tokens)),
    )
}

fn messages(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat, target: &StreamTarget) -> Element {
    let entries = chat
        .messages
        .iter()
        .map(|message| Entry {
            id: &message.id,
            user: message.role == "user",
            content: &message.content,
            attachments: &message.attachments,
            tool_calls: &message.tool_calls,
        })
        .collect();
    let chats = &ctx.state.features.chats;
    let retry = ctx.state.can_retry_reply(target).then(|| {
        ChatsAction::RetryStream {
            target: target.clone(),
        }
        .into()
    });
    let below = |at: usize| {
        chat.messages
            .get(at)
            .and_then(|message| thread_proposal_list(ctx, &message.thread_proposals))
    };
    let live_proposals = chats
        .live_proposals
        .get(&target.key())
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let live_below = || thread_proposal_list(ctx, live_proposals);
    transcript(
        ctx,
        Transcript {
            id: passage_region(&chat.id),
            kind: Kind::Chat,
            task_id: None,
            chat_id: Some(&chat.id),
            entries,
            live: ctx.state.shown_reply(target),
            error: chats.reply_error(target),
            retry,
            empty: intro(ctx, chat),
            below: Some(&below),
            live_below: (!live_proposals.is_empty()).then_some(&live_below),
        },
    )
}

fn intro(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Element {
    let tokens = ctx.tokens;
    if quote_context(chat).is_some() {
        return Element::column(Role::Region)
            .with_test_id("standalone-empty")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .gap(6.0)
                    .align(Align::Start),
            )
            .child(label(
                "Ask about this passage",
                13.0,
                FontWeight::SemiBold,
                tokens.text_strong,
            ))
            .child(wrapped(
                "Read-only side chat branched from the highlighted excerpt above.",
                11.0,
                tokens.text_secondary,
            ));
    }
    let tint = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.03),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.03),
    };
    let mut starters = Element::column(Role::Region).with_style(
        LayoutStyle::column()
            .align(Align::Start)
            .gap(5.0)
            .padding(Edges::new(2.0, 0.0, 0.0, 0.0))
            .shrink(0.0),
    );
    for (index, prompt) in STANDALONE_CHAT_STARTERS.into_iter().enumerate() {
        let id = format!("standalone-starter-{index}");
        let hovered = ctx.is_hovered(&id);
        starters = starters.child(
            Element::row(Role::Button)
                .with_test_id(&id)
                .with_label(prompt)
                .with_action(
                    ChatsAction::SendStandalone {
                        chat_id: chat.id.clone(),
                        starter: Some(prompt.to_string()),
                    }
                    .into(),
                )
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(10.0, 5.0))
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(if hovered {
                    tokens.bg_surface_hover
                } else {
                    tint
                })
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_medium
                    } else {
                        tokens.border_subtle
                    },
                ))
                .with_radius(8.0)
                .child(label(
                    prompt,
                    11.0,
                    FontWeight::Medium,
                    if hovered {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                )),
        );
    }
    Element::column(Role::Region)
        .with_test_id("standalone-empty")
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .gap(6.0)
                .align(Align::Start),
        )
        .child(label(
            "Ask Roger anything",
            13.0,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(wrapped(
            "Read-only chat for quick questions, repo exploration, and thinking through ideas \
             before starting a thread.",
            11.0,
            tokens.text_secondary,
        ))
        .child(starters)
}

fn input(
    ctx: &RenderCtx<'_>,
    chat: &OrchStandaloneChat,
    target: &StreamTarget,
    replying: bool,
) -> Element {
    let field = chat_field(target);
    let draft = target.key();
    let value = ctx
        .state
        .features
        .chats
        .drafts
        .get(&draft)
        .map_or("", String::as_str);
    let stop = replying.then(|| Stop {
        label: "Stop reply",
        action: UiAction::StopStream(target.clone()),
    });
    let pill = box_composer(
        ctx,
        &Composer {
            field: &field,
            draft: &draft,
            value,
            placeholder: "Ask a question… (Enter to send)",
            lines: 1..=6,
            submit: ChatsAction::SendStandalone {
                chat_id: chat.id.clone(),
                starter: None,
            }
            .into(),
            send_label: "Send",
            stop,
            catch_all: true,
        },
    )
    .with_label("Ask Roger a question");
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(10.0, 18.0, 8.0, 18.0))
                .gap(6.0),
        )
        .child(pill)
        .child(model_row(ctx, chat, replying))
}

fn model_row(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat, replying: bool) -> Element {
    let state = ctx.state;
    let models = state.features.settings.models.as_ref();
    let current = chat.model_override.as_deref().unwrap_or_default();
    let settings = state.settings.as_ref();
    let named = |id: &str, fallback: &str| {
        let label = format_task_model_label(id, models);
        if label.is_empty() {
            fallback.to_string()
        } else {
            label
        }
    };
    let (configured_agent, configured) = settings.map_or(("", ""), |settings| {
        let chat = settings.orchestration_chat_model.trim();
        if !chat.is_empty() {
            (settings.orchestration_chat_agent.trim(), chat)
        } else {
            let hard = settings.orchestration_hard_model.trim();
            if hard.is_empty() {
                (
                    settings.orchestration_medium_agent.trim(),
                    settings.orchestration_medium_model.trim(),
                )
            } else {
                (settings.orchestration_hard_agent.trim(), hard)
            }
        }
    });
    let (fast_agent, fast) = settings.map_or(("", ""), |settings| {
        let chat_fast = settings.orchestration_chat_fast_model.trim();
        if chat_fast.is_empty() {
            (
                settings.orchestration_easy_agent.trim(),
                settings.orchestration_easy_model.trim(),
            )
        } else {
            (settings.orchestration_chat_fast_agent.trim(), chat_fast)
        }
    });
    let families = build_unified_model_families(
        models,
        &state.agents,
        state.features.settings.integrations.as_ref(),
    );
    let effort_picker = resolve_side_chat_effort_picker(
        current,
        configured_agent,
        configured,
        fast_agent,
        fast,
        &families,
    );
    let task_label = named(configured, "Default");
    let fast_label = named(fast, "Fast");
    let tokens = ctx.tokens;
    let display = resolve_side_chat_model_display(current, &[], &task_label, &fast_label, models);
    let model_label = if effort_picker.is_some() {
        strip_effort_label_suffix(&display.label)
    } else {
        display.label.clone()
    };
    let hovered = !replying && ctx.is_hovered(MODEL_BUTTON);
    let mut button = Element::row(Role::Button)
        .with_test_id(MODEL_BUTTON)
        .with_label(format!("Model: {model_label}"))
        .with_tooltip(display.title)
        .with_action(UiAction::Ui(UiCommand::TogglePopover {
            id: MODEL_MENU.into(),
            anchor: AnchorTo::Node(MODEL_BUTTON.into()),
        }))
        .with_focusable(true)
        .with_cursor(if replying {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_radius(6.0)
        .with_style(
            LayoutStyle::row()
                .h(24.0)
                .px(7.0)
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .children(brand_logo(display.brand, 12.0, tokens))
        .child(label(
            model_label,
            11.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_strong
            } else {
                tokens.text_secondary
            },
        ));
    if let Some(tag) = display.tag {
        button = button.child(label(tag, 10.5, FontWeight::Regular, tokens.text_muted));
    }
    button = button.child(Element::icon(IconKind::ChevronDown, tokens.text_muted, 12.0));
    if hovered {
        button = button.with_background(tokens.bg_surface_hover);
    }
    if replying {
        button = button.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).gap(6.0))
        .child(button);
    if let Some(picker) = &effort_picker {
        row = row.children(side_chat_effort_controls(
            ctx,
            EFFORT_BUTTON,
            EFFORT_MENU,
            EFFORT_BUTTON,
            picker,
            replying,
            |value| UiAction::SetStandaloneChatModel {
                chat_id: chat.id.clone(),
                model_override: Some(value),
            },
        ));
    }
    if ctx.ui.popovers.anchor(MODEL_MENU).is_none() {
        return row;
    }
    let options = build_side_chat_model_options(
        &families,
        &task_label,
        &fast_label,
        !fast.is_empty(),
        current,
        models,
    );
    row = row.children(side_chat_model_popover(
        ctx,
        MODEL_MENU,
        options,
        current,
        |value| {
            if value.is_empty() {
                "standalone-model-default".to_string()
            } else {
                format!("standalone-model-{value}")
            }
        },
        |value| UiAction::SetStandaloneChatModel {
            chat_id: chat.id.clone(),
            model_override: Some(value).filter(|value| !value.is_empty()),
        },
    ));
    row
}

fn footer(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat, replying: bool) -> Element {
    let blocked = |element: Element| {
        if replying {
            element.with_disabled(true).with_effects(0.5, 0.0, 0.0)
        } else {
            element
        }
    };
    let mut footer = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(18.0, 11.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .child(blocked(xs_button(
            ctx,
            "standalone-close-tab",
            "Close tab",
            ButtonVariant::Ghost,
            None,
            UiAction::DiscardStandaloneChat(chat.id.clone()),
        )))
        .child(spacer());
    if !chat.messages.is_empty() {
        footer = footer.child(blocked(xs_button(
            ctx,
            "standalone-start-thread",
            "Start thread",
            ButtonVariant::Secondary,
            Some(IconKind::ArrowUpRight),
            ChatsAction::StartThread {
                chat_id: chat.id.clone(),
            }
            .into(),
        )));
    }
    footer
}
