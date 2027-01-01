use roger_core::{InputEvent, Modifiers, Point, PointerButton};

pub const PAN_THRESHOLD_PX: f32 = 8.0;
pub const LONG_PRESS_MS: f64 = 500.0;
const MOMENTUM_TAU_MS: f32 = 325.0;
const MOMENTUM_START_SPEED: f32 = 0.05;
const MOMENTUM_STOP_SPEED: f32 = 0.01;
const VELOCITY_BLEND: f32 = 0.8;

#[derive(Debug, Clone, Copy)]
struct Touch {
    id: i32,
    start: Point,
    last: Point,
    last_ms: f64,
    down_ms: f64,
    panning: bool,
    long_pressed: bool,
    vx: f32,
    vy: f32,
}

#[derive(Debug, Default)]
pub struct TouchGestures {
    touch: Option<Touch>,
    momentum: Option<(Point, f32, f32, f64)>,
}

fn click(point: Point, button: PointerButton) -> Vec<InputEvent> {
    vec![
        InputEvent::PointerMove(point),
        InputEvent::PointerDown {
            point,
            button,
            modifiers: Modifiers::default(),
        },
        InputEvent::PointerUp { point, button },
    ]
}

fn scroll(dx: f32, dy: f32) -> InputEvent {
    InputEvent::Scroll {
        delta_x: dx,
        delta_y: dy,
        precise: true,
        modifiers: Modifiers::default(),
    }
}

impl TouchGestures {
    pub fn is_animating(&self) -> bool {
        self.momentum.is_some() || self.touch.is_some_and(|t| !t.panning && !t.long_pressed)
    }

    pub fn down(&mut self, id: i32, point: Point, now_ms: f64) {
        self.momentum = None;
        if self.touch.is_some() {
            return;
        }
        self.touch = Some(Touch {
            id,
            start: point,
            last: point,
            last_ms: now_ms,
            down_ms: now_ms,
            panning: false,
            long_pressed: false,
            vx: 0.0,
            vy: 0.0,
        });
    }

    pub fn moved(&mut self, id: i32, point: Point, now_ms: f64) -> Vec<InputEvent> {
        let Some(t) = self.touch.as_mut().filter(|t| t.id == id) else {
            return Vec::new();
        };
        if t.long_pressed {
            return Vec::new();
        }
        let mut events = Vec::new();
        if !t.panning {
            let dist = (point.x - t.start.x).hypot(point.y - t.start.y);
            if dist < PAN_THRESHOLD_PX {
                return Vec::new();
            }
            t.panning = true;
            t.last = t.start;
            events.push(InputEvent::PanStart(t.start));
        }
        let dx = t.last.x - point.x;
        let dy = t.last.y - point.y;
        let dt = ((now_ms - t.last_ms) as f32).max(1.0);
        t.vx = VELOCITY_BLEND * (dx / dt) + (1.0 - VELOCITY_BLEND) * t.vx;
        t.vy = VELOCITY_BLEND * (dy / dt) + (1.0 - VELOCITY_BLEND) * t.vy;
        t.last = point;
        t.last_ms = now_ms;
        events.extend([InputEvent::PointerMove(point), scroll(dx, dy)]);
        events
    }

    pub fn up(&mut self, id: i32, now_ms: f64) -> Vec<InputEvent> {
        let Some(t) = self.touch.filter(|t| t.id == id) else {
            return Vec::new();
        };
        self.touch = None;
        if t.long_pressed {
            return Vec::new();
        }
        if !t.panning {
            return click(t.start, PointerButton::Primary);
        }
        let idle_ms = (now_ms - t.last_ms) as f32;
        let decay = (-idle_ms / MOMENTUM_TAU_MS).exp();
        let (vx, vy) = (t.vx * decay, t.vy * decay);
        if vx.hypot(vy) >= MOMENTUM_START_SPEED {
            self.momentum = Some((t.last, vx, vy, now_ms));
        }
        vec![InputEvent::PanEnd { cancelled: false }]
    }

    pub fn cancel(&mut self) -> Vec<InputEvent> {
        let panning = self.touch.take().is_some_and(|t| t.panning);
        panning
            .then_some(InputEvent::PanEnd { cancelled: true })
            .into_iter()
            .collect()
    }

    pub fn tick(&mut self, now_ms: f64) -> Vec<InputEvent> {
        if let Some(t) = self.touch.as_mut() {
            if !t.panning && !t.long_pressed && now_ms - t.down_ms >= LONG_PRESS_MS {
                t.long_pressed = true;
                return click(t.start, PointerButton::Secondary);
            }
        }
        let Some((point, vx, vy, last_ms)) = self.momentum else {
            return Vec::new();
        };
        let dt = ((now_ms - last_ms) as f32).max(0.0);
        let decay = (-dt / MOMENTUM_TAU_MS).exp();
        let next = (vx * decay, vy * decay);
        self.momentum = (next.0.hypot(next.1) >= MOMENTUM_STOP_SPEED)
            .then_some((point, next.0, next.1, now_ms));
        if dt <= 0.0 {
            return Vec::new();
        }
        vec![scroll(vx * dt, vy * dt)]
    }
}
