use super::{json_body, Ack};
use crate::*;
use serde_json::json;

api_commands! { SlackCommand, SlackReply;
    read Channels {} Get "/api/integrations/slack/channels" => SlackChannelsResponse, "load Slack channels";
    read Threads {} Get "/api/orchestrator/slack-threads" => SlackThreadsResponse, "load Slack threads";
    write Watch { url: String } Post "/api/orchestrator/slack-threads", json_body(&json!({ "url": url })) => SlackThreadResponse, "watch the Slack thread";
    read Messages { id: String } Get route!("/api/orchestrator/slack-threads/{}/messages", id) => SlackConversationResponse, "load the Slack thread";
    read Refresh { id: String } Post route!("/api/orchestrator/slack-threads/{}/refresh", id) => SlackThreadResponse, "refresh the Slack thread";
    write Reply { id: String, text: String } Post route!("/api/orchestrator/slack-threads/{}/messages", id), json_body(&json!({ "text": text })) => SlackReplyResponse, "send the Slack reply";
    write MarkRead { id: String, ts: String } Post route!("/api/orchestrator/slack-threads/{}/read", id), json_body(&json!({ "ts": ts })) => SlackThreadResponse, "mark the Slack thread as read";
    write MarkAdded { id: String, ts: String } Post route!("/api/orchestrator/slack-threads/{}/added", id), json_body(&json!({ "ts": ts })) => SlackThreadResponse, "record the added Slack messages";
    write Unwatch { id: String } Delete route!("/api/orchestrator/slack-threads/{}", id) => Ack, "stop watching the Slack thread";
}
