use roger_core::{
    Border, Color, CornerRadii, FontKind, FontWeight, InputEvent, PaintCommand, PaintList, Point,
    PointerButton, Rect, Size, TextAlign, TextStyle,
};

pub trait FrameSource {
    fn paint(&mut self, viewport: Size, time_sec: f64, draw: &mut dyn FnMut(&PaintList));
    fn input(&mut self, events: Vec<InputEvent>) -> Redraw;
    fn resize(&mut self, _viewport: Size) {}
    fn flush(&mut self) {}
    fn drawn(&mut self) {}
    fn tap_field(&mut self, _point: Point) -> Option<Rect> {
        None
    }
    fn background(&self) -> Color {
        Color::rgb(0.07, 0.07, 0.09)
    }
    fn status(&self) -> String {
        String::new()
    }
    fn attributes(&self) -> Vec<(&'static str, String)> {
        Vec::new()
    }
    fn seq(&self) -> Option<u64> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Redraw {
    Needed,
    NotNeeded,
}

const ROW_HEIGHT: f32 = 56.0;
const ROWS: usize = 80;
const HEADER_HEIGHT: f32 = 168.0;

#[derive(Default)]
pub struct TestFrame {
    scroll: f32,
    pointer: Point,
    taps: u32,
    context_taps: u32,
    last_viewport: Size,
}

fn text(bounds: Rect, text: &str, font: FontKind, weight: FontWeight, size: f32, color: Color) -> PaintCommand {
    PaintCommand::Text {
        bounds,
        text: text.to_owned(),
        style: TextStyle {
            font,
            size,
            weight,
            line_height: 1.3,
            color,
            align: TextAlign::Left,
            wrap: false,
        },
    }
}

fn panel(bounds: Rect, radius: f32, fill: Color) -> PaintCommand {
    PaintCommand::Rect {
        bounds,
        radii: CornerRadii::all(radius),
        fill,
        border: None,
        shadow: None,
    }
}

impl TestFrame {
    fn max_scroll(&self) -> f32 {
        let list_height = (self.last_viewport.height - HEADER_HEIGHT).max(0.0);
        (ROWS as f32 * ROW_HEIGHT - list_height).max(0.0)
    }
}

impl FrameSource for TestFrame {
    fn paint(&mut self, viewport: Size, time_sec: f64, draw: &mut dyn FnMut(&PaintList)) {
        self.last_viewport = viewport;
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
        let ink = Color::rgb(0.93, 0.93, 0.95);
        let muted = Color::rgb(0.6, 0.62, 0.68);
        let accent = Color::rgb(0.36, 0.52, 1.0);
        let mut list = PaintList::default();

        list.push(panel(Rect::new(0.0, 0.0, viewport.width, viewport.height), 0.0, self.background()));
        list.push(text(Rect::new(16.0, 14.0, viewport.width - 32.0, 32.0), "Roger", FontKind::Sans, FontWeight::Bold, 26.0, ink));
        list.push(text(
            Rect::new(16.0, 50.0, viewport.width - 32.0, 20.0),
            "Inter sans, JetBrains Mono below",
            FontKind::Sans,
            FontWeight::Regular,
            14.0,
            muted,
        ));
        list.push(text(
            Rect::new(16.0, 72.0, viewport.width - 32.0, 20.0),
            &format!("taps={} context={} scroll={:.0}", self.taps, self.context_taps, self.scroll),
            FontKind::Mono,
            FontWeight::Regular,
            13.0,
            accent,
        ));
        let pulse = (0.5 + 0.5 * (time_sec * 2.0).sin()) as f32;
        let tap_fill = if self.taps.is_multiple_of(2) { accent } else { Color::rgb(0.2, 0.8, 0.5) };
        list.push(panel(Rect::new(16.0, 104.0, 96.0, 48.0), 0.0, tap_fill));
        list.push(panel(Rect::new(124.0, 104.0, 96.0, 48.0), 14.0, Color::rgb(0.9, 0.4 + 0.2 * pulse, 0.35)));
        list.push(PaintCommand::Rect {
            bounds: Rect::new(232.0, 104.0, 96.0, 48.0),
            radii: CornerRadii::all(24.0),
            fill: Color::rgba(0.0, 0.0, 0.0, 0.0),
            border: Some(Border::new(2.0, ink)),
            shadow: None,
        });

        let list_top = HEADER_HEIGHT;
        list.push(PaintCommand::PushClip {
            bounds: Rect::new(0.0, list_top, viewport.width, (viewport.height - list_top).max(0.0)),
        });
        let first = (self.scroll / ROW_HEIGHT).floor().max(0.0) as usize;
        for index in first..ROWS {
            let y = list_top + index as f32 * ROW_HEIGHT - self.scroll;
            if y > viewport.height {
                break;
            }
            let shade = if index.is_multiple_of(2) { 0.13 } else { 0.16 };
            list.push(panel(Rect::new(12.0, y + 4.0, viewport.width - 24.0, ROW_HEIGHT - 8.0), 12.0, Color::rgb(shade, shade, shade + 0.03)));
            let (font, label) = if index.is_multiple_of(2) {
                (FontKind::Sans, format!("Row {index} — agent session"))
            } else {
                (FontKind::Mono, format!("row_{index:02}: cargo test"))
            };
            list.push(text(Rect::new(28.0, y + 16.0, viewport.width - 56.0, 24.0), &label, font, FontWeight::Medium, 16.0, ink));
        }
        list.push(PaintCommand::PopClip);

        draw(&list);
    }

    fn input(&mut self, events: Vec<InputEvent>) -> Redraw {
        for event in events {
            match event {
                InputEvent::PointerMove(point) => self.pointer = point,
                InputEvent::PointerDown { button: PointerButton::Primary, .. } => self.taps += 1,
                InputEvent::PointerDown { button: PointerButton::Secondary, .. } => self.context_taps += 1,
                InputEvent::Scroll { delta_y, .. } => {
                    self.scroll = (self.scroll + delta_y).clamp(0.0, self.max_scroll());
                }
                _ => {}
            }
        }
        Redraw::Needed
    }

    fn status(&self) -> String {
        format!("taps={} context={} scroll={:.0}", self.taps, self.context_taps, self.scroll)
    }
}
