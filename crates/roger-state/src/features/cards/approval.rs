use crate::logic::integrations::slack::{read_people, revision_request, SlackRevision};
use crate::logic::integrations::slack_mrkdwn::{
    parse_slack_mrkdwn, SlackBlockKind, SlackInline, SlackMark,
};
use crate::{AppState, BackendEffect};
use roger_core::{AnchorTo, ApprovalField, UiCommand};
use roger_protocol::{
    ApprovalDecisionReq, ApprovalRequestRecord, Attachment, ChatCommand, SlackChannel, SlackCommand,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::borrow::Cow;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApprovalDraft {
    pub rejecting: bool,
    pub shows_source: bool,
    pub payload_json: Option<String>,
    pub destination: Option<SlackChannel>,
    pub status: Option<String>,
    pub priority: Option<String>,
    pub preview: String,
    sent_back: bool,
}

pub const APPROVAL_REASON: &str = "reason";
pub const APPROVAL_REVISION: &str = "revision";
pub const APPROVAL_SEARCH: &str = "search";

pub fn approval_field(approval_id: &str, field: &str) -> String {
    format!("approval:{approval_id}:{field}")
}

pub fn approval_reject_draft(approval_id: &str) -> String {
    format!("approval-reject:{approval_id}")
}

pub fn approval_revise_draft(approval_id: &str) -> String {
    format!("approval-revise:{approval_id}")
}

fn field_name(field: ApprovalField) -> &'static str {
    match field {
        ApprovalField::Text => "text",
        ApprovalField::Destination => "destination",
        ApprovalField::Body => "body",
        ApprovalField::Status => "status",
        ApprovalField::Priority => "priority",
        ApprovalField::Title => "title",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalForm<'a> {
    pub is_post: bool,
    pub is_dm_access: bool,
    pub is_comment: bool,
    pub is_update: bool,
    pub text: &'a str,
    pub body: &'a str,
    pub status: Cow<'a, str>,
    pub priority: Cow<'a, str>,
    pub title: &'a str,
    pub destination: Option<&'a SlackChannel>,
    pub edited: Vec<ApprovalField>,
}

fn string<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload.get(key).and_then(Value::as_str)
}

fn original_status(payload: &Value) -> &str {
    string(payload, "status")
        .or_else(|| string(payload, "state"))
        .unwrap_or_default()
}

fn original_priority(payload: &Value) -> Cow<'_, str> {
    match payload.get("priority") {
        None | Some(Value::Null) => Cow::Borrowed(""),
        Some(Value::String(text)) => Cow::Borrowed(text),
        Some(other) => Cow::Owned(other.to_string()),
    }
}

impl AppState {
    pub fn approval_draft(&self, approval_id: &str) -> Option<&ApprovalDraft> {
        self.features.cards.approvals.get(approval_id)
    }

    fn typed(&self, approval_id: &str, field: &str) -> Option<&str> {
        let id = approval_field(approval_id, field);
        self.features.shell.fields.get(&id).map(String::as_str)
    }

    pub fn approval_form<'a>(&'a self, approval: &'a ApprovalRequestRecord) -> ApprovalForm<'a> {
        let payload = &approval.payload;
        let id = approval.id.as_str();
        let draft = self.approval_draft(id);
        let linear = approval.source == "linear";
        let has = |key: &str| payload.get(key).is_some();
        let is_post = approval.action == "slack.post";
        let is_comment =
            linear && (approval.action.contains("comment") || string(payload, "body").is_some());
        let is_update = linear
            && (approval.action.contains("update")
                || has("status")
                || has("state")
                || has("priority"));

        let original_text = string(payload, "text").unwrap_or_default();
        let original_body = string(payload, "body").unwrap_or_default();
        let original_title = string(payload, "title").unwrap_or_default();
        let text = self.typed(id, "text").unwrap_or(original_text);
        let body = self.typed(id, "body").unwrap_or(original_body);
        let title = self.typed(id, "title").unwrap_or(original_title);
        let status = draft
            .and_then(|draft| draft.status.as_deref())
            .map_or_else(|| Cow::Borrowed(original_status(payload)), Cow::Borrowed);
        let priority = draft
            .and_then(|draft| draft.priority.as_deref())
            .map_or_else(|| original_priority(payload), Cow::Borrowed);
        let destination = draft.and_then(|draft| draft.destination.as_ref());

        let edited = [
            (ApprovalField::Text, is_post && text != original_text),
            (ApprovalField::Destination, is_post && destination.is_some()),
            (ApprovalField::Body, is_comment && body != original_body),
            (
                ApprovalField::Status,
                is_update && status != original_status(payload),
            ),
            (
                ApprovalField::Priority,
                is_update && priority != original_priority(payload),
            ),
            (ApprovalField::Title, is_update && title != original_title),
        ]
        .into_iter()
        .filter_map(|(field, changed)| changed.then_some(field))
        .collect();

        ApprovalForm {
            is_post,
            is_dm_access: approval.action == "slack.dm_access",
            is_comment,
            is_update,
            text,
            body,
            status,
            priority,
            title,
            destination,
            edited,
        }
    }

    fn edited_payload(&self, approval: &ApprovalRequestRecord) -> Value {
        let form = self.approval_form(approval);
        let mut next: Map<String, Value> =
            approval.payload.as_object().cloned().unwrap_or_default();
        if form.is_post {
            next.insert("text".into(), form.text.into());
            if let Some(channel) = form.destination {
                next.insert("channel".into(), channel.id.clone().into());
                next.insert("thread_ts".into(), Value::Null);
                next.insert(
                    "recipient".into(),
                    json!({ "id": channel.id, "label": channel.name, "kind": channel.kind }),
                );
            }
        }
        if form.is_comment {
            next.insert("body".into(), form.body.into());
        }
        if form.is_update {
            let status = form.status.trim();
            if !status.is_empty() {
                let key = if next.contains_key("state") && !next.contains_key("status") {
                    "state"
                } else {
                    "status"
                };
                next.insert(key.into(), status.into());
            }
            let priority = form.priority.trim();
            if !priority.is_empty() {
                let numeric = approval
                    .payload
                    .get("priority")
                    .is_some_and(Value::is_number);
                let number = priority.parse::<i64>().ok().filter(|_| numeric);
                next.insert(
                    "priority".into(),
                    number.map_or_else(|| priority.into(), Value::from),
                );
            }
            let title = form.title.trim();
            if !title.is_empty() && next.contains_key("title") {
                next.insert("title".into(), title.into());
            }
        }
        Value::Object(next)
    }

    fn pending_approval(&self, approval_id: &str) -> Option<&ApprovalRequestRecord> {
        self.pending_approvals.iter().find(|a| a.id == approval_id)
    }

    pub fn is_answering_approval(&self, approval_id: &str) -> bool {
        self.is_loading(ChatCommand::RespondApproval {
            id: approval_id.to_string(),
            body: ApprovalDecisionReq::default(),
        })
    }

    fn send_approval_answer(
        &mut self,
        approval_id: &str,
        body: ApprovalDecisionReq,
        sent_back: bool,
    ) -> Option<BackendEffect> {
        if self.is_answering_approval(approval_id) {
            return None;
        }
        self.approval_draft_mut(approval_id).sent_back = sent_back;
        self.answer_approval(approval_id.to_string(), body)
    }

    fn approval_draft_mut(&mut self, approval_id: &str) -> &mut ApprovalDraft {
        self.features
            .cards
            .approvals
            .entry(approval_id.to_string())
            .or_default()
    }

    pub(crate) fn approve_request(&mut self, approval_id: &str) -> Option<BackendEffect> {
        let edited_payload = self
            .pending_approval(approval_id)
            .filter(|approval| !self.approval_form(approval).edited.is_empty())
            .map(|approval| self.edited_payload(approval));
        let body = ApprovalDecisionReq {
            decision: "approve".to_string(),
            edited_payload,
            ..Default::default()
        };
        self.send_approval_answer(approval_id, body, false)
    }

    pub(crate) fn reject_request(&mut self, approval_id: &str) -> Option<BackendEffect> {
        let reason = self
            .typed(approval_id, APPROVAL_REASON)
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(str::to_string);
        let attachments = self.approval_files(&approval_reject_draft(approval_id))?;
        let body = ApprovalDecisionReq {
            decision: "reject".to_string(),
            reason,
            attachments,
            ..Default::default()
        };
        self.send_approval_answer(approval_id, body, false)
    }

    pub(crate) fn send_back_slack_post(&mut self, approval_id: &str) -> Option<BackendEffect> {
        let prompt = self
            .typed(approval_id, APPROVAL_REVISION)
            .unwrap_or_default()
            .to_string();
        let attachments = self.approval_files(&approval_revise_draft(approval_id))?;
        if prompt.trim().is_empty() && attachments.is_empty() {
            return None;
        }
        let approval = self.pending_approval(approval_id)?;
        let form = self.approval_form(approval);
        let people = read_people(&approval.payload["mentions"]);
        let reason = revision_request(&SlackRevision {
            prompt: &prompt,
            destination: form.destination,
            edited_text: form
                .edited
                .contains(&ApprovalField::Text)
                .then_some(form.text),
            people: &people,
        });
        let body = ApprovalDecisionReq {
            decision: "reject".to_string(),
            reason: Some(reason),
            attachments,
            ..Default::default()
        };
        self.send_approval_answer(approval_id, body, true)
    }

    pub(crate) fn approval_answered(&mut self, approval_id: &str, decision: &str) {
        let sent_back = self
            .approval_draft(approval_id)
            .is_some_and(|draft| draft.sent_back);
        self.remove_approval(approval_id);
        self.set_success_toast(if decision == "approve" {
            "Action approved"
        } else if sent_back {
            "Sent back for changes"
        } else {
            "Action rejected"
        });
    }

    fn approval_files(&mut self, draft: &str) -> Option<Vec<Attachment>> {
        if let Some(blocker) = self.attachments_blocker(draft) {
            self.set_info_toast(blocker);
            return None;
        }
        Some(self.ready_attachments(draft))
    }

    pub(crate) fn forget_approval_draft(&mut self, approval_id: &str) {
        self.features.cards.approvals.remove(approval_id);
        let extras = &mut self.features.composer.extras;
        extras.remove(&approval_reject_draft(approval_id));
        extras.remove(&approval_revise_draft(approval_id));
        let prefix = approval_field(approval_id, "");
        self.features
            .shell
            .fields
            .retain(|id, _| !id.starts_with(&prefix));
    }

    pub(crate) fn show_slack_source(
        &mut self,
        approval_id: &str,
        source: bool,
    ) -> Option<BackendEffect> {
        let preview = match (source, self.pending_approval(approval_id)) {
            (false, Some(approval)) => slack_preview(self.approval_form(approval).text, approval),
            _ => String::new(),
        };
        let draft = self.approval_draft_mut(approval_id);
        draft.shows_source = source;
        draft.preview = preview;
        source.then(|| {
            BackendEffect::Ui(UiCommand::Focus {
                id: approval_field(approval_id, field_name(ApprovalField::Text)),
            })
        })
    }

    pub(crate) fn prepare_approval(&mut self, approval: &ApprovalRequestRecord) {
        if approval.action != "slack.post" || self.approval_draft(&approval.id).is_some() {
            return;
        }
        let preview = slack_preview(self.approval_form(approval).text, approval);
        self.approval_draft_mut(&approval.id).preview = preview;
    }

    pub(crate) fn toggle_payload(&mut self, approval_id: &str) {
        let shown = self
            .approval_draft(approval_id)
            .is_some_and(|draft| draft.payload_json.is_some());
        let json = self
            .pending_approval(approval_id)
            .filter(|_| !shown)
            .and_then(|approval| serde_json::to_string_pretty(&approval.payload).ok());
        self.approval_draft_mut(approval_id).payload_json = json;
    }

    pub(crate) fn set_rejecting(
        &mut self,
        approval_id: &str,
        rejecting: bool,
    ) -> Option<BackendEffect> {
        self.approval_draft_mut(approval_id).rejecting = rejecting;
        let reason = approval_field(approval_id, APPROVAL_REASON);
        let focus = if rejecting {
            reason
        } else {
            self.features.shell.fields.remove(&reason);
            self.features
                .composer
                .extras
                .remove(&approval_reject_draft(approval_id));
            "appr-reject".to_string()
        };
        Some(BackendEffect::Ui(UiCommand::Focus { id: focus }))
    }

    pub(crate) fn open_destinations(
        &mut self,
        approval_id: &str,
        popover: String,
        anchor: String,
    ) -> Option<BackendEffect> {
        self.features
            .shell
            .fields
            .remove(&approval_field(approval_id, APPROVAL_SEARCH));
        if self.features.slack.channels.is_empty() {
            self.enqueue(SlackCommand::Channels {});
        }
        Some(BackendEffect::Ui(UiCommand::TogglePopover {
            id: popover,
            anchor: AnchorTo::Node(anchor),
        }))
    }

    pub(crate) fn pick_destination(
        &mut self,
        approval_id: &str,
        popover: String,
        channel: SlackChannel,
    ) -> Option<BackendEffect> {
        let original = self
            .pending_approval(approval_id)
            .and_then(|approval| string(&approval.payload, "channel"));
        let unchanged = original.is_some_and(|original| {
            channel.id == original || channel.user_id.as_deref() == Some(original)
        });
        self.approval_draft_mut(approval_id).destination = (!unchanged).then_some(channel);
        Some(BackendEffect::Ui(UiCommand::ClosePopover { id: popover }))
    }

    pub(crate) fn set_approval_choice(
        &mut self,
        approval_id: &str,
        field: ApprovalField,
        value: String,
    ) {
        let draft = self.approval_draft_mut(approval_id);
        match field {
            ApprovalField::Status => draft.status = Some(value),
            ApprovalField::Priority => draft.priority = Some(value),
            ApprovalField::Text
            | ApprovalField::Destination
            | ApprovalField::Body
            | ApprovalField::Title => {}
        }
    }

    pub(crate) fn revert_approval_field(&mut self, approval_id: &str, field: ApprovalField) {
        match field {
            ApprovalField::Destination => self.approval_draft_mut(approval_id).destination = None,
            ApprovalField::Status => self.approval_draft_mut(approval_id).status = None,
            ApprovalField::Priority => self.approval_draft_mut(approval_id).priority = None,
            ApprovalField::Text | ApprovalField::Body | ApprovalField::Title => {
                let id = approval_field(approval_id, field_name(field));
                self.features.shell.fields.remove(&id);
                let previewed = self
                    .approval_draft(approval_id)
                    .is_some_and(|draft| !draft.shows_source);
                if field == ApprovalField::Text && previewed {
                    self.show_slack_source(approval_id, false);
                }
            }
        }
    }
}

fn slack_preview(text: &str, approval: &ApprovalRequestRecord) -> String {
    let people = read_people(&approval.payload["mentions"]);
    let lines: Vec<String> = parse_slack_mrkdwn(text, &people)
        .iter()
        .map(|block| {
            if block.kind == SlackBlockKind::Code {
                return format!("```\n{}\n```", block.shown_text());
            }
            let mut line = String::new();
            block.inlines.iter().for_each(|i| push_inline(i, &mut line));
            if block.kind == SlackBlockKind::Quote {
                line.insert_str(0, "> ");
            }
            if line.is_empty() {
                line.push('\u{a0}');
            }
            line
        })
        .collect();
    lines.join("\n\n")
}

fn push_escaped(text: &str, out: &mut String) {
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

fn push_inline(inline: &SlackInline, out: &mut String) {
    match inline {
        SlackInline::Text(text) => push_escaped(text, out),
        SlackInline::Code(code) => {
            out.push('`');
            out.push_str(code);
            out.push('`');
        }
        SlackInline::Styled { mark, children } => {
            let mark = match mark {
                SlackMark::Bold => "**",
                SlackMark::Italic => "*",
                SlackMark::Strike => "~~",
            };
            out.push_str(mark);
            children.iter().for_each(|child| push_inline(child, out));
            out.push_str(mark);
        }
        SlackInline::Link { href, shown, .. } => {
            out.push('[');
            push_escaped(shown, out);
            out.push_str("](<");
            out.push_str(href);
            out.push_str(">)");
        }
        SlackInline::Mention { shown, .. } => {
            out.push_str("**");
            push_escaped(shown, out);
            out.push_str("**");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ConnectionStatus, DeckCardKind, DEFAULT_BACKEND_URL};
    use roger_core::{CardsAction, PermissionTier, UiAction};
    use roger_protocol::{
        Ack, ApiCommand, ApiResponse, ChatReply, PermissionDecisionReq, PermissionOption,
        PermissionRequestEvent, ServerEvent, SlackConversationKind,
    };

    fn live() -> AppState {
        let mut state = AppState::empty_live(DEFAULT_BACKEND_URL, false);
        state.connection = ConnectionStatus::Connected;
        state
    }

    fn approval(id: &str, source: &str, action: &str, payload: Value) -> ApprovalRequestRecord {
        ApprovalRequestRecord {
            id: id.into(),
            source: source.into(),
            action: action.into(),
            summary: format!("Do {action}"),
            payload,
            status: "pending".into(),
            ..Default::default()
        }
    }

    fn slack_post() -> ApprovalRequestRecord {
        approval(
            "a1",
            "slack",
            "slack.post",
            json!({ "channel": "C1", "text": "Ship *it* @Ada", "thread_ts": "171.2",
                    "mentions": [{ "id": "U1", "name": "Ada" }] }),
        )
    }

    fn with_approval(record: ApprovalRequestRecord) -> AppState {
        let mut state = live();
        state.apply_server_event(ServerEvent::ApprovalRequested(record));
        state
    }

    fn act(state: &mut AppState, action: CardsAction) -> Option<BackendEffect> {
        state.apply_action(action.into())
    }

    fn typed(state: &mut AppState, field: &str, text: &str) {
        state.apply_action(UiAction::InputChanged {
            id: approval_field("a1", field),
            text: text.into(),
        });
    }

    fn sent(effect: Option<BackendEffect>) -> ApprovalDecisionReq {
        match effect {
            Some(BackendEffect::Api(command)) => match *command {
                ApiCommand::Chat(ChatCommand::RespondApproval { id, body }) => {
                    assert_eq!(id, "a1");
                    body
                }
                other => panic!("unexpected command {other:?}"),
            },
            other => panic!("unexpected effect {other:?}"),
        }
    }

    fn channel() -> SlackChannel {
        SlackChannel {
            id: "C9".into(),
            name: "releases".into(),
            kind: SlackConversationKind::Channel,
            ..Default::default()
        }
    }

    fn pick(state: &mut AppState) {
        act(
            state,
            CardsAction::PickDestination {
                approval_id: "a1".into(),
                popover: "p".into(),
                channel: Box::new(channel()),
            },
        );
    }

    #[test]
    fn approving_an_untouched_request_sends_it_as_it_is() {
        let mut state = with_approval(slack_post());
        let body = sent(act(&mut state, CardsAction::ApproveRequest("a1".into())));
        assert_eq!(body.decision, "approve");
        assert_eq!(body.edited_payload, None);
        assert_eq!(body.reason, None);
        assert!(act(&mut state, CardsAction::ApproveRequest("a1".into())).is_none());
        assert!(act(&mut state, CardsAction::RejectRequest("a1".into())).is_none());
    }

    #[test]
    fn approving_an_edited_post_sends_the_new_text_and_destination() {
        let mut state = with_approval(slack_post());
        typed(&mut state, "text", "Shipped @Ada");
        pick(&mut state);
        let record = state.pending_approvals[0].clone();
        assert_eq!(
            state.approval_form(&record).edited,
            [ApprovalField::Text, ApprovalField::Destination]
        );
        let body = sent(act(&mut state, CardsAction::ApproveRequest("a1".into())));
        let payload = body.edited_payload.unwrap();
        assert_eq!(payload["text"], "Shipped @Ada");
        assert_eq!(payload["channel"], "C9");
        assert_eq!(payload["thread_ts"], Value::Null);
        assert_eq!(
            payload["recipient"],
            json!({ "id": "C9", "label": "releases", "kind": "channel" })
        );
        assert_eq!(payload["mentions"][0]["name"], "Ada");
    }

    #[test]
    fn reverting_every_change_approves_the_original() {
        let mut state = with_approval(slack_post());
        typed(&mut state, "text", "Other");
        pick(&mut state);
        for field in [ApprovalField::Text, ApprovalField::Destination] {
            act(
                &mut state,
                CardsAction::RevertApprovalField {
                    approval_id: "a1".into(),
                    field,
                },
            );
        }
        let body = sent(act(&mut state, CardsAction::ApproveRequest("a1".into())));
        assert_eq!(body.edited_payload, None);
    }

    #[test]
    fn rejecting_sends_the_reason_and_never_an_edit() {
        let mut state = with_approval(slack_post());
        typed(&mut state, "text", "Edited but refused");
        typed(&mut state, APPROVAL_REASON, "  wrong channel  ");
        let body = sent(act(&mut state, CardsAction::RejectRequest("a1".into())));
        assert_eq!(body.decision, "reject");
        assert_eq!(body.reason.as_deref(), Some("wrong channel"));
        assert_eq!(body.edited_payload, None);

        let mut state = with_approval(slack_post());
        let body = sent(act(&mut state, CardsAction::RejectRequest("a1".into())));
        assert_eq!(body.reason, None);
    }

    #[test]
    fn sending_back_needs_a_request_and_carries_the_draft() {
        let mut state = with_approval(slack_post());
        assert!(act(&mut state, CardsAction::SendBackSlackPost("a1".into())).is_none());
        typed(&mut state, "text", "Draft two @Ada");
        typed(&mut state, APPROVAL_REVISION, "Shorter");
        pick(&mut state);
        let body = sent(act(&mut state, CardsAction::SendBackSlackPost("a1".into())));
        assert_eq!(body.decision, "reject");
        let reason = body.reason.unwrap();
        for part in [
            "Requested changes: Shorter",
            "#releases (channel C9)",
            "Draft two @Ada",
            "@Ada = <@U1>",
        ] {
            assert!(reason.contains(part), "{part} missing from {reason}");
        }
    }

    #[test]
    fn linear_changes_keep_the_shape_the_agent_used() {
        let record = approval(
            "a1",
            "linear",
            "linear.issue.update",
            json!({ "id": "ENG-1", "state": "Todo", "priority": 2, "title": "Old" }),
        );
        let mut state = with_approval(record);
        for (field, value) in [
            (ApprovalField::Status, "Done"),
            (ApprovalField::Priority, "1"),
        ] {
            act(
                &mut state,
                CardsAction::SetApprovalChoice {
                    approval_id: "a1".into(),
                    field,
                    value: value.into(),
                },
            );
        }
        typed(&mut state, "title", "New");
        let body = sent(act(&mut state, CardsAction::ApproveRequest("a1".into())));
        assert_eq!(
            body.edited_payload.unwrap(),
            json!({ "id": "ENG-1", "state": "Done", "priority": 1, "title": "New" })
        );
    }

    #[test]
    fn an_answered_request_leaves_nothing_behind() {
        let mut state = with_approval(slack_post());
        typed(&mut state, APPROVAL_REVISION, "Shorter");
        let effect = act(&mut state, CardsAction::SendBackSlackPost("a1".into()));
        let Some(BackendEffect::Api(command)) = effect else {
            panic!("nothing sent");
        };
        state.apply_response(
            &command,
            ApiResponse::Chat(ChatReply::RespondApproval(Box::new(Ack))),
        );
        assert!(state.pending_approvals.is_empty());
        assert!(state.approval_draft("a1").is_none());
        assert_eq!(
            state.field_text(&approval_field("a1", APPROVAL_REVISION)),
            ""
        );
        assert_eq!(state.status_toast.as_deref(), Some("Sent back for changes"));
    }

    #[test]
    fn read_only_mode_answers_nothing() {
        let mut state = with_approval(slack_post());
        state.read_only = true;
        assert!(act(&mut state, CardsAction::ApproveRequest("a1".into())).is_none());
        assert_eq!(state.pending_approvals.len(), 1);
    }

    fn permission(id: &str, chat_id: &str) -> PermissionRequestEvent {
        let option = |id: &str, kind: &str| PermissionOption {
            option_id: id.into(),
            name: id.into(),
            kind: kind.into(),
        };
        PermissionRequestEvent {
            id: id.into(),
            chat_id: chat_id.into(),
            title: "Run it".into(),
            options: vec![
                option("once", "allow_once"),
                option("folder", "allow_once"),
                option("no", "reject_once"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn each_permission_choice_sends_its_own_option_once() {
        for (tier, option) in [
            (PermissionTier::Once, "folder"),
            (PermissionTier::Once, "once"),
            (PermissionTier::Deny, "no"),
        ] {
            let mut state = live();
            state.apply_server_event(ServerEvent::PermissionRequested(permission("p1", "chat")));
            let answer = CardsAction::AnswerPermission {
                permission_id: "p1".into(),
                tier,
                option_id: Some(option.into()),
            };
            let effect = act(&mut state, answer.clone());
            let Some(BackendEffect::Api(command)) = effect else {
                panic!("nothing sent");
            };
            assert_eq!(
                *command,
                ApiCommand::Chat(ChatCommand::RespondPermission {
                    id: "p1".into(),
                    body: PermissionDecisionReq {
                        outcome: "selected".into(),
                        option_id: Some(option.into()),
                    },
                })
            );
            assert!(state.is_answering_permission("p1"));
            assert!(act(&mut state, answer).is_none());
        }
    }

    #[test]
    fn requests_outside_threads_have_cards_and_the_viewed_card_stays() {
        let mut state = live();
        state.apply_server_event(ServerEvent::ApprovalRequested(slack_post()));
        assert_eq!(state.selected_deck_card().unwrap().id, "approval:a1");
        state.apply_server_event(ServerEvent::PermissionRequested(permission("p1", "chat")));
        let kinds: Vec<_> = state.deck_cards().iter().map(|card| card.kind).collect();
        assert_eq!(kinds, [DeckCardKind::Permission, DeckCardKind::Approval]);
        assert_eq!(state.selected_deck_card().unwrap().id, "approval:a1");
        state.apply_action(UiAction::PrevDeckCard);
        assert_eq!(state.selected_deck_card().unwrap().id, "permission:p1");
        let remembered = state.can_remember_permission(&permission("p2", "otask_1"));
        assert!(!remembered);
    }

    #[test]
    fn canceling_reject_clears_pending_rejection_attachments() {
        let mut state = live();
        state.apply_server_event(ServerEvent::ApprovalRequested(slack_post()));
        act(
            &mut state,
            CardsAction::SetRejecting {
                approval_id: "a1".into(),
                rejecting: true,
            },
        );
        let draft_key = approval_reject_draft("a1");
        state
            .features
            .composer
            .extras
            .entry(draft_key.clone())
            .or_default()
            .attachments
            .push(crate::features::composer::PendingAttachment {
                key: "f1".into(),
                name: "note.txt".into(),
                path: Default::default(),
                state: crate::features::composer::UploadState::Ready(Attachment::default()),
            });
        act(
            &mut state,
            CardsAction::SetRejecting {
                approval_id: "a1".into(),
                rejecting: false,
            },
        );
        assert!(!state.features.composer.extras.contains_key(&draft_key));
    }
}

#[cfg(test)]
mod shortcut_tests {
    use crate::{AppState, DeckCardKind};
    use roger_core::{ReviewAction, UiAction};

    #[test]
    fn shortcuts_follow_the_card_on_screen_and_never_answer_a_request() {
        let mut state = AppState::demo();
        let kinds: Vec<_> = state.deck_cards().iter().map(|card| card.kind).collect();
        for (index, kind) in kinds.into_iter().enumerate() {
            state.apply_action(UiAction::SelectDeckIndex(index));
            let card = state.selected_deck_card().unwrap();
            let primary = state.card_primary_action();
            let secondary = state.card_secondary_action();
            match kind {
                DeckCardKind::Permission | DeckCardKind::Approval => {
                    assert_eq!((primary, secondary), (None, None));
                }
                DeckCardKind::Audit => {
                    let done = ReviewAction::Done(card.task_id);
                    assert_eq!(secondary, Some(done.into()));
                }
                DeckCardKind::Review => {
                    let close = ReviewAction::AskClose(card.task_id.clone());
                    assert_eq!(primary, Some(UiAction::MergeTask(card.task_id)));
                    assert_eq!(secondary, Some(close.into()));
                }
                _ => assert_eq!(secondary, Some(UiAction::DismissDeckCard(card.id))),
            }
        }
    }

    #[test]
    fn bare_enter_answers_approval_and_permission_cards_with_exact_guards() {
        use crate::features::shell::KeyContext;
        use crate::logic::integrations::shortcuts::KeyPress;
        use crate::ConnectionStatus;
        use roger_core::{CanvasMode, CardsAction, PermissionTier};
        use roger_protocol::{
            ApprovalRequestRecord, PermissionOption, PermissionRequestEvent, ServerEvent,
        };

        let enter = KeyPress {
            code: "Enter",
            key: "Enter",
            meta: false,
            ctrl: false,
            alt: false,
            shift: false,
        };
        let mut state = AppState::empty_live("http://127.0.0.1:1", false);
        state.connection = ConnectionStatus::Connected;
        state.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        state.apply_server_event(ServerEvent::ApprovalRequested(ApprovalRequestRecord {
            id: "a1".into(),
            status: "pending".into(),
            ..Default::default()
        }));

        assert_eq!(
            state.key_action(&enter, KeyContext::default()),
            Some(CardsAction::ApproveRequest("a1".into()).into())
        );
        for blocked in [
            KeyContext {
                editing: true,
                ..KeyContext::default()
            },
            KeyContext {
                interactive: true,
                ..KeyContext::default()
            },
            KeyContext {
                menu_open: true,
                ..KeyContext::default()
            },
            KeyContext {
                held: true,
                ..KeyContext::default()
            },
        ] {
            assert_eq!(state.key_action(&enter, blocked), None);
        }

        state.apply_action(
            CardsAction::SetRejecting {
                approval_id: "a1".into(),
                rejecting: true,
            }
            .into(),
        );
        assert_eq!(state.key_action(&enter, KeyContext::default()), None);
        state.apply_action(
            CardsAction::SetRejecting {
                approval_id: "a1".into(),
                rejecting: false,
            }
            .into(),
        );
        state.apply_action(CardsAction::ApproveRequest("a1".into()).into());
        assert_eq!(state.key_action(&enter, KeyContext::default()), None);

        let mut perm = AppState::empty_live("http://127.0.0.1:1", false);
        perm.connection = ConnectionStatus::Connected;
        perm.apply_action(UiAction::SetCanvasMode(CanvasMode::Cards));
        perm.apply_server_event(ServerEvent::PermissionRequested(PermissionRequestEvent {
            id: "p1".into(),
            chat_id: "chat-1".into(),
            title: "Run tests".into(),
            options: vec![
                PermissionOption {
                    option_id: "allow_once".into(),
                    name: "Allow once".into(),
                    kind: "allow_once".into(),
                },
                PermissionOption {
                    option_id: "reject_once".into(),
                    name: "Reject".into(),
                    kind: "reject_once".into(),
                },
            ],
            ..Default::default()
        }));
        assert_eq!(
            perm.key_action(&enter, KeyContext::default()),
            Some(
                CardsAction::AnswerPermission {
                    permission_id: "p1".into(),
                    tier: PermissionTier::Once,
                    option_id: Some("allow_once".into()),
                }
                .into()
            )
        );
        assert_eq!(
            perm.key_action(
                &enter,
                KeyContext {
                    menu_open: true,
                    ..KeyContext::default()
                }
            ),
            None
        );
        perm.apply_action(
            CardsAction::AnswerPermission {
                permission_id: "p1".into(),
                tier: PermissionTier::Once,
                option_id: Some("allow_once".into()),
            }
            .into(),
        );
        assert_eq!(perm.key_action(&enter, KeyContext::default()), None);
    }
}
