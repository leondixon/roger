use super::*;
use roger_core::CaptureState;

pub(super) const TYPING_QUIET_MS: u64 = 1200;
pub(super) const BLOCKER_POLL_MS: u64 = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SafePointBlocker {
    ImeComposing,
    PointerOrDragActive,
    NativeMenuOrPickerOpen,
    RecordingOrEncoding,
    InFlightMutation,
    RecentTyping { remaining_ms: u64 },
}

impl SafePointBlocker {
    pub(super) fn reason(&self) -> String {
        match self {
            Self::ImeComposing => "Waiting for text composition…".to_string(),
            Self::PointerOrDragActive => "Waiting for drag or click…".to_string(),
            Self::NativeMenuOrPickerOpen => "Waiting for menu or file picker…".to_string(),
            Self::RecordingOrEncoding => "Waiting for recording…".to_string(),
            Self::InFlightMutation => "Waiting for upload or save…".to_string(),
            Self::RecentTyping { .. } => "Waiting to finish typing…".to_string(),
        }
    }

    pub(super) fn next_check_delay(&self) -> Duration {
        match self {
            Self::RecentTyping { remaining_ms } => Duration::from_millis((*remaining_ms).max(50)),
            _ => Duration::from_millis(BLOCKER_POLL_MS),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct SessionActivity {
    pub focused: bool,
    pub ime_composing: bool,
    pub pointer_or_drag: bool,
    pub picker_open: bool,
    pub recording_or_shortcut: bool,
    pub in_flight_mutation: bool,
    pub last_activity_ms: i64,
}

pub(super) fn check_signals(
    sessions: &[SessionActivity],
    is_recording: bool,
    is_encoding: bool,
    context_menu_open: bool,
    now_ms: i64,
) -> Option<SafePointBlocker> {
    if is_recording || is_encoding || sessions.iter().any(|s| s.recording_or_shortcut) {
        return Some(SafePointBlocker::RecordingOrEncoding);
    }
    if context_menu_open || sessions.iter().any(|s| s.picker_open) {
        return Some(SafePointBlocker::NativeMenuOrPickerOpen);
    }
    if sessions.iter().any(|s| s.ime_composing) {
        return Some(SafePointBlocker::ImeComposing);
    }
    if sessions.iter().any(|s| s.pointer_or_drag) {
        return Some(SafePointBlocker::PointerOrDragActive);
    }
    if sessions.iter().any(|s| s.in_flight_mutation) {
        return Some(SafePointBlocker::InFlightMutation);
    }
    let mut max_remaining = 0u64;
    for session in sessions.iter().filter(|s| s.focused) {
        if session.last_activity_ms > 0 {
            let elapsed = now_ms.saturating_sub(session.last_activity_ms) as u64;
            if elapsed < TYPING_QUIET_MS {
                max_remaining = max_remaining.max(TYPING_QUIET_MS - elapsed);
            }
        }
    }
    if max_remaining > 0 {
        return Some(SafePointBlocker::RecentTyping {
            remaining_ms: max_remaining,
        });
    }
    None
}

pub(super) fn evaluate(
    sessions: &BTreeMap<SessionId, RogerAppHandler>,
    is_recording: bool,
    is_encoding: bool,
    context_menu_open: bool,
    now_ms: i64,
) -> Option<SafePointBlocker> {
    let signals: Vec<SessionActivity> = sessions
        .values()
        .map(|session| SessionActivity {
            focused: session.has_focus(),
            ime_composing: session.input.is_ime_composing(),
            pointer_or_drag: session.input.ui.has_active_capture()
                || session.input.is_files_over()
                || session.titlebar_drag_origin.is_some()
                || session.state.is_dragging_canvas_or_terminal(),
            picker_open: session.state.is_file_picker_open(),
            recording_or_shortcut: session.state.is_recording_shortcut()
                || session.state.native.capture.state != CaptureState::Idle,
            in_flight_mutation: session.state.has_in_flight_mutation(),
            last_activity_ms: session.state.last_activity_ms(),
        })
        .collect();
    check_signals(
        &signals,
        is_recording,
        is_encoding,
        context_menu_open,
        now_ms,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unfocused_window_skips_typing_quiet_window() {
        let s = [SessionActivity {
            focused: false,
            last_activity_ms: 9900,
            ..SessionActivity::default()
        }];
        assert_eq!(check_signals(&s, false, false, false, 10_000), None);
    }

    #[test]
    fn focused_recent_typing_defers_until_quiet_window_elapses() {
        let s = [SessionActivity {
            focused: true,
            last_activity_ms: 9500,
            ..SessionActivity::default()
        }];
        assert_eq!(
            check_signals(&s, false, false, false, 10_000),
            Some(SafePointBlocker::RecentTyping { remaining_ms: 700 })
        );
        assert_eq!(check_signals(&s, false, false, false, 10_700), None);
    }

    #[test]
    fn hard_blockers_defer_even_when_unfocused() {
        let cases = [
            (
                SessionActivity {
                    ime_composing: true,
                    ..SessionActivity::default()
                },
                SafePointBlocker::ImeComposing,
            ),
            (
                SessionActivity {
                    pointer_or_drag: true,
                    ..SessionActivity::default()
                },
                SafePointBlocker::PointerOrDragActive,
            ),
            (
                SessionActivity {
                    picker_open: true,
                    ..SessionActivity::default()
                },
                SafePointBlocker::NativeMenuOrPickerOpen,
            ),
            (
                SessionActivity {
                    recording_or_shortcut: true,
                    ..SessionActivity::default()
                },
                SafePointBlocker::RecordingOrEncoding,
            ),
            (
                SessionActivity {
                    in_flight_mutation: true,
                    ..SessionActivity::default()
                },
                SafePointBlocker::InFlightMutation,
            ),
        ];
        for (activity, expected) in cases {
            assert_eq!(
                check_signals(&[activity], false, false, false, 10_000),
                Some(expected)
            );
        }
        assert_eq!(
            check_signals(&[], true, false, false, 10_000),
            Some(SafePointBlocker::RecordingOrEncoding)
        );
        assert_eq!(
            check_signals(&[], false, false, true, 10_000),
            Some(SafePointBlocker::NativeMenuOrPickerOpen)
        );
    }
}
