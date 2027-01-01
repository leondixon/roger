use super::shell::prose;
use crate::features::dock::live_spinner;
use crate::features::widgets::small_button;
use crate::main_view::RenderCtx;
use roger_core::{
    arc_path, Border, Color, CursorKind, Edges, FontWeight, IconKind, InspectorAction, PaintCommand,
    Point, Role, Stroke,
};
use roger_kit::{label, ButtonVariant};
use roger_layout::{AbsoluteInset, Align, Element, LayoutStyle};
use roger_protocol::{derive_live_task_breakdown, OrchTask, OrchTaskStep, StepState};

const WINDOW_THRESHOLD: usize = 8;
const WINDOW_RADIUS: usize = 2;
const ICON_SLOT: f32 = 14.0;

pub(super) fn progress(ctx: &RenderCtx<'_>, task: &OrchTask) -> Option<Element> {
    let derived;
    let steps: &[OrchTaskStep] = if !task.steps.is_empty() {
        task.steps.as_slice()
    } else if task.status.is_live() {
        derived = ctx
            .state
            .features
            .inspector
            .tool_calls
            .get(&task.id)
            .map(|calls| derive_live_task_breakdown(calls))
            .unwrap_or_default();
        if derived.len() >= 2 || derived.iter().any(|s| s.state.is_terminal()) {
            derived.as_slice()
        } else {
            return None;
        }
    } else {
        return None;
    };
    let live = task.status.is_live();
    let expanded = ctx.state.step_list_expanded(&task.id);
    let compact = ctx.is_compact();
    let done = steps.iter().filter(|s| s.state.is_done()).count();
    let current = current_index(steps);

    let mut section = Element::column(Role::Region)
        .with_test_id("card-progress")
        .with_label(format!("Progress, {done} of {}", steps.len()))
        .with_style(LayoutStyle::column().w_full().gap(2.0).shrink(0.0));

    let list_visible = if live && !compact { true } else { expanded };
    if live && compact && !expanded {
        let summary = format!("{done} of {} · {}", steps.len(), steps[current].label);
        return Some(section.child(toggle(ctx, task, &summary, false)));
    }
    let heading = format!("Progress · {done} of {}", steps.len());
    if live && !compact {
        section = section.child(live_header(ctx, task, steps.len(), &heading, expanded));
    } else {
        section = section.child(toggle(ctx, task, &heading, expanded));
    }
    if !list_visible {
        return Some(section);
    }
    let range = if live && !compact && !expanded && steps.len() > WINDOW_THRESHOLD {
        current.saturating_sub(WINDOW_RADIUS)..(current + WINDOW_RADIUS + 1).min(steps.len())
    } else {
        0..steps.len()
    };
    Some(section.children(steps[range].iter().map(|step| step_row(ctx, task, step))))
}

fn current_index(steps: &[OrchTaskStep]) -> usize {
    steps
        .iter()
        .position(|s| s.state == StepState::InProgress)
        .or_else(|| steps.iter().position(|s| !s.state.is_terminal()))
        .unwrap_or(steps.len() - 1)
}

fn toggle(ctx: &RenderCtx<'_>, task: &OrchTask, text: &str, open: bool) -> Element {
    let tokens = ctx.tokens;
    let id = "card-progress-toggle";
    let hovered = ctx.is_hovered(id);
    let focused = ctx.is_focused(id);
    let fg = if hovered {
        tokens.text_primary
    } else {
        tokens.text_secondary
    };
    let mut text_el = label(text, tokens.size_xs, FontWeight::Medium, fg).ellipsis();
    text_el.style.flex_shrink = 1.0;
    text_el.style.min_width = roger_layout::Dim::Px(0.0);
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(text)
        .with_checked(Some(open))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(28.0)
                .px(4.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .with_background(if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_sm)
        .with_action(InspectorAction::ToggleStepList(task.id.clone()).into())
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(Element::icon(
            if open {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            fg,
            13.0,
        ))
        .child(Element::icon(IconKind::ListChecks, fg, 12.0))
        .child(text_el)
}

fn live_header(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    total: usize,
    heading: &str,
    expanded: bool,
) -> Element {
    let tokens = ctx.tokens;
    let mut row = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(24.0)
                .px(4.0)
                .gap(6.0)
                .shrink(0.0)
                .align(Align::Center),
        )
        .child(Element::icon(IconKind::ListChecks, tokens.text_secondary, 12.0))
        .child(label(
            heading,
            tokens.size_xs,
            FontWeight::Medium,
            tokens.text_secondary,
        ));
    if total > WINDOW_THRESHOLD {
        let mut spacer = Element::row(Role::Region).with_style(LayoutStyle::row().grow(1.0));
        spacer.style.min_width = roger_layout::Dim::Px(0.0);
        row = row.child(spacer).child(small_button(
            ctx,
            "card-progress-show-all",
            if expanded {
                "Show fewer".to_string()
            } else {
                format!("Show all {total}")
            },
            ButtonVariant::Ghost,
            None,
            InspectorAction::ToggleStepList(task.id.clone()).into(),
        ));
    }
    row
}

fn state_name(state: StepState) -> &'static str {
    match state {
        StepState::Pending => "pending",
        StepState::InProgress => "in progress",
        StepState::Completed => "completed",
        StepState::Skipped => "skipped",
        StepState::Failed => "failed",
    }
}

fn ring(size: f32, color: Color) -> Element {
    let center = Point::new(size * 0.5, size * 0.5);
    let path = arc_path(center, (size - 1.5) * 0.5, 0.0, std::f32::consts::TAU);
    let cmd = PaintCommand::Path {
        path: path.into(),
        fill: None,
        stroke: Some(Stroke::new(1.0, color)),
    };
    Element::container(Role::Region)
        .with_style(LayoutStyle::default().w(size).h(size).shrink(0.0))
        .child(
            Element::drawing(vec![cmd])
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
}

fn step_row(ctx: &RenderCtx<'_>, task: &OrchTask, step: &OrchTaskStep) -> Element {
    let tokens = ctx.tokens;
    let id = format!("card-progress-step-{}", step.id);
    let hovered = ctx.is_hovered(&id);
    let focused = ctx.is_focused(&id);
    let (icon, ink, weight) = match step.state {
        StepState::Pending => (
            ring(12.0, tokens.text_muted),
            tokens.text_secondary,
            FontWeight::Regular,
        ),
        StepState::InProgress => (
            live_spinner(ctx, 12.0, tokens.success),
            tokens.text_strong,
            FontWeight::Bold,
        ),
        StepState::Completed => (
            Element::icon(IconKind::Check, tokens.text_muted, 12.0),
            tokens.text_muted,
            FontWeight::Regular,
        ),
        StepState::Skipped => (
            Element::icon(IconKind::Minus, tokens.text_muted, 12.0),
            tokens.text_muted.with_alpha(0.7),
            FontWeight::Regular,
        ),
        StepState::Failed => (
            Element::icon(IconKind::AlertTriangle, tokens.warning, 12.0),
            tokens.warning,
            FontWeight::Medium,
        ),
    };
    let mut words = prose(step.label.clone(), tokens.size_xs, weight, ink).max_lines(2);
    words.style.flex_grow = 1.0;
    words.style.flex_shrink = 1.0;
    words.style.min_width = roger_layout::Dim::Px(0.0);
    let focused_row = ctx
        .state
        .focused_step_message(&task.id)
        .zip(step.anchor_message_id.as_deref())
        .is_some_and(|(focus, anchor)| focus == anchor);
    Element::row(Role::Button)
        .with_test_id(id)
        .with_label(format!("{}, {}", step.label, state_name(step.state)))
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(26.0)
                .padding(Edges::xy(4.0, 3.0))
                .gap(8.0)
                .shrink(0.0)
                .align(Align::Start),
        )
        .with_background(if hovered || focused_row {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        })
        .with_border(Border::new(
            1.0,
            if focused {
                tokens.focus_ring
            } else {
                Color::TRANSPARENT
            },
        ))
        .with_radius(tokens.radius_sm)
        .with_action(
            InspectorAction::OpenStep {
                task_id: task.id.clone(),
                message_id: step.anchor_message_id.clone(),
            }
            .into(),
        )
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(ICON_SLOT)
                        .h(ICON_SLOT + 2.0)
                        .align(Align::Center)
                        .justify(roger_layout::Justify::Center)
                        .padding(Edges::new(1.0, 0.0, 0.0, 0.0))
                        .shrink(0.0),
                )
                .child(icon),
        )
        .child(words)
}
