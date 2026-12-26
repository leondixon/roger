use accesskit::{Node, NodeId, Rect, Role as AkRole, Toggled, Tree, TreeId, TreeUpdate};
use roger_core::{Role, UiTree};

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
    }
}

pub fn build_accesskit_tree_update(ui_tree: &UiTree) -> TreeUpdate {
    let root_id = NodeId(ui_tree.root.0);
    let mut focused_id = root_id;
    let mut nodes = Vec::with_capacity(ui_tree.nodes.len().max(1));

    for semantic in &ui_tree.nodes {
        let id = NodeId(semantic.id.0);
        if semantic.focused {
            focused_id = id;
        }

        let mut node = Node::new(map_role(semantic.role));
        if !semantic.label.is_empty() {
            node.set_label(semantic.label.clone());
        }
        if let Some(value) = &semantic.value {
            node.set_value(value.clone());
        }
        node.set_bounds(Rect::new(
            f64::from(semantic.bounds.x),
            f64::from(semantic.bounds.y),
            f64::from(semantic.bounds.right()),
            f64::from(semantic.bounds.bottom()),
        ));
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
        if !semantic.children.is_empty() {
            node.set_children(
                semantic
                    .children
                    .iter()
                    .map(|child| NodeId(child.0))
                    .collect::<Vec<_>>(),
            );
        }
        nodes.push((id, node));
    }

    if nodes.is_empty() {
        nodes.push((root_id, Node::new(AkRole::Window)));
    }

    TreeUpdate {
        nodes,
        tree: Some(Tree::new(root_id)),
        tree_id: TreeId::ROOT,
        focus: focused_id,
    }
}

#[derive(Default)]
pub struct AccessKitBridge {
    adapter: Option<accesskit_winit::Adapter>,
}

impl AccessKitBridge {
    pub fn new(adapter: Option<accesskit_winit::Adapter>) -> Self {
        Self { adapter }
    }

    pub fn disabled() -> Self {
        Self { adapter: None }
    }

    pub fn from_adapter(adapter: accesskit_winit::Adapter) -> Self {
        Self {
            adapter: Some(adapter),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.adapter.is_some()
    }

    pub fn process_event(
        &mut self,
        window: &winit::window::Window,
        event: &winit::event::WindowEvent,
    ) {
        if let Some(adapter) = self.adapter.as_mut() {
            adapter.process_event(window, event);
        }
    }

    pub fn update_if_active(&mut self, ui_tree: &UiTree) {
        if let Some(adapter) = self.adapter.as_mut() {
            adapter.update_if_active(|| build_accesskit_tree_update(ui_tree));
        }
    }
}
