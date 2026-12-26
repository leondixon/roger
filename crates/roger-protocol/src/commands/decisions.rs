use super::{json_body, with_query, Ack};
use crate::*;

api_commands! { DecisionCommand, DecisionReply;
    write Resolve { decision_id: String, body: ResolveDecisionBody } Post route!("/api/orchestrator/decisions/{}/resolve", decision_id), json_body(body) => OrchDecision, "send your answer";
    write Continue { decision_id: String, body: ContinueResultsBody } Post route!("/api/orchestrator/decisions/{}/continue", decision_id), json_body(body) => OrchDecision, "continue with these results";
    write Dismiss { decision_id: String } Post route!("/api/orchestrator/decisions/{}/dismiss", decision_id) => OrchDecision, "dismiss the card";
    write RetryExplainer { decision_id: String } Post route!("/api/orchestrator/decisions/{}/explainer/retry", decision_id) => ExplainerRequestResponse, "retry the explainer video";
    read Chat { decision_id: String, question_id: Option<String> } Get with_query(&route!("/api/orchestrator/decisions/{}/chat", decision_id), &[("question_id", question_id.as_deref())]) => DecisionChatResponse, "load the discussion";
    write ClearChat { decision_id: String, question_id: Option<String> } Delete with_query(&route!("/api/orchestrator/decisions/{}/chat", decision_id), &[("question_id", question_id.as_deref())]) => Ack, "clear the discussion";
}
