use crate::features::composer::hover_preview;
use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontWeight, InspectorTab, NativeAction, ResolvedTokens, Role,
    UiAction,
};
use roger_kit::rich::{hovered_reference, StatusMark};
use roger_kit::{divider, focus_ringed, hstack, label};
use roger_layout::{Align, Element, LayoutStyle};
use roger_protocol::{OrchTask, StatusRefTone};
use roger_state::features::status_chips::ReferenceChip;
use roger_state::logic::integrations::linear_relations::BlockingIssue;
use roger_state::logic::threads::assignments::assigned_issue_key;
use roger_state::logic::threads::status_ref_text::is_thread_ref;

const SHOWN_PER_GROUP: usize = 4;

fn tone_color(chip: &ReferenceChip, tokens: &ResolvedTokens) -> Color {
    if chip.ticket.is_some() {
        return status_color(chip.ticket, tokens);
    }
    match chip.tone {
        StatusRefTone::Live | StatusRefTone::Done => tokens.success,
        StatusRefTone::Warn => tokens.warning,
        StatusRefTone::Fail => tokens.danger,
        StatusRefTone::Muted | StatusRefTone::Unknown => tokens.text_muted,
    }
}

pub(crate) fn status_chip(
    ctx: &RenderCtx<'_>,
    prefix: &str,
    reference: &str,
    written: &str,
) -> Element {
    let tokens = ctx.tokens;
    let chip = ctx.state.reference_chip(reference, written);
    let ink = tone_color(&chip, tokens);
    let id = format!("{prefix}-{reference}");
    let action: Option<UiAction> = if chip.gone {
        None
    } else if is_thread_ref(reference) {
        ctx.state
            .task_by_id(reference)
            .map(|_| UiAction::OpenInspector {
                task_id: reference.to_string(),
                tab: InspectorTab::Activity,
            })
    } else {
        ctx.state
            .reference_url(reference)
            .map(|url| UiAction::Native(NativeAction::OpenExternal(url)))
    };
    let spoken = chip.status.as_ref().map_or_else(
        || chip.name.clone(),
        |status| format!("{}, status: {status}", chip.name),
    );
    let preview = ctx
        .ui
        .previews(&id)
        .then(|| ctx.state.reference_preview(reference))
        .flatten()
        .and_then(|item| hover_preview(ctx, &id, &item));
    let hovered = action.is_some() && ctx.is_hovered(&id);

    let mut element = Element::row(if action.is_some() {
        Role::Button
    } else {
        Role::Badge
    })
    .with_test_id(id.clone())
    .with_label(spoken)
    .with_style(
        LayoutStyle::row()
            .h(20.0)
            .padding(Edges::xy(7.0, 0.0))
            .gap(5.0)
            .align(Align::Center)
            .min_w(0.0)
            .shrink(1.0),
    )
    .with_border(Border::new(
        1.0,
        if hovered {
            tokens.text_muted
        } else {
            tokens.border_medium
        },
    ))
    .with_radius(6.0);
    if chip.ticket.is_some() {
        element = element.child(Element::icon(status_icon(chip.ticket), ink, 11.0));
    } else if chip.status.is_some() {
        element = element.child(
            Element::container(Role::Region)
                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                .with_background(ink)
                .with_radius(3.0),
        );
    }
    element = element.child(
        label(
            chip.name.as_str(),
            11.5,
            FontWeight::Medium,
            tokens.text_primary,
        )
        .ellipsis(),
    );
    if let Some(status) = &chip.status {
        element = element.child(label(status.as_str(), 11.0, FontWeight::Regular, ink));
    }
    element = element.children(preview);
    match action {
        Some(action) => focus_ringed(
            element
                .with_action(action)
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer),
            ctx.is_focused(&id),
            tokens,
        ),
        None => element,
    }
}

fn group(ctx: &RenderCtx<'_>, name: &str, issues: &[BlockingIssue<'_>]) -> Option<Element> {
    if issues.is_empty() {
        return None;
    }
    let muted = ctx.tokens.text_muted;
    let mut row = hstack(6.0).child(label(name, 11.0, FontWeight::SemiBold, muted));
    for issue in issues.iter().take(SHOWN_PER_GROUP) {
        row = row.child(status_chip(
            ctx,
            "relation",
            issue.identifier,
            issue.identifier,
        ));
    }
    let hidden = issues.len().saturating_sub(SHOWN_PER_GROUP);
    if hidden > 0 {
        row = row.child(label(
            format!("+{hidden}"),
            11.0,
            FontWeight::Regular,
            muted,
        ));
    }
    Some(row)
}

pub(crate) fn relations_strip(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    compact: bool,
) -> Option<Element> {
    let relations = ctx.state.linear_relations(assigned_issue_key(task)?);
    let groups = [
        group(ctx, "Blocked by", &relations.blocked_by),
        group(ctx, "Blocks", &relations.blocks),
    ];
    if groups.iter().all(Option::is_none) {
        return None;
    }
    let tokens = ctx.tokens;
    let (padding, fill) = if compact {
        (Edges::xy(16.0, 6.0), tokens.bg_sidebar)
    } else {
        (Edges::xy(22.0, 8.0), Color::TRANSPARENT)
    };
    let row = Element::row(Role::Region)
        .with_test_id("linear-relations")
        .with_label("Linear dependencies")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(padding)
                .gap(12.0)
                .align(Align::Center)
                .shrink(0.0)
                .clip(),
        )
        .with_background(fill)
        .children(groups.into_iter().flatten());
    Some(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens))
            .child(row),
    )
}

pub(crate) fn inline_preview(ctx: &RenderCtx<'_>) -> Option<Element> {
    let anchor = ctx.hovered_test_id?;
    let reference = hovered_reference(anchor)?;
    if !ctx.ui.previews(anchor) {
        return None;
    }
    hover_preview(ctx, anchor, &ctx.state.reference_preview(reference)?)
}

pub(crate) fn status_marks<'a>(
    ctx: &'a RenderCtx<'_>,
) -> impl Fn(&str, &str) -> Option<StatusMark> + 'a {
    |reference, written| {
        let chip = ctx.state.reference_chip(reference, written);
        let status = chip.status.as_deref()?;
        Some(StatusMark {
            text: format!("{} · {status}", chip.name),
            tone: tone_color(&chip, ctx.tokens),
        })
    }
}
