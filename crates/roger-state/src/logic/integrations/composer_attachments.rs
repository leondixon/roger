use roger_protocol::{AttachedContextItem, Attachment};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LAUNCHER_DRAFT_KEY: &str = "__orch_launcher__";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ComposerAttachment {
    pub key: String,
    pub name: String,
    pub is_image: bool,
    pub preview_url: Option<String>,
    pub is_uploading: bool,
    pub attachment: Option<Attachment>,
    pub error: Option<String>,
}

impl ComposerAttachment {
    pub fn pending(key: String, name: &str, is_image: bool, preview_url: Option<String>) -> Self {
        let name = if name.is_empty() { "attachment" } else { name };
        Self {
            key,
            name: name.to_string(),
            is_image,
            preview_url,
            is_uploading: true,
            ..Self::default()
        }
    }

    pub fn uploaded(attachment: Attachment) -> Self {
        let name = if attachment.original_name.is_empty() {
            &attachment.filename
        } else {
            &attachment.original_name
        };
        Self {
            key: format!("att-{}", attachment.id),
            name: name.clone(),
            is_image: attachment.is_image,
            attachment: Some(attachment),
            ..Self::default()
        }
    }
}

pub fn plan_note_draft_key(decision_id: &str) -> String {
    format!("orch-dec:{decision_id}")
}

pub fn plan_question_draft_key(decision_id: &str, question_id: &str) -> String {
    format!("orch-dec:{decision_id}:{question_id}")
}

pub fn ready_attachments(items: &[ComposerAttachment]) -> Vec<&Attachment> {
    items
        .iter()
        .filter_map(|item| item.attachment.as_ref())
        .collect()
}

pub fn format_files_line(attachments: &[&Attachment]) -> String {
    if attachments.is_empty() {
        return String::new();
    }
    // why: pasted images share a name, so only the stored name tells them apart.
    let names: Vec<String> = attachments
        .iter()
        .map(|a| format!("{} ({})", a.original_name, a.filename))
        .collect();
    format!("Files: {}", names.join(", "))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextAttachStatus {
    Added,
    Updated,
    Duplicate,
}

fn is_same_context(a: &AttachedContextItem, b: &AttachedContextItem) -> bool {
    a.id == b.id || (a.kind == b.kind && a.ref_id == b.ref_id)
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftContexts(BTreeMap<String, Vec<AttachedContextItem>>);

impl DraftContexts {
    pub fn get(&self, draft_key: &str) -> &[AttachedContextItem] {
        self.0.get(draft_key).map_or(&[], Vec::as_slice)
    }

    pub fn attach(&mut self, draft_key: &str, item: AttachedContextItem) -> ContextAttachStatus {
        let items = self.0.entry(draft_key.to_string()).or_default();
        match items.iter_mut().find(|known| is_same_context(known, &item)) {
            Some(known) if item.kind == "diff" => {
                *known = item;
                ContextAttachStatus::Updated
            }
            Some(_) => ContextAttachStatus::Duplicate,
            None => {
                items.push(item);
                ContextAttachStatus::Added
            }
        }
    }

    pub fn upsert(&mut self, draft_key: &str, item: AttachedContextItem) {
        let id = item.id.clone();
        self.upsert_where(draft_key, item, |known| known.id == id);
    }

    pub fn upsert_where(
        &mut self,
        draft_key: &str,
        item: AttachedContextItem,
        replaces: impl Fn(&AttachedContextItem) -> bool,
    ) {
        let items = self.0.entry(draft_key.to_string()).or_default();
        items.retain(|known| !replaces(known));
        items.push(item);
    }

    pub fn remove(&mut self, draft_key: &str, id: &str) {
        if let Some(items) = self.0.get_mut(draft_key) {
            items.retain(|item| item.id != id);
            if items.is_empty() {
                self.0.remove(draft_key);
            }
        }
    }

    pub fn clear(&mut self, draft_key: &str) {
        self.0.remove(draft_key);
    }

    pub fn restore(&mut self, draft_key: &str, items: Vec<AttachedContextItem>) {
        if items.is_empty() {
            return;
        }
        let current = self.0.entry(draft_key.to_string()).or_default();
        for item in items {
            if !current.iter().any(|known| is_same_context(known, &item)) {
                current.push(item);
            }
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftAttachments(BTreeMap<String, Vec<ComposerAttachment>>);

impl DraftAttachments {
    pub fn get(&self, draft_key: &str) -> &[ComposerAttachment] {
        self.0.get(draft_key).map_or(&[], Vec::as_slice)
    }

    pub fn add(&mut self, draft_key: &str, items: Vec<ComposerAttachment>) {
        if !items.is_empty() {
            self.0
                .entry(draft_key.to_string())
                .or_default()
                .extend(items);
        }
    }

    /// why: a file can move to another input while it uploads.
    pub fn find_draft_key(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(_, items)| items.iter().any(|item| item.key == key))
            .map(|(draft_key, _)| draft_key.as_str())
    }

    pub fn move_all(&mut self, from: &str, to: &str) {
        let moved = self.clear(from);
        self.add(to, moved);
    }

    pub fn clear(&mut self, draft_key: &str) -> Vec<ComposerAttachment> {
        self.0.remove(draft_key).unwrap_or_default()
    }

    /// why: the caller has to free the previews of the removed files.
    pub fn remove(&mut self, draft_key: &str, keys: &[&str]) -> Vec<ComposerAttachment> {
        let (removed, kept): (Vec<_>, Vec<_>) = self
            .clear(draft_key)
            .into_iter()
            .partition(|item| keys.contains(&item.key.as_str()));
        self.add(draft_key, kept);
        removed
    }

    fn find_mut(&mut self, key: &str) -> Option<&mut ComposerAttachment> {
        self.0.values_mut().flatten().find(|item| item.key == key)
    }

    /// why: hands the upload back if its file was removed meanwhile, so the caller can delete it.
    pub fn finish_upload(&mut self, key: &str, uploaded: Attachment) -> Option<Attachment> {
        let Some(item) = self.find_mut(key) else {
            return Some(uploaded);
        };
        if !uploaded.original_name.is_empty() {
            item.name.clone_from(&uploaded.original_name);
        }
        item.is_image = uploaded.is_image;
        item.is_uploading = false;
        item.attachment = Some(uploaded);
        None
    }

    /// why: false means the file was removed meanwhile, so the failure needs no notice.
    pub fn fail_upload(&mut self, key: &str, message: &str) -> bool {
        let Some(item) = self.find_mut(key) else {
            return false;
        };
        item.is_uploading = false;
        item.error = Some(message.to_string());
        true
    }

    pub fn retry_upload(&mut self, key: &str) -> bool {
        let Some(item) = self.find_mut(key).filter(|item| !item.is_uploading) else {
            return false;
        };
        item.is_uploading = true;
        item.error = None;
        true
    }
}
