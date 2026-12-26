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
