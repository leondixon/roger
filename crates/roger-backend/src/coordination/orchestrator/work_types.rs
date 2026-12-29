use super::store::{self, CreateOrchDecisionParams, CreateOrchTaskParams, UpdateOrchTaskParams};
use super::types::{
    compact_single_line, OrchDecision, OrchDecisionOption, OrchEvent, OrchRoutingFeedback,
    OrchTask, OrchTaskStatus, RoutingSlot, WorkTypeEntry,
};
use crate::app::AppState;
use crate::db::Database;
use crate::events::ServerEvent;
use crate::models::PatchSettingsReq;
use chrono::{DateTime, Duration, Utc};
use roger_protocol::{
    lookup_work_type, merged_work_type_index, normalize_work_type_slug, UNCLASSIFIED_WORK_TYPE,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};

pub const EVOLUTION_WORK_KEY_PREFIX: &str = "work-type-evolve/";
const DISMISS_COOLDOWN_HOURS: i64 = 24;
const DEFAULT_EVOLUTION_SLUG: &str = "new_work_type";
const INDEX_PROPOSAL_PREFIX: &str = "work_type_index_proposal:";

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
    resolve_work_type_routing_with_caller(
        db,
        work_type,
        one_way_door,
        unclassified,
        explicit_slot,
        false,
        explicit_agent,
        explicit_model,
        default_work_type,
    )
}

#[expect(clippy::too_many_arguments, reason = "explicit routing inputs")]
pub fn resolve_work_type_routing_with_caller(
    db: &Database,
    work_type: Option<&str>,
    one_way_door: bool,
    unclassified: Option<&UnclassifiedProposal>,
    explicit_slot: Option<RoutingSlot>,
    slot_requested_by_user: bool,
    explicit_agent: Option<&str>,
    explicit_model: Option<&str>,
    default_work_type: &str,
) -> Result<ResolvedRouting, String> {
    let settings = db.get_settings().unwrap_or_default();
    let trimmed_wt = work_type.map(str::trim);
    let wt_absent_or_empty = trimmed_wt.is_none_or(str::is_empty);
    if trimmed_wt == Some("") && unclassified.is_none() {
        return Err(format!(
            "Invalid empty work_type: specify a slug from the Work Type Index or '{UNCLASSIFIED_WORK_TYPE}'"
        ));
    }

    let raw_wt = match trimmed_wt {
        Some(trimmed) if !trimmed.is_empty() => trimmed,
        _ => default_work_type.trim(),
    };

    let lower_wt = raw_wt.to_ascii_lowercase();
    let explicit_unclassified = lower_wt == UNCLASSIFIED_WORK_TYPE
        || lower_wt.starts_with(&format!("{UNCLASSIFIED_WORK_TYPE}:"));
    let is_unclassified = explicit_unclassified || (wt_absent_or_empty && unclassified.is_some());

    let (stored_work_type, resolved_entry, mut base_slot) = if is_unclassified {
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
        (stored, None, fallback_slot)
    } else if let Some(entry) = lookup_work_type(raw_wt, &settings.work_type_index_overrides) {
        let default_slot = entry.default_slot;
        let slug = entry.slug.clone();
        (slug, Some(entry), default_slot)
    } else {
        return Err(format!(
            "Unknown work_type '{raw_wt}': choose a slug from the Work Type Index or pass '{UNCLASSIFIED_WORK_TYPE}' with fallback_slot, suggested_slug, and reason"
        ));
    };

    if let Some(slot) = explicit_slot.filter(|s| s.is_worker_slot()) {
        base_slot = slot;
    }

    if let Some(ref entry) = resolved_entry {
        if !slot_requested_by_user && !entry.allows_slot(base_slot) {
            let allowed = format_allowed_range(&entry.allowed_slots, entry.default_slot);
            return Err(format!(
                "Routing slot '{}' is outside the allowed range for work_type '{}' ({allowed}); choose a slot in that range or omit routing_slot to use the default '{}'.",
                base_slot.as_str(),
                entry.slug,
                entry.default_slot.as_str()
            ));
        }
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

fn format_allowed_range(allowed_slots: &[RoutingSlot], default_slot: RoutingSlot) -> String {
    match allowed_slots {
        [] => format!("{} only", default_slot.as_str()),
        [only] => format!("{} only", only.as_str()),
        [first, .., last] => format!("{} to {}", first.as_str(), last.as_str()),
    }
}

pub fn format_work_type_index_prompt(db: &Database) -> String {
    let settings = db.get_settings().unwrap_or_default();
    let entries = merged_work_type_index(&settings.work_type_index_overrides);
    let mut lines = vec![
        "  Difficulty scale (judge difficulty by technical complexity AND real-world blast radius/project stakes, without counting `one_way_door` risk; pick `routing_slot` within the work type's allowed range or omit to use its default):".to_string(),
        "    easy     the answer or edit is obvious".to_string(),
        "    medium   clear path in one area".to_string(),
        "    hard     several parts interact, or the request is unclear".to_string(),
        "    hardest  high technical complexity AND high real-world blast radius/stakes (not scope alone; unreleased/local apps with no live customers stay medium or hard)".to_string(),
    ];
    for slot in RoutingSlot::WORKER_SLOTS {
        let slot_entries: Vec<&WorkTypeEntry> =
            entries.iter().filter(|entry| entry.default_slot == slot).collect();
        if slot_entries.is_empty() {
            continue;
        }
        lines.push(format!("  - `{}`:", slot.as_str()));
        for entry in slot_entries {
            let range = format_allowed_range(&entry.allowed_slots, entry.default_slot);
            lines.push(format!(
                "    - `{}` (default {}; {range}): {}",
                entry.slug,
                entry.default_slot.as_str(),
                entry.description
            ));
        }
    }
    lines.join("\n")
}

pub fn format_routing_feedback_prompt(db: &Database, limit: usize) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let fetch_limit = limit.saturating_mul(3).max(60);
    let raw = store::list_routing_feedback(db, Some(fetch_limit)).unwrap_or_default();
    let mut seen_task_ids: HashSet<String> = HashSet::new();
    let mut deduped = Vec::with_capacity(limit.min(raw.len()));
    for fb in raw {
        if let Some(ref tid) = fb.task_id {
            if !seen_task_ids.insert(tid.clone()) {
                continue;
            }
        }
        deduped.push(fb);
        if deduped.len() >= limit {
            break;
        }
    }
    if deduped.is_empty() {
        return None;
    }

    let mut lines = vec![
        "### User Model Routing Corrections (Prioritize These)".to_string(),
        "The user explicitly flagged the following past threads as routed to the wrong slot or work type. Prioritize these preferences over generic defaults when choosing `work_type` or `routing_slot` for similar requests:"
            .to_string(),
    ];
    for fb in &deduped {
        let proj_tag = fb
            .project_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|p| format!("[project: `{p}`] "))
            .unwrap_or_default();
        let prompt_ref = if !fb.prompt_snippet.trim().is_empty() {
            compact_single_line(&fb.prompt_snippet, 160)
        } else {
            compact_single_line(&fb.task_title, 120)
        };
        let actual_meta = match (fb.actual_slot, fb.actual_work_type.as_deref()) {
            (Some(slot), Some(wt)) => format!(" (`{} · {wt}`)", slot.as_str()),
            (Some(slot), None) => format!(" (slot `{}`)", slot.as_str()),
            (None, Some(wt)) => format!(" (work_type `{wt}`)"),
            (None, None) => String::new(),
        };
        let effective_wt = fb
            .expected_work_type
            .as_deref()
            .or(fb.actual_work_type.as_deref());
        let expected_target = match (
            fb.expected_slot,
            effective_wt,
            fb.expected_model.as_deref(),
        ) {
            (Some(slot), Some(wt), Some(model)) => {
                format!(
                    "work_type: \"{wt}\", routing_slot: \"{}\" (`{model}`)",
                    slot.as_str()
                )
            }
            (Some(slot), Some(wt), None) => {
                format!("work_type: \"{wt}\", routing_slot: \"{}\"", slot.as_str())
            }
            (Some(slot), None, Some(model)) => {
                format!("routing_slot: \"{}\" (`{model}`)", slot.as_str())
            }
            (Some(slot), None, None) => format!("routing_slot: \"{}\"", slot.as_str()),
            (None, Some(wt), Some(model)) => {
                format!("work_type: \"{wt}\" (`{model}`)")
            }
            (None, Some(wt), None) => format!("work_type: \"{wt}\""),
            (None, None, Some(model)) => format!("model: \"{model}\""),
            (None, None, None) => "different slot".to_string(),
        };
        let reason_part = if fb.reason.trim().is_empty() {
            String::new()
        } else {
            format!(" — Reason: {}", compact_single_line(&fb.reason, 180))
        };
        lines.push(format!(
            "- {proj_tag}\"{prompt_ref}\": used `{}`{actual_meta} → prefer {expected_target}{reason_part}",
            fb.actual_model
        ));
    }
    Some(lines.join("\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClauseKind {
    Includes,
    NotFor,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FeedbackIndexProposal {
    feedback_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_to_desc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_from_desc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    slot_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_slot: Option<RoutingSlot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    allowed_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    new_allowed_slots: Option<Vec<RoutingSlot>>,
}

fn is_bumped_feedback(fb: &OrchRoutingFeedback) -> bool {
    fb.actual_base_slot.is_some()
        && fb.actual_slot.is_some()
        && fb.actual_base_slot != fb.actual_slot
}

fn widen_allowed_slots(entry: &WorkTypeEntry, target_slot: RoutingSlot) -> Vec<RoutingSlot> {
    let mut widened = entry.allowed_slots.clone();
    if !widened.contains(&target_slot) {
        widened.push(target_slot);
    }
    if entry.default_slot.ladder() == target_slot.ladder() {
        RoutingSlot::normalize_allowed_slots(entry.default_slot, &widened)
    } else {
        widened
    }
}

fn find_clause_marker(text: &str, marker: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(marker) {
        let idx = offset + rel;
        let boundary_ok = idx == 0
            || text[..idx]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if boundary_ok {
            return Some(idx);
        }
        offset = idx + marker.len();
    }
    None
}

fn join_clause(acc: &mut String, clause: &str) {
    let trimmed = clause.trim();
    if trimmed.is_empty() {
        return;
    }
    if !acc.is_empty() {
        if !acc.ends_with('.') && !acc.ends_with('!') && !acc.ends_with('?') {
            acc.push('.');
        }
        acc.push(' ');
    }
    acc.push_str(trimmed);
}

fn set_description_clause(existing: &str, kind: ClauseKind, snippet: &str) -> String {
    let clean_snippet = snippet.trim();
    let mut markers: Vec<(usize, ClauseKind, usize)> = Vec::new();
    if let Some(pos) = find_clause_marker(existing, "Includes:") {
        markers.push((pos, ClauseKind::Includes, "Includes:".len()));
    }
    if let Some(pos) = find_clause_marker(existing, "Not for:") {
        markers.push((pos, ClauseKind::NotFor, "Not for:".len()));
    }
    markers.sort_by_key(|(pos, _, _)| *pos);

    let base = match markers.first() {
        Some((pos, _, _)) => existing[..*pos].trim(),
        None => existing.trim(),
    };
    let mut includes: Option<String> = None;
    let mut not_for: Option<String> = None;
    for (idx, (pos, mk, len)) in markers.iter().enumerate() {
        let end = markers
            .get(idx + 1)
            .map(|(next_pos, _, _)| *next_pos)
            .unwrap_or(existing.len());
        let val = existing[pos + len..end].trim();
        if !val.is_empty() {
            match mk {
                ClauseKind::Includes => includes = Some(val.to_string()),
                ClauseKind::NotFor => not_for = Some(val.to_string()),
            }
        }
    }

    if !clean_snippet.is_empty() {
        match kind {
            ClauseKind::Includes => includes = Some(clean_snippet.to_string()),
            ClauseKind::NotFor => not_for = Some(clean_snippet.to_string()),
        }
    }

    let mut out = base.to_string();
    if let Some(inc) = includes {
        join_clause(&mut out, &format!("Includes: {inc}"));
    }
    if let Some(nf) = not_for {
        join_clause(&mut out, &format!("Not for: {nf}"));
    }
    out
}

fn parse_feedback_index_proposal(summary: &str) -> Option<FeedbackIndexProposal> {
    for line in summary.lines() {
        if let Some(raw) = line.trim().strip_prefix(INDEX_PROPOSAL_PREFIX) {
            if let Ok(parsed) = serde_json::from_str::<FeedbackIndexProposal>(raw.trim()) {
                return Some(parsed);
            }
        }
    }
    None
}

pub async fn maybe_propose_index_update_from_feedback(
    state: &AppState,
    feedback: &OrchRoutingFeedback,
) -> Option<(String, String)> {
    let settings = state.db.get_settings().unwrap_or_default();
    let overrides = &settings.work_type_index_overrides;

    let actual_wt = feedback
        .actual_work_type
        .as_deref()
        .map(normalize_work_type_slug)
        .filter(|s| !s.is_empty());
    let expected_wt = feedback
        .expected_work_type
        .as_deref()
        .map(normalize_work_type_slug)
        .filter(|s| !s.is_empty());

    let snippet = {
        let from_reason = single_line_clean(&feedback.reason, 140);
        if !from_reason.is_empty() {
            from_reason
        } else {
            let from_title = single_line_clean(&feedback.task_title, 140);
            if !from_title.is_empty() {
                from_title
            } else {
                single_line_clean(&feedback.prompt_snippet, 140)
            }
        }
    };

    let (title, goal, human_summary, proposal) = if let Some(to_wt) =
        expected_wt.as_deref().filter(|wt| actual_wt.as_deref() != Some(*wt))
    {
        let to_entry = lookup_work_type(to_wt, overrides)?;
        let new_to_desc = set_description_clause(&to_entry.description, ClauseKind::Includes, &snippet);
        let from_update = actual_wt
            .as_deref()
            .and_then(|from_wt| lookup_work_type(from_wt, overrides))
            .map(|from_entry| {
                let new_from_desc =
                    set_description_clause(&from_entry.description, ClauseKind::NotFor, &snippet);
                (from_entry, new_from_desc)
            });

        let widened_allowed = feedback
            .expected_slot
            .filter(|s| s.is_worker_slot() && !to_entry.allows_slot(*s))
            .map(|slot| widen_allowed_slots(&to_entry, slot));

        let mut summary_lines = vec![
            format!(
                "Routing correction on \"{}\": prefer `{}` (`{}`).",
                single_line_clean(&feedback.task_title, 100),
                to_entry.slug,
                to_entry.default_slot.as_str()
            ),
            String::new(),
            format!("**`{}`**", to_entry.slug),
            format!("- Old: {}", to_entry.description),
            format!("- New: {new_to_desc}"),
        ];
        if let Some(ref next_allowed) = widened_allowed {
            summary_lines.push(format!(
                "- Old allowed range: {}",
                format_allowed_range(&to_entry.allowed_slots, to_entry.default_slot)
            ));
            summary_lines.push(format!(
                "- New allowed range: {}",
                format_allowed_range(next_allowed, to_entry.default_slot)
            ));
        }
        if let Some((ref from_entry, ref new_from_desc)) = from_update {
            summary_lines.push(String::new());
            summary_lines.push(format!("**`{}`**", from_entry.slug));
            summary_lines.push(format!("- Old: {}", from_entry.description));
            summary_lines.push(format!("- New: {new_from_desc}"));
        }

        let proposal = FeedbackIndexProposal {
            feedback_id: feedback.id.clone(),
            to_slug: Some(to_entry.slug.clone()),
            new_to_desc: Some(new_to_desc),
            from_slug: from_update.as_ref().map(|(e, _)| e.slug.clone()),
            new_from_desc: from_update.map(|(_, d)| d),
            slot_slug: None,
            new_slot: None,
            allowed_slug: widened_allowed.as_ref().map(|_| to_entry.slug.clone()),
            new_allowed_slots: widened_allowed,
        };
        (
            format!("Update Work Type Index: `{}`", to_entry.slug),
            format!(
                "Review proposed Work Type Index update for `{}` from routing correction.",
                to_entry.slug
            ),
            summary_lines.join("\n"),
            proposal,
        )
    } else {
        let slug = expected_wt.or(actual_wt)?;
        let entry = lookup_work_type(&slug, overrides)?;
        let new_slot = feedback.expected_slot.filter(|s| s.is_worker_slot())?;
        if new_slot == entry.default_slot {
            return None;
        }
        if entry.allows_slot(new_slot) {
            if is_bumped_feedback(feedback) {
                return None;
            }
            let history = store::list_routing_feedback(&state.db, Some(500)).unwrap_or_default();
            let matching_unbumped = history
                .iter()
                .filter(|fb| !is_bumped_feedback(fb))
                .filter(|fb| fb.expected_slot == Some(new_slot))
                .filter(|fb| {
                    let fb_wt = fb
                        .expected_work_type
                        .as_deref()
                        .or(fb.actual_work_type.as_deref())
                        .map(normalize_work_type_slug);
                    fb_wt.as_deref() == Some(entry.slug.as_str())
                })
                .count();
            if matching_unbumped < 3 {
                return None;
            }
            let summary_lines = [
                format!(
                    "Routing correction on \"{}\": change `{}` usual slot ({} unbumped corrections for `{}`).",
                    single_line_clean(&feedback.task_title, 100),
                    entry.slug,
                    matching_unbumped,
                    new_slot.as_str()
                ),
                String::new(),
                format!("**`{}`**", entry.slug),
                format!("- Old default slot: `{}`", entry.default_slot.as_str()),
                format!("- New default slot: `{}`", new_slot.as_str()),
            ];
            let proposal = FeedbackIndexProposal {
                feedback_id: feedback.id.clone(),
                to_slug: None,
                new_to_desc: None,
                from_slug: None,
                new_from_desc: None,
                slot_slug: Some(entry.slug.clone()),
                new_slot: Some(new_slot),
                allowed_slug: None,
                new_allowed_slots: None,
            };
            (
                format!(
                    "Update `{}` default slot -> `{}`",
                    entry.slug,
                    new_slot.as_str()
                ),
                format!(
                    "Review proposed default slot change for `{}` ({} -> {}).",
                    entry.slug,
                    entry.default_slot.as_str(),
                    new_slot.as_str()
                ),
                summary_lines.join("\n"),
                proposal,
            )
        } else {
            let next_allowed = widen_allowed_slots(&entry, new_slot);
            let old_range = format_allowed_range(&entry.allowed_slots, entry.default_slot);
            let new_range = format_allowed_range(&next_allowed, entry.default_slot);
            let summary_lines = [
                format!(
                    "Routing correction on \"{}\": widen `{}` allowed slots to include `{}`.",
                    single_line_clean(&feedback.task_title, 100),
                    entry.slug,
                    new_slot.as_str()
                ),
                String::new(),
                format!("**`{}`**", entry.slug),
                format!("- Old allowed range: {old_range}"),
                format!("- New allowed range: {new_range}"),
            ];
            let proposal = FeedbackIndexProposal {
                feedback_id: feedback.id.clone(),
                to_slug: None,
                new_to_desc: None,
                from_slug: None,
                new_from_desc: None,
                slot_slug: None,
                new_slot: None,
                allowed_slug: Some(entry.slug.clone()),
                new_allowed_slots: Some(next_allowed),
            };
            (
                format!(
                    "Widen `{}` allowed slots to include `{}`",
                    entry.slug,
                    new_slot.as_str()
                ),
                format!(
                    "Review proposed allowed slot range widening for `{}` ({old_range} -> {new_range}).",
                    entry.slug
                ),
                summary_lines.join("\n"),
                proposal,
            )
        }
    };

    let proposal_json = serde_json::to_string(&proposal).ok()?;
    let work_key = format!("{EVOLUTION_WORK_KEY_PREFIX}feedback-{}", feedback.id);
    if store::check_work_key_free(&state.db, &work_key, None).is_err() {
        return None;
    }

    let (agent_id, model) = super::bus::resolve_model_for_slot(&state.db, RoutingSlot::Easy);
    let task = store::create_task(
        &state.db,
        CreateOrchTaskParams {
            title: title.clone(),
            goal,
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

    let options = vec![
        OrchDecisionOption {
            id: "apply_index_change".to_string(),
            label: "Apply".to_string(),
            description: Some("Save this update to the Work Type Index.".to_string()),
            recommended: true,
            terminal_command: None,
        },
        OrchDecisionOption {
            id: "edit_index_change".to_string(),
            label: "Edit".to_string(),
            description: Some(
                "Type custom wording in the answer box to apply instead of the proposed text."
                    .to_string(),
            ),
            recommended: false,
            terminal_command: None,
        },
        OrchDecisionOption {
            id: "dismiss".to_string(),
            label: "Dismiss".to_string(),
            description: Some(
                "Keep this correction as an example without changing the Work Type Index."
                    .to_string(),
            ),
            recommended: false,
            terminal_command: None,
        },
    ];

    let summary = format!("{human_summary}\n\n{INDEX_PROPOSAL_PREFIX} {proposal_json}");
    let decision = store::create_decision(
        &state.db,
        CreateOrchDecisionParams {
            task_id: task.id.clone(),
            kind: Some("decision".to_string()),
            title,
            question: "Apply this update to the Work Type Index?".to_string(),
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

    let _ = store::update_routing_feedback_index_status(
        &state.db,
        &feedback.id,
        Some(&decision.id),
        Some("proposed"),
    );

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
            decision: decision.clone(),
            task_title: updated.title.clone(),
            artifacts: Vec::new(),
        },
    );
    Some((decision.id, "proposed".to_string()))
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
        .filter(|entry| nearby.contains(&entry.default_slot))
        .map(|entry| {
            let entry_tokens = tokenize(&format!("{} {}", entry.slug, entry.description));
            let overlap = query_tokens.intersection(&entry_tokens).count();
            let same_slot = usize::from(entry.default_slot == fallback_slot);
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
        terminal_command: None,
    });
    for (idx, neighbor) in neighbors.iter().take(2).enumerate() {
        options.push(OrchDecisionOption {
            id: format!("sharpen:{}", neighbor.slug),
            label: format!("Sharpen `{}` description", neighbor.slug),
            description: Some(format!(
                "Currently ({}): {}",
                neighbor.default_slot.as_str(),
                neighbor.description
            )),
            recommended: idx == 0,
            terminal_command: None,
        });
    }
    options.push(OrchDecisionOption {
        id: "dismiss".to_string(),
        label: "Dismiss (keep one-off)".to_string(),
        description: Some(
            "Do not change the Work Type Index; suppress duplicates for 24h.".to_string(),
        ),
        recommended: false,
        terminal_command: None,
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
        || clean_answer == "apply_index_change"
        || clean_answer == "edit_index_change"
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

    if let Some(proposal) = parse_feedback_index_proposal(&decision.summary) {
        let chosen = resolve_selected_option(decision, option_id, answer)
            .unwrap_or_else(|| "dismiss".to_string());
        let now = Utc::now().to_rfc3339();
        let custom_text = {
            let trimmed = answer.trim();
            if !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("apply_index_change")
                && !trimmed.eq_ignore_ascii_case("edit_index_change")
                && !trimmed.eq_ignore_ascii_case("dismiss")
                && decision
                    .options
                    .iter()
                    .all(|opt| !opt.label.eq_ignore_ascii_case(trimmed))
            {
                Some(trimmed.to_string())
            } else {
                None
            }
        };

        let completion_summary = if chosen == "apply_index_change" || chosen == "edit_index_change" {
            let settings = state.db.get_settings().unwrap_or_default();
            let mut overrides = settings.work_type_index_overrides.clone();
            let mut applied_parts = Vec::new();

            if let Some(to_slug) = proposal.to_slug.as_deref() {
                let next_desc = if chosen == "edit_index_change" {
                    custom_text
                        .clone()
                        .or_else(|| proposal.new_to_desc.clone())
                } else {
                    proposal.new_to_desc.clone()
                };
                if let Some(desc) = next_desc {
                    overrides
                        .description_overrides
                        .insert(to_slug.to_string(), desc);
                    applied_parts.push(format!("`{to_slug}` description"));
                }
            }
            if let (Some(from_slug), Some(from_desc)) =
                (proposal.from_slug.as_deref(), proposal.new_from_desc.as_deref())
            {
                overrides
                    .description_overrides
                    .insert(from_slug.to_string(), from_desc.to_string());
                applied_parts.push(format!("`{from_slug}` description"));
            }
            if let (Some(slot_slug), Some(proposed_slot)) =
                (proposal.slot_slug.as_deref(), proposal.new_slot)
            {
                let next_slot = if chosen == "edit_index_change" {
                    custom_text
                        .as_deref()
                        .and_then(RoutingSlot::parse)
                        .filter(|s| s.is_worker_slot())
                        .unwrap_or(proposed_slot)
                } else {
                    proposed_slot
                };
                overrides
                    .slot_overrides
                    .insert(slot_slug.to_string(), next_slot);
                applied_parts.push(format!("`{slot_slug}` slot -> `{}`", next_slot.as_str()));
            }
            if let (Some(allowed_slug), Some(next_allowed)) = (
                proposal.allowed_slug.as_deref(),
                proposal.new_allowed_slots.as_ref(),
            ) {
                overrides
                    .allowed_overrides
                    .insert(allowed_slug.to_string(), next_allowed.clone());
                let range_label = next_allowed
                    .first()
                    .copied()
                    .map(|first| format_allowed_range(next_allowed, first))
                    .unwrap_or_default();
                applied_parts.push(format!("`{allowed_slug}` allowed slots -> {range_label}"));
            }

            let updated_settings = state.db.patch_settings(PatchSettingsReq {
                work_type_index_overrides: Some(overrides.normalized()),
                ..Default::default()
            })?;
            state
                .events
                .publish(ServerEvent::SettingsUpdated(updated_settings));
            let _ = store::update_routing_feedback_outcome_by_decision(
                &state.db,
                &decision.id,
                "applied",
            );
            format!(
                "Applied Work Type Index update: {}.",
                applied_parts.join(", ")
            )
        } else {
            let _ = store::update_routing_feedback_outcome_by_decision(
                &state.db,
                &decision.id,
                "dismissed",
            );
            "Dismissed Work Type Index update (kept correction as example).".to_string()
        };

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
        return Ok(true);
    }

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
            default_slot: slot,
            allowed_slots: RoutingSlot::default_custom_allowed_slots(slot),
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
