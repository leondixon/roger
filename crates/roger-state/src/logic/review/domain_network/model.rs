use super::activity::{
    infer_domain, is_live, is_overlap_eligible, map_activity, DomainActivity, LiveTaskActivity,
    LiveTransition,
};
use super::paths::resolve_task_repo;
use roger_protocol::{OrchTask, ProjectRepoIndex, RepoDomainEdge, RepoDomainNode};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MAX_REPOS: usize = 4;
const MAX_RESTING_REPOS: usize = 3;
const MAX_BRIDGES: usize = 4;
const MAX_DORMANT_FALLBACK: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RelevanceTier {
    Active,
    Owned,
    Neighbor,
    Dormant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DomainView {
    pub node: RepoDomainNode,
    pub repo_id: String,
    pub repo_name: String,
    pub app_label: Option<String>,
    pub tier: RelevanceTier,
    pub relevance_score: u64,
    pub activity: DomainActivity,
    pub connected_domain_ids: Vec<String>,
}

impl DomainView {
    pub fn app_id(&self) -> Option<&str> {
        self.node.app_id.as_deref()
    }

    /// Key that stays unique when several repos share a canvas.
    pub fn key(&self) -> String {
        domain_key(&self.repo_id, &self.node.id)
    }
}

pub(super) fn domain_key(repo_id: &str, domain_id: &str) -> String {
    format!("{repo_id}::{domain_id}")
}

/// Two repos that seem to share a concern, such as billing or skills.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoBridge {
    pub id: String,
    pub from_repo_id: String,
    pub from_domain_id: String,
    pub from_label: String,
    pub to_repo_id: String,
    pub to_domain_id: String,
    pub to_label: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RepoFrame {
    pub index: ProjectRepoIndex,
    pub active_task_ids: Vec<String>,
    /// App the view is drilled into, when the repo is a monorepo.
    pub selected_app_id: Option<String>,
    pub visible_domains: Vec<Arc<DomainView>>,
    pub dormant_domains: Vec<Arc<DomainView>>,
    pub all_domains: Vec<Arc<DomainView>>,
    pub all_edges: Vec<RepoDomainEdge>,
    pub visible_edges: Vec<RepoDomainEdge>,
    pub live_transitions: Vec<LiveTransition>,
    pub overlap_count: usize,
    pub total_reads: usize,
    pub total_edits: usize,
}

impl RepoFrame {
    pub fn is_active(&self) -> bool {
        !self.active_task_ids.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkMode {
    Resting,
    Single,
    Multi,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetworkModel {
    pub mode: NetworkMode,
    pub frames: Vec<RepoFrame>,
    pub bridges: Vec<RepoBridge>,
    pub total_active_threads: usize,
    pub total_overlap_domains: usize,
    pub unmapped_task_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum RepoFilter {
    /// Repos with live threads, else the most recently used ones.
    #[default]
    Auto,
    All,
    Repo(String),
}

impl RepoFilter {
    /// Project the launcher should target while this filter is on, or `None` for automatic.
    pub fn launcher_project_id(&self, known_project_ids: &[String]) -> Option<&str> {
        match self {
            Self::Repo(id) if known_project_ids.contains(id) => Some(id),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct NetworkOptions<'a> {
    pub indexes: &'a [ProjectRepoIndex],
    pub tasks: &'a [OrchTask],
    pub live_activity: &'a HashMap<&'a str, LiveTaskActivity<'a>>,
    /// Folds domains no thread or person has worked on lately.
    pub smart_focus: bool,
    pub repo_filter: &'a RepoFilter,
    /// Drills a single monorepo into one app.
    pub app_id: Option<&'a str>,
    /// Repos whose dormant domains the user expanded.
    pub expanded_repo_ids: &'a HashSet<String>,
}

#[derive(Default)]
struct RepoTasks<'a> {
    live: Vec<&'a OrchTask>,
    overlap: Vec<&'a OrchTask>,
    recent: Vec<&'a OrchTask>,
}

fn select_indexes<'a>(
    options: &NetworkOptions<'a>,
    tasks_by_repo: &HashMap<&str, RepoTasks>,
) -> Vec<&'a ProjectRepoIndex> {
    let indexes = options.indexes;
    let tasks_of = |index: &ProjectRepoIndex| tasks_by_repo.get(index.project_id.as_str());
    match options.repo_filter {
        RepoFilter::Repo(id) => match indexes.iter().find(|index| index.project_id == *id) {
            Some(index) => vec![index],
            None => indexes.iter().take(MAX_RESTING_REPOS).collect(),
        },
        RepoFilter::All => indexes.iter().take(MAX_REPOS).collect(),
        RepoFilter::Auto => {
            let active: Vec<_> = indexes
                .iter()
                .filter(|index| tasks_of(index).is_some_and(|tasks| !tasks.live.is_empty()))
                .take(MAX_REPOS)
                .collect();
            if !active.is_empty() {
                return active;
            }
            let mut resting: Vec<_> = indexes.iter().collect();
            resting.sort_by_cached_key(|index| {
                let commits: u64 = index
                    .domains
                    .iter()
                    .map(|domain| u64::from(domain.personal_commits_30d))
                    .sum();
                let recent = tasks_of(index).map_or(0, |tasks| tasks.recent.len());
                Reverse((recent, commits, index.total_files))
            });
            resting.truncate(MAX_RESTING_REPOS);
            resting
        }
    }
}

fn is_multi_app(index: &ProjectRepoIndex) -> bool {
    index.is_monorepo && index.apps.len() > 1
}

fn build_views(
    index: &ProjectRepoIndex,
    activity: Vec<DomainActivity>,
    recent_hits: &HashSet<usize>,
) -> Vec<Arc<DomainView>> {
    let mut connected: HashMap<&str, Vec<String>> = index
        .domains
        .iter()
        .map(|domain| (domain.id.as_str(), Vec::new()))
        .collect();
    for edge in &index.edges {
        for (from, to) in [(&edge.from, &edge.to), (&edge.to, &edge.from)] {
            if let Some(neighbors) = connected.get_mut(from.as_str()) {
                if !neighbors.contains(to) {
                    neighbors.push(to.clone());
                }
            }
        }
    }
    let base_tiers: Vec<RelevanceTier> = index
        .domains
        .iter()
        .zip(&activity)
        .enumerate()
        .map(|(at, (domain, activity))| {
            if !activity.touched_by_task_ids.is_empty() {
                RelevanceTier::Active
            } else if domain.personal_commits_30d > 0 || recent_hits.contains(&at) {
                RelevanceTier::Owned
            } else {
                RelevanceTier::Dormant
            }
        })
        .collect();
    let neighbor_ids: HashSet<String> = index
        .domains
        .iter()
        .zip(&base_tiers)
        .filter(|(_, tier)| **tier != RelevanceTier::Dormant)
        .flat_map(|(domain, _)| connected[domain.id.as_str()].iter().cloned())
        .collect();

    let mut views: Vec<Arc<DomainView>> = index
        .domains
        .iter()
        .zip(activity)
        .enumerate()
        .map(|(at, (node, activity))| {
            let tier = match base_tiers[at] {
                RelevanceTier::Dormant if neighbor_ids.contains(&node.id) => {
                    RelevanceTier::Neighbor
                }
                tier => tier,
            };
            let files = node.file_count as u64;
            let relevance_score = match tier {
                RelevanceTier::Active => {
                    10_000
                        + activity.ops_count as u64 * 50
                        + activity.stationed_task_ids.len() as u64 * 200
                }
                RelevanceTier::Owned => {
                    let recent = if recent_hits.contains(&at) { 300 } else { 0 };
                    5_000 + u64::from(node.personal_commits_30d) * 40 + recent + files
                }
                RelevanceTier::Neighbor => 2_000 + u64::from(node.total_commits_30d) * 10 + files,
                RelevanceTier::Dormant => files,
            };
            Arc::new(DomainView {
                node: node.clone(),
                repo_id: index.project_id.clone(),
                repo_name: index.repo_name.clone(),
                app_label: index
                    .apps
                    .iter()
                    .find(|app| node.app_id.as_ref() == Some(&app.id))
                    .map(|app| app.label.clone()),
                tier,
                relevance_score,
                activity,
                connected_domain_ids: connected.get(node.id.as_str()).cloned().unwrap_or_default(),
            })
        })
        .collect();
    views.sort_by_key(|view| Reverse(view.relevance_score));
    views
}

/// Every active domain, then owned and neighbor ones up to `cap`. A repo with none of those shows
/// its largest dormant domains instead.
fn pick_focused<'a>(views: &[&'a Arc<DomainView>], cap: usize) -> Vec<&'a str> {
    let of_tier = |wanted: &'static [RelevanceTier]| {
        views
            .iter()
            .filter(move |view| wanted.contains(&view.tier))
            .map(|view| view.node.id.as_str())
    };
    let mut picked: Vec<&str> = of_tier(&[RelevanceTier::Active]).collect();
    let room = cap.saturating_sub(picked.len());
    picked.extend(of_tier(&[RelevanceTier::Owned, RelevanceTier::Neighbor]).take(room));
    if picked.is_empty() {
        picked.extend(of_tier(&[RelevanceTier::Dormant]).take(cap.min(MAX_DORMANT_FALLBACK)));
    }
    picked
}

/// Gives each app of a monorepo its own budget, so primary apps stay readable side by side.
fn pick_focused_per_app<'a>(
    index: &ProjectRepoIndex,
    views: &'a [Arc<DomainView>],
) -> Vec<&'a str> {
    let mut by_app: HashMap<Option<&str>, Vec<&Arc<DomainView>>> = HashMap::new();
    for view in views {
        by_app.entry(view.app_id()).or_default().push(view);
    }
    by_app
        .into_iter()
        .flat_map(|(app_id, views)| {
            let primary = index
                .apps
                .iter()
                .any(|app| Some(app.id.as_str()) == app_id && app.primary);
            pick_focused(&views, if primary { 8 } else { 4 })
        })
        .collect()
}

fn edges_within(edges: &[RepoDomainEdge], domains: &[Arc<DomainView>]) -> Vec<RepoDomainEdge> {
    let ids: HashSet<&str> = domains.iter().map(|view| view.node.id.as_str()).collect();
    edges
        .iter()
        .filter(|edge| ids.contains(edge.from.as_str()) && ids.contains(edge.to.as_str()))
        .cloned()
        .collect()
}

fn build_frame(
    options: &NetworkOptions,
    index: &ProjectRepoIndex,
    tasks: Option<&RepoTasks>,
    repo_count: usize,
) -> RepoFrame {
    let none = RepoTasks::default();
    let tasks = tasks.unwrap_or(&none);
    let recent_hits: HashSet<usize> = tasks
        .recent
        .iter()
        .filter(|task| !is_live(task))
        .filter_map(|task| {
            infer_domain(
                &index.domains,
                task.current_activity.as_deref(),
                &task.title,
                &task.goal,
            )
        })
        .collect();
    let live_of = |task: &OrchTask| {
        options
            .live_activity
            .get(task.id.as_str())
            .copied()
            .unwrap_or_default()
    };
    let (activity, mut live_transitions) = map_activity(
        index,
        tasks.overlap.iter().map(|task| (*task, live_of(task))),
    );
    let overlap_count = activity.iter().filter(|a| a.overlap_risk).count();
    let total_reads = activity.iter().map(|a| a.reads).sum();
    let total_edits = activity.iter().map(|a| a.edits).sum();

    let is_single_monorepo = repo_count == 1 && is_multi_app(index);
    let selected_app_id = options
        .app_id
        .filter(|id| is_single_monorepo && index.apps.iter().any(|app| app.id == *id));
    let mut all_domains = build_views(index, activity, &recent_hits);
    let mut all_edges = index.edges.clone();
    if selected_app_id.is_some() {
        all_domains.retain(|view| view.app_id() == selected_app_id);
        all_edges = edges_within(&all_edges, &all_domains);
    }

    let show_all = !options.smart_focus
        || options
            .expanded_repo_ids
            .contains(index.project_id.as_str());
    let (visible_domains, dormant_domains) = if show_all {
        (all_domains.clone(), Vec::new())
    } else {
        let focused: HashSet<&str> = if is_single_monorepo && selected_app_id.is_none() {
            pick_focused_per_app(index, &all_domains)
        } else {
            let cap = match repo_count {
                _ if selected_app_id.is_some() => 12,
                0 | 1 => 8,
                2 => 6,
                _ => 5,
            };
            pick_focused(&all_domains.iter().collect::<Vec<_>>(), cap)
        }
        .into_iter()
        .collect();
        all_domains
            .iter()
            .cloned()
            .partition(|view| focused.contains(view.node.id.as_str()))
    };

    let in_scope = |id: &str| all_domains.iter().any(|view| view.node.id == id);
    live_transitions.retain(|flow| in_scope(&flow.from) && in_scope(&flow.to));
    live_transitions.sort_by_key(|flow| Reverse(flow.count));

    RepoFrame {
        index: index.clone(),
        active_task_ids: tasks.live.iter().map(|task| task.id.clone()).collect(),
        selected_app_id: selected_app_id.map(str::to_string),
        visible_edges: edges_within(&all_edges, &visible_domains),
        visible_domains,
        dormant_domains,
        all_domains,
        all_edges,
        live_transitions,
        overlap_count,
        total_reads,
        total_edits,
    }
}

fn find_bridge(a: &RepoFrame, b: &RepoFrame) -> Option<RepoBridge> {
    const KEYWORDS: [&str; 12] = [
        "skills",
        "mcp",
        "api",
        "integrations",
        "payments",
        "billing",
        "auth",
        "agents",
        "webhooks",
        "contracts",
        "shared",
        "sdk",
    ];
    fn with_words(frame: &RepoFrame) -> Vec<(&RepoDomainNode, String)> {
        let words = |node: &RepoDomainNode| format!("{} {}", node.id, node.label).to_lowercase();
        frame
            .all_domains
            .iter()
            .map(|view| (&view.node, words(&view.node)))
            .collect()
    }
    let targets = with_words(b);
    for (from, from_words) in with_words(a) {
        for (to, to_words) in &targets {
            let shared = KEYWORDS
                .iter()
                .find(|word| from_words.contains(*word) && to_words.contains(*word));
            if let Some(word) = shared {
                let (from_repo, to_repo) = (&a.index.project_id, &b.index.project_id);
                return Some(RepoBridge {
                    id: format!("{from_repo}:{}->{to_repo}:{}", from.id, to.id),
                    from_repo_id: from_repo.clone(),
                    from_domain_id: from.id.clone(),
                    from_label: from.label.clone(),
                    to_repo_id: to_repo.clone(),
                    to_domain_id: to.id.clone(),
                    to_label: to.label.clone(),
                    reason: format!("shared {word}"),
                });
            }
        }
    }
    None
}

/// Derives the whole activity network from tasks and their streamed telemetry: heat and overlap per
/// domain, which domains matter now, and which repos to show.
pub fn build_network_model(options: NetworkOptions) -> NetworkModel {
    let mut unmapped_task_ids = Vec::new();
    let mut tasks_by_repo: HashMap<&str, RepoTasks> = HashMap::new();
    for task in options.tasks {
        let Some(index) = resolve_task_repo(task, options.indexes) else {
            if is_live(task) {
                unmapped_task_ids.push(task.id.clone());
            }
            continue;
        };
        let tasks = tasks_by_repo.entry(&index.project_id).or_default();
        tasks.recent.push(task);
        if is_overlap_eligible(task) {
            tasks.overlap.push(task);
        }
        if is_live(task) {
            tasks.live.push(task);
        }
    }

    let selected = select_indexes(&options, &tasks_by_repo);
    let frames: Vec<RepoFrame> = selected
        .iter()
        .map(|index| {
            let tasks = tasks_by_repo.get(index.project_id.as_str());
            build_frame(&options, index, tasks, selected.len())
        })
        .collect();
    let bridges = frames
        .iter()
        .enumerate()
        .flat_map(|(at, a)| {
            frames[at + 1..]
                .iter()
                .filter_map(move |b| find_bridge(a, b))
        })
        .take(MAX_BRIDGES)
        .collect();
    let total_active_threads = options.tasks.iter().filter(|task| is_live(task)).count();
    NetworkModel {
        mode: match (total_active_threads, frames.len()) {
            (0, _) => NetworkMode::Resting,
            (_, 0 | 1) => NetworkMode::Single,
            _ => NetworkMode::Multi,
        },
        total_overlap_domains: frames.iter().map(|frame| frame.overlap_count).sum(),
        frames,
        bridges,
        total_active_threads,
        unmapped_task_ids,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::test_support::{
        agents_index, monorepo_index, roger_index, task, tool_call, tool_call_at, Network,
    };
    use roger_protocol::ToolCallRecord;

    fn ids(views: &[Arc<DomainView>]) -> Vec<&str> {
        views.iter().map(|view| view.node.id.as_str()).collect()
    }

    fn sorted(ids: &[String]) -> Vec<&str> {
        let mut ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        ids.sort_unstable();
        ids
    }

    #[test]
    fn a_quiet_repo_rests_and_folds_dormant_domains() {
        let index = roger_index();
        let network = Network {
            indexes: &[&index],
            ..Network::default()
        };
        let model = network.build();
        assert_eq!(model.mode, NetworkMode::Resting);
        assert_eq!(model.total_active_threads, 0);
        assert_eq!(model.frames.len(), 1);
        assert_eq!(
            ids(&model.frames[0].visible_domains),
            ["orchestrator-ui", "stores", "agent-skills", "backend-http"]
        );
        assert_eq!(model.frames[0].dormant_domains.len(), 5);

        let all = Network {
            smart_focus: false,
            ..network
        }
        .build();
        assert!(all.frames[0].dormant_domains.is_empty());
        assert_eq!(all.frames[0].visible_domains.len(), index.domains.len());
    }

    #[test]
    fn two_threads_editing_one_domain_are_an_overlap_risk() {
        let dir = "src/lib/components/orchestrator";
        let call = |id: &str, file: &str| {
            [tool_call_at(
                "edit_file",
                &format!("/tmp/wt/{id}/{dir}/{file}"),
            )]
        };
        let modified = |file: &str| [format!("{dir}/{file}")];
        let (deck, plan) = (
            "OrchestratorCardDeck.svelte",
            "OrchestratorPlanDocument.svelte",
        );
        let (calls_1, calls_2) = (call("t1", deck), call("t2", plan));
        let (files_1, files_2) = (modified(deck), modified(plan));
        let in_worktree = |id: &str, title: &str| OrchTask {
            worktree_path: Some(format!("/tmp/wt/{id}")),
            ..task(id, title)
        };
        let model = Network {
            indexes: &[&roger_index(), &agents_index()],
            tasks: &[
                in_worktree("t1", "Polish Card Deck transitions"),
                in_worktree("t2", "Add keyboard nav to Card Deck"),
            ],
            live: &[
                (
                    "t1",
                    LiveTaskActivity {
                        activity: Some("Editing OrchestratorCardDeck.svelte"),
                        tool_calls: &calls_1,
                        modified_files: &files_1,
                        ..LiveTaskActivity::default()
                    },
                ),
                (
                    "t2",
                    LiveTaskActivity {
                        activity: Some("Editing OrchestratorPlanDocument.svelte"),
                        tool_calls: &calls_2,
                        modified_files: &files_2,
                        ..LiveTaskActivity::default()
                    },
                ),
            ],
            ..Network::default()
        }
        .build();

        assert_eq!(model.mode, NetworkMode::Single);
        assert_eq!(model.frames.len(), 1);
        assert_eq!(model.total_overlap_domains, 1);
        let views = &model.frames[0].visible_domains;
        let view = views
            .iter()
            .find(|v| v.node.id == "orchestrator-ui")
            .unwrap();
        assert_eq!(view.tier, RelevanceTier::Active);
        assert!(view.activity.overlap_risk);
        assert_eq!(sorted(&view.activity.overlap_task_ids), ["t1", "t2"]);
        assert_eq!(sorted(&view.activity.stationed_task_ids), ["t1", "t2"]);
        assert_eq!(view.activity.edits, 4);
        assert_eq!(view.activity.heat, 1.0);
    }

    #[test]
    fn two_active_repos_show_together_with_a_bridge() {
        let skill = [tool_call(
            "edit_file",
            "edit_file .agents/skills/browser/SKILL.md",
        )];
        let catalog = [tool_call("edit_file", "edit_file skills/verify/SKILL.md")];
        let live = |tool_calls| LiveTaskActivity {
            tool_calls,
            ..LiveTaskActivity::default()
        };
        let model = Network {
            indexes: &[&roger_index(), &agents_index()],
            tasks: &[
                task("tc", "Update browser skill"),
                OrchTask {
                    project_id: Some("proj_agents".into()),
                    ..task("ta", "Refactor skills catalog")
                },
            ],
            live: &[("tc", live(&skill)), ("ta", live(&catalog))],
            ..Network::default()
        }
        .build();
        assert_eq!(model.mode, NetworkMode::Multi);
        assert_eq!(model.frames.len(), 2);
        assert_eq!(model.bridges.len(), 1);
        assert_eq!(model.bridges[0].reason, "shared skills");
    }

    #[test]
    fn monorepo_domains_know_their_app_and_can_be_drilled_into() {
        let path = "apps/backend/src/catalog/suppliers/import.ts";
        let calls = [ToolCallRecord {
            diff: Some(format!("+++ b/{path}")),
            ..tool_call_at("edit_file", &format!("/Users/dev/monorepo/{path}"))
        }];
        let network = Network {
            indexes: &[&monorepo_index()],
            tasks: &[OrchTask {
                project_id: Some("proj_mono".into()),
                ..task("task_mono", "Fix supplier import retries")
            }],
            live: &[(
                "task_mono",
                LiveTaskActivity {
                    tool_calls: &calls,
                    ..LiveTaskActivity::default()
                },
            )],
            filter: RepoFilter::Repo("proj_mono".into()),
            ..Network::default()
        };
        let model = network.build();
        let frame = &model.frames[0];
        assert_eq!(frame.selected_app_id, None);
        let view = frame
            .all_domains
            .iter()
            .find(|v| v.node.id == "be-catalog")
            .unwrap();
        assert_eq!(view.app_id(), Some("app-backend"));
        assert_eq!(view.app_label.as_deref(), Some("Backend"));
        assert_eq!(view.activity.stationed_task_ids, ["task_mono"]);
        assert_eq!(view.activity.edits, 1);

        let drilled = Network {
            app_id: Some("app-backend"),
            live: &[],
            ..network
        }
        .build();
        let frame = &drilled.frames[0];
        assert_eq!(frame.selected_app_id.as_deref(), Some("app-backend"));
        let mut shown = ids(&frame.all_domains);
        shown.sort_unstable();
        assert_eq!(shown, ["be-catalog", "be-flows"]);
    }

    #[test]
    fn the_launcher_follows_only_a_known_repo_filter() {
        let known = ["proj_roger", "proj_agents", "proj_monorepo"].map(String::from);
        let target = |filter: RepoFilter| filter.launcher_project_id(&known).map(str::to_string);
        let repo = |id: &str| RepoFilter::Repo(id.into());
        assert_eq!(
            target(repo("proj_monorepo")).as_deref(),
            Some("proj_monorepo")
        );
        assert_eq!(target(repo("proj_roger")).as_deref(), Some("proj_roger"));
        assert_eq!(target(RepoFilter::Auto), None);
        assert_eq!(target(RepoFilter::All), None);
        assert_eq!(target(repo("proj_unknown")), None);
    }

    #[test]
    fn unindexed_live_tasks_are_listed_as_unmapped() {
        let model = Network {
            indexes: &[&roger_index()],
            tasks: &[OrchTask {
                project_id: Some("proj_other".into()),
                ..task("lost", "Somewhere else")
            }],
            ..Network::default()
        }
        .build();
        assert_eq!(model.unmapped_task_ids, ["lost"]);
        assert_eq!(model.total_active_threads, 1);
    }
}
