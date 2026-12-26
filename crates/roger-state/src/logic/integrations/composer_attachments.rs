use roger_protocol::{AttachedContextItem, Attachment};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The input a new request to Roger is typed in.
pub const LAUNCHER_DRAFT_KEY: &str = "__orch_launcher__";

/// A file in an input. It has no `attachment` until its upload finishes.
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

    /// An already uploaded file, put back in an input.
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

/// Context attached to each input, by draft key. Inputs with nothing attached have no entry.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftContexts(BTreeMap<String, Vec<AttachedContextItem>>);

impl DraftContexts {
    pub fn get(&self, draft_key: &str) -> &[AttachedContextItem] {
        self.0.get(draft_key).map_or(&[], Vec::as_slice)
    }

    /// A newer diff replaces the one attached; anything else already attached stays as it is.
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

    /// Puts items back after a failed send, keeping what was attached meanwhile.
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

/// Files in each input, by draft key. Inputs without files have no entry.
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

    /// The input a file is in now, which can change while the file uploads.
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

    /// Returns the files removed, so the caller can free their previews.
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

    /// Gives the upload back when its file was removed meanwhile, so the caller can delete it.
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

    /// False when the file was removed meanwhile, and the failure needs no notice.
    pub fn fail_upload(&mut self, key: &str, message: &str) -> bool {
        let Some(item) = self.find_mut(key) else {
            return false;
        };
        item.is_uploading = false;
        item.error = Some(message.to_string());
        true
    }

    /// True when the caller should upload the file again.
    pub fn retry_upload(&mut self, key: &str) -> bool {
        let Some(item) = self.find_mut(key).filter(|item| !item.is_uploading) else {
            return false;
        };
        item.is_uploading = true;
        item.error = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(id: &str, title: &str) -> AttachedContextItem {
        let (kind, ref_id) = id.split_once(':').unwrap();
        AttachedContextItem {
            id: id.to_string(),
            kind: kind.to_string(),
            ref_id: ref_id.to_string(),
            title: title.to_string(),
            ..AttachedContextItem::default()
        }
    }

    fn pending(key: &str) -> ComposerAttachment {
        ComposerAttachment::pending(
            key.to_string(),
            "screenshot.png",
            true,
            Some(format!("blob:{key}")),
        )
    }

    fn upload() -> Attachment {
        Attachment {
            id: "a1".to_string(),
            filename: "att-a1.png".to_string(),
            original_name: "pasted-image.png".to_string(),
            is_image: true,
            ..Attachment::default()
        }
    }

    #[test]
    fn context_stays_in_its_own_input() {
        let (first, second) = (
            context("linear:ENG-101", "A"),
            context("linear:ENG-202", "B"),
        );
        let mut drafts = DraftContexts::default();
        assert_eq!(
            drafts.attach("chat-a", first.clone()),
            ContextAttachStatus::Added
        );
        assert!(drafts.get(LAUNCHER_DRAFT_KEY).is_empty());
        assert!(drafts.get("chat-b").is_empty());
        assert_eq!(
            drafts.attach("chat-b", first.clone()),
            ContextAttachStatus::Added
        );
        assert_eq!(
            drafts.attach("chat-a", first.clone()),
            ContextAttachStatus::Duplicate
        );
        drafts.attach(LAUNCHER_DRAFT_KEY, second.clone());
        assert_eq!(drafts.get(LAUNCHER_DRAFT_KEY), [second]);
        drafts.clear(LAUNCHER_DRAFT_KEY);
        assert!(drafts.get(LAUNCHER_DRAFT_KEY).is_empty());
        assert_eq!(drafts.get("chat-a"), std::slice::from_ref(&first));
        assert_eq!(drafts.get("chat-b"), [first]);
    }

    #[test]
    fn a_newer_diff_replaces_the_old_one_in_that_input_only() {
        let mut drafts = DraftContexts::default();
        drafts.attach("chat-a", context("diff:main", "v1"));
        drafts.attach("chat-b", context("diff:main", "v1"));
        assert_eq!(
            drafts.attach("chat-a", context("diff:main", "v2")),
            ContextAttachStatus::Updated
        );
        assert_eq!(drafts.get("chat-a")[0].title, "v2");
        assert_eq!(drafts.get("chat-b")[0].title, "v1");
    }

    #[test]
    fn upserting_and_restoring_touch_one_input() {
        let second = context("side_chat:sc-1", "v2");
        let extra = context("slack:C1", "");
        let mut drafts = DraftContexts::default();
        drafts.upsert("chat-a", context("side_chat:sc-1", "v1"));
        drafts.upsert("chat-a", second.clone());
        assert_eq!(drafts.get("chat-a"), std::slice::from_ref(&second));
        assert!(drafts.get(LAUNCHER_DRAFT_KEY).is_empty());
        drafts.restore("chat-a", vec![second.clone(), extra.clone()]);
        assert_eq!(drafts.get("chat-a"), [second.clone(), extra]);
        drafts.remove("chat-a", "slack:C1");
        assert_eq!(drafts.get("chat-a"), [second]);
        drafts.remove("chat-a", "side_chat:sc-1");
        assert_eq!(drafts, DraftContexts::default());
    }

    #[test]
    fn an_upload_finishes_in_the_input_it_started_in() {
        let mut drafts = DraftAttachments::default();
        drafts.add("chat-a", vec![pending("att-a")]);
        drafts.add("chat-b", vec![pending("att-b")]);
        assert!(drafts.get(LAUNCHER_DRAFT_KEY).is_empty());
        assert_eq!(drafts.finish_upload("att-a", upload()), None);
        let item = &drafts.get("chat-a")[0];
        assert!(!item.is_uploading);
        assert_eq!(item.name, "pasted-image.png");
        assert_eq!(item.attachment, Some(upload()));
        assert!(drafts.get("chat-b")[0].is_uploading);

        assert!(drafts.clear(LAUNCHER_DRAFT_KEY).is_empty());
        let removed = drafts.remove("chat-a", &["att-a"]);
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].preview_url.as_deref(), Some("blob:att-a"));
        assert!(drafts.get("chat-a").is_empty());
        assert_eq!(drafts.get("chat-b"), [pending("att-b")]);
    }

    #[test]
    fn an_uploaded_file_can_go_back_ready_to_send() {
        let restored = ComposerAttachment::uploaded(upload());
        assert_eq!(restored.name, "pasted-image.png");
        assert!(restored.is_image);
        assert!(!restored.is_uploading);
        assert_eq!(restored.attachment, Some(upload()));
        let other = ComposerAttachment::uploaded(Attachment {
            id: "a2".to_string(),
            ..upload()
        });
        assert_ne!(other.key, restored.key);
    }

    #[test]
    fn a_file_still_uploading_is_found_where_it_moved_to() {
        let mut drafts = DraftAttachments::default();
        drafts.add("old", vec![pending("k1")]);
        drafts.add("next", vec![pending("k2")]);
        drafts.move_all("old", "next");
        assert!(drafts.get("old").is_empty());
        assert_eq!(drafts.get("next"), [pending("k2"), pending("k1")]);
        assert_eq!(drafts.find_draft_key("k1"), Some("next"));
        assert_eq!(drafts.find_draft_key("removed"), None);
    }

    #[test]
    fn moving_from_an_empty_input_changes_nothing() {
        let mut drafts = DraftAttachments::default();
        drafts.add("next", vec![pending("k1")]);
        let before = drafts.clone();
        drafts.move_all("old", "next");
        assert_eq!(drafts, before);
    }

    #[test]
    fn only_uploaded_files_are_ready_and_same_names_stay_apart() {
        let items = [pending("k1"), ComposerAttachment::uploaded(upload())];
        assert_eq!(ready_attachments(&items), [&upload()]);
        let other = Attachment {
            filename: "att-a2.png".to_string(),
            ..upload()
        };
        assert_eq!(
            format_files_line(&[&upload(), &other]),
            "Files: pasted-image.png (att-a1.png), pasted-image.png (att-a2.png)"
        );
        assert_eq!(format_files_line(&[]), "");
    }

    #[test]
    fn a_removed_file_gives_its_upload_back() {
        let mut drafts = DraftAttachments::default();
        assert_eq!(drafts.finish_upload("gone", upload()), Some(upload()));
        assert!(!drafts.fail_upload("gone", "Upload failed"));
        assert!(!drafts.retry_upload("gone"));
    }

    #[test]
    fn a_failed_upload_can_be_retried_once_at_a_time() {
        let mut drafts = DraftAttachments::default();
        drafts.add("chat", vec![pending("k1")]);
        assert!(!drafts.retry_upload("k1"));
        assert!(drafts.fail_upload("k1", "Upload failed"));
        assert_eq!(
            drafts.get("chat")[0].error.as_deref(),
            Some("Upload failed")
        );
        assert!(drafts.retry_upload("k1"));
        assert_eq!(drafts.get("chat"), [pending("k1")]);
    }
}
