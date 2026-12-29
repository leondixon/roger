use super::{flag, json_body, with_query, Ack};
use crate::*;

api_commands! { ProjectCommand, ProjectReply;
    read List {} Get "/api/projects" => Vec<Project>, "load workspaces";
    write Create { body: CreateProjectReq } Post "/api/projects", json_body(body) => Project, "add the workspace";
    write Update { project_id: String, body: UpdateProjectReq } Patch route!("/api/projects/{}", project_id), json_body(body) => Project, "save the workspace";
    write Delete { project_id: String } Delete route!("/api/projects/{}", project_id) => Ack, "remove the workspace";
    write AddRepo { project_id: String, body: AddWorkspaceRepoReq } Post route!("/api/projects/{}/repos", project_id), json_body(body) => Project, "add the repository";
    write UpdateRepo { project_id: String, repo_id: String, body: UpdateWorkspaceRepoReq } Patch route!("/api/projects/{}/repos/{}", project_id, repo_id), json_body(body) => Project, "save the repository";
    write DeleteRepo { project_id: String, repo_id: String } Delete route!("/api/projects/{}/repos/{}", project_id, repo_id) => Project, "remove the repository";
    read ListRepoCards {} Get "/api/workspace-repo-cards" => Vec<WorkspaceRepoCard>, "load workspace repo cards";
    write ConfirmRepoCard { id: String, body: RepoCardConfirmReq } Post route!("/api/workspace-repo-cards/{}/confirm", id), json_body(body) => WorkspaceRepoCard, "apply the workspace change";
    write DismissRepoCard { id: String } Post route!("/api/workspace-repo-cards/{}/dismiss", id) => Ack, "dismiss the workspace card";
    read GithubRepos { q: Option<String>, refresh: bool } Get with_query("/api/github/repos", &[("q", q.as_deref()), ("refresh", flag(*refresh))]) => GithubReposResponse, "load GitHub repositories";
    read RepoIndexes {} Get "/api/projects/repo-indexes" => RepoIndexesResponse, "load the repo maps";
    read RepoIndex { project_id: String } Get route!("/api/projects/{}/repo-index", project_id) => ProjectRepoIndex, "load the repo map";
    write Reindex { project_id: String } Post route!("/api/projects/{}/repo-index", project_id) => ProjectRepoIndex, "re-index the repository";
    write Refine { project_id: String } Post route!("/api/projects/{}/repo-index/refine", project_id) => ProjectRepoIndex, "refine the repo map";
    write ReindexAll {} Post "/api/projects/repo-indexes/reindex" => RepoIndexesResponse, "re-index the repositories";
    read OriginStatuses {} Get "/api/projects/origin-status" => Vec<ProjectOriginStatus>, "load origin sync status";
    write SyncOrigin { project_id: String } Post route!("/api/projects/{}/sync-origin", project_id) => ProjectOriginStatus, "sync with origin";
    write SetOrigin { project_id: String, body: SetProjectOriginReq } Post route!("/api/projects/{}/origin", project_id), json_body(body) => ProjectOriginStatus, "set origin remote";
}
