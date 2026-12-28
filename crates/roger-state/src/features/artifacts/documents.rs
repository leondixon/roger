use crate::features::artifacts::design;
use crate::logic::threads::design_canvas::is_design_kind;
use crate::client::ApiError;
use crate::features::artifacts::ArtifactsState;
use crate::logic::integrations::file_viewer::{
    json_extension_for_artifact, parse_json_for_viewer, JsonView,
};
use crate::logic::plan::artifact_side_chats::{
    next_artifact_side_chat_after_discard, open_artifact_side_chats,
    resolved_artifact_side_chats, side_chats_for_artifact,
};
use crate::logic::plan::plan_diff::{diff_plan_documents, PlanDiff};
use crate::logic::threads::artifact_save::{
    artifact_save_filename_with_text, artifact_save_source, can_open_artifact_file,
    normalize_local_file_path,
};
use crate::logic::threads::design_canvas::{annotation_files, annotations_prompt};
use crate::logic::threads::video::is_video_artifact;
use crate::{AppState, BackendEffect};
use roger_core::{
    ArtifactsAction, CommentFilter, DocMode, DocumentAction, InspectorTab, NativeAction, UiAction,
    UiCommand,
};
use roger_protocol::{
    artifact_download_path, ApiCommand, ApplyArtifactSideChatBody, ArtifactCommand, ArtifactReply,
    CreateAnnotationBody, CreateArtifactSideChatBody, OrchArtifact, OrchArtifactAnnotation,
    OrchArtifactSideChat, OrchSideChatQuote, PatchSideChatModelBody, ReviewCommand,
    SendTaskMessageBody, StreamCommand, StreamSideChatBody, StreamTarget, TaskCommand,
    TaskFileResponse, UpdateAnnotationBody, UpdateArtifactBody,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

const MAX_SAVED_CHARS: usize = 512_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Conflict {
    NewVersion(i64),
    FileChanged(String),
    Unverified(String),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Base {
    pub version: i64,
    text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PassageQuote {
    pub artifact_id: String,
    pub quote: String,
    pub heading: Option<String>,
}

#[derive(Debug)]
pub struct Comparison {
    pub artifact_id: String,
    pub version: i64,
    pub by_user: bool,
    pub previous_lines: Vec<String>,
    pub current_lines: Vec<String>,
    pub diff: Option<PlanDiff>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SentComments {
    artifact_id: String,
    ids: Vec<String>,
    content: String,
}

#[derive(Debug, Clone)]
struct CachedJson {
    source_len: usize,
    head: [u8; 64],
    tail: [u8; 64],
    view: Arc<JsonView>,
}

fn json_fingerprint(source: &str) -> (usize, [u8; 64], [u8; 64]) {
    let bytes = source.as_bytes();
    let mut head = [0u8; 64];
    let mut tail = [0u8; 64];
    let head_len = bytes.len().min(64);
    head[..head_len].copy_from_slice(&bytes[..head_len]);
    let tail_start = bytes.len().saturating_sub(64);
    let tail_len = bytes.len() - tail_start;
    tail[..tail_len].copy_from_slice(&bytes[tail_start..]);
    (bytes.len(), head, tail)
}

impl CachedJson {
    fn new(source: &str, view: JsonView) -> Self {
        let (source_len, head, tail) = json_fingerprint(source);
        Self {
            source_len,
            head,
            tail,
            view: Arc::new(view),
        }
    }

    fn matches(&self, source: &str) -> bool {
        let (source_len, head, tail) = json_fingerprint(source);
        self.source_len == source_len && self.head == head && self.tail == tail
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DocumentState {
    pub(crate) modes: HashMap<String, DocMode>,
    bases: HashMap<String, Base>,
    conflicts: HashMap<String, Conflict>,
    checking: Option<String>,
    pub saving: Option<String>,
    #[serde(skip)]
    compare: Option<Arc<Comparison>>,
    #[serde(skip)]
    json_cache: HashMap<String, CachedJson>,
    pub restoring: bool,
    pub(crate) comments_toggled: HashMap<String, bool>,
    pub selected_comment: Option<String>,
    pub comment_filter: CommentFilter,
    pub quote: Option<PassageQuote>,
    pub editing_comment: Option<String>,
    adding_comment: Option<String>,
    sent_comments: Option<SentComments>,
    sent_side_chat_prompt: Option<String>,
    pub(crate) side_chat: HashMap<String, String>,
    pub(crate) history_open: HashMap<String, bool>,
    resolve_prompt_for: Option<String>,
    pub quotes: HashMap<String, Vec<OrchSideChatQuote>>,
    pub view_base: bool,
}

impl DocumentState {
    pub(crate) fn clear_json_cache(&mut self) {
        self.json_cache.clear();
    }

    pub fn mode(&self, artifact_id: &str) -> DocMode {
        self.modes.get(artifact_id).copied().unwrap_or_default()
    }

    pub fn explicit_mode(&self, artifact_id: &str) -> Option<DocMode> {
        self.modes.get(artifact_id).copied()
    }

    pub fn comparison(&self, artifact_id: &str) -> Option<&Comparison> {
        let compare = self.compare.as_deref()?;
        (compare.artifact_id == artifact_id).then_some(compare)
    }

    pub fn is_saving(&self, artifact_id: &str) -> bool {
        let id = Some(artifact_id);
        self.saving.as_deref() == id || self.checking.as_deref() == id
    }
}

impl ArtifactsState {
    pub(crate) fn trim_documents_for_view(&mut self) {
        for base in self.documents.bases.values_mut() {
            base.text = String::new();
        }
        for revision in self.revisions.values_mut().flatten() {
            revision.content = None;
        }
    }
}

pub fn note_draft_key(artifact_id: &str) -> String {
    format!("ann-note:{artifact_id}")
}

pub fn note_input_id(artifact_id: &str) -> String {
    format!("ann-note-{artifact_id}")
}

pub const COMMENT_EDIT_FIELD: &str = "ann-edit";

pub fn comment_edit_draft(annotation_id: &str) -> String {
    format!("ann-edit:{annotation_id}")
}

pub fn quote_draft_key(artifact_id: &str) -> String {
    format!("ann-quote:{artifact_id}")
}

pub fn quote_input_id(artifact_id: &str) -> String {
    format!("ann-quote-{artifact_id}")
}

fn without_link_targets(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("](") {
        let Some((_, tail)) = after.split_once(')') else {
            break;
        };
        match before.rsplit_once('[') {
            Some((lead, name)) => {
                out.push_str(lead.strip_suffix('!').unwrap_or(lead));
                out.push_str(name);
            }
            None => out.push_str(before),
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

fn nearest_heading(source: &str, passage: &str) -> Option<String> {
    let plain = |text: &str| without_link_targets(text).replace(['*', '`', '_', '~'], "");
    let wanted = plain(passage.trim().lines().next()?.trim());
    let mut heading = None;
    let mut in_code = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
        }
        let title = trimmed.trim_start_matches('#');
        if !in_code && title.len() < trimmed.len() && title.starts_with(' ') {
            heading = Some(plain(title.trim()));
        }
        if plain(line).contains(&wanted) {
            return heading;
        }
    }
    None
}

fn same_text(a: &str, b: &str) -> bool {
    let tidy = |text: &str| text.replace("\r\n", "\n").trim_end().to_string();
    tidy(a) == tidy(b)
}

const DIAGRAM_HEADERS: [&str; 30] = [
    "graph",
    "flowchart",
    "flowchart-elk",
    "sequenceDiagram",
    "classDiagram",
    "classDiagram-v2",
    "stateDiagram",
    "stateDiagram-v2",
    "erDiagram",
    "journey",
    "gantt",
    "pie",
    "quadrantChart",
    "requirement",
    "requirementDiagram",
    "gitGraph",
    "C4Context",
    "C4Container",
    "C4Component",
    "C4Dynamic",
    "C4Deployment",
    "mindmap",
    "timeline",
    "zenuml",
    "kanban",
    "info",
    "sankey",
    "xychart",
    "block",
    "packet",
];

const BETA_HEADERS: [&str; 3] = ["architecture", "radar", "treemap"];

fn after_diagram_preamble(source: &str) -> &str {
    let mut rest = source;
    loop {
        let before = rest.len();
        rest = rest.trim_start();
        if let Some(matter) = rest.strip_prefix("---") {
            let closed = matter
                .trim_start_matches([' ', '\t', '\r'])
                .starts_with('\n');
            if let Some(end) = closed.then(|| matter.find("\n---")).flatten() {
                rest = &matter[end + 4..];
            }
        }
        if let Some(directive) = rest.strip_prefix("%%{") {
            if let Some(end) = directive.find("}%%") {
                rest = &directive[end + 3..];
            }
        } else if rest.starts_with("%%") {
            rest = &rest[rest.find('\n').unwrap_or(rest.len())..];
        }
        if rest.len() == before {
            return rest;
        }
    }
}

fn is_diagram_header(body: &str) -> bool {
    let end = body
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-')
        .unwrap_or(body.len());
    let word = &body[..end];
    let plain = word.strip_suffix("-beta").unwrap_or(word);
    DIAGRAM_HEADERS.contains(&word)
        || BETA_HEADERS.contains(&plain)
        || matches!(plain, "sankey" | "xychart" | "block" | "packet")
}

fn is_markdown_line(line: &str) -> bool {
    if line.starts_with("```") {
        return true;
    }
    let heading = line.trim_start_matches('#');
    if (1..=6).contains(&(line.len() - heading.len())) {
        return heading.starts_with([' ', '\t']) && !heading.trim().is_empty();
    }
    let cell = line.strip_prefix('|').unwrap_or(line);
    let cell = cell.trim_start_matches([' ', '\t']);
    let cell = cell.strip_prefix(':').unwrap_or(cell);
    let after = cell.trim_start_matches('-');
    let ruled = cell.len() - after.len() >= 3;
    let after = after.strip_prefix(':').unwrap_or(after);
    ruled && after.trim_start_matches([' ', '\t']).starts_with('|')
}

pub fn is_markdown_document(source: &str) -> bool {
    let body = after_diagram_preamble(source);
    !is_diagram_header(body) && body.lines().any(is_markdown_line)
}

fn file_path(artifact: &OrchArtifact) -> Option<String> {
    if artifact.kind == "url" && !is_video_artifact(artifact) {
        return None;
    }
    let path = artifact.path.as_deref()?;
    normalize_local_file_path(path).map(|path| path.into_owned())
}

impl AppState {
    fn artifact(&self, artifact_id: &str) -> Option<&OrchArtifact> {
        self.artifacts.iter().find(|a| a.id == artifact_id)
    }

    pub fn is_artifact_truncated(&self, artifact_id: &str) -> bool {
        let recorded = self
            .artifact(artifact_id)
            .and_then(|a| a.content.as_deref())
            .is_some_and(|content| !content.is_empty());
        !recorded
            && self
                .features
                .artifacts
                .contents
                .get(artifact_id)
                .is_some_and(|file| file.truncated)
    }

    pub fn is_artifact_dirty(&self, artifact_id: &str) -> bool {
        self.features.artifacts.drafts.contains_key(artifact_id)
    }

    pub fn is_json_artifact(&self, artifact: &OrchArtifact) -> bool {
        if json_extension_for_artifact(artifact, None).is_some() {
            return true;
        }
        let Some(source) = self
            .side_chat_draft(&artifact.id)
            .or_else(|| self.document_text(&artifact.id))
        else {
            return false;
        };
        if let Some(cached) = self.features.artifacts.documents.json_cache.get(&artifact.id) {
            if cached.matches(source) {
                return true;
            }
        }
        json_extension_for_artifact(artifact, Some(source)).is_some()
    }

    pub fn artifact_json_view<'a>(
        &'a self,
        artifact: &OrchArtifact,
        source: &str,
    ) -> Option<Cow<'a, JsonView>> {
        if let Some(cached) = self.features.artifacts.documents.json_cache.get(&artifact.id) {
            if cached.matches(source) {
                return Some(Cow::Borrowed(cached.view.as_ref()));
            }
        }
        let ext = json_extension_for_artifact(artifact, Some(source))?;
        Some(Cow::Owned(parse_json_for_viewer(source, Some(ext))))
    }

    pub(crate) fn sync_artifact_json(&mut self, artifact_id: &str) {
        let Some(artifact) = self.artifact(artifact_id).cloned() else {
            self.features
                .artifacts
                .documents
                .json_cache
                .remove(artifact_id);
            return;
        };
        let Some(source) = self
            .side_chat_draft(artifact_id)
            .or_else(|| self.document_text(artifact_id))
            .map(str::to_string)
        else {
            self.features
                .artifacts
                .documents
                .json_cache
                .remove(artifact_id);
            return;
        };
        if let Some(cached) = self.features.artifacts.documents.json_cache.get(artifact_id) {
            if cached.matches(&source) {
                return;
            }
        }
        if let Some(ext) = json_extension_for_artifact(&artifact, Some(&source)) {
            let view = parse_json_for_viewer(&source, Some(ext));
            let cache = &mut self.features.artifacts.documents.json_cache;
            if cache.len() >= 4 && !cache.contains_key(artifact_id) {
                cache.clear();
            }
            cache.insert(artifact_id.to_string(), CachedJson::new(&source, view));
        } else {
            self.features
                .artifacts
                .documents
                .json_cache
                .remove(artifact_id);
        }
    }

    pub fn is_markdown_artifact(&self, artifact_id: &str) -> bool {
        let Some(artifact) = self.artifact(artifact_id) else {
            return false;
        };
        match artifact.kind.as_str() {
            "spec" | "doc" => !self.is_json_artifact(artifact),
            "mermaid" => self
                .document_text(artifact_id)
                .is_some_and(is_markdown_document),
            _ => false,
        }
    }

    pub fn is_diagram_artifact(&self, artifact_id: &str) -> bool {
        let artifact = self.artifact(artifact_id);
        artifact.is_some_and(|a| a.kind == "mermaid") && !self.is_markdown_artifact(artifact_id)
    }

    fn compare_with(&mut self, artifact_id: &str, version: i64) {
        let revisions = self.features.artifacts.revisions.get(artifact_id);
        let revision = revisions.and_then(|all| all.iter().find(|r| r.version == version));
        let comparison = revision.and_then(|revision| {
            let artifact = self.artifact(artifact_id)?;
            let current = self.document_text(artifact_id)?;
            let diff = self.is_markdown_artifact(artifact_id).then(|| {
                diff_plan_documents(revision.content.as_deref(), current, Some(&artifact.title))
            });
            let lines = |text: &str| match diff {
                Some(_) => Vec::new(),
                None => text.split('\n').map(str::to_string).collect(),
            };
            Some(Comparison {
                artifact_id: artifact_id.to_string(),
                version,
                by_user: revision.author == "user",
                previous_lines: lines(revision.content.as_deref().unwrap_or_default()),
                current_lines: lines(current),
                diff,
            })
        });
        self.features.artifacts.documents.compare = comparison.map(Arc::new);
    }

    pub fn document_text(&self, artifact_id: &str) -> Option<&str> {
        let draft = self.features.artifacts.drafts.get(artifact_id);
        draft
            .map(String::as_str)
            .or_else(|| self.artifact_text(artifact_id))
    }

    pub fn document_conflict(&self, artifact_id: &str) -> Option<Conflict> {
        let documents = &self.features.artifacts.documents;
        if let Some(conflict) = documents.conflicts.get(artifact_id) {
            return Some(conflict.clone());
        }
        let base = documents.bases.get(artifact_id)?;
        let version = self.artifact(artifact_id)?.version;
        (self.is_artifact_dirty(artifact_id) && version != base.version)
            .then_some(Conflict::NewVersion(version))
    }

    pub fn is_adding_comment(&self, artifact_id: &str) -> bool {
        let adding = &self.features.artifacts.documents.adding_comment;
        adding.as_deref() == Some(artifact_id)
    }

    pub fn is_sending_comments(&self, artifact_id: &str) -> bool {
        let sent = &self.features.artifacts.documents.sent_comments;
        sent.as_ref()
            .is_some_and(|sent| sent.artifact_id == artifact_id)
    }

    pub fn comments_of(&self, artifact_id: &str) -> &[OrchArtifactAnnotation] {
        let annotations = &self.features.artifacts.annotations;
        annotations.get(artifact_id).map_or(&[], Vec::as_slice)
    }

    pub fn open_comment_count(&self, artifact_id: &str) -> usize {
        let comments = self.comments_of(artifact_id);
        comments.iter().filter(|c| c.status == "open").count()
    }

    pub fn is_document_artifact(&self, artifact: &OrchArtifact) -> bool {
        !is_design_kind(&artifact.kind)
            && !matches!(
                artifact.kind.as_str(),
                "image" | "url" | "test_results" | "mermaid" | "script"
            )
            && !is_video_artifact(artifact)
    }

    pub fn comments_shown(&self, artifact_id: &str) -> bool {
        let documents = &self.features.artifacts.documents;
        match documents.comments_toggled.get(artifact_id) {
            Some(shown) => *shown,
            None => {
                !self
                    .artifact(artifact_id)
                    .is_some_and(|artifact| self.is_document_artifact(artifact))
                    && !documents.side_chat.contains_key(artifact_id)
                    && self.open_comment_count(artifact_id) > 0
            }
        }
    }

    pub fn artifact_side_chats(&self, artifact_id: &str) -> Vec<&OrchArtifactSideChat> {
        side_chats_for_artifact(&self.features.chats.artifact_side_chats, artifact_id)
    }

    pub fn open_artifact_side_chats(&self, artifact_id: &str) -> Vec<&OrchArtifactSideChat> {
        open_artifact_side_chats(&self.features.chats.artifact_side_chats, artifact_id)
    }

    pub fn resolved_artifact_side_chats(&self, artifact_id: &str) -> Vec<&OrchArtifactSideChat> {
        resolved_artifact_side_chats(&self.features.chats.artifact_side_chats, artifact_id)
    }

    pub fn is_annotation_history_open(&self, artifact_id: &str) -> bool {
        self.features
            .artifacts
            .documents
            .history_open
            .get(artifact_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn show_resolve_card_for(&self, chat_id: &str) -> bool {
        self.features
            .artifacts
            .documents
            .resolve_prompt_for
            .as_deref()
            == Some(chat_id)
    }

    pub fn shown_side_chat(&self, artifact_id: &str) -> Option<&OrchArtifactSideChat> {
        let chat_id = self
            .features
            .artifacts
            .documents
            .side_chat
            .get(artifact_id)?;
        let chats = &self.features.chats.artifact_side_chats;
        chats.iter().find(|chat| chat.id == *chat_id)
    }

    pub fn side_chat_draft(&self, artifact_id: &str) -> Option<&str> {
        if self.features.artifacts.documents.view_base {
            return None;
        }
        if self
            .artifact(artifact_id)
            .is_some_and(|artifact| self.is_document_artifact(artifact))
        {
            return None;
        }
        let chat = self.shown_side_chat(artifact_id)?;
        if chat.status != "open" {
            return None;
        }
        chat.draft_content.as_deref()
    }

    pub(crate) fn load_document(&mut self, artifact_id: &str) {
        let artifact_id = artifact_id.to_string();
        self.sync_artifact_json(&artifact_id);
        self.enqueue(ArtifactCommand::Revisions {
            artifact_id: artifact_id.clone(),
        });
        self.enqueue(ArtifactCommand::ListSideChats {
            artifact_id: artifact_id.clone(),
        });
        let has_file = self.artifact(&artifact_id).and_then(file_path).is_some();
        if has_file && !self.features.artifacts.contents.contains_key(&artifact_id) {
            self.enqueue(ArtifactCommand::Content { artifact_id });
        }
    }

    pub(crate) fn document_changed(&mut self, artifact_id: &str) {
        self.sync_artifact_json(artifact_id);
        if self.features.artifacts.open.as_deref() != Some(artifact_id) {
            return;
        }
        let compared = self.features.artifacts.documents.comparison(artifact_id);
        if let Some(version) = compared.map(|compare| compare.version) {
            self.compare_with(artifact_id, version);
        }
        self.enqueue(ArtifactCommand::Revisions {
            artifact_id: artifact_id.to_string(),
        });
        if self.artifact_text(artifact_id).is_none() {
            self.enqueue(ArtifactCommand::Content {
                artifact_id: artifact_id.to_string(),
            });
        }
    }

    pub(crate) fn edit_document(&mut self, artifact_id: String, text: String) {
        if self.is_artifact_truncated(&artifact_id) {
            return;
        }
        let version = self.artifact(&artifact_id).map_or(0, |a| a.version);
        let saved = self.artifact_text(&artifact_id).unwrap_or_default();
        let artifacts = &self.features.artifacts;
        let known = artifacts.documents.bases.get(&artifact_id);
        let base = known
            .filter(|_| artifacts.drafts.contains_key(&artifact_id))
            .cloned()
            .unwrap_or_else(|| Base {
                version,
                text: saved.to_string(),
            });
        if text == base.text && base.version == version {
            self.forget_draft(&artifact_id);
            return;
        }
        let artifacts = &mut self.features.artifacts;
        artifacts.documents.bases.insert(artifact_id.clone(), base);
        artifacts.drafts.insert(artifact_id.clone(), text);
        self.sync_artifact_json(&artifact_id);
    }

    fn forget_draft(&mut self, artifact_id: &str) {
        let artifacts = &mut self.features.artifacts;
        artifacts.drafts.remove(artifact_id);
        artifacts.documents.bases.remove(artifact_id);
        artifacts.documents.conflicts.remove(artifact_id);
        self.sync_artifact_json(artifact_id);
    }

    pub(crate) fn discard_draft(&mut self, artifact_id: &str) -> Option<BackendEffect> {
        self.forget_draft(artifact_id);
        if self.artifact_text(artifact_id).is_some() {
            return None;
        }
        self.request(ArtifactCommand::Content {
            artifact_id: artifact_id.to_string(),
        })
    }

    pub(crate) fn save_document(&mut self, artifact_id: &str) -> Option<BackendEffect> {
        let draft = self.features.artifacts.drafts.get(artifact_id)?;
        if draft.chars().count() > MAX_SAVED_CHARS {
            self.set_error_toast_no_autofix(
                "Not saved: the document is over the 512,000 character limit",
            );
            return None;
        }
        if self.features.artifacts.documents.is_saving(artifact_id)
            || self.block_if_read_only("save the artifact")
        {
            return None;
        }
        let artifact = self.artifact(artifact_id)?;
        let version = artifact.version;
        let file = file_path(artifact).map(|path| (artifact.task_id.clone(), path));
        let documents = &mut self.features.artifacts.documents;
        let based_on = documents.bases.get(artifact_id).map(|base| base.version);
        if based_on.is_some_and(|base| base != version) {
            let conflict = Conflict::NewVersion(version);
            documents
                .conflicts
                .insert(artifact_id.to_string(), conflict);
            return None;
        }
        documents.conflicts.remove(artifact_id);
        let Some((task_id, path)) = file else {
            return self.send_document(artifact_id);
        };
        let read = ReviewCommand::ReadFile { task_id, path };
        documents.checking = Some(artifact_id.to_string());
        let effect = self.request(read.clone());
        if effect.is_none() && !self.requests.is_loading(&read.into()) {
            self.features.artifacts.documents.checking = None;
            self.set_info_toast("Connect to Roger to save");
        }
        effect
    }

    fn send_document(&mut self, artifact_id: &str) -> Option<BackendEffect> {
        let content = self.features.artifacts.drafts.get(artifact_id)?.clone();
        let kind = self.artifact(artifact_id)?.kind.clone();
        let effect = self.request(ArtifactCommand::Update {
            artifact_id: artifact_id.to_string(),
            body: UpdateArtifactBody {
                content: Some(content),
                summary: Some(if is_design_kind(&kind) {
                    design::SAVE_SUMMARY.into()
                } else {
                    format!("Edited {kind}")
                }),
                sync_to_file: Some(true),
                ..Default::default()
            },
        });
        if effect.is_some() {
            self.features.artifacts.documents.saving = Some(artifact_id.to_string());
        } else {
            self.set_info_toast("Connect to Roger to save");
        }
        effect
    }

    fn checked_artifact(&self, task_id: &str, path: &str) -> Option<String> {
        let id = self.features.artifacts.documents.checking.as_deref()?;
        let artifact = self.artifact(id)?;
        let matches = artifact.task_id == task_id && file_path(artifact).as_deref() == Some(path);
        matches.then(|| id.to_string())
    }

    pub(crate) fn document_file_read(
        &mut self,
        task_id: &str,
        path: &str,
        file: &TaskFileResponse,
    ) {
        let Some(id) = self.checked_artifact(task_id, path) else {
            return;
        };
        self.features.artifacts.documents.checking = None;
        let conflict = match file.content.as_deref() {
            _ if file.truncated => Conflict::Unverified("the file is too large to compare".into()),
            None => Conflict::Unverified("the file could not be read as text".into()),
            Some(disk) => {
                let base = self.features.artifacts.documents.bases.get(&id);
                let draft = self.features.artifacts.drafts.get(&id);
                let unchanged = base.is_some_and(|base| same_text(disk, &base.text))
                    || draft.is_some_and(|draft| same_text(disk, draft));
                if unchanged {
                    let save = self.send_document(&id);
                    self.pending_effects.extend(save);
                    return;
                }
                Conflict::FileChanged(disk.to_string())
            }
        };
        self.features
            .artifacts
            .documents
            .conflicts
            .insert(id, conflict);
    }

    pub(crate) fn document_command_failed(
        &mut self,
        command: &ApiCommand,
        error: &ApiError,
    ) -> bool {
        use ApiCommand as A;
        match command {
            A::Review(ReviewCommand::ReadFile { task_id, path }) => {
                let Some(id) = self.checked_artifact(task_id, path) else {
                    return false;
                };
                let documents = &mut self.features.artifacts.documents;
                documents.checking = None;
                if error.status == Some(404) {
                    let save = self.send_document(&id);
                    self.pending_effects.extend(save);
                } else {
                    let conflict = Conflict::Unverified(error.message.clone());
                    documents.conflicts.insert(id, conflict);
                }
                true
            }
            A::Artifact(ArtifactCommand::Update { artifact_id, .. }) => {
                let documents = &mut self.features.artifacts.documents;
                if documents.saving.as_ref() == Some(artifact_id) {
                    documents.saving = None;
                }
                false
            }
            A::Artifact(ArtifactCommand::RestoreRevision { .. }) => {
                self.features.artifacts.documents.restoring = false;
                false
            }
            A::Artifact(ArtifactCommand::CreateAnnotation { artifact_id, body }) => {
                self.features.artifacts.documents.adding_comment = None;
                let field = match &body.quote {
                    Some(quote) => {
                        self.features.artifacts.documents.quote = Some(PassageQuote {
                            artifact_id: artifact_id.clone(),
                            quote: quote.clone(),
                            heading: body.heading.clone(),
                        });
                        quote_input_id(artifact_id)
                    }
                    None => note_input_id(artifact_id),
                };
                let fields = &mut self.features.shell.fields;
                if fields.get(&field).is_none_or(|text| text.trim().is_empty()) {
                    fields.insert(field, body.body.clone());
                }
                false
            }
            A::Task(TaskCommand::Send { body, .. }) => {
                let documents = &mut self.features.artifacts.documents;
                let ours = documents
                    .sent_comments
                    .take_if(|sent| sent.content == body.content);
                if ours.is_none() {
                    return false;
                }
                self.set_error_toast_no_autofix(format!(
                    "Couldn't send the comments: {}",
                    error.message
                ));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn document_reply(&mut self, command: &ArtifactCommand, reply: &ArtifactReply) {
        match (command, reply) {
            (ArtifactCommand::Update { artifact_id, body }, ArtifactReply::Update(reply)) => {
                let documents = &mut self.features.artifacts.documents;
                documents.saving = None;
                let saved = &self.features.artifacts.drafts.get(artifact_id);
                if saved.map(|draft| draft.as_str()) == reply.artifact.content.as_deref() {
                    documents.bases.remove(artifact_id);
                    documents.conflicts.remove(artifact_id);
                } else if let Some(base) = documents.bases.get_mut(artifact_id) {
                    base.version = reply.artifact.version;
                    base.text = reply.artifact.content.clone().unwrap_or_default();
                }
                let version = reply.artifact.version;
                let synced = if reply.file_synced {
                    " & synced to file"
                } else {
                    ""
                };
                let design = body.summary.as_deref() == Some(design::SAVE_SUMMARY);
                self.set_success_toast(if design && !reply.file_synced {
                    format!("Saved design revision v{version}")
                } else {
                    format!("Saved v{version}{synced}")
                });
            }
            (_, ArtifactReply::RestoreRevision(_)) => {
                let documents = &mut self.features.artifacts.documents;
                documents.restoring = false;
                documents.compare = None;
            }
            (_, ArtifactReply::CreateAnnotation(annotation)) => {
                let is_inline = annotation
                    .quote
                    .as_deref()
                    .is_some_and(|quote| !quote.trim().is_empty());
                let documents = &mut self.features.artifacts.documents;
                documents.adding_comment = None;
                documents.selected_comment = Some(annotation.id.clone());
                documents
                    .comments_toggled
                    .insert(annotation.artifact_id.clone(), true);
                if is_inline {
                    self.set_info_toast("Added inline comment");
                }
            }
            (_, ArtifactReply::UpdateAnnotation(_)) => {
                self.close_comment_edit();
            }
            (_, ArtifactReply::CreateSideChat(reply)) => {
                let chat = &reply.side_chat;
                let documents = &mut self.features.artifacts.documents;
                documents
                    .side_chat
                    .insert(chat.artifact_id.clone(), chat.id.clone());
            }
            (ArtifactCommand::ApplySideChat { .. }, ArtifactReply::ApplySideChat(reply)) => {
                if reply.file_sync_error.is_none() {
                    self.set_success_toast("Applied side-chat edits to artifact");
                }
                let id = reply.artifact.id.clone();
                self.document_changed(&id);
            }
            (_, ArtifactReply::ApplySideChatEdit(reply)) => {
                let documents = &mut self.features.artifacts.documents;
                if reply.side_chat.status == "open" {
                    documents.resolve_prompt_for = Some(reply.side_chat.id.clone());
                } else if documents.resolve_prompt_for.as_deref()
                    == Some(reply.side_chat.id.as_str())
                {
                    documents.resolve_prompt_for = None;
                }
                if reply.file_sync_error.is_none() {
                    self.set_success_toast("Applied fix to document");
                }
            }
            (_, ArtifactReply::SetSideChatStatus(reply)) => {
                let chat = &reply.side_chat;
                let artifact_id = chat.artifact_id.clone();
                let chat_id = chat.id.clone();
                if chat.status == "resolved" {
                    let open = self.open_artifact_side_chats(&artifact_id);
                    let next = open
                        .iter()
                        .position(|other| other.id == chat_id)
                        .and_then(|idx| {
                            open.get(idx + 1)
                                .or_else(|| idx.checked_sub(1).and_then(|prev| open.get(prev)))
                        })
                        .or_else(|| open.iter().find(|other| other.id != chat_id))
                        .map(|other| other.id.clone());
                    let documents = &mut self.features.artifacts.documents;
                    if documents.resolve_prompt_for.as_deref() == Some(chat_id.as_str()) {
                        documents.resolve_prompt_for = None;
                    }
                    if documents.side_chat.get(&artifact_id).map(String::as_str)
                        == Some(chat_id.as_str())
                    {
                        match next {
                            Some(next_id) => {
                                documents
                                    .side_chat
                                    .insert(artifact_id.clone(), next_id.clone());
                                self.features
                                    .chats
                                    .active_artifact_side_chat
                                    .insert(artifact_id, next_id);
                            }
                            None => {
                                documents.side_chat.remove(&artifact_id);
                            }
                        }
                    }
                    self.set_info_toast("Thread resolved · Saved to history");
                } else if chat.status == "open" {
                    self.show_artifact_chat(artifact_id, chat_id);
                    self.set_info_toast("Thread reopened");
                }
            }
            (
                ArtifactCommand::DiscardSideChat {
                    artifact_id,
                    chat_id,
                },
                ArtifactReply::DiscardSideChat(_),
            ) => {
                let chats = &self.features.chats.artifact_side_chats;
                let next = next_artifact_side_chat_after_discard(chats, artifact_id, chat_id)
                    .map(str::to_string);
                let documents = &mut self.features.artifacts.documents;
                documents.quotes.remove(chat_id);
                match next {
                    Some(next) => documents.side_chat.insert(artifact_id.clone(), next),
                    None => documents.side_chat.remove(artifact_id),
                };
                self.features
                    .chats
                    .drafts
                    .remove(&side_chat_target(chat_id).key());
                self.set_info_toast("Side chat discarded");
            }
            (_, ArtifactReply::SendSideChatToThread(reply)) => {
                self.features.artifacts.documents.sent_side_chat_prompt = Some(reply.prompt.clone());
                let send = self.request(TaskCommand::Send {
                    task_id: reply.task_id.clone(),
                    body: SendTaskMessageBody {
                        content: reply.prompt.clone(),
                        attachments: Vec::new(),
                        requested_node_id: None,
                    },
                });
                self.pending_effects.extend(send);
            }
            _ => {}
        }
    }

    pub(crate) fn document_message_sent(&mut self, content: &str) {
        let documents = &mut self.features.artifacts.documents;
        if documents
            .sent_side_chat_prompt
            .take_if(|prompt| prompt == content)
            .is_some()
        {
            self.set_success_toast("Sent side chat summary to thread");
            return;
        }
        let Some(sent) = documents
            .sent_comments
            .take_if(|sent| sent.content == content)
        else {
            return;
        };
        let count = sent.ids.len();
        let noun = if count == 1 { "comment" } else { "comments" };
        self.enqueue(ArtifactCommand::MarkAnnotationsSent {
            artifact_id: sent.artifact_id,
            ids: Some(sent.ids),
        });
        self.set_success_toast(format!("Sent {count} {noun} to thread"));
    }

    pub(crate) fn show_passage(
        &mut self,
        artifact_id: String,
        text: String,
        heading: Option<String>,
    ) -> Option<BackendEffect> {
        let documents = &mut self.features.artifacts.documents;
        documents.compare = None;
        documents.modes.insert(artifact_id.clone(), DocMode::Read);
        Some(BackendEffect::Ui(roger_core::UiCommand::ScrollToText {
            region: format!("artifact-passage-{artifact_id}"),
            texts: std::iter::once(text).chain(heading).collect(),
        }))
    }

    pub(crate) fn apply_document(&mut self, action: DocumentAction) -> Option<BackendEffect> {
        use DocumentAction as D;
        match action {
            D::Load(artifact_id) => {
                self.load_document(&artifact_id);
                None
            }
            D::SetMode { artifact_id, mode } => {
                let documents = &mut self.features.artifacts.documents;
                if mode != DocMode::Read {
                    documents.compare = None;
                }
                documents.modes.insert(artifact_id, mode);
                None
            }
            D::Overwrite(artifact_id) => {
                let version = self.artifact(&artifact_id)?.version;
                if self.block_if_read_only("save the artifact") {
                    return None;
                }
                let documents = &mut self.features.artifacts.documents;
                documents.conflicts.remove(&artifact_id);
                if let Some(base) = documents.bases.get_mut(&artifact_id) {
                    base.version = version;
                }
                self.send_document(&artifact_id)
            }
            D::KeepEditing(artifact_id) => {
                let documents = &mut self.features.artifacts.documents;
                documents.conflicts.remove(&artifact_id);
                None
            }
            D::UseFile(artifact_id) => {
                let artifacts = &mut self.features.artifacts;
                let documents = &mut artifacts.documents;
                if let Some(Conflict::FileChanged(disk)) = documents.conflicts.remove(&artifact_id)
                {
                    if let Some(base) = documents.bases.get_mut(&artifact_id) {
                        base.text = disk.clone();
                    }
                    artifacts.drafts.insert(artifact_id.clone(), disk);
                }
                self.sync_artifact_json(&artifact_id);
                None
            }
            D::Copy(artifact_id) => {
                let text = self.document_text(&artifact_id)?.to_string();
                self.set_success_toast("Copied");
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            D::CopyFormatted {
                artifact_id,
                record_line,
            } => {
                let artifact = self.artifact(&artifact_id)?;
                let source = self
                    .side_chat_draft(&artifact_id)
                    .or_else(|| self.document_text(&artifact_id))?;
                let json = self.artifact_json_view(artifact, source)?;
                let (key, text) = match (record_line, json.as_ref()) {
                    (None, JsonView::Document { formatted, .. }) => (
                        format!("artifact-formatted-{artifact_id}"),
                        formatted.clone(),
                    ),
                    (Some(line), JsonView::Lines { records, .. }) => {
                        let record = records.iter().find(|r| r.line == line)?;
                        (
                            format!("artifact-record-{artifact_id}-{line}"),
                            record.formatted.clone(),
                        )
                    }
                    _ => return None,
                };
                self.mark_copied(key);
                Some(BackendEffect::Native(NativeAction::CopyText(text)))
            }
            D::SaveToDisk(artifact_id) => {
                let artifact = self.artifact(&artifact_id)?;
                artifact_save_source(artifact)?;
                let filename =
                    artifact_save_filename_with_text(artifact, self.artifact_text(&artifact_id));
                Some(BackendEffect::Native(NativeAction::SaveAttachment {
                    url: artifact_download_path(&artifact_id),
                    filename: Some(filename),
                }))
            }
            D::OpenExternally(artifact_id) => {
                let path = self.artifact_disk_path(&artifact_id)?;
                can_open_artifact_file(path)
                    .then(|| BackendEffect::Native(NativeAction::OpenPath(path.to_string())))
            }
            D::Reveal(artifact_id) => {
                let path = self.artifact_disk_path(&artifact_id)?.to_string();
                Some(BackendEffect::Native(NativeAction::RevealInFinder(path)))
            }
            D::Compare {
                artifact_id,
                version,
            } => {
                match version {
                    Some(version) => self.compare_with(&artifact_id, version),
                    None => self.features.artifacts.documents.compare = None,
                }
                Some(BackendEffect::Ui(UiCommand::ClosePopover {
                    id: "artifact-revisions".into(),
                }))
            }
            D::Restore {
                artifact_id,
                version,
            } => {
                if self.is_artifact_dirty(&artifact_id) {
                    self.set_warning_toast("Save or discard your edits before restoring");
                    return None;
                }
                if self.features.artifacts.documents.restoring {
                    return None;
                }
                let effect = self.request(ArtifactCommand::RestoreRevision {
                    artifact_id,
                    version,
                });
                self.features.artifacts.documents.restoring = effect.is_some();
                self.pending_effects
                    .push(BackendEffect::Ui(UiCommand::ClosePopover {
                        id: "artifact-revisions".into(),
                    }));
                effect
            }
            D::ToggleComments(artifact_id) => {
                let show = !self.comments_shown(&artifact_id);
                let documents = &mut self.features.artifacts.documents;
                if show {
                    documents.side_chat.remove(&artifact_id);
                } else {
                    documents.quote = None;
                }
                documents.comments_toggled.insert(artifact_id, show);
                None
            }
            D::SelectComment {
                artifact_id,
                annotation_id,
            } => {
                let documents = &mut self.features.artifacts.documents;
                documents.side_chat.remove(&artifact_id);
                documents.comments_toggled.insert(artifact_id.clone(), true);
                documents.selected_comment = Some(annotation_id.clone());
                let comments = self.comments_of(&artifact_id);
                let comment = comments.iter().find(|c| c.id == annotation_id)?;
                let (quote, heading) = (comment.quote.clone()?, comment.heading.clone());
                self.show_passage(artifact_id, quote, heading)
            }
            D::ShowPassage {
                artifact_id,
                text,
                heading,
            } => self.show_passage(artifact_id, text, heading),
            D::FilterComments(filter) => {
                self.features.artifacts.documents.comment_filter = filter;
                None
            }
            D::AddComment(artifact_id) => self.add_comment(artifact_id, None),
            D::AddQuoteComment(artifact_id) => {
                let documents = &self.features.artifacts.documents;
                let quote = documents.quote.clone();
                let quote = quote.filter(|quote| quote.artifact_id == artifact_id)?;
                self.add_comment(artifact_id, Some(quote))
            }
            D::QuoteSelection {
                artifact_id,
                quote,
                heading,
            } => {
                let heading = heading.or_else(|| self.heading_above(&artifact_id, &quote));
                let id = quote_input_id(&artifact_id);
                self.features.artifacts.documents.quote = Some(PassageQuote {
                    artifact_id,
                    quote,
                    heading,
                });
                Some(BackendEffect::Ui(roger_core::UiCommand::Focus { id }))
            }
            D::CancelQuote => {
                if let Some(quote) = self.features.artifacts.documents.quote.take() {
                    let id = quote.artifact_id;
                    self.features.shell.fields.remove(&quote_input_id(&id));
                    self.features.composer.extras.remove(&quote_draft_key(&id));
                }
                None
            }
            D::EditComment(annotation_id) => {
                let comment = self
                    .features
                    .artifacts
                    .annotations
                    .values()
                    .flatten()
                    .find(|comment| comment.id == annotation_id)?
                    .clone();
                self.close_comment_edit();
                self.seed_attachments(&comment_edit_draft(&annotation_id), &comment.attachments);
                let fields = &mut self.features.shell.fields;
                fields.insert(COMMENT_EDIT_FIELD.to_string(), comment.body);
                self.features.artifacts.documents.editing_comment = Some(annotation_id);
                Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
                    id: COMMENT_EDIT_FIELD.to_string(),
                }))
            }
            D::SaveComment => {
                let annotation_id = self.features.artifacts.documents.editing_comment.clone()?;
                let draft = comment_edit_draft(&annotation_id);
                if let Some(blocker) = self.attachments_blocker(&draft) {
                    self.set_warning_toast(blocker);
                    return None;
                }
                let body = self.field_text(COMMENT_EDIT_FIELD).trim().to_string();
                let attachments = self.ready_attachments(&draft);
                if body.is_empty() && attachments.is_empty() {
                    return None;
                }
                let command = ArtifactCommand::UpdateAnnotation {
                    annotation_id,
                    body: UpdateAnnotationBody {
                        body: Some(body),
                        attachments: Some(attachments),
                        ..Default::default()
                    },
                };
                self.request(command)
            }
            D::CancelCommentEdit => {
                self.close_comment_edit();
                None
            }
            D::DeleteComment(annotation_id) => {
                if self.features.artifacts.documents.editing_comment.as_ref()
                    == Some(&annotation_id)
                {
                    self.close_comment_edit();
                }
                self.request(ArtifactCommand::DeleteAnnotation { annotation_id })
            }
            D::SetCommentStatus {
                annotation_id,
                status,
            } => self.request(ArtifactCommand::UpdateAnnotation {
                annotation_id,
                body: UpdateAnnotationBody {
                    status: Some(status),
                    ..Default::default()
                },
            }),
            D::SendComments(artifact_id) => self.send_comments(artifact_id),
            D::ToggleSideChat(artifact_id) => {
                if self.shown_side_chat(&artifact_id).is_some()
                    || self.is_annotation_history_open(&artifact_id)
                {
                    let documents = &mut self.features.artifacts.documents;
                    documents.side_chat.remove(&artifact_id);
                    documents.history_open.remove(&artifact_id);
                    return None;
                }
                let open = self.open_artifact_side_chats(&artifact_id);
                let active = self
                    .features
                    .chats
                    .active_artifact_side_chat
                    .get(&artifact_id);
                let target = open
                    .iter()
                    .find(|chat| Some(&chat.id) == active)
                    .or(open.first())
                    .map(|chat| chat.id.clone());
                if let Some(chat_id) = target {
                    self.show_artifact_chat(artifact_id, chat_id);
                    return None;
                }
                if !self.resolved_artifact_side_chats(&artifact_id).is_empty() {
                    self.features
                        .artifacts
                        .documents
                        .history_open
                        .insert(artifact_id.clone(), true);
                    self.enqueue(ArtifactCommand::Revisions {
                        artifact_id: artifact_id.clone(),
                    });
                    self.enqueue(ArtifactCommand::ListSideChats { artifact_id });
                    return None;
                }
                self.create_side_chat(artifact_id, None)
            }
            D::CloseSideChat(artifact_id) => {
                let documents = &mut self.features.artifacts.documents;
                documents.side_chat.remove(&artifact_id);
                documents.history_open.remove(&artifact_id);
                None
            }
            D::SelectSideChat {
                artifact_id,
                chat_id,
            } => {
                self.show_artifact_chat(artifact_id, chat_id);
                None
            }
            D::NewSideChat(artifact_id) => self.create_side_chat(artifact_id, None),
            D::DiscussPassage {
                artifact_id,
                text,
                heading,
            } => {
                let heading = heading.or_else(|| self.heading_above(&artifact_id, &text));
                self.pending_effects
                    .push(BackendEffect::Ui(roger_core::UiCommand::ClearSelection));
                self.discuss_passage(artifact_id, text, heading)
            }
            D::RemoveQuote { chat_id, quote_id } => {
                if let Some(quotes) = self.features.artifacts.documents.quotes.get_mut(&chat_id) {
                    quotes.retain(|quote| quote.id != quote_id);
                }
                None
            }
            D::UseStarter { chat_id, prompt } => {
                let key = side_chat_target(&chat_id).key();
                self.features.chats.drafts.insert(key.clone(), prompt);
                Some(BackendEffect::Ui(roger_core::UiCommand::Focus {
                    id: crate::fields::chat_field(&side_chat_target(&chat_id)),
                }))
            }
            D::SendSideChat {
                artifact_id,
                chat_id,
            } => {
                let documents = &mut self.features.artifacts.documents;
                if documents.resolve_prompt_for.as_deref() == Some(chat_id.as_str()) {
                    documents.resolve_prompt_for = None;
                }
                self.send_artifact_chat(artifact_id, chat_id)
            }
            D::ApplySideChat {
                artifact_id,
                chat_id,
            } => {
                let command = ArtifactCommand::ApplySideChat {
                    artifact_id,
                    chat_id: chat_id.clone(),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let stop = self.stop_stream(side_chat_target(&chat_id));
                self.pending_effects.extend(stop);
                self.request(command)
            }
            D::ApplySideChatEdit {
                artifact_id,
                chat_id,
                edit_id,
                keep_open,
            } => {
                let command = ArtifactCommand::ApplySideChatEdit {
                    artifact_id,
                    chat_id: chat_id.clone(),
                    body: ApplyArtifactSideChatBody { edit_id, keep_open },
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let stop = self.stop_stream(side_chat_target(&chat_id));
                self.pending_effects.extend(stop);
                self.request(command)
            }
            D::ResolveSideChat {
                artifact_id,
                chat_id,
            } => {
                let command = ArtifactCommand::SetSideChatStatus {
                    artifact_id,
                    chat_id: chat_id.clone(),
                    status: "resolved".to_string(),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let documents = &mut self.features.artifacts.documents;
                if documents.resolve_prompt_for.as_deref() == Some(chat_id.as_str()) {
                    documents.resolve_prompt_for = None;
                }
                self.request(command)
            }
            D::ReopenSideChat {
                artifact_id,
                chat_id,
            } => {
                let command = ArtifactCommand::SetSideChatStatus {
                    artifact_id,
                    chat_id,
                    status: "open".to_string(),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            D::StepSideChat { artifact_id, delta } => {
                let current_id = self
                    .features
                    .artifacts
                    .documents
                    .side_chat
                    .get(&artifact_id)?
                    .clone();
                let open = self.open_artifact_side_chats(&artifact_id);
                let ids: Vec<String> = if open.iter().any(|chat| chat.id == current_id) {
                    open
                } else {
                    self.resolved_artifact_side_chats(&artifact_id)
                }
                .into_iter()
                .map(|chat| chat.id.clone())
                .collect();
                if ids.is_empty() {
                    return None;
                }
                let idx = ids.iter().position(|id| *id == current_id).unwrap_or(0);
                let len = ids.len() as isize;
                let next_idx = ((idx as isize + delta as isize).rem_euclid(len)) as usize;
                let next_id = ids[next_idx].clone();
                let anchor = self
                    .features
                    .chats
                    .artifact_side_chats
                    .iter()
                    .find(|chat| chat.id == next_id)
                    .and_then(|chat| chat.anchor.as_ref())
                    .and_then(|quote| {
                        let text = quote
                            .text
                            .as_deref()
                            .map(str::trim)
                            .filter(|text| !text.is_empty())?;
                        Some((text.to_string(), quote.section_heading.clone()))
                    });
                self.show_artifact_chat(artifact_id.clone(), next_id);
                anchor.and_then(|(text, heading)| self.show_passage(artifact_id, text, heading))
            }
            D::OpenAnnotationHistory(artifact_id) => {
                let opening = !self.is_annotation_history_open(&artifact_id);
                let documents = &mut self.features.artifacts.documents;
                if opening {
                    documents.side_chat.remove(&artifact_id);
                    documents.history_open.insert(artifact_id.clone(), true);
                    self.enqueue(ArtifactCommand::Revisions {
                        artifact_id: artifact_id.clone(),
                    });
                    self.enqueue(ArtifactCommand::ListSideChats { artifact_id });
                } else {
                    documents.history_open.remove(&artifact_id);
                }
                None
            }
            D::DismissResolveCard(chat_id) => {
                let documents = &mut self.features.artifacts.documents;
                if documents.resolve_prompt_for.as_deref() == Some(chat_id.as_str()) {
                    documents.resolve_prompt_for = None;
                }
                None
            }
            D::DiscardSideChat {
                artifact_id,
                chat_id,
            } => {
                let command = ArtifactCommand::DiscardSideChat {
                    artifact_id,
                    chat_id: chat_id.clone(),
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let stop = self.stop_stream(side_chat_target(&chat_id));
                self.pending_effects.extend(stop);
                self.request(command)
            }
            D::SideChatToThread {
                artifact_id,
                chat_id,
            } => {
                let command = ArtifactCommand::SendSideChatToThread {
                    artifact_id,
                    chat_id,
                    note: None,
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            D::UndoEdit {
                artifact_id,
                chat_id,
                edit_id,
                undone,
            } => {
                let documents = &mut self.features.artifacts.documents;
                if documents.resolve_prompt_for.as_deref() == Some(chat_id.as_str()) {
                    documents.resolve_prompt_for = None;
                }
                let command = ArtifactCommand::UndoSideChatEdit {
                    artifact_id,
                    chat_id,
                    edit_id,
                    undone,
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                self.request(command)
            }
            D::SetSideChatModel {
                artifact_id,
                chat_id,
                model,
            } => {
                let command = ArtifactCommand::SetSideChatModel {
                    artifact_id,
                    chat_id: chat_id.clone(),
                    body: PatchSideChatModelBody {
                        model_override: model,
                    },
                };
                if self.is_loading(command.clone()) {
                    return None;
                }
                let stop = self.stop_stream(side_chat_target(&chat_id));
                self.pending_effects.extend(stop);
                self.request(command)
            }
            D::ViewBase(view_base) => {
                self.features.artifacts.documents.view_base = view_base;
                None
            }
        }
    }

    pub fn artifact_save_shortcut(&self) -> Option<UiAction> {
        let artifact_id = match self.inspector_task_id.as_deref() {
            Some(_) if self.inspector_tab != InspectorTab::Artifacts => return None,
            Some(task_id) => &self.effective_artifact(task_id)?.id,
            None => &self.features.cards.plan_edit.as_ref()?.artifact_id,
        };
        self.is_artifact_dirty(artifact_id)
            .then(|| ArtifactsAction::Save(artifact_id.clone()).into())
    }

    pub fn artifact_disk_path(&self, artifact_id: &str) -> Option<&str> {
        let content = self.features.artifacts.contents.get(artifact_id)?;
        content.disk_path.as_deref()
    }

    fn close_comment_edit(&mut self) {
        if let Some(id) = self.features.artifacts.documents.editing_comment.take() {
            self.features
                .composer
                .extras
                .remove(&comment_edit_draft(&id));
        }
        self.features.shell.fields.remove(COMMENT_EDIT_FIELD);
    }

    fn heading_above(&self, artifact_id: &str, passage: &str) -> Option<String> {
        nearest_heading(self.document_text(artifact_id)?, passage)
    }

    fn add_comment(
        &mut self,
        artifact_id: String,
        quoted: Option<PassageQuote>,
    ) -> Option<BackendEffect> {
        let (field, draft) = match quoted {
            Some(_) => (quote_input_id(&artifact_id), quote_draft_key(&artifact_id)),
            None => (note_input_id(&artifact_id), note_draft_key(&artifact_id)),
        };
        let body = self.field_text(&field).trim().to_string();
        if let Some(blocker) = self.attachments_blocker(&draft) {
            self.set_warning_toast(blocker);
            return None;
        }
        let attachments = self.ready_attachments(&draft);
        if body.is_empty() && attachments.is_empty() {
            return None;
        }
        if self.is_adding_comment(&artifact_id) {
            return None;
        }
        let owner = artifact_id.clone();
        let from_quote = quoted.is_some();
        let effect = self.request(ArtifactCommand::CreateAnnotation {
            artifact_id,
            body: CreateAnnotationBody {
                body,
                kind: Some("text".to_string()),
                quote: quoted.as_ref().map(|q| q.quote.clone()),
                heading: quoted.and_then(|q| q.heading),
                attachments,
                ..Default::default()
            },
        });
        if effect.is_some() {
            self.features.shell.fields.remove(&field);
            self.features.composer.extras.remove(&draft);
            let documents = &mut self.features.artifacts.documents;
            documents.adding_comment = Some(owner);
            if from_quote {
                documents.quote = None;
            }
            if documents.comment_filter != CommentFilter::All {
                documents.comment_filter = CommentFilter::Open;
            }
        }
        effect
    }

    fn send_comments(&mut self, artifact_id: String) -> Option<BackendEffect> {
        if self.features.artifacts.documents.sent_comments.is_some() {
            return None;
        }
        let artifact = self.artifact(&artifact_id)?;
        let open: Vec<&OrchArtifactAnnotation> = self
            .comments_of(&artifact_id)
            .iter()
            .filter(|comment| comment.status == "open")
            .collect();
        if open.is_empty() {
            return None;
        }
        let content = annotations_prompt(artifact, &open);
        let attachments = annotation_files(&open);
        let ids = open.iter().map(|comment| comment.id.clone()).collect();
        let task_id = artifact.task_id.clone();
        let effect = self.request(TaskCommand::Send {
            task_id,
            body: SendTaskMessageBody {
                content: content.clone(),
                attachments,
                requested_node_id: None,
            },
        });
        if effect.is_some() {
            self.features.artifacts.documents.sent_comments = Some(SentComments {
                artifact_id,
                ids,
                content,
            });
        }
        effect
    }

    fn show_artifact_chat(&mut self, artifact_id: String, chat_id: String) {
        let documents = &mut self.features.artifacts.documents;
        documents.view_base = false;
        documents.quote = None;
        documents.history_open.remove(&artifact_id);
        documents
            .comments_toggled
            .insert(artifact_id.clone(), false);
        documents
            .side_chat
            .insert(artifact_id.clone(), chat_id.clone());
        let active = &mut self.features.chats.active_artifact_side_chat;
        active.insert(artifact_id, chat_id.clone());
        let id = crate::fields::chat_field(&side_chat_target(&chat_id));
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::Focus { id }));
    }

    fn create_side_chat(
        &mut self,
        artifact_id: String,
        anchor: Option<OrchSideChatQuote>,
    ) -> Option<BackendEffect> {
        let documents = &mut self.features.artifacts.documents;
        documents.view_base = false;
        documents.history_open.remove(&artifact_id);
        documents
            .comments_toggled
            .insert(artifact_id.clone(), false);
        let kind = anchor.as_ref().map_or("general", |quote| &quote.kind);
        self.request(ArtifactCommand::CreateSideChat {
            artifact_id,
            body: CreateArtifactSideChatBody {
                title: None,
                anchor_kind: Some(kind.to_string()),
                anchor,
            },
        })
    }

    fn discuss_passage(
        &mut self,
        artifact_id: String,
        text: String,
        heading: Option<String>,
    ) -> Option<BackendEffect> {
        let title = self.artifact(&artifact_id)?.title.clone();
        let existing: Vec<&str> = self
            .artifact_side_chats(&artifact_id)
            .iter()
            .filter(|chat| chat.status == "open")
            .map(|chat| chat.id.as_str())
            .collect();
        let shown = self.shown_side_chat(&artifact_id).map(|c| c.id.as_str());
        let target = shown
            .filter(|id| existing.contains(id))
            .or(existing.first().copied())
            .map(str::to_string);
        self.features.artifacts.documents.quote = None;
        let quote = OrchSideChatQuote {
            id: format!("q_{}_{}", self.now_ms, text.len()),
            kind: "text".to_string(),
            label: heading.clone().unwrap_or(title),
            text: Some(text),
            section_heading: heading,
            ..Default::default()
        };
        match target {
            Some(chat_id) => {
                let id = crate::fields::chat_field(&side_chat_target(&chat_id));
                self.seed_side_chat_quote(
                    &id,
                    quote.text.as_deref().unwrap_or_default(),
                    None,
                    None,
                    Some(artifact_id.clone()),
                    quote.section_heading,
                );
                self.show_artifact_chat(artifact_id, chat_id);
                None
            }
            None => self.create_side_chat(artifact_id, Some(quote)),
        }
    }

    fn send_artifact_chat(&mut self, artifact_id: String, chat_id: String) -> Option<BackendEffect> {
        let target = side_chat_target(&chat_id);
        let key = target.key();
        let chats = &self.features.chats;
        let chat = chats.artifact_side_chats.iter().find(|c| c.id == chat_id)?;
        if chat.status != "open" {
            return None;
        }
        let content = chats.drafts.get(&key).map_or("", |d| d.trim()).to_string();
        let quotes = self.features.artifacts.documents.quotes.get(&chat_id);
        let quotes = quotes.cloned().unwrap_or_default();
        let has_files = !self.ready_attachments(&key).is_empty();
        if content.is_empty() && quotes.is_empty() && !has_files {
            return None;
        }
        let model = chat.model_override.clone();
        self.start_stream(StreamCommand::ArtifactSideChat {
            artifact_id,
            chat_id,
            body: StreamSideChatBody {
                content,
                attachments: Vec::new(),
                quotes,
                model_override: Some(model),
                ..Default::default()
            },
        })
    }

    pub(crate) fn side_chat_quotes_delivered(&mut self, target: &StreamTarget) {
        if let StreamTarget::ArtifactSideChat { chat_id } = target {
            self.features.artifacts.documents.quotes.remove(chat_id);
        }
    }
}

fn side_chat_target(chat_id: &str) -> StreamTarget {
    StreamTarget::ArtifactSideChat {
        chat_id: chat_id.to_string(),
    }
}
