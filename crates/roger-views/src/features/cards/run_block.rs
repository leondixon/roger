use crate::main_view::RenderCtx;
use roger_kit::rich::{RunOptions, RunWorker};

pub(super) fn worker(ctx: &RenderCtx<'_>, task_id: Option<&str>) -> Option<RunWorker> {
    let node_id = ctx.state.task_by_id(task_id?)?.node_id.as_deref()?;
    if node_id == "local" {
        return None;
    }
    let worker = ctx.state.workers.iter().find(|worker| worker.id == node_id)?;
    Some(RunWorker {
        node_id: worker.id.clone(),
        name: worker.name.clone(),
        supported: worker.capabilities.supports_block_run,
    })
}

pub(super) fn options<'a>(
    ctx: &'a RenderCtx<'_>,
    worker: Option<&'a RunWorker>,
) -> Option<RunOptions<'a>> {
    ctx.state.can_run_blocks().then_some(RunOptions {
        ui: ctx.ui,
        worker,
    })
}
