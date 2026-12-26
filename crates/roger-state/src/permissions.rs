//! Permission and approval requests: who they belong to, which rules answer them, and the user's
//! own answers.

use crate::approvals::{
    approval_tool_key, classify_permission_option, find_approval_rule, option_for_tier, pick_rule_option, upsert_approval_rule,
    ApprovalRule, ApprovalScope,
};
use crate::events::upsert_by_id;
use crate::{AppState, BackendEffect};
use roger_core::PermissionTier;
use roger_protocol::{
    ApprovalDecisionReq, ApprovalRequestRecord, ChatCommand, PermissionDecisionReq,
    PermissionOption, PermissionRequestEvent,
};

pub(crate) fn is_thread_chat(chat_id: &str) -> bool {
    chat_id.starts_with("otask_")
}

fn selected(option: &PermissionOption) -> PermissionDecisionReq {
    PermissionDecisionReq {
        outcome: "selected".to_string(),
        option_id: Some(option.option_id.clone()),
    }
}

impl AppState {
    // --- Selectors ---

    pub fn permission_for_task(&self, task_id: &str) -> Option<&PermissionRequestEvent> {
        self.pending_permissions.iter().find(|request| {
            request.chat_id == task_id
                || self.features.cards.request_threads.get(&request.id)
                    == Some(&task_id.to_string())
        })
    }

    /// Slack and Linear changes waiting for the user's answer.
    pub fn waiting_approvals(&self) -> impl Iterator<Item = &ApprovalRequestRecord> {
        self.pending_approvals
            .iter()
            .filter(|approval| approval.status == "pending")
    }

    pub fn waiting_approvals_for_task<'a>(
        &'a self,
        task_id: &'a str,
    ) -> impl Iterator<Item = &'a ApprovalRequestRecord> + 'a {
        self.waiting_approvals().filter(move |approval| {
            approval.chat_id.as_deref() == Some(task_id)
                || self
                    .features
                    .cards
                    .request_threads
                    .get(&approval.id)
                    .is_some_and(|thread| thread == task_id)
        })
    }

    /// "Always allow" rules, which outlive this session.
    pub fn saved_approval_rules(&self) -> &[ApprovalRule] {
        &self.prefs.approvals
    }

    pub fn session_approval_rules(&self) -> &[ApprovalRule] {
        &self.features.cards.session_rules
    }

    /// The project a rule for this request would be saved under. Threads have none, because rules
    /// never answer for them.
    pub fn project_for_request(&self, request: &PermissionRequestEvent) -> Option<&str> {
        let chat_id = request.chat_id.as_str();
        let project_id = match &self.chat {
            Some(chat) if chat.id == chat_id => chat.project_id.as_deref(),
            _ => {
                let question = chat_id.strip_prefix("dchat_")?;
                let decision = self.decisions.iter().find(|decision| {
                    question
                        .strip_prefix(decision.id.as_str())
                        .is_some_and(|rest| rest.starts_with("__"))
                })?;
                self.task_by_id(&decision.task_id)?.project_id.as_deref()
            }
        };
        project_id.filter(|id| !id.is_empty())
    }

    fn rule_for(&self, request: &PermissionRequestEvent) -> Option<&ApprovalRule> {
        if is_thread_chat(&request.chat_id) {
            return None;
        }
        let project_id = self.project_for_request(request).unwrap_or_default();
        let key = approval_tool_key(request);
        find_approval_rule(&self.features.cards.session_rules, project_id, &key)
            .or_else(|| find_approval_rule(&self.prefs.approvals, project_id, &key))
    }

    // --- Incoming requests ---

    pub(crate) fn receive_permission(
        &mut self,
        request: PermissionRequestEvent,
        task_id: Option<String>,
    ) {
        if let Some(task_id) = task_id {
            self.features
                .cards
                .request_threads
                .insert(request.id.clone(), task_id);
        }
        let known = self.pending_permissions.iter().any(|p| p.id == request.id);
        if !known && self.answer_from_rule(&request) {
            return;
        }
        upsert_by_id(&mut self.pending_permissions, request, |request| {
            &request.id
        });
    }

    /// What a rule answers this request with, so the user is not asked.
    fn rule_answer(&self, request: &PermissionRequestEvent) -> Option<PermissionDecisionReq> {
        if self.read_only || !self.connection.is_live() {
            return None;
        }
        self.rule_for(request)?;
        pick_rule_option(&request.options).map(selected)
    }

    pub(crate) fn is_answered_by_rule(&self, request: &PermissionRequestEvent) -> bool {
        self.features.cards.rule_answers.contains_key(&request.id)
            || self.rule_answer(request).is_some()
    }

    fn answer_from_rule(&mut self, request: &PermissionRequestEvent) -> bool {
        if self.features.cards.rule_answers.contains_key(&request.id) {
            return true;
        }
        let Some(body) = self.rule_answer(request) else {
            return false;
        };
        self.features
            .cards
            .rule_answers
            .insert(request.id.clone(), request.clone());
        self.enqueue(ChatCommand::RespondPermission {
            id: request.id.clone(),
            body,
        });
        true
    }

    pub(crate) fn receive_approval(
        &mut self,
        approval: ApprovalRequestRecord,
        task_id: Option<String>,
    ) {
        if approval.status != "pending" {
            self.remove_approval(&approval.id);
            return;
        }
        if let Some(task_id) = task_id {
            self.features
                .cards
                .request_threads
                .insert(approval.id.clone(), task_id);
        }
        self.prepare_approval(&approval);
        upsert_by_id(&mut self.pending_approvals, approval, |approval| {
            &approval.id
        });
    }

    pub(crate) fn remove_permission(&mut self, id: &str) {
        self.pending_permissions.retain(|request| request.id != id);
        self.features.cards.rule_answers.remove(id);
        self.features.cards.request_threads.remove(id);
        self.features.cards.expanded_previews.remove(id);
    }

    pub(crate) fn remove_approval(&mut self, id: &str) {
        self.pending_approvals.retain(|approval| approval.id != id);
        self.features.cards.request_threads.remove(id);
        self.forget_approval_draft(id);
    }

    /// The snapshot only speaks for threads, so requests from other chats stay.
    pub(crate) fn sync_thread_requests(
        &mut self,
        permissions: Vec<PermissionRequestEvent>,
        approvals: Vec<ApprovalRequestRecord>,
    ) {
        self.pending_permissions
            .retain(|request| !is_thread_chat(&request.chat_id));
        self.pending_approvals
            .retain(|approval| !approval.chat_id.as_deref().is_some_and(is_thread_chat));
        for request in permissions {
            self.receive_permission(request, None);
        }
        for approval in approvals {
            self.receive_approval(approval, None);
        }
    }

    pub(crate) fn sync_all_permissions(&mut self, requests: Vec<PermissionRequestEvent>) {
        self.pending_permissions
            .retain(|known| requests.iter().any(|request| request.id == known.id));
        for request in requests {
            self.receive_permission(request, None);
        }
    }

    pub(crate) fn sync_all_approvals(&mut self, approvals: Vec<ApprovalRequestRecord>) {
        self.pending_approvals
            .retain(|known| approvals.iter().any(|approval| approval.id == known.id));
        for approval in approvals {
            self.receive_approval(approval, None);
        }
    }

    // --- The user's answers ---

    pub(crate) fn answer_permission(
        &mut self,
        permission_id: &str,
        tier: PermissionTier,
        option_id: Option<&str>,
    ) -> Option<BackendEffect> {
        if self.block_if_read_only("answering the permission request")
            || self.is_answering_permission(permission_id)
        {
            return None;
        }
        let Some(request) = self
            .pending_permissions
            .iter()
            .find(|request| request.id == permission_id)
            .cloned()
        else {
            self.set_error_toast_no_autofix("That permission request is no longer waiting");
            return None;
        };
        let named = match option_id {
            Some(id) => {
                let option = request.options.iter().find(|option| option.option_id == id);
                let Some(option) = option else {
                    self.set_error_toast_no_autofix("That choice is no longer offered");
                    return None;
                };
                let denies = classify_permission_option(option) == PermissionTier::Deny;
                if denies != (tier == PermissionTier::Deny) {
                    self.set_error_toast_no_autofix("That choice does not match its button");
                    return None;
                }
                Some(option)
            }
            None => None,
        };
        let option = match tier {
            PermissionTier::Once | PermissionTier::Deny => {
                named.or_else(|| option_for_tier(&request.options, tier))
            }
            PermissionTier::Session | PermissionTier::Always => pick_rule_option(&request.options),
        };
        let body = match option {
            Some(option) => selected(option),
            None if tier == PermissionTier::Deny => PermissionDecisionReq {
                outcome: "cancelled".to_string(),
                option_id: None,
            },
            None => {
                self.set_error_toast_no_autofix("This request has no allow option");
                return None;
            }
        };
        match tier {
            PermissionTier::Session => self.record_rule(&request, ApprovalScope::Session),
            PermissionTier::Always => self.record_rule(&request, ApprovalScope::Always),
            PermissionTier::Once | PermissionTier::Deny => {}
        }
        if self.connection.is_demo() {
            self.answer_demo_permission(&request, tier);
            return None;
        }
        self.request(ChatCommand::RespondPermission {
            id: request.id,
            body,
        })
    }

    /// Whether an answer to this request is on its way.
    pub fn is_answering_permission(&self, permission_id: &str) -> bool {
        self.is_loading(ChatCommand::RespondPermission {
            id: permission_id.to_string(),
            body: PermissionDecisionReq::default(),
        })
    }

    fn record_rule(&mut self, request: &PermissionRequestEvent, scope: ApprovalScope) {
        // why: rules never answer for threads. One saved here would only answer other chats, which
        // is not what the user allowed.
        if is_thread_chat(&request.chat_id) {
            self.set_info_toast("Allowed once. Roger asks each time inside a thread");
            return;
        }
        let project_id = self.project_for_request(request).unwrap_or_default();
        // why: a saved rule belongs to a project, so without one it lasts for this session.
        let scope = if project_id.is_empty() {
            ApprovalScope::Session
        } else {
            scope
        };
        let project_name = self
            .projects
            .iter()
            .find(|project| project.id == project_id)
            .map(|project| project.name.clone())
            .unwrap_or_default();
        let label = Some(request.title.trim())
            .filter(|title| !title.is_empty())
            .unwrap_or(&request.kind);
        let rule = ApprovalRule {
            id: format!("apr-{}-{}", self.now_ms, request.id),
            project_id: project_id.to_string(),
            project_name,
            tool_key: approval_tool_key(request),
            label: label.to_string(),
            scope,
            created_at: crate::clock::iso(self.now_ms),
        };
        match scope {
            ApprovalScope::Session => {
                upsert_approval_rule(&mut self.features.cards.session_rules, rule)
            }
            ApprovalScope::Always => {
                self.edit_prefs(|prefs| upsert_approval_rule(&mut prefs.approvals, rule))
            }
        }
    }

    pub(crate) fn answer_approval(
        &mut self,
        approval_id: String,
        body: ApprovalDecisionReq,
    ) -> Option<BackendEffect> {
        if self.block_if_read_only("answering the approval request") {
            return None;
        }
        if !self.pending_approvals.iter().any(|a| a.id == approval_id) {
            self.set_error_toast_no_autofix("That approval request is no longer waiting");
            return None;
        }
        if self.connection.is_demo() {
            self.remove_approval(&approval_id);
            return None;
        }
        self.request(ChatCommand::RespondApproval {
            id: approval_id,
            body,
        })
    }

    pub(crate) fn revoke_rule(&mut self, id: &str) {
        if self.block_if_read_only("revoking saved approvals") {
            return;
        }
        let label = self
            .prefs
            .approvals
            .iter()
            .chain(&self.features.cards.session_rules)
            .find(|rule| rule.id == id)
            .map(|rule| rule.label.clone());
        let Some(label) = label else {
            self.set_error_toast_no_autofix("That saved approval no longer exists");
            return;
        };
        self.features.cards.session_rules.retain(|r| r.id != id);
        self.edit_prefs(|prefs| {
            prefs.revoke_rule(id);
        });
        self.set_success_toast(format!("Revoked “{label}” — you’ll be asked again"));
    }

    pub(crate) fn revoke_project_rules(&mut self, project_id: &str) {
        if self.block_if_read_only("revoking saved approvals") {
            return;
        }
        let rules = &mut self.features.cards.session_rules;
        let before = rules.len();
        rules.retain(|rule| rule.project_id != project_id);
        let mut count = before - rules.len();
        self.edit_prefs(|prefs| count += prefs.revoke_project(project_id));
        let name = self
            .project_name_for(Some(project_id))
            .unwrap_or_else(|| project_id.to_string());
        self.set_success_toast(format!(
            "Revoked {count} saved approval{} for {name}",
            if count == 1 { "" } else { "s" }
        ));
    }
}
