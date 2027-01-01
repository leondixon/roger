use crate::{FrameOutput, PaintCommand, PixelSpriteKind, Point, VectorPath, ROBOT_TICK_MS};
use serde::{Deserialize, Serialize};
use std::f32::consts::{FRAC_PI_2, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Wave {
    pub mid: f32,
    pub swing: f32,
    pub radians_per_sec: f32,
    pub phase: f32,
}

impl Wave {
    pub const fn breathing(period_sec: f32) -> Self {
        Self {
            mid: 0.675,
            swing: 0.325,
            radians_per_sec: TAU / period_sec,
            phase: 0.0,
        }
    }

    pub const fn skeleton() -> Self {
        Self {
            mid: 0.775,
            swing: 0.125,
            radians_per_sec: 2.4,
            phase: -FRAC_PI_2,
        }
    }

    pub fn at(self, now: f32) -> f32 {
        self.mid + self.swing * (now * self.radians_per_sec + self.phase).cos()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Bounce {
    pub lift: f32,
    pub min_opacity: f32,
    pub max_opacity: f32,
    pub period_sec: f32,
    pub phase: f32,
    pub duty: f32,
}

impl Bounce {
    pub fn factor(self, now: f32) -> f32 {
        if self.period_sec <= 0.0 || self.duty <= 0.0 {
            return 0.0;
        }
        let cycle = (now / self.period_sec - self.phase).rem_euclid(1.0);
        if cycle >= self.duty {
            return 0.0;
        }
        let t = cycle / self.duty;
        0.5 - 0.5 * (t * TAU).cos()
    }

    pub fn offset_y(self, now: f32) -> f32 {
        -self.lift * self.factor(now)
    }

    pub fn opacity(self, now: f32) -> f32 {
        self.min_opacity + (self.max_opacity - self.min_opacity) * self.factor(now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum LiveMotion {
    Pulse(Wave),
    Bounce(Bounce),
    Arc {
        center: Point,
        radius: f32,
        sweep: f32,
        radians_per_sec: f32,
    },
}

impl LiveMotion {
    pub fn drives(&self, command: &PaintCommand) -> bool {
        match self {
            Self::Pulse(_) | Self::Bounce(_) => matches!(command, PaintCommand::Rect { .. }),
            Self::Arc { .. } => matches!(command, PaintCommand::Path { .. }),
        }
    }

    fn apply(&self, command: &mut PaintCommand, now: f32) {
        match (self, command) {
            (Self::Pulse(wave), command) => command.fade(wave.at(now)),
            (Self::Bounce(bounce), command) => {
                command.translate(0.0, bounce.offset_y(now));
                command.fade(bounce.opacity(now));
            }
            (
                Self::Arc {
                    center,
                    radius,
                    sweep,
                    radians_per_sec,
                },
                PaintCommand::Path { path, .. },
            ) => {
                let start = (now * radians_per_sec) % TAU;
                *path = arc_path(*center, *radius, start, *sweep).into();
            }
            _ => {}
        }
    }
}

pub fn arc_path(center: Point, radius: f32, start: f32, sweep: f32) -> VectorPath {
    const STEPS: u8 = 18;
    VectorPath::polyline((0..=STEPS).map(|i| {
        let angle = start + sweep * f32::from(i) / f32::from(STEPS);
        Point::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        )
    }))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveCommand {
    pub command: usize,
    pub motion: LiveMotion,
    /// why: each repaint starts from the resting look, so rounding never adds up.
    pub resting: PaintCommand,
}

pub fn robot_tick(now: f32) -> u32 {
    (now * 1000.0 / ROBOT_TICK_MS as f32) as u32
}

impl FrameOutput {
    pub fn repaint_live(&mut self, now: f32) {
        for live in &self.interaction.live {
            if let Some(command) = self.paint_list.commands.get_mut(live.command) {
                *command = live.resting.clone();
                live.motion.apply(command, now);
            }
        }
    }

    pub fn repaint_robots(&mut self, now: f32) {
        for command in &mut self.paint_list.commands {
            if let PaintCommand::PixelArt {
                sprite:
                    PixelSpriteKind::OrbitRoger { tick, reduced, .. }
                    | PixelSpriteKind::CrewSprite { tick, reduced, .. },
                ..
            } = command
            {
                if !*reduced {
                    *tick = robot_tick(now);
                }
            }
        }
    }
}
