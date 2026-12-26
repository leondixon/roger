use super::with_query;
use crate::*;

api_commands! { ReviewCommand, ReviewReply;
    read Diff { task_id: String } Get route!("/api/orchestrator/tasks/{}/diff", task_id) => GitDiffResponse, "load the diff";
    read ReadFile { task_id: String, path: String } Get with_query(&route!("/api/orchestrator/tasks/{}/file", task_id), &[("path", Some(path))]) => TaskFileResponse, "open the file";
    read Guide { task_id: String } Get route!("/api/orchestrator/tasks/{}/guide", task_id) => ChangeGuideResponse, "load the review guide";
    write GenerateGuide { task_id: String } Post route!("/api/orchestrator/tasks/{}/guide/generate", task_id) => ChangeGuideResponse, "write the review guide";
}
