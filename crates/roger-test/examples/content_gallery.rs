//! Renders every content-toolkit feature to PNGs: `cargo run -p roger-test --example content_gallery -- <out-dir>`.

use roger_core::*;
use roger_gpu::OffscreenRenderer;
use roger_kit::rich::{MarkdownView, MdEvent, MdViewState};
use roger_layout::{compute_frame, Element, LayoutStyle};
use roger_text::md::{IssueLinks, MdOptions};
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
                .load_images(&frame.paint_list, &self.engine, size)
                .expect("image load");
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

const SAMPLE_SVG: &str = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='320' height='180'>\
<defs><linearGradient id='g' x2='1' y2='1'><stop stop-color='%235e6ad2'/><stop offset='1' stop-color='%2330a46c'/></linearGradient></defs>\
<rect width='320' height='180' fill='url(%23g)'/><circle cx='90' cy='90' r='50' fill='white' opacity='.35'/>\
<text x='150' y='98' font-size='26' font-family='sans-serif' fill='white'>SVG text</text></svg>";

fn images(tokens: &ResolvedTokens) -> Element {
    let boxed = |fit, w: f32, h: f32, r: f32| {
        Element::image(SAMPLE_SVG, Size::new(320.0, 180.0), fit)
            .with_style(LayoutStyle::default().w(w).h(h).shrink(0.0))
            .with_background(tokens.bg_elevated)
            .with_radius(r)
    };
    Element::row(Role::Region)
        .with_style(LayoutStyle::row().gap(16.0))
        .child(boxed(ObjectFit::Contain, 160.0, 160.0, 12.0))
        .child(boxed(ObjectFit::Cover, 160.0, 160.0, 24.0))
        .child(boxed(ObjectFit::Fill, 90.0, 160.0, 0.0))
        .child(boxed(ObjectFit::Cover, 48.0, 48.0, 24.0))
}

fn chart(tokens: &ResolvedTokens) -> Element {
    let p = Point::new;
    let values = [30.0, 52.0, 41.0, 78.0, 64.0, 96.0, 88.0, 120.0];
    let at = |i: usize| p(20.0 + i as f32 * 34.0, 150.0 - values[i]);
    let mut line = VectorPath::default().move_to(at(0));
    for i in 1..values.len() {
        let (a, b) = (at(i - 1), at(i));
        let mid = (a.x + b.x) * 0.5;
        line = line.cubic_to(p(mid, a.y), p(mid, b.y), b);
    }
    let area = line.clone().line_to(p(258.0, 150.0)).line_to(p(20.0, 150.0)).close();
    let mut commands = Vec::new();
    for y in [30.0, 70.0, 110.0, 150.0] {
        commands.push(PaintCommand::Path {
            path: VectorPath::polyline([p(20.0, y), p(258.0, y)]).into(),
            fill: None,
            stroke: Some(Stroke {
                dash: Some((3.0, 3.0)),
                ..Stroke::new(1.0, tokens.border_subtle)
            }),
        });
    }
    commands.push(PaintCommand::Path {
        path: area.into(),
        fill: Some(tokens.accent_color.with_alpha(0.18)),
        stroke: None,
    });
    commands.push(PaintCommand::Path {
        path: line.into(),
        fill: None,
        stroke: Some(Stroke::new(2.0, tokens.accent_color)),
    });
    let star = (0..10).map(|i| {
        let r = if i % 2 == 0 { 34.0 } else { 15.0 };
        let a = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
        p(330.0 + r * a.cos(), 80.0 + r * a.sin())
    });
    commands.push(PaintCommand::Path {
        path: VectorPath::polyline(star).close().into(),
        fill: Some(tokens.warning),
        stroke: Some(Stroke::new(3.0, tokens.text_primary.with_alpha(0.5))),
    });
    Element::drawing(commands).with_style(LayoutStyle::default().w(400.0).h(170.0))
}

fn graph(tokens: &ResolvedTokens) -> Element {
    let node = |id: &str, x: f32, y: f32| {
        Element::row(Role::Button)
            .with_test_id(id)
            .with_style(
                LayoutStyle::row()
                    .absolute(Rect::new(x, y, 110.0, 34.0))
                    .px(10.0)
                    .align(roger_layout::Align::Center),
            )
            .with_background(tokens.bg_elevated)
            .with_border(Border::new(1.0, tokens.border_subtle))
            .with_radius(8.0)
            .child(Element::text(
                id,
                TextStyle { color: tokens.text_primary, wrap: false, ..TextStyle::default() },
            ))
    };
    let edge = |a: Point, b: Point| PaintCommand::Path {
        path: VectorPath::default()
            .move_to(a)
            .cubic_to(Point::new(a.x + 40.0, a.y), Point::new(b.x - 40.0, b.y), b)
            .into(),
        fill: None,
        stroke: Some(Stroke::new(1.5, tokens.text_muted)),
    };
    let edges = Element::drawing(vec![
        edge(Point::new(130.0, 47.0), Point::new(210.0, 27.0)),
        edge(Point::new(130.0, 47.0), Point::new(210.0, 97.0)),
    ])
    .with_style(LayoutStyle::default().absolute(Rect::new(0.0, 0.0, 400.0, 200.0)));
    Element::container(Role::Canvas)
        .with_style(LayoutStyle::default().w(520.0).h(150.0).clip())
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_transform(Transform::new(20.0, -10.0, 1.5))
        .child(edges)
        .child(node("plan", 20.0, 30.0))
        .child(node("build", 210.0, 10.0))
        .child(node("review 日本", 210.0, 80.0))
}

const DOCUMENT: &str = r#"# Release plan for **v0.12**

Intro with **bold**, *italic*, ~~struck~~, `inline_code()`, a [described link](https://example.com) and [routes.rs](backend/src/routes.rs#L10-L24). ROG-42 is ready, ask @Release Bot or @all. Source [1](https://www.rust-lang.org/x). 日本語 🎉

## Steps

1. First step with a long line that needs to wrap onto a second line so that the hanging indent is visible here
   - nested **bullet**
     - deeper level
   - another
2. Second step

   A loose paragraph in the item.
3. Third

- [x] Ported tests
- [ ] Remaining work with `code`

> A quote with *emphasis*
> on two lines
> > and a nested one

> [!WARNING]
> Breaking change: run `roger migrate` first.

| Feature | Status | Time |
| :-- | :-: | --: |
| Tables with **bold** cells that wrap when they are long enough to need it | done | 1.5 ms |
| `code` | open | 12 ms |

[Reconnect](<roger-action:mcp-reconnect:linear>)

---

Last paragraph.
"#;

const BLOCKS: &str = r#"### Code

```rust
/// Doc comment
#[derive(Debug)]
pub fn layout<'a>(text: &'a str, width: f32) -> Option<Vec<Line>> {
    let lines = text.split('\n').map(|l| l.trim_end()); // tidy
	println!("{} wide", width * 2.0);
    None
}
```

```svelte
{#if count > 0}<p class="a" onclick={() => go(count)}>{count}</p>{/if}
```

```mermaid
flowchart LR
  A --> B
```

````carousel
```ts
const first = `slide ${1}`;
```
<!-- slide -->
Second
````

![Chart](IMAGE)
"#;

fn markdown(tokens: &ResolvedTokens, text: &str) -> Element {
    let bots = ["Release Bot".to_string()];
    let teams = ["ROG".to_string()];
    let events = |_: MdEvent| Some(UiAction::NoOp);
    let state = MdViewState::default();
    let size = |_: &str| Some(Size::new(320.0, 180.0));
    let resolve = |_: &str| Some(SAMPLE_SVG.replace('\'', "%27").replace('<', "%3C").replace('>', "%3E"));
    MarkdownView {
        options: MdOptions {
            mentions: true,
            bot_names: &bots,
            domain_chips: true,
            resolve_image: Some(&resolve),
            issues: Some(IssueLinks { url_key: "acme", team_keys: &teams }),
            ..MdOptions::default()
        },
        events: Some(&events),
        state: Some(&state),
        image_size: Some(&size),
        ..MarkdownView::new("doc")
    }
    .view(text, tokens)
}

const DIFF: &str = "diff --git a/src/ui.rs b/src/ui.rs
--- a/src/ui.rs
+++ b/src/ui.rs
@@ -10,5 +10,6 @@ fn render() {
     let mode = ThemeMode::Dark;
-    let border = Border::new(2.0, tokens.border_medium);
-    draw(\"old\", border);
+    let border = Border::new(1.0, tokens.border_subtle);
+    draw(\"new label\", border, true);
+    // extra line
     finish(mode)
\\ No newline at end of file
";

fn main() {
    let out = std::env::args().nth(1).expect("usage: content_gallery <out-dir>");
    let mut shot = Shot {
        out: PathBuf::from(out),
        engine: FontEngine::new(),
        gpu: OffscreenRenderer::new().expect("offscreen renderer"),
    };
    shot.save("text", Size::new(620.0, 330.0), scripts);
    shot.save("images", Size::new(560.0, 210.0), images);
    shot.save("paths", Size::new(570.0, 390.0), |t| {
        Element::column(Role::Region)
            .with_style(LayoutStyle::column().gap(16.0))
            .child(chart(t))
            .child(graph(t))
    });
    shot.save("markdown", Size::new(720.0, 800.0), |t| markdown(t, DOCUMENT));
    shot.save("blocks", Size::new(720.0, 850.0), |t| markdown(t, BLOCKS));
    shot.save("diff", Size::new(620.0, 280.0), |t| roger_kit::diff_view(DIFF, t));
}
