use super::domain_network::emerging::derive_emerging_item;
use super::domain_network::paths::{
    match_path_to_domain, normalize_repo_relative_path, resolve_task_repo,
};
use super::review_card::is_reviewable_status;
use super::text::{basename, compare_labels, normalize_posix, parse_timestamp_ms, trim};
use roger_protocol::{
    GitDiffFile, GitDiffResponse, OrchTask, OrchTaskStatus, ProjectRepoIndex, RepoDomainNode,
    RepoSubmodule,
};
use std::cmp::Reverse;
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChangeKind {
    Added,
    #[default]
    Modified,
    Deleted,
}

impl ChangeKind {
    pub fn from_git_status(status: &str) -> Self {
        match trim(status).to_uppercase().as_str() {
            "A" | "?" | "??" | "ADDED" | "UNTRACKED" => Self::Added,
            "D" | "DELETED" => Self::Deleted,
            _ => Self::Modified,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChangeTotals {
    pub additions: usize,
    pub deletions: usize,
    pub added_count: usize,
    pub modified_count: usize,
    pub deleted_count: usize,
    pub files: Vec<GitDiffFile>,
}

impl ChangeTotals {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    pub fn kind(&self) -> ChangeKind {
        match (self.added_count, self.modified_count, self.deleted_count) {
            (1.., 0, 0) => ChangeKind::Added,
            (0, 0, 1..) => ChangeKind::Deleted,
            _ => ChangeKind::Modified,
        }
    }

    fn churn(&self) -> usize {
        self.additions + self.deletions
    }

    fn add(&mut self, file: &GitDiffFile, kind: ChangeKind) {
        self.additions += file.additions;
        self.deletions += file.deletions;
        *match kind {
            ChangeKind::Added => &mut self.added_count,
            ChangeKind::Modified => &mut self.modified_count,
            ChangeKind::Deleted => &mut self.deleted_count,
        } += 1;
        self.files.push(file.clone());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubmoduleImpact {
    pub id: String,
    pub label: String,
    pub path: String,
    pub emerging: bool,
    pub changes: ChangeTotals,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DomainImpact {
    pub domain_id: String,
    pub app_id: Option<String>,
    pub changes: ChangeTotals,
    pub submodules: Vec<SubmoduleImpact>,
}

impl DomainImpact {
    pub fn submodule(&self, id: &str) -> Option<&SubmoduleImpact> {
        self.submodules.iter().find(|sub| sub.id == id)
    }

    pub fn emerging_submodules(&self) -> Vec<&SubmoduleImpact> {
        let mut emerging: Vec<_> = self.submodules.iter().filter(|sub| sub.emerging).collect();
        emerging.sort_by(|a, b| {
            (b.changes.churn().cmp(&a.changes.churn()))
                .then_with(|| compare_labels(&a.label, &b.label))
        });
        emerging
    }

    fn submodule_for(
        &mut self,
        domain: &RepoDomainNode,
        path: &str,
        kind: ChangeKind,
    ) -> Option<&mut SubmoduleImpact> {
        let (id, label, sub_path, emerging) = match match_submodule(domain, path) {
            Some(known) => (
                known.id.clone(),
                known.label.clone(),
                known.path.clone(),
                false,
            ),
            None if kind == ChangeKind::Added => {
                let item = derive_emerging_item(domain, path)?;
                (item.id, item.label, item.path, true)
            }
            None => return None,
        };
        let at = match self.submodules.iter().position(|sub| sub.id == id) {
            Some(at) => at,
            None => {
                self.submodules.push(SubmoduleImpact {
                    id,
                    label,
                    path: sub_path,
                    emerging,
                    changes: ChangeTotals::default(),
                });
                self.submodules.len() - 1
            }
        };
        Some(&mut self.submodules[at])
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeImpact {
    pub repo_id: String,
    pub repo_name: String,
    pub task_id: Option<String>,
    pub title: String,
    pub branch: Option<String>,
    pub total_files: usize,
    pub total_additions: usize,
    pub total_deletions: usize,
    pub total_domains: usize,
    pub domains: Vec<DomainImpact>,
    pub unmapped_files: Vec<GitDiffFile>,
}

impl ChangeImpact {
    pub fn domain(&self, id: &str) -> Option<&DomainImpact> {
        self.domains.iter().find(|domain| domain.domain_id == id)
    }

    pub fn touched_app_ids(&self) -> BTreeSet<&str> {
        self.domains
            .iter()
            .filter_map(|domain| domain.app_id.as_deref())
            .collect()
    }
}

pub fn match_submodule<'a>(domain: &'a RepoDomainNode, path: &str) -> Option<&'a RepoSubmodule> {
    let path = normalize_posix(path);
    let mut best: Option<(usize, &RepoSubmodule)> = None;
    for submodule in &domain.submodules {
        let root = normalize_posix(&submodule.path);
        let contains = !root.is_empty()
            && path
                .strip_prefix(root.as_str())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if contains && best.is_none_or(|(length, _)| root.len() > length) {
            best = Some((root.len(), submodule));
        }
    }
    best.map(|(_, submodule)| submodule)
}

fn sort_by_churn(files: &mut [GitDiffFile]) {
    files.sort_by(|a, b| {
        let churn = |file: &GitDiffFile| file.additions + file.deletions;
        (churn(b).cmp(&churn(a))).then_with(|| compare_labels(&a.path, &b.path))
    });
}

fn first_filled(options: [Option<&str>; 3]) -> Option<&str> {
    options
        .into_iter()
        .flatten()
        .map(trim)
        .find(|text| !text.is_empty())
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ImpactSource<'a> {
    pub task_id: Option<&'a str>,
    pub title: Option<&'a str>,
    pub branch: Option<&'a str>,
}

pub fn compute_change_impact(
    index: &ProjectRepoIndex,
    diff: &GitDiffResponse,
    source: ImpactSource,
) -> ChangeImpact {
    let mut domains: Vec<DomainImpact> = Vec::new();
    let mut unmapped_files = Vec::new();
    for file in &diff.files {
        let path = normalize_repo_relative_path(
            &file.path,
            Some(&index.repo_path),
            diff.repo_root.as_deref(),
        )
        .unwrap_or_else(|| normalize_posix(&file.path));
        let Some(domain) = match_path_to_domain(&index.domains, &path) else {
            unmapped_files.push(file.clone());
            continue;
        };
        let at = domains
            .iter()
            .position(|impact| impact.domain_id == domain.id)
            .unwrap_or_else(|| {
                domains.push(DomainImpact {
                    domain_id: domain.id.clone(),
                    app_id: domain.app_id.clone().filter(|id| !id.is_empty()),
                    changes: ChangeTotals::default(),
                    submodules: Vec::new(),
                });
                domains.len() - 1
            });
        let kind = ChangeKind::from_git_status(&file.status);
        domains[at].changes.add(file, kind);
        if let Some(submodule) = domains[at].submodule_for(domain, &path, kind) {
            submodule.changes.add(file, kind);
        }
    }
    for domain in &mut domains {
        sort_by_churn(&mut domain.changes.files);
        for submodule in &mut domain.submodules {
            sort_by_churn(&mut submodule.changes.files);
        }
    }
    sort_by_churn(&mut unmapped_files);

    ChangeImpact {
        repo_id: index.project_id.clone(),
        repo_name: index.repo_name.clone(),
        task_id: source.task_id.map(str::to_string),
        title: first_filled([source.title, source.branch, diff.branch.as_deref()])
            .unwrap_or("Change Impact")
            .to_string(),
        branch: source
            .branch
            .map(str::to_string)
            .or_else(|| diff.branch.clone()),
        total_files: diff.files.len(),
        total_additions: diff.files.iter().map(|file| file.additions).sum(),
        total_deletions: diff.files.iter().map(|file| file.deletions).sum(),
        total_domains: index.domains.len(),
        domains,
        unmapped_files,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImpactEdgeClass {
    CoChanged,
    OneHop,
    Untouched,
}

pub fn classify_impact_edge(
    from: &str,
    to: &str,
    repo_id: &str,
    impact: Option<&ChangeImpact>,
) -> ImpactEdgeClass {
    let Some(impact) = impact.filter(|impact| impact.repo_id == repo_id) else {
        return ImpactEdgeClass::Untouched;
    };
    match (impact.domain(from).is_some(), impact.domain(to).is_some()) {
        (true, true) => ImpactEdgeClass::CoChanged,
        (false, false) => ImpactEdgeClass::Untouched,
        _ => ImpactEdgeClass::OneHop,
    }
}

fn index_for_root<'a>(root: &str, indexes: &'a [ProjectRepoIndex]) -> Option<&'a ProjectRepoIndex> {
    let clean = |path: &str| normalize_posix(path).to_lowercase();
    let root = clean(root);
    if root.is_empty() {
        return None;
    }
    let named = |name: &str| {
        indexes.iter().find(|index| {
            !name.is_empty()
                && (index.repo_name.to_lowercase() == name
                    || basename(&clean(&index.repo_path)) == name)
        })
    };
    let worktree_repo = root
        .split_once("/worktrees/")
        .and_then(|(_, rest)| rest.split('/').next());
    indexes
        .iter()
        .find(|index| clean(&index.repo_path) == root)
        .or_else(|| named(worktree_repo?))
        .or_else(|| named(basename(&root)))
}

pub fn resolve_diff_index<'a>(
    task: Option<&OrchTask>,
    diff: Option<&GitDiffResponse>,
    indexes: &'a [ProjectRepoIndex],
) -> Option<&'a ProjectRepoIndex> {
    task.and_then(|task| resolve_task_repo(task, indexes))
        .or_else(|| index_for_root(diff?.repo_root.as_deref()?, indexes))
}

pub fn select_impact_tasks<'a>(
    tasks: &'a [OrchTask],
    indexes: &[ProjectRepoIndex],
) -> Vec<&'a OrchTask> {
    let filled = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.is_empty());
    let priority = |task: &OrchTask| match task.status {
        status if is_reviewable_status(status) && !filled(&task.acknowledged_at) => 0,
        OrchTaskStatus::Running | OrchTaskStatus::Shipping => 1,
        OrchTaskStatus::NeedsDecision | OrchTaskStatus::NeedsApproval => 2,
        _ => 3,
    };
    let mut eligible: Vec<&OrchTask> = tasks
        .iter()
        .filter(|task| {
            !filled(&task.merged_at)
                && !matches!(
                    task.status,
                    OrchTaskStatus::Failed | OrchTaskStatus::Cancelled
                )
                && (filled(&task.worktree_path) || filled(&task.branch))
                && resolve_task_repo(task, indexes).is_some()
        })
        .collect();
    eligible.sort_by_cached_key(|task| {
        let updated = parse_timestamp_ms(&task.updated_at).unwrap_or(0);
        (priority(task), Reverse(updated))
    });
    eligible
}
