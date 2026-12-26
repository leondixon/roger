use super::text::{collapse_and_trim, ellipsize, is_blank, non_empty, trim};
use roger_protocol::{OrchDecisionQuestion, OrchPlanQuote, OrchPlanSideChat, OrchPlanSideChatEdit};
use std::collections::{HashMap, HashSet};

pub const SIDE_CHAT_TITLE_MAX: usize = 28;

fn sort_key(chat: &OrchPlanSideChat) -> (i64, &str) {
    (chat.position, &chat.created_at)
}

pub fn side_chats_for_decision<'a>(
    chats: &'a [OrchPlanSideChat],
    decision_id: &str,
) -> Vec<&'a OrchPlanSideChat> {
    let mut tabs: Vec<_> = chats
        .iter()
        .filter(|chat| chat.decision_id == decision_id && chat.status != "discarded")
        .collect();
    tabs.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
    tabs
}

pub fn upsert_plan_side_chat(chats: &mut Vec<OrchPlanSideChat>, incoming: OrchPlanSideChat) {
    match chats.iter_mut().find(|chat| chat.id == incoming.id) {
        Some(chat) => *chat = incoming,
        None => chats.push(incoming),
    }
    chats.sort_by(|a, b| sort_key(a).cmp(&sort_key(b)));
}

pub fn active_side_chat_edits(
    chat: &OrchPlanSideChat,
) -> impl Iterator<Item = &OrchPlanSideChatEdit> {
    chat.edits.iter().filter(|edit| !edit.undone)
}

pub fn active_edit_count(chat: &OrchPlanSideChat) -> usize {
    active_side_chat_edits(chat).count()
}

pub fn has_unmerged_edits(chat: &OrchPlanSideChat) -> bool {
    chat.status == "open" && active_side_chat_edits(chat).next().is_some()
}

pub fn unmerged_side_chats_for_decision<'a>(
    chats: &'a [OrchPlanSideChat],
    decision_id: &str,
) -> Vec<&'a OrchPlanSideChat> {
    let mut tabs = side_chats_for_decision(chats, decision_id);
    tabs.retain(|chat| has_unmerged_edits(chat));
    tabs
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectivePlan<'a> {
    pub markdown: &'a str,
    pub questions: &'a [OrchDecisionQuestion],
    pub is_branch_preview: bool,
    pub active_edit_count: usize,
}

/// The plan to draw: the open side chat's draft, or the canonical plan while no side chat is shown
/// (`side_chat` is `None`), it is closed, or `viewing_base_plan` is on.
pub fn resolve_effective_plan<'a>(
    markdown: &'a str,
    questions: &'a [OrchDecisionQuestion],
    side_chat: Option<&'a OrchPlanSideChat>,
    side_chat_open: bool,
    viewing_base_plan: bool,
) -> EffectivePlan<'a> {
    let active_edit_count = side_chat.map_or(0, active_edit_count);
    let branch =
        side_chat.filter(|chat| side_chat_open && !viewing_base_plan && chat.status == "open");
    let draft_markdown = branch.and_then(|chat| chat.draft_spec_markdown.as_deref());
    let draft_questions = branch.and_then(|chat| chat.draft_questions.as_deref());
    EffectivePlan {
        markdown: draft_markdown.unwrap_or(markdown),
        questions: draft_questions.unwrap_or(questions),
        is_branch_preview: branch.is_some()
            && (active_edit_count > 0 || draft_markdown.is_some() || draft_questions.is_some()),
        active_edit_count,
    }
}

pub fn derive_side_chat_tab_title(text: &str, max_len: usize) -> String {
    let normalized = collapse_and_trim(text);
    if normalized.is_empty() {
        return "Side chat".to_string();
    }
    ellipsize(&normalized, max_len)
}

pub fn next_side_chat_after_discard<'a>(
    chats: &'a [OrchPlanSideChat],
    decision_id: &str,
    discarded_id: &str,
) -> Option<&'a str> {
    side_chats_for_decision(chats, decision_id)
        .into_iter()
        .rev()
        .map(|chat| chat.id.as_str())
        .find(|id| *id != discarded_id)
}

#[derive(Debug, Default, PartialEq)]
pub struct SideChatEditGroups<'a> {
    pub by_message_id: HashMap<&'a str, Vec<&'a OrchPlanSideChatEdit>>,
    pub unlinked: Vec<&'a OrchPlanSideChatEdit>,
}

pub fn group_edits_by_message(chat: &OrchPlanSideChat) -> SideChatEditGroups<'_> {
    let messages: HashSet<&str> = chat.messages.iter().map(|m| m.id.as_str()).collect();
    let mut groups = SideChatEditGroups::default();
    for edit in &chat.edits {
        match edit
            .message_id
            .as_deref()
            .filter(|id| messages.contains(id))
        {
            Some(id) => groups.by_message_id.entry(id).or_default().push(edit),
            None => groups.unlinked.push(edit),
        }
    }
    groups
}

pub fn side_chat_highlight_quote(chat: &OrchPlanSideChat) -> Option<OrchPlanQuote> {
    (!is_blank(&chat.highlight_text)).then(|| OrchPlanQuote {
        label: derive_side_chat_tab_title(&chat.highlight_text, SIDE_CHAT_TITLE_MAX),
        text: chat.highlight_text.clone(),
        section_heading: chat.section_heading.clone(),
    })
}

pub fn first_edit_section_heading<'a>(
    edit: &'a OrchPlanSideChatEdit,
    chat: Option<&'a OrchPlanSideChat>,
) -> Option<&'a str> {
    edit.spec_edits
        .iter()
        .find_map(|spec| non_empty(spec.section_heading.as_deref().map(trim)))
        .or_else(|| chat?.section_heading.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use roger_protocol::{OrchDecisionChatMessage, OrchPlanEdit};

    fn edit(id: &str) -> OrchPlanSideChatEdit {
        OrchPlanSideChatEdit {
            id: id.to_string(),
            spec_edits: vec![OrchPlanEdit {
                section_heading: Some("Retries".to_string()),
                before: "old".to_string(),
                after: "new".to_string(),
            }],
            message_id: Some("msg-a1".to_string()),
            ..OrchPlanSideChatEdit::default()
        }
    }

    fn side_chat(id: &str, position: i64) -> OrchPlanSideChat {
        OrchPlanSideChat {
            id: id.to_string(),
            decision_id: "dec-1".to_string(),
            title: "Retry logic".to_string(),
            highlight_text: "Retry up to 3 times with backoff".to_string(),
            section_heading: Some("Retries".to_string()),
            status: "open".to_string(),
            position,
            created_at: "2026-12-24T15:00:00Z".to_string(),
            ..OrchPlanSideChat::default()
        }
    }

    fn questions(prompt: &str) -> Vec<OrchDecisionQuestion> {
        vec![OrchDecisionQuestion {
            id: "q1".to_string(),
            prompt: prompt.to_string(),
            ..OrchDecisionQuestion::default()
        }]
    }

    fn ids(chats: Vec<&OrchPlanSideChat>) -> Vec<&str> {
        chats.into_iter().map(|chat| chat.id.as_str()).collect()
    }

    #[test]
    fn filters_discarded_tabs_and_orders_by_position() {
        let mut discarded = side_chat("sc-discarded", 1);
        discarded.status = "discarded".to_string();
        let mut other = side_chat("sc-other", 0);
        other.decision_id = "dec-2".to_string();
        let chats = [side_chat("sc-2", 2), discarded, other, side_chat("sc-0", 0)];
        assert_eq!(
            ids(side_chats_for_decision(&chats, "dec-1")),
            ["sc-0", "sc-2"]
        );
    }

    #[test]
    fn upsert_keeps_position_order() {
        let mut chats = vec![side_chat("sc-1", 1)];
        upsert_plan_side_chat(&mut chats, side_chat("sc-0", 0));
        assert_eq!(ids(chats.iter().collect()), ["sc-0", "sc-1"]);

        let mut updated = side_chat("sc-1", 1);
        updated.title = "Updated".to_string();
        upsert_plan_side_chat(&mut chats, updated);
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[1].title, "Updated");
    }

    #[test]
    fn counts_active_edits_and_finds_unmerged_open_tabs() {
        let mut open = side_chat("sc-open", 0);
        open.edits = vec![edit("e1"), edit("e2")];
        open.edits[1].undone = true;
        let mut merged = side_chat("sc-merged", 0);
        merged.status = "merged".to_string();
        merged.edits = vec![edit("e3")];

        assert_eq!(active_edit_count(&open), 1);
        assert!(has_unmerged_edits(&open));
        assert!(!has_unmerged_edits(&merged));
        assert_eq!(
            ids(unmerged_side_chats_for_decision(&[open, merged], "dec-1")),
            ["sc-open"]
        );
    }

    #[test]
    fn resolves_the_branch_the_base_view_and_a_merged_tab() {
        let base = questions("Which backoff?");
        let draft = questions("Which backoff with jitter?");
        let mut chat = side_chat("sc-1", 0);
        chat.draft_spec_markdown = Some("# Draft plan".to_string());
        chat.draft_questions = Some(draft.clone());
        chat.edits = vec![edit("e1")];

        let branch = resolve_effective_plan("# Base plan", &base, Some(&chat), true, false);
        assert_eq!(
            branch,
            EffectivePlan {
                markdown: "# Draft plan",
                questions: &draft,
                is_branch_preview: true,
                active_edit_count: 1,
            }
        );

        let canonical = EffectivePlan {
            markdown: "# Base plan",
            questions: &base,
            is_branch_preview: false,
            active_edit_count: 1,
        };
        assert_eq!(
            resolve_effective_plan("# Base plan", &base, Some(&chat), true, true),
            canonical
        );
        assert_eq!(
            resolve_effective_plan("# Base plan", &base, Some(&chat), false, false),
            canonical
        );

        chat.status = "merged".to_string();
        assert_eq!(
            resolve_effective_plan("# Base plan", &base, Some(&chat), true, false),
            canonical
        );
    }

    #[test]
    fn derives_truncated_tab_titles() {
        assert_eq!(derive_side_chat_tab_title("   ", 28), "Side chat");
        assert_eq!(
            derive_side_chat_tab_title("Retry  with\nbackoff", 28),
            "Retry with backoff"
        );
        assert_eq!(
            derive_side_chat_tab_title("A very long selected passage from the plan document", 16),
            "A very long sel…"
        );
    }

    #[test]
    fn picks_a_tab_after_discard() {
        let chats = [side_chat("sc-1", 0), side_chat("sc-2", 1)];
        assert_eq!(
            next_side_chat_after_discard(&chats, "dec-1", "sc-2"),
            Some("sc-1")
        );
        assert_eq!(
            next_side_chat_after_discard(&chats[..1], "dec-1", "sc-1"),
            None
        );
    }

    #[test]
    fn groups_edits_by_message() {
        let mut chat = side_chat("sc-1", 0);
        chat.messages = vec![OrchDecisionChatMessage {
            id: "msg-a1".to_string(),
            ..OrchDecisionChatMessage::default()
        }];
        chat.edits = vec![edit("e1"), edit("e2")];
        chat.edits[1].message_id = None;

        let groups = group_edits_by_message(&chat);
        assert_eq!(groups.by_message_id["msg-a1"], [&chat.edits[0]]);
        assert_eq!(groups.unlinked, [&chat.edits[1]]);
    }

    #[test]
    fn builds_the_highlight_quote_and_edit_heading() {
        let chat = side_chat("sc-1", 0);
        assert_eq!(
            side_chat_highlight_quote(&chat),
            Some(OrchPlanQuote {
                label: "Retry up to 3 times with ba…".to_string(),
                text: "Retry up to 3 times with backoff".to_string(),
                section_heading: Some("Retries".to_string()),
            })
        );
        let mut change = edit("e1");
        change.spec_edits[0].section_heading = Some("Timeouts".to_string());
        assert_eq!(
            first_edit_section_heading(&change, Some(&chat)),
            Some("Timeouts")
        );
        change.spec_edits.clear();
        assert_eq!(
            first_edit_section_heading(&change, Some(&chat)),
            Some("Retries")
        );
    }
}
