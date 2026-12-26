use super::activity::LiveTransition;
use super::geometry::{shift, QuadCurve};
use super::layers::StructuralOrder;
use super::model::{DomainView, RepoBridge, RepoFrame};
use super::synapse::{connect, DomainEdge};
use super::zones::{bridge_links, partition, PositionedBridge, Zone};
use crate::logic::review::text::compare_labels;
use roger_core::Point;
use roger_protocol::RepoDomainEdge;
use std::cmp::{Ordering, Reverse};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

// why: satellites keep out of a window under each hub, where its label sits.
const ORBIT_ARC_MIN: f64 = 152.0 * PI / 180.0;
const ORBIT_ARC_MAX: f64 = 388.0 * PI / 180.0;
const ASPECT: f64 = 1.28;
const MAX_EMERGING: usize = 4;
const RELAX_PASSES: usize = 36;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelAlign {
    Left,
    Right,
    Center,
}

/// Submodule that orbits its domain hub.
#[derive(Debug, Clone, PartialEq)]
pub struct Satellite {
    pub id: String,
    pub label: String,
    pub path: String,
    pub file_count: usize,
    /// Added by a live thread and not in the index yet.
    pub emerging: bool,
    pub center: Point,
    pub radius: f32,
    /// Radians from the hub, clockwise from the right.
    pub angle: f32,
    pub label_align: LabelAlign,
    pub spoke_start: Point,
    pub spoke_end: Point,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphHub {
    pub view: Arc<DomainView>,
    pub center: Point,
    pub radius: f32,
    /// Zero when the domain has no submodules.
    pub orbit_radius: f32,
    /// Space reserved around the hub for its satellites and label.
    pub cluster_radius: f32,
    pub satellites: Vec<Satellite>,
}

impl GraphHub {
    fn shifted(self, by: Point) -> Self {
        Self {
            center: shift(self.center, by),
            satellites: self
                .satellites
                .into_iter()
                .map(|satellite| Satellite {
                    center: shift(satellite.center, by),
                    spoke_start: shift(satellite.spoke_start, by),
                    spoke_end: shift(satellite.spoke_end, by),
                    ..satellite
                })
                .collect(),
            ..self
        }
    }
}

/// Its label sits at `curve.midpoint()`.
pub type GraphEdge = DomainEdge<QuadCurve>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GraphLayout {
    pub width: f32,
    pub height: f32,
    pub zones: Vec<Zone>,
    pub hubs: Vec<GraphHub>,
    pub edges: Vec<GraphEdge>,
    pub bridges: Vec<PositionedBridge<QuadCurve>>,
}

fn point(x: f64, y: f64) -> Point {
    Point::new(x as f32, y as f32)
}

/// Curve between two hubs that bends around any third hub near the straight line.
fn link_hubs(from: usize, to: usize, hubs: &[GraphHub], center: Point) -> QuadCurve {
    let at = |hub: &GraphHub| (f64::from(hub.center.x), f64::from(hub.center.y));
    let (a, b) = (&hubs[from], &hubs[to]);
    let ((ax, ay), (bx, by)) = (at(a), at(b));
    let (dx, dy) = (bx - ax, by - ay);
    let dist = match dx.hypot(dy) {
        0.0 => 1.0,
        dist => dist,
    };
    let (ux, uy) = (dx / dist, dy / dist);
    let (px, py) = (-uy, ux);
    let inset = |hub: &GraphHub| (f64::from(hub.radius) + 3.0).min(dist * 0.35);
    let (start_inset, end_inset) = (inset(a), inset(b));
    let (x1, y1) = (ax + ux * start_inset, ay + uy * start_inset);
    let (x2, y2) = (bx - ux * end_inset, by - uy * end_inset);
    let (mid_x, mid_y) = ((x1 + x2) / 2.0, (y1 + y2) / 2.0);

    let mut avoid: Option<f64> = None;
    for (index, hub) in hubs.iter().enumerate() {
        if index == from || index == to {
            continue;
        }
        let (hx, hy) = at(hub);
        let (vx, vy) = (hx - ax, hy - ay);
        let along = (vx * ux + vy * uy) / dist;
        if along <= 0.1 || along >= 0.9 {
            continue;
        }
        let off = vx * px + vy * py;
        let clearance = f64::from(hub.cluster_radius) + 16.0;
        if off.abs() < clearance {
            let away = if off >= 0.0 { -1.0 } else { 1.0 };
            *avoid.get_or_insert(0.0) += away * (clearance - off.abs()) * 1.25;
        }
    }

    let bend = match avoid {
        Some(push) => {
            let limit = (dist * 0.48).min(180.0);
            push.clamp(-limit, limit)
        }
        None => {
            let toward_center =
                (f64::from(center.x) - mid_x) * px + (f64::from(center.y) - mid_y) * py;
            let side = if toward_center.abs() >= 8.0 {
                toward_center.signum()
            } else if compare_labels(&a.view.node.id, &b.view.node.id) == Ordering::Greater {
                -1.0
            } else {
                1.0
            };
            side * (dist * 0.12).clamp(16.0, 46.0)
        }
    };
    QuadCurve {
        start: point(x1, y1),
        control: point(mid_x + px * bend, mid_y + py * bend),
        end: point(x2, y2),
    }
}

struct Draft {
    view: Arc<DomainView>,
    degree: usize,
    radius: f64,
    orbit_radius: f64,
    cluster_radius: f64,
    x: f64,
    y: f64,
}

impl Draft {
    fn new(view: &Arc<DomainView>, degree: usize, compact: bool) -> Self {
        let pick = |small: f64, regular: f64| if compact { small } else { regular };
        let submodules = view.node.submodules.len();
        let size = (view.node.file_count.max(1) as f64).sqrt();
        let links = degree.min(4) as f64;
        let radius = if compact {
            (20.0 + size * 1.15 + links * 1.3).clamp(21.0, 32.0)
        } else {
            (24.0 + size * 1.35 + links * 1.6).clamp(25.0, 38.0)
        };
        let orbit_radius = match submodules {
            0 => 0.0,
            1..=5 => radius + pick(25.0, 31.0),
            _ => radius + pick(25.0, 31.0) + pick(7.0, 9.0),
        };
        let cluster_radius = if submodules > 0 {
            orbit_radius + pick(18.0, 22.0)
        } else {
            radius + pick(28.0, 34.0)
        };
        Self {
            view: view.clone(),
            degree,
            radius,
            orbit_radius,
            cluster_radius,
            x: 0.0,
            y: 0.0,
        }
    }

    fn place(&mut self, x: f64, y: f64) {
        self.x = x;
        self.y = y;
    }
}

fn largest_cluster(ring: &[&mut Draft]) -> f64 {
    ring.iter()
        .map(|hub| hub.cluster_radius)
        .fold(0.0, f64::max)
}

fn circumference(ring: &[&mut Draft], gap: f64) -> f64 {
    ring.iter().map(|hub| hub.cluster_radius * 2.0 + gap).sum()
}

/// Spreads hubs along an ellipse, each with an arc in proportion to its size.
fn place_on_ring(
    ring: &mut [&mut Draft],
    gap: f64,
    start: f64,
    radii: impl Fn(usize) -> (f64, f64),
) {
    let total = circumference(ring, gap);
    let mut cursor = start;
    for (index, hub) in ring.iter_mut().enumerate() {
        let span = (hub.cluster_radius * 2.0 + gap) / total * TAU;
        let angle = cursor + span / 2.0;
        let (rx, ry) = radii(index);
        hub.place(angle.cos() * rx, angle.sin() * ry);
        cursor += span;
    }
}

/// Splits off the most connected hubs, which sit inside the outer ring. Both keep their order.
fn split_rings(drafts: &mut [Draft]) -> (Vec<&mut Draft>, Vec<&mut Draft>) {
    let inner_count = match drafts.len() {
        0..=9 => 1,
        10..=13 => 2,
        14..=18 => 3,
        _ => 4,
    };
    let score = |hub: &Draft| {
        let is_central = matches!(hub.view.node.layer.as_str(), "core" | "data" | "api");
        hub.degree * 6 + if is_central { 3 } else { 0 }
    };
    let mut ranked: Vec<usize> = (0..drafts.len()).collect();
    ranked.sort_by(|a, b| {
        let (a, b) = (&drafts[*a], &drafts[*b]);
        let rank = |hub: &Draft| Reverse((score(hub), hub.view.node.file_count));
        rank(a)
            .cmp(&rank(b))
            .then_with(|| compare_labels(&a.view.node.id, &b.view.node.id))
    });
    ranked.truncate(inner_count);
    let (inner, outer): (Vec<_>, Vec<_>) = drafts
        .iter_mut()
        .enumerate()
        .partition(|(index, _)| ranked.contains(index));
    let hubs = |ring: Vec<(usize, _)>| ring.into_iter().map(|(_, hub)| hub).collect();
    (hubs(inner), hubs(outer))
}

fn place_two_rings(drafts: &mut [Draft], gap: f64, ring_gap: f64) {
    let (mut inner, mut outer) = split_rings(drafts);
    match inner.as_mut_slice() {
        [only] => only.place(0.0, 0.0),
        [a, b] => {
            let half = (a.cluster_radius + b.cluster_radius + gap * 1.2) / 2.0;
            a.place(-half, -10.0);
            b.place(half, 10.0);
        }
        ring => {
            let radius = (circumference(ring, gap) / TAU).max(largest_cluster(ring) * 1.35);
            place_on_ring(ring, gap, -FRAC_PI_2, |_| (radius * 1.18, radius / 1.12));
        }
    }
    let inner_extent = inner
        .iter()
        .map(|hub| hub.x.hypot(hub.y) + hub.cluster_radius)
        .fold(0.0, f64::max);
    let circle = circumference(&outer, gap) / TAU;
    let ry =
        (inner_extent + largest_cluster(&outer).max(40.0) + ring_gap).max(circle / ASPECT.sqrt());
    let rx = (ry * ASPECT).max(circle * ASPECT.sqrt());
    let staggers = outer.len() >= 6;
    place_on_ring(&mut outer, gap, -PI * 0.82, |index| {
        let stagger = match index % 2 {
            _ if !staggers => 0.0,
            0 => 12.0,
            _ => -10.0,
        };
        (rx + stagger, ry + stagger)
    });
}

/// Pushes overlapping clusters apart until none touch.
fn relax(drafts: &mut [Draft], clearance: f64) {
    for _ in 0..RELAX_PASSES {
        let mut moved = false;
        for i in 0..drafts.len() {
            for j in i + 1..drafts.len() {
                let (head, tail) = drafts.split_at_mut(j);
                let (a, b) = (&mut head[i], &mut tail[0]);
                let (dx, dy) = (b.x - a.x, b.y - a.y);
                let dist = dx.hypot(dy);
                let wanted = a.cluster_radius + b.cluster_radius + clearance;
                if dist >= wanted {
                    continue;
                }
                let push = (wanted - dist) / 2.0 + 0.5;
                let angle = if dist > 0.001 {
                    dy.atan2(dx)
                } else {
                    (i + j) as f64 * 0.85
                };
                let (ox, oy) = (angle.cos() * push, angle.sin() * push);
                a.x -= ox;
                a.y -= oy;
                b.x += ox;
                b.y += oy;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

fn satellite_angles(count: usize, outward: f64, compact: bool) -> Vec<f64> {
    let wrapped = match outward.rem_euclid(TAU) {
        angle if angle < ORBIT_ARC_MIN => angle + TAU,
        angle => angle,
    };
    let outward = wrapped.clamp(ORBIT_ARC_MIN + 0.14, ORBIT_ARC_MAX - 0.14);
    let (start, step) = match count {
        0 | 1 => (outward, 0.0),
        2..=5 => {
            let step = if compact { 0.72 } else { 0.78 };
            let gaps = (count - 1) as f64;
            let span = (gaps * step).min(ORBIT_ARC_MAX - ORBIT_ARC_MIN - 0.16);
            let start = (outward - span / 2.0)
                .min(ORBIT_ARC_MAX - 0.08 - span)
                .max(ORBIT_ARC_MIN + 0.08);
            (start, span / gaps)
        }
        _ => {
            let span = ORBIT_ARC_MAX - ORBIT_ARC_MIN - 0.12;
            (ORBIT_ARC_MIN + 0.06, span / (count - 1) as f64)
        }
    };
    (0..count).map(|i| start + i as f64 * step).collect()
}

fn build_satellites(
    hub: &Draft,
    origin: (f64, f64),
    outward: f64,
    compact: bool,
) -> Vec<Satellite> {
    struct Slot<'a> {
        id: &'a str,
        label: &'a str,
        path: &'a str,
        file_count: usize,
        emerging: bool,
        orbit: f64,
        radius: f64,
        angle: f64,
    }
    let pick = |small: f64, regular: f64| if compact { small } else { regular };
    let place = |slot: Slot| {
        let (sin, cos) = slot.angle.sin_cos();
        let (x, y) = (origin.0 + cos * slot.orbit, origin.1 + sin * slot.orbit);
        let (from_hub, from_dot) = (hub.radius + 2.0, slot.radius + 2.0);
        Satellite {
            id: slot.id.to_string(),
            label: slot.label.to_string(),
            path: slot.path.to_string(),
            file_count: slot.file_count,
            emerging: slot.emerging,
            center: point(x, y),
            radius: slot.radius as f32,
            angle: slot.angle as f32,
            label_align: if cos.abs() < 0.28 {
                LabelAlign::Center
            } else if cos >= 0.0 {
                LabelAlign::Left
            } else {
                LabelAlign::Right
            },
            spoke_start: point(origin.0 + cos * from_hub, origin.1 + sin * from_hub),
            spoke_end: point(x - cos * from_dot, y - sin * from_dot),
        }
    };

    let submodules = &hub.view.node.submodules;
    let angles = satellite_angles(submodules.len(), outward, compact);
    let mut satellites: Vec<Satellite> = submodules
        .iter()
        .zip(&angles)
        .map(|(submodule, angle)| {
            let size = (submodule.file_count.max(1) as f64).sqrt();
            place(Slot {
                id: &submodule.id,
                label: &submodule.label,
                path: &submodule.path,
                file_count: submodule.file_count,
                emerging: false,
                orbit: hub.orbit_radius,
                radius: if compact {
                    (4.2 + size * 0.55).clamp(4.2, 6.8)
                } else {
                    (4.8 + size * 0.65).clamp(4.8, 7.8)
                },
                angle: *angle,
            })
        })
        .collect();

    let outer_orbit = if hub.orbit_radius > 0.0 {
        hub.orbit_radius + pick(12.0, 15.0)
    } else {
        hub.radius + pick(24.0, 30.0)
    };
    const EMERGING_DEGREES: [f64; MAX_EMERGING] = [235.0, 305.0, 200.0, 340.0];
    let emerging = hub.view.activity.emerging.iter().zip(EMERGING_DEGREES);
    satellites.extend(emerging.map(|(item, degrees)| {
        let slot = degrees * PI / 180.0;
        let is_taken = angles.iter().any(|used| (used - slot).abs() < 0.16);
        place(Slot {
            id: &item.id,
            label: &item.label,
            path: &item.path,
            file_count: item.files.len(),
            emerging: true,
            orbit: outer_orbit,
            radius: pick(5.0, 5.8),
            angle: if is_taken { slot + 0.2 } else { slot },
        })
    }));
    satellites
}

struct PlacedHubs {
    hubs: Vec<GraphHub>,
    width: f32,
    height: f32,
    center: Point,
}

fn place_hubs(domains: &[Arc<DomainView>], edges: &[RepoDomainEdge], compact: bool) -> PlacedHubs {
    let pick = |small: f64, regular: f64| if compact { small } else { regular };
    let gap = pick(30.0, 42.0);
    let order = StructuralOrder::new(edges);
    let mut drafts: Vec<Draft> = domains
        .iter()
        .map(|view| Draft::new(view, order.degree(view), compact))
        .collect();
    drafts.sort_by(|a, b| order.compare(&a.view, &b.view));

    match drafts.as_mut_slice() {
        [_] => {}
        [a, b] => {
            let half = (a.cluster_radius + b.cluster_radius + gap * 1.4) / 2.0;
            a.place(-half, 0.0);
            b.place(half, 0.0);
        }
        few if few.len() <= 7 => {
            let mut ring: Vec<&mut Draft> = few.iter_mut().collect();
            let radius = (circumference(&ring, gap) / TAU).max(largest_cluster(&ring) * 1.45);
            place_on_ring(&mut ring, gap, -PI * 0.78, |_| {
                (radius * ASPECT.sqrt(), radius / ASPECT.sqrt())
            });
        }
        many => place_two_rings(many, gap, pick(42.0, 56.0)),
    }
    relax(&mut drafts, pick(18.0, 26.0));

    // why: summed in structural order, because the caller's order follows activity and would make
    // the layout drift while agents work.
    let count = drafts.len() as f64;
    let center_x = drafts.iter().map(|hub| hub.x).sum::<f64>() / count;
    let center_y = drafts.iter().map(|hub| hub.y).sum::<f64>() / count;
    let outward = |hub: &Draft| {
        let (dx, dy) = (hub.x - center_x, hub.y - center_y);
        if dx.hypot(dy) > 12.0 {
            dy.atan2(dx)
        } else {
            -FRAC_PI_2
        }
    };

    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for hub in &drafts {
        let half_width = (hub.radius + 46.0).max(hub.cluster_radius);
        min_x = min_x.min(hub.x - half_width);
        max_x = max_x.max(hub.x + half_width);
        min_y = min_y.min(hub.y - hub.cluster_radius);
        max_y = max_y.max(hub.y + (hub.radius + 42.0).max(hub.cluster_radius));
        for satellite in build_satellites(hub, (hub.x, hub.y), outward(hub), compact)
            .iter()
            .filter(|satellite| !satellite.emerging)
        {
            let reach = f64::from(satellite.radius) + 18.0;
            let (x, y) = (f64::from(satellite.center.x), f64::from(satellite.center.y));
            min_x = min_x.min(x - reach);
            max_x = max_x.max(x + reach);
            min_y = min_y.min(y - reach);
            max_y = max_y.max(y + reach);
        }
    }

    let (pad_x, pad_y) = (pick(52.0, 76.0), pick(48.0, 68.0));
    let (shift_x, shift_y) = (pad_x - min_x, pad_y - min_y);
    let round = |size: f64| (size + 0.5).floor() as f32;
    PlacedHubs {
        hubs: drafts
            .iter()
            .map(|hub| {
                let origin = (hub.x + shift_x, hub.y + shift_y);
                GraphHub {
                    view: hub.view.clone(),
                    center: point(origin.0, origin.1),
                    radius: hub.radius as f32,
                    orbit_radius: hub.orbit_radius as f32,
                    cluster_radius: hub.cluster_radius as f32,
                    satellites: build_satellites(hub, origin, outward(hub), compact),
                }
            })
            .collect(),
        width: round(max_x - min_x + pad_x * 2.0).max(360.0),
        height: round(max_y - min_y + pad_y * 2.0).max(260.0),
        center: point(center_x + shift_x, center_y + shift_y),
    }
}

fn connect_hubs(
    hubs: &[GraphHub],
    edges: &[RepoDomainEdge],
    transitions: &[LiveTransition],
    center: Point,
) -> Vec<GraphEdge> {
    let views: Vec<Arc<DomainView>> = hubs.iter().map(|hub| hub.view.clone()).collect();
    connect("graph:", &views, edges, transitions, |from, to| {
        link_hubs(from, to, hubs, center)
    })
}

/// Lays one repo out as a constellation: a hub per domain with its submodules in orbit. Hub
/// positions depend only on the index, never on activity.
pub fn layout_graph(
    domains: &[Arc<DomainView>],
    edges: &[RepoDomainEdge],
    transitions: &[LiveTransition],
    compact: bool,
) -> GraphLayout {
    if domains.is_empty() {
        return GraphLayout {
            width: 320.0,
            height: 180.0,
            ..GraphLayout::default()
        };
    }
    let placed = place_hubs(domains, edges, compact);
    GraphLayout {
        width: placed.width,
        height: placed.height,
        edges: connect_hubs(&placed.hubs, edges, transitions, placed.center),
        hubs: placed.hubs,
        ..GraphLayout::default()
    }
}

/// Lays every frame out on one canvas, with a zone per app or repo when there are several.
pub fn layout_graph_canvas(frames: &[RepoFrame], bridges: &[RepoBridge]) -> GraphLayout {
    if frames.is_empty() {
        return GraphLayout {
            width: 640.0,
            height: 360.0,
            ..GraphLayout::default()
        };
    }
    let Some((contents, grid)) = partition(frames, 20.0, 260.0) else {
        let frame = &frames[0];
        return layout_graph(
            &frame.all_domains,
            &frame.all_edges,
            &frame.live_transitions,
            false,
        );
    };

    let hubs_by_zone: Vec<PlacedHubs> = contents
        .iter()
        .map(|content| place_hubs(&content.domains, &content.edges, true))
        .collect();
    let sizes: Vec<(f32, f32)> = hubs_by_zone.iter().map(|z| (z.width, z.height)).collect();
    let placed = grid.place(&sizes);
    let mut canvas = GraphLayout {
        width: placed.width,
        height: placed.height,
        ..GraphLayout::default()
    };
    for (at, (content, zone_hubs)) in contents.into_iter().zip(hubs_by_zone).enumerate() {
        let origin = placed.origins[at];
        let (width, height) = sizes[at];
        let hubs: Vec<GraphHub> = zone_hubs
            .hubs
            .into_iter()
            .map(|hub| hub.shifted(origin))
            .collect();
        let center = Point::new(origin.x + width / 2.0, origin.y + height / 2.0);
        canvas.edges.extend(connect_hubs(
            &hubs,
            &content.edges,
            &content.transitions,
            center,
        ));
        canvas.hubs.extend(hubs);
        canvas.zones.push(Zone {
            rect: grid.zone_rect(origin, sizes[at]),
            ..content.zone
        });
    }

    let center = Point::new(canvas.width / 2.0, canvas.height / 2.0);
    let views: Vec<&Arc<DomainView>> = canvas.hubs.iter().map(|hub| &hub.view).collect();
    canvas.bridges = bridge_links(frames, bridges, &views)
        .into_iter()
        .map(|link| PositionedBridge {
            curve: link_hubs(link.from, link.to, &canvas.hubs, center),
            bridge: link.bridge,
            active: link.active,
        })
        .collect();
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logic::review::domain_network::activity::{LiveTaskActivity, SynapseKind};
    use crate::logic::review::domain_network::model::RepoFilter;
    use crate::logic::review::domain_network::synapse::SynapseState;
    use crate::logic::review::test_support::{
        agents_index, dense_roger_index, monorepo_index, rects_overlap, task, tool_call,
        tool_call_at, Network,
    };

    fn assert_finite(curve: &QuadCurve) {
        let mid = curve.midpoint();
        for p in [curve.start, curve.control, curve.end, mid] {
            assert!(p.x.is_finite() && p.y.is_finite());
        }
        assert_ne!(curve.control, mid);
    }

    #[test]
    fn hubs_and_satellites_never_overlap() {
        let index = dense_roger_index();
        let model = Network {
            indexes: &[&index],
            smart_focus: false,
            ..Network::default()
        }
        .build();
        let layout = layout_graph(&model.frames[0].all_domains, &index.edges, &[], false);
        assert_eq!(layout.hubs.len(), index.domains.len());
        assert_eq!(layout.edges.len(), index.edges.len());

        for (i, a) in layout.hubs.iter().enumerate() {
            for b in &layout.hubs[i + 1..] {
                let gap = (b.center.x - a.center.x).hypot(b.center.y - a.center.y);
                assert!(gap >= a.cluster_radius + b.cluster_radius);
            }
            assert!(a.radius >= 25.0);
            for satellite in &a.satellites {
                assert!(satellite.radius < a.radius * 0.4);
                assert_ne!(satellite.spoke_start, satellite.spoke_end);
                let degrees = satellite.angle.to_degrees().rem_euclid(360.0);
                assert!(!(32.0..=148.0).contains(&degrees));
            }
        }
        layout
            .edges
            .iter()
            .for_each(|edge| assert_finite(&edge.curve));
    }

    #[test]
    fn live_activity_never_moves_hubs_or_submodules() {
        let index = dense_roger_index();
        let resting = Network {
            indexes: &[&index],
            ..Network::default()
        }
        .build();
        let calls = [
            tool_call(
                "read_file",
                "read_file src/lib/components/orchestrator/RepoDomainNetwork.svelte",
            ),
            tool_call(
                "edit_file",
                "edit_file src/lib/stores/orchestrator.svelte.ts",
            ),
        ];
        let added = ["src/lib/components/orchestrator/GraphLegend.svelte".to_string()];
        let active = Network {
            indexes: &[&index],
            tasks: &[task("t_graph_live", "Add Graph View canvas")],
            live: &[(
                "t_graph_live",
                LiveTaskActivity {
                    activity: Some("Editing Graph View"),
                    tool_calls: &calls,
                    added_files: &added,
                    ..LiveTaskActivity::default()
                },
            )],
            ..Network::default()
        }
        .build();
        let rest = layout_graph(&resting.frames[0].all_domains, &index.edges, &[], false);
        let frame = &active.frames[0];
        let live = layout_graph(
            &frame.all_domains,
            &index.edges,
            &frame.live_transitions,
            false,
        );

        assert_eq!((live.width, live.height), (rest.width, rest.height));
        for (now, before) in live.hubs.iter().zip(&rest.hubs) {
            assert_eq!(now.view.node.id, before.view.node.id);
            assert_eq!(now.center, before.center);
            assert_eq!(now.radius, before.radius);
            let indexed = |hub: &GraphHub| -> Vec<Satellite> {
                let satellites = hub.satellites.iter().filter(|s| !s.emerging);
                satellites.cloned().collect()
            };
            assert_eq!(indexed(now), before.satellites);
        }
        let ui = live
            .hubs
            .iter()
            .find(|hub| hub.view.node.id == "orchestrator-ui")
            .unwrap();
        assert!(ui
            .satellites
            .iter()
            .any(|s| s.emerging && s.label == "Graph Legend"));
        let link = live
            .edges
            .iter()
            .find(|edge| !edge.transient && edge.from == "orchestrator-ui" && edge.to == "stores")
            .unwrap();
        assert_eq!(link.state, SynapseState::Firing);
        assert_eq!(link.activity, Some(SynapseKind::Edit));
    }

    #[test]
    fn a_single_repo_has_no_zone_and_several_get_bridged_zones() {
        let (roger, agents) = (dense_roger_index(), agents_index());
        let single = Network {
            indexes: &[&roger],
            ..Network::default()
        }
        .build();
        let canvas = layout_graph_canvas(&single.frames, &single.bridges);
        assert!(canvas.zones.is_empty());
        assert_eq!(canvas.hubs.len(), roger.domains.len());

        let several = Network {
            indexes: &[&roger, &agents],
            filter: RepoFilter::All,
            ..Network::default()
        }
        .build();
        let canvas = layout_graph_canvas(&several.frames, &several.bridges);
        assert_eq!(canvas.zones.len(), 2);
        assert_eq!(
            canvas.hubs.len(),
            roger.domains.len() + agents.domains.len()
        );
        assert_eq!(canvas.bridges.len(), 1);
        assert_finite(&canvas.bridges[0].curve);
        assert!(!rects_overlap(canvas.zones[0].rect, canvas.zones[1].rect));
    }

    #[test]
    fn a_monorepo_gets_app_zones_and_drills_into_one_app() {
        let index = monorepo_index();
        let calls = [tool_call_at(
            "edit_file",
            "/Users/dev/monorepo/apps/backend/src/catalog/suppliers/import.ts",
        )];
        let live = [(
            "task_mono",
            LiveTaskActivity {
                tool_calls: &calls,
                ..LiveTaskActivity::default()
            },
        )];
        let mono_task = roger_protocol::OrchTask {
            project_id: Some("proj_mono".into()),
            ..task("task_mono", "Fix supplier import retries")
        };
        let network = Network {
            indexes: &[&index],
            tasks: &[mono_task],
            live: &live,
            filter: RepoFilter::Repo("proj_mono".into()),
            ..Network::default()
        };
        let model = network.build();
        let canvas = layout_graph_canvas(&model.frames, &model.bridges);
        let app_ids: Vec<&str> = canvas
            .zones
            .iter()
            .map(|zone| zone.app.as_ref().unwrap().id.as_str())
            .collect();
        assert_eq!(app_ids, ["app-backend", "app-frontend", "app-packages"]);
        assert!(canvas.zones[0].is_active());
        assert_eq!(canvas.bridges.len(), 2);
        assert_eq!(canvas.hubs.len(), 4);

        let drilled = Network {
            app_id: Some("app-backend"),
            live: &[],
            ..network
        }
        .build();
        let canvas = layout_graph_canvas(&drilled.frames, &drilled.bridges);
        assert!(canvas.zones.is_empty());
        assert_eq!((canvas.hubs.len(), canvas.edges.len()), (2, 1));
    }
}
