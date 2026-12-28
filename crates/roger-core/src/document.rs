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
    RunCode {
        block: String,
        lang: String,
        code: String,
        target: roger_protocol::TerminalTarget,
    },
    ToggleBlock(String),
    ShowSlide {
        block: String,
        index: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MdViewState {
    pub expanded: BTreeSet<String>,
    pub slides: BTreeMap<String, usize>,
    pub scroll: BTreeMap<String, f32>,
    /// why: the view state has no timer, so its owner clears this after a moment.
    pub copied: Option<String>,
}

impl MdViewState {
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
