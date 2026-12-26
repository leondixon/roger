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
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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

/// Totals and files of a domain or submodule that a diff touches.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ChangeTotals {
    pub additions: usize,
    pub deletions: usize,
    pub added_count: usize,
    pub modified_count: usize,
    pub deleted_count: usize,
    /// Largest change first.
    pub files: Vec<GitDiffFile>,
}

impl ChangeTotals {
    pub fn file_count(&self) -> usize {
        self.files.len()
    }

    /// Added or deleted only when every file is; anything mixed is modified.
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
    /// Added by this diff and not in the index yet.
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

    /// New submodules, largest change first.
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

/// Which domains of a repo a diff touches.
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
    /// Touched domains, in the order the diff reaches them.
    pub domains: Vec<DomainImpact>,
    /// Files outside every domain, largest change first.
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

/// Submodule with the longest path that contains the file.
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

/// Projects a diff onto a repo's domains and submodules.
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

/// How an edge between two domains relates to the change shown on the graph.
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

/// Repo index for a task, falling back to the root its diff was taken from.
pub fn resolve_diff_index<'a>(
    task: Option<&OrchTask>,
    diff: Option<&GitDiffResponse>,
    indexes: &'a [ProjectRepoIndex],
) -> Option<&'a ProjectRepoIndex> {
    task.and_then(|task| resolve_task_repo(task, indexes))
        .or_else(|| index_for_root(diff?.repo_root.as_deref()?, indexes))
}

/// Tasks worth offering in the change impact picker: on a branch of an indexed repo, not merged and
/// not failed. Pending reviews come first, then running, then waiting, newest first within each.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::test_support::{domain, edge, task};

    fn in_app(
        node: RepoDomainNode,
        app_id: &str,
        submodules: &[(&str, &str, &str)],
    ) -> RepoDomainNode {
        RepoDomainNode {
            app_id: Some(app_id.into()),
            submodules: submodules
                .iter()
                .map(|(id, label, path)| RepoSubmodule {
                    id: id.to_string(),
                    label: label.to_string(),
                    path: path.to_string(),
                    file_count: 3,
                })
                .collect(),
            ..node
        }
    }

    fn index() -> ProjectRepoIndex {
        let orchestrator = "src/lib/components/orchestrator";
        ProjectRepoIndex {
            project_id: "proj_roger".into(),
            repo_name: "roger".into(),
            repo_path: "/Users/dev/roger".into(),
            is_monorepo: true,
            domains: vec![
                in_app(
                    domain(
                        "ui-orch",
                        "Orchestrator UI",
                        "ui",
                        "src/lib/components/orchestrator/**",
                    ),
                    "app_web",
                    &[
                        ("sub_orch_root", "Orchestrator", orchestrator),
                        (
                            "sub_orch_graph",
                            "Graph",
                            "src/lib/components/orchestrator/graph",
                        ),
                    ],
                ),
                in_app(
                    domain("core-lib", "Core Lib", "core", "src/lib/**"),
                    "app_web",
                    &[],
                ),
                in_app(
                    domain("backend-api", "Backend API", "api", "backend/src/**"),
                    "app_backend",
                    &[("sub_http", "HTTP", "backend/src/http")],
                ),
                in_app(domain("docs", "Docs", "docs", "docs/**"), "app_docs", &[]),
            ],
            edges: vec![
                edge("ui-orch", "core-lib", "uses"),
                edge("core-lib", "backend-api", "calls"),
                edge("backend-api", "docs", "documents"),
            ],
            ..ProjectRepoIndex::default()
        }
    }

    fn diff(files: &[(&str, &str, usize, usize)]) -> GitDiffResponse {
        GitDiffResponse {
            available: true,
            repo_root: Some("/Users/dev/roger".into()),
            files: files
                .iter()
                .map(|(path, status, additions, deletions)| GitDiffFile {
                    path: path.to_string(),
                    status: status.to_string(),
                    additions: *additions,
                    deletions: *deletions,
                    truncated: false,
                })
                .collect(),
            ..GitDiffResponse::default()
        }
    }

    fn paths(files: &[GitDiffFile]) -> Vec<&str> {
        files.iter().map(|file| file.path.as_str()).collect()
    }

    #[test]
    fn git_status_codes_map_to_kinds() {
        for status in ["A", "?", "??", "added", "untracked"] {
            assert_eq!(ChangeKind::from_git_status(status), ChangeKind::Added);
        }
        for status in ["D", "deleted"] {
            assert_eq!(ChangeKind::from_git_status(status), ChangeKind::Deleted);
        }
        for status in ["M", "R100", ""] {
            assert_eq!(ChangeKind::from_git_status(status), ChangeKind::Modified);
        }
    }

    #[test]
    fn mixed_changes_count_as_modified() {
        let kind = |added_count, modified_count, deleted_count| {
            ChangeTotals {
                added_count,
                modified_count,
                deleted_count,
                ..ChangeTotals::default()
            }
            .kind()
        };
        assert_eq!(kind(3, 0, 0), ChangeKind::Added);
        assert_eq!(kind(0, 0, 2), ChangeKind::Deleted);
        assert_eq!(kind(1, 0, 1), ChangeKind::Modified);
        assert_eq!(kind(2, 1, 0), ChangeKind::Modified);
        assert_eq!(kind(0, 4, 0), ChangeKind::Modified);
    }

    #[test]
    fn the_longest_submodule_path_wins() {
        let index = index();
        let matched = |path| match_submodule(&index.domains[0], path).map(|sub| sub.id.as_str());
        assert_eq!(
            matched("src/lib/components/orchestrator/graph/Canvas.svelte"),
            Some("sub_orch_graph")
        );
        assert_eq!(
            matched("src/lib/components/orchestrator/RepoDomainNetwork.svelte"),
            Some("sub_orch_root")
        );
        assert_eq!(matched("other/file.ts"), None);
    }

    #[test]
    fn a_diff_maps_onto_domains_submodules_and_apps() {
        let diff = diff(&[
            (
                "src/lib/components/orchestrator/graph/Node.svelte",
                "M",
                12,
                4,
            ),
            (
                "src/lib/components/orchestrator/RepoDomainNetwork.svelte",
                "M",
                80,
                15,
            ),
            ("src/lib/newFeature/engine.ts", "A", 65, 0),
            ("backend/src/http/old.rs", "D", 0, 30),
            ("README.md", "M", 3, 1),
        ]);
        let impact = compute_change_impact(
            &index(),
            &diff,
            ImpactSource {
                task_id: Some("otask_1"),
                title: Some("Impact visualizer"),
                branch: Some("roger/impact"),
            },
        );
        assert_eq!(impact.repo_id, "proj_roger");
        assert_eq!(impact.title, "Impact visualizer");
        assert_eq!(impact.total_files, 5);
        assert_eq!((impact.total_additions, impact.total_deletions), (160, 50));
        assert_eq!(impact.total_domains, 4);
        let touched: Vec<_> = impact
            .domains
            .iter()
            .map(|d| d.domain_id.as_str())
            .collect();
        assert_eq!(touched, ["ui-orch", "core-lib", "backend-api"]);
        assert_eq!(
            impact.touched_app_ids(),
            BTreeSet::from(["app_backend", "app_web"])
        );
        assert_eq!(paths(&impact.unmapped_files), ["README.md"]);

        let ui = impact.domain("ui-orch").unwrap();
        assert_eq!(ui.changes.kind(), ChangeKind::Modified);
        assert_eq!((ui.changes.additions, ui.changes.deletions), (92, 19));
        assert_eq!(
            paths(&ui.changes.files),
            [
                "src/lib/components/orchestrator/RepoDomainNetwork.svelte",
                "src/lib/components/orchestrator/graph/Node.svelte",
            ]
        );
        for id in ["sub_orch_graph", "sub_orch_root"] {
            assert_eq!(ui.submodule(id).unwrap().changes.file_count(), 1);
        }

        let core = impact.domain("core-lib").unwrap();
        assert_eq!(core.changes.kind(), ChangeKind::Added);
        let emerging = core.emerging_submodules();
        assert_eq!(emerging.len(), 1);
        assert_eq!(emerging[0].label, "New Feature");
        assert_eq!(emerging[0].path, "src/lib/newFeature");
        assert!(core.submodule(&emerging[0].id).is_some());

        let backend = impact.domain("backend-api").unwrap();
        assert_eq!(backend.changes.kind(), ChangeKind::Deleted);
        assert_eq!(backend.changes.deleted_count, 1);
        let http = backend.submodule("sub_http").unwrap();
        assert_eq!(http.changes.kind(), ChangeKind::Deleted);
    }

    #[test]
    fn the_title_falls_back_to_the_branch() {
        let titled = |title, branch, diff_branch: Option<&str>| {
            let diff = GitDiffResponse {
                branch: diff_branch.map(str::to_string),
                ..diff(&[])
            };
            let source = ImpactSource {
                task_id: None,
                title,
                branch,
            };
            compute_change_impact(&index(), &diff, source).title
        };
        assert_eq!(titled(Some(" "), Some("feat"), Some("main")), "feat");
        assert_eq!(titled(None, None, Some("main")), "main");
        assert_eq!(titled(None, None, None), "Change Impact");
    }

    #[test]
    fn edges_are_co_changed_one_hop_or_untouched() {
        let diff = diff(&[
            ("src/lib/components/orchestrator/A.svelte", "M", 5, 2),
            ("src/lib/util.ts", "M", 3, 1),
        ]);
        let impact = compute_change_impact(&index(), &diff, ImpactSource::default());
        let classify = |from, to, repo| classify_impact_edge(from, to, repo, Some(&impact));
        assert_eq!(
            classify("ui-orch", "core-lib", "proj_roger"),
            ImpactEdgeClass::CoChanged
        );
        assert_eq!(
            classify("core-lib", "backend-api", "proj_roger"),
            ImpactEdgeClass::OneHop
        );
        assert_eq!(
            classify("backend-api", "docs", "proj_roger"),
            ImpactEdgeClass::Untouched
        );
        assert_eq!(
            classify("ui-orch", "core-lib", "other_repo"),
            ImpactEdgeClass::Untouched
        );
        assert_eq!(
            classify_impact_edge("ui-orch", "core-lib", "proj_roger", None),
            ImpactEdgeClass::Untouched
        );
    }

    #[test]
    fn the_index_comes_from_project_worktree_or_diff_root() {
        let agents = ProjectRepoIndex {
            project_id: "proj_agents".into(),
            repo_name: "agents".into(),
            repo_path: "/Users/dev/agents".into(),
            ..index()
        };
        let indexes = [index(), agents];
        let resolved = |task: Option<&OrchTask>, root: Option<&str>| {
            let diff = GitDiffResponse {
                repo_root: root.map(str::to_string),
                ..GitDiffResponse::default()
            };
            resolve_diff_index(task, Some(&diff), &indexes).map(|index| index.project_id.as_str())
        };
        let by_project = OrchTask {
            project_id: Some("proj_agents".into()),
            ..task("t1", "A")
        };
        let by_worktree = OrchTask {
            project_id: None,
            worktree_path: Some("/Users/dev/Library/worktrees/roger/branch".into()),
            ..task("t2", "B")
        };
        assert_eq!(resolved(Some(&by_project), None), Some("proj_agents"));
        assert_eq!(resolved(Some(&by_worktree), None), Some("proj_roger"));
        for root in [
            "/Users/dev/agents",
            "/data/worktrees/Agents/feature",
            "/elsewhere/agents/",
        ] {
            assert_eq!(resolved(None, Some(root)), Some("proj_agents"), "{root}");
        }
        assert_eq!(resolved(None, Some("/elsewhere/other")), None);
        assert_eq!(resolved(None, None), None);
    }

    fn branched(id: &str, status: OrchTaskStatus, updated_at: &str) -> OrchTask {
        OrchTask {
            status,
            updated_at: updated_at.into(),
            branch: Some("roger/feature".into()),
            worktree_path: Some("/Users/dev/.roger/worktrees/roger/feature".into()),
            ..task(id, id)
        }
    }

    fn eligible_ids(tasks: &[OrchTask]) -> Vec<String> {
        select_impact_tasks(tasks, &[index()])
            .into_iter()
            .map(|task| task.id.clone())
            .collect()
    }

    #[test]
    fn handed_over_threads_rank_as_reviews_and_shipping_as_live() {
        let at = "2026-12-20T07:00:00Z";
        assert_eq!(
            eligible_ids(&[
                branched("paused", OrchTaskStatus::Paused, at),
                branched("shipping", OrchTaskStatus::Shipping, at),
                branched("testing", OrchTaskStatus::Testing, at),
                branched("ready", OrchTaskStatus::ReadyToShip, at),
            ]),
            ["testing", "ready", "shipping", "paused"]
        );
    }

    #[test]
    fn finished_failed_and_unindexed_threads_are_left_out() {
        use OrchTaskStatus::*;
        let at = "2026-12-20T00:00:00Z";
        assert_eq!(
            eligible_ids(&[
                branched("failed", Failed, at),
                branched("cancelled", Cancelled, at),
                OrchTask {
                    merged_at: Some("2026-12-20T05:00:00Z".into()),
                    ..branched("merged", Completed, at)
                },
                OrchTask {
                    worktree_path: None,
                    branch: None,
                    ..branched("nowt", Running, at)
                },
                OrchTask {
                    project_id: Some("proj_unknown".into()),
                    worktree_path: None,
                    ..branched("otherrepo", Running, at)
                },
                branched("paused", Paused, "2026-12-20T09:00:00Z"),
                branched("waiting", NeedsDecision, "2026-12-20T08:00:00Z"),
                branched("running", Running, "2026-12-20T07:00:00Z"),
                branched("review", Completed, "2026-12-20T06:00:00Z"),
                OrchTask {
                    acknowledged_at: Some("2026-12-20T06:30:00Z".into()),
                    ..branched("acked", Completed, "2026-12-20T10:00:00Z")
                },
            ]),
            ["review", "running", "waiting", "acked", "paused"]
        );
    }
}
