use super::passage_region;
use crate::features::widgets::small_button;
use crate::main_view::RenderCtx;
use roger_core::{
    Anchor, Border, CanvasMode, ChatsAction, Ease, IconKind, InspectorTab, LayerKind, Point, Role,
    UiAction, UiCommand,
};
use roger_kit::{ButtonVariant, Selected};
use roger_layout::{Align, Element, LayerSpec, LayoutStyle, Placement, Side};
use roger_protocol::{OrchDecision, OrchStandaloneChatStatus, StreamTarget};
use roger_state::features::composer::composer_field;
use roger_state::features::cards::reply::reply_field;
use roger_state::features::chats::discussion_target;
use roger_state::features::diff::DIFF_LIST;
use roger_state::features::review::review_field;
use roger_state::fields::{chat_field, note_field, plan_reply_field, step_note_field};
use roger_state::{DeckCard, DeckCardKind, PlanStage};

pub const INSPECTOR_PASSAGE: &str = "inspector-passage";
const LAUNCHER_FIELD: &str = "launcher-input";

pub fn card_passage_region(card_id: &str) -> String {
    format!("card-passage:{card_id}")
}

enum SideChatSource {
    Plan(String),
    Chat(String),
}

struct Targets {
    follow_up: Option<String>,
    side_chat: Option<SideChatSource>,
}

fn inspector_targets(ctx: &RenderCtx<'_>, region: &str) -> Option<Targets> {
    let task_id = ctx.state.inspector_task_id.as_ref()?;
    let inside = region == INSPECTOR_PASSAGE
        || region == DIFF_LIST
        || region == "guide-list"
        || region.starts_with("file-")
        || region.starts_with("script:");
    let steers =
        ctx.state.inspector_tab != InspectorTab::Run && ctx.state.task_by_id(task_id).is_some();
    inside.then(|| Targets {
        follow_up: steers.then(|| "inspector-input".to_string()),
        side_chat: None,
    })
}

fn discussion_field(ctx: &RenderCtx<'_>) -> Option<String> {
    if !ctx.state.decision_discuss_open {
        return None;
    }
    let (decision_id, question_id) = ctx.state.discussed()?;
    let target = discussion_target(&decision_id, question_id.as_deref());
    Some(chat_field(&target))
}

fn card_field(ctx: &RenderCtx<'_>, card: &DeckCard) -> Option<String> {
    let state = ctx.state;
    let decision = card.decision_id.as_deref();
    match card.kind {
        DeckCardKind::Chat => state.active_standalone_chat().map(|chat| {
            chat_field(&StreamTarget::StandaloneChat {
                chat_id: chat.id.clone(),
            })
        }),
        DeckCardKind::Reply => card.id.strip_prefix("reply:").map(reply_field),
        DeckCardKind::Thread
        | DeckCardKind::Failed
        | DeckCardKind::Permission
        | DeckCardKind::Approval
        | DeckCardKind::Terminal => state
            .task_by_id(&card.task_id)
            .map(|task| composer_field(&task.id)),
        DeckCardKind::Results => decision.map(note_field),
        DeckCardKind::Review | DeckCardKind::Audit => Some(review_field(&card.task_id)),
        DeckCardKind::Plan => {
            let decision_id = decision?;
            if let Some(reply) = state.features.cards.open_plan_reply.get(decision_id) {
                return Some(plan_reply_field(reply));
            }
            let side_chat = state.features.chats.active_plan_side_chat.get(decision_id);
            if let Some(chat_id) = side_chat {
                return Some(chat_field(&StreamTarget::PlanSideChat {
                    chat_id: chat_id.clone(),
                }));
            }
            if let Some(field) = discussion_field(ctx) {
                return Some(field);
            }
            if let Some(dec) = state.decision_by_id(decision_id) {
                if let PlanStage::Question { question, .. } = state.plan_stage(dec) {
                    return Some(step_note_field(decision_id, &question.id));
                }
            }
            Some(note_field(decision_id))
        }
        DeckCardKind::Decision => {
            if let Some(field) = discussion_field(ctx) {
                return Some(field);
            }
            if decision
                .and_then(|id| state.decision_by_id(id))
                .is_some_and(OrchDecision::is_version_choice)
            {
                return None;
            }
            Some(note_field(decision.unwrap_or(card.id.as_str())))
        }
        DeckCardKind::McpSetup
        | DeckCardKind::WorkerPair
        | DeckCardKind::WorkspaceRepo
        | DeckCardKind::MachineRun
        | DeckCardKind::VaultSecret
        | DeckCardKind::Blocked => None,
    }
}

fn card_targets(ctx: &RenderCtx<'_>, region: &str) -> Option<Targets> {
    if ctx.state.canvas_mode != CanvasMode::Cards {
        return None;
    }
    let card = ctx.state.selected_deck_card()?;
    let chat = ctx.state.active_standalone_chat();
    let inside = region == card_passage_region(&card.id)
        || region == DIFF_LIST
        || region.starts_with("script:")
        || region.starts_with("dchat:")
        || (card.kind == DeckCardKind::Chat
            && chat.is_some_and(|chat| region == passage_region(&chat.id)));
    if !inside {
        return None;
    }
    let side_chat = match card.kind {
        DeckCardKind::Plan => card.decision_id.clone().map(SideChatSource::Plan),
        DeckCardKind::Chat => chat
            .filter(|chat| chat.status == OrchStandaloneChatStatus::Open)
            .map(|chat| SideChatSource::Chat(chat.id.clone())),
        _ => None,
    };
    Some(Targets {
        follow_up: card_field(ctx, &card),
        side_chat,
    })
}

fn quote(ctx: &RenderCtx<'_>, field: &str, text: &str, region: Option<&str>) -> UiAction {
    let caret = ctx.ui.editors.get(field).map(|editor| editor.selection());
    ChatsAction::Quote {
        field: field.to_string(),
        text: text.to_string(),
        at: caret.map(|range| (range.start, range.end)),
        region: region.map(str::to_string),
    }
    .into()
}

fn quote_buttons(
    ctx: &RenderCtx<'_>,
    follow_up: Option<&str>,
    passage: &str,
    region: Option<&str>,
    side_chat: Option<UiAction>,
) -> Vec<Element> {
    let button = |test_id: &str, text: &str, key: &str, icon, action| {
        small_button(ctx, test_id, text, ButtonVariant::Ghost, Some(icon), action)
            .with_tooltip(format!("{text} (⌘⇧{key})"))
    };
    let mut buttons = vec![button(
        "selection-quote",
        "Quote",
        "Q",
        IconKind::Quote,
        quote(ctx, follow_up.unwrap_or(LAUNCHER_FIELD), passage, region),
    )];
    if let Some(action) = side_chat {
        buttons.push(button(
            "selection-side-chat",
            "Side chat",
            "S",
            IconKind::MessageSquare,
            action,
        ));
    }
    if follow_up.is_some() {
        buttons.push(button(
            "selection-to-launcher",
            "To launcher",
            "L",
            IconKind::ArrowUp,
            quote(ctx, LAUNCHER_FIELD, passage, region),
        ));
    }
    buttons
}

fn floating_bar(ctx: &RenderCtx<'_>, selected: &Selected, buttons: Vec<Element>) -> Element {
    let tokens = ctx.tokens;
    let bounds = selected.bounds;
    let shown = ctx.ui.motion.value("popover:selection-toolbar", 0.0);
    let mut children = Vec::with_capacity(buttons.len().saturating_mul(2));
    for (index, btn) in buttons.into_iter().enumerate() {
        if index > 0 {
            children.push(
                Element::container(Role::Separator)
                    .with_style(LayoutStyle::default().w(1.0).h(14.0).shrink(0.0))
                    .with_background(tokens.border_subtle),
            );
        }
        children.push(btn);
    }
    Element::row(Role::Menu)
        .with_test_id("selection-toolbar")
        .with_label("Selection actions (Alt+Down to focus)")
        .with_style(LayoutStyle::row().p(4.0).gap(2.0).align(Align::Center))
        .with_background(tokens.bg_elevated)
        .with_border(Border::new(1.0, tokens.border_medium))
        .with_radius(tokens.radius_md)
        .arrow_navigation(true)
        .children(children)
        .with_layer(LayerSpec {
            kind: LayerKind::Popover,
            anchor: Some(Anchor::Point(Point::new(
                bounds.x + bounds.width / 2.0,
                bounds.y,
            ))),
            placement: Placement {
                side: Side::Top,
                align: Align::Center,
                offset: 8.0,
            },
            dismiss: Some(UiAction::Ui(UiCommand::ClearSelection)),
            takes_focus: false,
            autofocus: None,
            inert: false,
        })
        .with_motion("popover:selection-toolbar", 0.0, 1.0, 100, Ease::Out)
        .with_effects(shown, 0.0, (1.0 - shown) * 3.0)
}

pub fn quote_actions(ctx: &RenderCtx<'_>, passage: &str) -> Vec<Element> {
    let (follow_up, region) = if ctx.state.inspector_task_id.is_some() {
        (
            inspector_targets(ctx, INSPECTOR_PASSAGE).and_then(|targets| targets.follow_up),
            Some(INSPECTOR_PASSAGE.to_string()),
        )
    } else {
        let card = ctx.state.selected_deck_card();
        let region = card.as_ref().map(|card| card_passage_region(&card.id));
        (card.and_then(|card| card_field(ctx, &card)), region)
    };
    quote_buttons(ctx, follow_up.as_deref(), passage, region.as_deref(), None)
}

fn side_chat_field(ctx: &RenderCtx<'_>, region: &str) -> Option<String> {
    if let Some(chat_id) = region.strip_prefix("plan-side:") {
        let exists = ctx
            .state
            .features
            .chats
            .plan_side_chats
            .iter()
            .any(|chat| chat.id == chat_id);
        return exists.then(|| {
            chat_field(&StreamTarget::PlanSideChat {
                chat_id: chat_id.to_string(),
            })
        });
    }
    if let Some(chat_id) = region.strip_prefix("artifact-side:") {
        let open = ctx
            .state
            .features
            .chats
            .artifact_side_chats
            .iter()
            .any(|chat| chat.id == chat_id && chat.status == "open");
        return open.then(|| {
            chat_field(&StreamTarget::ArtifactSideChat {
                chat_id: chat_id.to_string(),
            })
        });
    }
    None
}

pub fn selection_toolbar(ctx: &RenderCtx<'_>) -> Option<Element> {
    if ctx.state.features.define.active.is_some() {
        return None;
    }
    let selected = ctx.ui.selection()?;
    let text = selected.text.trim();
    if text.is_empty() || ctx.state.settings_open || ctx.state.setup_open {
        return None;
    }
    let region = selected.region.as_str();
    let mut buttons = if let Some(field) = side_chat_field(ctx, region) {
        vec![small_button(
            ctx,
            "selection-quote",
            "Quote",
            ButtonVariant::Ghost,
            Some(IconKind::Quote),
            quote(ctx, &field, text, Some(region)),
        )
        .with_tooltip("Quote (⌘⇧Q)")]
    } else {
        let targets = if ctx.state.inspector_task_id.is_some() {
            inspector_targets(ctx, region)
        } else {
            card_targets(ctx, region)
        };
        if let Some(targets) = targets {
            let side_chat = targets.side_chat.map(|source| match source {
                SideChatSource::Plan(decision_id) => ChatsAction::SideChatOnPassage {
                    decision_id,
                    text: text.to_string(),
                }
                .into(),
                SideChatSource::Chat(chat_id) => ChatsAction::SideChatFromChat {
                    chat_id,
                    text: text.to_string(),
                }
                .into(),
            });
            quote_buttons(
                ctx,
                targets.follow_up.as_deref(),
                text,
                Some(region),
                side_chat,
            )
        } else if !region.starts_with("artifact-passage-") {
            Vec::new()
        } else {
            return None;
        }
    };
    if let Some(define) = crate::features::define::define_button(ctx, selected) {
        buttons.push(define);
    }
    if buttons.is_empty() {
        return None;
    }
    Some(floating_bar(ctx, selected, buttons))
}
