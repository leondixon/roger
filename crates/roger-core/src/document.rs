//! Rendered Markdown: what a reader can do in it, and what they changed in its view.

use crate::UiTree;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MdEvent {
    OpenUrl(String),
    OpenFile {
        path: String,
        line_start: Option<u32>,
        line_end: Option<u32>,
    },
    ShowAnchor(String),
    /// A `roger-action:` link.
    RunAction {
        name: String,
        arg: String,
    },
    OpenStatus(String),
    OpenArtifact(String),
    OpenImage {
        src: String,
        alt: String,
    },
    CopyCode {
        block: String,
        code: String,
    },
    ToggleBlock(String),
    ShowSlide {
        block: String,
        index: usize,
    },
}

/// What the reader changed in a rendered document, keyed by block.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MdViewState {
    pub expanded: BTreeSet<String>,
    pub slides: BTreeMap<String, usize>,
    pub scroll: BTreeMap<String, f32>,
    /// Block whose copy button shows a confirmation; clear it after a moment.
    pub copied: Option<String>,
}

impl MdViewState {
    /// Handles events that only change the view. Returns whether anything changed.
    pub fn apply(&mut self, event: &MdEvent) -> bool {
        match event {
            MdEvent::ToggleBlock(block) => {
                if !self.expanded.remove(block) {
                    self.expanded.insert(block.clone());
                }
            }
            MdEvent::ShowSlide { block, index } => {
                self.slides.insert(block.clone(), *index);
            }
            MdEvent::CopyCode { block, .. } => self.copied = Some(block.clone()),
            _ => return false,
        }
        true
    }

    /// Scrolls the code block or table `key` sideways, within the bounds of the last frame.
    pub fn scroll_x(&mut self, key: &str, dx: f32, frame: &UiTree) {
        let width = |part: &str| {
            frame
                .find_by_test_id(&format!("{key}/{part}"))
                .map(|n| n.bounds.width)
        };
        if let (Some(view), Some(content)) = (width("view"), width("content")) {
            let offset = self.scroll.entry(key.to_string()).or_default();
            *offset = (*offset + dx).clamp(0.0, (content - view).max(0.0));
        }
    }
}
