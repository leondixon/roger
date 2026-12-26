//! Renders every content-toolkit feature to PNGs: `cargo run -p roger-test --example content_gallery -- <out-dir>`.

use roger_core::*;
use roger_gpu::OffscreenRenderer;
use roger_layout::{compute_frame, Element, LayoutStyle};
use roger_text::FontEngine;
use roger_views::resolve_embedded_tokens;
use std::path::PathBuf;

const SCALE: f32 = 2.0;

struct Shot {
    out: PathBuf,
    engine: FontEngine,
    gpu: OffscreenRenderer,
}

impl Shot {
    fn save(&mut self, name: &str, size: Size, view: impl Fn(&ResolvedTokens) -> Element) {
        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            let tokens = resolve_embedded_tokens(theme, AccentName::Indigo);
            let root = Element::column(Role::Window)
                .with_style(
                    LayoutStyle::column()
                        .w(size.width)
                        .h(size.height)
                        .p(24.0)
                        .gap(16.0),
                )
                .child(view(&tokens));
            let frame = compute_frame(&root, size, &self.engine);
            let file = self.out.join(format!("{name}-{}.png", theme.label().to_lowercase()));
            self.gpu
                .render_png_file(
                    &frame.paint_list,
                    &self.engine,
                    size,
                    SCALE,
                    tokens.bg_chat,
                    &file,
                )
                .expect("offscreen render");
            println!("{}", file.display());
        }
    }
}

fn scripts(tokens: &ResolvedTokens) -> Element {
    let style = TextStyle {
        size: 15.0,
        color: tokens.text_primary,
        ..TextStyle::default()
    };
    let mut column = Element::column(Role::Region).with_style(LayoutStyle::column().gap(6.0));
    for line in [
        "Latin café, Ελληνικά, Русский — covered by the primary face",
        "日本語のテキスト、简体中文，繁體中文、한국어",
        "עברית: שלום עולם (123) and English",
        "العربية: مرحبا بالعالم 456",
        "हिन्दी देवनागरी · বাংলা · ไทย ภาษา",
        "Marks: e\u{301} a\u{308} n\u{303} o\u{302}\u{301} x\u{338}",
        "Emoji 🎉 👩‍👩‍👧‍👦 🇬🇧 👍🏽 1️⃣ ❤️ ✅ ⚠️ → ✓ ● ⌘",
    ] {
        column = column.child(Element::text(line, style.clone()));
    }
    let chip = SpanChip {
        fill: tokens.bg_elevated,
        border: Some(Border::new(1.0, tokens.border_subtle)),
        radius: 5.0,
        pad_x: 5.0,
    };
    let base = |t: &str| TextSpan::new(t, &style);
    column.child(Element::rich_text(RichText::new(
        &style,
        vec![
            base("Mixed "),
            TextSpan { weight: FontWeight::Bold, ..base("bold") },
            base(", "),
            TextSpan { italic: true, ..base("italic text") },
            base(", "),
            TextSpan { strike: true, ..base("struck out") },
            base(", "),
            TextSpan {
                underline: true,
                color: tokens.accent_text,
                action: Some(UiAction::NoOp),
                ..base("a link that is long enough to wrap onto the next line")
            },
            base(", "),
            TextSpan {
                font: FontKind::Mono,
                size: 13.0,
                chip: Some(chip),
                ..base("inline_code()")
            },
            base(" and "),
            TextSpan { font: FontKind::Mono, italic: true, ..base("// mono italic") },
            base(" 日本 🎉."),
        ],
    )))
}

fn main() {
    let out = std::env::args().nth(1).expect("usage: content_gallery <out-dir>");
    let mut shot = Shot {
        out: PathBuf::from(out),
        engine: FontEngine::new(),
        gpu: OffscreenRenderer::new().expect("offscreen renderer"),
    };
    shot.save("text", Size::new(620.0, 330.0), scripts);
}
