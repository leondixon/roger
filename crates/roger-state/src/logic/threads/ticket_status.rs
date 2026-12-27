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

pub fn original_status_name(status: Option<TicketStatus>, name: &str) -> Option<&str> {
    let status = status?;
    let name = name.trim();
    let says_the_same = TicketStatus::from_spelling(&name_key(name)) == Some(status);
    (!name.is_empty() && !says_the_same).then_some(name)
}
