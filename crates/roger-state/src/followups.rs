//! Starting threads: from the demo launcher, from a finished thread's findings, and in another
//! repository.

use crate::{AppState, BackendEffect};
use roger_protocol::*;

impl AppState {
    fn demo_project_prefix(&self) -> &'static str {
        let proj = self
            .selected_project
            .as_deref()
            .or_else(|| self.chat.as_ref().and_then(|c| c.project_id.as_deref()));
        match proj {
            Some(NO_REPO_PROJECT_ID) => "RES",
            Some("Checkout API") => "API",
            Some("Delivery Map") => "MAP",
            Some("Stock Counter") => "STK",
            Some("Brand Kit") => "KIT",
            _ => "PFS",
        }
    }

    pub(crate) fn dispatch_demo_thread(&mut self) {
        let content = self.composer_text.trim().to_string();
        self.composer_text.clear();
        if content.is_empty() {
            return;
        }
        let now = self.now_iso();
        self.dispatched_messages.push(content.clone());
        let is_no_repo = self.selected_project.as_deref() == Some(NO_REPO_PROJECT_ID);
        let next_ticket = self
            .tasks
            .iter()
            .map(|t| t.ticket_number)
            .max()
            .unwrap_or(200)
            + 1;
        let prefix = self.demo_project_prefix();
        let work_key = format!("{prefix}-{next_ticket}");
        let task_id = format!("otask_demo_{next_ticket}");
        let activity = if is_no_repo {
            "Researching (no repo) · Claude Haiku 5.5 (Medium)".to_string()
        } else {
            "Building · Claude Haiku 5.5 (Medium)".to_string()
        };
        let project_id = if is_no_repo {
            None
        } else {
            self.selected_project
                .clone()
                .or_else(|| self.chat.as_ref().and_then(|c| c.project_id.clone()))
        };
        let task = OrchTask {
            id: task_id.clone(),
            ticket_number: next_ticket,
            title: content.clone(),
            goal: content,
            status: OrchTaskStatus::Running,
            project_id,
            branch: if is_no_repo {
                None
            } else {
                Some(format!(
                    "roger/{}-{next_ticket}",
                    prefix.to_ascii_lowercase()
                ))
            },
            base_branch: if is_no_repo {
                None
            } else {
                Some("main".to_string())
            },
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: "Claude Haiku 5.5 (Medium)".to_string(),
            work_key: Some(work_key.clone()),
            latest_summary: if is_no_repo {
                "Dispatched repo-less research thread from demo composer.".to_string()
            } else {
                "Dispatched from local demo composer.".to_string()
            },
            current_activity: Some(activity.clone()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: if is_no_repo {
                "research".to_string()
            } else {
                "implement".to_string()
            },
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: Vec::new(),
            unfinished_subthreads: if is_no_repo { 0 } else { 1 },
            autonomy_mode: if self.autonomous_mode {
                AutonomyMode::Full
            } else {
                AutonomyMode::Off
            },
            node_id: None,
            node_name: None,
            created_at: now.clone(),
            updated_at: now.clone(),
            ..Default::default()
        };
        self.live_activity.insert(task_id.clone(), activity);
        self.tasks.push(task);
        self.selected_task_id = Some(task_id);
        self.set_info_toast(if is_no_repo {
            format!("Dispatched repo-less research [{work_key}]")
        } else {
            format!("Dispatched [{work_key}]")
        });
    }

    pub(crate) fn plan_in_repo(
        &mut self,
        source_task_id: &str,
        project_id: String,
    ) -> Option<BackendEffect> {
        self.action_in_repo_menu_open = false;
        self.audit_target_repo_menu_open = false;
        if self.block_if_read_only("starting plan thread in repository") {
            return None;
        }
        let source = self.task_by_id(source_task_id).cloned()?;
        let now = self.now_iso();
        let target_name = self.resolve_target_project_label(&project_id);
        let extra_note = self.card_note_text.trim().to_string();
        let base_prompt = format!(
            "Create a Stage-1 Plan in {target_name} acting on the findings from \"{}\".",
            source.title
        );
        let prompt = if extra_note.is_empty() {
            base_prompt
        } else {
            format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
        };
        let title = format!("Plan: {}", source.title);

        if self.connection.is_live() {
            let body = SpawnFollowupTaskBody {
                title: Some(title),
                prompt,
                action_id: None,
                project_id: Some(Some(project_id)),
                source_task_ids: vec![source.id.clone()],
                sibling_titles: Vec::new(),
                start_in_plan_mode: true,
                ..Default::default()
            };
            self.clear_card_note();
            self.set_info_toast(format!("Starting Plan thread in {target_name}…"));
            return self.request(TaskCommand::SpawnFollowup {
                task_id: source.id,
                body,
            });
        }

        let next_ticket = self
            .tasks
            .iter()
            .map(|t| t.ticket_number)
            .max()
            .unwrap_or(10)
            + 1;
        let task_id = format!("otask_handoff_{next_ticket}");
        let activity = format!("Planning in {target_name} · Claude Haiku 5.5 (Medium)");
        let new_task = OrchTask {
            id: task_id.clone(),
            ticket_number: next_ticket,
            title: title.clone(),
            goal: prompt,
            status: OrchTaskStatus::Running,
            project_id: Some(project_id),
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "claude".to_string(),
            model: "Claude Haiku 5.5 (Medium)".to_string(),
            work_key: Some(format!("PLAN-{next_ticket}")),
            latest_summary: format!("Linked Plan thread created from \"{}\".", source.title),
            current_activity: Some(activity.clone()),
            error: None,
            suggested_actions: Vec::new(),
            merge_queued: false,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            work_stage: "plan".to_string(),
            blocked_by: Vec::new(),
            block_note: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: vec![source.id],
            unfinished_subthreads: 0,
            autonomy_mode: AutonomyMode::Off,
            node_id: None,
            node_name: None,
            created_at: now.clone(),
            updated_at: now.clone(),
            ..Default::default()
        };
        self.live_activity.insert(task_id, activity);
        self.tasks.push(new_task);
        self.clear_card_note();
        self.set_info_toast(format!("Started Plan thread in {target_name}: “{title}”"));
        None
    }

    pub(crate) fn start_audit_threads(&mut self) -> Option<BackendEffect> {
        if self.selected_audit_suggestions.is_empty() {
            return None;
        }
        if self.block_if_read_only("starting follow-up threads") {
            return None;
        }
        let now = self.now_iso();
        let selected_ids = self.selected_audit_suggestions.clone();
        let mut actions_to_start: Vec<(OrchTask, OrchSuggestedAction)> = Vec::new();
        for task in &self.tasks {
            for act in &task.suggested_actions {
                if selected_ids.contains(&act.id) {
                    actions_to_start.push((task.clone(), act.clone()));
                }
            }
        }
        if actions_to_start.is_empty() {
            return None;
        }
        let extra_note = self.card_note_text.trim().to_string();
        let override_opt = self.audit_target_project_override.clone();

        if self.connection.is_live() {
            let all_labels: Vec<String> = actions_to_start
                .iter()
                .map(|(_, a)| a.label.clone())
                .collect();
            let bodies: Vec<(String, SpawnFollowupTaskBody)> = actions_to_start
                .into_iter()
                .map(|(source, act)| {
                    let resolved_project: Option<Option<String>> =
                        if let Some(ref ov) = override_opt {
                            if ov.is_empty() || ov == NO_REPO_PROJECT_ID {
                                Some(None)
                            } else {
                                Some(Some(ov.clone()))
                            }
                        } else {
                            act.project_id
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(|pid| Some(pid.to_string()))
                        };
                    let siblings: Vec<String> = all_labels
                        .iter()
                        .filter(|l| l.as_str() != act.label.as_str())
                        .cloned()
                        .collect();
                    let base_prompt = act.prompt.trim();
                    let prompt = if extra_note.is_empty() {
                        base_prompt.to_string()
                    } else {
                        format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
                    };
                    let start_in_plan_mode =
                        act.kind.is_empty() || act.kind.eq_ignore_ascii_case("plan");
                    let task_id = source.id.clone();
                    let body = SpawnFollowupTaskBody {
                        title: Some(act.label),
                        prompt,
                        action_id: Some(act.id),
                        project_id: resolved_project,
                        source_task_ids: vec![source.id],
                        sibling_titles: siblings,
                        start_in_plan_mode,
                        ..Default::default()
                    };
                    (task_id, body)
                })
                .collect();
            let count = bodies.len();
            self.selected_audit_suggestions.clear();
            self.audit_target_project_override = None;
            self.audit_target_repo_menu_open = false;
            self.clear_card_note();
            self.set_info_toast(format!(
                "Starting {count} follow-up thread{}…",
                if count == 1 { "" } else { "s" }
            ));
            return self.request_batch(
                bodies
                    .into_iter()
                    .map(|(task_id, body)| TaskCommand::SpawnFollowup { task_id, body }.into()),
            );
        }

        let base_ticket = self
            .tasks
            .iter()
            .map(|t| t.ticket_number)
            .max()
            .unwrap_or(10)
            + 1;
        let mut started = 0usize;
        for (offset, (source, act)) in actions_to_start.into_iter().enumerate() {
            let next_ticket = base_ticket + offset as i64;
            let target_project_id: Option<String> = if let Some(ref ov) = override_opt {
                if ov.is_empty() || ov == NO_REPO_PROJECT_ID {
                    None
                } else {
                    Some(ov.clone())
                }
            } else if let Some(pid) = act
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(pid.to_string())
            } else {
                source.project_id.clone()
            };
            let same_repo = target_project_id == source.project_id;
            let is_repoless = target_project_id.is_none();
            let work_key = if is_repoless {
                format!("RES-{next_ticket}")
            } else {
                format!("PFS-{next_ticket}")
            };
            let task_id = format!("otask_pfs_{next_ticket}");
            let activity = if is_repoless {
                "Researching (no repo) · Claude Haiku 5.5 (Medium)".to_string()
            } else {
                "Building · Claude Haiku 5.5 (Medium)".to_string()
            };
            let base_prompt = act.prompt.trim();
            let goal = if extra_note.is_empty() {
                base_prompt.to_string()
            } else {
                format!("{base_prompt}\n\nAdditional direction:\n{extra_note}")
            };
            let new_task = OrchTask {
                id: task_id.clone(),
                ticket_number: next_ticket,
                title: act.label.clone(),
                goal,
                status: OrchTaskStatus::Running,
                project_id: target_project_id,
                branch: if same_repo && !is_repoless {
                    Some(format!("roger/pfs-{next_ticket}"))
                } else {
                    None
                },
                base_branch: if same_repo && !is_repoless {
                    Some("main".to_string())
                } else {
                    None
                },
                worktree_path: None,
                agent_id: "claude".to_string(),
                model: "Claude Haiku 5.5 (Medium)".to_string(),
                work_key: Some(work_key),
                latest_summary: act
                    .description
                    .clone()
                    .unwrap_or_else(|| act.prompt.clone()),
                current_activity: Some(activity.clone()),
                error: None,
                suggested_actions: Vec::new(),
                merge_queued: false,
                merge_in_progress: false,
                merged_at: None,
                acknowledged_at: None,
                work_stage: if is_repoless {
                    "research".to_string()
                } else {
                    "implement".to_string()
                },
                blocked_by: Vec::new(),
                block_note: None,
                changed_code: false,
                parent_task_id: None,
                source_task_ids: vec![source.id],
                unfinished_subthreads: if is_repoless { 0 } else { 1 },
                autonomy_mode: AutonomyMode::Off,
                node_id: None,
                node_name: None,
                created_at: now.clone(),
                updated_at: now.clone(),
                ..Default::default()
            };
            self.live_activity.insert(task_id, activity);
            self.tasks.push(new_task);
            started += 1;
        }
        self.selected_audit_suggestions.clear();
        self.audit_target_project_override = None;
        self.audit_target_repo_menu_open = false;
        self.clear_card_note();
        if started > 0 {
            self.set_info_toast(format!(
                "Started {started} follow-up thread{}",
                if started == 1 { "" } else { "s" }
            ));
        }
        None
    }
}
