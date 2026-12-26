use crate::features::widgets::small_button;
use crate::main_view::RenderCtx;
use roger_core::{IconKind, ShellAction, UiAction};
use roger_kit::ButtonVariant;
use roger_layout::Element;
use roger_protocol::Attachment;

pub fn attachments(ctx: &RenderCtx<'_>, prefix: &str, files: &[Attachment]) -> Vec<Element> {
    let images: Vec<Attachment> = files
        .iter()
        .filter(|file| file.mime.starts_with("image/"))
        .cloned()
        .collect();
    files
        .iter()
        .map(|file| {
            let id = format!("{prefix}-{}", file.id);
            let name = file.original_name.clone();
            let open = match images.iter().position(|image| image.id == file.id) {
                Some(index) => UiAction::from(ShellAction::OpenLightbox {
                    images: images.clone(),
                    index,
                }),
                None => UiAction::Native(roger_core::NativeAction::SaveAttachment {
                    url: file.url.clone(),
                    filename: Some(name.clone()),
                }),
            };
            let label = format!("Open {name}");
            small_button(
                ctx,
                &id,
                name,
                ButtonVariant::Ghost,
                Some(IconKind::Paperclip),
                open,
            )
            .with_label(label)
        })
        .collect()
}
