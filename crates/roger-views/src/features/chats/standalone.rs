use super::{transcript, Entry, Kind, Transcript};
use crate::features::composer::{composer, Composer, Stop};
use crate::features::widgets::{icon_button, small_button, text_line, wrapped};
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, ArtifactsAction, ChatsAction, Edges, FontWeight, IconKind, InspectorTab, Role,
    ScrollAxis, UiAction, UiCommand,
};
use roger_kit::{
    divider, label, menu, popover, scroll_area, scroll_axis, spacer, ButtonVariant, MenuItem,
};
use roger_layout::{Align, Dim, Element, LayoutStyle, Placement, Side};
use roger_protocol::{OrchStandaloneChat, StreamTarget};
use roger_state::features::chats::ARCHIVED_CHATS_POPOVER;
use roger_state::fields::{chat_field, standalone_tab};
use roger_state::logic::integrations::models::{
    build_side_chat_model_options, build_unified_model_families, format_task_model_label,
    resolve_side_chat_model_display, ModelOptionGroup,
};
use roger_state::logic::plan::standalone_chats::STANDALONE_CHAT_STARTERS;
use roger_state::logic::threads::status_ref_text::strip_status_refs;

const ARCHIVED_BUTTON: &str = "standalone-archived";
const MODEL_BUTTON: &str = "standalone-model";
const MODEL_MENU: &str = "standalone-model-menu";

pub fn passage_region(chat_id: &str) -> String {
    format!("standalone-messages:{chat_id}")
}

pub fn standalone_card(ctx: &RenderCtx<'_>, mut base: Element) -> Element {
    base.style.height = Dim::Px((ctx.viewport.height * 0.66).clamp(420.0, 680.0));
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
    base.child(topbar(ctx, chat, replying))
        .child(divider(ctx.tokens))
        .children(context_strip(ctx, chat))
        .child(messages(ctx, chat, &target))
        .child(input(ctx, chat, &target, replying))
        .child(divider(ctx.tokens))
        .child(footer(ctx, chat, replying))
}

fn row(height: f32) -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .h(height)
            .shrink(0.0)
            .px(12.0)
            .gap(4.0)
            .align(Align::Center),
    )
}

fn topbar(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat, replying: bool) -> Element {
    let tokens = ctx.tokens;
    let area = scroll_area(ctx.ui, "standalone-tabs", tokens);
    let mut tabs = scroll_axis(area, ScrollAxis::Horizontal)
        .with_role(Role::TabList)
        .with_label("Standalone chats")
        .with_style(
            LayoutStyle::row()
                .shrink(1.0)
                .min_w(0.0)
                .gap(4.0)
                .padding(Edges::xy(0.0, 7.0))
                .align(Align::Center)
                .clip(),
        )
        .arrow_navigation(true);
    for tab in ctx.state.open_standalone_chats() {
        let selected = tab.id == chat.id;
        let title = strip_status_refs(&tab.title).into_owned();
        let streaming = StreamTarget::StandaloneChat {
            chat_id: tab.id.clone(),
        };
        let mut button = small_button(
            ctx,
            &standalone_tab(&tab.id),
            title.clone(),
            if selected {
                ButtonVariant::Secondary
            } else {
                ButtonVariant::Ghost
            },
            ctx.state
                .features
                .chats
                .live_reply(&streaming)
                .map(|_| IconKind::Refresh),
            UiAction::SelectStandaloneChat(tab.id.clone()),
        )
        .with_role(Role::Tab)
        .with_selected(selected)
        .with_tooltip(title);
        button.style.max_width = Dim::Px(156.0);
        let mut button = shortened(button);
        button.style.flex_shrink = 0.0;
        tabs = tabs.child(button);
    }
    let mut bar = row(40.0).child(tabs).child(icon_button(
        ctx,
        "standalone-new-tab",
        "New chat tab",
        IconKind::Plus,
        ChatsAction::NewStandaloneTab.into(),
    ));
    bar = bar.child(spacer());

    let archived = ctx.state.archived_standalone_chats();
    if !archived.is_empty() {
        let count = archived.len();
        bar = bar.child(
            small_button(
                ctx,
                ARCHIVED_BUTTON,
                count.to_string(),
                ButtonVariant::Ghost,
                Some(IconKind::Layers),
                UiAction::Ui(UiCommand::TogglePopover {
                    id: ARCHIVED_CHATS_POPOVER.into(),
                    anchor: AnchorTo::Node(ARCHIVED_BUTTON.into()),
                }),
            )
            .with_label(format!("Archived chats ({count})"))
            .with_tooltip("View archived chats"),
        );
        let placement = Placement {
            side: Side::Bottom,
            align: Align::End,
            offset: 4.0,
        };
        bar = bar.children(popover(
            ctx.ui,
            ARCHIVED_CHATS_POPOVER,
            placement,
            tokens,
            || archived_list(ctx, &archived),
        ));
    }
    let mut archive = icon_button(
        ctx,
        "standalone-archive",
        "Archive chat",
        IconKind::Layers,
        UiAction::ArchiveStandaloneChat(chat.id.clone()),
    );
    if replying {
        archive = archive.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    bar.child(archive).child(
        icon_button(
            ctx,
            "standalone-close",
            "Close chat",
            IconKind::X,
            ChatsAction::SetStandaloneOpen(false).into(),
        )
        .with_tooltip("Close chat (Esc)"),
    )
}

fn shortened(mut button: Element) -> Element {
    button.style.min_width = Dim::Px(0.0);
    button.style.flex_shrink = 1.0;
    button.children = button.children.into_iter().map(Element::ellipsis).collect();
    button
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
                .child(icon_button(
                    ctx,
                    &format!("standalone-restore-{}", chat.id),
                    &format!("Restore {title}"),
                    IconKind::RotateCcw,
                    UiAction::RestoreStandaloneChat(chat.id.clone()),
                ))
                .child(icon_button(
                    ctx,
                    &format!("standalone-delete-{}", chat.id),
                    &format!("Delete {title}"),
                    IconKind::X,
                    UiAction::DiscardStandaloneChat(chat.id.clone()),
                )),
        );
    }
    Element::column(Role::Dialog)
        .with_label("Archived chats")
        .with_style(LayoutStyle::column().w(280.0).p(4.0).gap(4.0))
        .child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(8.0).py(3.0))
                .child(label(
                    "ARCHIVED CHATS",
                    tokens.size_2xs,
                    FontWeight::SemiBold,
                    tokens.text_muted,
                )),
        )
        .child(list)
}

fn context_strip(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Option<Element> {
    let tokens = ctx.tokens;
    let state = ctx.state;
    let mut pills = Vec::new();
    let chip = |test_id: String, text: String, name: String, icon, action: UiAction| {
        let mut chip = small_button(
            ctx,
            &test_id,
            text,
            ButtonVariant::Secondary,
            Some(icon),
            action,
        )
        .with_label(name.clone())
        .with_tooltip(name);
        chip.style.max_width = Dim::Px(220.0);
        shortened(chip)
    };
    let project = chat
        .project_id
        .as_deref()
        .and_then(|id| state.projects.iter().find(|project| project.id == id));
    if let Some(project) = project {
        pills.push(
            Element::row(Role::Badge)
                .with_test_id("standalone-project")
                .with_label(format!("Project: {}", project.name))
                .with_style(
                    LayoutStyle::row()
                        .h(24.0)
                        .px(8.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .shrink(0.0),
                )
                .with_background(tokens.bg_elevated)
                .with_radius(tokens.radius_pill)
                .child(Element::icon(IconKind::Folder, tokens.text_muted, 11.0))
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
            ArtifactsAction::Open(artifact.id.clone()).into(),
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
        Element::row(Role::Region)
            .with_test_id("standalone-context")
            .with_label("Chat context")
            .with_style(style)
            .children(pills)
    })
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
    transcript(
        ctx,
        Transcript {
            id: passage_region(&chat.id),
            kind: Kind::Chat,
            entries,
            live: ctx.state.shown_reply(target),
            error: chats.reply_error(target),
            empty: intro(ctx, chat),
            below: None,
        },
    )
}

fn intro(ctx: &RenderCtx<'_>, chat: &OrchStandaloneChat) -> Element {
    let tokens = ctx.tokens;
    let mut intro = Element::column(Role::Region)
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
            tokens.size_base,
            FontWeight::SemiBold,
            tokens.text_strong,
        ))
        .child(wrapped(
            "Read-only chat for quick questions, repo exploration, and thinking through ideas \
             before starting a thread.",
            tokens.size_xs,
            tokens.text_secondary,
        ));
    for (index, prompt) in STANDALONE_CHAT_STARTERS.into_iter().enumerate() {
        intro = intro.child(small_button(
            ctx,
            &format!("standalone-starter-{index}"),
            prompt,
            ButtonVariant::Secondary,
            None,
            ChatsAction::SendStandalone {
                chat_id: chat.id.clone(),
                starter: Some(prompt.to_string()),
            }
            .into(),
        ));
    }
    intro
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
    let pill = composer(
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
                .padding(roger_core::Edges::new(10.0, 18.0, 8.0, 18.0))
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
    let configured = settings.map_or("", |settings| {
        let chat = settings.orchestration_chat_model.trim();
        if chat.is_empty() {
            settings.orchestration_main_model.trim()
        } else {
            chat
        }
    });
    let fast = settings.map_or("", |settings| settings.orchestration_sub_model.trim());
    let task_label = named(configured, "Default");
    let fast_label = named(fast, "Fast");
    let display = resolve_side_chat_model_display(current, &[], &task_label, &fast_label, models);
    let text = match &display.tag {
        Some(tag) => format!("{} · {tag}", display.label),
        None => display.label.clone(),
    };
    let mut button = small_button(
        ctx,
        MODEL_BUTTON,
        text,
        ButtonVariant::Ghost,
        Some(IconKind::Cpu),
        UiAction::Ui(UiCommand::TogglePopover {
            id: MODEL_MENU.into(),
            anchor: AnchorTo::Node(MODEL_BUTTON.into()),
        }),
    )
    .with_label(format!("Model: {}", display.label))
    .with_tooltip(display.title);
    if replying {
        button = button.with_disabled(true).with_effects(0.5, 0.0, 0.0);
    }
    let mut row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().w_full().shrink(0.0).gap(6.0))
        .child(button);
    if ctx.ui.popovers.anchor(MODEL_MENU).is_none() {
        return row;
    }
    let families = build_unified_model_families(
        models,
        &state.agents,
        state.features.settings.integrations.as_ref(),
    );
    let options = build_side_chat_model_options(
        &families,
        &task_label,
        &fast_label,
        !fast.is_empty(),
        current,
        models,
    );
    let mut items = Vec::new();
    let mut group = ModelOptionGroup::Presets;
    for option in options {
        if option.group != group {
            group = option.group;
            let header = format!("standalone-model-group-{}", items.len());
            let dismiss = UiAction::Ui(UiCommand::ClosePopover {
                id: MODEL_MENU.into(),
            });
            let name = group.label().to_uppercase();
            items.push(MenuItem::new(header, name, dismiss).disabled(true));
        }
        let selected = option.value.eq_ignore_ascii_case(current.trim());
        let text = match &option.subtitle {
            Some(subtitle) if *subtitle != option.label => {
                format!("{} · {subtitle}", option.label)
            }
            _ => option.label,
        };
        let id = if option.value.is_empty() {
            "standalone-model-default".to_string()
        } else {
            format!("standalone-model-{}", option.value)
        };
        let pick = UiAction::SetStandaloneChatModel {
            chat_id: chat.id.clone(),
            model_override: Some(option.value).filter(|value| !value.is_empty()),
        };
        items.push(MenuItem::new(id, text, pick).checked(selected));
    }
    let placement = Placement {
        side: Side::Top,
        align: Align::Start,
        offset: 4.0,
    };
    row = row.children(menu(ctx.ui, MODEL_MENU, placement, items, ctx.tokens));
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
    let mut footer = row(42.0)
        .child(blocked(small_button(
            ctx,
            "standalone-close-tab",
            "Close tab",
            ButtonVariant::Ghost,
            None,
            UiAction::DiscardStandaloneChat(chat.id.clone()),
        )))
        .child(spacer());
    if !chat.messages.is_empty() {
        footer = footer.child(blocked(small_button(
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
