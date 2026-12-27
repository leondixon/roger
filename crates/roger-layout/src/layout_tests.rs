use crate::{
    compute_frame, AbsoluteInset, Align, Dim, Element, Justify, LayerSpec, LayoutStyle, Placement,
    Side,
};
use roger_core::{
    Anchor, ApproxTextMeasurer, Color, CursorKind, FontKind, IconKind, ObjectFit, PaintCommand,
    PixelSpriteKind, Point, Rect, RichText, Role, Size, TextMeasurer, TextStyle, Transform,
    UiAction, WebContent,
};

#[test]
fn computes_row_and_column_flexbox_with_gap_padding_and_grow() {
    let root = Element::container(Role::Window)
        .with_test_id("root")
        .with_style(
            LayoutStyle::row()
                .w(400.0)
                .h(200.0)
                .p(10.0)
                .gap(20.0),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("sidebar")
                .with_style(LayoutStyle::column().w(100.0).h_full()),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("main")
                .with_style(LayoutStyle::column().grow(1.0).h_full().gap(10.0).p(8.0))
                .child(
                    Element::container(Role::Region)
                        .with_test_id("header")
                        .with_style(LayoutStyle::row().h(40.0)),
                )
                .child(
                    Element::container(Role::Region)
                        .with_test_id("body")
                        .with_style(LayoutStyle::column().grow(1.0)),
                ),
        );

    let frame = compute_frame(&root, Size::new(400.0, 200.0), &ApproxTextMeasurer);

    let sidebar = frame.ui_tree.find_by_test_id("sidebar").unwrap();
    assert_eq!(sidebar.bounds, Rect::new(10.0, 10.0, 100.0, 180.0));

    let main = frame.ui_tree.find_by_test_id("main").unwrap();
    assert_eq!(main.bounds, Rect::new(130.0, 10.0, 260.0, 180.0));

    let header = frame.ui_tree.find_by_test_id("header").unwrap();
    assert_eq!(header.bounds, Rect::new(138.0, 18.0, 244.0, 40.0));

    let body = frame.ui_tree.find_by_test_id("body").unwrap();
    assert_eq!(body.bounds, Rect::new(138.0, 68.0, 244.0, 114.0));
}

#[test]
fn web_element_reports_its_clip_and_what_is_painted_over_it() {
    let page = || {
        Element::web(
            "page",
            WebContent::Html {
                html: "<p>hi</p>".into(),
            },
        )
        .with_background(Color::BLACK)
        .with_style(LayoutStyle::column().w(200.0).h(300.0).shrink(0.0))
        .child(
            Element::container(Role::Region)
                .with_background(Color::WHITE)
                .with_style(LayoutStyle::column().w(50.0).h(50.0)),
        )
    };
    let scroller = Element::container(Role::Region)
        .with_style(LayoutStyle::column().w(200.0).h(100.0).clip())
        .child(page());
    let popover = Element::container(Role::Dialog)
        .with_background(Color::WHITE)
        .with_style(LayoutStyle::column().absolute(Rect::new(150.0, 20.0, 100.0, 30.0)));
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(400.0).h(400.0))
        .child(scroller)
        .child(popover);

    let frame = compute_frame(&root, Size::new(400.0, 400.0), &ApproxTextMeasurer);

    let [surface] = frame.web_surfaces.as_slice() else {
        panic!("expected one web surface, got {:?}", frame.web_surfaces);
    };
    assert_eq!(surface.bounds, Rect::new(0.0, 0.0, 200.0, 300.0));
    assert_eq!(surface.clip, Some(Rect::new(0.0, 0.0, 200.0, 100.0)));
    assert_eq!(surface.occluders, vec![Rect::new(150.0, 20.0, 50.0, 30.0)]);
}

#[test]
fn measures_wrapped_text_intrinsically_with_approx_measurer() {
    let style = TextStyle {
        font: FontKind::Sans,
        size: 14.0,
        line_height: 1.5,
        wrap: true,
        ..TextStyle::default()
    };
    let long_text = "The quick brown fox jumps over the lazy dog inside a narrow column";
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(140.0).p(10.0))
        .child(
            Element::text(long_text, style.clone())
                .with_test_id("paragraph"),
        );

    let frame = compute_frame(&root, Size::new(140.0, 400.0), &ApproxTextMeasurer);
    let para = frame.ui_tree.find_by_test_id("paragraph").unwrap();
    let expected = ApproxTextMeasurer.measure(long_text, &style, Some(120.0));

    assert!(expected.line_count > 1);
    assert_eq!(para.bounds.width, 120.0);
    assert!((para.bounds.height - expected.height).abs() < 1.0);

    let text_cmd = frame
        .paint_list
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            PaintCommand::Text { bounds, text, .. } => Some((*bounds, text.as_str())),
            _ => None,
        })
        .expect("emits Text paint command");
    assert_eq!(text_cmd.0, para.bounds);
    assert_eq!(text_cmd.1, long_text);
}

#[test]
fn emits_push_pop_clip_and_clips_hit_regions() {
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(300.0).h(300.0))
        .child(
            Element::container(Role::List)
                .with_test_id("viewport")
                .with_style(LayoutStyle::column().w(200.0).h(100.0).clip())
                .with_background(Color::BLACK)
                .child(
                    Element::container(Role::Button)
                        .with_test_id("visible-btn")
                        .with_label("Visible")
                        .with_style(LayoutStyle::row().h(40.0).shrink(0.0))
                        .with_action(UiAction::Custom("visible".into())),
                )
                .child(
                    Element::container(Role::Button)
                        .with_test_id("partial-btn")
                        .with_label("Partial")
                        .with_style(LayoutStyle::row().h(80.0).shrink(0.0))
                        .with_action(UiAction::Custom("partial".into())),
                )
                .child(
                    Element::container(Role::Button)
                        .with_test_id("offscreen-btn")
                        .with_label("Offscreen")
                        .with_style(LayoutStyle::row().h(40.0).shrink(0.0))
                        .with_action(UiAction::Custom("offscreen".into())),
                ),
        );

    let frame = compute_frame(&root, Size::new(300.0, 300.0), &ApproxTextMeasurer);

    let push_pos = frame
        .paint_list
        .commands
        .iter()
        .position(|c| matches!(c, PaintCommand::PushClip { bounds } if *bounds == Rect::new(0.0, 0.0, 200.0, 100.0)));
    let pop_pos = frame
        .paint_list
        .commands
        .iter()
        .position(|c| matches!(c, PaintCommand::PopClip));
    assert!(push_pos.is_some());
    assert!(pop_pos.is_some());
    assert!(push_pos.unwrap() < pop_pos.unwrap());

    let visible_hit = frame.hit_test(Point::new(50.0, 20.0)).unwrap();
    assert_eq!(visible_hit.test_id.as_deref(), Some("visible-btn"));
    assert_eq!(visible_hit.action, Some(UiAction::Custom("visible".into())));
    assert_eq!(visible_hit.cursor, CursorKind::Pointer);

    let partial_inside = frame.hit_test(Point::new(50.0, 90.0)).unwrap();
    assert_eq!(partial_inside.test_id.as_deref(), Some("partial-btn"));
    assert_eq!(partial_inside.bounds, Rect::new(0.0, 40.0, 200.0, 60.0));

    assert!(frame.hit_test(Point::new(50.0, 110.0)).is_none());
    assert!(frame.hit_test(Point::new(50.0, 130.0)).is_none());
    assert!(frame.action_for_test_id("offscreen-btn").is_none());
}

#[test]
fn formats_indented_ui_tree_hierarchy() {
    let root = Element::container(Role::Window)
        .with_test_id("app-root")
        .with_label("Roger")
        .with_style(LayoutStyle::column().w_full().h_full())
        .child(
            Element::container(Role::TabList)
                .with_label("Filters")
                .with_style(LayoutStyle::row().gap(4.0))
                .child(
                    Element::container(Role::Tab)
                        .with_test_id("tab-all")
                        .with_label("All")
                        .with_selected(true),
                )
                .child(
                    Element::container(Role::Button)
                        .with_test_id("send-btn")
                        .with_label("Send")
                        .with_focused(true)
                        .with_focusable(true),
                ),
        );

    let frame = compute_frame(&root, Size::new(800.0, 600.0), &ApproxTextMeasurer);
    let formatted = frame.ui_tree.format_indented();

    assert_eq!(
        formatted,
        concat!(
            "- window \"Roger\" [id=app-root]\n",
            "  - tablist \"Filters\"\n",
            "    - tab \"All\" [id=tab-all] [selected]\n",
            "    - button \"Send\" [id=send-btn] [focused]\n",
        )
    );
}

#[test]
fn measures_icons_as_squares_and_emits_orbit25_and_absolute_nodes() {
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::row().w(300.0).h(200.0).align(Align::Start))
        .child(
            Element::icon(IconKind::Sparkle, Color::WHITE, 18.0).with_test_id("sparkle-icon"),
        )
        .child(
            Element::orbit25(1.5, 4, true, Color::WHITE)
                .with_test_id("orbit")
                .with_style(LayoutStyle::default().w(64.0).h(64.0)),
        )
        .child(
            Element::container(Role::Dialog)
                .with_test_id("overlay")
                .with_style(LayoutStyle::default().absolute(Rect::new(40.0, 50.0, 120.0, 80.0)))
                .with_background(Color::BLACK),
        );

    let frame = compute_frame(&root, Size::new(300.0, 200.0), &ApproxTextMeasurer);

    let icon = frame.ui_tree.find_by_test_id("sparkle-icon").unwrap();
    assert_eq!(icon.bounds, Rect::new(0.0, 0.0, 18.0, 18.0));

    let orbit = frame.ui_tree.find_by_test_id("orbit").unwrap();
    assert_eq!(orbit.bounds, Rect::new(18.0, 0.0, 64.0, 64.0));

    let overlay = frame.ui_tree.find_by_test_id("overlay").unwrap();
    assert_eq!(overlay.bounds, Rect::new(40.0, 50.0, 120.0, 80.0));

    assert!(frame
        .paint_list
        .commands
        .iter()
        .any(|c| matches!(c, PaintCommand::Icon { icon: IconKind::Sparkle, bounds, .. } if *bounds == Rect::new(0.0, 0.0, 18.0, 18.0))));
    assert!(frame
        .paint_list
        .commands
        .iter()
        .any(|c| matches!(c, PaintCommand::Orbit25 { active_workers: 4, dark_mode: true, bounds, .. } if *bounds == Rect::new(18.0, 0.0, 64.0, 64.0))));
}

#[test]
fn an_overlay_with_an_anchor_is_placed_against_it() {
    let mut layer = LayerSpec::overlay();
    layer.anchor = Some(Anchor::Node("field".into()));
    layer.placement = Placement {
        side: Side::Top,
        align: Align::Center,
        offset: 10.0,
    };
    let root = Element::column(Role::Region)
        .with_style(LayoutStyle::column().w(400.0).h(300.0).justify(Justify::End))
        .child(
            Element::container(Role::Region)
                .with_test_id("field")
                .with_style(LayoutStyle::default().h(40.0)),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("notice")
                .with_style(LayoutStyle::default().w(100.0).h(30.0))
                .with_layer(layer),
        );
    let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);
    let notice = frame.ui_tree.find_by_test_id("notice").expect("notice");
    assert_eq!(notice.bounds, Rect::new(150.0, 220.0, 100.0, 30.0));
}

#[test]
fn positions_absolute_inset_anchors_and_bars() {
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(800.0).h(600.0))
        .child(
            Element::container(Role::Region)
                .with_test_id("threads-dock")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::br(16.0, 16.0))
                        .w(220.0)
                        .h(48.0),
                ),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("orch-bottom-left")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::bl(16.0, 16.0))
                        .w(140.0)
                        .h(32.0),
                ),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("auto-br")
                .with_style(LayoutStyle::row().pos_absolute(AbsoluteInset::br(16.0, 16.0)))
                .child(Element::icon(IconKind::Sparkle, Color::WHITE, 24.0)),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("top-left")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::tl(12.0, 24.0))
                        .w(100.0)
                        .h(28.0),
                ),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("top-right")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::tr(12.0, 16.0))
                        .w(120.0)
                        .h(28.0),
                ),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("launcher-dock")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::bottom_bar(0.0))
                        .h(64.0),
                ),
        )
        .child(
            Element::container(Role::Dialog)
                .with_test_id("deck-overlay")
                .with_style(LayoutStyle::column().pos_absolute(AbsoluteInset::fill())),
        )
        .child(
            Element::container(Role::Region)
                .with_test_id("net-toolbar")
                .with_style(
                    LayoutStyle::row()
                        .pos_absolute(AbsoluteInset::new(
                            Some(12.0),
                            Some(16.0),
                            None,
                            Some(104.0),
                        ))
                        .h(36.0),
                ),
        );

    let frame = compute_frame(&root, Size::new(800.0, 600.0), &ApproxTextMeasurer);

    let threads_dock = frame.ui_tree.find_by_test_id("threads-dock").unwrap();
    assert_eq!(threads_dock.bounds, Rect::new(564.0, 536.0, 220.0, 48.0));

    let bottom_left = frame.ui_tree.find_by_test_id("orch-bottom-left").unwrap();
    assert_eq!(bottom_left.bounds, Rect::new(16.0, 552.0, 140.0, 32.0));

    let auto_br = frame.ui_tree.find_by_test_id("auto-br").unwrap();
    assert_eq!(auto_br.bounds, Rect::new(760.0, 560.0, 24.0, 24.0));

    let top_left = frame.ui_tree.find_by_test_id("top-left").unwrap();
    assert_eq!(top_left.bounds, Rect::new(24.0, 12.0, 100.0, 28.0));

    let top_right = frame.ui_tree.find_by_test_id("top-right").unwrap();
    assert_eq!(top_right.bounds, Rect::new(664.0, 12.0, 120.0, 28.0));

    let launcher = frame.ui_tree.find_by_test_id("launcher-dock").unwrap();
    assert_eq!(launcher.bounds, Rect::new(0.0, 536.0, 800.0, 64.0));

    let overlay = frame.ui_tree.find_by_test_id("deck-overlay").unwrap();
    assert_eq!(overlay.bounds, Rect::new(0.0, 0.0, 800.0, 600.0));

    let toolbar = frame.ui_tree.find_by_test_id("net-toolbar").unwrap();
    assert_eq!(toolbar.bounds, Rect::new(104.0, 12.0, 680.0, 36.0));
}

#[test]
fn emits_pixel_art_and_radial_glow_paint_commands() {
    let glow_color = Color::rgba(0.37, 0.42, 0.82, 0.25);
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::row().w(400.0).h(300.0).align(Align::Start))
        .child(
            Element::radial_glow(0.5, 0.25, 220.0, 140.0, glow_color)
                .with_test_id("ambient-glow")
                .with_style(LayoutStyle::default().pos_absolute(AbsoluteInset::fill())),
        )
        .child(
            Element::pixel_art(PixelSpriteKind::RogerAppIcon, 32.0)
                .with_test_id("roger-app-icon"),
        )
        .child(
            Element::pixel_art(PixelSpriteKind::CrewBot(2), 20.0).with_test_id("crew-bot-icon"),
        );

    let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);

    let glow = frame.ui_tree.find_by_test_id("ambient-glow").unwrap();
    assert_eq!(glow.bounds, Rect::new(0.0, 0.0, 400.0, 300.0));

    let app_icon = frame.ui_tree.find_by_test_id("roger-app-icon").unwrap();
    assert_eq!(app_icon.bounds, Rect::new(0.0, 0.0, 32.0, 32.0));

    let bot_icon = frame.ui_tree.find_by_test_id("crew-bot-icon").unwrap();
    assert_eq!(bot_icon.bounds, Rect::new(32.0, 0.0, 20.0, 20.0));

    assert!(frame.paint_list.commands.iter().any(|c| {
        matches!(
            c,
            PaintCommand::RadialGlow {
                bounds,
                center,
                radius_x,
                radius_y,
                color,
            } if *bounds == Rect::new(0.0, 0.0, 400.0, 300.0)
                && *center == Point::new(200.0, 75.0)
                && (*radius_x - 220.0).abs() < f32::EPSILON
                && (*radius_y - 140.0).abs() < f32::EPSILON
                && *color == glow_color
        )
    }));

    assert!(frame.paint_list.commands.iter().any(|c| {
        matches!(
            c,
            PaintCommand::PixelArt {
                bounds,
                sprite: PixelSpriteKind::RogerAppIcon,
            } if *bounds == Rect::new(0.0, 0.0, 32.0, 32.0)
        )
    }));

    assert!(frame.paint_list.commands.iter().any(|c| {
        matches!(
            c,
            PaintCommand::PixelArt {
                bounds,
                sprite: PixelSpriteKind::CrewBot(2),
            } if *bounds == Rect::new(32.0, 0.0, 20.0, 20.0)
        )
    }));
}

#[test]
fn transform_moves_hit_regions_with_the_painted_children() {
    let node = Element::container(Role::Button)
        .with_test_id("node")
        .with_style(LayoutStyle::default().absolute(Rect::new(20.0, 10.0, 40.0, 20.0)));
    let canvas = Element::container(Role::Canvas)
        .with_style(LayoutStyle::default().absolute(Rect::new(100.0, 50.0, 200.0, 100.0)).clip())
        .with_transform(Transform::new(5.0, 6.0, 2.0))
        .child(node);
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(400.0).h(300.0))
        .child(canvas);
    let frame = compute_frame(&root, Size::new(400.0, 300.0), &ApproxTextMeasurer);
    let hit = frame.hit_regions.iter().find(|h| h.test_id.as_deref() == Some("node")).unwrap();
    assert_eq!(hit.bounds, Rect::new(145.0, 76.0, 80.0, 40.0));
    assert!(frame.paint_list.commands.contains(&PaintCommand::PushTransform(
        Transform::new(105.0, 56.0, 2.0)
    )));
}

#[test]
fn images_shrink_to_fit_and_keep_their_shape() {
    let image = Element::image("k", Size::new(400.0, 200.0), ObjectFit::Contain);
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(100.0).h(300.0).align(Align::Start))
        .child(image);
    let frame = compute_frame(&root, Size::new(100.0, 300.0), &ApproxTextMeasurer);
    let bounds = frame.paint_list.commands.iter().find_map(|c| match c {
        PaintCommand::Image { bounds, .. } => Some(*bounds),
        _ => None,
    });
    assert_eq!(bounds, Some(Rect::new(0.0, 0.0, 100.0, 50.0)));
}

#[test]
fn fractional_text_heights_accumulate_without_per_row_drift() {
    let style = TextStyle {
        size: 9.5,
        line_height: 1.25,
        wrap: false,
        ..TextStyle::default()
    };
    let mut list = Element::column(Role::List)
        .with_test_id("list")
        .with_style(LayoutStyle::column().w(200.0));
    for i in 0..12 {
        list = list.child(
            Element::text(format!("row {i}"), style.clone()).with_test_id(format!("row-{i}")),
        );
    }
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(200.0).h(300.0).align(Align::Start))
        .child(list);
    let frame = compute_frame(&root, Size::new(200.0, 300.0), &ApproxTextMeasurer);
    let list_bounds = frame.ui_tree.find_by_test_id("list").unwrap().bounds;
    assert!((list_bounds.height - 142.5).abs() < 0.01, "got {}", list_bounds.height);
    let last_bounds = frame.ui_tree.find_by_test_id("row-11").unwrap().bounds;
    assert!((last_bounds.y - 130.625).abs() < 0.01, "got {}", last_bounds.y);
}

#[test]
fn clipped_icons_are_omitted_from_paint_list() {
    let offscreen = Element::icon(roger_core::IconKind::Loader2, Color::WHITE, 12.0)
        .with_style(LayoutStyle::default().absolute(Rect::new(0.0, 200.0, 12.0, 12.0)));
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(100.0).h(100.0).clip())
        .child(offscreen);
    let frame = compute_frame(&root, Size::new(100.0, 100.0), &ApproxTextMeasurer);
    assert!(!frame
        .paint_list
        .commands
        .iter()
        .any(|c| matches!(c, PaintCommand::Icon { .. })));
}

#[test]
fn grid_columns_align_across_rows_and_fill_the_width() {
    let style = TextStyle::default();
    let mut grid = Element::container(Role::Region).with_style(LayoutStyle::grid(2).w(400.0));
    for (i, text) in ["a", "b", "a much longer cell", "c"].into_iter().enumerate() {
        grid = grid.child(Element::text(text, style.clone()).with_test_id(format!("c{i}")));
    }
    let frame = compute_frame(&grid, Size::new(400.0, 200.0), &ApproxTextMeasurer);
    let cell = |i: usize| frame.ui_tree.find_by_test_id(&format!("c{i}")).unwrap().bounds;
    assert_eq!(cell(1).x, cell(3).x);
    assert!(cell(2).y > cell(0).y);
    assert!(cell(0).width > cell(1).width);
    assert!((cell(3).x + cell(3).width - 400.0).abs() < 0.5);
}

#[test]
fn icon_rotation_is_preserved_in_paint_command() {
    let icon = Element::icon(roger_core::IconKind::ChevronDown, Color::WHITE, 10.0)
        .with_rotation(-std::f32::consts::FRAC_PI_2);
    let root = Element::container(Role::Window)
        .with_style(LayoutStyle::column().w(100.0).h(100.0))
        .child(icon);
    let frame = compute_frame(&root, Size::new(100.0, 100.0), &ApproxTextMeasurer);
    let angle = frame.paint_list.commands.iter().find_map(|c| match c {
        PaintCommand::Icon {
            icon: roger_core::IconKind::ChevronDown,
            rotation,
            ..
        } => Some(*rotation),
        _ => None,
    });
    assert_eq!(angle, Some(-std::f32::consts::FRAC_PI_2));
}

#[test]
fn rich_text_ellipsis_truncates_and_preserves_leading_span_style() {
    let style = TextStyle {
        size: 11.0,
        wrap: false,
        ..TextStyle::default()
    };
    let mut key_span = roger_core::TextSpan::new("ENG-101", &style);
    key_span.color = Color::rgb(0.5, 0.6, 1.0);
    let rest_span = roger_core::TextSpan::new(
        ": Unify multi-currency VAT rounding across receipt printer",
        &style,
    );
    let mut el = Element::rich_text(RichText::new(&style, vec![key_span, rest_span])).ellipsis();
    el.style.max_width = Dim::Px(140.0);
    let root = Element::row(Role::Window)
        .with_style(LayoutStyle::row().w(400.0).h(40.0))
        .child(el);
    let frame = compute_frame(&root, Size::new(400.0, 40.0), &ApproxTextMeasurer);
    let painted = frame
        .paint_list
        .commands
        .iter()
        .find_map(|c| match c {
            PaintCommand::RichText { text, .. } => Some(text),
            _ => None,
        })
        .expect("painted rich text");
    assert_eq!(painted.spans[0].text, "ENG-101");
    assert_eq!(painted.spans[0].color, Color::rgb(0.5, 0.6, 1.0));
    let plain = painted.plain_text();
    assert!(plain.ends_with('…'), "expected ellipsis, got {plain:?}");
    assert!(plain.len() < 40, "expected truncated text, got {plain:?}");
}
