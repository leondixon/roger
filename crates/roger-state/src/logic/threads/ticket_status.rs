use super::text::contains_word_ci;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TicketStatus {
    Triage,
    Backlog,
    Todo,
    InProgress,
    InReview,
    Done,
    Cancelled,
}

impl TicketStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Triage => "Triage",
            Self::Backlog => "Backlog",
            Self::Todo => "Todo",
            Self::InProgress => "In progress",
            Self::InReview => "In review",
            Self::Done => "Done",
            Self::Cancelled => "Cancelled",
        }
    }

    fn from_linear_type(kind: &str) -> Option<Self> {
        Some(match kind {
            "triage" => Self::Triage,
            "backlog" => Self::Backlog,
            "unstarted" => Self::Todo,
            "started" => Self::InProgress,
            "completed" => Self::Done,
            "canceled" | "duplicate" => Self::Cancelled,
            _ => return None,
        })
    }

    fn from_spelling(key: &str) -> Option<Self> {
        Some(match key {
            "triage" => Self::Triage,
            "backlog" => Self::Backlog,
            "todo" => Self::Todo,
            "inprogress" => Self::InProgress,
            "inreview" => Self::InReview,
            "done" => Self::Done,
            "canceled" | "cancelled" => Self::Cancelled,
            _ => return None,
        })
    }
}

fn name_key(name: &str) -> String {
    name.to_lowercase()
        .replace(|c: char| c.is_whitespace() || c == '_' || c == '-', "")
}

pub fn linear_ticket_status(kind: Option<&str>, name: &str) -> Option<TicketStatus> {
    let key = name_key(name);
    match kind.and_then(TicketStatus::from_linear_type) {
        Some(TicketStatus::InProgress)
            if name.to_lowercase().contains("review") || contains_word_ci(name, "qa") =>
        {
            Some(TicketStatus::InReview)
        }
        Some(status) => Some(status),
        None => TicketStatus::from_spelling(&key).or_else(|| TicketStatus::from_linear_type(&key)),
    }
}

pub fn ticket_status_label(status: Option<TicketStatus>, name: &str) -> &str {
    status.map_or(name, |status| status.label())
}

/// The tracker's own wording, when it says something the shown label does not.
pub fn original_status_name(status: Option<TicketStatus>, name: &str) -> Option<&str> {
    let status = status?;
    let name = name.trim();
    let says_the_same = TicketStatus::from_spelling(&name_key(name)) == Some(status);
    (!name.is_empty() && !says_the_same).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::TicketStatus::*;
    use super::*;

    #[test]
    fn maps_linear_types_and_names() {
        for (kind, name, expected) in [
            (Some("triage"), "Triage", Some(Triage)),
            (Some("backlog"), "Icebox", Some(Backlog)),
            (Some("unstarted"), "Todo", Some(Todo)),
            (Some("unstarted"), "Ready for review", Some(Todo)),
            (Some("started"), "In Progress", Some(InProgress)),
            (Some("started"), "In Review", Some(InReview)),
            (Some("started"), "Ready for QA", Some(InReview)),
            (Some("started"), "Aquaplaning", Some(InProgress)),
            (Some("completed"), "Reviewed", Some(Done)),
            (Some("canceled"), "Canceled", Some(Cancelled)),
            (Some("duplicate"), "Duplicate", Some(Cancelled)),
            (None, "in-progress", Some(InProgress)),
            (None, "Cancelled", Some(Cancelled)),
            (None, "Duplicate", Some(Cancelled)),
            (Some("mystery"), "Done", Some(Done)),
            (Some("constructor"), "Parked", None),
            (None, "", None),
        ] {
            assert_eq!(
                linear_ticket_status(kind, name),
                expected,
                "{kind:?} {name}"
            );
        }
    }

    #[test]
    fn an_unmapped_status_keeps_the_tracker_wording() {
        assert_eq!(ticket_status_label(None, "Parked"), "Parked");
        assert_eq!(
            ticket_status_label(Some(InReview), "Ready for QA"),
            "In review"
        );
    }

    #[test]
    fn the_original_name_is_given_only_when_it_says_something_different() {
        assert_eq!(original_status_name(Some(InProgress), "In Progress"), None);
        assert_eq!(original_status_name(Some(Cancelled), "Canceled"), None);
        assert_eq!(
            original_status_name(Some(Cancelled), "Duplicate"),
            Some("Duplicate")
        );
        assert_eq!(
            original_status_name(Some(InReview), "Ready for QA"),
            Some("Ready for QA")
        );
        assert_eq!(original_status_name(None, "Parked"), None);
    }
}
