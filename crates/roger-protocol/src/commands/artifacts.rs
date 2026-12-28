use super::{json_body, Ack};
use crate::*;
use serde_json::json;

api_commands! { ArtifactCommand, ArtifactReply;
    read Get { artifact_id: String } Get route!("/api/orchestrator/artifacts/{}", artifact_id) => OrchArtifact, "load the artifact";
    read Content { artifact_id: String } Get route!("/api/orchestrator/artifacts/{}/content", artifact_id) => ArtifactContentResponse, "load the artifact's file";
    write Update { artifact_id: String, body: UpdateArtifactBody } Patch route!("/api/orchestrator/artifacts/{}", artifact_id), json_body(body) => UpdateArtifactResponse, "save the artifact";
    write RunInTerminal { artifact_id: String, body: RunArtifactTerminalBody } Post route!("/api/orchestrator/artifacts/{}/run-terminal", artifact_id), json_body(body) => RunArtifactTerminalResponse, "run the script";
    read Revisions { artifact_id: String } Get route!("/api/orchestrator/artifacts/{}/revisions", artifact_id) => ArtifactRevisionsResponse, "load the versions";
    write RestoreRevision { artifact_id: String, version: i64 } Post format!("{}/revisions/{version}/restore", route!("/api/orchestrator/artifacts/{}", artifact_id)) => OrchArtifact, "restore the version";
    read SummarizeChanges { artifact_id: String, body: SummarizePlanChangesBody } Post route!("/api/orchestrator/artifacts/{}/change-summary", artifact_id), json_body(body) => OrchPlanChangeSummary, "summarise the changes";
    read Annotations { artifact_id: String } Get route!("/api/orchestrator/artifacts/{}/annotations", artifact_id) => ArtifactAnnotationsResponse, "load the comments";
    write CreateAnnotation { artifact_id: String, body: CreateAnnotationBody } Post route!("/api/orchestrator/artifacts/{}/annotations", artifact_id), json_body(body) => OrchArtifactAnnotation, "add the comment";
    write UpdateAnnotation { annotation_id: String, body: UpdateAnnotationBody } Patch route!("/api/orchestrator/annotations/{}", annotation_id), json_body(body) => OrchArtifactAnnotation, "update the comment";
    write DeleteAnnotation { annotation_id: String } Delete route!("/api/orchestrator/annotations/{}", annotation_id) => Ack, "delete the comment";
    write MarkAnnotationsSent { artifact_id: String, ids: Option<Vec<String>> } Post route!("/api/orchestrator/artifacts/{}/annotations/mark-sent", artifact_id), Some(ids.as_ref().map_or_else(|| json!({}), |ids| json!({ "ids": ids }))) => ArtifactAnnotationsResponse, "mark the comments as sent";
    read ListSideChats { artifact_id: String } Get route!("/api/orchestrator/artifacts/{}/side-chats", artifact_id) => ArtifactSideChatsResponse, "load the side chats";
    write CreateSideChat { artifact_id: String, body: CreateArtifactSideChatBody } Post route!("/api/orchestrator/artifacts/{}/side-chats", artifact_id), json_body(body) => ArtifactSideChatResponse, "open the side chat";
    write SetSideChatModel { artifact_id: String, chat_id: String, body: PatchSideChatModelBody } Patch route!("/api/orchestrator/artifacts/{}/side-chats/{}", artifact_id, chat_id), json_body(body) => ArtifactSideChatResponse, "change the side chat's model";
    write SetSideChatStatus { artifact_id: String, chat_id: String, status: String } Patch route!("/api/orchestrator/artifacts/{}/side-chats/{}", artifact_id, chat_id), json_body(&json!({ "status": status })) => ArtifactSideChatResponse, "update the note's status";
    write UndoSideChatEdit { artifact_id: String, chat_id: String, edit_id: String, undone: bool } Post route!("/api/orchestrator/artifacts/{}/side-chats/{}/edits/{}/undo", artifact_id, chat_id, edit_id), json_body(&json!({ "undone": undone })) => ArtifactSideChatResponse, "undo the edit";
    write ApplySideChat { artifact_id: String, chat_id: String } Post route!("/api/orchestrator/artifacts/{}/side-chats/{}/apply", artifact_id, chat_id) => ApplyArtifactSideChatResponse, "apply the side chat's edits";
    write ApplySideChatEdit { artifact_id: String, chat_id: String, body: ApplyArtifactSideChatBody } Post route!("/api/orchestrator/artifacts/{}/side-chats/{}/apply", artifact_id, chat_id), json_body(body) => ApplyArtifactSideChatResponse, "apply the proposed fix";
    write SendSideChatToThread { artifact_id: String, chat_id: String, note: Option<String> } Post route!("/api/orchestrator/artifacts/{}/side-chats/{}/send-to-thread", artifact_id, chat_id), Some(note.as_ref().map_or_else(|| json!({}), |note| json!({ "note": note }))) => SendSideChatToThreadResponse, "send the side chat to the thread";
    write DiscardSideChat { artifact_id: String, chat_id: String } Post route!("/api/orchestrator/artifacts/{}/side-chats/{}/discard", artifact_id, chat_id) => ArtifactSideChatResponse, "discard the side chat";
}
