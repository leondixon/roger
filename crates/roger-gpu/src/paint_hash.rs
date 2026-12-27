use roger_core::{Color, CornerRadii, PaintCommand, PaintList, Rect};

pub(crate) fn hash_paint_list(paint_list: &PaintList) -> (u64, usize) {
    let mut h = 0x9e37_79b9_7f4a_7c15u64;
    let mix = |h: &mut u64, v: u64| {
        *h = (*h ^ v).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        *h ^= *h >> 31;
    };
    let feed_bytes = |h: &mut u64, bytes: &[u8]| {
        mix(h, bytes.len() as u64);
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            mix(h, u64::from_ne_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut buf = [0u8; 8];
            buf[..rem.len()].copy_from_slice(rem);
            mix(h, u64::from_ne_bytes(buf));
        }
    };
    let feed_f32 = |h: &mut u64, v: f32| mix(h, u64::from(v.to_bits()));
    let feed_rect = |h: &mut u64, r: Rect| {
        mix(h, u64::from(r.x.to_bits()) | (u64::from(r.y.to_bits()) << 32));
        mix(
            h,
            u64::from(r.width.to_bits()) | (u64::from(r.height.to_bits()) << 32),
        );
    };
    let feed_color = |h: &mut u64, c: Color| {
        mix(h, u64::from(c.r.to_bits()) | (u64::from(c.g.to_bits()) << 32));
        mix(h, u64::from(c.b.to_bits()) | (u64::from(c.a.to_bits()) << 32));
    };
    let feed_radii = |h: &mut u64, r: CornerRadii| {
        mix(h, u64::from(r.tl.to_bits()) | (u64::from(r.tr.to_bits()) << 32));
        mix(h, u64::from(r.br.to_bits()) | (u64::from(r.bl.to_bits()) << 32));
    };
    let feed_border = |h: &mut u64, border: Option<roger_core::Border>| {
        if let Some(bd) = border {
            mix(h, 1 | ((bd.style as u64) << 8) | (u64::from(bd.width.to_bits()) << 32));
            feed_color(h, bd.color);
        } else {
            mix(h, 0);
        }
    };
    for cmd in &paint_list.commands {
        match cmd {
            PaintCommand::Rect {
                bounds,
                radii,
                fill,
                border,
                shadow,
            } => {
                mix(&mut h, 1);
                feed_rect(&mut h, *bounds);
                feed_radii(&mut h, *radii);
                feed_color(&mut h, *fill);
                feed_border(&mut h, *border);
                if let Some(sh) = shadow {
                    mix(&mut h, 1);
                    feed_f32(&mut h, sh.offset_x);
                    feed_f32(&mut h, sh.offset_y);
                    feed_f32(&mut h, sh.blur);
                    feed_f32(&mut h, sh.spread);
                    feed_color(&mut h, sh.color);
                }
            }
            PaintCommand::RadialGlow {
                bounds,
                center,
                radius_x,
                radius_y,
                color,
            } => {
                mix(&mut h, 2);
                feed_rect(&mut h, *bounds);
                feed_f32(&mut h, center.x);
                feed_f32(&mut h, center.y);
                feed_f32(&mut h, *radius_x);
                feed_f32(&mut h, *radius_y);
                feed_color(&mut h, *color);
            }
            PaintCommand::Text {
                bounds,
                text,
                style,
            } => {
                mix(&mut h, 3);
                feed_rect(&mut h, *bounds);
                feed_bytes(&mut h, text.as_bytes());
                mix(
                    &mut h,
                    u64::from(style.font.is_mono())
                        | ((style.weight as u64) << 8)
                        | ((style.align as u64) << 16)
                        | (u64::from(style.wrap) << 24)
                        | (u64::from(style.size.to_bits()) << 32),
                );
                feed_f32(&mut h, style.font.letter_spacing());
                feed_f32(&mut h, style.line_height);
                feed_color(&mut h, style.color);
            }
            PaintCommand::Icon {
                bounds,
                icon,
                color,
                rotation,
            } => {
                mix(&mut h, 4);
                feed_rect(&mut h, *bounds);
                mix(&mut h, *icon as u64);
                feed_color(&mut h, *color);
                feed_f32(&mut h, *rotation);
            }
            PaintCommand::PixelArt { bounds, sprite } => {
                use std::hash::{Hash, Hasher};
                mix(&mut h, 5);
                feed_rect(&mut h, *bounds);
                let mut sh = std::collections::hash_map::DefaultHasher::new();
                sprite.hash(&mut sh);
                mix(&mut h, sh.finish());
            }
            PaintCommand::PushClip { bounds } => {
                mix(&mut h, 6);
                feed_rect(&mut h, *bounds);
            }
            PaintCommand::PopClip => mix(&mut h, 7),
            PaintCommand::PopTransform => mix(&mut h, 8),
            PaintCommand::PopOpacity => mix(&mut h, 9),
            PaintCommand::RichText { bounds, text, .. } => {
                mix(&mut h, 10);
                feed_rect(&mut h, *bounds);
                feed_f32(&mut h, text.size);
                feed_f32(&mut h, text.line_height);
                mix(&mut h, (text.align as u64) | (u64::from(text.wrap) << 8) | ((text.spans.len() as u64) << 16));
                for span in &text.spans {
                    feed_bytes(&mut h, span.text.as_bytes());
                    mix(
                        &mut h,
                        u64::from(span.font.is_mono())
                            | ((span.weight as u64) << 8)
                            | (u64::from(span.underline) << 16)
                            | (u64::from(span.strike) << 17)
                            | (u64::from(span.italic) << 18)
                            | (u64::from(span.size.to_bits()) << 32),
                    );
                    feed_f32(&mut h, span.font.letter_spacing());
                    feed_color(&mut h, span.color);
                    if let Some(chip) = span.chip {
                        feed_color(&mut h, chip.fill);
                        feed_border(&mut h, chip.border);
                        feed_f32(&mut h, chip.radius);
                        feed_f32(&mut h, chip.pad_x);
                    }
                    if let Some(pill) = &span.pill {
                        feed_bytes(&mut h, pill.suffix.as_bytes());
                        feed_color(&mut h, pill.suffix_color);
                        feed_f32(&mut h, pill.suffix_size);
                        feed_f32(&mut h, pill.height);
                        match pill.lead {
                            Some(roger_core::PillLead::Icon { kind, color, size }) => {
                                mix(&mut h, 1 | ((kind as u64) << 8));
                                feed_color(&mut h, color);
                                feed_f32(&mut h, size);
                            }
                            Some(roger_core::PillLead::Dot { color, size }) => {
                                mix(&mut h, 2);
                                feed_color(&mut h, color);
                                feed_f32(&mut h, size);
                            }
                            None => mix(&mut h, 3),
                        }
                    }
                }
            }
            PaintCommand::Image {
                bounds,
                source,
                fit,
                radii,
            } => {
                mix(&mut h, 11);
                feed_rect(&mut h, *bounds);
                feed_bytes(&mut h, source.as_bytes());
                mix(&mut h, *fit as u64);
                feed_radii(&mut h, *radii);
            }
            PaintCommand::Path { path, fill, stroke } => {
                mix(&mut h, 12);
                mix(&mut h, path.segments.len() as u64);
                if let Some(c) = fill {
                    feed_color(&mut h, *c);
                }
                if let Some(s) = stroke {
                    feed_f32(&mut h, s.width);
                    feed_color(&mut h, s.color);
                    if let Some((on, off)) = s.dash {
                        feed_f32(&mut h, on);
                        feed_f32(&mut h, off);
                    }
                }
                for seg in &path.segments {
                    match *seg {
                        roger_core::PathSegment::Move(p) => {
                            mix(&mut h, 1);
                            feed_f32(&mut h, p.x);
                            feed_f32(&mut h, p.y);
                        }
                        roger_core::PathSegment::Line(p) => {
                            mix(&mut h, 2);
                            feed_f32(&mut h, p.x);
                            feed_f32(&mut h, p.y);
                        }
                        roger_core::PathSegment::Quad(a, b) => {
                            mix(&mut h, 3);
                            feed_f32(&mut h, a.x);
                            feed_f32(&mut h, a.y);
                            feed_f32(&mut h, b.x);
                            feed_f32(&mut h, b.y);
                        }
                        roger_core::PathSegment::Cubic(a, b, c) => {
                            mix(&mut h, 4);
                            feed_f32(&mut h, a.x);
                            feed_f32(&mut h, a.y);
                            feed_f32(&mut h, b.x);
                            feed_f32(&mut h, b.y);
                            feed_f32(&mut h, c.x);
                            feed_f32(&mut h, c.y);
                        }
                        roger_core::PathSegment::Close => mix(&mut h, 5),
                    }
                }
            }
            PaintCommand::PushTransform(t) => {
                mix(&mut h, 13);
                feed_f32(&mut h, t.x);
                feed_f32(&mut h, t.y);
                feed_f32(&mut h, t.scale);
            }
            PaintCommand::PushOpacity(op) => {
                mix(&mut h, 14);
                feed_f32(&mut h, *op);
            }
            PaintCommand::Orbit25 { .. } => mix(&mut h, 15),
        }
    }
    (h, paint_list.commands.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_core::{RichText, TextStyle};

    #[test]
    fn a_status_dot_or_letter_spacing_change_is_a_new_frame() {
        let hash = |dot: Color, font: roger_core::FontKind| {
            let style = TextStyle::default();
            let span = roger_core::TextSpan {
                font,
                pill: Some(roger_core::SpanPill {
                    lead: Some(roger_core::PillLead::Dot {
                        color: dot,
                        size: 6.0,
                    }),
                    suffix: "Running".into(),
                    suffix_color: Color::WHITE,
                    suffix_size: 11.0,
                    height: 20.0,
                }),
                ..roger_core::TextSpan::new("RETD-28", &style)
            };
            let mut list = PaintList::default();
            list.push(PaintCommand::RichText {
                bounds: Rect::new(0.0, 0.0, 100.0, 20.0),
                text: std::sync::Arc::new(RichText::new(&style, vec![span])),
                select: None,
            });
            hash_paint_list(&list)
        };
        let sans = roger_core::FontKind::Sans;
        let base = hash(Color::WHITE, sans);
        assert_eq!(base, hash(Color::WHITE, sans));
        assert_ne!(base, hash(Color::TRANSPARENT, sans));
        assert_ne!(base, hash(Color::WHITE, sans.normal()));
    }
}
