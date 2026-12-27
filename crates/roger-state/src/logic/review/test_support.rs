use roger_protocol::{OrchTask, OrchTaskStatus, RepoDomainEdge, RepoDomainNode};

pub(super) fn domain(id: &str, label: &str, layer: &str, glob: &str) -> RepoDomainNode {
    RepoDomainNode {
        id: id.into(),
        label: label.into(),
        layer: layer.into(),
        globs: vec![glob.into()],
        entry_points: vec![format!("{id}/index.ts")],
        file_count: 10,
        ..RepoDomainNode::default()
    }
}

pub(super) fn edge(from: &str, to: &str, label: &str) -> RepoDomainEdge {
    RepoDomainEdge {
        from: from.into(),
        to: to.into(),
        label: label.into(),
        kind: "dependency".into(),
    }
}

pub(super) fn task(id: &str, title: &str) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: title.into(),
        goal: title.into(),
        status: OrchTaskStatus::Running,
        project_id: Some("proj_roger".into()),
        ..OrchTask::default()
    }
}
