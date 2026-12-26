use crate::main_view::RenderCtx;
use roger_layout::Element;
use roger_protocol::{OrchArtifact, OrchTask};

pub fn build(ctx: &RenderCtx<'_>, task: &OrchTask, artifact: &OrchArtifact) -> Element {
    super::document::build(ctx, task, artifact)
}
