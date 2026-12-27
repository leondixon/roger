use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{
    OrchDecision, OrchDecisionOption, OrchEvent, OrchTask, OrchTaskStatus, RoutingSlot,
    WorkTypeEntry,
};
use crate::app::AppState;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::models::PatchSettingsReq;
use chrono::{DateTime, Duration, Utc};
use roger_protocol::{
    lookup_work_type, merged_work_type_index, normalize_work_type_slug, UNCLASSIFIED_WORK_TYPE,
};
use std::collections::BTreeSet;

pub const EVOLUTION_WORK_KEY_PREFIX: &str = "work-type-evolve/";
const DISMISS_COOLDOWN_HOURS: i64 = 24;
const DEFAULT_EVOLUTION_SLUG: &str = "new_work_type";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRouting {
    pub work_type: String,
    pub base_slot: RoutingSlot,
    pub slot: RoutingSlot,
    pub escalation_reason: Option<String>,
    pub agent_id: String,
    pub model: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnclassifiedProposal {
    pub fallback_slot: RoutingSlot,
    pub suggested_slug: String,
    pub reason: String,
}

#[expect(clippy::too_many_arguments, reason = "explicit routing inputs")]
pub fn resolve_work_type_routing(
    db: &Database,
    work_type: Option<&str>,
    one_way_door: bool,
    unclassified: Option<&UnclassifiedProposal>,
    explicit_slot: Option<RoutingSlot>,
    explicit_agent: Option<&str>,
    explicit_model: Option<&str>,
    default_work_type: &str,
) -> Result<ResolvedRouting, String> {
    let settings = db.get_settings().unwrap_or_default();
    let raw_wt = match work_type {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(format!(
                    "Invalid empty work_type: specify a slug from the Work Type Index or '{UNCLASSIFIED_WORK_TYPE}'"
                ));
            }
            trimmed
        }
        None => default_work_type.trim(),
    };

    let lower_wt = raw_wt.to_ascii_lowercase();
    let is_unclassified = lower_wt == UNCLASSIFIED_WORK_TYPE
        || lower_wt.starts_with(&format!("{UNCLASSIFIED_WORK_TYPE}:"))
        || unclassified.is_some();

    let (stored_work_type, mut base_slot) = if is_unclassified {
        let fallback_slot = unclassified
            .map(|p| p.fallback_slot)
            .filter(|s| s.is_worker_slot())
            .unwrap_or(RoutingSlot::Hard);
        let slug = unclassified
            .map(|p| normalize_work_type_slug(&p.suggested_slug))
            .filter(|s| !s.is_empty())
            .or_else(|| {
                lower_wt
                    .strip_prefix(&format!("{UNCLASSIFIED_WORK_TYPE}:"))
                    .map(normalize_work_type_slug)
                    .filter(|s| !s.is_empty())
            })
            .unwrap_or_default();
        let stored = if slug.is_empty() {
            UNCLASSIFIED_WORK_TYPE.to_string()
        } else {
            format!("{UNCLASSIFIED_WORK_TYPE}:{slug}")
        };
        (stored, fallback_slot)
    } else if let Some(entry) = lookup_work_type(raw_wt, &settings.work_type_index_overrides) {
        (entry.slug, entry.slot)
    } else {
        return Err(format!(
            "Unknown work_type '{raw_wt}': choose a slug from the Work Type Index or pass '{UNCLASSIFIED_WORK_TYPE}' with fallback_slot, suggested_slug, and reason"
        ));
    };

    if let Some(slot) = explicit_slot.filter(|s| s.is_worker_slot()) {
        base_slot = slot;
    }

    let (slot, escalation_reason) = if one_way_door {
        if let Some(bumped) = base_slot.escalate_once() {
            (bumped, Some("one_way_door".to_string()))
        } else {
            (base_slot, None)
        }
    } else {
        (base_slot, None)
    };

    let (slot_agent, slot_model) = super::bus::resolve_model_for_slot(db, slot);
    let clean_model = explicit_model
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let clean_agent = explicit_agent
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let model = clean_model
        .map(str::to_string)
        .unwrap_or(slot_model);
    let agent_id = match clean_agent {
        Some(a) => a.to_string(),
        None if clean_model.is_some() => {
            super::bus::resolve_agent_for_model_switch(&slot_agent, None, &model)
        }
        None => slot_agent,
    };

    Ok(ResolvedRouting {
        work_type: stored_work_type,
        base_slot,
        slot,
        escalation_reason,
        agent_id,
        model,
    })
}

pub fn format_work_type_index_prompt(db: &Database) -> String {
    let settings = db.get_settings().unwrap_or_default();
    let entries = merged_work_type_index(&settings.work_type_index_overrides);
    let mut lines = Vec::new();
    for slot in RoutingSlot::WORKER_SLOTS {
        let slot_entries: Vec<&WorkTypeEntry> =
            entries.iter().filter(|entry| entry.slot == slot).collect();
        if slot_entries.is_empty() {
            continue;
        }
        lines.push(format!("  - `{}`:", slot.as_str()));
        for entry in slot_entries {
            lines.push(format!("    - `{}`: {}", entry.slug, entry.description));
        }
    }
    lines.join("\n")
}

fn tokenize(text: &str) -> BTreeSet<String> {
    text.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|tok| tok.len() >= 3)
        .map(str::to_string)
        .collect()
}

fn adjacent_slots(slot: RoutingSlot) -> Vec<RoutingSlot> {
    let mut slots = vec![slot];
    if let Some(up) = slot.escalate_once() {
        slots.push(up);
    }
    let down = match slot {
        RoutingSlot::Medium => Some(RoutingSlot::Easy),
        RoutingSlot::Hard => Some(RoutingSlot::Medium),
        RoutingSlot::Hardest => Some(RoutingSlot::Hard),
        RoutingSlot::Design3d => Some(RoutingSlot::Build3d),
        _ => None,
    };
    if let Some(down) = down {
        slots.push(down);
    }
    slots
}

fn closest_existing_work_types(
    entries: &[WorkTypeEntry],
    fallback_slot: RoutingSlot,
    slug: &str,
    reason: &str,
) -> Vec<WorkTypeEntry> {
    let query_tokens = tokenize(&format!("{slug} {reason}"));
    let nearby = adjacent_slots(fallback_slot);
    let mut scored: Vec<(usize, usize, WorkTypeEntry)> = entries
        .iter()
        .filter(|entry| nearby.contains(&entry.slot))
        .map(|entry| {
            let entry_tokens = tokenize(&format!("{} {}", entry.slug, entry.description));
            let overlap = query_tokens.intersection(&entry_tokens).count();
            let same_slot = usize::from(entry.slot == fallback_slot);
            (overlap, same_slot, entry.clone())
        })
        .collect();
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.slug.cmp(&b.2.slug))
    });
    scored
        .into_iter()
        .take(3)
        .map(|(_, _, entry)| entry)
        .collect()
}

fn is_recently_dismissed(dismissed_at: &str) -> bool {
    let Ok(parsed) = DateTime::parse_from_rfc3339(dismissed_at.trim()) else {
        return false;
    };
    Utc::now() - parsed.with_timezone(&Utc) < Duration::hours(DISMISS_COOLDOWN_HOURS)
}

fn single_line_clean(raw: &str, max_chars: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub async fn maybe_spawn_evolution_thread(
    state: &AppState,
    proposal: &UnclassifiedProposal,
    source_prompt: &str,
) -> Option<OrchTask> {
    let normalized = normalize_work_type_slug(&proposal.suggested_slug);
    let slug = if normalized.is_empty() {
        DEFAULT_EVOLUTION_SLUG.to_string()
    } else {
        normalized
    };
    let fallback_slot = if proposal.fallback_slot.is_worker_slot() {
        proposal.fallback_slot
    } else {
        RoutingSlot::Hard
    };
    let work_key = format!("{EVOLUTION_WORK_KEY_PREFIX}{slug}");
    if store::check_work_key_free(&state.db, &work_key, None).is_err() {
        return None;
    }

    let settings = state.db.get_settings().unwrap_or_default();
    if settings
        .work_type_index_overrides
        .dismissed_slugs
        .get(&slug)
        .is_some_and(|ts| is_recently_dismissed(ts))
    {
        return None;
    }

    let entries = merged_work_type_index(&settings.work_type_index_overrides);
    let neighbors = closest_existing_work_types(&entries, fallback_slot, &slug, &proposal.reason);
    let reason = {
        let trimmed = single_line_clean(&proposal.reason, 280);
        if trimmed.is_empty() {
            format!("Unclassified request routed on `{}`.", fallback_slot.as_str())
        } else {
            trimmed
        }
    };
    let prompt_excerpt = single_line_clean(source_prompt, 240);

    let (agent_id, model) = super::bus::resolve_model_for_slot(&state.db, RoutingSlot::Easy);
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: format!("Classify new work type: {slug}"),
            goal: format!(
                "Decide whether to add `{slug}` (`{}`), sharpen an existing work type, or dismiss.",
                fallback_slot.as_str()
            ),
            project_id: None,
            agent_id,
            model,
            work_type: Some("skill_or_prompt_edit".to_string()),
            routing_slot: Some(RoutingSlot::Easy),
            base_routing_slot: Some(RoutingSlot::Easy),
            work_key: Some(work_key),
            allow_duplicate_work_key: false,
            ..Default::default()
        },
    )
    .ok()?;

    let mut options = Vec::new();
    let has_neighbor = !neighbors.is_empty();
    options.push(OrchDecisionOption {
        id: "add_work_type".to_string(),
        label: format!("Add `{slug}` -> `{}`", fallback_slot.as_str()),
        description: Some(reason.clone()),
        recommended: !has_neighbor,
    });
    for (idx, neighbor) in neighbors.iter().take(2).enumerate() {
        options.push(OrchDecisionOption {
            id: format!("sharpen:{}", neighbor.slug),
            label: format!("Sharpen `{}` description", neighbor.slug),
            description: Some(format!(
                "Currently ({}): {}",
                neighbor.slot.as_str(),
                neighbor.description
            )),
            recommended: idx == 0,
        });
    }
    options.push(OrchDecisionOption {
        id: "dismiss".to_string(),
        label: "Dismiss (keep one-off)".to_string(),
        description: Some(
            "Do not change the Work Type Index; suppress duplicates for 24h.".to_string(),
        ),
        recommended: false,
    });

    let summary = format!(
        "An unclassified request was started immediately on `{}` (`{}`).\n\nPrompt: {}\n\nReason: {}\n\nwork_type_meta: slot={} slug={}",
        fallback_slot.as_str(),
        slug,
        prompt_excerpt,
        reason,
        fallback_slot.as_str(),
        slug
    );
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title: format!("Work Type Index: `{slug}`"),
            question: "Should we add this work type, sharpen an existing description, or dismiss it?".to_string(),
            summary,
            options,
            questions: Vec::new(),
        },
    )
    .ok()?;

    let updated = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::NeedsDecision),
            current_activity: Some(None),
            ..Default::default()
        },
    )
    .ok()
    .flatten()
    .unwrap_or(task);

    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskCreated {
            task: updated.clone(),
        },
    );
    state.orchestrator.publish_event(
        state,
        OrchEvent::TaskUpdated {
            task: updated.clone(),
        },
    );
    state.orchestrator.publish_event(
        state,
        OrchEvent::DecisionRequested {
            decision,
            task_title: updated.title.clone(),
            artifacts: Vec::new(),
        },
    );
    Some(updated)
}

fn parse_evolution_meta(summary: &str, slug_fallback: &str) -> (RoutingSlot, String, String) {
    let mut slot = RoutingSlot::Hard;
    let mut slug = slug_fallback.to_string();
    let mut reason = String::new();
    for line in summary.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Reason:") {
            reason = rest.trim().to_string();
        } else if let Some(meta) = trimmed.strip_prefix("work_type_meta:") {
            for token in meta.split_whitespace() {
                if let Some(raw_slot) = token.strip_prefix("slot=") {
                    if let Some(parsed) = RoutingSlot::parse(raw_slot) {
                        if parsed.is_worker_slot() {
                            slot = parsed;
                        }
                    }
                } else if let Some(raw_slug) = token.strip_prefix("slug=") {
                    let norm = normalize_work_type_slug(raw_slug);
                    if !norm.is_empty() {
                        slug = norm;
                    }
                }
            }
        }
    }
    (slot, slug, reason)
}

fn resolve_selected_option(
    decision: &OrchDecision,
    option_id: Option<&str>,
    answer: &str,
) -> Option<String> {
    if let Some(id) = option_id.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(id.to_string());
    }
    let clean_answer = answer.trim();
    if clean_answer.is_empty() {
        return None;
    }
    if clean_answer == "add_work_type"
        || clean_answer == "dismiss"
        || clean_answer.starts_with("sharpen:")
    {
        return Some(clean_answer.to_string());
    }
    decision
        .options
        .iter()
        .find(|opt| opt.label.eq_ignore_ascii_case(clean_answer))
        .map(|opt| opt.id.clone())
}

pub fn handle_evolution_decision_resolved(
    state: &AppState,
    task: &OrchTask,
    decision: &OrchDecision,
    option_id: Option<&str>,
    answer: &str,
) -> Result<bool, String> {
    let Some(work_key) = task.work_key.as_deref() else {
        return Ok(false);
    };
    let Some(raw_slug) = work_key.strip_prefix(EVOLUTION_WORK_KEY_PREFIX) else {
        return Ok(false);
    };

    let fallback_slug = normalize_work_type_slug(raw_slug);
    let (slot, slug, proposed_reason) = parse_evolution_meta(&decision.summary, &fallback_slug);
    let chosen = resolve_selected_option(decision, option_id, answer).unwrap_or_else(|| "dismiss".to_string());
    let description_fallback = decision
        .options
        .iter()
        .find(|opt| opt.id == "add_work_type")
        .and_then(|opt| opt.description.clone())
        .filter(|d| !d.trim().is_empty())
        .unwrap_or_else(|| {
            if !proposed_reason.is_empty() {
                proposed_reason.clone()
            } else {
                format!("Custom work type `{slug}`.")
            }
        });

    let settings = state.db.get_settings().unwrap_or_default();
    let mut overrides = settings.work_type_index_overrides.clone();
    let now = Utc::now().to_rfc3339();

    let completion_summary = if chosen == "add_work_type" {
        let description = {
            let trimmed = answer.trim();
            if !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("add_work_type")
                && decision
                    .options
                    .iter()
                    .all(|opt| !opt.label.eq_ignore_ascii_case(trimmed))
            {
                trimmed.to_string()
            } else {
                description_fallback
            }
        };
        overrides.added.retain(|entry| normalize_work_type_slug(&entry.slug) != slug);
        overrides.added.push(WorkTypeEntry {
            slug: slug.clone(),
            slot,
            description: description.clone(),
            builtin: false,
        });
        overrides.dismissed_slugs.remove(&slug);
        format!("Added work type `{slug}` -> `{}`: {description}", slot.as_str())
    } else if let Some(target_raw) = chosen.strip_prefix("sharpen:") {
        let target_slug = normalize_work_type_slug(target_raw);
        let existing_desc = lookup_work_type(&target_slug, &overrides)
            .map(|entry| entry.description)
            .unwrap_or_default();
        let addition = {
            let trimmed = answer.trim();
            if !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case(&chosen)
                && decision
                    .options
                    .iter()
                    .all(|opt| !opt.label.eq_ignore_ascii_case(trimmed))
            {
                trimmed.to_string()
            } else if !proposed_reason.is_empty() {
                proposed_reason
            } else {
                description_fallback
            }
        };
        let next_desc = if existing_desc.is_empty() {
            addition.clone()
        } else {
            format!("{existing_desc} Includes: {addition}")
        };
        overrides
            .description_overrides
            .insert(target_slug.clone(), next_desc.clone());
        overrides.dismissed_slugs.remove(&slug);
        format!("Sharpened `{target_slug}` description: {next_desc}")
    } else {
        overrides.dismissed_slugs.insert(slug.clone(), now.clone());
        format!("Dismissed `{slug}` for 24 hours.")
    };

    let updated_settings = state.db.patch_settings(PatchSettingsReq {
        work_type_index_overrides: Some(overrides.normalized()),
        ..Default::default()
    })?;
    state
        .events
        .publish(ServerEvent::SettingsUpdated(updated_settings));

    if let Some(updated_task) = store::update_task(
        &state.db,
        &task.id,
        UpdateOrchTaskParams {
            status: Some(OrchTaskStatus::Completed),
            acknowledged_at: Some(Some(now)),
            latest_summary: Some(completion_summary),
            current_activity: Some(None),
            ..Default::default()
        },
    )? {
        state
            .orchestrator
            .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
    }

    Ok(true)
}

pub async fn record_verification_failure_and_maybe_escalate(
    state: &AppState,
    task_id: &str,
) -> Result<Option<(RoutingSlot, RoutingSlot, String, String)>, String> {
    let Some(task) = store::get_task(&state.db, task_id)? else {
        return Ok(None);
    };
    let next_failures = task.verification_failures_on_slot.saturating_add(1);
    if next_failures >= 2 {
        let current_slot = task.routing_slot.unwrap_or(RoutingSlot::Medium);
        if let Some(next_slot) = current_slot.escalate_once() {
            let (next_agent, next_model) =
                super::bus::resolve_model_for_slot(&state.db, next_slot);
            let updated = store::update_task(
                &state.db,
                task_id,
                UpdateOrchTaskParams {
                    routing_slot: Some(Some(next_slot)),
                    base_routing_slot: Some(task.base_routing_slot.or(Some(current_slot))),
                    slot_escalation_reason: Some(Some("verification_retries".to_string())),
                    verification_failures_on_slot: Some(0),
                    agent_id: Some(next_agent.clone()),
                    model: Some(next_model.clone()),
                    ..Default::default()
                },
            )?;
            if next_agent != task.agent_id {
                let _ = state.acp_manager.evict_chat_sessions(task_id).await;
            }
            if let Some(updated_task) = updated {
                state
                    .orchestrator
                    .publish_event(state, OrchEvent::TaskUpdated { task: updated_task });
            }
            return Ok(Some((current_slot, next_slot, next_agent, next_model)));
        }
    }

    let _ = store::update_task(
        &state.db,
        task_id,
        UpdateOrchTaskParams {
            verification_failures_on_slot: Some(next_failures),
            ..Default::default()
        },
    )?;
    Ok(None)
}

pub fn reset_verification_failures(db: &Database, task_id: &str) -> Result<(), String> {
    let Some(task) = store::get_task(db, task_id)? else {
        return Ok(());
    };
    if task.verification_failures_on_slot > 0 {
        let _ = store::update_task(
            db,
            task_id,
            UpdateOrchTaskParams {
                verification_failures_on_slot: Some(0),
                ..Default::default()
            },
        )?;
    }
    Ok(())
}
