use crate::main_view::RenderCtx;
use roger_core::{
    Border, Color, CursorKind, Edges, FontKind, FontWeight, IconKind, NativeAction, ObjectFit,
    Role, ShellAction, Size, TextAlign, TextStyle, UiAction,
};
use roger_layout::{Align, Dim, Element, LayoutStyle};
use roger_protocol::Attachment;

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn attachments(ctx: &RenderCtx<'_>, prefix: &str, files: &[Attachment]) -> Vec<Element> {
    let tokens = ctx.tokens;
    let images: Vec<Attachment> = files
        .iter()
        .filter(|file| file.is_image || file.mime.starts_with("image/"))
        .cloned()
        .collect();
    files
        .iter()
        .map(|file| {
            let id = format!("{prefix}-{}", file.id);
            let name = if file.original_name.is_empty() {
                file.filename.clone()
            } else {
                file.original_name.clone()
            };
            let hovered = ctx.is_hovered(&id);
            let focused = ctx.is_focused(&id);
            if let Some(index) = images.iter().position(|image| image.id == file.id) {
                let mut img_style = LayoutStyle::default().shrink(0.0);
                img_style.max_width = Dim::Px(240.0);
                img_style.max_height = Dim::Px(180.0);
                return Element::image(file.url.clone(), Size::new(240.0, 180.0), ObjectFit::Cover)
                    .with_test_id(id)
                    .with_role(Role::Button)
                    .with_label(format!("Preview {name}"))
                    .with_style(img_style)
                    .with_background(tokens.bg_surface)
                    .with_radius(10.0)
                    .with_focusable(true)
                    .with_focused(focused)
                    .with_cursor(CursorKind::Pointer)
                    .with_action(
                        ShellAction::OpenLightbox {
                            images: images.clone(),
                            index,
                        }
                        .into(),
                    );
            }
            let size = format_bytes(file.size);
            let open = UiAction::Native(NativeAction::SaveAttachment {
                url: file.url.clone(),
                filename: Some(name.clone()),
            });
            let bg = if hovered {
                tokens.bg_surface_hover
            } else {
                tokens.bg_surface
            };
            let mut btn = Element::row(Role::Button)
                .with_test_id(id)
                .with_label(format!("Save {name} ({size})"))
                .with_style(
                    LayoutStyle::row()
                        .padding(Edges::xy(10.0, 6.0))
                        .gap(6.0)
                        .shrink(0.0)
                        .align(Align::Center),
                )
                .with_background(bg)
                .with_radius(8.0)
                .with_focusable(true)
                .with_focused(focused)
                .with_cursor(CursorKind::Pointer)
                .with_action(open)
                .child(Element::icon(IconKind::Paperclip, tokens.text_primary, 13.0))
                .child(
                    Element::text(
                        name,
                        TextStyle {
                            font: FontKind::Sans,
                            size: tokens.size_sm,
                            weight: FontWeight::Regular,
                            line_height: 1.45,
                            color: tokens.text_primary,
                            align: TextAlign::Left,
                            wrap: false,
                        },
                    )
                    .ellipsis()
                    .with_style(LayoutStyle::default().max_w(180.0)),
                )
                .child(Element::text(
                    size,
                    TextStyle {
                        font: FontKind::Sans,
                        size: tokens.size_xs,
                        weight: FontWeight::Regular,
                        line_height: 1.45,
                        color: tokens.text_muted,
                        align: TextAlign::Left,
                        wrap: false,
                    },
                ))
                .child(Element::icon(IconKind::Download, tokens.text_primary, 12.0));
            if focused {
                btn = btn.with_border(Border::new(1.0, tokens.focus_ring));
            } else {
                btn = btn.with_border(Border::new(0.0, Color::TRANSPARENT));
            }
            btn
        })
        .collect()
}

pub fn attachment_strip(ctx: &RenderCtx<'_>, prefix: &str, files: &[Attachment]) -> Option<Element> {
    if files.is_empty() {
        return None;
    }
    let items = attachments(ctx, prefix, files);
    Some(
        Element::column(Role::Region)
            .with_style(
                LayoutStyle::column()
                    .w_full()
                    .gap(6.0)
                    .align(Align::Start)
                    .shrink(0.0),
            )
            .children(items),
    )
}
