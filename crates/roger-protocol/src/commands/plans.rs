use super::json_body;
use crate::*;
use serde_json::json;

api_commands! { PlanCommand, PlanReply;
    write CreateReplies { decision_id: String, body: CreatePlanRepliesBody } Post route!("/api/orchestrator/decisions/{}/replies", decision_id), json_body(body) => PlanRepliesResponse, "send the plan reply";
    write AddNote { decision_id: String, body: PlanReplyMessageBody } Post route!("/api/orchestrator/decisions/{}/replies/note", decision_id), json_body(body) => PlanReplyResponse, "add the note";
    write SendReplyMessage { reply_id: String, body: PlanReplyMessageBody } Post route!("/api/orchestrator/plan-replies/{}/messages", reply_id), json_body(body) => PlanReplyResponse, "send the plan reply";
    write RetryReply { reply_id: String } Post route!("/api/orchestrator/plan-replies/{}/retry", reply_id) => PlanReplyResponse, "retry the plan reply";
    write ApplyReply { reply_id: String } Post route!("/api/orchestrator/plan-replies/{}/apply", reply_id) => PlanReplyResponse, "apply the plan change";
    write DismissReply { reply_id: String } Post route!("/api/orchestrator/plan-replies/{}/dismiss", reply_id) => PlanReplyResponse, "dismiss the plan reply";
    read ListSideChats { decision_id: String } Get route!("/api/orchestrator/decisions/{}/side-chats", decision_id) => PlanSideChatsResponse, "load the plan side chats";
    write CreateSideChat { decision_id: String, body: CreatePlanSideChatBody } Post route!("/api/orchestrator/decisions/{}/side-chats", decision_id), json_body(body) => PlanSideChatResponse, "open the plan side chat";
    write CreateRefinements { decision_id: String, body: CreatePlanRefinementsBody } Post route!("/api/orchestrator/decisions/{}/refinements", decision_id), json_body(body) => PlanSideChatsResponse, "refine the plan";
    write SendSideChatMessage { decision_id: String, chat_id: String, body: SendPlanSideChatMessageBody } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/messages", decision_id, chat_id), json_body(body) => PlanSideChatResponse, "send the side chat message";
    write StopSideChat { decision_id: String, chat_id: String } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/stop", decision_id, chat_id) => PlanSideChatResponse, "stop the side chat";
    write RetrySideChat { decision_id: String, chat_id: String } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/retry", decision_id, chat_id) => PlanSideChatResponse, "retry the refinement";
    write SettleSideChat { decision_id: String, chat_id: String, settled: bool } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/settle", decision_id, chat_id), json_body(&json!({ "settled": settled })) => PlanSideChatResponse, "settle the refinement";
    write RevertSideChat { decision_id: String, chat_id: String } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/revert", decision_id, chat_id) => PlanSideChatResponse, "revert the refinement";
    write SetSideChatModel { decision_id: String, chat_id: String, body: PatchSideChatModelBody } Patch route!("/api/orchestrator/decisions/{}/side-chats/{}", decision_id, chat_id), json_body(body) => PlanSideChatResponse, "change the side chat's model";
    write UndoSideChatEdit { decision_id: String, chat_id: String, edit_id: String, undone: bool } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/edits/{}/undo", decision_id, chat_id, edit_id), json_body(&json!({ "undone": undone })) => PlanSideChatResponse, "undo the edit";
    write MergeSideChat { decision_id: String, chat_id: String } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/merge", decision_id, chat_id) => MergePlanSideChatResponse, "merge the side chat into the plan";
    write DiscardSideChat { decision_id: String, chat_id: String } Post route!("/api/orchestrator/decisions/{}/side-chats/{}/discard", decision_id, chat_id) => PlanSideChatResponse, "discard the side chat";
}
