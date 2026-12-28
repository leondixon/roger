mod menus;
mod tray;

pub mod launcher;

pub use menus::menus;
pub use tray::{hover_preview, tray, unpadded_tray};

use crate::features::chats::{card_passage_region, passage_region, INSPECTOR_PASSAGE};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, ChatsAction, Color, ComposerAction, CursorKind, Ease, EditorSpan, EditorSpanAction,
    IconKind, InspectorTab, ResolvedTokens, Role, Shadow, SubmitKey, UiAction, UiCommand,
};
use roger_kit::{composer_spans, send_button, text_field, FieldProps};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::composer::{DraftExtras, UploadState, LAUNCHER_DRAFT};
use roger_state::fields::files_target;
use roger_state::logic::plan::inline_quote::inline_quote_ranges;
use roger_state::DeckCardKind;
use std::ops::RangeInclusive;

pub struct Stop<'a> {
    pub label: &'a str,
    pub action: UiAction,
}

pub struct Composer<'a> {
    pub field: &'a str,
    pub draft: &'a str,
    pub value: &'a str,
    pub placeholder: &'a str,
    pub lines: RangeInclusive<usize>,
    pub submit: UiAction,
    pub send_label: &'a str,
    pub stop: Option<Stop<'a>>,
    pub catch_all: bool,
}

impl Composer<'_> {
    fn extras<'s>(&self, ctx: &RenderCtx<'s>) -> Option<&'s DraftExtras> {
        ctx.state.features.composer.extras.get(self.draft)
    }

    pub(crate) fn has_content(&self, ctx: &RenderCtx<'_>) -> bool {
        !self.value.trim().is_empty() || self.extras(ctx).is_some_and(|e| *e != Default::default())
    }

    fn uploading(&self, ctx: &RenderCtx<'_>) -> bool {
        self.extras(ctx).is_some_and(|extras| {
            extras
                .attachments
                .iter()
                .any(|file| matches!(file.state, UploadState::Uploading))
        })
    }

    fn files_ready(&self, ctx: &RenderCtx<'_>) -> bool {
        self.extras(ctx).is_none_or(|extras| {
            let mut files = extras.attachments.iter();
            files.all(|file| matches!(file.state, UploadState::Ready(_)))
        })
    }
}

fn spans(value: &str, tokens: &ResolvedTokens) -> Vec<EditorSpan> {
    let mut spans = composer_spans(value, tokens);
    spans.extend(inline_quote_ranges(value).map(|range| {
        EditorSpan::highlight(
            range.start,
            range.end,
            tokens.text_secondary,
            Some(tokens.bg_surface_active),
        )
    }));
    spans.sort_by_key(|span| span.start);
    spans
}

fn quote_jump_context(
    ctx: &RenderCtx<'_>,
    field: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    if let Some(task_id) = ctx.state.inspector_task_id.as_deref() {
        let artifact_id = (ctx.state.inspector_tab == InspectorTab::Artifacts)
            .then(|| ctx.state.effective_artifact(task_id).map(|a| a.id.clone()))
            .flatten();
        return (Some(INSPECTOR_PASSAGE.to_string()), None, artifact_id);
    }
    let card = ctx.state.selected_deck_card();
    let decision_id = field
        .strip_prefix("note:")
        .map(str::to_string)
        .or_else(|| {
            field
                .strip_prefix("step-note:")
                .and_then(|rest| rest.split(':').next())
                .map(str::to_string)
        })
        .or_else(|| {
            card.as_ref()
                .filter(|card| card.kind == DeckCardKind::Plan)
                .and_then(|card| card.decision_id.clone())
        });
    let region = card.and_then(|card| {
        if card.kind == DeckCardKind::Chat {
            ctx.state.active_standalone_chat().map(|chat| {
                let source_id = chat
                    .context_items
                    .iter()
                    .find(|item| item.kind == "quote" && !item.ref_id.is_empty())
                    .map(|item| item.ref_id.as_str())
                    .unwrap_or(&chat.id);
                passage_region(source_id)
            })
        } else {
            Some(card_passage_region(&card.id))
        }
    });
    (region, decision_id, None)
}

fn quote_cmd_actions(ctx: &RenderCtx<'_>, field: &str, value: &str) -> Vec<EditorSpanAction> {
    let (region, decision_id, artifact_id) = quote_jump_context(ctx, field);
    inline_quote_ranges(value)
        .map(|range| EditorSpanAction {
            start: range.start,
            end: range.end,
            action: ChatsAction::JumpToQuote {
                quote: value[range].to_string(),
                region: region.clone(),
                decision_id: decision_id.clone(),
                artifact_id: artifact_id.clone(),
                heading: None,
            }
            .into(),
        })
        .collect()
}

pub fn field(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let submit_key = if ctx.state.send_with_cmd_enter {
        SubmitKey::CmdEnter
    } else {
        SubmitKey::Enter
    };
    let editor = text_field(
        ctx.ui,
        props.field,
        FieldProps {
            value: Some(props.value),
            placeholder: props.placeholder,
            size: ctx.tokens.size_ui,
            lines: props.lines.clone(),
            submit_key,
            on_submit: Some(props.submit.clone()),
            spans: spans(props.value, ctx.tokens),
            cmd_actions: quote_cmd_actions(ctx, props.field, props.value),
            catch_all: props.catch_all,
            spellcheck: true,
            ..FieldProps::default()
        },
        ctx.tokens,
    )
    .with_style(LayoutStyle::default().w_full());
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .min_w(0.0)
                .min_h(28.0)
                .px(2.0)
                .py(4.0)
                .justify(Justify::Center),
        )
        .child(editor)
}

pub(crate) fn icon_button(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    name: &str,
    icon: IconKind,
    size: f32,
    action: UiAction,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let ink = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(name)
        .with_action(action)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(size / 2.0)
        .with_style(
            LayoutStyle::row()
                .w(size)
                .h(size)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(icon, ink, size / 2.0));
    if hovered {
        button = button.with_background(tokens.bg_surface_hover);
    }
    button
}

pub fn attach_button(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let pick = ComposerAction::PickFiles {
        draft: props.draft.to_string(),
    };
    icon_button(
        ctx,
        &format!("{}-attach", prefix(props)),
        "Attach files or images",
        IconKind::Paperclip,
        28.0,
        pick.into(),
    )
    .with_tooltip("Attach files or images (⌘U)")
}

pub fn note_attach_button(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let id = format!("{}-attach", prefix(props));
    let hovered = ctx.is_hovered(&id);
    let ink = if hovered {
        tokens.text_primary
    } else {
        tokens.text_muted
    };
    let pick = ComposerAction::PickFiles {
        draft: props.draft.to_string(),
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Attach files or images")
        .with_tooltip("Attach files or images (⌘U)")
        .with_action(pick.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(15.0)
        .with_style(
            LayoutStyle::row()
                .w(30.0)
                .h(30.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::Paperclip, ink, 13.0));
    if hovered {
        button = button.with_background(tokens.bg_surface_hover);
    }
    button
}

pub fn subtle_note_attach_button(
    ctx: &RenderCtx<'_>,
    props: &Composer<'_>,
    active: bool,
) -> Element {
    let tokens = ctx.tokens;
    let id = format!("{}-attach", prefix(props));
    let hovered = ctx.is_hovered(&id);
    let ink = if hovered {
        tokens.text_primary
    } else if active {
        tokens.text_muted
    } else {
        tokens.text_muted.with_alpha(0.45)
    };
    let pick = ComposerAction::PickFiles {
        draft: props.draft.to_string(),
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(id)
        .with_label("Attach files or images")
        .with_tooltip("Attach files or images (⌘U)")
        .with_action(pick.into())
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(13.0)
        .with_style(
            LayoutStyle::row()
                .w(26.0)
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .child(Element::icon(IconKind::Paperclip, ink, 13.0));
    if hovered {
        button = button.with_background(tokens.bg_surface_hover);
    }
    button
}

pub fn subtle_note_send(ctx: &RenderCtx<'_>, props: &Composer<'_>, active: bool) -> Element {
    let tokens = ctx.tokens;
    let enabled = props.has_content(ctx) && props.files_ready(ctx);
    let id = format!("{}-send", prefix(props));
    let hovered = ctx.is_hovered(&id);
    let key = if ctx.state.send_with_cmd_enter {
        "⌘Enter"
    } else {
        "Enter"
    };
    let tooltip = format!("{} ({key})", props.send_label);
    if enabled {
        return send_button(
            &id,
            true,
            false,
            26.0,
            props.submit.clone(),
            hovered,
            tokens,
        )
        .with_label(props.send_label)
        .with_tooltip(tooltip);
    }
    let icon_color = if active {
        tokens.text_muted.with_alpha(0.75)
    } else {
        tokens.text_muted.with_alpha(0.35)
    };
    let mut button = Element::row(Role::Button)
        .with_test_id(id)
        .with_label(props.send_label)
        .with_tooltip(tooltip)
        .with_style(
            LayoutStyle::row()
                .w(26.0)
                .h(26.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0),
        )
        .with_radius(13.0)
        .with_action(props.submit.clone())
        .with_disabled(true)
        .with_focusable(false)
        .with_cursor(CursorKind::Default)
        .child(Element::icon(IconKind::ArrowUp, icon_color, 14.0));
    if active {
        button = button.with_background(tokens.bg_surface_active.with_alpha(0.45));
    }
    button
}

pub fn send(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let has_content = props.has_content(ctx);
    let uploading = props.uploading(ctx);
    if let Some(stop) = props.stop.as_ref().filter(|_| !has_content && !uploading) {
        let id = format!("{}-stop", prefix(props));
        let is_launcher = props.draft == LAUNCHER_DRAFT;
        let hovered = ctx.is_hovered(&id);
        let (fill, icon_color, icon_size) = if is_launcher {
            (tokens.danger.with_alpha(0.14), tokens.danger, 11.0)
        } else {
            let bg = if hovered {
                Color::rgba(
                    (tokens.danger.r * 1.08).min(1.0),
                    (tokens.danger.g * 1.08).min(1.0),
                    (tokens.danger.b * 1.08).min(1.0),
                    tokens.danger.a,
                )
            } else {
                tokens.danger
            };
            (bg, Color::WHITE, 12.0)
        };
        return Element::row(Role::Button)
            .with_test_id(id)
            .with_label(stop.label)
            .with_tooltip(stop.label)
            .with_action(stop.action.clone())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(15.0)
            .with_background(fill)
            .with_style(
                LayoutStyle::row()
                    .w(30.0)
                    .h(30.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(IconKind::Stop, icon_color, icon_size));
    }
    let id = format!("{}-send", prefix(props));
    let key = if ctx.state.send_with_cmd_enter {
        "⌘Enter"
    } else {
        "Enter"
    };
    let tooltip = format!("{} ({key})", props.send_label);
    send_button(
        &id,
        has_content && props.files_ready(ctx),
        false,
        30.0,
        props.submit.clone(),
        ctx.is_hovered(&id),
        tokens,
    )
    .with_label(props.send_label)
    .with_tooltip(tooltip)
}

pub(crate) fn prefix<'a>(props: &Composer<'a>) -> &'a str {
    props.field.strip_suffix("-input").unwrap_or(props.field)
}

pub fn surface_id(props: &Composer<'_>) -> String {
    if props.draft == LAUNCHER_DRAFT {
        format!("{}-pill", prefix(props))
    } else {
        files_target(props.draft)
    }
}

pub fn composer(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let surface = surface_id(props);
    let focused = ctx.is_focused(props.field) || ctx.ui.drag.is_over(&surface);
    let chips = tray(ctx, props.draft);
    let has_chips = chips.is_some();
    let row = Element::row(Role::Region)
        .with_style(LayoutStyle::row().align(Align::End).gap(6.0))
        .child(attach_button(ctx, props))
        .child(field(ctx, props))
        .child(send(ctx, props));
    let is_launcher = props.draft == LAUNCHER_DRAFT;
    let radius_key = format!("composer-radius:{surface}");
    let target_radius = if has_chips { 18.0 } else { 24.0 };
    let radius = ctx.ui.motion.value(&radius_key, target_radius);
    let mut pill = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(
            LayoutStyle::column()
                .gap(6.0)
                .min_h(44.0)
                .padding(roger_core::Edges::new(
                    if has_chips { 9.0 } else { 7.0 },
                    8.0,
                    7.0,
                    10.0,
                )),
        )
        .with_action(UiAction::Ui(UiCommand::Focus {
            id: props.field.to_string(),
        }))
        .accepts_files()
        .with_background(tokens.bg_composer)
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.accent_border
            } else {
                tokens.border_medium
            },
        ))
        .with_radius(radius)
        .with_motion(radius_key, target_radius, target_radius, 100, Ease::Out);
    if is_launcher {
        pill = pill.with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 14.0,
            blur: 38.0,
            spread: 0.0,
            color: tokens.shadow_pill,
        });
    }
    if let Some(chips) = chips {
        pill = pill.child(chips);
    }
    pill.child(row).children(menus(ctx, props))
}
