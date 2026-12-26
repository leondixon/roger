use super::activity::LiveTransition;
use super::geometry::{link_cards, shift, CardLink, CardSide, CubicCurve};
use super::layers::{layer_rank, short_layer_label, StructuralOrder};
use super::model::{DomainView, RepoBridge, RepoFrame};
use super::synapse::{connect, DomainEdge};
use super::zones::{bridge_links, partition, PositionedBridge, Zone};
use roger_core::{Point, Rect};
use roger_protocol::RepoDomainEdge;
use std::cmp::Reverse;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub struct BoardCard {
    pub view: Arc<DomainView>,
    pub rect: Rect,
    pub has_left_edge: bool,
    pub has_right_edge: bool,
    pub zone_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnLabel {
    pub id: String,
    pub repo_id: String,
    pub label: String,
    pub origin: Point,
    /// `DomainView::key` of every card in the column.
    pub domain_keys: Vec<String>,
}

pub type BoardEdge = DomainEdge<CubicCurve>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardLayout {
    pub width: f32,
    pub height: f32,
    pub zones: Vec<Zone>,
    pub cards: Vec<BoardCard>,
    pub edges: Vec<BoardEdge>,
    pub column_labels: Vec<ColumnLabel>,
    pub bridges: Vec<PositionedBridge<CubicCurve>>,
}

fn column_label(column: &[Arc<DomainView>]) -> String {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for view in column {
        let layer = match view.node.layer.as_str() {
            "" => "core",
            layer => layer,
        };
        match counts.iter_mut().find(|(known, _)| *known == layer) {
            Some((_, count)) => *count += 1,
            None => counts.push((layer, 1)),
        }
    }
    counts.sort_by_key(|(layer, count)| (Reverse(*count), layer_rank(layer)));
    let labels: Vec<String> = counts
        .iter()
        .take(2)
        .map(|(layer, _)| short_layer_label(layer))
        .collect();
    labels.join(" · ")
}

fn mark_ports(cards: &mut [BoardCard], from: usize, to: usize, link: &CardLink) {
    for (at, side) in [(from, link.from_side), (to, link.to_side)] {
        match side {
            CardSide::Left => cards[at].has_left_edge = true,
            CardSide::Right => cards[at].has_right_edge = true,
            CardSide::Vertical => {}
        }
    }
}

/// Lays one repo's domains out in columns by layer. Positions depend only on the index, never on
/// activity, so cards stay put while agents work.
pub fn layout_board(
    domains: &[Arc<DomainView>],
    edges: &[RepoDomainEdge],
    transitions: &[LiveTransition],
    compact: bool,
) -> BoardLayout {
    let Some(first) = domains.first() else {
        return BoardLayout {
            width: 320.0,
            height: 180.0,
            ..BoardLayout::default()
        };
    };
    let pick = |small: f32, regular: f32| if compact { small } else { regular };
    let (card_w, card_h) = (pick(172.0, 188.0), pick(66.0, 70.0));
    let (gap_x, gap_y) = (pick(58.0, 76.0), pick(22.0, 24.0));
    let (pad_x, pad_y) = (pick(32.0, 44.0), pick(44.0, 52.0));

    let order = StructuralOrder::new(edges);
    let mut sorted = domains.to_vec();
    sorted.sort_by(|a, b| order.compare(a, b));

    let column_count = match sorted.len() {
        count @ (0..=2) => count,
        3..=4 => 2,
        5..=9 => 3,
        10..=28 => 4,
        _ => 5,
    };
    let per_column = sorted.len().div_ceil(column_count);
    let column_height = |rows: usize| rows as f32 * (card_h + gap_y) - gap_y;
    let content_height = column_height(per_column);
    let repo_id = &first.repo_id;

    let mut cards = Vec::with_capacity(sorted.len());
    let mut column_labels = Vec::with_capacity(column_count);
    for (c, column) in sorted.chunks(per_column).enumerate() {
        let x = pad_x + c as f32 * (card_w + gap_x);
        let top = pad_y + (content_height - column_height(column.len())) / 2.0;
        column_labels.push(ColumnLabel {
            id: format!("{repo_id}:col:{c}"),
            repo_id: repo_id.clone(),
            label: column_label(column),
            origin: Point::new(x + 2.0, (top - 24.0).max(12.0)),
            domain_keys: column.iter().map(|view| view.key()).collect(),
        });
        for (r, view) in column.iter().enumerate() {
            cards.push(BoardCard {
                view: view.clone(),
                rect: Rect::new(x, top + r as f32 * (card_h + gap_y), card_w, card_h),
                has_left_edge: false,
                has_right_edge: false,
                zone_key: None,
            });
        }
    }

    let edges = connect("", &sorted, edges, transitions, |from, to| {
        let link = link_cards(cards[from].rect, cards[to].rect);
        mark_ports(&mut cards, from, to, &link);
        link.curve
    });
    BoardLayout {
        width: column_count as f32 * (card_w + gap_x) - gap_x + pad_x * 2.0,
        height: content_height + pad_y * 2.0,
        cards,
        edges,
        column_labels,
        ..BoardLayout::default()
    }
}

fn shift_curve(curve: CubicCurve, by: Point) -> CubicCurve {
    CubicCurve {
        start: shift(curve.start, by),
        control1: shift(curve.control1, by),
        control2: shift(curve.control2, by),
        end: shift(curve.end, by),
    }
}

/// Lays every frame out on one canvas. Each repo shows all of its domains, so focus can dim cards
/// in place without moving them.
pub fn layout_board_canvas(frames: &[RepoFrame], bridges: &[RepoBridge]) -> BoardLayout {
    if frames.is_empty() {
        return BoardLayout {
            width: 640.0,
            height: 360.0,
            ..BoardLayout::default()
        };
    }
    let Some((contents, grid)) = partition(frames, 18.0, 220.0) else {
        let frame = &frames[0];
        return layout_board(
            &frame.all_domains,
            &frame.all_edges,
            &frame.live_transitions,
            false,
        );
    };

    let layouts: Vec<BoardLayout> = contents
        .iter()
        .map(|content| layout_board(&content.domains, &content.edges, &content.transitions, true))
        .collect();
    let sizes: Vec<(f32, f32)> = layouts.iter().map(|l| (l.width, l.height)).collect();
    let placed = grid.place(&sizes);
    let mut canvas = BoardLayout {
        width: placed.width,
        height: placed.height,
        ..BoardLayout::default()
    };
    for (at, (content, layout)) in contents.into_iter().zip(layouts).enumerate() {
        let origin = placed.origins[at];
        let zone = Zone {
            rect: grid.zone_rect(origin, sizes[at]),
            ..content.zone
        };
        canvas.cards.extend(layout.cards.into_iter().map(|card| {
            let corner = shift(Point::new(card.rect.x, card.rect.y), origin);
            BoardCard {
                rect: Rect::new(corner.x, corner.y, card.rect.width, card.rect.height),
                zone_key: Some(zone.key.clone()),
                ..card
            }
        }));
        let app_prefix = zone.app.as_ref().map(|app| format!("{}:", app.id));
        canvas
            .column_labels
            .extend(layout.column_labels.into_iter().map(|label| ColumnLabel {
                id: app_prefix.clone().unwrap_or_default() + &label.id,
                origin: shift(label.origin, origin),
                ..label
            }));
        canvas
            .edges
            .extend(layout.edges.into_iter().map(|edge| BoardEdge {
                curve: shift_curve(edge.curve, origin),
                ..edge
            }));
        canvas.zones.push(zone);
    }

    let views: Vec<&Arc<DomainView>> = canvas.cards.iter().map(|card| &card.view).collect();
    for link in bridge_links(frames, bridges, &views) {
        let route = link_cards(canvas.cards[link.from].rect, canvas.cards[link.to].rect);
        if frames.len() > 1 {
            mark_ports(&mut canvas.cards, link.from, link.to, &route);
        }
        canvas.bridges.push(PositionedBridge {
            bridge: link.bridge,
            curve: route.curve,
            active: link.active,
        });
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::domain_network::activity::{LiveTaskActivity, SynapseKind};
    use crate::logic::review::domain_network::model::RepoFilter;
    use crate::logic::review::domain_network::synapse::SynapseState;
    use crate::logic::review::test_support::{
        agents_index, domain, monorepo_index, rects_overlap, roger_index, task, tool_call, Network,
    };
    use roger_protocol::{ProjectRepoIndex, RepoDomainNode, RepoSubmodule};

    fn positions(layout: &BoardLayout) -> Vec<(&str, Rect)> {
        layout
            .cards
            .iter()
            .map(|card| (card.view.node.id.as_str(), card.rect))
            .collect()
    }

    fn resting_board(index: &ProjectRepoIndex) -> BoardLayout {
        let model = Network {
            indexes: &[index],
            smart_focus: false,
            ..Network::default()
        }
        .build();
        layout_board(&model.frames[0].all_domains, &index.edges, &[], false)
    }

    #[test]
    fn cards_do_not_overlap_and_edges_start_on_them() {
        let index = roger_index();
        let layout = resting_board(&index);
        assert_eq!(layout.cards.len(), index.domains.len());
        assert_eq!(layout.edges.len(), index.edges.len());
        for (i, a) in layout.cards.iter().enumerate() {
            for b in &layout.cards[i + 1..] {
                assert!(!rects_overlap(a.rect, b.rect));
            }
        }
        for edge in &layout.edges {
            let card = |id: &str| layout.cards.iter().find(|c| c.view.node.id == id).unwrap();
            for (end, id) in [(edge.curve.start, &edge.from), (edge.curve.end, &edge.to)] {
                let rect = card(id).rect;
                assert!((rect.x..=rect.x + rect.width).contains(&end.x));
                assert!((rect.y..=rect.y + rect.height).contains(&end.y));
            }
        }
    }

    #[test]
    fn new_submodules_surface_without_moving_cards() {
        let roger = roger_index();
        let integrations = RepoDomainNode {
            entry_points: vec!["backend/src/integrations/mod.rs".into()],
            submodules: vec![RepoSubmodule {
                id: "slack".into(),
                label: "Slack".into(),
                path: "backend/src/integrations/slack".into(),
                file_count: 2,
            }],
            file_count: 4,
            ..domain(
                "backend-integrations",
                "Backend · Integrations",
                "api",
                "backend/src/integrations/**",
            )
        };
        let mut domains = vec![integrations];
        domains.extend_from_slice(&roger.domains[..4]);
        let index = ProjectRepoIndex { domains, ..roger };
        let files = ["github.rs", "jira/mod.rs", "jira/client.rs"]
            .map(|file| format!("backend/src/integrations/{file}"));
        let calls = [tool_call(
            "write_file",
            "write_file backend/src/integrations/github.rs",
        )];
        let model = Network {
            indexes: &[&index],
            tasks: &[task("t_int", "Add GitHub and Jira integrations")],
            live: &[(
                "t_int",
                LiveTaskActivity {
                    activity: Some("Writing backend/src/integrations/jira/client.rs"),
                    tool_calls: &calls,
                    modified_files: &files,
                    added_files: &files,
                },
            )],
            ..Network::default()
        }
        .build();
        let frame = &model.frames[0];
        let view = frame
            .visible_domains
            .iter()
            .find(|v| v.node.id == "backend-integrations")
            .unwrap();
        let emerging: Vec<_> = view
            .activity
            .emerging
            .iter()
            .map(|item| (item.label.as_str(), item.files.len()))
            .collect();
        assert_eq!(emerging, [("Jira", 2), ("GitHub", 1)]);

        let live = layout_board(
            &frame.all_domains,
            &index.edges,
            &frame.live_transitions,
            false,
        );
        assert_eq!(positions(&live), positions(&resting_board(&index)));
    }

    #[test]
    fn live_calls_light_up_edges_without_moving_cards() {
        let index = roger_index();
        let calls = [
            (
                "read_file",
                "src/lib/components/orchestrator/RepoDomainNetwork.svelte",
            ),
            ("edit_file", "src/lib/stores/orchestrator.svelte.ts"),
            ("read_file", "backend/src/http/projects.rs"),
            ("read_file", ".agents/skills/verify/SKILL.md"),
        ]
        .map(|(kind, path)| tool_call(kind, &format!("{kind} {path}")));
        let model = Network {
            indexes: &[&index],
            tasks: &[task("t_flow", "Wire neural canvas sync")],
            live: &[(
                "t_flow",
                LiveTaskActivity {
                    activity: Some("Editing store sync"),
                    tool_calls: &calls,
                    ..LiveTaskActivity::default()
                },
            )],
            ..Network::default()
        }
        .build();
        let frame = &model.frames[0];
        let live = layout_board(
            &frame.all_domains,
            &index.edges,
            &frame.live_transitions,
            false,
        );
        let rest = resting_board(&index);
        assert_eq!((live.width, live.height), (rest.width, rest.height));
        assert_eq!(positions(&live), positions(&rest));

        let activity = |from: &str, to: &str, transient: bool| {
            let edge = live
                .edges
                .iter()
                .find(|e| e.from == from && e.to == to && e.transient == transient)?;
            Some((edge.state, edge.activity?))
        };
        assert_eq!(
            activity("orchestrator-ui", "stores", false),
            Some((SynapseState::Firing, SynapseKind::Edit))
        );
        assert_eq!(
            activity("stores", "backend-http", false),
            Some((SynapseState::Firing, SynapseKind::Read))
        );
        assert_eq!(
            activity("backend-http", "agent-skills", true),
            Some((SynapseState::Firing, SynapseKind::Read))
        );
    }

    #[test]
    fn a_single_repo_has_no_zone_and_several_get_bridged_zones() {
        let (roger, agents) = (roger_index(), agents_index());
        let single = Network {
            indexes: &[&roger],
            ..Network::default()
        }
        .build();
        let canvas = layout_board_canvas(&single.frames, &single.bridges);
        assert!(canvas.zones.is_empty());
        assert_eq!(canvas.cards.len(), roger.domains.len());
        assert!(!canvas.column_labels.is_empty());

        let several = Network {
            indexes: &[&roger, &agents],
            filter: RepoFilter::All,
            ..Network::default()
        }
        .build();
        let canvas = layout_board_canvas(&several.frames, &several.bridges);
        assert_eq!(canvas.zones.len(), 2);
        assert_eq!(
            canvas.cards.len(),
            roger.domains.len() + agents.domains.len()
        );
        assert_eq!(canvas.bridges.len(), 1);
        assert_ne!(canvas.bridges[0].curve.start, canvas.bridges[0].curve.end);
        assert!(!rects_overlap(canvas.zones[0].rect, canvas.zones[1].rect));
    }

    #[test]
    fn a_monorepo_gets_a_zone_per_app() {
        let model = Network {
            indexes: &[&monorepo_index()],
            filter: RepoFilter::Repo("proj_mono".into()),
            ..Network::default()
        }
        .build();
        let canvas = layout_board_canvas(&model.frames, &model.bridges);
        assert_eq!(canvas.zones.len(), 3);
        assert_eq!(canvas.bridges.len(), 2);
        assert_eq!(canvas.cards.len(), 4);
    }
}
