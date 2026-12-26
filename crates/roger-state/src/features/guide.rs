use crate::logic::review::change_guide::{
    build_review_layout, is_hunk_reviewed, parse_hunk_patch, step_index, toggle_reviewed_hunk,
    ReviewLayout,
};
use crate::logic::review::diff::ParsedDiffFile;
use crate::{AppState, BackendEffect};
use roger_core::{GuideAction, InspectorTab, UiCommand};
use roger_protocol::{ChangeGuideResponse, HunkReview, RankingState, ReviewCommand, ReviewHunk};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

pub const GUIDE_LIST: &str = "guide-items";
const RANKING_POLL_MS: i64 = 4_000;
const CACHED_DOCS: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct GuideState {
    pub guides: HashMap<String, ChangeGuideResponse>,
    viewed: HashMap<String, BTreeSet<String>>,
    open: HashMap<String, BTreeMap<String, bool>>,
    pub focused: Option<(String, String)>,
    wanted: Option<String>,
}

impl GuideState {
    pub fn is_viewed(&self, task_id: &str, key: &str) -> bool {
        self.viewed
            .get(task_id)
            .is_some_and(|keys| keys.contains(key))
    }

    pub fn is_reviewed(&self, task_id: &str, hunk: &ReviewHunk) -> bool {
        self.is_viewed(task_id, &hunk.key) || self.is_viewed(task_id, &hunk.path)
    }

    pub fn is_open(&self, task_id: &str, key: &str, fallback: bool) -> bool {
        self.open
            .get(task_id)
            .and_then(|keys| keys.get(key))
            .copied()
            .unwrap_or(fallback)
    }
}

#[derive(Debug, Default)]
pub struct GuideDoc {
    pub layout: ReviewLayout,
    pub parsed: Vec<Option<ParsedDiffFile>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideList {
    Rest(usize),
    Unranked,
    More,
}

impl GuideList {
    pub fn key(self, review: &HunkReview) -> String {
        match self {
            Self::Rest(story) => format!(
                "{}:rest",
                review.stories.get(story).map_or("", |s| s.id.as_str())
            ),
            Self::Unranked => "unranked".to_string(),
            Self::More => "more".to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideItem {
    Head,
    NothingToReview,
    NoneStandOut,
    Story(usize),
    AllReviewed,
    Path(usize),
    Card {
        hunk: usize,
        show_path: bool,
    },
    Why(usize),
    Line {
        hunk: usize,
        section: usize,
        line: Option<usize>,
    },
    NoPatch(usize),
    ListHead(GuideList),
    Keys,
    Gap,
}

type DocCache = HashMap<String, (u64, Arc<GuideDoc>)>;

static DOCS: LazyLock<Mutex<DocCache>> = LazyLock::new(Mutex::default);

fn build_doc(review: &HunkReview) -> GuideDoc {
    GuideDoc {
        layout: build_review_layout(review),
        parsed: review
            .hunks
            .iter()
            .map(|hunk| parse_hunk_patch(&hunk.path, &hunk.patch))
            .collect(),
    }
}

impl AppState {
    pub fn guide_doc(&self, task_id: &str) -> Option<Arc<GuideDoc>> {
        let guide = self.features.guide.guides.get(task_id)?;
        let mut hasher = DefaultHasher::new();
        (&guide.diff_fingerprint, &guide.generated_at).hash(&mut hasher);
        guide.review.state.hash(&mut hasher);
        for hunk in &guide.review.hunks {
            (&hunk.key, hunk.verdict, hunk.level, &hunk.patch).hash(&mut hasher);
        }
        for story in &guide.review.stories {
            (&story.id, &story.hunk_keys).hash(&mut hasher);
        }
        let fingerprint = hasher.finish();
        let mut docs = DOCS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, doc)) = docs.get(task_id).filter(|(known, _)| *known == fingerprint) {
            return Some(doc.clone());
        }
        let doc = Arc::new(build_doc(&guide.review));
        if docs.len() >= CACHED_DOCS {
            docs.clear();
        }
        docs.insert(task_id.to_string(), (fingerprint, doc.clone()));
        Some(doc)
    }

    pub fn guide_reviewed_count(&self, task_id: &str, doc: &GuideDoc) -> usize {
        let Some(guide) = self.features.guide.guides.get(task_id) else {
            return 0;
        };
        doc.layout
            .to_review
            .iter()
            .filter(|i| {
                self.features
                    .guide
                    .is_reviewed(task_id, &guide.review.hunks[**i])
            })
            .count()
    }

    pub fn guide_items(&self, task_id: &str, doc: &GuideDoc) -> Vec<GuideItem> {
        let Some(guide) = self.features.guide.guides.get(task_id) else {
            return Vec::new();
        };
        let review = &guide.review;
        let layout = &doc.layout;
        let mut items = vec![GuideItem::Head];
        if layout.total == 0 {
            items.push(GuideItem::NothingToReview);
            return items;
        }
        if layout.to_review.is_empty() && review.state != RankingState::Pending {
            items.push(GuideItem::NoneStandOut);
        }
        for (story, view) in layout.stories.iter().enumerate() {
            items.push(GuideItem::Gap);
            items.push(GuideItem::Story(story));
            if view.files.is_empty() {
                items.push(GuideItem::AllReviewed);
            }
            for file in &view.files {
                if let Some(first) = file.hunks.first() {
                    items.push(GuideItem::Path(*first));
                }
                for hunk in &file.hunks {
                    let reviewed = self
                        .features
                        .guide
                        .is_reviewed(task_id, &review.hunks[*hunk]);
                    self.push_card(&mut items, task_id, doc, review, *hunk, false, !reviewed);
                }
            }
            self.push_list(
                &mut items,
                task_id,
                doc,
                review,
                GuideList::Rest(story),
                &view.rest,
            );
        }
        self.push_list(
            &mut items,
            task_id,
            doc,
            review,
            GuideList::Unranked,
            &layout.unranked,
        );
        self.push_list(
            &mut items,
            task_id,
            doc,
            review,
            GuideList::More,
            &layout.more,
        );
        if !layout.to_review.is_empty() {
            items.push(GuideItem::Keys);
        }
        items
    }

    fn push_list(
        &self,
        items: &mut Vec<GuideItem>,
        task_id: &str,
        doc: &GuideDoc,
        review: &HunkReview,
        list: GuideList,
        hunks: &[usize],
    ) {
        if hunks.is_empty() {
            return;
        }
        items.push(GuideItem::Gap);
        items.push(GuideItem::ListHead(list));
        if self
            .features
            .guide
            .is_open(task_id, &list.key(review), false)
        {
            for hunk in hunks {
                self.push_card(items, task_id, doc, review, *hunk, true, false);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_card(
        &self,
        items: &mut Vec<GuideItem>,
        task_id: &str,
        doc: &GuideDoc,
        review: &HunkReview,
        hunk: usize,
        show_path: bool,
        open_by_default: bool,
    ) {
        let data = &review.hunks[hunk];
        items.push(GuideItem::Card { hunk, show_path });
        if data.reason.is_some() || data.rule.is_some() || data.off_task.is_some() {
            items.push(GuideItem::Why(hunk));
        }
        if !self
            .features
            .guide
            .is_open(task_id, &data.key, open_by_default)
        {
            return;
        }
        let Some(file) = doc.parsed.get(hunk).and_then(Option::as_ref) else {
            items.push(GuideItem::NoPatch(hunk));
            return;
        };
        for (section, lines) in file.hunks.iter().enumerate() {
            let row = |line| GuideItem::Line {
                hunk,
                section,
                line,
            };
            items.push(row(None));
            items.extend((0..lines.lines.len()).map(|line| row(Some(line))));
        }
    }

    pub(crate) fn want_guide(&mut self) {
        if self.inspector_tab == InspectorTab::ReviewGuide {
            self.features.guide.wanted = self.inspector_task_id.clone();
        }
    }

    pub(crate) fn guide_loaded(&mut self, task_id: &str, guide: ChangeGuideResponse) {
        self.features
            .guide
            .viewed
            .entry(task_id.to_string())
            .or_insert_with(|| guide.reviewed_files.iter().cloned().collect());
        let generate = guide.available
            && guide.review.state == RankingState::NotGenerated
            && !guide.changed_files.is_empty();
        self.features
            .guide
            .guides
            .insert(task_id.to_string(), guide);
        if self.features.guide.wanted.as_deref() != Some(task_id) {
            return;
        }
        self.features.guide.wanted = None;
        if generate {
            let task_id = task_id.to_string();
            let command = ReviewCommand::GenerateGuide { task_id };
            if !self.read_only {
                self.enqueue(command);
            }
        }
    }

    pub(crate) fn poll_guide(&mut self) {
        if self.inspector_tab != InspectorTab::ReviewGuide {
            return;
        }
        let Some(task_id) = self.inspector_task_id.clone() else {
            return;
        };
        let pending = self
            .features
            .guide
            .guides
            .get(&task_id)
            .is_some_and(|guide| guide.review.state == RankingState::Pending);
        if pending && self.poll_due(&format!("guide:{task_id}"), RANKING_POLL_MS) {
            self.enqueue(ReviewCommand::Guide { task_id });
        }
    }

    pub(crate) fn guide_key(&mut self, key: &str) -> Option<Option<BackendEffect>> {
        let task_id = self.inspector_task_id.clone()?;
        let action = match key {
            "j" => GuideAction::Step {
                task_id,
                forward: true,
            },
            "k" => GuideAction::Step {
                task_id,
                forward: false,
            },
            "v" => GuideAction::ReviewFocused(task_id),
            _ => return None,
        };
        Some(self.apply_guide(action))
    }

    fn focused_hunk(&self, task_id: &str) -> Option<&str> {
        self.features
            .guide
            .focused
            .as_ref()
            .filter(|(task, _)| task == task_id)
            .map(|(_, key)| key.as_str())
    }

    fn toggle_hunk(&mut self, task_id: &str, key: &str) {
        let Some(guide) = self.features.guide.guides.get(task_id) else {
            return;
        };
        let hunks = &guide.review.hunks;
        let Some(hunk) = hunks.iter().find(|hunk| hunk.key == key) else {
            return;
        };
        let viewed: Vec<String> = self
            .features
            .guide
            .viewed
            .get(task_id)
            .map(|keys| keys.iter().cloned().collect())
            .unwrap_or_default();
        let was: HashSet<String> = viewed.iter().cloned().collect();
        let open = is_hunk_reviewed(&was, hunk);
        let next = toggle_reviewed_hunk(&viewed, hunk, hunks);
        self.features
            .guide
            .viewed
            .insert(task_id.to_string(), next.into_iter().collect());
        self.features
            .guide
            .open
            .entry(task_id.to_string())
            .or_default()
            .insert(key.to_string(), open);
    }

    fn focus_hunk(&mut self, task_id: &str, hunk: usize) -> Option<BackendEffect> {
        let doc = self.guide_doc(task_id)?;
        let key = self.features.guide.guides.get(task_id)?.review.hunks[hunk]
            .key
            .clone();
        let row = self
            .guide_items(task_id, &doc)
            .iter()
            .position(|item| matches!(item, GuideItem::Card { hunk: h, .. } if *h == hunk))?;
        self.features.guide.focused = Some((task_id.to_string(), key));
        self.pending_effects
            .push(BackendEffect::Ui(UiCommand::Focus {
                id: format!("guide-card-{hunk}"),
            }));
        Some(BackendEffect::Ui(UiCommand::ScrollToRow {
            id: GUIDE_LIST.into(),
            row,
        }))
    }

    fn step_hunk(&mut self, task_id: &str, forward: bool) -> Option<BackendEffect> {
        let doc = self.guide_doc(task_id)?;
        let guide = self.features.guide.guides.get(task_id)?;
        let order = &doc.layout.to_review;
        let current = self
            .focused_hunk(task_id)
            .and_then(|key| order.iter().position(|i| guide.review.hunks[*i].key == key));
        let next = step_index(current, if forward { 1 } else { -1 }, order.len())?;
        self.focus_hunk(task_id, order[next])
    }

    fn review_focused(&mut self, task_id: &str) -> Option<BackendEffect> {
        let doc = self.guide_doc(task_id)?;
        let guide = self.features.guide.guides.get(task_id)?;
        let order = &doc.layout.to_review;
        let key = self.focused_hunk(task_id)?.to_string();
        let current = order
            .iter()
            .position(|i| guide.review.hunks[*i].key == key)?;
        let marking = !self
            .features
            .guide
            .is_reviewed(task_id, &guide.review.hunks[order[current]]);
        let next = order.get(current + 1).copied().filter(|_| marking);
        self.toggle_hunk(task_id, &key);
        self.focus_hunk(task_id, next?)
    }

    pub(crate) fn apply_guide(&mut self, action: GuideAction) -> Option<BackendEffect> {
        match action {
            GuideAction::Load(task_id) => self.request(ReviewCommand::Guide { task_id }),
            GuideAction::Generate(task_id) => {
                self.request(ReviewCommand::GenerateGuide { task_id })
            }
            GuideAction::SetViewed {
                task_id,
                key,
                viewed,
            } => {
                let keys = self.features.guide.viewed.entry(task_id).or_default();
                if viewed {
                    keys.insert(key);
                } else {
                    keys.remove(&key);
                }
                None
            }
            GuideAction::ToggleReviewed { task_id, key } => {
                self.toggle_hunk(&task_id, &key);
                self.features.guide.focused = Some((task_id, key));
                None
            }
            GuideAction::SetOpen { task_id, key, open } => {
                self.features
                    .guide
                    .open
                    .entry(task_id)
                    .or_default()
                    .insert(key, open);
                None
            }
            GuideAction::Step { task_id, forward } => self.step_hunk(&task_id, forward),
            GuideAction::ReviewFocused(task_id) => self.review_focused(&task_id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ConnectionStatus;
    use roger_protocol::{ApiCommand, GitDiffFile, HunkVerdict, ReviewStory};

    fn hunk(key: &str, path: &str, verdict: HunkVerdict) -> ReviewHunk {
        ReviewHunk {
            key: key.into(),
            path: path.into(),
            verdict,
            patch: "@@ -1,1 +1,2 @@\n a\n+b\n".into(),
            ..ReviewHunk::default()
        }
    }

    fn guide() -> ChangeGuideResponse {
        ChangeGuideResponse {
            available: true,
            review: HunkReview {
                hunks: vec![
                    hunk("a", "pay.rs", HunkVerdict::Review),
                    hunk("b", "report.rs", HunkVerdict::Review),
                    hunk("c", "notes.md", HunkVerdict::Mechanical),
                ],
                stories: vec![ReviewStory {
                    id: "s".into(),
                    title: "Payments".into(),
                    hunk_keys: vec!["a".into(), "b".into(), "c".into()],
                    ..ReviewStory::default()
                }],
                ..HunkReview::default()
            },
            ..ChangeGuideResponse::default()
        }
    }

    fn live() -> AppState {
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.inspector_task_id = Some("t".into());
        state.inspector_tab = InspectorTab::ReviewGuide;
        state
    }

    fn asked(effects: &[BackendEffect]) -> Vec<String> {
        effects
            .iter()
            .filter_map(|effect| match effect {
                BackendEffect::Api(command) => Some(command.request().key()),
                _ => None,
            })
            .collect()
    }

    fn key_of(command: ReviewCommand) -> String {
        ApiCommand::from(command).request().key()
    }

    #[test]
    fn opening_the_tab_generates_a_missing_guide_once() {
        let mut state = live();
        state.want_guide();
        let missing = ChangeGuideResponse {
            available: true,
            changed_files: vec![GitDiffFile::default()],
            review: HunkReview {
                state: RankingState::NotGenerated,
                ..HunkReview::default()
            },
            ..ChangeGuideResponse::default()
        };
        state.guide_loaded("t", missing.clone());
        let generate = key_of(ReviewCommand::GenerateGuide {
            task_id: "t".into(),
        });
        assert_eq!(asked(&state.take_effects()), vec![generate]);
        state.guide_loaded("t", missing);
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn a_guide_read_for_the_diff_generates_nothing() {
        let mut state = live();
        state.inspector_tab = InspectorTab::Diff;
        state.want_guide();
        state.guide_loaded(
            "t",
            ChangeGuideResponse {
                available: true,
                changed_files: vec![GitDiffFile::default()],
                review: HunkReview {
                    state: RankingState::NotGenerated,
                    ..HunkReview::default()
                },
                ..ChangeGuideResponse::default()
            },
        );
        assert!(state.take_effects().is_empty());
    }

    #[test]
    fn keys_move_over_the_changes_to_review_and_mark_them() {
        let mut state = live();
        state.guide_loaded("t", guide());
        assert!(state.guide_key("x").is_none());
        state.guide_key("j");
        assert_eq!(state.focused_hunk("t"), Some("a"));
        state.guide_key("j");
        state.guide_key("j");
        assert_eq!(state.focused_hunk("t"), Some("b"));
        state.guide_key("k");
        state.guide_key("v");
        assert!(state.features.guide.is_viewed("t", "a"));
        assert!(!state.features.guide.is_open("t", "a", true));
        assert_eq!(state.focused_hunk("t"), Some("b"));
        state.guide_key("k");
        state.guide_key("v");
        assert!(!state.features.guide.is_viewed("t", "a"));
        assert_eq!(state.focused_hunk("t"), Some("a"));
    }

    #[test]
    fn a_reviewed_change_and_a_closed_list_show_no_code() {
        let mut state = live();
        state.guide_loaded("t", guide());
        let doc = state.guide_doc("t").expect("doc");
        let lines = |state: &AppState| {
            state
                .guide_items("t", &doc)
                .iter()
                .filter(|item| matches!(item, GuideItem::Line { .. }))
                .count()
        };
        assert_eq!(lines(&state), 6);
        state.apply_guide(GuideAction::ToggleReviewed {
            task_id: "t".into(),
            key: "a".into(),
        });
        assert_eq!(lines(&state), 3);
        state.apply_guide(GuideAction::SetOpen {
            task_id: "t".into(),
            key: "s:rest".into(),
            open: true,
        });
        assert_eq!(lines(&state), 3);
        assert!(state.guide_items("t", &doc).contains(&GuideItem::Card {
            hunk: 2,
            show_path: true
        }));
    }

    #[test]
    fn a_path_reviewed_on_the_server_unfolds_into_the_other_changes() {
        let mut state = live();
        let mut reply = guide();
        reply.review.hunks[1].path = "pay.rs".into();
        reply.reviewed_files = vec!["pay.rs".into()];
        state.guide_loaded("t", reply);
        state.apply_guide(GuideAction::ToggleReviewed {
            task_id: "t".into(),
            key: "a".into(),
        });
        assert!(!state.features.guide.is_viewed("t", "pay.rs"));
        assert!(state.features.guide.is_viewed("t", "b"));
        assert!(!state.features.guide.is_viewed("t", "a"));
    }

    #[test]
    fn a_pending_ranking_is_read_again_every_four_seconds() {
        let mut state = live();
        let mut reply = guide();
        reply.review.state = RankingState::Pending;
        state.guide_loaded("t", reply);
        for (at, expected) in [(1_000, 0), (2_000, 0), (5_500, 1)] {
            state.now_ms = at;
            state.poll_guide();
            assert_eq!(state.take_effects().len(), expected, "at {at}");
        }
    }
}
