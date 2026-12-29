use super::{export, lines, revisions, text};
use crate::features::widgets::{banner, empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    ArtifactsAction, BlockBreak, Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind,
    InspectorAction, Role, Selectable, TestResultsAction, TestResultsFilter, TextAlign, TextStyle,
    UiAction,
};
use roger_kit::{
    badge, button, divider, label, mono_line, spacer, text_field, virtual_list, ButtonVariant,
    FieldProps, Tone,
};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};
use roger_state::features::artifacts::test_results::TEST_RESULTS_FILTER_FIELD;
use roger_state::logic::review::checks::format_check_duration;
use roger_state::logic::threads::test_results::{
    ParsedTestResults, TestCase, TestCaseStatus, TestOutcome, TestResultRow,
};

const MAX_DISPLAY_OUTPUT_LINES: usize = 160;
const MAX_DISPLAY_OUTPUT_BYTES: usize = 16 * 1024;

fn action(action: TestResultsAction) -> UiAction {
    ArtifactsAction::TestResults(action).into()
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let source = match text(ctx, artifact) {
        Ok(source) => source,
        Err(state) => return *state,
    };

    let mut column = Element::column(Role::Region)
        .with_test_id("test-results-viewer")
        .with_label(artifact.title.clone())
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
        .with_background(ctx.tokens.bg_chat);

    if let Some((compare_bar, compare_body)) = revisions::comparison_parts(ctx, task, artifact) {
        return column.child(compare_bar).child(compare_body);
    }

    if ctx.state.is_artifact_truncated(&artifact.id) {
        let notice = banner(
            ctx,
            "artifact-truncated",
            Tone::Warning,
            "Only the start of this file is shown",
            "Results beyond the preview limit may be omitted.",
            Vec::new(),
        );
        column = column.child(inset(notice));
    }

    let parsed = ctx.state.parsed_test_results_from(&artifact.id, source);
    column = column
        .child(summary_bar(ctx, artifact, &parsed))
        .child(divider(ctx.tokens));

    match parsed.outcome {
        TestOutcome::Unparsed => {
            let reason = parsed
                .unparsed_reason
                .as_deref()
                .unwrap_or("Could not read as test results — showing plain text.");
            let notice = Element::row(Role::Status)
                .with_test_id("test-results-unparsed-notice")
                .with_label(reason)
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .min_w(0.0)
                        .shrink(0.0)
                        .padding(Edges::xy(16.0, 8.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(ctx.tokens.bg_surface)
                .child(Element::icon(
                    IconKind::AlertTriangle,
                    ctx.tokens.warning,
                    12.0,
                ))
                .child(
                    roger_kit::paragraph(
                        format!("{reason} Showing plain text."),
                        ctx.tokens.size_xs,
                        ctx.tokens.text_secondary,
                        1.4,
                    )
                    .with_style(LayoutStyle::default().grow(1.0).shrink(1.0).min_w(0.0)),
                );
            let raw_list = lines::list_text(
                ctx,
                lines::Code {
                    list: &format!("test-results-raw:{}", artifact.id),
                    row: "test-results-raw-line",
                    label: format!("Plain text of {}", artifact.title),
                    language: None,
                    numbered: true,
                    marked: None,
                },
                source,
            );
            return column
                .child(notice)
                .child(divider(ctx.tokens))
                .child(raw_list);
        }
        TestOutcome::Empty => {
            return column.child(empty_state(
                ctx,
                "test-results-empty",
                "No tests found",
                "This test results artifact contains zero test cases.",
                Vec::new(),
            ));
        }
        _ if parsed.cases.is_empty() => {
            let notice = Element::row(Role::Status)
                .with_test_id("test-results-summary-only")
                .with_label("Summary counts only")
                .with_style(
                    LayoutStyle::row()
                        .w_full()
                        .shrink(0.0)
                        .padding(Edges::xy(16.0, 8.0))
                        .gap(8.0)
                        .align(Align::Center),
                )
                .with_background(ctx.tokens.bg_surface)
                .child(text_line(
                    "Summary counts only — no individual test cases were listed.",
                    ctx.tokens.size_xs,
                    ctx.tokens.text_muted,
                ));
            let raw_list = lines::list_text(
                ctx,
                lines::Code {
                    list: &format!("test-results-raw:{}", artifact.id),
                    row: "test-results-raw-line",
                    label: format!("Raw test output of {}", artifact.title),
                    language: None,
                    numbered: true,
                    marked: None,
                },
                source,
            );
            return column
                .child(notice)
                .child(divider(ctx.tokens))
                .child(raw_list);
        }
        _ => {}
    }

    let filter = ctx.state.test_results_filter(&artifact.id, &parsed);
    let rows = ctx
        .state
        .test_result_rows(&artifact.id, source, &parsed, filter);

    column = column
        .child(filter_bar(ctx, artifact, &parsed, filter, rows.len()))
        .child(divider(ctx.tokens));

    if rows.is_empty() {
        let query = ctx.state.test_results_query();
        let msg = if !query.is_empty() {
            format!("No tests match “{query}”.")
        } else {
            match filter {
                TestResultsFilter::Failed => "No failed tests.".to_string(),
                TestResultsFilter::Skipped => "No skipped tests.".to_string(),
                TestResultsFilter::Passed => "No passed tests.".to_string(),
                TestResultsFilter::All => "No tests found.".to_string(),
            }
        };
        return column.child(empty_state(
            ctx,
            "test-results-no-match",
            &msg,
            "",
            Vec::new(),
        ));
    }

    let list_id = format!("test-results-list:{}:{filter:?}", artifact.id);
    let mut list = virtual_list(ctx.ui, &list_id, rows.len(), 36.0, ctx.tokens, |index| {
        match &rows[index] {
            TestResultRow::SuiteHeader {
                name,
                passed,
                failed,
                skipped,
            } => suite_header_row(ctx, name, *passed, *failed, *skipped),
            TestResultRow::Case(case_idx) => {
                case_row(ctx, task, artifact, &parsed.cases[*case_idx])
            }
        }
    });
    list.style.flex_grow = 1.0;
    list.style.padding = Edges::new(4.0, 0.0, 84.0, 0.0);
    column.child(
        list.with_label(format!("Test cases in {}", artifact.title))
            .selection_region(format!("test-results-sel:{}", artifact.id)),
    )
}

fn inset(child: Element) -> Element {
    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::xy(12.0, 6.0)),
        )
        .child(child)
}

fn available_width(ctx: &RenderCtx<'_>) -> f32 {
    let rail_w = if ctx.state.features.artifacts.rail {
        (ctx.viewport.width * 0.42).clamp(210.0, 284.0)
    } else {
        0.0
    };
    let chat_w = ctx
        .state
        .features
        .artifacts
        .open
        .as_deref()
        .filter(|id| ctx.state.shown_side_chat(id).is_some())
        .map_or(0.0, |_| (ctx.viewport.width * 0.38).clamp(350.0, 450.0));
    (ctx.viewport.width - rail_w - chat_w).max(320.0)
}

fn summary_bar(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    parsed: &ParsedTestResults,
) -> Element {
    let tokens = ctx.tokens;
    let (badge_text, badge_tone) = match parsed.outcome {
        TestOutcome::Failed => ("Failed", Tone::Danger),
        TestOutcome::Passed => ("Passed", Tone::Success),
        TestOutcome::Skipped => ("Skipped", Tone::Warning),
        TestOutcome::Empty | TestOutcome::Unparsed => ("No tests found", Tone::Muted),
    };
    let mut left = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .gap(8.0)
                .align(Align::Center)
                .min_w(0.0)
                .shrink(1.0),
        )
        .child(
            badge(badge_text, badge_tone, tokens)
                .with_test_id("test-results-outcome")
                .with_label(badge_text),
        );

    if !matches!(parsed.outcome, TestOutcome::Empty | TestOutcome::Unparsed) {
        let mut counts_row = Element::row(Role::Region)
            .with_test_id("test-results-counts")
            .with_style(
                LayoutStyle::row()
                    .gap(6.0)
                    .align(Align::Center)
                    .shrink(0.0),
            );
        let mut need_sep = false;
        let add_sep = |row: Element, need: &mut bool| {
            if *need {
                row.child(label("·", tokens.size_xs, FontWeight::Regular, tokens.text_muted))
            } else {
                *need = true;
                row
            }
        };
        if parsed.counts.failed > 0 {
            counts_row = add_sep(counts_row, &mut need_sep).child(label(
                format!("{} failed", parsed.counts.failed),
                tokens.size_xs,
                FontWeight::SemiBold,
                tokens.danger,
            ));
        }
        if parsed.counts.passed > 0 {
            counts_row = add_sep(counts_row, &mut need_sep).child(label(
                format!("{} passed", parsed.counts.passed),
                tokens.size_xs,
                FontWeight::Medium,
                tokens.success,
            ));
        }
        if parsed.counts.skipped > 0 {
            counts_row = add_sep(counts_row, &mut need_sep).child(label(
                format!("{} skipped", parsed.counts.skipped),
                tokens.size_xs,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        if parsed.counts.other > 0 {
            counts_row = add_sep(counts_row, &mut need_sep).child(label(
                format!("{} other", parsed.counts.other),
                tokens.size_xs,
                FontWeight::Regular,
                tokens.text_muted,
            ));
        }
        left = left.child(counts_row);
    }

    if let Some(note) = parsed.count_note.as_deref() {
        left = left.child(
            text_line(note, tokens.size_xs, tokens.text_muted)
                .with_test_id("test-results-count-note"),
        );
    }

    if let Some(ms) = parsed.duration_ms {
        left = left.child(
            Element::row(Role::Region)
                .with_test_id("test-results-duration")
                .with_style(LayoutStyle::row().gap(4.0).align(Align::Center).shrink(0.0))
                .child(Element::icon(IconKind::Clock, tokens.text_muted, 11.0))
                .child(mono_line(
                    format_check_duration(ms),
                    tokens.size_xs,
                    tokens.text_muted,
                )),
        );
    }

    let command_pill = parsed.command.as_deref().map(|cmd| {
        Element::row(Role::Region)
            .with_test_id("test-results-command")
            .with_tooltip(cmd.to_string())
            .with_style(
                LayoutStyle::row()
                    .max_w(260.0)
                    .padding(Edges::xy(7.0, 2.0))
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(1.0)
                    .clip(),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_sm)
            .child(Element::icon(IconKind::Terminal, tokens.text_muted, 11.0))
            .child(mono_line(cmd, tokens.size_2xs, tokens.text_secondary).ellipsis())
    });

    let failed_cases = parsed.failed_cases_count();
    let mut right = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Center)
            .shrink(0.0),
    );
    if failed_cases > 0 {
        let sending = ctx.state.is_sending_test_failures(&artifact.id);
        let send_text = if sending {
            "Sending…".to_string()
        } else if failed_cases == 1 {
            "Send 1 failure to thread".to_string()
        } else {
            format!("Send {failed_cases} failures to thread")
        };
        let send_id = "test-results-send-failures";
        let mut send_btn = button(
            send_id,
            send_text,
            ButtonVariant::Primary,
            Some(IconKind::Send),
            action(TestResultsAction::SendFailures(artifact.id.clone())),
            !sending && ctx.is_hovered(send_id),
            ctx.is_focused(send_id),
            tokens,
        );
        if sending {
            send_btn = send_btn.with_disabled(true).with_effects(0.5, 0.0, 0.0);
        }
        right = right.child(send_btn);
    }
    right = right.child(export::copy_content(ctx, artifact));

    let narrow = available_width(ctx) < 760.0;
    if narrow {
        let mut col = Element::column(Role::Region)
            .with_test_id("test-results-summary")
            .with_label("Test results summary")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(16.0, 9.0))
                    .gap(8.0),
            )
            .with_background(tokens.bg_surface)
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .w_full()
                            .gap(8.0)
                            .align(Align::Center)
                            .justify(Justify::SpaceBetween),
                    )
                    .child(left)
                    .child(right),
            );
        if let Some(pill) = command_pill {
            col = col.child(pill);
        }
        return col;
    }

    if let Some(pill) = command_pill {
        left = left.child(pill);
    }
    Element::row(Role::Region)
        .with_test_id("test-results-summary")
        .with_label("Test results summary")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(44.0)
                .shrink(0.0)
                .padding(Edges::xy(16.0, 8.0))
                .gap(10.0)
                .align(Align::Center)
                .justify(Justify::SpaceBetween),
        )
        .with_background(tokens.bg_surface)
        .child(left)
        .child(right)
}

fn filter_bar(
    ctx: &RenderCtx<'_>,
    artifact: &OrchArtifact,
    parsed: &ParsedTestResults,
    active: TestResultsFilter,
    shown_rows: usize,
) -> Element {
    let tokens = ctx.tokens;
    let mut failed = 0usize;
    let mut skipped = 0usize;
    let mut passed = 0usize;
    for case in &parsed.cases {
        match case.status {
            TestCaseStatus::Failed => failed += 1,
            TestCaseStatus::Skipped => skipped += 1,
            TestCaseStatus::Passed => passed += 1,
            TestCaseStatus::Unknown => {}
        }
    }
    let total = parsed.cases.len();
    let specs = [
        (
            TestResultsFilter::Failed,
            "failed",
            format!("Failed ({failed})"),
            failed > 0,
        ),
        (
            TestResultsFilter::Skipped,
            "skipped",
            format!("Skipped ({skipped})"),
            false,
        ),
        (
            TestResultsFilter::Passed,
            "passed",
            format!("Passed ({passed})"),
            false,
        ),
        (
            TestResultsFilter::All,
            "all",
            format!("All ({total})"),
            false,
        ),
    ];

    let mut tabs = Element::row(Role::TabList)
        .with_label("Filter test status")
        .with_style(
            LayoutStyle::row()
                .gap(2.0)
                .align(Align::Center)
                .shrink(0.0),
        )
        .arrow_navigation(true);

    for (tab, key, text, danger_dot) in specs {
        let selected = active == tab;
        let id = format!("test-results-tab-{key}");
        let hovered = ctx.is_hovered(&id);
        let focused = ctx.is_focused(&id);
        let bg = if selected {
            tokens.bg_surface_active
        } else if hovered {
            tokens.bg_surface_hover
        } else {
            Color::TRANSPARENT
        };
        let fg = if selected {
            tokens.text_strong
        } else if hovered {
            tokens.text_primary
        } else {
            tokens.text_muted
        };
        let mut btn = Element::row(Role::Tab)
            .with_test_id(&id)
            .with_label(text.clone())
            .with_selected(selected)
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_action(action(TestResultsAction::SetFilter {
                artifact_id: artifact.id.clone(),
                filter: tab,
            }))
            .with_background(bg)
            .with_radius(tokens.radius_sm)
            .with_style(
                LayoutStyle::row()
                    .h(24.0)
                    .px(8.0)
                    .gap(5.0)
                    .align(Align::Center)
                    .shrink(0.0),
            );
        if focused {
            btn = btn.with_border(Border::new(1.0, tokens.focus_ring));
        }
        if danger_dot {
            btn = btn.child(
                Element::container(Role::Region)
                    .with_style(LayoutStyle::default().w(6.0).h(6.0).shrink(0.0))
                    .with_background(tokens.danger)
                    .with_radius(3.0),
            );
        }
        btn = btn.child(label(
            text,
            tokens.size_xs,
            if selected {
                FontWeight::Medium
            } else {
                FontWeight::Regular
            },
            fg,
        ));
        tabs = tabs.child(btn);
    }

    let mut filter_input = text_field(
        ctx.ui,
        TEST_RESULTS_FILTER_FIELD,
        FieldProps {
            value: Some(ctx.state.field_text(TEST_RESULTS_FILTER_FIELD)),
            placeholder: "Filter tests…",
            size: tokens.size_sm,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Filter tests by name, suite, file, or message");
    filter_input.style.flex_grow = 1.0;

    let filter_box = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(220.0)
                .h(28.0)
                .shrink(0.0)
                .px(8.0)
                .gap(6.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md)
        .child(Element::icon(IconKind::Search, tokens.text_muted, 12.0))
        .child(filter_input);

    let query = ctx.state.test_results_query();
    let mut right = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(8.0)
            .align(Align::Center)
            .shrink(0.0),
    );
    if !query.is_empty() {
        right = right.child(badge(format!("{shown_rows} shown"), Tone::Muted, tokens));
    }
    right = right.child(filter_box);

    let narrow = available_width(ctx) < 620.0;
    if narrow {
        return Element::column(Role::Region)
            .with_test_id("test-results-controls")
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .shrink(0.0)
                    .padding(Edges::xy(16.0, 6.0))
                    .gap(6.0),
            )
            .child(tabs)
            .child(right);
    }

    Element::row(Role::Region)
        .with_test_id("test-results-controls")
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_h(38.0)
                .shrink(0.0)
                .padding(Edges::xy(16.0, 6.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .child(tabs)
        .child(spacer())
        .child(right)
}

fn suite_header_row(
    ctx: &RenderCtx<'_>,
    name: &str,
    passed: usize,
    failed: usize,
    skipped: usize,
) -> Element {
    let tokens = ctx.tokens;
    let mut counts = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .gap(6.0)
            .align(Align::Center)
            .shrink(0.0),
    );
    if failed > 0 {
        counts = counts.child(mono_line(
            format!("{failed} failed"),
            tokens.size_2xs,
            tokens.danger,
        ));
    }
    if passed > 0 {
        counts = counts.child(mono_line(
            format!("{passed} passed"),
            tokens.size_2xs,
            tokens.success,
        ));
    }
    if skipped > 0 {
        counts = counts.child(mono_line(
            format!("{skipped} skipped"),
            tokens.size_2xs,
            tokens.text_muted,
        ));
    }
    let bar = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .padding(Edges::xy(10.0, 5.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_sm)
        .child(
            label(name, tokens.size_xs, FontWeight::SemiBold, tokens.text_strong).ellipsis(),
        )
        .child(spacer())
        .child(counts);
    Element::column(Role::ListItem)
        .with_label(format!("Suite {name}"))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .shrink(0.0)
                .padding(Edges::new(8.0, 16.0, 3.0, 16.0)),
        )
        .child(bar)
}

fn case_row(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    case: &TestCase,
) -> Element {
    let tokens = ctx.tokens;
    let has_details = case.message.is_some() || case.output.is_some() || case.file.is_some();
    let is_open = has_details && ctx.state.is_test_case_open(&artifact.id, case);
    let toggle_id = format!("test-case-{}", case.id);
    let hovered = has_details && ctx.is_hovered(&toggle_id);
    let focused = has_details && ctx.is_focused(&toggle_id);

    let (status_icon, status_color) = match case.status {
        TestCaseStatus::Failed => (IconKind::X, tokens.danger),
        TestCaseStatus::Passed => (IconKind::Check, tokens.success),
        TestCaseStatus::Skipped => (IconKind::Minus, tokens.warning),
        TestCaseStatus::Unknown => (IconKind::AlertCircle, tokens.text_muted),
    };

    let chevron = if has_details {
        Element::icon(
            if is_open {
                IconKind::ChevronDown
            } else {
                IconKind::ChevronRight
            },
            tokens.text_muted,
            12.0,
        )
    } else {
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().w(12.0).h(12.0).shrink(0.0))
    };

    let mut left_btn = Element::row(if has_details { Role::Button } else { Role::Region })
        .with_test_id(&toggle_id)
        .with_label(case.name.clone())
        .with_style(
            LayoutStyle::row()
                .grow(1.0)
                .min_w(0.0)
                .padding(Edges::xy(6.0, 4.0))
                .gap(7.0)
                .align(Align::Center)
                .clip(),
        )
        .with_radius(tokens.radius_sm)
        .child(chevron)
        .child(Element::icon(status_icon, status_color, 12.0))
        .child(
            Element::text(
                case.name.clone(),
                TextStyle {
                    font: FontKind::Mono,
                    size: tokens.size_xs,
                    weight: if case.status == TestCaseStatus::Failed {
                        FontWeight::Medium
                    } else {
                        FontWeight::Regular
                    },
                    line_height: 1.4,
                    color: if case.status == TestCaseStatus::Failed {
                        tokens.text_strong
                    } else {
                        tokens.text_primary
                    },
                    align: TextAlign::Left,
                    wrap: false,
                },
            )
            .ellipsis(),
        );
    if has_details {
        left_btn = left_btn
            .with_action(action(TestResultsAction::ToggleCase {
                artifact_id: artifact.id.clone(),
                case_id: case.id,
            }))
            .with_focusable(true)
            .with_focused(focused)
            .with_cursor(CursorKind::Pointer)
            .with_background(if hovered {
                tokens.bg_surface_hover
            } else {
                Color::TRANSPARENT
            });
        if focused {
            left_btn = left_btn.with_border(Border::new(1.0, tokens.focus_ring));
        }
    }

    let mut head = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w_full()
                .min_w(0.0)
                .padding(Edges::xy(12.0, 1.0))
                .gap(8.0)
                .align(Align::Center),
        )
        .child(left_btn);

    if let Some(file) = &case.file {
        head = head.child(file_line_link(
            ctx,
            &format!("test-case-file-{}", case.id),
            task,
            file,
            case.line,
        ));
    }

    if let Some(ms) = case.duration_ms {
        head = head.child(
            Element::row(Role::Region)
                .with_style(LayoutStyle::row().px(4.0).shrink(0.0))
                .child(mono_line(
                    format_check_duration(ms),
                    tokens.size_2xs,
                    tokens.text_muted,
                )),
        );
    }

    let mut item = Element::column(Role::ListItem)
        .with_style(LayoutStyle::column().w_full().shrink(0.0))
        .child(head);

    if is_open {
        item = item.child(case_details(ctx, task, artifact, case));
    }

    item
}

fn file_line_link(
    ctx: &RenderCtx<'_>,
    test_id: &str,
    task: &OrchTask,
    file: &str,
    line: Option<u32>,
) -> Element {
    let tokens = ctx.tokens;
    let hovered = ctx.is_hovered(test_id);
    let focused = ctx.is_focused(test_id);
    let text = match line {
        Some(num) => format!("{file}:{num}"),
        None => file.to_string(),
    };
    let mut link = Element::row(Role::Button)
        .with_test_id(test_id)
        .with_label(format!("Open {text}"))
        .with_tooltip(format!("Open {text}"))
        .with_action(
            InspectorAction::OpenFile {
                task_id: Some(task.id.clone()),
                chat_id: None,
                path: file.to_string(),
                line,
                line_end: line,
            }
            .into(),
        )
        .with_focusable(true)
        .with_focused(focused)
        .with_cursor(CursorKind::Pointer)
        .with_background(if hovered {
            tokens.bg_surface_active
        } else {
            Color::TRANSPARENT
        })
        .with_radius(tokens.radius_sm)
        .with_style(
            LayoutStyle::row()
                .max_w(280.0)
                .min_w(0.0)
                .padding(Edges::xy(6.0, 2.0))
                .gap(4.0)
                .align(Align::Center)
                .shrink(1.0)
                .clip(),
        )
        .child(Element::icon(IconKind::FileCode2, tokens.accent_text, 11.0))
        .child(mono_line(text, tokens.size_2xs, tokens.accent_text).ellipsis());
    if focused {
        link = link.with_border(Border::new(1.0, tokens.focus_ring));
    }
    link
}

fn truncate_output_for_display(output: &str) -> (&str, bool) {
    let mut line_count = 0usize;
    let mut cut = output.len();
    for (idx, ch) in output.char_indices() {
        if idx >= MAX_DISPLAY_OUTPUT_BYTES {
            cut = idx;
            return (&output[..cut], true);
        }
        if ch == '\n' {
            line_count += 1;
            if line_count >= MAX_DISPLAY_OUTPUT_LINES {
                cut = idx;
                return (&output[..cut], true);
            }
        }
    }
    (&output[..cut], false)
}

fn case_details(
    ctx: &RenderCtx<'_>,
    task: &OrchTask,
    artifact: &OrchArtifact,
    case: &TestCase,
) -> Element {
    let tokens = ctx.tokens;
    let failed = case.status == TestCaseStatus::Failed;
    let copy_key = format!("test-case-{}-{}", artifact.id, case.id);
    let copied = ctx.state.is_copied(&copy_key);

    let mut top = Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .gap(8.0)
            .align(Align::Center)
            .shrink(0.0),
    );
    if let Some(message) = case.message.as_deref() {
        let mut msg_el = Element::text(
            message,
            TextStyle {
                font: FontKind::Mono,
                size: tokens.size_xs,
                weight: FontWeight::Medium,
                line_height: 1.5,
                color: if failed {
                    tokens.danger
                } else {
                    tokens.text_primary
                },
                align: TextAlign::Left,
                wrap: true,
            },
        )
        .with_selectable(Selectable {
            key: format!("test-msg-{}-{}", artifact.id, case.id),
            brk: BlockBreak::Paragraph,
            ..Default::default()
        });
        msg_el.style.flex_grow = 1.0;
        msg_el.style.min_width = Dim::Px(0.0);
        top = top.child(msg_el);
    } else if let Some(file) = &case.file {
        top = top.child(file_line_link(
            ctx,
            &format!("test-case-detail-file-{}", case.id),
            task,
            file,
            case.line,
        ))
        .child(spacer());
    } else {
        top = top.child(spacer());
    }
    top = top.child(
        small_button(
            ctx,
            &format!("test-case-copy-{}", case.id),
            if copied { "Copied" } else { "Copy" },
            ButtonVariant::Ghost,
            Some(if copied {
                IconKind::Check
            } else {
                IconKind::Copy
            }),
            action(TestResultsAction::CopyCase {
                artifact_id: artifact.id.clone(),
                case_id: case.id,
            }),
        )
        .with_label(format!("Copy output for {}", case.name)),
    );

    let mut card = Element::column(Role::Region)
        .with_test_id(format!("test-case-details-{}", case.id))
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::all(10.0))
                .gap(8.0)
                .shrink(0.0),
        )
        .with_background(tokens.bg_surface)
        .with_border(Border::new(
            1.0,
            if failed {
                tokens.danger.with_alpha(0.35)
            } else {
                tokens.border_subtle
            },
        ))
        .with_radius(tokens.radius_md)
        .child(top);

    if let Some(output) = case.output.as_deref() {
        let (shown, clipped) = truncate_output_for_display(output);
        let mut out_el = Element::text(
            shown,
            TextStyle {
                font: FontKind::Mono,
                size: 12.0,
                weight: FontWeight::Regular,
                line_height: 1.55,
                color: tokens.text_primary,
                align: TextAlign::Left,
                wrap: true,
            },
        )
        .with_selectable(Selectable {
            key: format!("test-out-{}-{}", artifact.id, case.id),
            brk: BlockBreak::Paragraph,
            ..Default::default()
        });
        out_el.style.min_width = Dim::Px(0.0);
        let out_box = Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .padding(Edges::xy(10.0, 8.0))
                    .gap(6.0)
                    .shrink(0.0),
            )
            .with_background(tokens.bg_chat)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(tokens.radius_sm)
            .child(out_el);
        card = card.child(out_box);
        if clipped {
            card = card.child(text_line(
                "Output truncated for display — click Copy for full output.",
                tokens.size_2xs,
                tokens.text_muted,
            ));
        }
    }

    Element::column(Role::Region)
        .with_style(
            LayoutStyle::column()
                .w_full()
                .padding(Edges::new(2.0, 16.0, 8.0, 38.0))
                .shrink(0.0),
        )
        .child(card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_view;
    use roger_core::{AccentName, Size, ThemeMode, ViewMode};
    use roger_protocol::{ApiCommand, TaskCommand};
    use roger_state::{AppState, BackendEffect, DEFAULT_BACKEND_URL};
    use roger_text::FontEngine;
    use roger_tokens::TokenBundle;
    use serde_json::json;
    use std::fmt::Write;

    fn state_with_artifact(content: Option<&str>, path: Option<&str>) -> AppState {
        let task: OrchTask = serde_json::from_value(json!({
            "id": "otask_t1",
            "title": "Fix checkout",
            "project_id": "p1",
            "status": "ready_to_ship"
        }))
        .unwrap();
        let artifact: OrchArtifact = serde_json::from_value(json!({
            "id": "oart_tr1",
            "task_id": "otask_t1",
            "kind": "test_results",
            "title": "Unit tests",
            "content": content,
            "path": path,
            "version": 1,
            "created_at": "2026-12-26T10:00:00Z"
        }))
        .unwrap();
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.tasks = vec![task];
        state.artifacts = vec![artifact];
        state.apply_action(InspectorAction::ShowArtifact("oart_tr1".into()).into());
        state
    }

    fn render(state: &AppState) -> crate::FrameOutput {
        let tokens = TokenBundle::default().resolve(ThemeMode::Dark, AccentName::Indigo, 0);
        let engine = FontEngine::new();
        render_view(
            state,
            &tokens,
            Size::new(1440.0, 900.0),
            ViewMode::Main,
            0.0,
            None,
            None,
            1,
            &engine,
        )
    }

    #[test]
    fn failed_tab_defaults_open_with_details_file_link_and_send_action() {
        let json = r#"{
            "command": "cargo test -p cart",
            "duration_ms": 1450,
            "cases": [
                {"name": "ok_one", "suite": "cart", "status": "passed", "duration_ms": 5},
                {
                    "name": "breaks_discount",
                    "suite": "cart",
                    "status": "failed",
                    "duration_ms": 19,
                    "file": "src/cart.rs",
                    "line": 42,
                    "message": "expected 9.0, got 10.0",
                    "output": "assertion failed at src/cart.rs:42"
                }
            ]
        }"#;
        let mut state = state_with_artifact(Some(json), None);
        let frame = render(&state);

        assert!(frame.ui_tree.find_by_test_id("test-results-viewer").is_some());
        assert!(frame.ui_tree.find_by_test_id("test-case-details-1").is_some());
        assert!(frame.ui_tree.find_by_test_id("test-case-0").is_none());

        assert_eq!(
            frame.action_for_test_id("test-case-file-1"),
            Some(&InspectorAction::OpenFile {
                task_id: Some("otask_t1".into()),
                chat_id: None,
                path: "src/cart.rs".into(),
                line: Some(42),
                line_end: Some(42),
            }
            .into())
        );

        let send_action = frame
            .action_for_test_id("test-results-send-failures")
            .cloned()
            .unwrap();
        let effect = state.apply_action(send_action);
        match effect {
            Some(BackendEffect::Api(cmd)) => match *cmd {
                ApiCommand::Task(TaskCommand::Send { task_id, body }) => {
                    assert_eq!(task_id, "otask_t1");
                    assert!(body.content.contains("breaks_discount"));
                    assert!(body.content.contains("src/cart.rs:42"));
                    assert!(body.content.contains("expected 9.0, got 10.0"));
                }
                other => panic!("unexpected command: {other:?}"),
            },
            other => panic!("expected api effect, got: {other:?}"),
        }
    }

    #[test]
    fn handles_loading_empty_unparsed_and_20000_cases_smoothly() {
        let loading_state = state_with_artifact(None, Some("reports/junit.xml"));
        let loading_frame = render(&loading_state);
        assert!(loading_frame.ui_tree.find_by_test_id("artifact-loading").is_some());

        let empty_state = state_with_artifact(Some(r#"{"cases": []}"#), None);
        let empty_frame = render(&empty_state);
        assert!(empty_frame.ui_tree.find_by_test_id("test-results-empty").is_some());

        let unparsed_state = state_with_artifact(Some("hello world not results"), None);
        let unparsed_frame = render(&unparsed_state);
        assert!(unparsed_frame
            .ui_tree
            .find_by_test_id("test-results-unparsed-notice")
            .is_some());

        let mut big = String::from(r#"{"suite":"scale","cases":["#);
        for i in 0..20_000usize {
            if i > 0 {
                big.push(',');
            }
            let _ = write!(
                big,
                r#"{{"name":"case_{i}","suite":"s_{}","status":"passed"}}"#,
                i / 500
            );
        }
        big.push_str("]}");
        let big_state = state_with_artifact(Some(&big), None);
        let big_frame = render(&big_state);
        assert!(big_frame.ui_tree.find_by_test_id("test-case-0").is_some());
        assert!(big_frame.ui_tree.find_by_test_id("test-case-19999").is_none());
    }

    #[test]
    fn switching_versions_switches_from_failed_tab_to_all_when_v2_passes() {
        let mut state = state_with_artifact(
            Some(r#"{"cases": [{"name": "a", "status": "failed", "message": "oops"}]}"#),
            None,
        );
        let v2: OrchArtifact = serde_json::from_value(json!({
            "id": "oart_tr2",
            "task_id": "otask_t1",
            "kind": "test_results",
            "title": "Unit tests",
            "content": r#"{"cases": [{"name": "a", "status": "passed"}]}"#,
            "version": 2,
            "created_at": "2026-12-26T10:05:00Z"
        }))
        .unwrap();
        state.artifacts.push(v2);

        let f1 = render(&state);
        assert!(f1.ui_tree.find_by_test_id("artifact-version-tabs").is_some());
        assert!(f1.ui_tree.find_by_test_id("test-results-send-failures").is_some());

        state.apply_action(InspectorAction::ShowArtifact("oart_tr2".into()).into());
        let f2 = render(&state);
        assert!(f2.ui_tree.find_by_test_id("test-results-send-failures").is_none());
        assert!(f2.ui_tree.find_by_test_id("test-case-0").is_some());
    }
}
