use crate::element::{is_layer, Element, ElementKind, TextTracking};
use roger_core::{Color, RichText, Role, TextMeasurer, TextStyle};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

pub fn cut_to_width(
    text: &str,
    style: &TextStyle,
    width: f32,
    measurer: &dyn TextMeasurer,
) -> String {
    let fits = |shown: &str| measurer.measure(shown, style, None).width <= width + 0.5;
    let line = text.lines().next().unwrap_or_default();
    if line.len() == text.len() && fits(line) {
        return text.to_string();
    }
    let ends: Vec<usize> = std::iter::once(0)
        .chain(line.grapheme_indices(true).map(|(at, g)| at + g.len()))
        .collect();
    let cut = |end: usize| format!("{}…", line[..end].trim_end());
    let kept = ends.partition_point(|&end| fits(&cut(end)));
    cut(ends[kept.saturating_sub(1)])
}

pub fn cut_to_lines(
    text: &str,
    style: &TextStyle,
    width: f32,
    max_lines: usize,
    measurer: &dyn TextMeasurer,
) -> String {
    let limit = max_lines.max(1);
    if text.is_empty() {
        return String::new();
    }
    if width <= 0.0 {
        return "…".to_string();
    }
    if limit == 1 && !style.wrap {
        return cut_to_width(text, style, width, measurer);
    }
    let measure_style = TextStyle {
        wrap: true,
        ..style.clone()
    };
    let full = measurer.measure(text, &measure_style, Some(width));
    if full.line_count <= limit && full.width <= width + 0.5 {
        return text.to_string();
    }
    let ends: Vec<usize> = std::iter::once(0)
        .chain(text.grapheme_indices(true).map(|(at, g)| at + g.len()))
        .collect();
    let clamp_w = (width - 0.5).max(1.0);
    let cut = |end: usize| format!("{}…", text[..end].trim_end());
    let fits = |end: usize| {
        let m = measurer.measure(&cut(end), &measure_style, Some(clamp_w));
        m.line_count <= limit && m.width <= width + 0.5
    };
    let mut lo = 0usize;
    let mut step = 1usize;
    while step < ends.len() && fits(ends[step]) {
        lo = step;
        step *= 2;
    }
    let hi = step.min(ends.len());
    let kept = ends[lo..hi].partition_point(|&end| fits(end));
    let idx = (lo + kept).saturating_sub(1);
    cut(ends[idx])
}

pub(crate) fn cut_rich_to_width(
    rich: &Arc<RichText>,
    width: f32,
    measurer: &dyn TextMeasurer,
) -> Arc<RichText> {
    let has_newline = rich.spans.iter().any(|s| s.text.contains('\n'));
    if !has_newline && measurer.layout_rich(rich, None).width <= width + 0.5 {
        return Arc::clone(rich);
    }
    let mut first_line: Vec<(usize, &str)> = Vec::new();
    for (idx, span) in rich.spans.iter().enumerate() {
        if let Some(nl) = span.text.find('\n') {
            if nl > 0 {
                first_line.push((idx, &span.text[..nl]));
            }
            break;
        }
        first_line.push((idx, span.text.as_str()));
    }
    let mut cuts: Vec<(usize, usize)> = vec![(0, 0)];
    for &(span_idx, slice) in &first_line {
        for (at, g) in slice.grapheme_indices(true) {
            cuts.push((span_idx, at + g.len()));
        }
    }
    let build = |limit: (usize, usize)| -> RichText {
        let mut spans = Vec::new();
        for &(span_idx, slice) in &first_line {
            if span_idx < limit.0 {
                let mut span = rich.spans[span_idx].clone();
                span.text = slice.to_string();
                spans.push(span);
            } else if span_idx == limit.0 {
                let prefix = &slice[..limit.1.min(slice.len())];
                if !prefix.is_empty() {
                    let mut span = rich.spans[span_idx].clone();
                    span.text = prefix.to_string();
                    spans.push(span);
                }
                break;
            }
        }
        while let Some(last) = spans.last_mut() {
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                spans.pop();
            } else {
                if trimmed.len() != last.text.len() {
                    last.text.truncate(trimmed.len());
                }
                break;
            }
        }
        if let Some(last) = spans.last_mut() {
            last.text.push('…');
        } else {
            let mut span = rich.spans.first().cloned().unwrap_or_else(|| {
                roger_core::TextSpan::new(
                    "…",
                    &TextStyle {
                        font: roger_core::FontKind::Sans,
                        size: rich.size,
                        weight: rich.weight,
                        line_height: rich.line_height,
                        color: Color::WHITE,
                        align: rich.align,
                        wrap: false,
                    },
                )
            });
            span.text = "…".into();
            spans.push(span);
        }
        RichText {
            spans,
            wrap: false,
            ..(**rich).clone()
        }
    };
    let kept = cuts.partition_point(|&limit| {
        let candidate = build(limit);
        measurer.layout_rich(&candidate, None).width <= width + 0.5
    });
    Arc::new(build(cuts[kept.saturating_sub(1)]))
}

fn rich_line_count(layout: &roger_core::RichLayout) -> usize {
    if !layout.lines.is_empty() {
        layout.lines.len()
    } else {
        (layout.height / layout.line_height.max(1.0))
            .round()
            .max(1.0) as usize
    }
}

pub(crate) fn cut_rich_to_lines(
    rich: &Arc<RichText>,
    width: f32,
    max_lines: usize,
    measurer: &dyn TextMeasurer,
) -> Arc<RichText> {
    let limit = max_lines.max(1);
    if limit == 1 && !rich.wrap {
        return cut_rich_to_width(rich, width, measurer);
    }
    let wrapped_owned;
    let wrapped = if rich.wrap {
        rich.as_ref()
    } else {
        wrapped_owned = RichText {
            wrap: true,
            ..(**rich).clone()
        };
        &wrapped_owned
    };
    let full = measurer.layout_rich(wrapped, Some(width));
    if rich_line_count(&full) <= limit && full.width <= width + 0.5 {
        return Arc::clone(rich);
    }
    let mut cuts: Vec<(usize, usize)> = vec![(0, 0)];
    for (span_idx, span) in rich.spans.iter().enumerate() {
        for (at, g) in span.text.grapheme_indices(true) {
            cuts.push((span_idx, at + g.len()));
        }
    }
    let build = |cut_at: (usize, usize)| -> RichText {
        let mut spans = Vec::new();
        for (span_idx, span) in rich.spans.iter().enumerate() {
            if span_idx < cut_at.0 {
                spans.push(span.clone());
            } else if span_idx == cut_at.0 {
                let prefix = &span.text[..cut_at.1.min(span.text.len())];
                if !prefix.is_empty() {
                    let mut clipped = span.clone();
                    clipped.text = prefix.to_string();
                    spans.push(clipped);
                }
                break;
            }
        }
        while let Some(last) = spans.last_mut() {
            let trimmed = last.text.trim_end();
            if trimmed.is_empty() {
                spans.pop();
            } else {
                if trimmed.len() != last.text.len() {
                    last.text.truncate(trimmed.len());
                }
                break;
            }
        }
        if let Some(last) = spans.last_mut() {
            last.text.push('…');
        } else {
            let mut span = rich.spans.first().cloned().unwrap_or_else(|| {
                roger_core::TextSpan::new(
                    "…",
                    &TextStyle {
                        font: roger_core::FontKind::Sans,
                        size: rich.size,
                        weight: rich.weight,
                        line_height: rich.line_height,
                        color: Color::WHITE,
                        align: rich.align,
                        wrap: true,
                    },
                )
            });
            span.text = "…".into();
            spans.push(span);
        }
        RichText {
            spans,
            wrap: true,
            ..(**rich).clone()
        }
    };
    let clamp_w = (width - 0.5).max(1.0);
    let fits = |cut_at: (usize, usize)| {
        let candidate = build(cut_at);
        let layout = measurer.layout_rich(&candidate, Some(clamp_w));
        rich_line_count(&layout) <= limit && layout.width <= width + 0.5
    };
    let mut lo = 0usize;
    let mut step = 1usize;
    while step < cuts.len() && fits(cuts[step]) {
        lo = step;
        step *= 2;
    }
    let hi = step.min(cuts.len());
    let kept = cuts[lo..hi].partition_point(|&cut_at| fits(cut_at));
    let idx = (lo + kept).saturating_sub(1);
    Arc::new(build(cuts[idx]))
}

pub fn apply_text_tracking(root: &mut Element) {
    apply_tracking_inner(root, false);
}

fn apply_tracking_inner(el: &mut Element, in_control: bool) {
    let inherited = if is_layer(el) { false } else { in_control };
    let next = match el.tracking {
        TextTracking::Normal => true,
        TextTracking::Body => false,
        TextTracking::Inherit => {
            inherited
                || matches!(
                    el.role,
                    Role::Button | Role::Tab | Role::Switch | Role::MenuItem | Role::TextBox
                )
        }
    };
    if next {
        match &mut el.kind {
            ElementKind::Text { style, .. } if !style.font.is_explicit_tracking() => {
                style.font = style.font.normal();
            }
            ElementKind::Editor(spec) if !spec.style.font.is_explicit_tracking() => {
                spec.style.font = spec.style.font.normal();
            }
            ElementKind::RichText { text, .. }
                if text.spans.iter().any(|s| !s.font.is_explicit_tracking()) =>
            {
                for s in &mut Arc::make_mut(text).spans {
                    if !s.font.is_explicit_tracking() {
                        s.font = s.font.normal();
                    }
                }
            }
            _ => {}
        }
    }
    for child in &mut el.children {
        apply_tracking_inner(child, next);
    }
}
