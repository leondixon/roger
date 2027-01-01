use roger_core::{InputEvent, Point, PointerButton, Rect};

pub const FOCUS_GRACE_MS: u32 = 1500;
const FIRST_RETRY_MS: u32 = 500;
const LAST_RETRY_MS: u32 = 10_000;

#[derive(Debug, Default)]
pub struct InputBatch {
    events: Vec<InputEvent>,
}

impl InputBatch {
    pub fn push(&mut self, event: InputEvent) {
        match (self.events.last_mut(), &event) {
            (Some(InputEvent::PointerMove(last)), InputEvent::PointerMove(next)) => *last = *next,
            (
                Some(InputEvent::Scroll {
                    delta_x,
                    delta_y,
                    precise,
                    modifiers,
                }),
                InputEvent::Scroll {
                    delta_x: more_x,
                    delta_y: more_y,
                    precise: next_precise,
                    modifiers: next_modifiers,
                },
            ) if precise == next_precise && modifiers == next_modifiers => {
                *delta_x += more_x;
                *delta_y += more_y;
            }
            _ => self.events.push(event),
        }
    }

    pub fn take(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}

pub fn is_urgent(event: &InputEvent) -> bool {
    !matches!(
        event,
        InputEvent::PointerMove(_)
            | InputEvent::PointerLeave
            | InputEvent::Scroll { .. }
            | InputEvent::PanStart(_)
    )
}

pub fn tapped_point(events: &[InputEvent]) -> Option<Point> {
    events.iter().find_map(|event| match event {
        InputEvent::PointerDown {
            point,
            button: PointerButton::Primary,
            ..
        } => Some(*point),
        _ => None,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FocusChange {
    Keep,
    Focus(Rect),
    Place(Rect),
    Blur,
}

#[derive(Debug, Default)]
pub struct FieldFocus {
    held: bool,
    focused: bool,
}

impl FieldFocus {
    pub fn tapped(&mut self) {
        self.held = true;
        self.focused = true;
    }

    pub fn frame(&mut self, caret: Option<Rect>) -> FocusChange {
        match caret {
            Some(area) => {
                self.held = false;
                // why: a user who closed the keyboard should not see it return with the next frame.
                if std::mem::replace(&mut self.focused, true) {
                    FocusChange::Place(area)
                } else {
                    FocusChange::Focus(area)
                }
            }
            None if self.held => FocusChange::Keep,
            None => self.blur(),
        }
    }

    // why: a frame without a caret may have left before the tap reached the server, so only time settles it.
    pub fn grace_over(&mut self) -> FocusChange {
        if std::mem::take(&mut self.held) {
            self.blur()
        } else {
            FocusChange::Keep
        }
    }

    fn blur(&mut self) -> FocusChange {
        if std::mem::take(&mut self.focused) {
            FocusChange::Blur
        } else {
            FocusChange::Keep
        }
    }
}

pub fn retry_delay_ms(failures: u32) -> u32 {
    FIRST_RETRY_MS
        .saturating_mul(1 << failures.min(16))
        .min(LAST_RETRY_MS)
}

pub fn is_openable(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    ["http://", "https://", "mailto:"]
        .iter()
        .any(|scheme| url.starts_with(scheme))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{KeyCode, Modifiers};

    fn scroll(delta_y: f32, precise: bool) -> InputEvent {
        InputEvent::Scroll {
            delta_x: 1.0,
            delta_y,
            precise,
            modifiers: Modifiers::default(),
        }
    }

    #[test]
    fn a_batch_merges_only_neighbouring_moves_and_equal_scrolls() {
        let (a, b) = (Point::new(1.0, 1.0), Point::new(2.0, 2.0));
        let mut batch = InputBatch::default();
        for event in [
            InputEvent::PointerMove(a),
            InputEvent::PointerMove(b),
            scroll(3.0, true),
            scroll(4.0, true),
            scroll(5.0, false),
            InputEvent::PointerMove(a),
        ] {
            batch.push(event);
        }
        assert_eq!(
            batch.take(),
            [
                InputEvent::PointerMove(b),
                InputEvent::Scroll {
                    delta_x: 2.0,
                    delta_y: 7.0,
                    precise: true,
                    modifiers: Modifiers::default(),
                },
                scroll(5.0, false),
                InputEvent::PointerMove(a),
            ]
        );
        assert!(batch.take().is_empty());
    }

    #[test]
    fn taps_and_typing_do_not_wait_for_a_frame() {
        assert!(is_urgent(&InputEvent::TextInput("a".into())));
        assert!(is_urgent(&InputEvent::KeyDown {
            key: KeyCode::Enter,
            modifiers: Modifiers::default(),
        }));
        assert!(!is_urgent(&scroll(1.0, true)));
        assert!(!is_urgent(&InputEvent::PointerMove(Point::default())));
    }

    #[test]
    fn a_frame_already_on_its_way_does_not_close_the_keyboard() {
        let caret = Rect::new(1.0, 2.0, 3.0, 4.0);
        let mut focus = FieldFocus::default();
        assert_eq!(focus.frame(None), FocusChange::Keep);
        focus.tapped();
        assert_eq!(focus.frame(None), FocusChange::Keep);
        assert_eq!(focus.frame(Some(caret)), FocusChange::Place(caret));
        assert_eq!(focus.grace_over(), FocusChange::Keep);
        assert_eq!(focus.frame(None), FocusChange::Blur);
        assert_eq!(focus.frame(None), FocusChange::Keep);
        assert_eq!(focus.frame(Some(caret)), FocusChange::Focus(caret));
    }

    #[test]
    fn the_keyboard_closes_when_the_server_never_shows_a_caret() {
        let mut focus = FieldFocus::default();
        focus.tapped();
        assert_eq!(focus.frame(None), FocusChange::Keep);
        assert_eq!(focus.grace_over(), FocusChange::Blur);
    }

    #[test]
    fn retries_back_off_to_ten_seconds() {
        let delays: Vec<u32> = (0..7).map(retry_delay_ms).collect();
        assert_eq!(delays, [500, 1000, 2000, 4000, 8000, 10_000, 10_000]);
        assert_eq!(retry_delay_ms(u32::MAX), 10_000);
    }

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(is_openable("https://example.com"));
        assert!(is_openable("HTTP://example.com"));
        assert!(is_openable("mailto:a@example.com"));
        for url in [
            "javascript:alert(1)",
            "data:text/html,x",
            "/api/agents",
            " https://x",
        ] {
            assert!(!is_openable(url), "{url}");
        }
    }
}
