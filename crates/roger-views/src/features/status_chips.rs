use crate::features::composer::hover_preview;
use crate::features::linear::{status_color, status_icon};
use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, DocumentsAction, Edges, FontWeight, MdEvent, NativeAction,
    ResolvedTokens, RichText, Role, TextSpan, TextStyle, UiAction, Wave,
};
use std::sync::Arc;
use roger_kit::rich::{apply_status_mark, hovered_reference, reference_hover, StatusMark};
use roger_kit::{divider, focus_ringed, label, wrapping_row};
use roger_layout::{Align, Element, ElementKind, LayoutStyle};
use roger_protocol::{OrchTask, StatusRefTone};
use roger_state::features::status_chips::ReferenceChip;
use roger_state::logic::integrations::linear_issue_links::{
    split_issue_keys, split_status_refs, StatusSegment, TextSegment,
};
use roger_state::logic::integrations::linear_relations::BlockingIssue;
use roger_state::logic::threads::assignments::assigned_issue_key;
use roger_state::logic::threads::status_ref_text::is_thread_ref;
use roger_state::logic::threads::ticket_status::{linear_ticket_status, ticket_status_label};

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
            .map(|_| UiAction::OpenThreadCard(reference.to_string()))
    } else {
        ctx.state
            .reference_url(reference)
            .map(|url| UiAction::Native(NativeAction::OpenExternal(url)))
    };
    let spoken = match (&chip.status, &chip.original) {
        (Some(status), Some(original)) => format!("{}, status: {status} ({original})", chip.name),
        (Some(status), None) => format!("{}, status: {status}", chip.name),
        (None, _) => chip.name.clone(),
    };
    let preview = ctx
        .ui
        .previews(&id)
        .then(|| ctx.state.reference_preview(reference))
        .flatten()
        .and_then(|item| hover_preview(ctx, &id, &item));
    let hovered = action.is_some() && ctx.is_hovered(&id);
    let resolved = chip.status.is_some();

    let mut element = Element::row(if action.is_some() {
        Role::Button
    } else {
        Role::Badge
    })
    .with_normal_tracking()
    .with_test_id(id.clone())
    .with_label(spoken);
    if resolved {
        element = element
            .with_style(
                LayoutStyle::row()
                    .h(21.0)
                    .padding(Edges::xy(7.0, 0.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .min_w(0.0)
                    .max_w_full()
                    .shrink(1.0)
                    .clip(),
            )
            .with_border(if chip.gone {
                Border::dashed(1.0, tokens.border_medium)
            } else {
                Border::new(
                    1.0,
                    if hovered {
                        tokens.text_muted
                    } else {
                        tokens.border_medium
                    },
                )
            })
            .with_radius(6.0);
    } else {
        element = element.with_style(
            LayoutStyle::row()
                .align(Align::Center)
                .min_w(0.0)
                .max_w_full()
                .shrink(1.0)
                .clip(),
        );
    }
    if action.is_none() {
        if let Some(original) = &chip.original {
            element = element.with_tooltip(original.clone());
        }
    }
    if chip.ticket.is_some() {
        element = element.child(Element::icon(status_icon(chip.ticket), ink, 13.0));
    } else if resolved {
        let mut dot = Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
            .with_background(ink)
            .with_radius(3.0);
        if chip.tone == StatusRefTone::Live {
            dot = ctx.pulsing(dot, Wave::breathing(1.8));
        }
        element = element.child(dot);
    }
    element = element.child(
        label(
            chip.name.as_str(),
            12.5,
            FontWeight::Medium,
            if chip.gone {
                tokens.text_secondary
            } else {
                tokens.text_primary
            },
        )
        .ellipsis(),
    );
    if let Some(status) = &chip.status {
        element = element.child(
            label(status.as_str(), 11.5, FontWeight::Regular, ink)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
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
    let mut row = wrapping_row(6.0).child(
        label(name, 11.0, FontWeight::SemiBold, muted)
            .with_style(LayoutStyle::default().shrink(0.0)),
    );
    for issue in issues.iter().take(SHOWN_PER_GROUP) {
        let mut chip = status_chip(ctx, "relation", issue.identifier, issue.identifier);
        if !issue.is_open {
            chip = chip.with_effects(0.72, 0.0, 0.0);
        }
        row = row.child(chip);
    }
    let hidden = issues.len().saturating_sub(SHOWN_PER_GROUP);
    if hidden > 0 {
        row = row.child(
            label(format!("+{hidden}"), 11.0, FontWeight::Regular, muted)
                .with_style(LayoutStyle::default().shrink(0.0)),
        );
    }
    Some(row)
}

pub(crate) fn relations_strip(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    compact: bool,
) -> Option<Element> {
    let relations = ctx.state.linear_relations(assigned_issue_key(task)?);
    let blocked_by = group(ctx, "Blocked by", &relations.blocked_by);
    let blocks = group(ctx, "Blocks", &relations.blocks);
    if blocked_by.is_none() && blocks.is_none() {
        return None;
    }
    let tokens = ctx.tokens;
    let padding = if compact {
        Edges::xy(16.0, 6.0)
    } else {
        Edges::xy(22.0, 8.0)
    };
    let mut row = Element::row(Role::Region)
        .with_test_id("linear-relations")
        .with_label("Linear dependencies")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(padding)
                .gap(12.0)
                .align(Align::Center)
                .wrapping()
                .min_w(0.0)
                .shrink(0.0),
        );
    if compact {
        row = row.with_background(tokens.bg_sidebar);
    }
    if let Some(left) = blocked_by {
        row = row.child(left);
        if blocks.is_some() {
            row = row.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(1.0).h(14.0).shrink(0.0))
                    .with_background(tokens.border_subtle),
            );
        }
    }
    if let Some(right) = blocks {
        row = row.child(right);
    }
    Some(
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(row)
            .child(divider(tokens)),
    )
}

fn may_refer(text: &str) -> bool {
    ["](status:", "](artifact:", "otask_"]
        .iter()
        .any(|mark| text.contains(mark))
}

fn reference_span(
    ctx: &RenderCtx<'_>,
    thread: &str,
    segment: StatusSegment,
    base: &TextStyle,
    inert: bool,
) -> TextSpan {
    let tokens = ctx.tokens;
    let event = |event| {
        UiAction::from(DocumentsAction::Event {
            document: format!("card-text:{thread}"),
            task_id: Some(thread.to_string()),
            chat_id: None,
            event,
        })
    };
    let mut span = TextSpan::new(segment.text.as_str(), base);
    if let Some(reference) = segment.status_ref {
        if let Some(mark) = status_marks(ctx)(&reference, &segment.text) {
            let gone = mark.gone;
            apply_status_mark(&mut span, mark, tokens);
            if !inert {
                span.hover = Some(reference_hover(&reference));
                if !gone {
                    span.action = Some(event(MdEvent::OpenStatus(reference)));
                }
            }
        } else if !is_thread_ref(&reference) {
            if let Some(url) = ctx.state.reference_url(&reference) {
                span.color = tokens.accent_text;
                if !inert {
                    span.hover = Some(reference_hover(&reference));
                    span.action = Some(UiAction::Native(NativeAction::OpenExternal(url.clone())));
                    span.href = Some(url);
                }
            }
        }
    } else if let Some(artifact) = segment.artifact {
        if let Some(resolved) = ctx.state.resolve_artifact_target(&artifact, Some(thread)) {
            span.color = tokens.accent_text;
            if !inert {
                span.action = Some(event(MdEvent::OpenArtifact(resolved.id.clone())));
            }
        }
    }
    span
}

fn issue_link_span(segment: TextSegment, base: &TextStyle, ink: Color, inert: bool) -> TextSpan {
    let mut span = TextSpan::new(segment.text, base);
    if let Some(url) = segment.href {
        span.color = ink;
        if !inert {
            span.action = Some(UiAction::Native(NativeAction::OpenExternal(url.clone())));
            span.href = Some(url);
        }
    }
    span
}

pub(crate) fn issue_linked_text(
    ctx: &RenderCtx<'_>,
    text: &str,
    style: TextStyle,
    inert: bool,
) -> Element {
    let stripped = roger_state::logic::threads::status_ref_text::strip_status_refs(text);
    let cleaned = if stripped.contains("otask_") {
        let mut out = String::with_capacity(stripped.len());
        let mut rest = stripped.as_ref();
        while let Some(pos) = rest.find("otask_") {
            out.push_str(&rest[..pos]);
            let after = &rest[pos..];
            let end = after
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
                .unwrap_or(after.len());
            let id = &after[..end];
            if let Some(task) = ctx.state.task_by_id(id) {
                out.push_str(&task.title);
            } else {
                out.push_str(id);
            }
            rest = &after[end..];
        }
        out.push_str(rest);
        std::borrow::Cow::Owned(out)
    } else {
        stripped
    };
    let workspace = ctx.state.features.linear.workspace.as_ref();
    if workspace.is_some() {
        let segments = split_issue_keys(&cleaned, workspace);
        if segments.iter().any(|segment| segment.href.is_some()) {
            let spans = segments
                .into_iter()
                .map(|segment| issue_link_span(segment, &style, ctx.tokens.accent_text, inert))
                .collect();
            return Element::rich_text(RichText::new(&style, spans));
        }
    }
    Element::text(cleaned.into_owned(), style)
}

pub(crate) fn status_linked_text(
    ctx: &RenderCtx<'_>,
    thread: &str,
    text: &str,
    style: TextStyle,
    inert: bool,
) -> Element {
    let workspace = ctx.state.features.linear.workspace.as_ref();
    if may_refer(text) || workspace.is_some() {
        let segments = split_status_refs(text, workspace);
        let linked = segments
            .iter()
            .any(|segment| segment.status_ref.is_some() || segment.artifact.is_some());
        if linked {
            let spans = segments
                .into_iter()
                .map(|segment| reference_span(ctx, thread, segment, &style, inert))
                .collect();
            return Element::rich_text(RichText::new(&style, spans));
        }
    }
    Element::text(text, style)
}

pub(crate) fn chip_references(
    ctx: &RenderCtx<'_>,
    thread: &str,
    element: &mut Element,
    inert: bool,
) {
    let inert = inert || element.action.is_some();
    let plain = match &element.kind {
        ElementKind::Text { text, style } => Some((text.as_str(), style.clone(), None)),
        ElementKind::RichText { text, select }
            if text.spans.len() == 1
                && text.spans[0].action.is_none()
                && text.spans[0].href.is_none()
                && text.spans[0].chip.is_none()
                && text.spans[0].pill.is_none() =>
        {
            let span = &text.spans[0];
            Some((
                span.text.as_str(),
                TextStyle {
                    font: span.font,
                    size: span.size,
                    weight: span.weight,
                    line_height: text.line_height,
                    color: span.color,
                    align: text.align,
                    wrap: text.wrap,
                },
                select.clone(),
            ))
        }
        _ => None,
    };
    if let Some((text, style, select)) = plain {
        let workspace = ctx.state.features.linear.workspace.as_ref();
        let spans: Option<Vec<TextSpan>> = if may_refer(text) {
            let segments = split_status_refs(text, workspace);
            let spans = segments
                .into_iter()
                .map(|segment| reference_span(ctx, thread, segment, &style, inert));
            Some(spans.collect())
        } else if element.role == Role::Heading && workspace.is_some() {
            let segments = split_issue_keys(text, workspace);
            let linked = segments.iter().any(|segment| segment.href.is_some());
            let spans = segments
                .into_iter()
                .map(|segment| issue_link_span(segment, &style, ctx.tokens.accent_text, inert));
            linked.then(|| spans.collect())
        } else {
            None
        };
        if let Some(spans) = spans {
            element.kind = ElementKind::RichText {
                text: Arc::new(RichText::new(&style, spans)),
                select,
            };
        }
    }
    if may_refer(&element.label) {
        element.label = split_status_refs(&element.label, None)
            .into_iter()
            .map(|segment| segment.text)
            .collect();
    }
    for child in &mut element.children {
        chip_references(ctx, thread, child, inert);
    }
}

pub(crate) fn inline_preview(ctx: &RenderCtx<'_>) -> Option<Element> {
    let anchor = ctx
        .hovered_test_id
        .filter(|id| hovered_reference(id).is_some() && ctx.ui.previews(id))
        .or_else(|| {
            ctx.ui
                .active_preview_anchor()
                .filter(|id| hovered_reference(id).is_some())
        })?;
    let reference = hovered_reference(anchor)?;
    hover_preview(ctx, anchor, &ctx.state.reference_preview(reference)?)
}

pub(crate) fn md_options<'a>(ctx: &'a RenderCtx<'a>) -> roger_text::md::MdOptions<'a> {
    let issues = ctx
        .state
        .features
        .linear
        .workspace
        .as_ref()
        .filter(|ws| !ws.url_key.is_empty() && !ws.team_keys.is_empty())
        .map(|ws| roger_text::md::IssueLinks {
            url_key: &ws.url_key,
            team_keys: &ws.team_keys,
        });
    roger_text::md::MdOptions {
        issues,
        ..roger_text::md::MdOptions::default()
    }
}

pub(crate) fn status_marks<'a>(
    ctx: &'a RenderCtx<'_>,
) -> impl Fn(&str, &str) -> Option<StatusMark> + 'a {
    |reference, written| {
        let hovered = ctx
            .hovered_test_id
            .and_then(hovered_reference)
            .is_some_and(|hovered| hovered.eq_ignore_ascii_case(reference));
        let chip = ctx.state.reference_chip(reference, written);
        if let Some(status) = chip.status.clone() {
            return Some(StatusMark {
                text: chip.name.clone(),
                status: Some(status),
                tone: tone_color(&chip, ctx.tokens),
                icon: chip.ticket.map(|t| status_icon(Some(t))),
                gone: chip.gone,
                hovered,
            });
        }
        if !is_thread_ref(reference) {
            if let Some(issue) = ctx.state.linear_issue(reference) {
                let ticket =
                    linear_ticket_status(issue.status_type.as_deref(), &issue.status);
                let status = ticket_status_label(ticket, &issue.status).to_string();
                return Some(StatusMark {
                    text: written.to_string(),
                    status: Some(status),
                    tone: status_color(ticket, ctx.tokens),
                    icon: ticket.map(|t| status_icon(Some(t))),
                    gone: false,
                    hovered,
                });
            }
        }
        None
    }
}

pub(crate) fn chat_status_marks<'a>(
    ctx: &'a RenderCtx<'_>,
) -> impl Fn(&str, &str) -> Option<StatusMark> + 'a {
    let marks = status_marks(ctx);
    move |reference, written| {
        let mut mark = marks(reference, written)?;
        if is_thread_ref(reference) {
            if let Some(ticket) = ctx.state.thread_ticket(reference) {
                mark.text = ticket;
            }
        }
        Some(mark)
    }
}
