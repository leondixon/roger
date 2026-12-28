use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum LayoutCause {
    Input,
    Action,
    Event,
    Effect,
    Clock,
    Stream,
    Pulse,
    Glide,
    Tooltip,
    Orbit,
    Window,
    Reload,
    Focus,
    Spelling,
    Native,
}

impl LayoutCause {
    const ALL: [Self; 15] = [
        Self::Input,
        Self::Action,
        Self::Event,
        Self::Effect,
        Self::Clock,
        Self::Stream,
        Self::Pulse,
        Self::Glide,
        Self::Tooltip,
        Self::Orbit,
        Self::Window,
        Self::Reload,
        Self::Focus,
        Self::Spelling,
        Self::Native,
    ];
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LayoutDue(u16);

impl LayoutDue {
    pub(super) fn mark(&mut self, cause: LayoutCause) {
        self.0 |= 1 << cause as u8;
    }

    pub(super) fn mark_if(&mut self, is_due: bool, cause: LayoutCause) {
        if is_due {
            self.mark(cause);
        }
    }

    pub(super) fn is_due(self) -> bool {
        self.0 != 0
    }
}

impl fmt::Display for LayoutDue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.is_due() {
            return f.write_str("Direct");
        }
        let mut separator = "";
        for cause in LayoutCause::ALL {
            if self.0 & (1 << cause as u8) != 0 {
                write!(f, "{separator}{cause:?}")?;
                separator = "+";
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Tally {
    layouts: u32,
    view_passes: u32,
    ms: f64,
}

#[derive(Debug, Default)]
pub(super) struct LayoutStats(BTreeMap<LayoutDue, Tally>);

impl LayoutStats {
    pub(super) fn record(&mut self, due: LayoutDue, view_passes: u32, ms: f64) {
        let tally = self.0.entry(due).or_default();
        tally.layouts += 1;
        tally.view_passes += view_passes;
        tally.ms += ms;
    }

    pub(super) fn take_report(&mut self) -> Value {
        std::mem::take(&mut self.0)
            .into_iter()
            .map(|(due, tally)| {
                let ms = (tally.ms * 100.0).round() / 100.0;
                let Tally {
                    layouts,
                    view_passes,
                    ..
                } = tally;
                (
                    due.to_string(),
                    json!({ "layouts": layouts, "view_passes": view_passes, "ms": ms }),
                )
            })
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
}
