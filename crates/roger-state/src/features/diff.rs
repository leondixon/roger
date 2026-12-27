use crate::logic::review::change_guide::{filter_files_by_tier, parsed_file_key, DiffTierFilter};
use crate::logic::review::diff::{parse_unified_diff, ParsedDiffFile};
use crate::logic::review::turn_diff_filter::matches_turn_file;
use crate::{AppState, BackendEffect};
use roger_core::{DiffAction, InspectorTab, NativeAction, UiCommand};
use roger_protocol::{
    ChangeGuideFile, ChangeGuideResponse, GitDiffResponse, ReviewCommand, ReviewTier,
};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

pub const DIFF_LIST: &str = "diff-files";
const LARGE_DIFF_FILES: usize = 15;
const LARGE_DIFF_OPEN: usize = 8;
const COPIED_MS: i64 = 1_400;
const CACHED_DOCS: usize = 4;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiffState {
    reviewed: HashMap<String, BTreeSet<String>>,
    expanded: HashMap<String, BTreeMap<String, bool>>,
    pub focused: Option<(String, String)>,
    pub tier: usize,
    pub wrap: bool,
    copied: Option<(String, i64)>,
    pub filter: Option<DiffFilter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffFilter {
    pub task_id: String,
    pub paths: Vec<String>,
    pub label: String,
}

impl DiffState {
    pub fn is_reviewed(&self, task_id: &str, path: &str) -> bool {
        self.reviewed
            .get(task_id)
            .is_some_and(|paths| paths.contains(path))
    }

    pub fn reviewed_count(&self, task_id: &str) -> usize {
        self.reviewed.get(task_id).map_or(0, BTreeSet::len)
    }

    pub fn tier(&self) -> DiffTierFilter {
        DiffTierFilter::ALL
            .get(self.tier)
            .copied()
            .unwrap_or_default()
    }

    pub fn just_copied(&self, path: &str, now_ms: i64) -> bool {
        self.copied
            .as_ref()
            .is_some_and(|(copied, at)| copied == path && now_ms - at < COPIED_MS)
    }
}

#[derive(Debug, Default)]
pub struct DiffDoc {
    pub files: Vec<ParsedDiffFile>,
    pub guide: HashMap<String, ChangeGuideFile>,
    pub widest: usize,
}

impl DiffDoc {
    pub fn path(&self, index: usize) -> &str {
        parsed_file_key(&self.files[index])
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.files.iter().position(|file| {
            file.new_path == path || file.old_path == path || file.display_path == path
        })
    }

    pub fn meta(&self, index: usize) -> Option<&ChangeGuideFile> {
        let file = &self.files[index];
        self.guide
            .get(parsed_file_key(file))
            .or_else(|| self.guide.get(&file.old_path))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffItem {
    File(usize),
    Notice(usize),
    Line {
        file: usize,
        hunk: usize,
        line: Option<usize>,
    },
    Gap,
}

fn guide_files(guide: Option<&ChangeGuideResponse>) -> HashMap<String, ChangeGuideFile> {
    let Some(guide) = guide else {
        return HashMap::new();
    };
    guide
        .chapters
        .iter()
        .flat_map(|chapter| &chapter.files)
        .chain(&guide.low_priority.files)
        .map(|file| (file.path.clone(), file.clone()))
        .collect()
}

fn build_doc(diff: &GitDiffResponse, guide: Option<&ChangeGuideResponse>) -> DiffDoc {
    let files = parse_unified_diff(&diff.raw_diff, &diff.files, diff.truncated);
    let widest = files
        .iter()
        .flat_map(|file| &file.hunks)
        .flat_map(|hunk| &hunk.lines)
        .map(|line| line.text.chars().count())
        .max()
        .unwrap_or(0);
    DiffDoc {
        files,
        guide: guide_files(guide),
        widest,
    }
}

struct CachedDocEntry {
    fingerprint: u64,
    doc: Arc<DiffDoc>,
    items_key: u64,
    items: Arc<Vec<DiffItem>>,
}

type DocCache = HashMap<String, CachedDocEntry>;

static DOCS: LazyLock<Mutex<DocCache>> = LazyLock::new(Mutex::default);

pub(crate) fn clear_diff_doc_cache() {
    DOCS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

fn fast_text_fingerprint(text: &str, h: &mut DefaultHasher) {
    let bytes = text.as_bytes();
    bytes.len().hash(h);
    let head = &bytes[..bytes.len().min(64)];
    let tail = &bytes[bytes.len().saturating_sub(64)..];
    let mid_start = bytes.len() / 2;
    let mid = &bytes[mid_start..bytes.len().min(mid_start + 64)];
    head.hash(h);
    mid.hash(h);
    tail.hash(h);
}

impl AppState {
    fn diff_fingerprint(diff: &GitDiffResponse, guide: Option<&ChangeGuideResponse>) -> u64 {
        let mut hasher = DefaultHasher::new();
        fast_text_fingerprint(&diff.raw_diff, &mut hasher);
        diff.truncated.hash(&mut hasher);
        diff.files.len().hash(&mut hasher);
        if let Some(first) = diff.files.first() {
            (&first.path, &first.status, first.additions, first.deletions).hash(&mut hasher);
        }
        if let Some(last) = diff.files.last() {
            (&last.path, &last.status, last.additions, last.deletions).hash(&mut hasher);
        }
        if let Some(guide) = guide {
            (&guide.diff_fingerprint, &guide.generated_at).hash(&mut hasher);
        }
        hasher.finish()
    }

    pub fn diff_doc(&self, task_id: &str) -> Option<Arc<DiffDoc>> {
        let diff = self.task_diffs.get(task_id)?;
        let guide = self.features.guide.guides.get(task_id);
        let fingerprint = Self::diff_fingerprint(diff, guide);
        let docs = DOCS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = docs
            .get(task_id)
            .filter(|entry| entry.fingerprint == fingerprint)
        {
            return Some(entry.doc.clone());
        }
        drop(docs);
        let doc = Arc::new(build_doc(diff, guide));
        let mut docs = DOCS.lock().unwrap_or_else(PoisonError::into_inner);
        if docs.len() >= CACHED_DOCS && !docs.contains_key(task_id) {
            docs.clear();
        }
        docs.insert(
            task_id.to_string(),
            CachedDocEntry {
                fingerprint,
                doc: doc.clone(),
                items_key: 0,
                items: Arc::new(Vec::new()),
            },
        );
        Some(doc)
    }

    pub fn diff_filter(&self, task_id: &str) -> Option<&DiffFilter> {
        let filter = self.features.diff.filter.as_ref()?;
        (filter.task_id == task_id).then_some(filter)
    }

    pub fn diff_scope(&self, task_id: &str, doc: &DiffDoc) -> Vec<usize> {
        let all = 0..doc.files.len();
        let Some(filter) = self.diff_filter(task_id) else {
            return all.collect();
        };
        all.filter(|&index| {
            let file = &doc.files[index];
            [&file.new_path, &file.old_path, &file.display_path]
                .iter()
                .any(|path| matches_turn_file(path, &filter.paths))
        })
        .collect()
    }

    pub fn diff_visible(&self, task_id: &str, doc: &DiffDoc) -> Vec<usize> {
        let scope = self.diff_scope(task_id, doc);
        let tier = self.features.diff.tier();
        if tier == DiffTierFilter::All || doc.guide.is_empty() {
            return scope;
        }
        let reviewed: HashSet<String> = self
            .features
            .diff
            .reviewed
            .get(task_id)
            .map(|paths| paths.iter().cloned().collect())
            .unwrap_or_default();
        filter_files_by_tier(&doc.files, &doc.guide, tier, &reviewed)
            .into_iter()
            .filter_map(|file| doc.find(&file.display_path))
            .filter(|index| scope.contains(index))
            .collect()
    }

    pub fn diff_expanded(&self, task_id: &str, doc: &DiffDoc, index: usize) -> bool {
        self.expanded_in(task_id, doc, &self.diff_scope(task_id, doc), index)
    }

    pub fn diff_all_expanded(&self, task_id: &str, doc: &DiffDoc, scope: &[usize]) -> bool {
        let len = scope.len();
        scope
            .iter()
            .enumerate()
            .all(|(pos, &index)| self.expanded_at(task_id, doc, len, pos, index))
    }

    fn expanded_at(
        &self,
        task_id: &str,
        doc: &DiffDoc,
        scope_len: usize,
        pos_in_scope: usize,
        index: usize,
    ) -> bool {
        let path = doc.path(index);
        let chosen = self.features.diff.expanded.get(task_id);
        if let Some(expanded) = chosen.and_then(|paths| paths.get(path)) {
            return *expanded;
        }
        let collapsed = match doc.meta(index).map(|meta| meta.tier) {
            Some(ReviewTier::LowPriority) => true,
            Some(ReviewTier::Skim) => self.features.diff.is_reviewed(task_id, path),
            _ => false,
        };
        !collapsed && !(scope_len > LARGE_DIFF_FILES && pos_in_scope >= LARGE_DIFF_OPEN)
    }

    fn expanded_in(&self, task_id: &str, doc: &DiffDoc, scope: &[usize], index: usize) -> bool {
        let at = scope.iter().position(|&file| file == index).unwrap_or(index);
        self.expanded_at(task_id, doc, scope.len(), at, index)
    }

    fn diff_items_key(&self, task_id: &str) -> u64 {
        let mut h = DefaultHasher::new();
        self.features.diff.tier.hash(&mut h);
        if let Some(expanded) = self.features.diff.expanded.get(task_id) {
            expanded.len().hash(&mut h);
            for (path, val) in expanded {
                (path, val).hash(&mut h);
            }
        }
        if let Some(reviewed) = self.features.diff.reviewed.get(task_id) {
            reviewed.len().hash(&mut h);
            for path in reviewed {
                path.hash(&mut h);
            }
        }
        if let Some(filter) = self.diff_filter(task_id) {
            (&filter.label, &filter.paths).hash(&mut h);
        }
        h.finish().max(1)
    }

    pub fn diff_items_cached(&self, task_id: &str, doc: &DiffDoc) -> Arc<Vec<DiffItem>> {
        let items_key = self.diff_items_key(task_id);
        let docs = DOCS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = docs.get(task_id) {
            if entry.items_key == items_key && std::ptr::eq(entry.doc.as_ref(), doc) {
                return entry.items.clone();
            }
        }
        drop(docs);
        let built = Arc::new(self.diff_items(task_id, doc));
        let mut docs = DOCS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = docs.get_mut(task_id) {
            if std::ptr::eq(entry.doc.as_ref(), doc) {
                entry.items_key = items_key;
                entry.items = built.clone();
            }
        }
        built
    }

    pub fn diff_items(&self, task_id: &str, doc: &DiffDoc) -> Vec<DiffItem> {
        let mut items = Vec::new();
        let scope = self.diff_scope(task_id, doc);
        let scope_len = scope.len();
        let scope_pos: Option<HashMap<usize, usize>> = (scope_len != doc.files.len())
            .then(|| scope.iter().enumerate().map(|(pos, &idx)| (idx, pos)).collect());
        for index in self.diff_visible(task_id, doc) {
            items.push(DiffItem::File(index));
            let pos = scope_pos
                .as_ref()
                .and_then(|map| map.get(&index).copied())
                .unwrap_or(index);
            if self.expanded_at(task_id, doc, scope_len, pos, index) {
                let file = &doc.files[index];
                for (hunk, lines) in file.hunks.iter().enumerate() {
                    let row = |line| DiffItem::Line {
                        file: index,
                        hunk,
                        line,
                    };
                    items.push(row(None));
                    items.extend((0..lines.lines.len()).map(|line| row(Some(line))));
                }
                if file.hunks.is_empty() || file.truncated {
                    items.push(DiffItem::Notice(index));
                }
            }
            items.push(DiffItem::Gap);
        }
        items
    }

    fn set_diff_expanded(&mut self, task_id: &str, path: &str, expanded: bool) {
        let paths = self.features.diff.expanded.entry(task_id.to_string());
        paths.or_default().insert(path.to_string(), expanded);
    }

    fn go_to_diff_file(&mut self, task_id: &str, path: &str) -> Option<BackendEffect> {
        self.features.diff.focused = Some((task_id.to_string(), path.to_string()));
        let doc = self.diff_doc(task_id)?;
        let index = doc.find(path)?;
        let row = self
            .diff_items(task_id, &doc)
            .iter()
            .position(|item| *item == DiffItem::File(index))?;
        Some(BackendEffect::Ui(UiCommand::ScrollToRow {
            id: DIFF_LIST.to_string(),
            row,
        }))
    }

    fn show_diff_file(&mut self, task_id: String, path: &str) -> Option<BackendEffect> {
        if self.inspector_tab != InspectorTab::Diff {
            self.inspector_tab = InspectorTab::Diff;
            self.load_inspector_tab(task_id.clone());
        }
        if let Some(doc) = self.diff_doc(&task_id) {
            if let Some(index) = doc.find(path) {
                if !self.diff_scope(&task_id, &doc).contains(&index) {
                    self.features.diff.filter = None;
                }
                if !self.diff_visible(&task_id, &doc).contains(&index) {
                    self.features.diff.tier = 0;
                }
                self.set_diff_expanded(&task_id, doc.path(index), true);
            }
        }
        self.go_to_diff_file(&task_id, path)
    }

    pub(crate) fn review_key(&mut self, key: &str) -> Option<Option<BackendEffect>> {
        let task_id = self.inspector_task_id.clone()?;
        match self.inspector_tab {
            InspectorTab::Diff => {}
            InspectorTab::ReviewGuide => return self.guide_key(key),
            _ => return None,
        }
        let forward = match key {
            "j" => true,
            "k" => false,
            _ => return None,
        };
        Some(self.apply_diff(DiffAction::Step { task_id, forward }))
    }

    pub(crate) fn apply_diff(&mut self, action: DiffAction) -> Option<BackendEffect> {
        match action {
            DiffAction::SetReviewed {
                task_id,
                path,
                reviewed,
            } => {
                self.set_diff_expanded(&task_id, &path, !reviewed);
                let paths = self.features.diff.reviewed.entry(task_id).or_default();
                if reviewed {
                    paths.insert(path);
                } else {
                    paths.remove(&path);
                }
                None
            }
            DiffAction::SetExpanded {
                task_id,
                path,
                expanded,
            } => {
                self.set_diff_expanded(&task_id, &path, expanded);
                None
            }
            DiffAction::SetAllExpanded { task_id, expanded } => {
                let doc = self.diff_doc(&task_id)?;
                for index in self.diff_scope(&task_id, &doc) {
                    self.set_diff_expanded(&task_id, doc.path(index), expanded);
                }
                None
            }
            DiffAction::SetWrap(wrap) => {
                self.features.diff.wrap = wrap;
                None
            }
            DiffAction::SetTier(tier) => {
                self.features.diff.tier = tier;
                None
            }
            DiffAction::Show { task_id, path } => self.show_diff_file(task_id, &path),
            DiffAction::Filter {
                task_id,
                paths,
                label,
            } => {
                let first = paths.first()?.clone();
                self.features.diff.filter = Some(DiffFilter {
                    task_id: task_id.clone(),
                    paths,
                    label,
                });
                self.show_diff_file(task_id, &first)
            }
            DiffAction::ClearFilter => {
                self.features.diff.filter = None;
                None
            }
            DiffAction::Step { task_id, forward } => {
                let doc = self.diff_doc(&task_id)?;
                let visible = self.diff_visible(&task_id, &doc);
                let current = self
                    .features
                    .diff
                    .focused
                    .as_ref()
                    .filter(|(task, _)| *task == task_id)
                    .and_then(|(_, path)| doc.find(path))
                    .and_then(|index| visible.iter().position(|v| *v == index));
                let next = match current {
                    Some(at) if forward => (at + 1).min(visible.len().checked_sub(1)?),
                    Some(at) => at.saturating_sub(1),
                    None => 0,
                };
                let path = doc.path(*visible.get(next)?).to_string();
                self.go_to_diff_file(&task_id, &path)
            }
            DiffAction::CopyPath(path) => {
                self.features.diff.copied = Some((path.clone(), self.now_ms));
                Some(BackendEffect::Native(NativeAction::CopyText(path)))
            }
            DiffAction::Refresh(task_id) => self.request(ReviewCommand::Diff { task_id }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_core::UiAction;
    use roger_protocol::{ApiCommand, ChangeGuideLowPriority, GitDiffFile};

    fn file_diff(path: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\nindex 1..2 100644\n--- a/{path}\n+++ b/{path}\n\
             @@ -1 +1 @@\n-let a = 1;\n+let a = 2;\n"
        )
    }

    fn state_with(files: usize) -> AppState {
        let mut state = AppState::demo();
        state.connection = ConnectionStatus::Connected;
        state.inspector_task_id = Some("t".into());
        state.inspector_tab = InspectorTab::Diff;
        let raw: String = (0..files)
            .map(|i| file_diff(&format!("src/f{i}.rs")))
            .collect();
        state.task_diffs.insert(
            "t".into(),
            GitDiffResponse {
                available: true,
                raw_diff: raw,
                ..Default::default()
            },
        );
        state
    }

    fn act(state: &mut AppState, action: DiffAction) -> Option<BackendEffect> {
        state.apply_action(UiAction::from(action))
    }

    fn step(forward: bool) -> DiffAction {
        DiffAction::Step {
            task_id: "t".into(),
            forward,
        }
    }

    fn focused(state: &AppState) -> Option<&str> {
        state.features.diff.focused.as_ref().map(|(_, p)| p.as_str())
    }

    #[test]
    fn keys_walk_the_files_and_stop_at_the_ends() {
        let mut state = state_with(3);
        act(&mut state, step(true));
        assert_eq!(focused(&state), Some("src/f0.rs"));
        let effect = act(&mut state, step(true));
        assert_eq!(focused(&state), Some("src/f1.rs"));
        let doc = state.diff_doc("t").unwrap();
        let row = state
            .diff_items("t", &doc)
            .iter()
            .position(|i| *i == DiffItem::File(1))
            .unwrap();
        assert_eq!(
            effect,
            Some(BackendEffect::Ui(UiCommand::ScrollToRow {
                id: DIFF_LIST.into(),
                row
            }))
        );
        act(&mut state, step(true));
        act(&mut state, step(true));
        assert_eq!(focused(&state), Some("src/f2.rs"));
        for _ in 0..4 {
            act(&mut state, step(false));
        }
        assert_eq!(focused(&state), Some("src/f0.rs"));
    }

    #[test]
    fn typing_j_on_the_diff_moves_without_filling_the_launcher() {
        let mut state = state_with(2);
        state.composer_text.clear();
        state.apply_action(UiAction::TypeText("j".into()));
        assert_eq!(focused(&state), Some("src/f0.rs"));
        assert!(state.composer_text.is_empty());
    }

    #[test]
    fn reviewing_a_file_closes_it() {
        let mut state = state_with(1);
        let review = |reviewed| DiffAction::SetReviewed {
            task_id: "t".into(),
            path: "src/f0.rs".into(),
            reviewed,
        };
        let doc = state.diff_doc("t").unwrap();
        assert!(state.diff_expanded("t", &doc, 0));
        act(&mut state, review(true));
        assert!(!state.diff_expanded("t", &doc, 0));
        assert_eq!(state.diff_items("t", &doc), [DiffItem::File(0), DiffItem::Gap]);
        act(&mut state, review(false));
        assert!(state.diff_expanded("t", &doc, 0));
    }

    #[test]
    fn a_large_diff_opens_only_the_first_files() {
        let mut state = state_with(20);
        let doc = state.diff_doc("t").unwrap();
        let open = (0..20).filter(|i| state.diff_expanded("t", &doc, *i)).count();
        assert_eq!(open, LARGE_DIFF_OPEN);
        let all = |expanded| DiffAction::SetAllExpanded {
            task_id: "t".into(),
            expanded,
        };
        act(&mut state, all(true));
        assert!((0..20).all(|i| state.diff_expanded("t", &doc, i)));
        act(&mut state, all(false));
        assert!((0..20).all(|i| !state.diff_expanded("t", &doc, i)));
    }

    #[test]
    fn low_priority_files_can_be_hidden_and_are_still_reachable() {
        let mut state = state_with(2);
        let low = ChangeGuideFile {
            path: "src/f0.rs".into(),
            tier: ReviewTier::LowPriority,
            ..Default::default()
        };
        let guide = ChangeGuideResponse {
            diff_fingerprint: "one".into(),
            low_priority: ChangeGuideLowPriority {
                files: vec![low],
                ..Default::default()
            },
            ..Default::default()
        };
        state.features.guide.guides.insert("t".into(), guide);
        act(&mut state, DiffAction::SetTier(2));
        let doc = state.diff_doc("t").unwrap();
        assert_eq!(state.diff_visible("t", &doc), [1]);
        act(
            &mut state,
            DiffAction::Show {
                task_id: "t".into(),
                path: "src/f0.rs".into(),
            },
        );
        assert_eq!(state.features.diff.tier, 0);
        assert!(state.diff_expanded("t", &doc, 0));
    }

    #[test]
    fn a_file_without_hunks_shows_why() {
        let mut state = state_with(1);
        let diff = state.task_diffs.get_mut("t").unwrap();
        diff.files.push(GitDiffFile {
            path: "new.bin".into(),
            status: "??".into(),
            ..Default::default()
        });
        let doc = state.diff_doc("t").unwrap();
        assert!(state.diff_items("t", &doc).contains(&DiffItem::Notice(1)));
    }

    #[test]
    fn copying_and_refreshing_do_what_they_say() {
        let mut state = state_with(1);
        assert_eq!(
            act(&mut state, DiffAction::CopyPath("src/f0.rs".into())),
            Some(BackendEffect::Native(NativeAction::CopyText(
                "src/f0.rs".into()
            )))
        );
        assert!(state.features.diff.just_copied("src/f0.rs", state.now_ms));
        let Some(BackendEffect::Api(command)) = act(&mut state, DiffAction::Refresh("t".into()))
        else {
            panic!("expected a request");
        };
        assert_eq!(
            *command,
            ApiCommand::Review(ReviewCommand::Diff { task_id: "t".into() })
        );
    }
}
