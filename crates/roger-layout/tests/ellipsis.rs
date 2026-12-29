use roger_core::{Role, Size, TextMeasurer, TextStyle};
use roger_layout::{compute_frame, cut_to_width, Element, LayoutStyle};
use roger_text::FontEngine;

fn style() -> TextStyle {
    TextStyle {
        wrap: false,
        ..TextStyle::default()
    }
}

fn width(engine: &FontEngine, text: &str) -> f32 {
    engine.measure(text, &style(), None).width
}

#[test]
fn text_that_fits_exactly_is_left_whole() {
    let engine = FontEngine::new();
    let text = "Cache the weather lookups";
    let exact = width(&engine, text);
    assert_eq!(cut_to_width(text, &style(), exact, &engine), text);
    let cut = cut_to_width(text, &style(), exact - 4.0, &engine);
    assert!(cut.ends_with('…') && cut != text, "{cut}");
    assert!(width(&engine, &cut) <= exact - 4.0 + 0.5);
}

#[test]
fn wide_glyphs_and_emoji_are_cut_between_whole_characters() {
    let engine = FontEngine::new();
    for text in ["WWWWWWWWWWWWWWWW", "天気予報のキャッシュを作る", "👩‍👩‍👧‍👦👩‍👩‍👧‍👦👩‍👩‍👧‍👦👩‍👩‍👧‍👦"] {
        let half = width(&engine, text) / 2.0;
        let cut = cut_to_width(text, &style(), half, &engine);
        let kept = cut.strip_suffix('…').expect("an ellipsis");
        assert!(!kept.is_empty() && text.starts_with(kept), "{cut}");
        assert!(width(&engine, &cut) <= half + 0.5, "{cut}");
        if text.starts_with('👩') {
            assert_eq!(kept.len() % "👩‍👩‍👧‍👦".len(), 0, "{cut}");
        }
    }
}

#[test]
fn a_row_cuts_the_text_to_the_room_left_and_keeps_the_full_name() {
    let engine = FontEngine::new();
    let long = "A thread title far longer than the room the row has for it";
    let root = Element::column(Role::Window)
        .with_style(LayoutStyle::column().w(160.0))
        .child(Element::text(long, style()).ellipsis().with_test_id("name"));
    let frame = compute_frame(&root, Size::new(160.0, 100.0), &engine);
    let node = frame.ui_tree.find_by_test_id("name").expect("the name");
    assert_eq!(node.label, long);
    assert!(node.bounds.width <= 160.0, "{:?}", node.bounds);
}

#[test]
fn ellipsis_survives_with_style_and_respects_max_width_in_either_order() {
    let engine = FontEngine::new();
    let long = "For now, it'll only need to support Arch because we haven't tested Ubuntu yet";
    let variants = [
        Element::text(long, style())
            .ellipsis()
            .with_style(LayoutStyle::default().max_w(180.0)),
        Element::text(long, style())
            .with_style(LayoutStyle::default().max_w(180.0))
            .ellipsis(),
    ];
    for text_el in variants {
        let root = Element::row(Role::Window)
            .with_style(LayoutStyle::row().w(600.0))
            .child(text_el.with_test_id("pill-title"));
        let frame = compute_frame(&root, Size::new(600.0, 100.0), &engine);
        let node = frame
            .ui_tree
            .find_by_test_id("pill-title")
            .expect("pill title");
        assert!(node.bounds.width <= 180.0 + 0.5, "{:?}", node.bounds);
        let painted = frame
            .paint_list
            .commands
            .iter()
            .find_map(|cmd| match cmd {
                roger_core::PaintCommand::Text { text, bounds, .. } => Some((text, bounds)),
                _ => None,
            })
            .expect("painted text");
        assert!(painted.0.ends_with('…'), "expected ellipsis, got {:?}", painted.0);
        assert!(
            width(&engine, painted.0) <= painted.1.width + 0.5,
            "painted text {:?} wider than {:?}",
            painted.0,
            painted.1
        );
    }
}

#[test]
fn max_lines_wraps_up_to_limit_and_truncates_excess_with_ellipsis() {
    let engine = FontEngine::new();
    let wrap_style = TextStyle {
        size: 12.0,
        line_height: 1.45,
        wrap: true,
        ..TextStyle::default()
    };
    let line_h = wrap_style.size * wrap_style.line_height;
    let long = "This quoted passage from the implementation plan is deliberately long so that when it wraps inside a narrow side chat container it would normally span seven or eight full lines unless clamped cleanly at four lines with a trailing ellipsis.";
    let root = Element::column(Role::Window)
        .with_style(LayoutStyle::column().w(240.0).align(roger_layout::Align::Start))
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().max_w_full().min_w(0.0))
                .child(
                    Element::text(long, wrap_style.clone())
                        .max_lines(4)
                        .with_test_id("clamped"),
                ),
        );
    let frame = compute_frame(&root, Size::new(240.0, 300.0), &engine);
    let node = frame.ui_tree.find_by_test_id("clamped").expect("clamped node");
    assert_eq!(node.label, long);
    assert!(node.bounds.width <= 240.0 + 0.5, "{:?}", node.bounds);
    assert!(
        (node.bounds.height - 4.0 * line_h).abs() <= 0.5,
        "expected 4 lines ({}), got {}",
        4.0 * line_h,
        node.bounds.height
    );
    let painted = frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::Text { text, bounds, .. } => Some((text, bounds)),
            _ => None,
        })
        .expect("painted text");
    assert!(painted.0.ends_with('…'), "expected ellipsis, got {:?}", painted.0);
    let measured = engine.measure(painted.0, &wrap_style, Some(painted.1.width));
    assert!(measured.line_count <= 4, "got {} lines for {:?}", measured.line_count, painted.0);
    assert!(measured.width <= painted.1.width + 0.5);

    let short = "Short two-word quote";
    let short_root = Element::column(Role::Window)
        .with_style(LayoutStyle::column().w(240.0).align(roger_layout::Align::Start))
        .child(
            Element::column(Role::Region)
                .with_style(LayoutStyle::column().max_w_full().min_w(0.0))
                .child(
                    Element::text(short, wrap_style.clone())
                        .max_lines(4)
                        .with_test_id("short"),
                ),
        );
    let short_frame = compute_frame(&short_root, Size::new(240.0, 300.0), &engine);
    let short_node = short_frame
        .ui_tree
        .find_by_test_id("short")
        .expect("short node");
    assert!((short_node.bounds.height - line_h).abs() <= 0.5);
    let short_painted = short_frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            roger_core::PaintCommand::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .expect("short painted text");
    assert_eq!(short_painted, short);
}

#[test]
fn wrapping_split_row_wraps_badges_and_truncates_oversized_names_inside_narrow_card() {
    let engine = FontEngine::new();
    let badge = |id: &str, text: &str| {
        Element::row(Role::Badge)
            .with_test_id(id)
            .with_style(
                LayoutStyle::row()
                    .px(5.0)
                    .py(1.0)
                    .shrink(0.0)
                    .min_w(0.0)
                    .max_w_full(),
            )
            .child(Element::text(text, style()).ellipsis())
    };
    let build_card = |name: &str| {
        let left = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .gap(5.0)
                    .align(roger_layout::Align::Center)
                    .wrapping()
                    .min_w(0.0)
                    .max_w_full(),
            )
            .child(
                Element::row(Role::Region)
                    .with_style(
                        LayoutStyle::row()
                            .gap(5.0)
                            .align(roger_layout::Align::Center)
                            .min_w(0.0)
                            .max_w_full(),
                    )
                    .child(
                        Element::container(Role::Region)
                            .with_style(LayoutStyle::default().w(5.0).h(5.0).shrink(0.0)),
                    )
                    .child(Element::text(name, style()).ellipsis().with_test_id("name")),
            )
            .child(badge("stage", "Open"))
            .child(badge("outdated", "Outdated"));

        let head = Element::row(Role::Region)
            .with_style(
                LayoutStyle::row()
                    .w_full()
                    .gap(5.0)
                    .align(roger_layout::Align::Center)
                    .justify(roger_layout::Justify::SpaceBetween)
                    .wrapping()
                    .min_w(0.0),
            )
            .child(left)
            .child(
                Element::text("5 running · 1 paused", style())
                    .ellipsis()
                    .with_test_id("counts")
                    .with_style(LayoutStyle::default().shrink(0.0).max_w_full()),
            );

        Element::column(Role::Window)
            .with_test_id("card")
            .with_style(LayoutStyle::column().w(234.0))
            .child(head)
    };

    for worker_name in [
        "omarchy",
        "production-linux-build-worker-us-west-2-very-long-hostname",
    ] {
        let frame = compute_frame(&build_card(worker_name), Size::new(234.0, 200.0), &engine);
        let card = frame.ui_tree.find_by_test_id("card").expect("card").bounds;
        for id in ["name", "stage", "outdated", "counts"] {
            let bounds = frame.ui_tree.find_by_test_id(id).expect(id).bounds;
            assert!(
                bounds.x >= card.x - 0.5 && bounds.x + bounds.width <= card.x + card.width + 0.5,
                "worker={worker_name:?} {id} {bounds:?} overflows card {card:?}"
            );
        }
    }
}

