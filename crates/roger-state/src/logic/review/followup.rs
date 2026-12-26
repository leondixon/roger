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

/// Follow up button of a card with no diff: focuses the composer when empty, sends once typed.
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
    /// Another action on the card, or an upload, is in flight.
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

/// Primary button of a read-only card: one thread per ticked next step, one from the typed
/// direction, or one from the card's findings when it offers no next steps.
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

/// Ticket id of a source thread, or a short title when it has no number.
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
    /// Full direction, including any quoted text.
    pub input: &'a str,
    /// What the user typed, without quotes. Becomes the title when it differs from `input`.
    pub typed: Option<&'a str>,
    pub attachments: &'a [Attachment],
    /// Title of the source card, to start from its findings when nothing else is given.
    pub findings_title: Option<&'a str>,
    /// Outer `None` keeps each action's own project; inner `None` means no repository.
    pub target_project_id: Option<Option<&'a str>>,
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

/// One request per ticked next step, or a single one from the typed direction or the findings.
/// Empty when there is nothing to start.
pub fn build_followup_requests(draft: FollowupDraft) -> Vec<SpawnFollowupTaskBody> {
    let input = trim(draft.input);
    let target = draft
        .target_project_id
        .map(|project| project.map(str::to_string));
    let base = SpawnFollowupTaskBody {
        project_id: target.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: &str, label: &str, prompt: &str, kind: &str) -> OrchSuggestedAction {
        OrchSuggestedAction {
            id: id.into(),
            label: label.into(),
            prompt: prompt.into(),
            kind: kind.into(),
            ..OrchSuggestedAction::default()
        }
    }

    fn contrast() -> OrchSuggestedAction {
        action(
            "act_contrast",
            "Raise Orchestrator contrast tokens",
            "Create a plan to improve Orchestrator text contrast and focus rings.",
            "plan",
        )
    }

    fn mobile() -> OrchSuggestedAction {
        action(
            "act_mobile",
            "Audit narrow viewport layout",
            "Audit how the Orchestrator deck behaves on narrow viewports.",
            "research",
        )
    }

    fn push() -> OrchSuggestedAction {
        action(
            "act_push",
            "Push main to GitHub now",
            "Push local main to origin/main.",
            "run",
        )
    }

    fn screenshot() -> Attachment {
        Attachment {
            id: "att_1".into(),
            filename: "screenshot.png".into(),
            is_image: true,
            ..Attachment::default()
        }
    }

    const CARD: ReadOnlyCard = ReadOnlyCard {
        selected_actions: &[],
        has_suggested_actions: true,
        has_input: false,
        has_findings: true,
        busy: CardBusy::Idle,
        mod_key: "⌘",
    };

    fn primary(card: ReadOnlyCard) -> (String, bool) {
        let action = read_only_primary_action(card);
        (action.label, action.enabled)
    }

    fn started(label: &str) -> (String, bool) {
        (label.to_string(), true)
    }

    fn blocked(label: &str) -> (String, bool) {
        (label.to_string(), false)
    }

    #[test]
    fn primary_label_follows_how_many_items_are_ticked() {
        let (plan, research) = (contrast(), mobile());
        let both = [&plan, &research];
        assert_eq!(primary(CARD), blocked("Start thread"));
        assert!(read_only_primary_action(CARD)
            .tooltip
            .contains("press Done (⌘2)"));
        assert_eq!(
            primary(ReadOnlyCard {
                has_input: true,
                ..CARD
            }),
            started("Start Plan Thread")
        );
        assert_eq!(
            primary(ReadOnlyCard {
                selected_actions: &both[..1],
                ..CARD
            }),
            started("Start Plan Thread")
        );
        assert_eq!(
            primary(ReadOnlyCard {
                selected_actions: &both[1..],
                ..CARD
            }),
            started("Start Research Thread")
        );
        let ticked = ReadOnlyCard {
            selected_actions: &both,
            ..CARD
        };
        assert_eq!(primary(ticked), started("Start 2 threads"));
        assert_eq!(
            primary(ReadOnlyCard {
                busy: CardBusy::Spawning,
                ..ticked
            }),
            blocked("Starting…")
        );
        assert_eq!(
            primary(ReadOnlyCard {
                busy: CardBusy::Other,
                ..ticked
            }),
            blocked("Start 2 threads")
        );
    }

    #[test]
    fn a_card_without_next_steps_starts_from_its_findings() {
        let card = ReadOnlyCard {
            has_suggested_actions: false,
            ..CARD
        };
        assert_eq!(primary(card), started("Start Plan Thread"));
        for busy in [CardBusy::Spawning, CardBusy::Other] {
            assert!(!primary(ReadOnlyCard { busy, ..card }).1);
        }
        assert_eq!(
            primary(ReadOnlyCard {
                has_findings: false,
                ..card
            }),
            blocked("Start Plan Thread")
        );
    }

    #[test]
    fn button_and_thread_follow_the_kind_of_the_ticked_items() {
        let (plan, research, run) = (contrast(), mobile(), push());
        let label = |selected: &[&OrchSuggestedAction]| {
            primary(ReadOnlyCard {
                selected_actions: selected,
                ..CARD
            })
            .0
        };
        assert_eq!(
            [&plan, &research, &run, &OrchSuggestedAction::default()]
                .map(|a| SuggestedActionKind::of(a).label()),
            ["Plan", "Research", "Run", "Plan"]
        );
        assert_eq!(label(&[&run]), "Run now");
        assert_eq!(label(&[&run, &run]), "Run 2 now");
        assert_eq!(label(&[&plan, &plan]), "Start 2 Plan Threads");
        assert_eq!(label(&[&run, &plan]), "Start 2 threads");

        let requests = build_followup_requests(FollowupDraft {
            selected_actions: &[&run],
            ..FollowupDraft::default()
        });
        assert_eq!(requests[0].action_id.as_deref(), Some("act_push"));
        assert!(!requests[0].start_in_plan_mode);
    }

    #[test]
    fn an_empty_input_starts_one_plan_thread_from_the_findings() {
        let from_findings = |input| {
            build_followup_requests(FollowupDraft {
                input,
                typed: Some(input),
                findings_title: Some("Audit: Footer contrast"),
                ..FollowupDraft::default()
            })
        };
        let requests = from_findings("  ");
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].title.as_deref(), Some("Plan: Footer contrast"));
        assert!(requests[0].start_in_plan_mode);
        assert!(requests[0].prompt.contains("findings"));

        assert_eq!(
            from_findings("Only fix the buttons"),
            [SpawnFollowupTaskBody {
                prompt: "Only fix the buttons".into(),
                start_in_plan_mode: true,
                ..SpawnFollowupTaskBody::default()
            }]
        );
    }

    #[test]
    fn ticked_items_each_get_a_prompt_the_shared_direction_and_siblings() {
        let actions = [contrast(), mobile()];
        let requests = build_followup_requests(FollowupDraft {
            selected_actions: &[&actions[0], &actions[1]],
            input: "Keep it small.",
            attachments: &[screenshot()],
            ..FollowupDraft::default()
        });
        assert_eq!(requests.len(), 2);
        for (i, request) in requests.iter().enumerate() {
            assert_eq!(request.action_id.as_ref(), Some(&actions[i].id));
            assert_eq!(request.start_in_plan_mode, i == 0);
            assert_eq!(request.sibling_titles, [actions[1 - i].label.clone()]);
            assert_eq!(
                request.prompt,
                format!(
                    "{}\n\nAdditional direction:\nKeep it small.",
                    actions[i].prompt
                )
            );
            assert_eq!(request.attachments, [screenshot()]);
        }
    }

    #[test]
    fn requests_cover_actions_typed_direction_quotes_and_attachments() {
        let plan = contrast();
        assert_eq!(
            build_followup_requests(FollowupDraft {
                selected_actions: &[&plan],
                ..FollowupDraft::default()
            }),
            [SpawnFollowupTaskBody {
                title: Some(plan.label.clone()),
                prompt: plan.prompt.clone(),
                action_id: Some("act_contrast".into()),
                start_in_plan_mode: true,
                ..SpawnFollowupTaskBody::default()
            }]
        );
        assert!(build_followup_requests(FollowupDraft {
            input: "   ",
            ..FollowupDraft::default()
        })
        .is_empty());

        let quoted = "Regarding Accessibility Audit:\n> Contrast is low\n\nFix footer contrast";
        assert_eq!(
            build_followup_requests(FollowupDraft {
                input: quoted,
                typed: Some("Fix footer contrast"),
                ..FollowupDraft::default()
            }),
            [SpawnFollowupTaskBody {
                title: Some("Fix footer contrast".into()),
                prompt: quoted.into(),
                start_in_plan_mode: true,
                ..SpawnFollowupTaskBody::default()
            }]
        );

        let attached = build_followup_requests(FollowupDraft {
            attachments: &[screenshot()],
            ..FollowupDraft::default()
        });
        assert!(attached[0].start_in_plan_mode);
        assert_eq!(attached[0].attachments, [screenshot()]);
        assert!(attached[0].prompt.contains("attached files"));
    }

    #[test]
    fn target_project_overrides_the_action_project() {
        let cross_repo = OrchSuggestedAction {
            project_id: Some("proj_web".into()),
            ..action("act_cross", "Implement in web app", "Build it.", "plan")
        };
        let plan = contrast();
        let project = |draft| build_followup_requests(draft)[0].project_id.clone();
        let ticked = FollowupDraft {
            selected_actions: &[&cross_repo],
            ..FollowupDraft::default()
        };
        let api = Some(Some("proj_api".to_string()));
        assert_eq!(project(ticked), Some(Some("proj_web".into())));
        assert_eq!(
            project(FollowupDraft {
                target_project_id: Some(Some("proj_api")),
                ..ticked
            }),
            api
        );
        assert_eq!(
            project(FollowupDraft {
                target_project_id: Some(None),
                ..ticked
            }),
            Some(None)
        );
        assert_eq!(
            project(FollowupDraft {
                input: "Follow up in repo",
                target_project_id: Some(Some("proj_api")),
                ..FollowupDraft::default()
            }),
            api
        );
        assert_eq!(
            project(FollowupDraft {
                findings_title: Some("Research: Auth flow"),
                target_project_id: Some(Some("proj_api")),
                ..FollowupDraft::default()
            }),
            api
        );
        assert_eq!(
            project(FollowupDraft {
                selected_actions: &[&plan],
                ..FollowupDraft::default()
            }),
            None
        );
    }

    #[test]
    fn source_refs_use_ticket_ids_then_titles() {
        let prefixes = HashMap::from([("proj_web".to_string(), "WEB".to_string())]);
        let task = |ticket_number, project_id: Option<&str>, title: &str| OrchTask {
            ticket_number,
            project_id: project_id.map(str::to_string),
            title: title.into(),
            ..OrchTask::default()
        };
        let source_ref = |id, task: Option<&OrchTask>| source_thread_ref(id, task, &prefixes);
        let research = task(244, None, "Auth research");
        let web = task(12, Some("proj_web"), "Login fix");
        let unnumbered = task(0, None, "Untitled thread");
        assert_eq!(source_ref("t_research", Some(&research)), "R-244");
        assert_eq!(source_ref("t_web", Some(&web)), "WEB-12");
        assert_eq!(source_ref("t_no_num", Some(&unnumbered)), "Untitled thread");
        assert_eq!(source_ref("missing_task_id", None), "missing_");
    }

    #[test]
    fn no_diff_followup_focuses_when_empty_and_sends_when_typed() {
        let button = |has_input, sending| {
            let button = no_diff_followup_button(has_input, sending);
            (button.label, button.mode, button.tooltip)
        };
        assert_eq!(
            button(false, false),
            (
                "Follow up",
                FollowupMode::Focus,
                "Run another test or ask a follow-up in this thread"
            )
        );
        assert_eq!(
            button(true, false),
            (
                "Send follow-up",
                FollowupMode::Send,
                "Send your follow-up to resume this thread in the background"
            )
        );
        assert_eq!(
            button(true, true),
            (
                "Sending…",
                FollowupMode::Send,
                "Sending follow-up to resume this thread"
            )
        );
    }
}
