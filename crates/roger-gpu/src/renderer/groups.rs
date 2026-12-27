use crate::pipeline::{BatchBind, PassSegment, QuadInstance, SCRATCH_H, SCRATCH_W};

pub(super) const EMPTY_BBOX: [f32; 4] = [
    f32::INFINITY,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::NEG_INFINITY,
];

pub(super) struct GroupFrame {
    pub(super) depth: usize,
    pub(super) opacity: f32,
    pub(super) cleared: bool,
    pub(super) bbox: [f32; 4],
    pub(super) deferred_start: Option<(usize, usize)>,
}

#[derive(Default)]
pub(super) struct ScratchPacker {
    x: u32,
    y: u32,
    row_h: u32,
}

impl ScratchPacker {
    pub(super) fn alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let pw = w.checked_add(2)?;
        let ph = h.checked_add(2)?;
        if pw > SCRATCH_W || ph > SCRATCH_H {
            return None;
        }
        if self.x + pw > SCRATCH_W {
            self.y += self.row_h;
            self.x = 0;
            self.row_h = 0;
        }
        if self.y + ph > SCRATCH_H {
            return None;
        }
        let slot = (self.x + 1, self.y + 1);
        self.x += pw;
        self.row_h = self.row_h.max(ph);
        Some(slot)
    }
}

#[derive(Default)]
pub(super) struct DeferredDepth0 {
    pub(super) quads: Vec<QuadInstance>,
    pub(super) batches: Vec<(u32, BatchBind)>,
    pub(super) blits: Vec<QuadInstance>,
    pub(super) bboxes: Vec<[f32; 4]>,
}

pub(super) fn bboxes_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

pub(super) fn quads_overlap_any(quads: &[QuadInstance], bboxes: &[[f32; 4]]) -> bool {
    let mut qb = EMPTY_BBOX;
    extend_group_bbox(&mut qb, quads);
    if qb[0] >= qb[2] || qb[1] >= qb[3] {
        return false;
    }
    bboxes.iter().any(|b| bboxes_overlap(qb, *b))
}

pub(super) fn flush_deferred_depth0(
    deferred: &mut DeferredDepth0,
    instances: &mut Vec<QuadInstance>,
    image_batches: &mut Vec<(u32, BatchBind)>,
    pass_segments: &mut Vec<PassSegment>,
    main_cleared: &mut bool,
    seg_start: &mut u32,
) {
    if deferred.bboxes.is_empty() {
        return;
    }
    let main_end = instances.len() as u32;
    if main_end > *seg_start || !*main_cleared {
        pass_segments.push(PassSegment {
            target: None,
            clear: !*main_cleared,
            start: *seg_start,
            end: main_end,
        });
        *main_cleared = true;
    }
    let group_start = instances.len() as u32;
    for (rel_idx, bind) in deferred.batches.drain(..) {
        image_batches.push((group_start + rel_idx, bind));
    }
    instances.append(&mut deferred.quads);
    let group_end = instances.len() as u32;
    pass_segments.push(PassSegment {
        target: Some(0),
        clear: true,
        start: group_start,
        end: group_end,
    });
    let blit_start = instances.len() as u32;
    image_batches.push((blit_start, BatchBind::Group(0)));
    instances.append(&mut deferred.blits);
    let blit_end = instances.len() as u32;
    image_batches.push((blit_end, BatchBind::Blank));
    deferred.bboxes.clear();
    *seg_start = blit_start;
}

pub(super) fn extend_group_bbox(bbox: &mut [f32; 4], quads: &[QuadInstance]) {
    for q in quads {
        let blur = if q.params[2] == 1.0 { q.params[1] * 3.0 } else { 0.0 };
        let qx0 = (q.bounds[0] - blur).max(q.clip_rect[0]);
        let qy0 = (q.bounds[1] - blur).max(q.clip_rect[1]);
        let qx1 = (q.bounds[0] + q.bounds[2] + blur).min(q.clip_rect[0] + q.clip_rect[2]);
        let qy1 = (q.bounds[1] + q.bounds[3] + blur).min(q.clip_rect[1] + q.clip_rect[3]);
        if qx1 > qx0 && qy1 > qy0 {
            bbox[0] = bbox[0].min(qx0);
            bbox[1] = bbox[1].min(qy0);
            bbox[2] = bbox[2].max(qx1);
            bbox[3] = bbox[3].max(qy1);
        }
    }
}
