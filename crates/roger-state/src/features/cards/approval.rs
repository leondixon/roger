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
