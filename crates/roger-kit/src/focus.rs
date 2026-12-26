use roger_core::{
    Border, Color, CornerRadii, FocusStop, FrameInteraction, FrameOutput, LayerRegion, NodeId,
    PaintCommand, Rect, ResolvedTokens,
};

pub(crate) fn trap(frame: &FrameInteraction) -> Option<&LayerRegion> {
    frame.layers.iter().rev().find(|l| l.takes_focus)
}

pub(crate) fn within(frame: &FrameInteraction, layer: &LayerRegion, node: NodeId) -> bool {
    if layer.span.contains(node) {
        return true;
    }
    let mut current = frame.layers.iter().find(|l| l.span.contains(node));
    while let Some(l) = current {
        if l.id == layer.id {
            return true;
        }
        current = l.parent.map(|p| &frame.layers[p]);
    }
    false
}

pub(crate) fn stops(frame: &FrameInteraction) -> Vec<&FocusStop> {
    match trap(frame) {
        Some(layer) => frame
            .stops
            .iter()
            .filter(|s| within(frame, layer, s.node))
            .collect(),
        None => frame.stops.iter().collect(),
    }
}

pub(crate) fn step<'a>(
    stops: &[&'a FocusStop],
    current: Option<&str>,
    forward: bool,
) -> Option<&'a FocusStop> {
    if stops.is_empty() {
        return None;
    }
    let at = current.and_then(|id| stops.iter().position(|s| s.id == id));
    let next = match (at, forward) {
        (Some(i), true) => (i + 1) % stops.len(),
        (Some(i), false) => (i + stops.len() - 1) % stops.len(),
        (None, true) => 0,
        (None, false) => stops.len() - 1,
    };
    Some(stops[next])
}

pub(crate) fn paint_ring(frame: &mut FrameOutput, id: &str, tokens: &ResolvedTokens) {
    let Some(stop) = frame.interaction.stop(id) else {
        return;
    };
    const OUTSET: f32 = 3.0;
    let b = stop.bounds;
    let grow = |r: f32| r.min(b.height * 0.5) + OUTSET;
    let ring = PaintCommand::Rect {
        bounds: Rect::new(
            b.x - OUTSET,
            b.y - OUTSET,
            b.width + OUTSET * 2.0,
            b.height + OUTSET * 2.0,
        ),
        radii: CornerRadii {
            tl: grow(stop.radii.tl),
            tr: grow(stop.radii.tr),
            br: grow(stop.radii.br),
            bl: grow(stop.radii.bl),
        },
        fill: Color::TRANSPARENT,
        border: Some(Border::new(2.0, tokens.focus_ring)),
        shadow: None,
    };
    match stop.clip {
        Some(clip) => {
            frame
                .paint_list
                .push(PaintCommand::PushClip { bounds: clip });
            frame.paint_list.push(ring);
            frame.paint_list.push(PaintCommand::PopClip);
        }
        None => frame.paint_list.push(ring),
    }
}
