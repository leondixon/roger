use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapeLayer {
    pub id: String,
    pub token: u64,
}

/// Open overlays in the order they opened; Escape goes to the last one only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscapeStack {
    layers: Vec<EscapeLayer>,
    next_token: u64,
}

impl EscapeStack {
    /// Registering an id again moves it to the top. The token is for `unregister`.
    pub fn register(&mut self, id: impl Into<String>) -> u64 {
        let id = id.into();
        self.layers.retain(|layer| layer.id != id);
        let token = self.next_token;
        self.next_token += 1;
        self.layers.push(EscapeLayer { id, token });
        token
    }

    /// Does nothing for a token whose layer has gone or was registered again.
    pub fn unregister(&mut self, token: u64) {
        self.layers.retain(|layer| layer.token != token);
    }

    pub fn has_layers(&self) -> bool {
        !self.layers.is_empty()
    }

    /// The layer a key press should close. It stays open until unregistered, so an overlay with
    /// unsaved changes can ask first.
    pub fn layer_for_key(&self, key: &str, is_composing: bool) -> Option<&EscapeLayer> {
        if is_composing || !key.eq_ignore_ascii_case("escape") {
            return None;
        }
        self.layers.last()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(stack: &mut EscapeStack, declines: bool) -> Option<String> {
        let layer = stack.layer_for_key("Escape", false)?.clone();
        if !declines {
            stack.unregister(layer.token);
        }
        Some(layer.id)
    }

    #[test]
    fn only_the_top_layer_closes() {
        let mut stack = EscapeStack::default();
        assert!(!stack.has_layers());
        stack.register("settings-modal");
        stack.register("search-modal");
        assert_eq!(press(&mut stack, false).as_deref(), Some("search-modal"));
        assert!(stack.has_layers());
        assert_eq!(press(&mut stack, false).as_deref(), Some("settings-modal"));
        assert!(!stack.has_layers());
        assert_eq!(press(&mut stack, false), None);
    }

    #[test]
    fn a_layer_that_declines_stays_open() {
        let mut stack = EscapeStack::default();
        stack.register("dirty-modal");
        assert_eq!(press(&mut stack, true).as_deref(), Some("dirty-modal"));
        assert!(stack.has_layers());
        assert_eq!(press(&mut stack, false).as_deref(), Some("dirty-modal"));
        assert!(!stack.has_layers());
    }

    #[test]
    fn other_keys_and_composition_are_ignored() {
        let mut stack = EscapeStack::default();
        stack.register("popover");
        assert_eq!(stack.layer_for_key("Enter", false), None);
        assert_eq!(stack.layer_for_key("Escape", true), None);
        assert!(stack.has_layers());
    }

    #[test]
    fn unregistering_twice_leaves_the_layer_below() {
        let mut stack = EscapeStack::default();
        stack.register("base");
        let top = stack.register("top");
        stack.unregister(top);
        stack.unregister(top);
        assert_eq!(press(&mut stack, false).as_deref(), Some("base"));
        assert!(!stack.has_layers());
    }

    #[test]
    fn registering_again_moves_to_the_top() {
        let mut stack = EscapeStack::default();
        let stale = stack.register("first");
        stack.register("second");
        stack.register("first");
        stack.unregister(stale);
        assert_eq!(press(&mut stack, false).as_deref(), Some("first"));
        assert_eq!(press(&mut stack, false).as_deref(), Some("second"));
        assert!(!stack.has_layers());
    }
}
