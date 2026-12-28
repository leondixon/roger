use super::{json_body, Ack};
use crate::*;

api_commands! { ProjectCommand, ProjectReply;
    read List {} Get "/api/projects" => Vec<Project>, "load repositories";
    write Create { body: CreateProjectReq } Post "/api/projects", json_body(body) => Project, "add the repository";
    write Update { project_id: String, body: UpdateProjectReq } Patch route!("/api/projects/{}", project_id), json_body(body) => Project, "save the repository";
    write Delete { project_id: String } Delete route!("/api/projects/{}", project_id) => Ack, "remove the repository";
    read RepoIndexes {} Get "/api/projects/repo-indexes" => RepoIndexesResponse, "load the repo maps";
    read RepoIndex { project_id: String } Get route!("/api/projects/{}/repo-index", project_id) => ProjectRepoIndex, "load the repo map";
    write Reindex { project_id: String } Post route!("/api/projects/{}/repo-index", project_id) => ProjectRepoIndex, "re-index the repository";
    write Refine { project_id: String } Post route!("/api/projects/{}/repo-index/refine", project_id) => ProjectRepoIndex, "refine the repo map";
    write ReindexAll {} Post "/api/projects/repo-indexes/reindex" => RepoIndexesResponse, "re-index the repositories";
    read OriginStatuses {} Get "/api/projects/origin-status" => Vec<ProjectOriginStatus>, "load origin sync status";
    write SyncOrigin { project_id: String } Post route!("/api/projects/{}/sync-origin", project_id) => ProjectOriginStatus, "sync with origin";
    write SetOrigin { project_id: String, body: SetProjectOriginReq } Post route!("/api/projects/{}/origin", project_id), json_body(body) => ProjectOriginStatus, "set origin remote";
}
