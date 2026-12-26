use super::{encode_component, flag, json_body, with_query};
use crate::*;

fn scope(assignee: &LinearIssueScope) -> Option<&'static str> {
    Some(match assignee {
        LinearIssueScope::Me => "me",
        LinearIssueScope::All => "all",
    })
}

api_commands! { LinearCommand, LinearReply;
    read Workspace {} Get "/api/integrations/linear/workspace" => LinearWorkspace, "load the Linear workspace";
    read Assigned { assignee: LinearIssueScope } Get with_query("/api/integrations/linear/assigned", &[("assignee", scope(assignee))]) => LinearAssignedIssues, "load Linear issues";
    read Search { q: Option<String>, status: Option<String> } Get with_query("/api/integrations/linear/issues", &[("q", q.as_deref()), ("status", status.as_deref())]) => LinearIssuesResponse, "search Linear";
    read Issue { id: String } Get route!("/api/integrations/linear/issues/{}", id) => LinearIssueResponse, "load the Linear issue";
    read StatusRefs { refs: Vec<String> } Get format!("/api/orchestrator/status?refs={}", refs.iter().map(|r| encode_component(r)).collect::<Vec<_>>().join(",")) => StatusRefsResponse, "load linked statuses";
    read TicketWaves { assignee: Option<LinearIssueScope>, force: bool } Get with_query("/api/orchestrator/tickets/waves", &[("assignee", assignee.as_ref().and_then(scope)), ("force", flag(*force))]) => TicketWaveResponse, "plan the ticket wave";
    write SpawnTickets { body: TicketBatchSpawnRequest } Post "/api/orchestrator/tickets/spawn", json_body(body) => TicketBatchSpawnResponse, "start the tickets";
}
