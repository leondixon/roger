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
    if decision.is_safeguard_block() {
        return DecisionPolicy::PauseForUser {
            reason: "safeguard_block_requires_user",
        };
    }
    if super::loop_runner::is_loop_stop_decision(decision) {
        return DecisionPolicy::PauseForUser {
            reason: "loop_stop_requires_user",
        };
    }
    if super::node_routing::is_node_routing_decision_card(task, decision) {
        return DecisionPolicy::PauseForUser {
            reason: "node_routing_requires_user",
        };
    }
    if changes_model_by_default(decision) {
        return DecisionPolicy::PauseForUser {
            reason: "routing_requires_user",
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

fn changes_model_by_default(decision: &OrchDecision) -> bool {
    decision
        .questions
        .iter()
        .map(|q| &q.options)
        .chain(std::iter::once(&decision.options))
        .filter_map(|options| pick_default_option(options))
        .any(|option| option.routing.is_some())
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
           `task_request_decision` call (except sub-thread `results`, and a card whose default \
           option changes the model, which waits for the user) will auto-resolve with your \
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
