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
    chat.status == "open" && !chat.applied_live && active_side_chat_edits(chat).next().is_some()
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

fn anchor_plan_edit_message_id<'a>(
    chat: &'a OrchPlanSideChat,
    assistant_messages: &HashSet<&'a str>,
    edit: &'a OrchPlanSideChatEdit,
) -> Option<&'a str> {
    if let Some(id) = edit
        .message_id
        .as_deref()
        .filter(|id| assistant_messages.contains(id))
    {
        return Some(id);
    }
    if edit.created_at.is_empty() {
        return None;
    }
    chat.messages
        .iter()
        .find(|m| {
            m.role != "user"
                && !m.created_at.is_empty()
                && m.created_at.as_str() >= edit.created_at.as_str()
        })
        .map(|m| m.id.as_str())
}

pub fn group_edits_by_message(chat: &OrchPlanSideChat) -> SideChatEditGroups<'_> {
    let assistant_messages: HashSet<&str> = chat
        .messages
        .iter()
        .filter(|m| m.role != "user")
        .map(|m| m.id.as_str())
        .collect();
    let mut groups = SideChatEditGroups::default();
    for edit in &chat.edits {
        match anchor_plan_edit_message_id(chat, &assistant_messages, edit) {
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
