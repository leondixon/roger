use super::text::{collapse_spaces, trim, trim_at_word_boundary, utf16_prefix};
use roger_protocol::{Attachment, OrchSuggestedAction, OrchTask, SpawnFollowupTaskBody};
use std::collections::HashMap;

const MAX_TITLE_CHARS: usize = 84;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestedActionKind {
    Plan,
    Research,
    Run,
}

impl SuggestedActionKind {
    pub fn of(action: &OrchSuggestedAction) -> Self {
        match action.kind.as_str() {
            "research" => Self::Research,
            "run" => Self::Run,
            _ => Self::Plan,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Research => "Research",
            Self::Run => "Run",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FollowupMode {
    Focus,
    Send,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FollowupButton {
    pub label: &'static str,
    pub mode: FollowupMode,
    pub tooltip: &'static str,
}

pub fn no_diff_followup_button(has_input: bool, is_sending: bool) -> FollowupButton {
    if is_sending {
        FollowupButton {
            label: "Sending…",
            mode: FollowupMode::Send,
            tooltip: "Sending follow-up to resume this thread",
        }
    } else if has_input {
        FollowupButton {
            label: "Send follow-up",
            mode: FollowupMode::Send,
            tooltip: "Send your follow-up to resume this thread in the background",
        }
    } else {
        FollowupButton {
            label: "Follow up",
            mode: FollowupMode::Focus,
            tooltip: "Run another test or ask a follow-up in this thread",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CardBusy {
    #[default]
    Idle,
    Spawning,
    Other,
}

#[derive(Debug, Clone, Copy)]
pub struct ReadOnlyCard<'a> {
    pub selected_actions: &'a [&'a OrchSuggestedAction],
    pub has_suggested_actions: bool,
    pub has_input: bool,
    pub has_findings: bool,
    pub busy: CardBusy,
    pub mod_key: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrimaryAction {
    pub label: String,
    pub tooltip: String,
    pub enabled: bool,
}

pub fn read_only_primary_action(card: ReadOnlyCard) -> PrimaryAction {
    let (label, tooltip, can_start) = match card.selected_actions {
        [first, _, ..] => {
            let count = card.selected_actions.len();
            let kind = SuggestedActionKind::of(first);
            let mixed = card
                .selected_actions
                .iter()
                .any(|action| SuggestedActionKind::of(action) != kind);
            let label = match kind {
                _ if mixed => format!("Start {count} threads"),
                SuggestedActionKind::Run => format!("Run {count} now"),
                kind => format!("Start {count} {} Threads", kind.label()),
            };
            let tooltip = format!(
                "Start a separate thread for each of the {count} selected items and clear this card to History"
            );
            (label, tooltip, true)
        }
        [only] => match SuggestedActionKind::of(only) {
            SuggestedActionKind::Run => (
                "Run now".to_string(),
                format!(
                    "Run “{}” in its own thread without a plan, and clear this card to History",
                    only.label
                ),
                true,
            ),
            kind => (
                format!("Start {} Thread", kind.label()),
                format!(
                    "Start {} thread: “{}” and clear this card to History",
                    kind.label(),
                    only.label
                ),
                true,
            ),
        },
        [] if card.has_input => (
            "Start Plan Thread".to_string(),
            "Start a new Plan thread with your direction above and clear this card to History"
                .to_string(),
            true,
        ),
        [] if card.has_suggested_actions => (
            "Start thread".to_string(),
            format!(
                "Select items or describe a next step above, or press Done ({}2) to close this card",
                card.mod_key
            ),
            false,
        ),
        [] if card.has_findings => (
            "Start Plan Thread".to_string(),
            "Start a new Plan thread from these findings and clear this card to History".to_string(),
            true,
        ),
        [] => (
            "Start Plan Thread".to_string(),
            format!(
                "Describe a next step above to start a Plan thread, or press Done ({}2) to close this card",
                card.mod_key
            ),
            false,
        ),
    };
    PrimaryAction {
        label: match card.busy {
            CardBusy::Spawning => "Starting…".to_string(),
            CardBusy::Idle | CardBusy::Other => label,
        },
        tooltip,
        enabled: can_start && card.busy == CardBusy::Idle,
    }
}

fn compact_title(raw: &str) -> String {
    let line = collapse_spaces(raw);
    trim_at_word_boundary(&line, MAX_TITLE_CHARS).unwrap_or_else(|| trim(&line).to_string())
}

pub fn source_thread_ref(
    source_task_id: &str,
    source: Option<&OrchTask>,
    prefix_by_project_id: &HashMap<String, String>,
) -> String {
    let short_id = utf16_prefix(source_task_id, 8);
    let Some(source) = source else {
        return short_id.to_string();
    };
    if source.ticket_number != 0 {
        let prefix = source
            .project_id
            .as_ref()
            .and_then(|id| prefix_by_project_id.get(id))
            .filter(|prefix| !prefix.is_empty())
            .map_or("R", String::as_str);
        return format!("{prefix}-{}", source.ticket_number);
    }
    match utf16_prefix(trim(&source.title), 24) {
        "" => short_id.to_string(),
        title => title.to_string(),
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FollowupDraft<'a> {
    pub selected_actions: &'a [&'a OrchSuggestedAction],
    pub input: &'a str,
    pub typed: Option<&'a str>,
    pub attachments: &'a [Attachment],
    pub findings_title: Option<&'a str>,
    pub target_project_id: Option<Option<&'a str>>,
    pub target_node_id: Option<&'a str>,
}

fn strip_kind_prefix(title: &str) -> &str {
    title
        .split_once(':')
        .filter(|(kind, _)| {
            let kind = trim(kind).to_ascii_lowercase();
            matches!(kind.as_str(), "plan" | "audit" | "research")
        })
        .map_or(title, |(_, subject)| subject.trim_start())
}

pub fn build_followup_requests(draft: FollowupDraft) -> Vec<SpawnFollowupTaskBody> {
    let input = trim(draft.input);
    let target = draft
        .target_project_id
        .map(|project| project.map(str::to_string));
    let base = SpawnFollowupTaskBody {
        project_id: target.clone(),
        requested_node_id: draft.target_node_id.map(str::to_string),
        attachments: draft.attachments.to_vec(),
        ..SpawnFollowupTaskBody::default()
    };

    if !draft.selected_actions.is_empty() {
        return draft
            .selected_actions
            .iter()
            .map(|action| {
                let prompt = trim(&action.prompt);
                let own_project = action.project_id.clone().filter(|id| !id.is_empty());
                SpawnFollowupTaskBody {
                    title: Some(action.label.clone()),
                    prompt: match input {
                        "" => prompt.to_string(),
                        input => format!("{prompt}\n\nAdditional direction:\n{input}"),
                    },
                    action_id: Some(action.id.clone()),
                    project_id: target.clone().or_else(|| own_project.map(Some)),
                    sibling_titles: draft
                        .selected_actions
                        .iter()
                        .filter(|other| other.id != action.id)
                        .map(|other| other.label.clone())
                        .collect(),
                    start_in_plan_mode: SuggestedActionKind::of(action)
                        == SuggestedActionKind::Plan,
                    ..base.clone()
                }
            })
            .collect();
    }

    if input.is_empty() && draft.attachments.is_empty() {
        let Some(findings) = draft.findings_title.filter(|title| !title.is_empty()) else {
            return Vec::new();
        };
        return vec![SpawnFollowupTaskBody {
            title: Some(compact_title(&format!(
                "Plan: {}",
                strip_kind_prefix(findings)
            ))),
            prompt: "Create a Stage-1 Plan that acts on the findings below. Use the summary and artifacts from the source thread as the brief.".to_string(),
            start_in_plan_mode: true,
            ..base
        }];
    }

    vec![SpawnFollowupTaskBody {
        title: draft
            .typed
            .map(compact_title)
            .filter(|title| !title.is_empty() && *title != compact_title(input)),
        prompt: match input {
            "" => {
                "Review the attached files in the context of this audit and create a Stage-1 Plan."
            }
            input => input,
        }
        .to_string(),
        start_in_plan_mode: true,
        ..base
    }]
}
