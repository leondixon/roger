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
