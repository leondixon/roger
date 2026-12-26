use super::board::BoardLayout;
use super::model::domain_key;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IsolationMode {
    Edited,
    /// The thread has no edits yet, so the domains it has read stand in.
    Touched,
}

/// What stays visible on the board while a thread is hovered.
#[derive(Debug, Clone, PartialEq)]
pub struct ThreadIsolation {
    pub mode: IsolationMode,
    pub domain_keys: HashSet<String>,
    /// Indices into `BoardLayout::cards`.
    pub cards: Vec<usize>,
    pub edge_ids: HashSet<String>,
    pub bridge_ids: HashSet<String>,
    pub column_label_ids: HashSet<String>,
    /// Visible cards per zone; a zone without an entry is hidden.
    pub count_by_zone_key: HashMap<String, usize>,
}

/// Isolates the domains a thread edited, or read when it has not edited any. `None` when none are
/// on the board, so hovering never blanks the canvas.
pub fn isolate_thread(layout: &BoardLayout, task_id: &str) -> Option<ThreadIsolation> {
    if task_id.is_empty() {
        return None;
    }
    let listed = |ids: &[String]| ids.iter().any(|id| id == task_id);
    let cards_where = |matches: &dyn Fn(usize) -> bool| -> Vec<usize> {
        (0..layout.cards.len()).filter(|at| matches(*at)).collect()
    };
    let activity = |at: usize| &layout.cards[at].view.activity;
    let edited = cards_where(&|at| listed(&activity(at).editing_task_ids));
    let (mode, cards) = if edited.is_empty() {
        let touched = cards_where(&|at| {
            listed(&activity(at).stationed_task_ids) || listed(&activity(at).touched_by_task_ids)
        });
        (IsolationMode::Touched, touched)
    } else {
        (IsolationMode::Edited, edited)
    };
    if cards.is_empty() {
        return None;
    }

    let domain_keys: HashSet<String> = cards
        .iter()
        .map(|at| layout.cards[*at].view.key())
        .collect();
    let mut count_by_zone_key = HashMap::new();
    for zone_key in cards
        .iter()
        .filter_map(|at| layout.cards[*at].zone_key.clone())
    {
        *count_by_zone_key.entry(zone_key).or_default() += 1;
    }
    let shown =
        |repo_id: &str, domain_id: &str| domain_keys.contains(&domain_key(repo_id, domain_id));
    Some(ThreadIsolation {
        mode,
        edge_ids: layout
            .edges
            .iter()
            .filter(|edge| shown(&edge.repo_id, &edge.from) && shown(&edge.repo_id, &edge.to))
            .filter(|edge| !edge.transient || listed(&edge.task_ids))
            .map(|edge| edge.id.clone())
            .collect(),
        bridge_ids: layout
            .bridges
            .iter()
            .map(|positioned| &positioned.bridge)
            .filter(|bridge| {
                shown(&bridge.from_repo_id, &bridge.from_domain_id)
                    && shown(&bridge.to_repo_id, &bridge.to_domain_id)
            })
            .map(|bridge| bridge.id.clone())
            .collect(),
        column_label_ids: layout
            .column_labels
            .iter()
            .filter(|column| {
                column
                    .domain_keys
                    .iter()
                    .any(|key| domain_keys.contains(key))
            })
            .map(|column| column.id.clone())
            .collect(),
        count_by_zone_key,
        cards,
        domain_keys,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::domain_network::activity::{LiveTaskActivity, SynapseKind};
    use crate::logic::review::domain_network::board::{layout_board_canvas, BoardEdge};
    use crate::logic::review::domain_network::model::RepoFilter;
    use crate::logic::review::domain_network::synapse::SynapseState;
    use crate::logic::review::test_support::{
        agents_index, monorepo_index, roger_index, task, tool_call_at, Network,
    };
    use roger_protocol::{OrchTask, OrchTaskStatus, ToolCallRecord};

    const UI: &str = "src/lib/components/orchestrator/RepoDomainNetwork.svelte";
    const STORE: &str = "src/lib/stores/app.svelte.ts";

    fn call(kind: &str, path: &str) -> ToolCallRecord {
        tool_call_at(kind, &format!("/Users/dev/roger/{path}"))
    }

    fn calls(tool_calls: &[ToolCallRecord]) -> LiveTaskActivity<'_> {
        LiveTaskActivity {
            tool_calls,
            ..LiveTaskActivity::default()
        }
    }

    fn modified(modified_files: &[String]) -> LiveTaskActivity<'_> {
        LiveTaskActivity {
            modified_files,
            ..LiveTaskActivity::default()
        }
    }

    fn board(network: Network) -> BoardLayout {
        let model = network.build();
        layout_board_canvas(&model.frames, &model.bridges)
    }

    fn roger_board(tasks: &[OrchTask], live: &[(&str, LiveTaskActivity)]) -> BoardLayout {
        board(Network {
            indexes: &[&roger_index()],
            tasks,
            live,
            filter: RepoFilter::Repo("proj_roger".into()),
            ..Network::default()
        })
    }

    fn keys(isolation: &ThreadIsolation) -> Vec<&str> {
        let mut keys: Vec<&str> = isolation.domain_keys.iter().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    #[test]
    fn nothing_is_isolated_without_a_thread_or_a_match() {
        let files = [STORE.to_string()];
        let layout = roger_board(&[task("t1", "Edit stores")], &[("t1", modified(&files))]);
        assert_eq!(isolate_thread(&layout, ""), None);
        assert_eq!(isolate_thread(&BoardLayout::default(), "t1"), None);

        let done = OrchTask {
            status: OrchTaskStatus::Completed,
            ..task("t_other", "Completed or filtered task")
        };
        assert_eq!(isolate_thread(&roger_board(&[done], &[]), "t_other"), None);
    }

    #[test]
    fn edited_domains_win_over_read_ones() {
        let tool_calls = [
            call("read_file", UI),
            call("read_file", "backend/src/http/projects.rs"),
            ToolCallRecord {
                diff: Some(format!("+++ b/{STORE}")),
                ..call("edit_file", STORE)
            },
        ];
        let layout = roger_board(
            &[task("t_edit", "Update store logic")],
            &[("t_edit", calls(&tool_calls))],
        );
        let isolation = isolate_thread(&layout, "t_edit").unwrap();
        assert_eq!(isolation.mode, IsolationMode::Edited);
        assert_eq!(keys(&isolation), ["proj_roger::stores"]);
        assert_eq!(isolation.cards.len(), 1);
        assert!(isolation.edge_ids.is_empty());
        let columns: Vec<_> = layout
            .column_labels
            .iter()
            .filter(|column| isolation.column_label_ids.contains(&column.id))
            .collect();
        assert_eq!(columns.len(), 1);
        assert!(columns[0]
            .domain_keys
            .contains(&"proj_roger::stores".to_string()));
    }

    #[test]
    fn a_thread_without_edits_falls_back_to_what_it_read() {
        let tool_calls = [call("read_file", UI), call("read_file", STORE)];
        let layout = roger_board(
            &[task("t_read", "Inspect orchestrator and API")],
            &[("t_read", calls(&tool_calls))],
        );
        let isolation = isolate_thread(&layout, "t_read").unwrap();
        assert_eq!(isolation.mode, IsolationMode::Touched);
        assert_eq!(
            keys(&isolation),
            ["proj_roger::orchestrator-ui", "proj_roger::stores"]
        );
        assert!(!isolation.edge_ids.is_empty());
    }

    #[test]
    fn other_app_zones_and_bridges_are_hidden() {
        let files = ["apps/backend/src/catalog/pull.ts".to_string()];
        let layout = board(Network {
            indexes: &[&monorepo_index()],
            tasks: &[OrchTask {
                project_id: Some("proj_mono".into()),
                ..task("task_mono", "Fix retries")
            }],
            live: &[("task_mono", modified(&files))],
            filter: RepoFilter::Repo("proj_mono".into()),
            ..Network::default()
        });
        let isolation = isolate_thread(&layout, "task_mono").unwrap();
        assert_eq!(isolation.mode, IsolationMode::Edited);
        assert_eq!(keys(&isolation), ["proj_mono::be-catalog"]);
        assert_eq!(
            isolation.count_by_zone_key,
            HashMap::from([("proj_mono::app-backend".to_string(), 1)])
        );
        assert!(isolation.edge_ids.is_empty() && isolation.bridge_ids.is_empty());
        assert!(layout
            .column_labels
            .iter()
            .filter(|column| isolation.column_label_ids.contains(&column.id))
            .all(|column| column
                .domain_keys
                .contains(&"proj_mono::be-catalog".to_string())));
    }

    #[test]
    fn edges_need_both_ends_shown_and_live_edges_the_same_thread() {
        let files = [UI.to_string(), STORE.to_string()];
        let tool_calls = [call("read_file", UI), call("read_file", STORE)];
        let mut layout = roger_board(
            &[
                task("t_main", "Edit UI and stores"),
                task("t_other", "Other flow"),
            ],
            &[
                ("t_main", modified(&files)),
                ("t_other", calls(&tool_calls)),
            ],
        );
        let foreign = BoardEdge {
            id: "proj_roger:live:foreign".into(),
            state: SynapseState::Firing,
            activity: Some(SynapseKind::Read),
            task_ids: vec!["t_other".into()],
            transient: true,
            ..layout.edges[0].clone()
        };
        layout.edges.push(foreign);

        let isolation = isolate_thread(&layout, "t_main").unwrap();
        assert_eq!(
            keys(&isolation),
            ["proj_roger::orchestrator-ui", "proj_roger::stores"]
        );
        let shows = |from: &str, to: &str| {
            let edge = layout
                .edges
                .iter()
                .find(|e| !e.transient && e.from == from && e.to == to)
                .unwrap();
            isolation.edge_ids.contains(&edge.id)
        };
        assert!(shows("orchestrator-ui", "stores"));
        assert!(!shows("stores", "backend-http"));
        assert!(!isolation.edge_ids.contains("proj_roger:live:foreign"));
    }

    #[test]
    fn other_repo_zones_and_bridges_are_hidden() {
        let roger_files = [".agents/skills/verify/SKILL.md".to_string()];
        let agents_files = ["skills/foo/SKILL.md".to_string()];
        let layout = board(Network {
            indexes: &[&roger_index(), &agents_index()],
            tasks: &[
                task("t_roger", "Edit skills in roger"),
                OrchTask {
                    project_id: Some("proj_agents".into()),
                    ..task("t_agents", "Edit agents skills")
                },
            ],
            live: &[
                ("t_roger", modified(&roger_files)),
                ("t_agents", modified(&agents_files)),
            ],
            filter: RepoFilter::All,
            ..Network::default()
        });
        assert_eq!(layout.zones.len(), 2);
        assert!(!layout.bridges.is_empty());

        let isolation = isolate_thread(&layout, "t_roger").unwrap();
        assert_eq!(isolation.mode, IsolationMode::Edited);
        assert_eq!(keys(&isolation), ["proj_roger::agent-skills"]);
        assert_eq!(
            isolation.count_by_zone_key,
            HashMap::from([("proj_roger::repo".to_string(), 1)])
        );
        assert!(isolation.bridge_ids.is_empty());
        assert!(layout
            .column_labels
            .iter()
            .filter(|column| isolation.column_label_ids.contains(&column.id))
            .all(|column| column.repo_id == "proj_roger"));
    }
}
