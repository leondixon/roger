//! The accessibility tree, built from the same frame that is painted.
//!
//! Elements get their role, label and state from the frame's `UiTree`; focusable elements can be
//! focused and pressed, and text fields expose their lines, caret and selection. Node ids are
//! derived from test ids, so a screen reader keeps its place when the frame is rebuilt.
//!
//! ```ignore
//! bridge.update(&frame, scale, &fonts);
//! if let Some(command) = bridge.command(request) { /* A11yCommand::Press("send") */ }
//! ```

use accesskit::{
    Action, ActionData, ActionRequest, Affine, Live, Node, NodeId, Rect, Role as AkRole, TextDirection,
    TextPosition, TextSelection, Toggled, Tree, TreeId, TreeUpdate,
};
use roger_core::{EditorRegion, FrameOutput, LayerKind, Role, SemanticNode, TextMeasurer};
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use unicode_segmentation::UnicodeSegmentation;

pub fn map_role(role: Role) -> AkRole {
    match role {
        Role::Window => AkRole::Window,
        Role::Region => AkRole::Region,
        Role::Heading => AkRole::Heading,
        Role::Text => AkRole::Label,
        Role::Button => AkRole::Button,
        Role::TabList => AkRole::TabList,
        Role::Tab => AkRole::Tab,
        Role::TabPanel => AkRole::TabPanel,
        Role::List => AkRole::List,
        Role::ListItem => AkRole::ListItem,
        Role::TextBox => AkRole::TextInput,
        Role::Switch => AkRole::Switch,
        Role::Badge => AkRole::Status,
        Role::Dialog => AkRole::Dialog,
        Role::Canvas => AkRole::Canvas,
        Role::Separator => AkRole::Splitter,
        Role::CodeBlock => AkRole::Code,
        Role::Alert => AkRole::Alert,
        Role::Menu => AkRole::Menu,
        Role::MenuItem => AkRole::MenuItem,
        Role::Tooltip => AkRole::Tooltip,
        Role::WebPage => AkRole::WebView,
        Role::Status => AkRole::Status,
        Role::CheckBox => AkRole::CheckBox,
    }
}

/// What assistive technology asked for, in terms of test ids and byte offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum A11yCommand {
    Focus(String),
    Press(String),
    Reveal(String),
    Select {
        id: String,
        anchor: usize,
        head: usize,
    },
    ReplaceSelection {
        id: String,
        text: String,
    },
    SetText {
        id: String,
        text: String,
    },
}

/// One visual line of a text field.
struct Run {
    editor: String,
    /// Byte offset of every character, and of the end.
    offsets: Vec<usize>,
}

pub struct A11yTree {
    pub update: TreeUpdate,
    elements: HashMap<NodeId, String>,
    runs: HashMap<NodeId, Run>,
}

fn hashed(value: impl Hash) -> NodeId {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    NodeId(hasher.finish())
}

fn rect(b: roger_core::Rect) -> Rect {
    Rect::new(
        f64::from(b.x),
        f64::from(b.y),
        f64::from(b.right()),
        f64::from(b.bottom()),
    )
}

impl A11yTree {
    pub fn build(frame: &FrameOutput, scale: f64, measurer: &dyn TextMeasurer) -> Self {
        let tree = &frame.ui_tree;
        let mut parents = HashMap::new();
        for node in &tree.nodes {
            for (i, child) in node.children.iter().enumerate() {
                parents.insert(child.0, (node.id.0, i));
            }
        }
        // Parents come first in the tree, so a parent's id is always known already.
        let mut ids: HashMap<u64, NodeId> = HashMap::new();
        let mut taken = HashSet::new();
        for node in &tree.nodes {
            let by_place = || {
                let place = parents.get(&node.id.0);
                hashed(place.map(|(p, i)| (ids.get(p).map(|p| p.0), *i)))
            };
            let mut id = node.test_id.as_ref().map_or_else(by_place, hashed);
            while !taken.insert(id) {
                id = hashed((id.0, node.id.0));
            }
            ids.insert(node.id.0, id);
        }

        let mut out = Self {
            update: TreeUpdate {
                nodes: Vec::with_capacity(tree.nodes.len().max(1)),
                tree: None,
                tree_id: TreeId::ROOT,
                focus: NodeId(0),
            },
            elements: HashMap::new(),
            runs: HashMap::new(),
        };
        let root = ids.get(&tree.root.0).copied().unwrap_or(NodeId(0));
        out.update.tree = Some(Tree::new(root));
        out.update.focus = root;
        if tree.nodes.is_empty() {
            out.update.nodes.push((root, Node::new(AkRole::Window)));
        }

        let f = &frame.interaction;
        let pressable: HashSet<u64> = frame
            .hit_regions
            .iter()
            .filter(|h| h.action.is_some())
            .map(|h| h.node_id.0)
            .chain(
                f.stops
                    .iter()
                    .filter(|s| s.action.is_some())
                    .map(|s| s.node.0),
            )
            .collect();
        let focusable: HashSet<u64> = f.stops.iter().map(|s| s.node.0).collect();
        let modals: HashSet<u64> = f
            .layers
            .iter()
            .filter(|l| l.kind == LayerKind::Modal)
            .map(|l| l.span.first)
            .collect();
        let editors: HashMap<u64, &EditorRegion> =
            f.editors.iter().map(|e| (e.node.0, e)).collect();

        for semantic in &tree.nodes {
            let id = ids[&semantic.id.0];
            if semantic.focused {
                out.update.focus = id;
            }
            let mut node = describe(semantic);
            node.set_children(
                semantic
                    .children
                    .iter()
                    .filter_map(|c| ids.get(&c.0).copied())
                    .collect::<Vec<_>>(),
            );
            if id == root {
                node.set_transform(Affine::scale(scale));
            }
            if modals.contains(&semantic.id.0) {
                node.set_modal();
            }
            if let Some(test_id) = &semantic.test_id {
                out.elements.insert(id, test_id.clone());
                if focusable.contains(&semantic.id.0) && !semantic.disabled {
                    node.add_action(Action::Focus);
                }
                if pressable.contains(&semantic.id.0) && !semantic.disabled {
                    node.add_action(Action::Click);
                }
                if f.scrolls.iter().any(|s| s.span.contains(semantic.id)) {
                    node.add_action(Action::ScrollIntoView);
                }
            }
            if let Some(editor) = editors.get(&semantic.id.0) {
                out.add_text(id, &mut node, editor, measurer);
            }
            out.update.nodes.push((id, node));
        }
        out
    }

    fn add_text(
        &mut self,
        id: NodeId,
        node: &mut Node,
        editor: &EditorRegion,
        measurer: &dyn TextMeasurer,
    ) {
        if editor.multiline {
            node.set_role(AkRole::MultilineTextInput);
        }
        node.set_value(editor.display_text.clone());
        for action in [
            Action::SetTextSelection,
            Action::ReplaceSelectedText,
            Action::SetValue,
        ] {
            node.add_action(action);
        }

        let mut lines = Vec::with_capacity(editor.lines.len());
        for (i, line) in editor.lines.iter().enumerate() {
            let run_id = hashed((id.0, "line", i));
            let text = &editor.display_text[line.start..line.end];
            let caret_x = measurer.caret_offsets(text, &editor.style);
            let mut offsets = Vec::new();
            let mut lengths = Vec::new();
            let mut positions = Vec::new();
            let mut widths = Vec::new();
            for (at, grapheme) in text.grapheme_indices(true) {
                let from = caret_x.get(at).copied().unwrap_or_default();
                let to = caret_x.get(at + grapheme.len()).copied().unwrap_or(from);
                offsets.push(line.start + at);
                lengths.push(grapheme.len().min(255) as u8);
                positions.push(from.min(to));
                widths.push((to - from).abs());
            }
            let mut value = text.to_string();
            let breaks = editor.display_text[line.end..].starts_with('\n');
            if breaks {
                value.push('\n');
                offsets.push(line.end);
                lengths.push(1);
                positions.push(caret_x.last().copied().unwrap_or_default());
                widths.push(0.0);
            } else {
                offsets.push(line.end);
            }
            let word_starts: Vec<u8> = text
                .unicode_word_indices()
                .filter_map(|(at, _)| {
                    let index = offsets.binary_search(&(line.start + at)).ok()?;
                    u8::try_from(index).ok()
                })
                .collect();

            let mut run = Node::new(AkRole::TextRun);
            run.set_value(value);
            run.set_character_lengths(lengths);
            run.set_character_positions(positions);
            run.set_character_widths(widths);
            run.set_word_starts(word_starts);
            run.set_text_direction(TextDirection::LeftToRight);
            let top = editor.viewport.y - editor.scroll.y + i as f32 * editor.line_height;
            run.set_bounds(rect(roger_core::Rect::new(
                editor.viewport.x - editor.scroll.x,
                top,
                caret_x.last().copied().unwrap_or_default(),
                editor.line_height,
            )));
            self.update.nodes.push((run_id, run));
            self.runs.insert(
                run_id,
                Run {
                    editor: editor.id.clone(),
                    offsets,
                },
            );
            lines.push(run_id);
        }

        let position = |offset: usize| {
            let line = editor
                .lines
                .iter()
                .rposition(|l| l.start <= offset)
                .unwrap_or_default();
            let run = &self.runs[&lines[line]];
            TextPosition {
                node: lines[line],
                character_index: run.offsets.partition_point(|&o| o < offset),
            }
        };
        if !lines.is_empty() {
            let (anchor, head) = editor.selection;
            node.set_text_selection(TextSelection {
                anchor: position(anchor),
                focus: position(head),
            });
        }
        node.set_children(lines);
    }

    pub fn command(&self, request: ActionRequest) -> Option<A11yCommand> {
        let id = || self.elements.get(&request.target_node).cloned();
        match (request.action, request.data) {
            (Action::Focus, _) => id().map(A11yCommand::Focus),
            (Action::Click, _) => id().map(A11yCommand::Press),
            (Action::ScrollIntoView, _) => id()
                .or_else(|| Some(self.runs.get(&request.target_node)?.editor.clone()))
                .map(A11yCommand::Reveal),
            (Action::SetTextSelection, Some(ActionData::SetTextSelection(selection))) => {
                let offset = |p: TextPosition| {
                    let run = self.runs.get(&p.node)?;
                    let offset = run.offsets.get(p.character_index).or(run.offsets.last())?;
                    Some((run.editor.clone(), *offset))
                };
                let (id, anchor) = offset(selection.anchor)?;
                let (_, head) = offset(selection.focus)?;
                Some(A11yCommand::Select { id, anchor, head })
            }
            (Action::ReplaceSelectedText, Some(ActionData::Value(text))) => {
                Some(A11yCommand::ReplaceSelection {
                    id: id()?,
                    text: text.into(),
                })
            }
            (Action::SetValue, Some(ActionData::Value(text))) => Some(A11yCommand::SetText {
                id: id()?,
                text: text.into(),
            }),
            _ => None,
        }
    }
}

fn describe(semantic: &SemanticNode) -> Node {
    let role = match semantic.role {
        // why: unnamed layout boxes would be read out as "region" one by one.
        Role::Region if semantic.label.is_empty() => AkRole::GenericContainer,
        role => map_role(role),
    };
    let mut node = Node::new(role);
    if !semantic.label.is_empty() {
        if role == AkRole::Label {
            node.set_value(semantic.label.clone());
        } else {
            node.set_label(semantic.label.clone());
        }
    }
    if let Some(value) = &semantic.value {
        node.set_value(value.clone());
    }
    node.set_bounds(rect(semantic.bounds));
    if semantic.role == Role::Status {
        node.set_live(Live::Polite);
    }
    if semantic.selected {
        node.set_selected(true);
    }
    if semantic.disabled {
        node.set_disabled();
    }
    if let Some(checked) = semantic.checked {
        node.set_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        });
    }
    node
}

pub struct AccessKitBridge {
    adapter: accesskit_winit::Adapter,
    last: Option<A11yTree>,
}

impl AccessKitBridge {
    /// The window must not have been shown yet.
    pub fn new<T: From<accesskit_winit::Event> + Send + 'static>(
        event_loop: &winit::event_loop::ActiveEventLoop,
        window: &winit::window::Window,
        proxy: winit::event_loop::EventLoopProxy<T>,
    ) -> Self {
        Self {
            adapter: accesskit_winit::Adapter::with_event_loop_proxy(event_loop, window, proxy),
            last: None,
        }
    }

    pub fn process_event(
        &mut self,
        window: &winit::window::Window,
        event: &winit::event::WindowEvent,
    ) {
        self.adapter.process_event(window, event);
    }

    /// Costs nothing until assistive technology is running.
    pub fn update(&mut self, frame: &FrameOutput, scale: f64, measurer: &dyn TextMeasurer) {
        let last = &mut self.last;
        self.adapter.update_if_active(|| {
            let tree = A11yTree::build(frame, scale, measurer);
            let update = tree.update.clone();
            *last = Some(tree);
            update
        });
    }

    pub fn command(&self, request: ActionRequest) -> Option<A11yCommand> {
        self.last.as_ref()?.command(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{ApproxTextMeasurer, Point, Size, SubmitKey, TextStyle, UiAction};
    use roger_core::{EditorLine, FocusStop, FrameInteraction};

    fn semantic(id: u64, test_id: Option<&str>, role: Role, children: &[u64]) -> SemanticNode {
        SemanticNode {
            id: roger_core::NodeId(id),
            test_id: test_id.map(str::to_string),
            role,
            label: String::new(),
            value: None,
            bounds: roger_core::Rect::new(0.0, id as f32 * 10.0, 100.0, 10.0),
            focused: false,
            selected: false,
            disabled: false,
            checked: None,
            children: children.iter().map(|c| roger_core::NodeId(*c)).collect(),
        }
    }

    fn frame(text: &str, lines: &[(usize, usize)], selection: (usize, usize)) -> FrameOutput {
        let mut field = semantic(3, Some("composer"), Role::TextBox, &[]);
        field.focused = true;
        FrameOutput {
            ui_tree: roger_core::UiTree {
                root: roger_core::NodeId(1),
                nodes: vec![
                    semantic(1, Some("root"), Role::Window, &[2, 3, 4]),
                    semantic(2, None, Role::Region, &[]),
                    field,
                    semantic(4, Some("send"), Role::Button, &[]),
                ],
            },
            interaction: FrameInteraction {
                editors: vec![EditorRegion {
                    id: "composer".into(),
                    node: roger_core::NodeId(3),
                    value: None,
                    viewport: roger_core::Rect::new(0.0, 30.0, 100.0, 40.0),
                    scroll: Point::default(),
                    content: Size::default(),
                    line_height: 20.0,
                    lines: lines
                        .iter()
                        .map(|&(start, end)| EditorLine {
                            start,
                            end,
                            wrapped: false,
                        })
                        .collect(),
                    display_text: text.into(),
                    selection,
                    style: TextStyle::default(),
                    multiline: true,
                    submit_key: SubmitKey::Enter,
                    on_submit: None,
                    catch_all: false,
                    masked: false,
                    caret: roger_core::Rect::default(),
                    caret_command: None,
                }],
                stops: vec![FocusStop {
                    id: "send".into(),
                    node: roger_core::NodeId(4),
                    role: Role::Button,
                    bounds: roger_core::Rect::default(),
                    clip: None,
                    radii: roger_core::CornerRadii::zero(),
                    action: Some(UiAction::SubmitComposer),
                }],
                ..FrameInteraction::default()
            },
            ..FrameOutput::default()
        }
    }

    fn find(tree: &A11yTree, id: NodeId) -> &Node {
        &tree.update.nodes.iter().find(|(n, _)| *n == id).unwrap().1
    }

    #[test]
    fn exposes_lines_caret_and_words_of_a_text_field() {
        let text = "hi 👋🏽\nyo there";
        let second = "hi 👋🏽\n".len();
        let tree = A11yTree::build(
            &frame(text, &[(0, second - 1), (second, text.len())], (0, second)),
            2.0,
            &ApproxTextMeasurer,
        );
        let field = find(&tree, tree.update.focus);
        assert_eq!(field.role(), AkRole::MultilineTextInput);
        let runs = field.children();
        let first = find(&tree, runs[0]);
        assert_eq!(first.value(), Some("hi 👋🏽\n"));
        assert_eq!(first.character_lengths(), [1, 1, 1, 8, 1]);
        assert_eq!(first.word_starts(), [0]);
        assert_eq!(find(&tree, runs[1]).word_starts(), [0, 3]);
        let selection = field.text_selection().unwrap();
        assert_eq!(
            (selection.anchor.node, selection.anchor.character_index),
            (runs[0], 0)
        );
        assert_eq!(
            (selection.focus.node, selection.focus.character_index),
            (runs[1], 0)
        );

        let request = ActionRequest {
            action: Action::SetTextSelection,
            target_tree: TreeId::ROOT,
            target_node: tree.update.focus,
            data: Some(ActionData::SetTextSelection(TextSelection {
                anchor: TextPosition {
                    node: runs[0],
                    character_index: 4,
                },
                focus: TextPosition {
                    node: runs[1],
                    character_index: 2,
                },
            })),
        };
        assert_eq!(
            tree.command(request),
            Some(A11yCommand::Select {
                id: "composer".into(),
                anchor: second - 1,
                head: second + 2,
            })
        );
    }

    #[test]
    fn ids_stay_the_same_when_siblings_appear() {
        let before = frame("", &[(0, 0)], (0, 0));
        let mut after = before.clone();
        after.ui_tree.nodes[0]
            .children
            .insert(0, roger_core::NodeId(9));
        after
            .ui_tree
            .nodes
            .push(semantic(9, Some("new"), Role::Button, &[]));
        let id_of = |frame: &FrameOutput| {
            let tree = A11yTree::build(frame, 1.0, &ApproxTextMeasurer);
            tree.elements
                .iter()
                .find(|(_, t)| *t == "send")
                .map(|(id, _)| *id)
        };
        assert_eq!(id_of(&before), id_of(&after));
    }

    #[test]
    fn buttons_can_be_pressed_and_unnamed_regions_are_not_announced() {
        let tree = A11yTree::build(&frame("", &[(0, 0)], (0, 0)), 1.0, &ApproxTextMeasurer);
        let (id, send) = &tree.update.nodes.last().unwrap();
        assert!(send.supports_action(Action::Click) && send.supports_action(Action::Focus));
        let request = ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: *id,
            data: None,
        };
        assert_eq!(
            tree.command(request),
            Some(A11yCommand::Press("send".into()))
        );
        assert!(tree
            .update
            .nodes
            .iter()
            .any(|(_, n)| n.role() == AkRole::GenericContainer));
    }
}
