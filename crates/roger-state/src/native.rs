use crate::features::composer::LAUNCHER_DRAFT;
use crate::AppState;
use roger_core::{
    AppUpdateState, AppUpdateStatus, InspectorTab, NativeEvent, PerfSample, QuickEntryStatus,
    UiAction, WebEvent, WebEventKind,
};
use roger_protocol::{OrchEvent, OrchTask, ServerEvent};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX_WAITING_WEB_MESSAGES: usize = 64;

/// What the operating system last told this window.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct NativeState {
    pub picked_directory: Option<String>,
    pub quick_entry: Option<QuickEntryStatus>,
    pub app_update: Option<AppUpdateStatus>,
    pub perf_sample: Option<PerfSample>,
    pub window_focused: bool,
    pub web: HashMap<String, WebSurfaceState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WebSurfaceState {
    pub loaded: bool,
    pub error: Option<String>,
    /// Untrusted JSON from the page, oldest first, until [`AppState::take_web_messages`] is called.
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatNotification {
    pub title: String,
    pub body: String,
    pub chat_id: String,
}

impl AppState {
    pub fn apply_native_event(&mut self, event: NativeEvent) {
        match event {
            NativeEvent::FilesPicked(files) => {
                let picking = self.features.composer.picking.take();
                let draft = picking.unwrap_or_else(|| LAUNCHER_DRAFT.to_string());
                self.attach_files(draft, files.into_iter().map(|f| f.path.into()).collect());
            }
            NativeEvent::DirectoryPicked(path) => {
                self.pick_project_folder(&path);
                self.native.picked_directory = Some(path);
            }
            NativeEvent::Info(message) => self.set_success_toast(message),
            NativeEvent::Failed(message) => self.set_error_toast_no_autofix(message),
            NativeEvent::Saved { path } => self.announce_saved(path),
            NativeEvent::QuickEntry(status) => self.native.quick_entry = Some(status),
            NativeEvent::AppUpdate(status) => self.apply_app_update(status),
            NativeEvent::PerfSample(sample) => {
                self.features.dock.previous_sample = self.native.perf_sample.replace(sample);
            }
            NativeEvent::WindowFocused(focused) => self.native.window_focused = focused,
            NativeEvent::Web(event) => self.apply_web_event(event),
        }
        self.bump_rev();
    }

    fn apply_app_update(&mut self, status: AppUpdateStatus) {
        let was_downloading = self
            .native
            .app_update
            .as_ref()
            .is_some_and(|s| s.state == AppUpdateState::Downloading);
        if was_downloading && status.state == AppUpdateState::Available {
            if let Some(error) = &status.error {
                self.set_error_toast_no_autofix(error.clone());
            }
        }
        self.native.app_update = Some(status);
        self.settle_update_check();
    }

    fn apply_web_event(&mut self, event: WebEvent) {
        if matches!(event.kind, WebEventKind::Entered | WebEventKind::Left(_)) {
            return;
        }
        if let WebEventKind::Message(json) = &event.kind {
            if self.artifact_page_message(&event.surface_id, json) {
                return;
            }
        }
        let surface = self.native.web.entry(event.surface_id).or_default();
        match event.kind {
            WebEventKind::Loaded => {
                surface.loaded = true;
                surface.error = None;
            }
            WebEventKind::Failed(error) => surface.error = Some(error),
            WebEventKind::Message(json) => {
                if surface.messages.len() == MAX_WAITING_WEB_MESSAGES {
                    surface.messages.remove(0);
                }
                surface.messages.push(json);
            }
            WebEventKind::Entered | WebEventKind::Left(_) => {}
        }
    }

    pub fn take_web_messages(&mut self, surface_id: &str) -> Vec<String> {
        self.native
            .web
            .get_mut(surface_id)
            .map(|surface| std::mem::take(&mut surface.messages))
            .unwrap_or_default()
    }

    /// Where a click on a notification about `chat_id` leads.
    pub fn notification_target(&self, chat_id: &str) -> Option<UiAction> {
        let cards = self.deck_cards();
        let task = self.task_for_chat(chat_id);
        let card = cards
            .iter()
            .position(|card| {
                card.decision_id
                    .as_deref()
                    .is_some_and(|id| chat_id.starts_with(&format!("dchat_{id}__")))
            })
            .or_else(|| {
                let task = task?;
                cards.iter().position(|card| card.task_id == task.id)
            });
        match card {
            Some(index) => Some(UiAction::SelectDeckIndex(index)),
            None => task.map(|task| UiAction::OpenInspector {
                task_id: task.id.clone(),
                tab: InspectorTab::Activity,
            }),
        }
    }

    /// What `event` should tell a user who is looking elsewhere. Call it before applying the event,
    /// because a request that is already pending is not announced again.
    pub fn notification_for(&self, event: &ServerEvent) -> Option<ChatNotification> {
        match event {
            ServerEvent::ChatDone { chat_id, message } => {
                Some(self.chat_finished(chat_id, message.as_ref().map(|m| m.content.as_str())))
            }
            ServerEvent::OrchestratorEvent(OrchEvent::WakeupStatus { text }) => {
                let chat = self.chat.as_ref()?;
                Some(self.chat_finished(&chat.id, Some(text)))
            }
            ServerEvent::PermissionRequested(request) => {
                let is_known = self.pending_permissions.iter().any(|p| p.id == request.id);
                (!is_known && !self.is_answered_by_rule(request))
                    .then(|| self.chat_needs_input(&request.chat_id, &request.title))
            }
            ServerEvent::ApprovalRequested(request) if request.status == "pending" => {
                let is_known = self.pending_approvals.iter().any(|a| a.id == request.id);
                let chat_id = request.chat_id.as_deref().filter(|id| !id.is_empty())?;
                (!is_known).then(|| self.chat_needs_input(chat_id, &request.summary))
            }
            _ => None,
        }
    }

    fn chat_finished(&self, chat_id: &str, reply: Option<&str>) -> ChatNotification {
        let preview = strip_status_links(reply.unwrap_or_default())
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let body = if preview.is_empty() {
            "Finished".to_string()
        } else {
            preview.chars().take(140).collect()
        };
        self.chat_notification(chat_id, body)
    }

    fn chat_needs_input(&self, chat_id: &str, detail: &str) -> ChatNotification {
        let detail = strip_status_links(detail);
        let detail: String = detail.trim().chars().take(120).collect();
        let body = if detail.is_empty() {
            "Needs your input".to_string()
        } else {
            format!("Needs your input: {detail}")
        };
        self.chat_notification(chat_id, body)
    }

    fn chat_notification(&self, chat_id: &str, body: String) -> ChatNotification {
        ChatNotification {
            title: self
                .task_for_chat(chat_id)
                .map_or_else(|| "Roger".to_string(), |task| task.title.clone()),
            body,
            chat_id: chat_id.to_string(),
        }
    }

    // why: a thread's chats are named after its task, with a suffix for each node.
    fn task_for_chat(&self, chat_id: &str) -> Option<&OrchTask> {
        self.tasks
            .iter()
            .filter(|task| !task.id.is_empty() && chat_id.contains(&task.id))
            .max_by_key(|task| task.id.len())
    }
}

/// Replaces `[name](status:id)` and `[name](artifact:id)` with `name`.
fn strip_status_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        let (before, link) = rest.split_at(open);
        out.push_str(before);
        match status_link(link) {
            Some((name, after)) => {
                out.push_str(name);
                rest = after;
            }
            None => {
                out.push('[');
                rest = &link[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn status_link(link: &str) -> Option<(&str, &str)> {
    let middle = link.find("](")?;
    let name = &link[1..middle];
    let target = &link[middle + 2..];
    let end = target.find(')')?;
    let scheme = target[..end].trim_start();
    let is_status = scheme.starts_with("status:") || scheme.starts_with("artifact:");
    (is_status && !name.contains(['\n', '[']) && !scheme.contains('\n'))
        .then(|| (name, &target[end + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::PermissionRequestEvent;

    fn state_with_task(id: &str) -> AppState {
        AppState {
            tasks: vec![OrchTask {
                id: id.to_string(),
                title: "Port the shell".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn permission(id: &str) -> PermissionRequestEvent {
        serde_json::from_value(serde_json::json!({
            "id": id, "chat_id": "otask_1__node", "title": "Run `ls`"
        }))
        .unwrap()
    }

    #[test]
    fn finished_chats_are_named_after_their_thread_and_lose_status_links() {
        let state = state_with_task("otask_1");
        let event = ServerEvent::ChatDone {
            chat_id: "otask_1__node".into(),
            message: Some(
                serde_json::from_value(serde_json::json!({
                    "id": "m", "chat_id": "otask_1__node", "role": "assistant",
                    "content": "Done:\n see [Fix  login](status:otask_2) and [docs](https://a.b)"
                }))
                .unwrap(),
            ),
        };
        assert_eq!(
            state.notification_for(&event),
            Some(ChatNotification {
                title: "Port the shell".into(),
                body: "Done: see Fix login and [docs](https://a.b)".into(),
                chat_id: "otask_1__node".into(),
            })
        );
    }

    #[test]
    fn a_pending_permission_is_announced_once() {
        let mut state = state_with_task("otask_1");
        let event = ServerEvent::PermissionRequested(permission("p1"));
        assert_eq!(
            state.notification_for(&event).unwrap().body,
            "Needs your input: Run `ls`"
        );
        state.pending_permissions.push(permission("p1"));
        assert_eq!(state.notification_for(&event), None);
    }

    #[test]
    fn a_notification_click_opens_the_thread_when_it_has_no_card() {
        let mut state = state_with_task("otask_1");
        state.tasks[0].status = roger_protocol::OrchTaskStatus::Running;
        assert_eq!(
            state.notification_target("otask_1__node"),
            Some(UiAction::OpenInspector {
                task_id: "otask_1".into(),
                tab: InspectorTab::Activity,
            })
        );
        assert_eq!(state.notification_target("chat_9"), None);
    }

    #[test]
    fn web_messages_wait_until_they_are_taken_and_old_ones_drop() {
        let mut state = AppState::default();
        for n in 0..=MAX_WAITING_WEB_MESSAGES {
            state.apply_native_event(NativeEvent::Web(WebEvent {
                surface_id: "canvas".into(),
                kind: WebEventKind::Message(n.to_string()),
            }));
        }
        let messages = state.take_web_messages("canvas");
        assert_eq!(messages.len(), MAX_WAITING_WEB_MESSAGES);
        assert_eq!(messages.first().map(String::as_str), Some("1"));
        assert!(state.take_web_messages("canvas").is_empty());
    }
}
