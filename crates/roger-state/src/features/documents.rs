use crate::logic::threads::status_ref_text::is_thread_ref;
use crate::{AppState, BackendEffect};
use roger_core::{
    DocumentsAction, InspectorAction, InspectorTab, MdEvent, MdViewState, NativeAction,
    ShellAction, UiAction, UiCommand,
};
use roger_protocol::Attachment;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const COPIED_MS: i64 = 1_600;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentsState {
    views: HashMap<String, MdViewState>,
    copied: Option<(String, i64)>,
}

impl DocumentsState {
    /// why: the key has to be the one passed to `MarkdownView::key`.
    pub fn view(&self, document: &str) -> MdViewState {
        self.views.get(document).cloned().unwrap_or_default()
    }
}

impl AppState {
    pub(crate) fn apply_documents(&mut self, action: DocumentsAction) -> Option<BackendEffect> {
        let (document, task_id, chat_id, event) = match action {
            DocumentsAction::Event {
                document,
                task_id,
                chat_id,
                event,
            } => (document, task_id, chat_id, event),
            DocumentsAction::Reset(document) => {
                self.features.documents.views.remove(&document);
                return None;
            }
        };
        let view = self
            .features
            .documents
            .views
            .entry(document.clone())
            .or_default();
        view.apply(&event);
        match event {
            MdEvent::ToggleBlock(_) | MdEvent::ShowSlide { .. } => None,
            MdEvent::CopyCode { code, .. } => {
                self.forget_copied();
                self.features.documents.copied = Some((document, COPIED_MS));
                Some(BackendEffect::Native(NativeAction::CopyText(code)))
            }
            MdEvent::OpenUrl(url) => Some(BackendEffect::Native(NativeAction::OpenExternal(url))),
            MdEvent::OpenFile {
                path,
                line_start,
                line_end,
            } => self.apply_inspector(InspectorAction::OpenFile {
                task_id,
                chat_id,
                path,
                line: line_start,
                line_end,
            }),
            MdEvent::ShowAnchor(id) => Some(BackendEffect::Ui(UiCommand::ScrollIntoView {
                id: format!("{document}#{id}"),
            })),
            MdEvent::OpenStatus(reference) => self.open_status(&reference),
            MdEvent::OpenArtifact(id) => {
                let resolved = self
                    .resolve_artifact_target(&id, task_id.as_deref())
                    .map(|artifact| artifact.id.clone())
                    .unwrap_or(id);
                self.apply_inspector(InspectorAction::ShowArtifact(resolved))
            }
            MdEvent::OpenImage { src, alt } => {
                let image = Attachment {
                    id: src.clone(),
                    original_name: alt,
                    url: src,
                    is_image: true,
                    ..Default::default()
                };
                self.apply_shell(ShellAction::OpenLightbox {
                    images: vec![image],
                    index: 0,
                })
            }
            MdEvent::RunAction { name, .. } => {
                self.set_warning_toast(format!("Roger has no action called {name}"));
                None
            }
        }
    }

    fn open_status(&mut self, reference: &str) -> Option<BackendEffect> {
        if is_thread_ref(reference) {
            if self.task_by_id(reference).is_none() {
                self.set_warning_toast("That thread is no longer here");
                return None;
            }
            return self.apply_action_inner(UiAction::OpenInspector {
                task_id: reference.to_string(),
                tab: InspectorTab::Activity,
            });
        }
        let issue = self
            .linear_issues
            .iter()
            .find(|issue| issue.identifier.eq_ignore_ascii_case(reference));
        match issue {
            Some(issue) => Some(BackendEffect::Native(NativeAction::OpenExternal(
                issue.url.clone(),
            ))),
            None => {
                if let Some(url) = self.reference_url(reference) {
                    return Some(BackendEffect::Native(NativeAction::OpenExternal(url)));
                }
                self.set_warning_toast(format!("{reference} isn't among your Linear issues"));
                None
            }
        }
    }

    pub(crate) fn mark_copied(&mut self, key: String) {
        self.forget_copied();
        self.features.documents.copied = Some((key, COPIED_MS));
    }

    pub fn is_copied(&self, key: &str) -> bool {
        let copied = self.features.documents.copied.as_ref();
        copied.is_some_and(|(copied, _)| copied == key)
    }

    fn forget_copied(&mut self) -> bool {
        let Some((document, _)) = self.features.documents.copied.take() else {
            return false;
        };
        if let Some(view) = self.features.documents.views.get_mut(&document) {
            view.copied = None;
        }
        true
    }

    pub(crate) fn expire_copied(&mut self, elapsed_ms: i64) -> bool {
        match &mut self.features.documents.copied {
            Some((_, remaining)) if *remaining > elapsed_ms => {
                *remaining -= elapsed_ms;
                false
            }
            _ => self.forget_copied(),
        }
    }

    pub(crate) fn copied_remaining_ms(&self) -> Option<i64> {
        self.features
            .documents
            .copied
            .as_ref()
            .map(|(_, remaining)| *remaining)
    }
}
