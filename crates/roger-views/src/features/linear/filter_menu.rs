use crate::main_view::RenderCtx;
use roger_core::{
    Color, CursorKind, Edges, FontWeight, IconKind, LinearAction, LinearFacet, Role, UiAction,
};
use roger_kit::{label, popover, scroll_area, spacer};
use roger_layout::{Align, Element, Justify, LayoutStyle, Placement, Side};
use roger_protocol::{LinearIssueRef, LinearIssueScope};
use roger_state::features::linear::LINEAR_FILTER_MENU;
use roger_state::logic::integrations::linear_pane::{
    linear_filter_options, LinearFacet as Facet, LinearFilterOption, LINEAR_NONE_ID,
};

const PLACEMENT: Placement = Placement {
    side: Side::Right,
    align: Align::Start,
    offset: 8.0,
};

struct Entry<'a> {
    id: String,
    name: &'a str,
    role: Role,
    checked: Option<bool>,
    count: Option<usize>,
    action: Option<UiAction>,
}

fn entry(ctx: &RenderCtx<'_>, entry: Entry<'_>) -> Element {
    let tokens = ctx.tokens;
    let disabled = entry.action.is_none();
    let empty = entry.count == Some(0);
    let ink = if disabled || empty {
        tokens.text_muted
    } else {
        tokens.text_primary
    };
    let tick = if entry.checked == Some(true) {
        tokens.accent_text
    } else {
        Color::TRANSPARENT
    };
    let mut row = Element::row(entry.role)
        .with_test_id(entry.id.clone())
        .with_label(entry.name)
        .with_checked(entry.checked)
        .with_disabled(disabled)
        .with_focusable(!disabled)
        .with_cursor(if disabled {
            CursorKind::Default
        } else {
            CursorKind::Pointer
        })
        .with_tooltip(entry.name)
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .h(26.0)
                .padding(Edges::new(0.0, 7.0, 0.0, 4.0))
                .gap(6.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .child(
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w(16.0)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .shrink(0.0),
                )
                .child(Element::icon(IconKind::Check, tick, 12.0)),
        )
        .child(label(entry.name, 11.0, FontWeight::Medium, ink).ellipsis())
        .child(spacer());
    if let Some(count) = entry.count {
        row = row.child(label(
            count.to_string(),
            10.0,
            FontWeight::Regular,
            tokens.text_muted,
        ));
    }
    if !disabled && (ctx.is_hovered(&entry.id) || ctx.ui.is_focused(&entry.id)) {
        row = row.with_background(tokens.text_primary.with_alpha(0.08));
    }
    match entry.action {
        Some(action) => row.with_action(action),
        None => row,
    }
}

fn group(ctx: &RenderCtx<'_>, title: &str, rows: impl Iterator<Item = Element>) -> Element {
    Element::column(Role::Region)
        .with_label(title)
        .with_style(LayoutStyle::column().w_full().gap(1.0).shrink(0.0))
        .child(
            Element::row(Role::Heading)
                .with_label(title)
                .with_style(LayoutStyle::row().px(7.0).py(2.0))
                .child(label(
                    title.to_uppercase(),
                    9.5,
                    FontWeight::SemiBold,
                    ctx.tokens.text_muted,
                )),
        )
        .children(rows)
}

fn facet_rows(ctx: &RenderCtx<'_>, facet: LinearFacet, options: &[LinearFilterOption]) -> Element {
    let (title, key) = match facet {
        LinearFacet::Initiatives => ("Initiative", "initiative"),
        LinearFacet::Projects => ("Project", "project"),
    };
    let rows = options.iter().map(|option| {
        let reference = LinearIssueRef {
            id: option.id.to_string(),
            name: option.name.to_string(),
        };
        entry(
            ctx,
            Entry {
                id: format!("linear-filter-{key}-{}", option.id),
                name: option.name,
                // why: choosing a menu item closes the menu, and ticking several must not.
                role: Role::Switch,
                checked: Some(option.selected),
                count: Some(option.count),
                action: Some(LinearAction::ToggleFilter { facet, reference }.into()),
            },
        )
    });
    group(ctx, title, rows)
}

pub(super) fn menu(ctx: &RenderCtx<'_>) -> Option<Element> {
    popover(ctx.ui, LINEAR_FILTER_MENU, PLACEMENT, ctx.tokens, || {
        let state = ctx.state;
        let filters = state.linear_filters();
        let active = !filters.projects.is_empty()
            || !filters.initiatives.is_empty()
            || state.features.linear.ready_only;
        let scope = state.linear_scope();
        let clear = entry(
            ctx,
            Entry {
                id: "linear-filter-clear".to_string(),
                name: "Clear filters",
                role: Role::Button,
                checked: None,
                count: None,
                action: active.then(|| LinearAction::ClearFilters.into()),
            },
        );
        let assignees = [
            ("linear-filter-me", "Assigned to me", LinearIssueScope::Me),
            ("linear-filter-all", "All issues", LinearIssueScope::All),
        ];
        let assignees = assignees.into_iter().map(|(id, name, row)| {
            entry(
                ctx,
                Entry {
                    id: id.to_string(),
                    name,
                    role: Role::MenuItem,
                    checked: Some(scope == row),
                    count: None,
                    action: Some(LinearAction::SetScope(row).into()),
                },
            )
        });
        let mut menu = scroll_area(ctx.ui, "linear-filter-list", ctx.tokens)
            .with_role(Role::Menu)
            .with_label("Filter Linear issues")
            .arrow_navigation(false)
            .with_style(
                LayoutStyle::column()
                    .w(232.0)
                    .max_h((ctx.viewport.height - 16.0).min(440.0))
                    .p(4.0)
                    .gap(8.0)
                    .clip(),
            )
            .child(clear)
            .child(group(ctx, "Assignee", assignees));
        for (facet, logic) in [
            (LinearFacet::Initiatives, Facet::Initiatives),
            (LinearFacet::Projects, Facet::Projects),
        ] {
            let options = linear_filter_options(&state.linear_issues, &filters, logic);
            if options
                .iter()
                .any(|option| option.id != LINEAR_NONE_ID || option.selected)
            {
                menu = menu.child(facet_rows(ctx, facet, &options));
            }
        }
        menu
    })
}
