//! why: a key missing from a frame is forgotten, so its next appearance animates again.

use roger_core::{Ease, MotionTarget};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

fn cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let sample = |a1: f32, a2: f32, u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * a1 + 3.0 * inv * u * u * a2 + u * u * u
    };
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    let mut u = x;
    for _ in 0..12 {
        let sx = sample(x1, x2, u);
        if (sx - x).abs() < 1e-5 {
            break;
        }
        if sx < x {
            lo = u;
        } else {
            hi = u;
        }
        u = 0.5 * (lo + hi);
    }
    sample(y1, y2, u)
}

pub fn ease(kind: Ease, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match kind {
        Ease::Linear => t,
        Ease::Out => cubic_bezier(0.2, 0.8, 0.2, 1.0, t),
        Ease::InOut => cubic_bezier(0.4, 0.0, 0.2, 1.0, t),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Tween {
    from: f32,
    to: f32,
    start: f64,
    secs: f64,
    ease: Ease,
}

impl Tween {
    fn at(&self, now: f64) -> f32 {
        if self.done(now) {
            return self.to;
        }
        let t = ((now - self.start) / self.secs) as f32;
        self.from + (self.to - self.from) * ease(self.ease, t)
    }

    fn done(&self, now: f64) -> bool {
        now >= self.start + self.secs
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Motions {
    tweens: HashMap<String, Tween>,
    now: f64,
    pub reduced: bool,
}

impl Motions {
    pub(crate) fn still() -> Self {
        Self {
            reduced: true,
            ..Self::default()
        }
    }

    pub fn value(&self, key: &str, initial: f32) -> f32 {
        self.tweens.get(key).map_or(initial, |t| t.at(self.now))
    }

    pub fn now(&self) -> f64 {
        self.now
    }

    pub fn is_animating(&self) -> bool {
        self.tweens.values().any(|t| !t.done(self.now))
    }

    pub(crate) fn tick(&mut self, now: f64) {
        self.now = now;
    }

    pub(crate) fn sync(&mut self, targets: &[MotionTarget]) -> bool {
        self.tweens
            .retain(|key, _| targets.iter().any(|t| t.key == *key));
        let mut stale = false;
        for t in targets {
            let current = self.value(&t.key, t.from);
            if self.tweens.get(&t.key).is_some_and(|w| w.to == t.target) {
                continue;
            }
            let secs = if self.reduced {
                0.0
            } else {
                f64::from(t.ms) / 1000.0
            };
            stale |= secs == 0.0 && current != t.target;
            self.tweens.insert(
                t.key.clone(),
                Tween {
                    from: current,
                    to: t.target,
                    start: self.now,
                    secs,
                    ease: t.ease,
                },
            );
        }
        stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(to: f32) -> Vec<MotionTarget> {
        vec![MotionTarget {
            key: "k".into(),
            from: 0.0,
            target: to,
            ms: 100,
            ease: Ease::Linear,
        }]
    }

    #[test]
    fn moves_to_the_target_and_reverses_from_where_it_is() {
        let mut m = Motions::default();
        m.sync(&target(1.0));
        m.tick(0.05);
        assert!((m.value("k", 0.0) - 0.5).abs() < 1e-3);
        m.sync(&target(0.0));
        m.tick(0.1);
        assert!((m.value("k", 0.0) - 0.25).abs() < 1e-3);
        m.tick(0.2);
        assert_eq!(m.value("k", 9.0), 0.0);
        assert!(!m.is_animating());
    }

    #[test]
    fn reduced_motion_arrives_at_once_and_missing_keys_are_forgotten() {
        let mut m = Motions {
            reduced: true,
            ..Motions::default()
        };
        assert!(m.sync(&target(1.0)));
        assert_eq!(m.value("k", 0.0), 1.0);
        assert!(!m.is_animating());
        m.sync(&[]);
        assert_eq!(m.value("k", 0.0), 0.0);
    }

    #[test]
    fn curves_start_at_zero_and_end_at_one() {
        for kind in [Ease::Linear, Ease::Out, Ease::InOut] {
            assert!(ease(kind, 0.0).abs() < 1e-6);
            assert!((ease(kind, 1.0) - 1.0).abs() < 1e-6);
        }
    }
}
