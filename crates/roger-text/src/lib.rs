pub mod composer;
pub mod diff;
mod faces;
pub mod font;
pub mod highlight;
pub mod markdown;
pub mod md;
mod rich;
pub mod select;
pub mod slack_mrkdwn;

pub use composer::{scan_composer_tokens, ComposerToken, ComposerTokenKind, TextBuffer};
pub use diff::{parse_unified_diff, DiffLine, DiffLineKind};
pub use font::FontEngine;
pub use markdown::{parse_markdown, AlertKind, MdBlock};

pub fn clear_caches() {
    diff::clear_cache();
    md::clear_cache();
    highlight::clear_cache();
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{
        FontKind, FontWeight, GlyphRasterizer, Rect, TextAlign, TextMeasurer, TextStyle,
    };

    #[test]
    fn loads_system_fonts_and_rasterizes_a() {
        let engine = FontEngine::new();
        assert!(engine.has_sans_font());
        assert!(engine.has_mono_font());

        let regular = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::Regular, 28)
            .expect("glyph A should rasterize");
        assert!(regular.width > 0);
        assert!(regular.height > 0);
        assert_eq!(regular.alpha.len(), (regular.width * regular.height) as usize);
        assert!(regular.alpha.iter().any(|&a| a > 128));
        assert!(regular.offset_y < 0.0);
        assert!(regular.advance > 0.0);

        let cached = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::Regular, 28)
            .expect("cached glyph A");
        assert_eq!(regular, cached);

        let medium = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::Medium, 28)
            .expect("medium glyph A should rasterize");
        let semibold = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::SemiBold, 28)
            .expect("semibold glyph A should rasterize");
        let bold = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::Bold, 28)
            .expect("bold glyph A should rasterize");
        assert!(bold.width >= regular.width);
        let regular_ink: u64 = regular.alpha.iter().map(|&a| u64::from(a)).sum();
        let medium_ink: u64 = medium.alpha.iter().map(|&a| u64::from(a)).sum();
        let semibold_ink: u64 = semibold.alpha.iter().map(|&a| u64::from(a)).sum();
        let bold_ink: u64 = bold.alpha.iter().map(|&a| u64::from(a)).sum();
        assert!(medium_ink > regular_ink);
        assert!(semibold_ink > medium_ink);
        assert!(bold_ink > semibold_ink);

        let w = |size: f32, weight: FontWeight, text: &str| {
            engine
                .measure(
                    text,
                    &TextStyle {
                        font: FontKind::Sans,
                        size,
                        weight,
                        wrap: false,
                        ..TextStyle::default()
                    },
                    None,
                )
                .width
        };
        for (size, weight, text, expected, tolerance) in [
            (11.0, FontWeight::Medium, "Autonomous", 67.37, 3.0),
            (11.0, FontWeight::Medium, "Settings", 44.62, 2.5),
            (13.5, FontWeight::Regular, "Ask for something to be done…", 195.1, 5.0),
            (16.0, FontWeight::SemiBold, "Try two receipt layouts", 172.5, 5.0),
        ] {
            // why: the widths are San Francisco's, and layouts are tuned to them.
            let tolerance = if cfg!(target_os = "macos") { tolerance } else { expected * 0.1 };
            let width = w(size, weight, text);
            assert!(
                (width - expected).abs() <= tolerance,
                "{text:?} is {width} wide, expected {expected} within {tolerance}"
            );
        }

        let mono = engine
            .rasterize_glyph('A', FontKind::Mono, FontWeight::Regular, 24)
            .expect("mono glyph A");
        assert!(mono.width > 0 && mono.height > 0);

        assert!(engine
            .rasterize_glyph(' ', FontKind::Sans, FontWeight::Regular, 28)
            .is_none());
    }

    #[test]
    fn subpixel_rasterization_shifts_centroid_and_preserves_fractional_sizes() {
        let engine = FontEngine::new();
        let centroid_x = |g: &roger_core::RasterizedGlyph| -> f32 {
            let mut sum_w = 0.0f32;
            let mut sum_wx = 0.0f32;
            for y in 0..g.height {
                for x in 0..g.width {
                    let a = f32::from(g.alpha[(y * g.width + x) as usize]);
                    sum_w += a;
                    sum_wx += a * (g.offset_x + x as f32 + 0.5);
                }
            }
            sum_wx / sum_w.max(1.0)
        };

        let bins: Vec<f32> = (0..4u8)
            .map(|sub| {
                let g = engine
                    .rasterize_glyph_subpixel('l', FontKind::Sans, FontWeight::Regular, 48, sub)
                    .expect("subpixel glyph should rasterize");
                centroid_x(&g)
            })
            .collect();
        for pair in bins.windows(2) {
            let delta = pair[1] - pair[0];
            assert!(
                (delta - 0.25).abs() < 0.06,
                "expected ~0.25px shift between subpixel bins, got {delta:.3} ({bins:?})"
            );
        }

        let g_13_5 = engine
            .rasterize_glyph_subpixel('m', FontKind::Sans, FontWeight::Regular, 54, 0)
            .expect("13.5px glyph");
        let g_14_0 = engine
            .rasterize_glyph_subpixel('m', FontKind::Sans, FontWeight::Regular, 56, 0)
            .expect("14.0px glyph");
        assert_ne!(g_13_5.alpha, g_14_0.alpha);
    }

    #[test]
    fn baseline_and_offset_convention_aligns_inside_bounds() {
        let engine = FontEngine::new();
        let style = TextStyle {
            font: FontKind::Sans,
            size: 16.0,
            weight: FontWeight::Regular,
            line_height: 1.5,
            ..TextStyle::default()
        };
        let bounds = Rect::new(10.0, 20.0, 200.0, 40.0);
        let scale = 2.0;
        let glyphs = engine.layout_text("Ag", &style, bounds, scale);
        assert_eq!(glyphs.len(), 2);
        for g in &glyphs {
            let raster = engine
                .rasterize_glyph(g.ch, g.font, g.weight, g.px_size)
                .expect("glyph should rasterize");
            let draw_x = g.x * scale + raster.offset_x;
            let draw_y = g.y * scale + raster.offset_y;
            assert!(draw_x >= bounds.x * scale - 2.0);
            assert!(draw_y >= bounds.y * scale - 2.0);
            assert!(draw_y + raster.height as f32 <= (bounds.y + 24.0) * scale + 2.0);
        }
    }

    #[test]
    fn fallback_engine_never_panics_and_rasterizes() {
        let engine = FontEngine::fallback_only();
        assert!(!engine.has_sans_font());
        assert!(!engine.has_mono_font());

        let glyph = engine
            .rasterize_glyph('A', FontKind::Sans, FontWeight::Regular, 20)
            .expect("fallback glyph A");
        assert!(glyph.width > 0 && glyph.height > 0);
        assert!(glyph.alpha.contains(&255));

        let style = TextStyle::default();
        let metrics = engine.measure("Hello fallback world", &style, Some(60.0));
        assert!(metrics.line_count >= 2);
        assert!(metrics.height > style.size);
    }

    #[test]
    fn measure_and_layout_wrap_and_align() {
        let engine = FontEngine::new();
        let style = TextStyle {
            font: FontKind::Sans,
            size: 14.0,
            weight: FontWeight::Regular,
            line_height: 1.5,
            align: TextAlign::Left,
            wrap: true,
            ..TextStyle::default()
        };

        let single = engine.measure("Roger builds fast native UIs", &style, None);
        assert_eq!(single.line_count, 1);

        let wrapped = engine.measure("Roger builds fast native UIs", &style, Some(90.0));
        assert!(wrapped.line_count >= 2);
        assert!(wrapped.height >= single.height * 2.0);
        assert!(wrapped.width <= 91.0);

        let multiline = engine.measure("Line 1\nLine 2\nLine 3", &style, None);
        assert_eq!(multiline.line_count, 3);

        let bounds = Rect::new(20.0, 10.0, 200.0, 100.0);
        let left_glyphs = engine.layout_text("Hello\nWorld", &style, bounds, 2.0);
        assert_eq!(left_glyphs.len(), 10);
        assert_eq!(left_glyphs[0].px_size, 28);
        assert!((left_glyphs[0].x - 20.0).abs() < 0.01);
        assert!(left_glyphs[5].y > left_glyphs[0].y);
        assert!(left_glyphs[1].x > left_glyphs[0].x);

        let center_style = TextStyle {
            align: TextAlign::Center,
            ..style.clone()
        };
        let center_glyphs = engine.layout_text("Hi", &center_style, bounds, 2.0);
        assert!(center_glyphs[0].x > bounds.x + 50.0);

        let right_style = TextStyle {
            align: TextAlign::Right,
            ..style
        };
        let right_glyphs = engine.layout_text("Hi", &right_style, bounds, 2.0);
        assert!(right_glyphs[0].x > center_glyphs[0].x);
    }

    #[test]
    fn parses_markdown_blocks_alerts_and_fenced_rust() {
        let md = concat!(
            "# Heading One\n",
            "\n",
            "A paragraph that spans\n",
            "two lines.\n",
            "\n",
            "- First item\n",
            "* Second item\n",
            "\n",
            "> [!TIP]\n",
            "> Keep glyphs cached in the atlas.\n",
            "> Baseline Y makes alignment exact.\n",
            "\n",
            "```rust\n",
            "fn add(a: i32, b: i32) -> i32 {\n",
            "    a + b\n",
            "}\n",
            "```\n",
            "\n",
            "---\n",
            "\n",
            "### Details\n",
        );

        let blocks = parse_markdown(md);
        assert_eq!(
            blocks,
            vec![
                MdBlock::Heading {
                    level: 1,
                    text: "Heading One".to_string(),
                },
                MdBlock::Paragraph("A paragraph that spans two lines.".to_string()),
                MdBlock::BulletList(vec!["First item".to_string(), "Second item".to_string()]),
                MdBlock::Alert {
                    kind: AlertKind::Tip,
                    text: "Keep glyphs cached in the atlas.\nBaseline Y makes alignment exact."
                        .to_string(),
                },
                MdBlock::CodeBlock {
                    lang: Some("rust".to_string()),
                    code: "fn add(a: i32, b: i32) -> i32 {\n    a + b\n}".to_string(),
                },
                MdBlock::Divider,
                MdBlock::Heading {
                    level: 3,
                    text: "Details".to_string(),
                },
            ]
        );

        let all_alerts = concat!(
            "> [!NOTE]\n> n\n\n",
            "> [!IMPORTANT]\n> i\n\n",
            "> [!WARNING]\n> w\n\n",
            "> [!CAUTION]\n> c\n",
        );
        let alert_blocks = parse_markdown(all_alerts);
        assert_eq!(
            alert_blocks,
            vec![
                MdBlock::Alert {
                    kind: AlertKind::Note,
                    text: "n".to_string(),
                },
                MdBlock::Alert {
                    kind: AlertKind::Important,
                    text: "i".to_string(),
                },
                MdBlock::Alert {
                    kind: AlertKind::Warning,
                    text: "w".to_string(),
                },
                MdBlock::Alert {
                    kind: AlertKind::Caution,
                    text: "c".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parses_unified_diff_with_line_numbers() {
        let diff = "diff --git a/src/lib.rs b/src/lib.rs\n\
                    index 1111111..2222222 100644\n\
                    --- a/src/lib.rs\n\
                    +++ b/src/lib.rs\n\
                    @@ -10,4 +10,5 @@ pub fn demo() {\n\
                     let a = 1;\n\
                    -let b = 2;\n\
                    +let b = 3;\n\
                    +let c = 4;\n\
                     a + b\n";

        let lines = parse_unified_diff(diff);
        assert_eq!(lines.len(), 10);
        assert_eq!(lines[0].kind, DiffLineKind::FileHeader);
        assert_eq!(lines[2].kind, DiffLineKind::FileHeader);
        assert_eq!(lines[3].kind, DiffLineKind::FileHeader);
        assert_eq!(lines[4].kind, DiffLineKind::Hunk);
        assert_eq!(lines[4].old_line, None);
        assert_eq!(lines[4].new_line, None);

        assert_eq!(lines[5].kind, DiffLineKind::Context);
        assert_eq!(lines[5].old_line, Some(10));
        assert_eq!(lines[5].new_line, Some(10));

        assert_eq!(lines[6].kind, DiffLineKind::Removed);
        assert_eq!(lines[6].old_line, Some(11));
        assert_eq!(lines[6].new_line, None);

        assert_eq!(lines[7].kind, DiffLineKind::Added);
        assert_eq!(lines[7].old_line, None);
        assert_eq!(lines[7].new_line, Some(11));

        assert_eq!(lines[8].kind, DiffLineKind::Added);
        assert_eq!(lines[8].old_line, None);
        assert_eq!(lines[8].new_line, Some(12));

        assert_eq!(lines[9].kind, DiffLineKind::Context);
        assert_eq!(lines[9].old_line, Some(12));
        assert_eq!(lines[9].new_line, Some(13));
    }

    #[test]
    fn text_buffer_editing_and_token_detection() {
        let mut buf = TextBuffer::new();
        buf.insert_str("/plan fix @ROGER-123 now");
        assert_eq!(buf.text(), "/plan fix @ROGER-123 now");
        assert_eq!(buf.cursor(), buf.text().len());

        buf.move_left();
        buf.move_left();
        buf.move_left();
        buf.backspace();
        buf.insert_str(" \"glyph atlas\" ");
        assert_eq!(buf.text(), "/plan fix @ROGER-123 \"glyph atlas\" now");

        buf.move_home();
        assert_eq!(buf.cursor(), 0);
        buf.move_right();
        buf.delete();
        buf.insert_str("p");
        buf.move_end();
        assert_eq!(buf.cursor(), buf.text().len());

        let tokens = buf.tokens();
        assert_eq!(
            tokens,
            vec![
                ComposerToken {
                    kind: ComposerTokenKind::Skill,
                    raw: "/plan".to_string(),
                    start: 0,
                    end: 5,
                },
                ComposerToken {
                    kind: ComposerTokenKind::LinearIssue,
                    raw: "@ROGER-123".to_string(),
                    start: 10,
                    end: 20,
                },
                ComposerToken {
                    kind: ComposerTokenKind::Quote,
                    raw: "\"glyph atlas\"".to_string(),
                    start: 21,
                    end: 34,
                },
            ]
        );

        buf.clear();
        assert!(buf.text().is_empty());
        assert_eq!(buf.cursor(), 0);
        assert!(buf.tokens().is_empty());

        let quoted_buf = TextBuffer::from_text("> quoted context\n/verify @ENG-42");
        let qtokens = quoted_buf.tokens();
        assert_eq!(qtokens.len(), 3);
        assert_eq!(qtokens[0].kind, ComposerTokenKind::Quote);
        assert_eq!(qtokens[0].raw, "> quoted context");
        assert_eq!(qtokens[1].kind, ComposerTokenKind::Skill);
        assert_eq!(qtokens[1].raw, "/verify");
        assert_eq!(qtokens[2].kind, ComposerTokenKind::LinearIssue);
        assert_eq!(qtokens[2].raw, "@ENG-42");

        let mut utf8_buf = TextBuffer::from_text("café");
        utf8_buf.move_left();
        utf8_buf.insert_str("!");
        assert_eq!(utf8_buf.text(), "caf!é");
        utf8_buf.backspace();
        assert_eq!(utf8_buf.text(), "café");

        let non_skill = TextBuffer::from_text("check https://example.com/plan and src/lib.rs");
        assert!(non_skill.tokens().is_empty());
    }
}
