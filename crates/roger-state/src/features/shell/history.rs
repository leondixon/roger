use crate::logic::threads::navigation_history::{
    FileTarget, ModalTarget, NavContext, NavDirection, NavEntry,
};
use crate::{AppState, BackendEffect, DeckCard};
use roger_core::{InspectorAction, InspectorTab, UiAction};

impl AppState {
    fn nav_entry(&self, cards: &[DeckCard]) -> NavEntry {
        let card_key = cards
            .get(self.selected_deck_index)
            .map(|card| card.id.clone());
        let Some((modal_target, artifacts_list_open)) = self.nav_modal() else {
            return NavEntry::Deck { card_key };
        };
        NavEntry::Modal {
            card_key,
            modal_target,
            artifacts_list_open,
        }
    }

    fn nav_modal(&self) -> Option<(ModalTarget, bool)> {
        if let Some(file) = &self.features.inspector.open_file {
            let target = FileTarget {
                task_id: file.task_id.clone(),
                path: file.path.clone(),
                line_start: file.line,
                line_end: file.line_end,
            };
            return Some((ModalTarget::File(target), false));
        }
        let task_id = self.inspector_task_id.clone()?;
        let target = match self.inspector_tab {
            InspectorTab::Activity => ModalTarget::Activity { task_id },
            InspectorTab::Diff => ModalTarget::Diff { task_id },
            InspectorTab::Impact => ModalTarget::Impact { task_id },
            InspectorTab::ReviewGuide => ModalTarget::Guide { task_id },
            InspectorTab::Run => ModalTarget::Run { task_id },
            InspectorTab::Artifacts => {
                let open = self.features.artifacts.open.as_ref().filter(|id| {
                    self.artifacts
                        .iter()
                        .any(|artifact| artifact.id == **id && artifact.task_id == task_id)
                });
                return Some(match open {
                    Some(artifact_id) => (
                        ModalTarget::Artifact {
                            artifact_id: artifact_id.clone(),
                        },
                        false,
                    ),
                    None => (ModalTarget::Activity { task_id }, true),
                });
            }
        };
        Some((target, false))
    }

    pub(crate) fn record_location(&mut self) {
        let cards = self.deck_cards();
        let entry = self.nav_entry(&cards);
        let history = &mut self.features.shell.history;
        if history.entries().get(history.index()) != Some(&entry) {
            let keys: Vec<String> = cards.into_iter().map(|card| card.id).collect();
            history.record(entry, &keys);
        }
    }

    pub(crate) fn navigate(&mut self, direction: NavDirection) -> Option<BackendEffect> {
        let shell = &self.features.shell;
        // why: Back must not change what is behind a dialog.
        if self.settings_open
            || self.setup_open
            || shell.search.is_some()
            || shell.project_editor.is_some()
            || shell.lightbox.is_some()
        {
            return None;
        }
        if !self.features.shell.nav_dedup.accept(direction, self.now_ms) {
            return None;
        }
        let cards = self.deck_cards();
        let current = self.nav_entry(&cards);
        let keys: Vec<String> = cards.into_iter().map(|card| card.id).collect();
        let mut history = std::mem::take(&mut self.features.shell.history);
        let entry = history.step(
            direction,
            &NavContext {
                current: &current,
                deck_card_keys: &keys,
                is_entry_valid: &|entry| self.can_show(entry, &keys),
            },
        );
        self.features.shell.history = history;
        self.show_entry(entry?, &keys)
    }

    fn can_show(&self, entry: &NavEntry, deck_card_keys: &[String]) -> bool {
        match entry {
            NavEntry::Modal { modal_target, .. } => match modal_target {
                ModalTarget::Artifact { artifact_id } => self
                    .artifacts
                    .iter()
                    .any(|artifact| artifact.id == *artifact_id),
                ModalTarget::Diff { task_id }
                | ModalTarget::Guide { task_id }
                | ModalTarget::Impact { task_id }
                | ModalTarget::Activity { task_id }
                | ModalTarget::Run { task_id } => self.task_by_id(task_id).is_some(),
                ModalTarget::File(file) => file
                    .task_id
                    .as_deref()
                    .is_none_or(|id| self.task_by_id(id).is_some()),
            },
            NavEntry::Drawer { .. } => false,
            NavEntry::Deck { card_key } => {
                card_key.as_ref().map_or(deck_card_keys.is_empty(), |key| {
                    deck_card_keys.contains(key)
                })
            }
        }
    }

    fn show_entry(&mut self, entry: NavEntry, deck_card_keys: &[String]) -> Option<BackendEffect> {
        if let Some(index) = entry
            .card_key()
            .and_then(|key| deck_card_keys.iter().position(|known| known == key))
        {
            self.selected_deck_index = index;
        }
        let NavEntry::Modal {
            modal_target,
            artifacts_list_open,
            ..
        } = entry
        else {
            self.features.inspector.open_file = None;
            return self.apply_action_inner(UiAction::CloseInspector);
        };
        if !matches!(modal_target, ModalTarget::File(_)) {
            self.features.inspector.open_file = None;
        }
        let (task_id, tab) = match modal_target {
            ModalTarget::File(file) => {
                return self.apply_inspector(InspectorAction::OpenFile {
                    task_id: file.task_id,
                    path: file.path,
                    line: file.line_start,
                    line_end: file.line_end,
                });
            }
            ModalTarget::Artifact { artifact_id } => {
                let task_id = self
                    .artifacts
                    .iter()
                    .find(|artifact| artifact.id == artifact_id)?
                    .task_id
                    .clone();
                self.features.artifacts.open = Some(artifact_id);
                (task_id, InspectorTab::Artifacts)
            }
            ModalTarget::Activity { task_id } if artifacts_list_open => {
                self.features.artifacts.open = None;
                (task_id, InspectorTab::Artifacts)
            }
            ModalTarget::Activity { task_id } => (task_id, InspectorTab::Activity),
            ModalTarget::Run { task_id } => (task_id, InspectorTab::Run),
            ModalTarget::Diff { task_id } => (task_id, InspectorTab::Diff),
            ModalTarget::Impact { task_id } => (task_id, InspectorTab::Impact),
            ModalTarget::Guide { task_id } => (task_id, InspectorTab::ReviewGuide),
        };
        self.apply_action_inner(UiAction::OpenInspector { task_id, tab })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::ShellAction;

    fn state() -> AppState {
        let mut state = AppState::demo();
        state.apply_action(UiAction::CloseInspector);
        state
    }

    fn step(state: &mut AppState, action: ShellAction) {
        state.now_ms += 1000;
        state.apply_action(action.into());
    }

    fn open(state: &mut AppState, task_id: &str, tab: InspectorTab) {
        state.apply_action(UiAction::OpenInspector {
            task_id: task_id.into(),
            tab,
        });
    }

    #[test]
    fn back_closes_the_inspector_and_forward_opens_it_again() {
        let mut state = state();
        let task_id = state.tasks[0].id.clone();
        open(&mut state, &task_id, InspectorTab::Diff);
        step(&mut state, ShellAction::NavigateBack);
        assert_eq!(state.inspector_task_id, None);
        step(&mut state, ShellAction::NavigateForward);
        assert_eq!(state.inspector_task_id.as_deref(), Some(task_id.as_str()));
        assert_eq!(state.inspector_tab, InspectorTab::Diff);
    }

    #[test]
    fn back_returns_to_the_card_that_was_shown() {
        let mut state = state();
        let cards = state.deck_cards();
        assert!(cards.len() > 1, "the demo deck has several cards");
        state.apply_action(UiAction::PrevDeckCard);
        let first = state.selected_deck_index;
        state.apply_action(UiAction::NextDeckCard);
        step(&mut state, ShellAction::NavigateBack);
        assert_eq!(state.selected_deck_index, first);
    }

    #[test]
    fn nothing_moves_behind_a_dialog() {
        let mut state = state();
        let task_id = state.tasks[0].id.clone();
        open(&mut state, &task_id, InspectorTab::Activity);
        step(&mut state, ShellAction::OpenSearch);
        step(&mut state, ShellAction::NavigateBack);
        assert!(state.inspector_task_id.is_some());
    }

    #[test]
    fn one_press_reported_twice_moves_once() {
        let mut state = state();
        let (first, second) = (state.tasks[0].id.clone(), state.tasks[1].id.clone());
        open(&mut state, &first, InspectorTab::Activity);
        open(&mut state, &second, InspectorTab::Activity);
        step(&mut state, ShellAction::NavigateBack);
        state.now_ms += 20;
        state.apply_action(ShellAction::NavigateBack.into());
        assert_eq!(state.inspector_task_id.as_deref(), Some(first.as_str()));
    }
}
