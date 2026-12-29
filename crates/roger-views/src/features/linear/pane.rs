use super::{ellipsize, status_color, status_icon, tag};
use super::{filter_menu, popover};
use crate::features::settings::widgets::mix;
use crate::main_view::RenderCtx;
use roger_core::{
    AnchorTo, Border, Color, CursorKind, DockAction, Ease, Edges, FontWeight, IconKind,
    LinearAction, Role, SettingsSection, Shadow, UiAction, UiCommand,
};
use roger_kit::{divider, label, paragraph, scroll_area, spacer, virtual_list};
use roger_layout::{AbsoluteInset, Align, Element, Justify, LayoutStyle};
use roger_protocol::{LinearAssignedIssue, LinearErrorCode, LinearIssueScope};
use roger_state::features::linear::{linear_row_id, LINEAR_FILTER_MENU, LINEAR_ISSUE_POPOVER};
use roger_state::logic::integrations::linear_pane::{
    find_linear_thread_links, format_linear_age, format_linear_pill_text, is_linear_group_expanded,
    leading_linear_group, linear_priority_label, summarize_issue_dependencies, LinearPaneGroup,
    LinearThreadLink,
};
use roger_state::logic::threads::threads_hud::ThreadHudGroup;
use roger_state::logic::threads::ticket_status::original_status_name;
use std::collections::HashMap;

const WIDTH: f32 = 264.0;
const EDGE: f32 = 16.0;
// why: the settings and models buttons sit underneath.
const BOTTOM: f32 = 52.0;
const LIFTED_BOTTOM: f32 = 122.0;
const TOP_CLEARANCE: f32 = 178.0;
const MAX_HEIGHT: f32 = 560.0;

fn is_linear_pane_id(id: &str) -> bool {
    id.starts_with("linear-") && id != "linear-pill"
}

fn bottom(ctx: &RenderCtx<'_>) -> f32 {
    if crate::features::shell::bottom_left_lifted(ctx) {
        LIFTED_BOTTOM
    } else {
        BOTTOM
    }
}

fn close(overlay: bool) -> UiAction {
    if overlay {
        UiAction::ToggleLinearPane
    } else {
        LinearAction::SetPaneCollapsed(true).into()
    }
}

pub(super) fn pill(ctx: &RenderCtx<'_>, beside: bool) -> Element {
    let tokens = ctx.tokens;
    let card_keys = roger_state::AppState::linear_card_keys_from(ctx.deck_cards());
    let listing = ctx.state.linear_listing(&card_keys);
    let text = format_linear_pill_text(&listing.groups, ctx.state.linear_loaded());
    let status = leading_linear_group(&listing.groups).and_then(|group| group.status);
    let filters = ctx.state.linear_filters();
    let filtered = !filters.projects.is_empty() || !filters.initiatives.is_empty();
    let show = if beside {
        LinearAction::SetPaneCollapsed(false).into()
    } else {
        UiAction::ToggleLinearPane
    };
    let hovered = ctx.is_hovered("linear-pill");
    let target_bottom = bottom(ctx);
    let anim_bottom = ctx.ui.motion.value("linear-pill:bottom", target_bottom);
    let mut pill = Element::row(Role::Button)
        .with_test_id("linear-pill")
        .with_label(text.clone())
        .with_tooltip(if filtered {
            "Show filtered Linear issues (⌘⇧\\)"
        } else {
            "Show Linear issues (⌘⇧\\)"
        })
        .with_action(show)
        .with_focusable(true)
        .with_cursor(CursorKind::Pointer)
        .with_radius(999.0)
        .with_style(
            LayoutStyle::row()
                .pos_absolute(AbsoluteInset::bl(anim_bottom, EDGE))
                .h(28.0)
                .px(9.0)
                .gap(7.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .with_motion("linear-pill:bottom", target_bottom, target_bottom, 180, Ease::Out)
        .child(Element::icon(
            status_icon(status),
            status_color(status, tokens),
            12.0,
        ))
        .child(label(
            text,
            11.0,
            FontWeight::Medium,
            if hovered {
                tokens.text_primary
            } else {
                tokens.text_muted
            },
        ));
    if filtered {
        pill = pill.child(Element::icon(IconKind::Filter, tokens.text_muted, 10.0));
    }
    pill = pill.child(Element::icon(IconKind::ChevronUp, tokens.text_muted, 12.0));
    if hovered {
        pill = pill.with_background(tokens.sidebar_row_hover);
    }
    pill
}

struct Pane<'a, 's> {
    ctx: &'a RenderCtx<'s>,
    links_by_key: HashMap<&'s str, Vec<LinearThreadLink<'s>>>,
    shown: usize,
}

pub(super) fn pane(ctx: &RenderCtx<'_>, overlay: bool) -> Element {
    let state = ctx.state;
    let tokens = ctx.tokens;
    let card_keys = roger_state::AppState::linear_card_keys_from(ctx.deck_cards());
    let listing = state.linear_listing(&card_keys);
    let mut links_by_key: HashMap<&str, Vec<LinearThreadLink<'_>>> = HashMap::new();
    for task in &state.tasks {
        if let Some(work_key) = task.work_key.as_deref() {
            if !links_by_key.contains_key(work_key) {
                let found = find_linear_thread_links(&state.tasks, work_key, &card_keys);
                if !found.is_empty() {
                    links_by_key.insert(work_key, found);
                }
            }
        }
    }
    let view = Pane {
        ctx,
        links_by_key,
        shown: listing.shown,
    };
    let all = state.linear_scope() == LinearIssueScope::All;
    let error = state.features.linear.error.as_ref().map(|error| error.code);
    let can_filter = !matches!(
        error,
        Some(LinearErrorCode::NotConfigured | LinearErrorCode::Auth)
    );
    let target_bottom = bottom(ctx);
    let anim_bottom = ctx.ui.motion.value("linear-pane:bottom", target_bottom);
    let lifted = crate::features::shell::bottom_left_lifted(ctx);
    let clearance = match (overlay, lifted) {
        (true, true) => 170.0,
        (true, false) => 100.0,
        (false, true) => 248.0,
        (false, false) => TOP_CLEARANCE,
    };
    let canvas_h = (ctx.viewport.height - 50.0).max(200.0);
    let height = (canvas_h - clearance).clamp(160.0, MAX_HEIGHT);
    let mut pane = Element::column(Role::Region)
        .with_test_id("linear-pane")
        .with_label(if all {
            "All Linear issues"
        } else {
            "My Linear issues"
        })
        .with_radius(tokens.radius_lg)
        .with_style(
            LayoutStyle::column()
                .pos_absolute(AbsoluteInset::bl(anim_bottom, EDGE))
                .w(WIDTH)
                .max_h(height)
                .clip(),
        )
        .with_motion("linear-pane:bottom", target_bottom, target_bottom, 180, Ease::Out)
        .child(view.header(overlay, can_filter))
        .children(view.notice())
        .child(view.body(&listing.groups, overlay));
    if overlay {
        pane = pane
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_shadow(Shadow {
                offset_x: 0.0,
                offset_y: 8.0,
                blur: 24.0,
                spread: 0.0,
                color: tokens.shadow_pop,
            })
            .on_escape(UiAction::ToggleLinearPane);
    } else if matches!(
        state.canvas_style,
        roger_core::CanvasStyle::Orbit25 | roger_core::CanvasStyle::Orbit25Light
    ) && !state.prefs.plain_view
    {
        let wash = tokens.bg_chat.with_alpha(0.86);
        pane = pane.with_background(wash).with_shadow(Shadow {
            offset_x: 0.0,
            offset_y: 0.0,
            blur: 0.0,
            spread: 8.0,
            color: wash,
        });
    }
    if can_filter {
        pane = pane.child(view.footer()).children(filter_menu::menu(ctx));
    }
    pane.children(popover::popover(ctx))
}

impl Pane<'_, '_> {
    fn icon_button(
        &self,
        id: &str,
        name: &str,
        tip: &str,
        icon: IconKind,
        icon_size: f32,
        action: Option<UiAction>,
    ) -> Element {
        let tokens = self.ctx.tokens;
        let hovered = self.ctx.is_hovered(id) && action.is_some();
        let mut button = Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_tooltip(tip)
            .with_disabled(action.is_none())
            .with_focusable(action.is_some())
            .with_cursor(CursorKind::Pointer)
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .w(22.0)
                    .h(22.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                icon,
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                },
                icon_size,
            ));
        if hovered {
            button = button.with_background(tokens.bg_surface_hover);
        }
        match action {
            Some(action) => button.with_action(action),
            None => button,
        }
    }

    fn pill_button(&self, id: &str, name: String, text: &str, on: bool) -> Element {
        let tokens = self.ctx.tokens;
        let ink = if on {
            tokens.accent_text
        } else if self.ctx.is_hovered(id) {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(name)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(999.0)
            .with_border(Border::new(
                1.0,
                if on {
                    tokens.accent_border
                } else {
                    tokens.border_subtle
                },
            ))
            .with_background(if on {
                tokens.accent_soft
            } else {
                Color::TRANSPARENT
            })
            .with_style(
                LayoutStyle::row()
                    .h(18.0)
                    .px(7.0)
                    .gap(4.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(label(text, 9.5, FontWeight::Medium, ink))
    }

    fn age(&self) -> String {
        let linear = &self.ctx.state.features.linear;
        format_linear_age(linear.loaded_at_ms, self.ctx.state.now_ms)
    }

    fn header(&self, overlay: bool, can_filter: bool) -> Element {
        let state = self.ctx.state;
        let tokens = self.ctx.tokens;
        let linear = &state.features.linear;
        let filters = state.linear_filters();
        let count = filters.projects.len() + filters.initiatives.len();

        let pane_active = overlay
            || state.linear_loading()
            || self.ctx.hovered_test_id.is_some_and(is_linear_pane_id)
            || self.ctx.focused_test_id.is_some_and(is_linear_pane_id);

        let mut title = Element::row(Role::Heading)
            .with_label("Linear")
            .with_style(LayoutStyle::row().gap(5.0).align(Align::Center))
            .child(label(
                "Linear",
                11.0,
                FontWeight::Medium,
                if pane_active {
                    tokens.text_secondary
                } else {
                    tokens.text_muted
                },
            ));
        if state.linear_scope() == LinearIssueScope::All {
            title = title.child(label("All", 10.0, FontWeight::Medium, tokens.accent_text));
        }
        if state.linear_loaded() {
            let total = state.linear_issues.len();
            let text = if count > 0 || linear.ready_only {
                format!("{} of {total}", self.shown)
            } else {
                total.to_string()
            };
            title = title.child(label(
                text,
                10.0,
                FontWeight::Medium,
                tokens.text_muted.with_alpha(0.68),
            ));
        }

        let loading = state.linear_loading();
        let target_op = if pane_active { 1.0 } else { 0.0 };
        let actions_op = self.ctx.ui.motion.value("linear:head-actions", target_op);
        let actions = Element::row(Role::Region)
            .with_style(LayoutStyle::row().gap(2.0).align(Align::Center).shrink(0.0))
            .with_motion("linear:head-actions", target_op, target_op, 100, Ease::Out)
            .with_effects(actions_op, 0.0, 0.0)
            .child(self.icon_button(
                "linear-pane-refresh",
                "Refresh Linear issues",
                "Refresh",
                if loading {
                    IconKind::Loader2
                } else {
                    IconKind::Refresh
                },
                11.0,
                (!loading).then(|| LinearAction::Refresh.into()),
            ))
            .child(self.icon_button(
                "linear-pane-close",
                "Collapse Linear pane",
                "Collapse Linear (⌘⇧\\)",
                IconKind::ChevronDown,
                13.0,
                Some(close(overlay)),
            ));
        let top = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(22.0)
                    .gap(2.0)
                    .align(Align::Center),
            )
            .child(title)
            .child(spacer())
            .child(actions);

        let mut header = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(if overlay {
                        Edges::new(8.0, 8.0, 6.0, 11.0)
                    } else {
                        Edges::new(4.0, 4.0, 4.0, 7.0)
                    })
                    .gap(4.0)
                    .shrink(0.0),
            )
            .child(top);

        let age = self.age();
        if can_filter || !age.is_empty() {
            let mut sub = Element::row(Role::Region)
                .with_test_id("linear-filter-row")
                .with_style(LayoutStyle::row().w_full().gap(4.0).align(Align::Center));
            if can_filter {
                let ready = self
                    .pill_button(
                        "linear-ready-filter",
                        "Ready".to_string(),
                        "Ready",
                        linear.ready_only,
                    )
                    .with_tooltip("Show only unblocked issues with no open thread")
                    .with_selected(linear.ready_only)
                    .with_action(LinearAction::ToggleReady.into());
                let open = self.ctx.ui.popovers.is_open(LINEAR_FILTER_MENU);
                let name = if count > 0 {
                    format!("Filter Linear issues, {count} active")
                } else {
                    "Filter Linear issues".to_string()
                };
                let filter_on = count > 0 || open;
                let filter_ink = if filter_on {
                    tokens.accent_text
                } else if self.ctx.is_hovered("linear-filter-btn") {
                    tokens.text_primary
                } else {
                    tokens.text_muted
                };
                let mut filter = self
                    .pill_button("linear-filter-btn", name, "Filter", filter_on)
                    .with_action(UiAction::Ui(UiCommand::TogglePopover {
                        id: LINEAR_FILTER_MENU.into(),
                        anchor: AnchorTo::Node("linear-filter-row".into()),
                    }));
                filter
                    .children
                    .insert(0, Element::icon(IconKind::Filter, filter_ink, 10.0));
                if count > 0 {
                    filter = filter.child(label(
                        count.to_string(),
                        9.5,
                        FontWeight::Medium,
                        tokens.accent_text,
                    ));
                }
                sub = sub.child(ready).child(filter);
            }
            sub = sub.child(spacer());
            if !age.is_empty() {
                sub = sub.child(label(age, 10.0, FontWeight::Regular, tokens.text_muted));
            }
            header = header.child(sub);
        }
        header
    }

    fn notice(&self) -> Option<Element> {
        let tokens = self.ctx.tokens;
        let error = self.ctx.state.features.linear.error.as_ref()?;
        if !self.ctx.state.linear_loaded() {
            return None;
        }
        let lead = if error.code == LinearErrorCode::RateLimited {
            "Linear rate limit reached."
        } else {
            "Couldn’t refresh Linear issues."
        };
        let age = self.age();
        let text = if age.is_empty() {
            lead.to_string()
        } else {
            format!("{lead} Showing issues from {age}.")
        };
        let mut notice = Element::column(Role::Alert)
            .with_test_id("linear-notice")
            .with_label(text.clone())
            .with_style(LayoutStyle::column().w_full().px(7.0).gap(2.0).shrink(0.0))
            .child(paragraph(text, 10.0, tokens.warning, 1.35));
        if error.code == LinearErrorCode::Upstream {
            notice = notice.child(paragraph(
                ellipsize(&error.message, 200),
                10.0,
                tokens.text_muted,
                1.35,
            ));
        }
        Some(notice)
    }

    fn message(
        &self,
        title: &str,
        detail: Option<String>,
        button: Option<(&str, &str, UiAction)>,
    ) -> Element {
        let tokens = self.ctx.tokens;
        let mut card = Element::column(Role::Region)
            .with_test_id("linear-message")
            .with_label(title)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .p(10.0)
                    .gap(3.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_surface)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_md)
            .child(Element::text(
                title,
                roger_core::TextStyle {
                    font: roger_core::FontKind::Sans,
                    size: 11.0,
                    weight: FontWeight::Medium,
                    line_height: 1.45,
                    color: tokens.text_primary,
                    align: roger_core::TextAlign::Left,
                    wrap: true,
                },
            ));
        if let Some(detail) = detail {
            card = card.child(paragraph(detail, 11.0, tokens.text_secondary, 1.45));
        }
        if let Some((id, text, action)) = button {
            let hovered = self.ctx.is_hovered(id);
            let btn = Element::row(Role::Button)
                .with_test_id(id)
                .with_label(text)
                .with_action(action)
                .with_focusable(true)
                .with_cursor(CursorKind::Pointer)
                .with_radius(tokens.radius_sm)
                .with_background(if hovered {
                    tokens.bg_surface_active
                } else {
                    tokens.bg_surface_hover
                })
                .with_border(Border::new(
                    1.0,
                    if hovered {
                        tokens.border_strong
                    } else {
                        tokens.border_medium
                    },
                ))
                .with_style(LayoutStyle::row().h(22.0).px(8.0).align(Align::Center))
                .child(label(
                    text,
                    11.0,
                    FontWeight::Medium,
                    if hovered {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                ));
            card = card.child(
                Element::row(Role::Region)
                    .with_style(LayoutStyle::row().margin(roger_core::Edges::new(5.0, 0.0, 0.0, 0.0)))
                    .child(btn),
            );
        }
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().p(4.0).shrink(0.0))
            .child(card)
    }

    fn empty_state(&self) -> Option<Element> {
        let state = self.ctx.state;
        let linear = &state.features.linear;
        let settings = || {
            Some((
                "linear-open-settings",
                "Settings",
                UiAction::OpenSettings(SettingsSection::Integrations),
            ))
        };
        let error = linear.error.as_ref();
        match error.map(|error| error.code) {
            Some(LinearErrorCode::NotConfigured) => {
                return Some(self.message(
                    "Connect Linear",
                    Some("Add an API key to see issues assigned to you.".into()),
                    settings(),
                ))
            }
            Some(LinearErrorCode::Auth) => {
                return Some(self.message("Linear rejected the API key", None, settings()))
            }
            _ => {}
        }
        if !state.linear_loaded() {
            let Some(error) = error else {
                return Some(
                    Element::row(Role::Region)
                        .with_test_id("linear-loading")
                        .with_label("Loading Linear issues")
                        .with_style(
                            LayoutStyle::row()
                                .w_full()
                                .p(12.0)
                                .gap(6.0)
                                .justify(Justify::Center)
                                .align(Align::Center),
                        )
                        .child(Element::icon(
                            IconKind::Loader2,
                            self.ctx.tokens.text_muted,
                            14.0,
                        ))
                        .child(label(
                            "Loading…",
                            11.0,
                            FontWeight::Regular,
                            self.ctx.tokens.text_muted,
                        )),
                );
            };
            let title = if error.code == LinearErrorCode::RateLimited {
                "Linear rate limit reached"
            } else {
                "Couldn’t load Linear issues"
            };
            let detail =
                (error.code == LinearErrorCode::Upstream).then(|| ellipsize(&error.message, 200));
            let retry = ("linear-retry", "Retry", LinearAction::Refresh.into());
            return Some(self.message(title, detail, Some(retry)));
        }
        if state.linear_issues.is_empty() {
            let title = if state.linear_scope() == LinearIssueScope::All {
                "No open issues"
            } else {
                "No open issues assigned to you"
            };
            return Some(self.message(title, None, None));
        }
        if self.shown > 0 {
            return None;
        }
        let filters = state.linear_filters();
        let unfiltered = filters.projects.is_empty() && filters.initiatives.is_empty();
        let title = if linear.ready_only {
            "No ready unstarted issues"
        } else {
            "No issues match your filters"
        };
        let button = if linear.ready_only && unfiltered {
            "Show all"
        } else {
            "Clear filters"
        };
        let clear = (
            "linear-clear-filters",
            button,
            LinearAction::ClearFilters.into(),
        );
        Some(self.message(title, None, Some(clear)))
    }

    fn body(&self, groups: &[LinearPaneGroup<'_>], overlay: bool) -> Element {
        let state = self.ctx.state;
        let padding = if overlay {
            Edges::new(4.0, 6.0, 6.0, 6.0)
        } else {
            Edges::new(2.0, 3.0, 4.0, 3.0)
        };
        if let Some(message) = self.empty_state() {
            return scroll_area(self.ctx.ui, "linear-body", self.ctx.tokens)
                .with_style(
                    LayoutStyle::column()
                        .w_full()
                        .padding(padding)
                        .gap(8.0)
                        .shrink(1.0)
                        .min_h(0.0)
                        .clip(),
                )
                .child(message);
        }

        enum LinearItem<'a> {
            Header {
                group: &'a LinearPaneGroup<'a>,
                expanded: bool,
                top_pad: f32,
            },
            Issue {
                group: &'a LinearPaneGroup<'a>,
                issue: &'a LinearAssignedIssue,
                top_pad: f32,
            },
            Truncated,
        }

        let overrides = &self.ctx.state.prefs.linear_pane.group_overrides;
        let mut items: Vec<LinearItem<'_>> = Vec::new();
        for (g_idx, group) in groups.iter().enumerate() {
            let expanded = overrides.get(&group.key).map_or_else(
                || is_linear_group_expanded(&group.key, group.status, &HashMap::new()),
                |expanded| *expanded,
            );
            items.push(LinearItem::Header {
                group,
                expanded,
                top_pad: if g_idx == 0 { 0.0 } else { 8.0 },
            });
            if expanded {
                for (i_idx, issue) in group.issues.iter().enumerate() {
                    items.push(LinearItem::Issue {
                        group,
                        issue,
                        top_pad: if i_idx == 0 { 2.0 } else { 1.0 },
                    });
                }
            }
        }
        if state.linear_loaded() && state.features.linear.truncated {
            items.push(LinearItem::Truncated);
        }

        let mut list = virtual_list(
            self.ctx.ui,
            "linear-body",
            items.len(),
            42.0,
            self.ctx.tokens,
            |idx| match items[idx] {
                LinearItem::Header {
                    group,
                    expanded,
                    top_pad,
                } => Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(top_pad, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(self.group_header(group, expanded)),
                LinearItem::Issue {
                    group,
                    issue,
                    top_pad,
                } => Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(top_pad, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(self.row(group, issue)),
                LinearItem::Truncated => Element::column(Role::Region)
                    .with_style(
                        LayoutStyle::column()
                            .w_full()
                            .padding(Edges::new(8.0, 0.0, 0.0, 0.0))
                            .shrink(0.0),
                    )
                    .child(paragraph(
                        format!(
                            "Showing the {} most recently updated issues. Older ones aren’t listed.",
                            state.linear_issues.len()
                        ),
                        10.0,
                        self.ctx.tokens.text_muted,
                        1.35,
                    )),
            },
        );
        list.style = LayoutStyle::column()
            .w_full()
            .padding(padding)
            .shrink(1.0)
            .min_h(0.0)
            .clip();
        list
    }

    fn group_header(&self, group: &LinearPaneGroup<'_>, expanded: bool) -> Element {
        let tokens = self.ctx.tokens;
        let id = format!("linear-group-{}", group.key);
        let count = group.issues.len();
        let heading_hovered = self.ctx.is_hovered(&id) || self.ctx.is_focused(&id);
        let heading_muted = if heading_hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        Element::row(Role::Button)
            .with_test_id(id)
            .with_label(format!("{}, {count}", group.label))
            .with_checked(Some(expanded))
            .with_action(
                LinearAction::SetGroupExpanded {
                    key: group.key.clone(),
                    expanded: !expanded,
                }
                .into(),
            )
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .h(21.0)
                    .px(7.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .child(self.ctx.rotated_icon(
                format!("lin-grp-chev:{}", group.key),
                IconKind::ChevronRight,
                heading_muted,
                9.0,
                if expanded {
                    std::f32::consts::FRAC_PI_2
                } else {
                    0.0
                },
                100,
            ))
            .child(Element::icon(
                status_icon(group.status),
                status_color(group.status, tokens),
                12.0,
            ))
            .child(
                label(
                    &group.label,
                    11.0,
                    FontWeight::Medium,
                    status_color(group.status, tokens),
                )
                .ellipsis(),
            )
            .child(spacer())
            .child(
                label(
                    count.to_string(),
                    10.0,
                    FontWeight::SemiBold,
                    heading_muted,
                )
                .with_style(LayoutStyle::default().shrink(0.0)),
            )
    }

    fn row(&self, group: &LinearPaneGroup<'_>, issue: &LinearAssignedIssue) -> Element {
        let ctx = self.ctx;
        let tokens = ctx.tokens;
        let state = ctx.state;
        let id = linear_row_id(&issue.identifier);
        let start_id = format!("{id}-start");
        let links = self
            .links_by_key
            .get(issue.identifier.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let link = links.first();
        let selected = link.is_none()
            && ctx.ui.popovers.is_open(LINEAR_ISSUE_POPOVER)
            && state.features.linear.selected.as_deref() == Some(issue.id.as_str());
        let active = [&id, &start_id]
            .into_iter()
            .any(|id| ctx.is_hovered(id) || ctx.is_focused(id));

        let tooltip = match original_status_name(group.status, &issue.state.name) {
            Some(name) => format!("{}\nLinear status: {name}", issue.title),
            None => issue.title.clone(),
        };
        let (meta_line, overflow_line) = self.meta_lines(issue, links);
        let meta = match overflow_line {
            Some(extra) => Element::column(Role::Region)
                .with_style(LayoutStyle::column().w_full().min_w(0.0).gap(3.0).shrink(0.0))
                .child(meta_line)
                .child(extra),
            None => meta_line,
        };
        let text = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .gap(1.0),
            )
            .child(
                Element::text(
                    issue.title.clone(),
                    roger_core::TextStyle {
                        font: roger_core::FontKind::Sans,
                        size: 11.0,
                        weight: FontWeight::Medium,
                        line_height: 16.0 / 11.0,
                        color: tokens.text_primary,
                        align: roger_core::TextAlign::Left,
                        wrap: false,
                    },
                )
                .ellipsis(),
            )
            .child(meta);

        let action: UiAction = match link {
            Some(link) => LinearAction::OpenThread(link.task.id.clone()).into(),
            None => LinearAction::OpenIssue(issue.id.clone()).into(),
        };
        let icon_wrap = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(14.0)
                    .h(16.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                status_icon(group.status),
                status_color(group.status, tokens),
                13.0,
            ));
        let mut main = Element::row(Role::ListItem)
            .with_test_id(id.clone())
            .with_label(format!("{} {}", issue.identifier, issue.title))
            .with_tooltip(tooltip)
            .with_selected(selected)
            .with_action(action)
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .grow(1.0)
                    .shrink(1.0)
                    .min_w(0.0)
                    .px(7.0)
                    .py(5.0)
                    .gap(7.0)
                    .align(Align::Start),
            )
            .child(icon_wrap)
            .child(text);
        if let Some(link) = link {
            main = main.on_shift_click(DockAction::Attach(link.task.id.clone()).into());
        }

        let start_key = format!("linear:start:{id}");
        let start_target = if active { 1.0 } else { 0.0 };
        let start_op = ctx.ui.motion.value(&start_key, start_target);
        let (name, tip) = if link.is_none() {
            (
                format!("Start {}", issue.identifier),
                "Attach to the launcher",
            )
        } else {
            (
                format!("Start another thread for {}", issue.identifier),
                "Start another thread",
            )
        };
        let start_bg = mix(tokens.bg_elevated, tokens.accent_color, 0.16);
        let start_style = if link.is_some() {
            LayoutStyle::row()
                .w(18.0)
                .h(18.0)
                .align(Align::Center)
                .justify(Justify::Center)
                .shrink(0.0)
        } else {
            LayoutStyle::row()
                .h(18.0)
                .px(7.0)
                .align(Align::Center)
                .shrink(0.0)
        };
        let mut start = Element::row(Role::Button)
            .with_test_id(start_id)
            .with_label(name)
            .with_tooltip(tip)
            .with_action(LinearAction::Start(issue.id.clone()).into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(999.0)
            .with_border(Border::new(1.0, tokens.accent_border))
            .with_background(start_bg)
            .with_style(start_style)
            .with_motion(start_key, start_target, start_target, 100, Ease::Out);
        start = match link {
            None => start.child(label(
                "Start",
                9.5,
                FontWeight::SemiBold,
                tokens.accent_text,
            )),
            Some(_) => start.child(Element::icon(
                IconKind::Plus,
                tokens.accent_text,
                10.0,
            )),
        };
        if start_op < 0.999 {
            start = start.with_effects(start_op, 0.0, 0.0);
        }
        let start_wrap = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .pos_absolute(AbsoluteInset {
                        top: Some(0.0),
                        right: Some(4.0),
                        bottom: Some(0.0),
                        left: None,
                    })
                    .align(Align::Center),
            )
            .child(start);

        let mut row = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .align(Align::Center)
                    .shrink(0.0),
            )
            .with_radius(tokens.radius_sm)
            .child(main)
            .child(start_wrap);
        if active || selected {
            row = row.with_background(tokens.sidebar_row_hover);
        }
        row
    }

    fn meta_lines(
        &self,
        issue: &LinearAssignedIssue,
        links: &[LinearThreadLink<'_>],
    ) -> (Element, Option<Element>) {
        let tokens = self.ctx.tokens;
        let meta_text = |text: String, font: roger_core::FontKind, color: Color| {
            Element::text(
                text,
                roger_core::TextStyle {
                    font,
                    size: 9.5,
                    weight: FontWeight::Medium,
                    line_height: 1.3,
                    color,
                    align: roger_core::TextAlign::Left,
                    wrap: false,
                },
            )
        };
        let mut line1 = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .min_w(0.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .wrapping(),
            )
            .child(meta_text(
                issue.identifier.clone(),
                roger_core::FontKind::Mono,
                tokens.text_muted,
            ));
        let priority = linear_priority_label(issue);
        if !priority.is_empty() {
            let ink = match issue.priority {
                1 => tokens.danger,
                2 => tokens.warning,
                _ => tokens.text_muted,
            };
            line1 = line1.child(meta_text(
                priority.to_string(),
                roger_core::FontKind::Sans,
                ink,
            ));
        }
        let summary = summarize_issue_dependencies(issue);
        let has_blocked_by = !summary.blocked_by_keys.is_empty();
        if let Some(first) = summary.blocked_by_keys.first() {
            let more = summary.blocked_by_keys.len() - 1;
            let text = if more > 0 {
                format!("blocked by {first} +{more}")
            } else {
                format!("blocked by {first}")
            };
            line1 = line1.child(
                tag(text, tokens.warning, tokens.warning.with_alpha(0.14))
                    .with_tooltip(format!("Blocked by {}", summary.blocked_by_keys.join(", "))),
            );
        }
        let mut overflow: Vec<Element> = Vec::new();
        if summary.blocks_count > 0 {
            let el = tag(
                format!("blocks {}", summary.blocks_count),
                tokens.success,
                tokens.success.with_alpha(0.14),
            );
            if has_blocked_by {
                overflow.push(el);
            } else {
                line1 = line1.child(el);
            }
        }
        if !summary.related_keys.is_empty() {
            let tip = format!("Related: {}", summary.related_keys.join(", "));
            let el = tag("related", tokens.accent_text, tokens.accent_soft)
                .with_label(tip.clone())
                .with_tooltip(tip);
            if has_blocked_by {
                overflow.push(el);
            } else {
                line1 = line1.child(el);
            }
        }
        let assignee = (self.ctx.state.linear_scope() == LinearIssueScope::All).then(|| {
            let assignee = issue.assignee.as_ref();
            assignee.map_or("Unassigned", |assignee| assignee.name.as_str())
        });
        let holder_items = |target: &mut Vec<Element>| {
            if let Some(assignee) = assignee {
                let name = meta_text(
                    assignee.to_string(),
                    roger_core::FontKind::Sans,
                    tokens.text_muted,
                )
                .with_tooltip(assignee)
                .ellipsis();
                target.push(name);
            }
            if let Some(link) = links.first() {
                let ink = if link.state == ThreadHudGroup::Attention {
                    tokens.warning
                } else {
                    tokens.accent_text
                };
                let text = if links.len() > 1 {
                    format!("{} threads", links.len())
                } else {
                    link.label.to_string()
                };
                target.push(
                    Element::row(Role::Region)
                        .with_style(
                            LayoutStyle::row()
                                .gap(4.0)
                                .align(Align::Center)
                                .shrink(0.0)
                                .min_w(0.0)
                                .max_w_full(),
                        )
                        .child(
                            Element::container(Role::Region)
                                .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                                .with_background(ink)
                                .with_radius(3.0),
                        )
                        .child(meta_text(text, roger_core::FontKind::Sans, ink).ellipsis()),
                );
            }
        };
        let keep_inline = !has_blocked_by && summary.blocks_count == 0 && assignee.is_none();
        if keep_inline {
            let mut inline = Vec::new();
            holder_items(&mut inline);
            line1 = line1.children(inline);
        } else {
            holder_items(&mut overflow);
        }
        let line2 = (!overflow.is_empty()).then(|| {
            Element::row(Role::Region)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .gap(5.0)
                        .align(Align::Center)
                        .wrapping(),
                )
                .children(overflow)
        });
        (line1, line2)
    }

    fn footer(&self) -> Element {
        let tokens = self.ctx.tokens;
        let id = "linear-suggest-wave";
        let hovered = self.ctx.is_hovered(id);
        let btn = Element::row(Role::Button)
            .with_test_id(id)
            .with_label("Suggest wave")
            .with_action(LinearAction::OpenWave.into())
            .with_focusable(true)
            .with_cursor(CursorKind::Pointer)
            .with_radius(tokens.radius_sm)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface.with_alpha(0.78)
            })
            .with_border(Border::new(
                1.0,
                if hovered {
                    tokens.accent_border
                } else {
                    tokens.border_subtle
                },
            ))
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .h(24.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .shrink(0.0),
            )
            .child(Element::icon(
                IconKind::Sparkle,
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                },
                11.0,
            ))
            .child(label(
                "Suggest wave",
                11.0,
                FontWeight::Medium,
                if hovered {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                },
            ));
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().w_full().shrink(0.0))
            .child(divider(tokens))
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .padding(Edges::new(4.0, 6.0, 6.0, 6.0))
                            .shrink(0.0),
                    )
                    .child(btn),
            )
    }
}
