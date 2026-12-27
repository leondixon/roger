use super::{json_body, with_query, Ack};
use crate::*;

api_commands! { ChatCommand, ChatReply;
    read ActiveStreams {} Get "/api/streams" => Vec<ActiveStreamSnapshot>, "load active replies";
    read Messages { chat_id: String } Get route!("/api/chats/{}/messages", chat_id) => Vec<ChatMessage>, "load the conversation";
    write Stop { chat_id: String } Post route!("/api/chats/{}/stop", chat_id) => Ack, "stop Roger";
    write ResetOrchestrator {} Post "/api/orchestrator/reset" => ResetOrchestratorResponse, "start a new conversation";
    read ReadFile { chat_id: String, path: String } Get with_query(&route!("/api/chats/{}/files/read", chat_id), &[("path", Some(path))]) => FileViewerContent, "open the file";
    write DeleteAttachment { filename: String } Delete route!("/api/attachments/{}", filename) => Ack, "remove the attachment";
    read Permissions {} Get "/api/permissions" => Vec<PermissionRequestEvent>, "load permission requests";
    write RespondPermission { id: String, body: PermissionDecisionReq } Post route!("/api/permissions/{}/respond", id), json_body(body) => Ack, "answer the permission request";
    read Approvals {} Get "/api/approvals" => Vec<ApprovalRequestRecord>, "load approval requests";
    write RespondApproval { id: String, body: ApprovalDecisionReq } Post route!("/api/approvals/{}/respond", id), json_body(body) => Ack, "answer the approval request";
    read ListStandalone {} Get "/api/orchestrator/side-chats" => StandaloneChatsResponse, "load your chats";
    write CreateStandalone { body: CreateStandaloneChatBody } Post "/api/orchestrator/side-chats", json_body(body) => StandaloneChatResponse, "start the chat";
    write PatchStandalone { chat_id: String, body: PatchStandaloneChatBody } Patch route!("/api/orchestrator/side-chats/{}", chat_id), json_body(body) => StandaloneChatResponse, "update the chat";
    write DiscardStandalone { chat_id: String } Post route!("/api/orchestrator/side-chats/{}/discard", chat_id) => StandaloneChatResponse, "delete the chat";
    write PatchThreadProposal { proposal_id: String, body: PatchThreadProposalBody } Patch route!("/api/orchestrator/thread-proposals/{}", proposal_id), json_body(body) => ThreadProposalResponse, "update the proposed thread";
    write StartThreadProposal { proposal_id: String, body: PatchThreadProposalBody } Post route!("/api/orchestrator/thread-proposals/{}/start", proposal_id), json_body(body) => StartThreadProposalResponse, "start the proposed thread";
    write DismissThreadProposal { proposal_id: String, body: DismissThreadProposalBody } Post route!("/api/orchestrator/thread-proposals/{}/dismiss", proposal_id), json_body(body) => ThreadProposalResponse, "dismiss the proposed thread";
    read Skills { chat_id: Option<String>, project_id: Option<String>, agent_id: Option<String> } Get with_query("/api/skills", &[("chat_id", chat_id.as_deref()), ("project_id", project_id.as_deref()), ("agent_id", agent_id.as_deref())]) => SkillsResponse, "load skills";
}
