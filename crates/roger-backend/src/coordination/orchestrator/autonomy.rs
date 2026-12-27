use super::types::{OrchDecision, OrchDecisionOption, OrchTask};

pub const AUTO_RESOLVED_PREFIX: &str = "[Auto-resolved · Autonomous mode]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionPolicy {
    AutoResolve {
        answer: String,
        action: Option<&'static str>,
        reason: &'static str,
    },
    PauseForUser {
        reason: &'static str,
    },
}

pub fn evaluate_decision(task: &OrchTask, decision: &OrchDecision) -> DecisionPolicy {
    if !task.autonomy_mode.is_autonomous() {
        return DecisionPolicy::PauseForUser {
            reason: "autonomy_off",
        };
    }
    if decision.kind == "results" {
        return DecisionPolicy::PauseForUser {
            reason: "subthread_results_require_pick",
        };
    }
    if decision.kind == super::types::VERSIONS_KIND {
        return DecisionPolicy::PauseForUser {
            reason: "versions_require_pick",
        };
    }
    if super::loop_runner::is_loop_stop_decision(decision) {
        return DecisionPolicy::PauseForUser {
            reason: "loop_stop_requires_user",
        };
    }
    DecisionPolicy::AutoResolve {
        answer: synthesize_recommended_answer(decision),
        action: (decision.kind == "plan").then_some("approve"),
        reason: "autonomy_full",
    }
}

fn pick_default_option(options: &[OrchDecisionOption]) -> Option<&OrchDecisionOption> {
    options
        .iter()
        .find(|o| o.recommended)
        .or_else(|| options.first())
}

pub fn synthesize_recommended_answer(decision: &OrchDecision) -> String {
    if !decision.questions.is_empty() {
        let mut lines = Vec::with_capacity(decision.questions.len() + 1);
        lines.push(AUTO_RESOLVED_PREFIX.to_string());
        for q in &decision.questions {
            let chosen = pick_default_option(&q.options)
                .map(|o| o.label.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("Proceed with your recommended default.");
            lines.push(format!("- {}: {}", q.prompt.trim(), chosen));
        }
        return lines.join("\n");
    }

    if let Some(opt) = pick_default_option(&decision.options) {
        let label = opt.label.trim();
        if !label.is_empty() {
            return format!("{AUTO_RESOLVED_PREFIX} {label}");
        }
    }

    if decision.kind == "plan" {
        format!("{AUTO_RESOLVED_PREFIX} Approved plan; proceed with implementation.")
    } else {
        format!("{AUTO_RESOLVED_PREFIX} Proceed with your recommended default.")
    }
}

pub fn worker_context_section(task: &OrchTask) -> Option<&'static str> {
    if !task.autonomy_mode.is_autonomous() {
        return None;
    }
    Some(
        "## Autonomous Mode (Active)\n\
         The user enabled Autonomous Mode for this thread. Make sensible, low-risk product and \
         engineering calls yourself using best-practice defaults and carry the work through \
         implementation and verification without pausing for confirmation.\n\
         - If you publish a `spec` artifact for visibility, do not wait for approval; any \
           `task_request_decision` call (except sub-thread `results`) will auto-resolve with your \
           recommended defaults.\n\
         - Finish with `task_complete` once verified. Still respect permission/approval gates and \
           never bypass access controls.",
    )
}

pub fn inline_auto_resolve_instruction(kind: &str) -> &'static str {
    if kind == "plan" {
        "Autonomous mode is active. Your plan and recommended defaults were auto-approved and persisted. Proceed immediately with implementation and end-to-end verification, then call `task_complete`."
    } else {
        "Autonomous mode is active. Your decision was auto-resolved with the recommended default and persisted. Continue immediately without waiting for user input."
    }
}

#[cfg(test)]
mod tests {
    use super::super::types::AutonomyMode;
    use super::*;
    use crate::coordination::orchestrator::types::{OrchDecisionQuestion, OrchTaskStatus};

    fn sample_task(mode: AutonomyMode) -> OrchTask {
        OrchTask {
            id: "otask_auto".into(),
            ticket_number: 1,
            title: "Test".into(),
            goal: "Goal".into(),
            status: OrchTaskStatus::NeedsDecision,
            project_id: None,
            branch: None,
            base_branch: None,
            worktree_path: None,
            agent_id: "agy".into(),
            model: "gemini-4-neon-high".into(),
            preferred_agent_id: None,
            preferred_model: None,
            task_class: None,
            model_tier: None,
            work_key: None,
            latest_summary: String::new(),
            current_activity: None,
            error: None,
            suggested_actions: vec![],
            run_targets: vec![],
            merge_queued: false,
            merge_queued_strategy: None,
            merge_in_progress: false,
            merged_at: None,
            acknowledged_at: None,
            merge_push_error: None,
            auto_resumed_at: None,
            auto_resume_count: 0,
            merge_blocker: None,
            conflict_resolution: None,
            work_stage: "planning".into(),
            blocked_by: vec![],
            block_note: None,
            queue_reason: None,
            compute_paused_at: None,
            changed_code: false,
            parent_task_id: None,
            source_task_ids: vec![],
            unfinished_subthreads: 0,
            waits_held: false,
            queued_messages: vec![],
            autonomy_mode: mode,
            loop_config: None,
            loop_state: None,
            created_at: String::new(),
            updated_at: String::new(),
            node_id: None,
            requested_node_id: None,
            remote_branch_sha: None,
            node_name: None,
        }
    }

    fn sample_decision(kind: &str) -> OrchDecision {
        OrchDecision {
            id: "odec_1".into(),
            task_id: "otask_auto".into(),
            kind: kind.into(),
            title: "Plan".into(),
            question: "Approve?".into(),
            summary: String::new(),
            options: vec![],
            questions: vec![],
            status: "pending".into(),
            answer: None,
            outcome: None,
            created_at: String::new(),
            resolved_at: None,
        }
    }

    #[test]
    fn evaluate_decision_pauses_when_off_or_results() {
        let off_task = sample_task(AutonomyMode::Off);
        let plan = sample_decision("plan");
        assert_eq!(
            evaluate_decision(&off_task, &plan),
            DecisionPolicy::PauseForUser {
                reason: "autonomy_off"
            }
        );

        let full_task = sample_task(AutonomyMode::Full);
        let results = sample_decision("results");
        assert_eq!(
            evaluate_decision(&full_task, &results),
            DecisionPolicy::PauseForUser {
                reason: "subthread_results_require_pick"
            }
        );
    }

    #[test]
    fn evaluate_decision_auto_resolves_plan_with_recommended_and_fallbacks() {
        let task = sample_task(AutonomyMode::Full);
        let mut plan = sample_decision("plan");
        plan.questions = vec![
            OrchDecisionQuestion {
                id: "q1".into(),
                prompt: "Storage format?".into(),
                section_heading: None,
                options: vec![
                    OrchDecisionOption {
                        id: "a".into(),
                        label: "Bool column".into(),
                        description: None,
                        recommended: false,
                    },
                    OrchDecisionOption {
                        id: "b".into(),
                        label: "Enum column".into(),
                        description: None,
                        recommended: true,
                    },
                ],
                allow_custom: true,
            },
            OrchDecisionQuestion {
                id: "q2".into(),
                prompt: "Fallback order?".into(),
                section_heading: None,
                options: vec![OrchDecisionOption {
                    id: "first".into(),
                    label: "First option".into(),
                    description: None,
                    recommended: false,
                }],
                allow_custom: true,
            },
            OrchDecisionQuestion {
                id: "q3".into(),
                prompt: "Open question?".into(),
                section_heading: None,
                options: vec![],
                allow_custom: true,
            },
        ];

        match evaluate_decision(&task, &plan) {
            DecisionPolicy::AutoResolve {
                answer,
                action,
                reason,
            } => {
                assert_eq!(action, Some("approve"));
                assert_eq!(reason, "autonomy_full");
                assert!(answer.starts_with(AUTO_RESOLVED_PREFIX));
                assert!(answer.contains("- Storage format?: Enum column"));
                assert!(answer.contains("- Fallback order?: First option"));
                assert!(answer.contains("- Open question?: Proceed with your recommended default."));
            }
            other => panic!("expected AutoResolve, got {other:?}"),
        }
    }

    #[test]
    fn evaluate_decision_auto_resolves_standalone_decision_and_freeform() {
        let task = sample_task(AutonomyMode::Full);
        let mut dec = sample_decision("decision");
        dec.options = vec![
            OrchDecisionOption {
                id: "o1".into(),
                label: "Option A".into(),
                description: None,
                recommended: false,
            },
            OrchDecisionOption {
                id: "o2".into(),
                label: "Option B".into(),
                description: None,
                recommended: true,
            },
        ];
        match evaluate_decision(&task, &dec) {
            DecisionPolicy::AutoResolve { answer, action, .. } => {
                assert_eq!(action, None);
                assert_eq!(answer, format!("{AUTO_RESOLVED_PREFIX} Option B"));
            }
            other => panic!("expected AutoResolve, got {other:?}"),
        }

        let empty_dec = sample_decision("decision");
        match evaluate_decision(&task, &empty_dec) {
            DecisionPolicy::AutoResolve { answer, action, .. } => {
                assert_eq!(action, None);
                assert!(answer.contains("Proceed with your recommended default."));
            }
            other => panic!("expected AutoResolve, got {other:?}"),
        }

        let empty_plan = sample_decision("plan");
        match evaluate_decision(&task, &empty_plan) {
            DecisionPolicy::AutoResolve { answer, action, .. } => {
                assert_eq!(action, Some("approve"));
                assert!(answer.contains("Approved plan"));
            }
            other => panic!("expected AutoResolve, got {other:?}"),
        }
    }
}
