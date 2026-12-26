use super::emerging::derive_emerging_item;
use super::paths::{match_domain_index, normalize_repo_relative_path};
use super::tool_calls::{
    classify_tool_call, extract_tool_call_paths, is_file_creation, ActionKind,
};
use crate::logic::review::text::{compare_labels, push_unique, utf16_len, utf16_prefix};
use roger_protocol::{OrchTask, OrchTaskStatus, ProjectRepoIndex, RepoDomainNode, ToolCallRecord};
use std::collections::{BTreeSet, HashSet};

const MAX_TOUCHED_FILES: usize = 14;
const MAX_RECENT_ACTIONS: usize = 12;
const GOAL_SCAN_CHARS: usize = 320;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SynapseKind {
    Read,
    Edit,
}

/// What a running or waiting task has streamed so far.
#[derive(Debug, Clone, Copy, Default)]
pub struct LiveTaskActivity<'a> {
    pub activity: Option<&'a str>,
    pub tool_calls: &'a [ToolCallRecord],
    pub modified_files: &'a [String],
    pub added_files: &'a [String],
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecentAction {
    pub task_id: String,
    pub kind: ActionKind,
    pub label: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmergingSubmodule {
    pub id: String,
    pub label: String,
    pub path: String,
    pub files: Vec<String>,
    pub task_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DomainActivity {
    /// Live tasks whose latest touched domain is this one.
    pub stationed_task_ids: Vec<String>,
    pub touched_by_task_ids: Vec<String>,
    pub editing_task_ids: Vec<String>,
    pub reads: usize,
    pub edits: usize,
    pub execs: usize,
    pub ops_count: usize,
    /// Activity intensity in `0.0..=1.0`.
    pub heat: f64,
    pub ops_per_min: usize,
    pub touched_files: Vec<String>,
    pub emerging: Vec<EmergingSubmodule>,
    pub recent_actions: Vec<RecentAction>,
    /// Two or more threads work here and at least one edits, or two are stationed here.
    pub overlap_risk: bool,
    pub overlap_task_ids: Vec<String>,
}

/// Movement of threads between two domains, in the latest direction seen.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveTransition {
    pub from: String,
    pub to: String,
    pub kind: SynapseKind,
    pub task_ids: Vec<String>,
    pub count: usize,
}

impl LiveTransition {
    pub(super) fn connects(&self, a: &str, b: &str) -> bool {
        (self.from == a && self.to == b) || (self.from == b && self.to == a)
    }
}

pub(super) fn is_live(task: &OrchTask) -> bool {
    task.status == OrchTaskStatus::Running
}

pub(super) fn is_overlap_eligible(task: &OrchTask) -> bool {
    matches!(
        task.status,
        OrchTaskStatus::Running | OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval
    )
}

/// Best guess at a task's domain from its words, for tasks that have not named a file yet.
pub(super) fn infer_domain(
    domains: &[RepoDomainNode],
    activity: Option<&str>,
    title: &str,
    goal: &str,
) -> Option<usize> {
    let haystack = format!(
        "{} {title} {}",
        activity.unwrap_or(""),
        utf16_prefix(goal, GOAL_SCAN_CHARS)
    )
    .to_lowercase();
    let mut best = None;
    let mut best_score = 0;
    for (index, domain) in domains.iter().enumerate() {
        let label = domain.label.to_lowercase();
        let label_hits = label
            .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
            .filter(|token| token.len() >= 3 && haystack.contains(token))
            .count();
        let id_hits = domain
            .id
            .split('-')
            .filter(|token| utf16_len(token) >= 3 && haystack.contains(token))
            .count();
        let entry_hits = domain
            .entry_points
            .iter()
            .filter_map(|entry| entry.rsplit('/').next())
            .map(str::to_lowercase)
            .filter(|file| utf16_len(file) >= 5 && haystack.contains(file.as_str()))
            .count();
        let score = label_hits * 3 + id_hits * 2 + entry_hits * 5;
        if score > best_score {
            best_score = score;
            best = Some(index);
        }
    }
    best.or((!domains.is_empty()).then_some(0))
}

struct EmergingDraft {
    id: String,
    label: String,
    path: String,
    files: BTreeSet<String>,
    task_ids: Vec<String>,
}

#[derive(Default)]
struct DomainDraft {
    activity: DomainActivity,
    files: HashSet<String>,
    emerging: Vec<EmergingDraft>,
}

impl DomainDraft {
    fn add_file(&mut self, path: &str) -> bool {
        let is_new = self.files.insert(path.to_string());
        if is_new && self.activity.touched_files.len() < MAX_TOUCHED_FILES {
            self.activity.touched_files.push(path.to_string());
        }
        is_new
    }

    fn add_emerging(&mut self, domain: &RepoDomainNode, path: &str, task_id: &str) {
        let Some(item) = derive_emerging_item(domain, path) else {
            return;
        };
        let at = self
            .emerging
            .iter()
            .position(|known| known.id == item.id)
            .unwrap_or_else(|| {
                self.emerging.push(EmergingDraft {
                    id: item.id,
                    label: item.label,
                    path: item.path,
                    files: BTreeSet::new(),
                    task_ids: Vec::new(),
                });
                self.emerging.len() - 1
            });
        self.emerging[at].files.insert(path.to_string());
        push_unique(&mut self.emerging[at].task_ids, task_id);
    }

    fn finish(self) -> DomainActivity {
        let mut activity = self.activity;
        activity.emerging = self
            .emerging
            .into_iter()
            .map(|draft| EmergingSubmodule {
                id: draft.id,
                label: draft.label,
                path: draft.path,
                files: draft.files.into_iter().collect(),
                task_ids: draft.task_ids,
            })
            .collect();
        activity.emerging.sort_by(|a, b| {
            (b.files.len().cmp(&a.files.len())).then_with(|| compare_labels(&a.label, &b.label))
        });

        let stationed = activity.stationed_task_ids.len();
        activity.overlap_risk = stationed >= 2
            || (activity.touched_by_task_ids.len() >= 2 && !activity.editing_task_ids.is_empty());
        if activity.overlap_risk {
            for id in activity
                .editing_task_ids
                .iter()
                .chain(&activity.stationed_task_ids)
                .chain(&activity.touched_by_task_ids)
            {
                push_unique(&mut activity.overlap_task_ids, id);
            }
        }

        let hundredths =
            activity.edits * 22 + activity.reads * 8 + activity.execs * 6 + stationed * 34;
        activity.heat = hundredths.min(100) as f64 / 100.0;
        activity.ops_per_min = (activity.ops_count as f64 * 1.4).round() as usize;
        activity
    }
}

/// Maps task telemetry onto one repo's domains.
struct ActivityMapper<'a> {
    index: &'a ProjectRepoIndex,
    domains: Vec<DomainDraft>,
    transitions: Vec<LiveTransition>,
}

impl ActivityMapper<'_> {
    fn record_move(&mut self, from: Option<usize>, to: usize, kind: SynapseKind, task_id: &str) {
        let Some(from) = from.filter(|from| *from != to) else {
            return;
        };
        let (from, to) = (&self.index.domains[from].id, &self.index.domains[to].id);
        match self
            .transitions
            .iter_mut()
            .find(|known| known.connects(from, to))
        {
            Some(known) => {
                known.from.clone_from(from);
                known.to.clone_from(to);
                if kind == SynapseKind::Edit {
                    known.kind = kind;
                }
                push_unique(&mut known.task_ids, task_id);
                known.count += 1;
            }
            None => self.transitions.push(LiveTransition {
                from: from.clone(),
                to: to.clone(),
                kind,
                task_ids: vec![task_id.to_string()],
                count: 1,
            }),
        }
    }

    /// Records worktree files as edits and returns the last domain touched.
    fn record_worktree_files(
        &mut self,
        task: &OrchTask,
        files: &[String],
        added: bool,
        mut latest: Option<usize>,
    ) -> Option<usize> {
        let index = self.index;
        for file in files {
            let path = normalize_repo_relative_path(
                file,
                Some(&index.repo_path),
                task.worktree_path.as_deref(),
            )
            .unwrap_or_else(|| file.clone());
            let Some(at) = match_domain_index(&index.domains, &path) else {
                continue;
            };
            let draft = &mut self.domains[at];
            if added {
                draft.add_emerging(&index.domains[at], &path, &task.id);
            }
            if draft.add_file(&path) {
                draft.activity.edits += 1;
                draft.activity.ops_count += 2;
            }
            push_unique(&mut draft.activity.touched_by_task_ids, &task.id);
            push_unique(&mut draft.activity.editing_task_ids, &task.id);
            self.record_move(latest, at, SynapseKind::Edit, &task.id);
            latest = Some(at);
        }
        latest
    }

    fn record_tool_call(
        &mut self,
        task: &OrchTask,
        live: LiveTaskActivity,
        call: &ToolCallRecord,
        mut latest: Option<usize>,
    ) -> Option<usize> {
        let index = self.index;
        let kind = classify_tool_call(call);
        let creates = is_file_creation(call);
        let paths =
            extract_tool_call_paths(call, Some(&index.repo_path), task.worktree_path.as_deref());
        let mut matched: Vec<usize> = Vec::new();
        for path in &paths {
            let Some(at) = match_domain_index(&index.domains, path) else {
                continue;
            };
            if !matched.contains(&at) {
                matched.push(at);
            }
            self.domains[at].add_file(path);
            if creates {
                self.domains[at].add_emerging(&index.domains[at], path, &task.id);
            }
        }
        if matched.is_empty() && is_live(task) {
            let title = first_filled(&[&call.title, &task.title]);
            matched.extend(infer_domain(
                &index.domains,
                current_activity(task, live),
                title,
                &task.goal,
            ));
        }

        for at in matched {
            let activity = &mut self.domains[at].activity;
            let (counter, weight) = match kind {
                ActionKind::Edit => (&mut activity.edits, 3),
                ActionKind::Exec => (&mut activity.execs, 1),
                ActionKind::Read => (&mut activity.reads, 1),
            };
            *counter += 1;
            activity.ops_count += weight;
            if kind == ActionKind::Edit {
                push_unique(&mut activity.editing_task_ids, &task.id);
            }
            push_unique(&mut activity.touched_by_task_ids, &task.id);
            if activity.recent_actions.len() < MAX_RECENT_ACTIONS {
                activity.recent_actions.push(RecentAction {
                    task_id: task.id.clone(),
                    kind,
                    label: first_filled(&[&call.title, &call.kind, kind.as_str()]).to_string(),
                    path: paths.first().cloned(),
                });
            }
            let flow = match kind {
                ActionKind::Edit => SynapseKind::Edit,
                ActionKind::Read | ActionKind::Exec => SynapseKind::Read,
            };
            self.record_move(latest, at, flow, &task.id);
            latest = Some(at);
        }
        latest
    }

    fn record_task(&mut self, task: &OrchTask, live: LiveTaskActivity) {
        let mut latest = self.record_worktree_files(task, live.added_files, true, None);
        latest = self.record_worktree_files(task, live.modified_files, false, latest);
        for call in live.tool_calls {
            latest = self.record_tool_call(task, live, call, latest);
        }
        if !is_live(task) {
            return;
        }
        let station = latest.or_else(|| {
            infer_domain(
                &self.index.domains,
                current_activity(task, live),
                &task.title,
                &task.goal,
            )
        });
        if let Some(at) = station {
            let activity = &mut self.domains[at].activity;
            push_unique(&mut activity.stationed_task_ids, &task.id);
            push_unique(&mut activity.touched_by_task_ids, &task.id);
            activity.ops_count = activity.ops_count.max(1);
        }
    }
}

fn first_filled<'a>(options: &[&'a str]) -> &'a str {
    options
        .iter()
        .find(|text| !text.is_empty())
        .copied()
        .unwrap_or("")
}

fn current_activity<'a>(task: &'a OrchTask, live: LiveTaskActivity<'a>) -> Option<&'a str> {
    live.activity
        .filter(|text| !text.is_empty())
        .or(task.current_activity.as_deref())
}

/// Activity per domain, in `index.domains` order, plus the moves between domains.
pub(super) fn map_activity<'a>(
    index: &ProjectRepoIndex,
    tasks: impl Iterator<Item = (&'a OrchTask, LiveTaskActivity<'a>)>,
) -> (Vec<DomainActivity>, Vec<LiveTransition>) {
    let mut mapper = ActivityMapper {
        index,
        domains: index
            .domains
            .iter()
            .map(|_| DomainDraft::default())
            .collect(),
        transitions: Vec::new(),
    };
    for (task, live) in tasks {
        mapper.record_task(task, live);
    }
    let activity = mapper
        .domains
        .into_iter()
        .map(DomainDraft::finish)
        .collect();
    (activity, mapper.transitions)
}
