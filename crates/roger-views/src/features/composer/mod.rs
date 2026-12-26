//! The message composer shared by the launcher, cards and the inspector: a text field with `/`
//! and `@` menus, the attach and send buttons, and the chips for what is attached.
//!
//! [`composer`] is the whole thing. The parts are public for layouts that arrange them their own
//! way, as the launcher does.

mod menus;
mod tray;

pub mod launcher;

pub use menus::menus;
pub use tray::tray;

use crate::main_view::RenderCtx;
use roger_core::{
    Border, ComposerAction, CursorKind, EditorSpan, IconKind, ResolvedTokens, Role, SubmitKey,
    UiAction, UiCommand,
};
use roger_kit::{composer_spans, send_button, text_field, FieldProps};
use roger_layout::{Align, Element, Justify, LayoutStyle};
use roger_state::features::composer::{DraftExtras, UploadState, LAUNCHER_DRAFT};
use roger_state::fields::files_target;
use roger_state::logic::plan::inline_quote::inline_quote_ranges;
use std::ops::RangeInclusive;

/// What the round button does while there is nothing to send.
pub struct Stop<'a> {
    pub label: &'a str,
    pub action: UiAction,
}

pub struct Composer<'a> {
    /// The text field's test id. `composer_field(draft)` keeps its text in `field_text(id)`.
    pub field: &'a str,
    /// Where attached files and references are kept.
    pub draft: &'a str,
    pub value: &'a str,
    pub placeholder: &'a str,
    pub lines: RangeInclusive<usize>,
    pub submit: UiAction,
    /// Names the send button, as in "Start background thread".
    pub send_label: &'a str,
    pub stop: Option<Stop<'a>>,
    /// Typing goes here when no other field has focus.
    pub catch_all: bool,
}

impl Composer<'_> {
    fn extras<'s>(&self, ctx: &RenderCtx<'s>) -> Option<&'s DraftExtras> {
        ctx.state.features.composer.extras.get(self.draft)
    }

    fn has_content(&self, ctx: &RenderCtx<'_>) -> bool {
        !self.value.trim().is_empty() || self.extras(ctx).is_some_and(|e| *e != Default::default())
    }

    /// Whether every attached file has finished uploading.
    fn files_ready(&self, ctx: &RenderCtx<'_>) -> bool {
        self.extras(ctx).is_none_or(|extras| {
            let mut files = extras.attachments.iter();
            files.all(|file| matches!(file.state, UploadState::Ready(_)))
        })
    }
}

fn spans(value: &str, tokens: &ResolvedTokens) -> Vec<EditorSpan> {
    let mut spans = composer_spans(value, tokens);
    spans.extend(inline_quote_ranges(value).map(|range| EditorSpan {
        start: range.start,
        end: range.end,
        color: tokens.text_secondary,
        background: Some(tokens.bg_surface_active),
    }));
    spans.sort_by_key(|span| span.start);
    spans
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
            lines: props.lines.clone(),
            submit_key,
            on_submit: Some(props.submit.clone()),
            spans: spans(props.value, ctx.tokens),
            catch_all: props.catch_all,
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
                .min_h(30.0)
                .px(4.0)
                .py(4.0)
                .justify(Justify::Center),
        )
        .child(editor)
}

/// A square button holding one icon.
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
    .with_tooltip("Attach files or images")
}

/// Send, or stop while there is nothing to send and a reply is running.
pub fn send(ctx: &RenderCtx<'_>, props: &Composer<'_>) -> Element {
    let tokens = ctx.tokens;
    let has_content = props.has_content(ctx);
    if let Some(stop) = props.stop.as_ref().filter(|_| !has_content) {
        let id = format!("{}-stop", prefix(props));
        return icon_button(
            ctx,
            &id,
            stop.label,
            IconKind::Stop,
            30.0,
            stop.action.clone(),
        )
        .with_tooltip(stop.label)
        .with_background(tokens.bg_surface_active)
        .with_border(Border::new(1.0, tokens.border_medium));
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

fn prefix<'a>(props: &Composer<'a>) -> &'a str {
    props.field.strip_suffix("-input").unwrap_or(props.field)
}

/// The id of the surface [`composer`] draws, which takes dropped and pasted files.
pub fn surface_id(props: &Composer<'_>) -> String {
    if props.draft == LAUNCHER_DRAFT {
        format!("{}-pill", prefix(props))
    } else {
        files_target(props.draft)
    }
}

/// The pill with its chips, field and buttons, and the menus that float over it.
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
    let mut pill = Element::column(Role::Region)
        .with_test_id(surface)
        .with_style(
            LayoutStyle::column()
                .gap(6.0)
                .min_h(46.0)
                .padding(roger_core::Edges::new(7.0, 8.0, 7.0, 10.0)),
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
        .with_radius(if has_chips { 18.0 } else { 23.0 });
    if let Some(chips) = chips {
        pill = pill.child(chips);
    }
    pill.child(row).children(menus(ctx, props))
}
