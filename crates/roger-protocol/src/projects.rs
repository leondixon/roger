use crate::common::default_true;
use crate::RunCommandSpec;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct WorkspaceRepo {
    pub project_id: String,
    pub repo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default)]
    pub position: i32,
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Project {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub ticket_prefix: String,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default = "default_true")]
    pub default_use_worktree: bool,
    #[serde(default = "default_true")]
    pub auto_push_on_merge: bool,
    #[serde(default = "default_true")]
    pub auto_merge_base: bool,
    #[serde(default)]
    pub linear_team_keys: Vec<String>,
    #[serde(default)]
    pub linear_project_ids: Vec<String>,
    #[serde(default)]
    pub run_commands: Vec<RunCommandSpec>,
    #[serde(default)]
    pub default_node_id: Option<String>,
    #[serde(default)]
    pub repos: Vec<WorkspaceRepo>,
    #[serde(default)]
    pub vault_secret_keys: Vec<String>,
    #[serde(default)]
    pub vault_project_id: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

impl Project {
    pub fn main_repo(&self) -> Option<&WorkspaceRepo> {
        self.repos
            .iter()
            .find(|r| r.is_main)
            .or_else(|| self.repos.first())
    }

    pub fn repo_by_id(&self, repo_id: &str) -> Option<&WorkspaceRepo> {
        self.repos.iter().find(|r| r.repo_id == repo_id)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct AddWorkspaceRepoReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_main: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct UpdateWorkspaceRepoReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_main: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CreateProjectReq {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
    #[serde(default)]
    pub color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_use_worktree: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_push_on_merge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_base: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linear_team_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linear_project_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_commands: Option<Vec<RunCommandSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_secret_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateProjectReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_use_worktree: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_push_on_merge: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_merge_base: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linear_team_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linear_project_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_commands: Option<Vec<RunCommandSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_node_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_secret_keys: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_project_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoSubmodule {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoAppNode {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub root_path: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoAppEdge {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoDomainNode {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub layer: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub globs: Vec<String>,
    #[serde(default)]
    pub entry_points: Vec<String>,
    #[serde(default)]
    pub submodules: Vec<RepoSubmodule>,
    #[serde(default)]
    pub contracts: Vec<String>,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub personal_commits_30d: u32,
    #[serde(default)]
    pub total_commits_30d: u32,
    #[serde(default)]
    pub last_touched_at: Option<String>,
    #[serde(default)]
    pub app_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoDomainEdge {
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub to: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ProjectRepoIndex {
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub repo_name: String,
    #[serde(default)]
    pub repo_path: String,
    #[serde(default)]
    pub structural_hash: String,
    #[serde(default)]
    pub architecture_summary: String,
    #[serde(default)]
    pub domains: Vec<RepoDomainNode>,
    #[serde(default)]
    pub edges: Vec<RepoDomainEdge>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub total_files: usize,
    #[serde(default)]
    pub indexed_at: String,
    #[serde(default)]
    pub indexer_version: u32,
    #[serde(default)]
    pub is_monorepo: bool,
    #[serde(default)]
    pub apps: Vec<RepoAppNode>,
    #[serde(default)]
    pub app_edges: Vec<RepoAppEdge>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct RepoIndexesResponse {
    #[serde(default)]
    pub indexes: Vec<ProjectRepoIndex>,
}
