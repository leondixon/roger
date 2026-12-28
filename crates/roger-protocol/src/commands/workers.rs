use super::{json_body, Ack};
use crate::*;
use serde_json::json;

api_commands! { WorkerCommand, WorkerReply;
    read Compute {} Get "/api/system/compute" => ComputeSnapshot, "load compute usage";
    read List {} Get "/api/workers" => WorkersResponse, "load workers";
    write Pair { body: WorkerPairReq } Post "/api/workers/pair", json_body(body) => WorkerNodeView, "pair the worker";
    write Update { id: String, body: PatchWorkerReq } Patch route!("/api/workers/{}", id), json_body(body) => WorkerNodeView, "save the worker";
    write Delete { id: String } Delete route!("/api/workers/{}", id) => Ack, "remove the worker";
    write Drain { id: String } Post route!("/api/workers/{}/drain", id) => WorkerNodeView, "drain the worker";
    write Test { id: String } Post route!("/api/workers/{}/test", id) => WorkerNodeView, "test the worker";
    write Upgrade { id: String } Post route!("/api/workers/{}/update", id) => WorkerNodeView, "update the worker";
    write UpgradeWhenIdle { id: String } Post route!("/api/workers/{}/update-when-idle", id) => WorkerNodeView, "queue the worker update";
    write ForceUpgrade { id: String } Post route!("/api/workers/{}/force-update", id) => WorkerNodeView, "force the worker update";
    write SyncConfig { id: String, include_mcp_secrets: bool } Post route!("/api/workers/{}/sync-config", id), json_body(&json!({ "include_mcp_secrets": include_mcp_secrets })) => SyncWorkerResponse, "sync the worker";
    write SyncAll { include_mcp_secrets: bool } Post "/api/workers/sync-all", json_body(&json!({ "include_mcp_secrets": include_mcp_secrets })) => SyncAllWorkersResponse, "sync the workers";
    write EvaluateRouting {} Post "/api/workers/evaluate-routing" => Ack, "evaluate machine routing";
    read ListPairCards {} Get "/api/workers/pair-cards" => Vec<WorkerPairCard>, "load worker pairing cards";
    write ProbePairCard { id: String, body: WorkerPairProbeReq } Post route!("/api/workers/pair-cards/{}/probe", id), json_body(body) => WorkerPairCard, "check the worker connection";
    write SubmitPairCard { id: String, body: WorkerPairSubmitReq } Post route!("/api/workers/pair-cards/{}/pair", id), json_body(body) => WorkerPairCard, "pair the worker";
    write DismissPairCard { id: String } Post route!("/api/workers/pair-cards/{}/dismiss", id) => Ack, "dismiss the pairing card";
    write SetProjectsRoot { id: String, body: SetWorkerProjectsRootReq } Put route!("/api/workers/{}/projects-root", id), json_body(body) => WorkerNodeView, "save the projects folder";
    write SetRepoPath { id: String, repo_id: String, body: SetWorkerRepoPathReq } Put route!("/api/workers/{}/repos/{}/path", id, repo_id), json_body(body) => WorkerNodeView, "save the repository folder";
    read ListGithubTokens {} Get "/api/workers/github-tokens" => WorkerGithubTokensResponse, "load GitHub tokens";
    write UpsertGithubToken { body: UpsertWorkerGithubTokenReq } Post "/api/workers/github-tokens", json_body(body) => WorkerGithubTokensResponse, "save the GitHub token";
    write DeleteGithubToken { owner: String } Delete route!("/api/workers/github-tokens/{}", owner) => WorkerGithubTokensResponse, "remove the GitHub token";
}
