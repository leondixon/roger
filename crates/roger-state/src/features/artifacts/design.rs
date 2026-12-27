use crate::features::composer::composer_field;
use crate::logic::threads::design_canvas::{compile_design_bundle, is_design_kind, DesignVariant};
use crate::{AppState, BackendEffect};
use roger_core::{ArtifactsAction, DesignViewport, DocumentAction, InspectorTab, NativeAction};
use roger_protocol::{ArtifactCommand, CreateAnnotationBody};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const SAVE_SUMMARY: &str = "Live edited design canvas";
const SURFACE: &str = "artifact-design-";
const MAX_PAGE_TEXT: usize = 400;

pub fn design_surface(artifact_id: &str) -> String {
    format!("{SURFACE}{artifact_id}")
}

pub fn pin_draft(artifact_id: &str) -> String {
    format!("ann-pin:{artifact_id}")
}

pub fn pin_field(artifact_id: &str) -> String {
    composer_field(&pin_draft(artifact_id))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PendingPin {
    pub variant_id: String,
    pub selector: String,
    pub element_label: String,
    pub x_pct: f64,
    pub y_pct: f64,
    pub dropping: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DesignView {
    pub artifact_id: String,
    pub viewport: DesignViewport,
    pub annotate: bool,
    pub live_edit: bool,
    pub ready: bool,
    pub variant: Option<String>,
    pub variants: Vec<DesignVariant>,
    pub pin: Option<PendingPin>,
    // why: None means the page shows the saved markup, which needs no message.
    posted: Option<String>,
}

fn viewport_name(viewport: DesignViewport) -> &'static str {
    match viewport {
        DesignViewport::Desktop => "desktop",
        DesignViewport::Tablet => "tablet",
        DesignViewport::Mobile => "mobile",
    }
}

fn page_text(message: &Value, key: &str) -> Option<String> {
    let text = message.get(key)?.as_str()?;
    (!text.is_empty()).then(|| text.chars().take(MAX_PAGE_TEXT).collect())
}

fn page_percent(message: &Value, key: &str) -> f64 {
    let value = message.get(key).and_then(Value::as_f64);
    value.map_or(50.0, |v| v.clamp(0.0, 100.0))
}

impl AppState {
    pub fn design_view(&self, artifact_id: &str) -> Option<&DesignView> {
        let view = &self.features.artifacts.design;
        (view.artifact_id == artifact_id).then_some(view)
    }

    pub(crate) fn design_mut(&mut self, artifact_id: &str) -> &mut DesignView {
        let view = &mut self.features.artifacts.design;
        if view.artifact_id != artifact_id {
            *view = DesignView {
                artifact_id: artifact_id.to_string(),
                ..DesignView::default()
            };
        }
        view
    }

    pub(crate) fn shown_design(&self) -> Option<String> {
        let task = self.inspector_task_id.as_deref()?;
        let artifact = self.effective_artifact(task)?;
        is_design_kind(&artifact.kind).then(|| artifact.id.clone())
    }

    fn tell_design(&mut self, artifact_id: &str, message: &Value) {
        // why: posting to a page that is no longer on screen is reported as a failure.
        let on_screen = self.inspector_tab == InspectorTab::Artifacts
            && self.shown_design().as_deref() == Some(artifact_id);
        if !on_screen || !self.design_view(artifact_id).is_some_and(|view| view.ready) {
            return;
        }
        let action = NativeAction::PostWebMessage {
            surface_id: design_surface(artifact_id),
            json: message.to_string(),
        };
        self.pending_effects.push(BackendEffect::Native(action));
    }

    fn show_design_html(&mut self, artifact_id: &str, html: &str) {
        let variant = self
            .design_view(artifact_id)
            .and_then(|view| view.variant.clone());
        let html = compile_design_bundle(html).unwrap_or_else(|| html.to_string());
        let message = json!({
            "type": "roger:apply-live-html",
            "html": html,
            "variantId": variant.unwrap_or_else(|| "default".into()),
        });
        self.tell_design(artifact_id, &message);
    }

    // why: unsaved edits win over a side chat's branch, which wins over the saved markup.
    pub(crate) fn sync_design_content(&mut self, artifact_id: &str) {
        let Some(view) = self.design_view(artifact_id).filter(|view| view.ready) else {
            return;
        };
        let draft = self.features.artifacts.drafts.get(artifact_id);
        let wanted = draft
            .map(String::as_str)
            .or_else(|| self.side_chat_draft(artifact_id))
            .map(str::to_string);
        if wanted == view.posted {
            return;
        }
        let saved = || self.artifact_text(artifact_id).map(str::to_string);
        let Some(html) = wanted.clone().or_else(saved) else {
            return;
        };
        self.show_design_html(artifact_id, &html);
        self.design_mut(artifact_id).posted = wanted;
    }

    pub(crate) fn sync_design_pins(&mut self, artifact_id: &str) {
        if self.design_view(artifact_id).is_none() {
            return;
        }
        let pins: Vec<Value> = self
            .features
            .artifacts
            .annotations
            .get(artifact_id)
            .into_iter()
            .flatten()
            .filter(|a| a.kind == "pin" && a.status != "resolved")
            .enumerate()
            .map(|(index, a)| {
                json!({
                    "id": a.id, "number": index + 1, "variant_id": a.variant_id,
                    "selector": a.selector, "element_label": a.element_label,
                    "x_pct": a.x_pct, "y_pct": a.y_pct, "body": a.body, "status": a.status,
                })
            })
            .collect();
        let message = json!({
            "type": "roger:sync-pins",
            "pins": pins,
            "selectedPinId": self.features.artifacts.documents.selected_comment,
        });
        self.tell_design(artifact_id, &message);
    }

    fn set_design_mode(&mut self, artifact_id: &str) {
        let annotate = self.design_view(artifact_id).is_some_and(|v| v.annotate);
        let mode = if annotate { "annotate" } else { "interact" };
        self.tell_design(artifact_id, &json!({ "type": "roger:set-mode", "mode": mode }));
    }

    // why: the page is untrusted, so nothing here may act for the user.
    pub(crate) fn design_message(&mut self, surface_id: &str, json: &str) -> bool {
        let Some(artifact_id) = surface_id.strip_prefix(SURFACE) else {
            return false;
        };
        let Ok(message) = serde_json::from_str::<Value>(json) else {
            return true;
        };
        match message.get("type").and_then(Value::as_str) {
            Some("roger:ready") => self.design_ready(artifact_id, &message),
            Some("roger:variant-changed") => {
                if let Some(variant) = page_text(&message, "activeVariantId") {
                    self.design_mut(artifact_id).variant = Some(variant);
                    self.sync_design_pins(artifact_id);
                }
            }
            Some("roger:pin-click") => {
                let shown = self
                    .design_view(artifact_id)
                    .and_then(|view| view.variant.clone());
                let pin = PendingPin {
                    variant_id: page_text(&message, "variantId")
                        .or(shown)
                        .unwrap_or_else(|| "default".into()),
                    selector: page_text(&message, "selector").unwrap_or_default(),
                    element_label: page_text(&message, "elementLabel")
                        .unwrap_or_else(|| "Element".into()),
                    x_pct: page_percent(&message, "xPct"),
                    y_pct: page_percent(&message, "yPct"),
                    dropping: false,
                };
                self.design_mut(artifact_id).pin = Some(pin);
            }
            Some("roger:pin-select") => {
                if let Some(annotation_id) = page_text(&message, "pinId") {
                    let select = DocumentAction::SelectComment {
                        artifact_id: artifact_id.to_string(),
                        annotation_id,
                    };
                    let effect = self.apply_document(select);
                    self.pending_effects.extend(effect);
                    self.sync_design_pins(artifact_id);
                }
            }
            _ => {}
        }
        true
    }

    fn design_ready(&mut self, artifact_id: &str, message: &Value) {
        let variants: Vec<DesignVariant> = message
            .get("variants")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(index, variant)| DesignVariant {
                id: page_text(variant, "id").unwrap_or_else(|| format!("variant-{}", index + 1)),
                label: page_text(variant, "label")
                    .unwrap_or_else(|| format!("Variant {}", index + 1)),
                description: page_text(variant, "description"),
            })
            .collect();
        let shown = page_text(message, "activeVariantId");
        let view = self.design_mut(artifact_id);
        view.ready = true;
        view.variants = variants;
        // why: a reloaded page starts on its first variant; keep the one the user picked.
        let wanted = view
            .variant
            .clone()
            .filter(|id| view.variants.iter().any(|v| v.id == *id));
        view.variant.clone_from(&wanted);
        if view.variant.is_none() {
            view.variant.clone_from(&shown);
        }
        self.set_design_mode(artifact_id);
        if let Some(id) = wanted.filter(|id| Some(id) != shown.as_ref()) {
            self.tell_design(artifact_id, &json!({ "type": "roger:set-variant", "variantId": id }));
        }
        self.sync_design_pins(artifact_id);
        self.design_mut(artifact_id).posted = None;
        self.sync_design_content(artifact_id);
    }

    pub(crate) fn apply_design(&mut self, action: ArtifactsAction) -> Option<BackendEffect> {
        let artifact_id = self.shown_design()?;
        match action {
            ArtifactsAction::SetViewport(viewport) => {
                self.design_mut(&artifact_id).viewport = viewport;
            }
            ArtifactsAction::SetAnnotate(annotate) => {
                let view = self.design_mut(&artifact_id);
                view.annotate = annotate;
                view.pin = None;
                self.set_design_mode(&artifact_id);
                if annotate && !self.comments_shown(&artifact_id) {
                    let open = DocumentAction::ToggleComments(artifact_id.clone());
                    let effect = self.apply_document(open);
                    self.pending_effects.extend(effect);
                }
            }
            ArtifactsAction::SetVariant(variant) => {
                let view = self.design_mut(&artifact_id);
                view.variant = Some(variant.clone());
                view.pin = None;
                let message = json!({ "type": "roger:set-variant", "variantId": variant });
                self.tell_design(&artifact_id, &message);
            }
            ArtifactsAction::SetLiveEdit(open) => {
                self.design_mut(&artifact_id).live_edit = open;
            }
            ArtifactsAction::CopyHtml => {
                let html = self.document_text(&artifact_id)?.to_string();
                self.set_success_toast("Copied HTML");
                return Some(BackendEffect::Native(NativeAction::CopyText(html)));
            }
            ArtifactsAction::DropPin => return self.drop_pin(&artifact_id),
            ArtifactsAction::CancelPin => {
                self.design_mut(&artifact_id).pin = None;
                self.clear_pin_draft(&artifact_id);
            }
            _ => {}
        }
        None
    }

    fn drop_pin(&mut self, artifact_id: &str) -> Option<BackendEffect> {
        let draft = pin_draft(artifact_id);
        let body = self.field_text(&pin_field(artifact_id)).trim().to_string();
        let attachments = self.ready_attachments(&draft);
        let view = self.design_view(artifact_id)?;
        let pin = view.pin.as_ref().filter(|pin| !pin.dropping)?;
        if body.is_empty() && attachments.is_empty() {
            return None;
        }
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let body = CreateAnnotationBody {
            body,
            kind: Some("pin".into()),
            variant_id: Some(pin.variant_id.clone()),
            x_pct: Some(pin.x_pct),
            y_pct: Some(pin.y_pct),
            selector: Some(pin.selector.clone()),
            element_label: Some(pin.element_label.clone()),
            viewport: Some(viewport_name(view.viewport).into()),
            attachments,
            ..Default::default()
        };
        let effect = self.request(ArtifactCommand::CreateAnnotation {
            artifact_id: artifact_id.to_string(),
            body,
        })?;
        if let Some(pin) = &mut self.design_mut(artifact_id).pin {
            pin.dropping = true;
        }
        Some(effect)
    }

    fn clear_pin_draft(&mut self, artifact_id: &str) {
        self.features.shell.fields.remove(&pin_field(artifact_id));
        self.features.composer.extras.remove(&pin_draft(artifact_id));
    }

    pub(crate) fn pin_dropped(&mut self, artifact_id: &str) {
        if let Some(view) = self.design_view(artifact_id) {
            if view.pin.as_ref().is_some_and(|pin| pin.dropping) {
                self.design_mut(artifact_id).pin = None;
                self.clear_pin_draft(artifact_id);
                self.set_success_toast("Pinned annotation added");
            }
        }
    }

    pub(crate) fn pin_failed(&mut self, artifact_id: &str) {
        if self.design_view(artifact_id).is_some() {
            if let Some(pin) = &mut self.design_mut(artifact_id).pin {
                pin.dropping = false;
            }
        }
    }

}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::client::ApiError;
    use crate::ConnectionStatus;
    use roger_core::UiAction;
    use roger_protocol::{
        ApiCommand, ApiResponse, ArtifactReply, OrchArtifactAnnotation, UpdateArtifactResponse,
    };

    pub fn canvas() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.tasks = vec![serde_json::from_value(
            json!({ "id": "t", "title": "t", "project_id": "p" }),
        )
        .unwrap()];
        state.artifacts = vec![serde_json::from_value(json!({
            "id": "d", "task_id": "t", "kind": "mockup", "title": "Sign in", "version": 2,
            "content": "<p>saved</p>"
        }))
        .unwrap()];
        state.inspector_task_id = Some("t".into());
        state.inspector_tab = InspectorTab::Artifacts;
        state
    }

    pub fn sent(state: &mut AppState, returned: Option<BackendEffect>) -> Vec<BackendEffect> {
        let mut effects = std::mem::take(&mut state.pending_effects);
        effects.extend(returned);
        effects
    }

    fn posted(effects: &[BackendEffect]) -> Vec<Value> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                BackendEffect::Native(NativeAction::PostWebMessage { surface_id, json }) => {
                    assert_eq!(surface_id, "artifact-design-d");
                    serde_json::from_str(json).ok()
                }
                _ => None,
            })
            .collect()
    }

    fn says(state: &mut AppState, message: Value) -> Vec<Value> {
        assert!(state.artifact_page_message("artifact-design-d", &message.to_string()));
        let effects = sent(state, None);
        posted(&effects)
    }

    fn act(state: &mut AppState, action: ArtifactsAction) -> Vec<BackendEffect> {
        let returned = state.apply_action(UiAction::from(action));
        sent(state, returned)
    }

    fn pin() -> OrchArtifactAnnotation {
        serde_json::from_value(json!({
            "id": "a1", "artifact_id": "d", "kind": "pin", "status": "open", "body": "Bigger"
        }))
        .unwrap()
    }

    fn pinned() -> AppState {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready", "variants": [] }));
        says(
            &mut state,
            json!({
                "type": "roger:pin-click", "selector": "button.go", "elementLabel": "Button",
                "xPct": 12.5, "yPct": 140, "variantId": "default"
            }),
        );
        state
    }

    #[test]
    fn a_ready_page_is_told_the_mode_and_the_open_pins() {
        let mut state = canvas();
        state
            .features
            .artifacts
            .annotations
            .insert("d".into(), vec![pin()]);
        let messages = says(
            &mut state,
            json!({
                "type": "roger:ready", "activeVariantId": "b",
                "variants": [{ "id": "a", "label": "A" }, { "id": "b", "label": "B" }]
            }),
        );
        assert_eq!(messages[0]["type"], "roger:set-mode");
        assert_eq!(messages[0]["mode"], "interact");
        assert_eq!(messages[1]["type"], "roger:sync-pins");
        assert_eq!(messages[1]["pins"][0]["number"], 1);
        assert_eq!(state.design_view("d").unwrap().variant.as_deref(), Some("b"));

        let effects = act(&mut state, ArtifactsAction::SetAnnotate(true));
        assert_eq!(posted(&effects)[0]["mode"], "annotate");
    }

    #[test]
    fn nothing_is_posted_to_a_canvas_that_is_not_on_screen() {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready" }));
        state.inspector_tab = InspectorTab::Activity;
        state.sync_design_pins("d");
        assert!(state.pending_effects.is_empty());
    }

    #[test]
    fn a_pin_is_sent_as_typed_and_only_once() {
        let mut state = pinned();
        assert!(act(&mut state, ArtifactsAction::DropPin).is_empty());
        state
            .features
            .shell
            .fields
            .insert(pin_field("d"), "Make it bigger".into());
        let effects = act(&mut state, ArtifactsAction::DropPin);
        let [BackendEffect::Api(command)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        let ApiCommand::Artifact(ArtifactCommand::CreateAnnotation { artifact_id, body }) =
            command.as_ref()
        else {
            panic!("{command:?}");
        };
        assert_eq!(artifact_id, "d");
        assert_eq!(body.body, "Make it bigger");
        assert_eq!(body.kind.as_deref(), Some("pin"));
        assert_eq!(body.selector.as_deref(), Some("button.go"));
        assert_eq!(body.element_label.as_deref(), Some("Button"));
        assert_eq!((body.x_pct, body.y_pct), (Some(12.5), Some(100.0)));
        assert_eq!(body.viewport.as_deref(), Some("desktop"));
        assert!(act(&mut state, ArtifactsAction::DropPin).is_empty());

        let command = command.as_ref().clone();
        let reply = ArtifactReply::CreateAnnotation(Box::new(pin()));
        state.apply_response(&command, ApiResponse::Artifact(reply));
        assert_eq!(state.design_view("d").unwrap().pin, None);
        assert_eq!(state.field_text(&pin_field("d")), "");
    }

    #[test]
    fn a_refused_pin_stays_to_be_sent_again() {
        let mut state = pinned();
        state
            .features
            .shell
            .fields
            .insert(pin_field("d"), "Move it".into());
        let effects = act(&mut state, ArtifactsAction::DropPin);
        let [BackendEffect::Api(command)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        state.failure_handled(command, &ApiError::local("no"));
        let kept = state.design_view("d").unwrap().pin.as_ref().unwrap();
        assert!(!kept.dropping);
        assert_eq!(state.field_text(&pin_field("d")), "Move it");
    }

    #[test]
    fn live_edits_show_at_once_and_save_as_a_new_revision() {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready" }));
        let effects = act(
            &mut state,
            ArtifactsAction::Edit {
                artifact_id: "d".into(),
                text: "<p>new</p>".into(),
            },
        );
        assert_eq!(posted(&effects)[0]["html"], "<p>new</p>");

        let effects = act(&mut state, ArtifactsAction::CopyHtml);
        assert!(effects.contains(&BackendEffect::Native(NativeAction::CopyText(
            "<p>new</p>".into()
        ))));

        let effects = act(&mut state, ArtifactsAction::Save("d".into()));
        let [BackendEffect::Api(command)] = effects.as_slice() else {
            panic!("{effects:?}");
        };
        let ApiCommand::Artifact(ArtifactCommand::Update { artifact_id, body }) = command.as_ref()
        else {
            panic!("{command:?}");
        };
        assert_eq!(artifact_id, "d");
        assert_eq!(body.content.as_deref(), Some("<p>new</p>"));
        assert_eq!(body.summary.as_deref(), Some(SAVE_SUMMARY));
        assert_eq!(body.sync_to_file, Some(true));

        let mut saved = state.artifacts[0].clone();
        saved.version = 3;
        let reply = ArtifactReply::Update(Box::new(UpdateArtifactResponse {
            artifact: saved,
            file_synced: false,
            file_sync_error: None,
        }));
        state.apply_response(command, ApiResponse::Artifact(reply));
        assert!(state.features.artifacts.drafts.is_empty());
        assert_eq!(
            state
                .features
                .shell
                .toasts
                .last()
                .map(|toast| toast.message.as_str()),
            Some("Saved design revision v3")
        );
    }

    #[test]
    fn discarding_puts_the_saved_markup_back() {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready" }));
        act(
            &mut state,
            ArtifactsAction::Edit {
                artifact_id: "d".into(),
                text: "<p>new</p>".into(),
            },
        );
        let effects = act(&mut state, ArtifactsAction::Discard("d".into()));
        assert_eq!(posted(&effects)[0]["html"], "<p>saved</p>");
        assert!(state.features.artifacts.drafts.is_empty());
    }

    #[test]
    fn a_side_chat_branch_shows_in_the_canvas_until_it_is_left() {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready" }));
        let chat = serde_json::from_value(json!({
            "id": "c", "artifact_id": "d", "status": "open", "draft_content": "<p>branch</p>"
        }))
        .unwrap();
        act_document(
            &mut state,
            DocumentAction::SelectSideChat {
                artifact_id: "d".into(),
                chat_id: "c".into(),
            },
        );
        state.upsert_artifact_side_chat(chat);
        let effects = sent(&mut state, None);
        assert_eq!(posted(&effects)[0]["html"], "<p>branch</p>");

        let effects = act_document(&mut state, DocumentAction::ViewBase(true));
        assert!(posted(&effects).iter().any(|m| m["html"] == "<p>saved</p>"));
    }

    fn act_document(state: &mut AppState, action: DocumentAction) -> Vec<BackendEffect> {
        act(state, ArtifactsAction::Document(action))
    }

    #[test]
    fn annotating_opens_the_comments_and_a_clicked_pin_selects_its_comment() {
        let mut state = canvas();
        says(&mut state, json!({ "type": "roger:ready" }));
        act(&mut state, ArtifactsAction::SetAnnotate(true));
        assert!(state.comments_shown("d"));

        let messages = says(&mut state, json!({ "type": "roger:pin-select", "pinId": "a1" }));
        let selected = &state.features.artifacts.documents.selected_comment;
        assert_eq!(selected.as_deref(), Some("a1"));
        assert_eq!(messages.last().unwrap()["selectedPinId"], "a1");
    }

    #[test]
    fn a_video_that_cannot_play_is_remembered() {
        let mut state = canvas();
        let error = json!({ "type": "roger:media", "state": "error" }).to_string();
        assert!(state.artifact_page_message("artifact-video-v", &error));
        assert!(state.features.artifacts.failed_videos.contains("v"));
        assert!(!state.artifact_page_message("plan-mermaid", &error));
    }
}
