use crate::features::widgets::{empty_state, small_button, text_line};
use crate::main_view::RenderCtx;
use roger_core::{
    BlockBreak, Border, Color, Edges, FilesAction, FontKind, FontWeight, IconKind, Role,
    ScrollAxis, Selectable, TextAlign, TextStyle,
};
use roger_kit::{badge, scroll_axis, text_field, virtual_list, ButtonVariant, FieldProps, Tone};
use roger_layout::{Align, Dim, Element, Justify, LayoutStyle};
use roger_state::features::files::CSV_FILTER_FIELD;
use roger_state::logic::integrations::file_viewer::CsvTable;

const ROW_NUMBER_WIDTH: f32 = 56.0;
const TABLE_ROW: f32 = 28.0;

fn fill() -> Element {
    Element::column(Role::Region)
        .with_style(LayoutStyle::column().grow(1.0).w_full().min_h(0.0).clip())
}

fn bar() -> Element {
    Element::row(Role::Region).with_style(
        LayoutStyle::row()
            .w_full()
            .min_w(0.0)
            .min_h(36.0)
            .shrink(0.0)
            .px(12.0)
            .py(4.0)
            .gap(8.0)
            .align(Align::Center),
    )
}

fn note(ctx: &RenderCtx<'_>, test_id: &str, text: String) -> Element {
    let tokens = ctx.tokens;
    bar()
        .with_test_id(test_id)
        .with_label(text.clone())
        .child(text_line(text, tokens.size_xs, tokens.text_muted))
}

pub fn build_table(ctx: &RenderCtx<'_>, name: &str, table: &CsvTable) -> Element {
    let tokens = ctx.tokens;
    let files = &ctx.state.features.files;
    let mut filter = text_field(
        ctx.ui,
        CSV_FILTER_FIELD,
        FieldProps {
            value: Some(ctx.state.field_text(CSV_FILTER_FIELD)),
            placeholder: "Filter rows…",
            size: tokens.size_sm,
            ..FieldProps::default()
        },
        tokens,
    )
    .with_label("Filter table rows");
    filter.style.flex_grow = 1.0;
    let filter = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(220.0)
                .max_w_full()
                .min_w(0.0)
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
        .child(filter);
    let rows = if table.total_rows == 1 { "row" } else { "rows" };
    let matched = if files.filter.is_empty() {
        table.rows.len().to_string()
    } else {
        format!("{} of {}", files.shown_rows.len(), table.rows.len())
    };
    let count = format!("{matched} {rows} · {} cols", table.headers.len());
    let mut controls = bar().child(filter).child(
        badge(count.clone(), Tone::Muted, tokens)
            .with_test_id("file-csv-count")
            .with_label(count),
    );
    controls.style = controls.style.wrapping().min_w(0.0);
    if files.sort.is_some() {
        controls = controls.child(
            small_button(
                ctx,
                "file-csv-reset",
                "Reset sort",
                ButtonVariant::Ghost,
                Some(IconKind::RotateCcw),
                FilesAction::ResetSort.into(),
            )
            .with_tooltip("Clear column sort"),
        );
    }
    let mut view = fill().child(controls);
    if table.is_truncated {
        let notice = format!(
            "Showing first {} of {} rows.",
            table.rows.len(),
            table.total_rows
        );
        view = view.child(note(ctx, "file-csv-truncated", notice));
    }
    if table.headers.is_empty() {
        return view.child(empty_state(
            ctx,
            "file-csv-empty",
            "This table is empty.",
            "",
            Vec::new(),
        ));
    }
    let width = ROW_NUMBER_WIDTH + files.column_widths.iter().sum::<f32>();
    let none = files.shown_rows.is_empty() && !files.filter.is_empty();
    let count = 1 + files.shown_rows.len() + usize::from(none);
    let list = virtual_list(
        ctx.ui,
        "file-csv",
        count,
        TABLE_ROW,
        tokens,
        |index| match index.checked_sub(1) {
            None => table_header(ctx, table, width),
            Some(_) if none => note(
                ctx,
                "file-csv-no-match",
                format!("No rows match “{}”.", files.filter),
            ),
            Some(at) => table_data_row(ctx, table, files.shown_rows[at], width),
        },
    );
    let mut list = scroll_axis(list, ScrollAxis::Both);
    list.style.flex_grow = 1.0;
    view.child(
        list.with_label(format!("Table view of {name}"))
            .selection_region("file-csv"),
    )
}

fn table_row(width: f32) -> Element {
    Element::row(Role::ListItem).with_style(
        LayoutStyle::row()
            .w(width)
            .h(TABLE_ROW)
            .shrink(0.0)
            .align(Align::Center),
    )
}

fn column_width(ctx: &RenderCtx<'_>, index: usize) -> f32 {
    let widths = &ctx.state.features.files.column_widths;
    widths.get(index).copied().unwrap_or(ROW_NUMBER_WIDTH)
}

fn is_numeric_column(ctx: &RenderCtx<'_>, index: usize) -> bool {
    ctx.state
        .features
        .files
        .numeric_columns
        .get(index)
        .copied()
        .unwrap_or(false)
}

fn table_header(ctx: &RenderCtx<'_>, table: &CsvTable, width: f32) -> Element {
    let tokens = ctx.tokens;
    let sort = ctx.state.features.files.sort;
    let number = Element::row(Role::Region)
        .with_style(
            LayoutStyle::row()
                .w(ROW_NUMBER_WIDTH)
                .shrink(0.0)
                .px(8.0)
                .align(Align::Center)
                .justify(Justify::End),
        )
        .child(text_line("#", tokens.size_xs, tokens.text_muted));
    let mut row = table_row(width)
        .with_background(tokens.bg_surface)
        .with_border(Border::new(1.0, tokens.border_subtle))
        .child(number);
    for (index, header) in table.headers.iter().enumerate() {
        let numeric = is_numeric_column(ctx, index);
        let order = sort.filter(|(sorted, _)| *sorted == index);
        let (mark, described) = match order {
            Some((_, false)) => (" ▲", "ascending"),
            Some((_, true)) => (" ▼", "descending"),
            None => ("", "not sorted"),
        };
        let mut button = small_button(
            ctx,
            &format!("file-csv-sort-{index}"),
            format!("{header}{mark}"),
            ButtonVariant::Ghost,
            None,
            FilesAction::SortColumn(index).into(),
        )
        .with_label(header.clone())
        .with_value(described);
        button.style.width = Dim::Px(column_width(ctx, index));
        button.style.flex_shrink = 0.0;
        button.style.justify_content = if numeric {
            Justify::End
        } else {
            Justify::Start
        };
        button.style.overflow_clip = true;
        button.style.padding = Edges::xy(8.0, 0.0);
        row = row.child(button);
    }
    row
}

fn table_data_row(ctx: &RenderCtx<'_>, table: &CsvTable, at: usize, width: f32) -> Element {
    let tokens = ctx.tokens;
    let cell = |value: &str,
                col_width: f32,
                color: Color,
                numeric: bool,
                select: Option<Selectable>| {
        let style = TextStyle {
            font: if numeric {
                FontKind::Mono
            } else {
                FontKind::Sans
            },
            size: if numeric {
                tokens.size_xs
            } else {
                tokens.size_sm
            },
            weight: FontWeight::Regular,
            line_height: 1.45,
            color,
            align: if numeric {
                TextAlign::Right
            } else {
                TextAlign::Left
            },
            wrap: false,
        };
        let mut text = Element::text(value, style);
        if let Some(select) = select {
            text = text.with_selectable(select);
        }
        Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w(col_width)
                    .shrink(0.0)
                    .px(8.0)
                    .align(Align::Center)
                    .justify(if numeric {
                        Justify::End
                    } else {
                        Justify::Start
                    })
                    .clip(),
            )
            .child(text)
    };
    let number = (at + 1).to_string();
    let mut row = table_row(width)
        .with_test_id(format!("file-csv-row-{number}"))
        .with_label(table.rows[at].join(", "))
        .child(cell(&number, ROW_NUMBER_WIDTH, tokens.text_muted, true, None));
    for (index, value) in table.rows[at].iter().enumerate() {
        let numeric = is_numeric_column(ctx, index);
        let select = Selectable {
            key: format!("file-csv/{at}/{index}"),
            brk: if index == 0 {
                BlockBreak::Line
            } else {
                BlockBreak::Cell
            },
            ..Default::default()
        };
        let mut shown = cell(
            value,
            column_width(ctx, index),
            tokens.text_primary,
            numeric,
            Some(select),
        );
        if value.chars().count() > 40 {
            shown = shown.with_tooltip(value.clone());
        }
        row = row.child(shown);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{InspectorAction, Size};
    use roger_kit::Interaction;
    use roger_layout::ElementKind;
    use roger_protocol::{ApiCommand, ApiResponse, ReviewCommand, ReviewReply, TaskFileResponse};
    use roger_state::AppState;
    use roger_tokens::TokenBundle;

    fn count_rows(el: &Element) -> usize {
        let own = usize::from(
            el.test_id
                .as_deref()
                .is_some_and(|id| id.starts_with("file-csv-row-")),
        );
        own + el.children.iter().map(count_rows).sum::<usize>()
    }

    fn collect_row_alignments(el: &Element, out: &mut Vec<TextAlign>) {
        match &el.kind {
            ElementKind::Text { style, .. } => out.push(style.align),
            ElementKind::RichText { text, .. } => out.push(text.align),
            _ => {}
        }
        for child in &el.children {
            collect_row_alignments(child, out);
        }
    }

    fn find_by_id<'a>(el: &'a Element, id: &str) -> Option<&'a Element> {
        if el.test_id.as_deref() == Some(id) {
            return Some(el);
        }
        el.children.iter().find_map(|c| find_by_id(c, id))
    }

    #[test]
    fn large_csv_builds_only_visible_rows_and_right_aligns_numbers() {
        let mut csv = String::from("endpoint,requests,latency\n");
        for i in 1..=2_000 {
            csv.push_str(&format!("/api/v1/item/{i},{},{:.1}ms\n", i * 10, i as f64 * 0.5));
        }
        let mut state = AppState::empty_live(roger_state::DEFAULT_BACKEND_URL, false);
        state.apply_action(
            InspectorAction::OpenFile {
                task_id: Some("t1".into()),
                chat_id: None,
                path: "bench.csv".into(),
                line: None,
                line_end: None,
            }
            .into(),
        );
        let cmd: ApiCommand = ReviewCommand::ReadFile {
            task_id: "t1".into(),
            path: "bench.csv".into(),
        }
        .into();
        state.apply_response(
            &cmd,
            ApiResponse::Review(ReviewReply::ReadFile(Box::new(TaskFileResponse {
                path: "bench.csv".into(),
                display_path: "bench.csv".into(),
                content: Some(csv),
                ..Default::default()
            }))),
        );
        let tokens = TokenBundle::default().resolve(state.theme, state.accent, 0);
        let ui = Interaction::default();
        let ctx = RenderCtx {
            state: &state,
            tokens: &tokens,
            viewport: Size::new(1440.0, 900.0),
            time_sec: 0.0,
            ui: &ui,
            focused_test_id: None,
            hovered_test_id: None,
            hot_reload_generation: 0,
            measurer: None,
            precomputed_dock: None,
            cached_deck_cards: std::cell::OnceCell::new(),
        };
        let table = state.features.files.table.as_ref().unwrap();
        let root = build_table(&ctx, "bench.csv", table);
        let built = count_rows(&root);
        assert!(built > 0 && built < 100, "expected virtualized rows, got {built}");
        let row1 = find_by_id(&root, "file-csv-row-1").expect("first visible row");
        let mut aligns = Vec::new();
        collect_row_alignments(row1, &mut aligns);
        assert_eq!(
            aligns,
            vec![
                TextAlign::Right,
                TextAlign::Left,
                TextAlign::Right,
                TextAlign::Right
            ]
        );
    }
}
