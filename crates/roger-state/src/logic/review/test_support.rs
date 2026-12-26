use super::domain_network::activity::LiveTaskActivity;
use super::domain_network::model::{build_network_model, NetworkModel, NetworkOptions, RepoFilter};
use roger_core::Rect;
use roger_protocol::{
    OrchTask, OrchTaskStatus, ProjectRepoIndex, RepoAppEdge, RepoAppNode, RepoDomainEdge,
    RepoDomainNode, RepoSubmodule, ToolCallRecord,
};
use std::collections::{HashMap, HashSet};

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

pub(super) fn tool_call(kind: &str, title: &str) -> ToolCallRecord {
    ToolCallRecord {
        kind: kind.into(),
        title: title.into(),
        ..ToolCallRecord::default()
    }
}

pub(super) fn tool_call_at(kind: &str, path: &str) -> ToolCallRecord {
    ToolCallRecord {
        input: Some(serde_json::json!({ "Path": path })),
        ..tool_call(kind, kind)
    }
}

pub(super) fn rects_overlap(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.width && a.x + a.width > b.x && a.y < b.y + b.height && a.y + a.height > b.y
}

fn sized(
    node: RepoDomainNode,
    file_count: usize,
    personal_commits_30d: u32,
    total_commits_30d: u32,
) -> RepoDomainNode {
    RepoDomainNode {
        file_count,
        personal_commits_30d,
        total_commits_30d,
        ..node
    }
}

pub(super) fn roger_index() -> ProjectRepoIndex {
    let node = |id, label, layer, glob, files, personal, total| {
        sized(domain(id, label, layer, glob), files, personal, total)
    };
    ProjectRepoIndex {
        project_id: "proj_roger".into(),
        repo_name: "roger".into(),
        repo_path: "/Users/dev/roger".into(),
        total_files: 180,
        domains: vec![
            node(
                "orchestrator-ui",
                "Orchestrator UI",
                "ui",
                "src/lib/components/orchestrator/**",
                14,
                14,
                14,
            ),
            node(
                "stores",
                "State & Stores",
                "data",
                "src/lib/stores/**",
                6,
                6,
                6,
            ),
            node(
                "backend-http",
                "Backend · HTTP API",
                "api",
                "backend/src/http/**",
                8,
                0,
                3,
            ),
            node(
                "agent-skills",
                "Agent Skills",
                "tools",
                ".agents/skills/**",
                5,
                2,
                2,
            ),
            node(
                "electron",
                "Electron Shell",
                "infra",
                "electron/**",
                7,
                0,
                0,
            ),
            node("docs", "Documentation", "docs", "docs/**", 12, 0, 0),
            node(
                "scripts",
                "Scripts & Tooling",
                "tools",
                "scripts/**",
                6,
                0,
                0,
            ),
            node("public", "Static Assets", "infra", "public/**", 4, 0, 0),
            node(
                "legacy-build",
                "Build Packaging",
                "infra",
                "build/**",
                3,
                0,
                0,
            ),
        ],
        edges: vec![
            edge("orchestrator-ui", "stores", "imports"),
            edge("stores", "backend-http", "api"),
        ],
        ..ProjectRepoIndex::default()
    }
}

pub(super) fn dense_roger_index() -> ProjectRepoIndex {
    let mut index = roger_index();
    for (node, count) in index.domains.iter_mut().zip([7, 4, 3, 3, 3]) {
        node.submodules = (0..count)
            .map(|s| RepoSubmodule {
                id: format!("{}-sub-{s}", node.id),
                label: format!("Sub {}", s + 1),
                path: format!("{}/sub-{s}", node.id),
                file_count: 3 + s * 2,
            })
            .collect();
    }
    index.edges.extend([
        edge("orchestrator-ui", "backend-http", "ws"),
        edge("backend-http", "agent-skills", "loads"),
        edge("electron", "orchestrator-ui", "hosts"),
        edge("scripts", "legacy-build", "packs"),
    ]);
    index
}

pub(super) fn agents_index() -> ProjectRepoIndex {
    ProjectRepoIndex {
        project_id: "proj_agents".into(),
        repo_name: "agents".into(),
        repo_path: "/Users/dev/agents".into(),
        total_files: 48,
        domains: vec![
            sized(
                domain("skills-pack", "Skills Library", "tools", "skills/**"),
                24,
                8,
                0,
            ),
            sized(domain("prompts", "Prompts", "core", "prompts/**"), 12, 2, 0),
        ],
        edges: vec![edge("skills-pack", "prompts", "uses")],
        ..ProjectRepoIndex::default()
    }
}

pub(super) fn monorepo_index() -> ProjectRepoIndex {
    let app = |id: &str, label: &str, kind: &str, file_count, primary| RepoAppNode {
        id: id.into(),
        label: label.into(),
        kind: kind.into(),
        file_count,
        primary,
        ..RepoAppNode::default()
    };
    let link = |from: &str, to: &str, label: &str| RepoAppEdge {
        from: from.into(),
        to: to.into(),
        label: label.into(),
        kind: "dependency".into(),
    };
    let node = |app_id: &str, id, label, layer, glob, files| RepoDomainNode {
        app_id: Some(app_id.into()),
        file_count: files,
        ..domain(id, label, layer, glob)
    };
    ProjectRepoIndex {
        project_id: "proj_mono".into(),
        repo_name: "monorepo".into(),
        repo_path: "/Users/dev/monorepo".into(),
        total_files: 1200,
        is_monorepo: true,
        apps: vec![
            app("app-backend", "Backend", "app", 700, true),
            app("app-frontend", "Frontend", "app", 420, true),
            app(
                "app-packages",
                "Shared Packages",
                "package_group",
                80,
                false,
            ),
        ],
        app_edges: vec![
            link("app-frontend", "app-backend", "uses backend"),
            link("app-backend", "app-packages", "uses @repo/shared-types"),
        ],
        domains: vec![
            node(
                "app-backend",
                "be-catalog",
                "Catalog",
                "core",
                "apps/backend/src/catalog/**",
                170,
            ),
            node(
                "app-backend",
                "be-flows",
                "Flows",
                "core",
                "apps/backend/src/flows/**",
                30,
            ),
            node(
                "app-frontend",
                "fe-catalog",
                "Catalog",
                "ui",
                "apps/frontend/components/catalog/**",
                90,
            ),
            node(
                "app-packages",
                "pkg-shared-types",
                "Shared Types",
                "data",
                "packages/shared-types/**",
                44,
            ),
        ],
        edges: vec![edge("be-flows", "be-catalog", "imports")],
        ..ProjectRepoIndex::default()
    }
}

#[derive(Clone)]
pub(super) struct Network<'a> {
    pub indexes: &'a [&'a ProjectRepoIndex],
    pub tasks: &'a [OrchTask],
    pub live: &'a [(&'a str, LiveTaskActivity<'a>)],
    pub smart_focus: bool,
    pub filter: RepoFilter,
    pub app_id: Option<&'a str>,
}

impl Default for Network<'_> {
    fn default() -> Self {
        Self {
            indexes: &[],
            tasks: &[],
            live: &[],
            smart_focus: true,
            filter: RepoFilter::Auto,
            app_id: None,
        }
    }
}

impl Network<'_> {
    pub fn build(&self) -> NetworkModel {
        let indexes: Vec<ProjectRepoIndex> = self.indexes.iter().copied().cloned().collect();
        let live: HashMap<&str, LiveTaskActivity> = self.live.iter().copied().collect();
        build_network_model(NetworkOptions {
            indexes: &indexes,
            tasks: self.tasks,
            live_activity: &live,
            smart_focus: self.smart_focus,
            repo_filter: &self.filter,
            app_id: self.app_id,
            expanded_repo_ids: &HashSet::new(),
        })
    }
}
