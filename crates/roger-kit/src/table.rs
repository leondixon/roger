use roger_core::{Border, Color, CornerRadii, Edges, ResolvedTokens, Role, ThemeMode};
use roger_layout::{AbsoluteInset, Element, LayoutStyle};

/// why: every row needs as many cells as `head`, or the grid shifts.
pub fn table(head: Vec<Element>, rows: Vec<Vec<Element>>, tokens: &ResolvedTokens) -> Element {
    let columns = head.len();
    let last_row = rows.len();
    let head_bg = match tokens.theme {
        ThemeMode::Dark => Color::rgba(1.0, 1.0, 1.0, 0.05),
        ThemeMode::Light => Color::rgba(0.0, 0.0, 0.0, 0.045),
    };
    let hairline = |inset: AbsoluteInset| {
        Element::container(Role::Region)
            .with_style(LayoutStyle::default().pos_absolute(inset))
            .with_background(tokens.border_subtle)
    };
    let mut grid = Element::container(Role::Region)
        .with_style(LayoutStyle::grid(columns).w_full().min_w(0.0).clip())
        .with_border(Border::new(1.0, tokens.border_subtle))
        .with_radius(tokens.radius_md);
    for (r, row) in std::iter::once(head).chain(rows).enumerate() {
        for (c, content) in row.into_iter().enumerate() {
            let mut cell = Element::column(Role::Region)
                .with_style(LayoutStyle::column().min_w(0.0).padding(Edges::xy(8.0, 5.0)))
                .child(content);
            if r == 0 {
                let corner = |at: usize| if c == at { tokens.radius_md - 1.0 } else { 0.0 };
                cell = cell.with_background(head_bg).with_radii(CornerRadii {
                    tl: corner(0),
                    tr: corner(columns - 1),
                    ..CornerRadii::zero()
                });
            }
            if c + 1 < columns {
                let mut line = hairline(AbsoluteInset::new(Some(0.0), Some(0.0), Some(0.0), None));
                line.style = line.style.w(1.0);
                cell = cell.child(line);
            }
            if r < last_row {
                let mut line = hairline(AbsoluteInset::new(None, Some(0.0), Some(0.0), Some(0.0)));
                line.style = line.style.h(1.0);
                cell = cell.child(line);
            }
            grid = grid.child(cell);
        }
    }
    grid
}
