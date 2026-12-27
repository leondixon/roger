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

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::FontKind;

    #[test]
    fn apply_text_tracking_sets_normal_inside_controls_and_preserves_explicit() {
        let style = TextStyle::default();
        let mut root = Element::column(Role::Window)
            .child(Element::text("plain", style.clone()))
            .child(
                Element::row(Role::Button)
                    .child(Element::text("btn", style.clone()))
                    .child(Element::text("tracked", style.clone()).with_letter_spacing_em(0.02)),
            )
            .child(
                Element::row(Role::ListItem)
                    .with_normal_tracking()
                    .child(Element::text("row-btn", style.clone())),
            )
            .child(
                Element::row(Role::MenuItem)
                    .with_body_tracking()
                    .child(Element::text("div-hit", style.clone())),
            );
        apply_text_tracking(&mut root);
        let font_of = |el: &Element| match &el.kind {
            ElementKind::Text { style, .. } => style.font,
            _ => unreachable!(),
        };
        assert_eq!(font_of(&root.children[0]), FontKind::Sans);
        assert_eq!(font_of(&root.children[1].children[0]), FontKind::Sans.normal());
        assert_eq!(
            font_of(&root.children[1].children[1]),
            FontKind::Sans.tracked(13.0 * 0.02)
        );
        assert_eq!(font_of(&root.children[2].children[0]), FontKind::Sans.normal());
        assert_eq!(font_of(&root.children[3].children[0]), FontKind::Sans);
    }
}
