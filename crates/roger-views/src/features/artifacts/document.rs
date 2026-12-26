use super::{markdown, text};
use crate::main_view::RenderCtx;
use roger_core::{Edges, Role};
use roger_kit::scroll_area;
use roger_layout::{Element, LayoutStyle};
use roger_protocol::{OrchArtifact, OrchTask};

pub fn header_actions(
    _ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    _artifact: &OrchArtifact,
) -> Vec<Element> {
    Vec::new()
}

pub fn side_panel(
    _ctx: &RenderCtx<'_>,
    _task: &OrchTask,
    _artifact: &OrchArtifact,
) -> Option<Element> {
    None
}

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    let source = match text(ctx, artifact) {
        Ok(source) => source,
        Err(state) => return *state,
    };
    let key = format!("orch-art-{}", artifact.id);
    let mut area = scroll_area(ctx.ui, "artifact-document", ctx.tokens)
        .child(markdown(ctx, task, key, source));
    area.style.flex_grow = 1.0;
    Element::column(Role::Region)
        .with_label(artifact.title.clone())
        .with_style(
            LayoutStyle::column()
                .grow(1.0)
                .w_full()
                .min_h(0.0)
                .padding(Edges::xy(20.0, 12.0))
                .clip(),
        )
        .child(area)
}
