use roger_protocol::{LinearIssueRef, LinearIssueScope, TicketBatchSpawnItem};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum LinearAction {
    Refresh,
    SetScope(LinearIssueScope),
    ToggleFilter {
        facet: LinearFacet,
        reference: LinearIssueRef,
    },
    ClearFilters,
    ToggleReady,
    SetGroupExpanded {
        key: String,
        expanded: bool,
    },
    SetPaneCollapsed(bool),
    Search(String),
    OpenIssue(String),
    Start(String),
    OpenThread(String),
    OpenWave,
    RefreshWave,
    CloseWave,
    ToggleTicket(String),
    ToggleExtraThread(String),
    ToggleSerializeRelated,
    ToggleWaveSection(WaveSection),
    // why: the view sends the list, so what starts is what was on screen.
    QueueWave {
        items: Vec<TicketBatchSpawnItem>,
        serialize_related: bool,
    },
    /// The issues and threads on screen, whose statuses are kept fresh.
    WatchStatuses(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinearFacet {
    Projects,
    Initiatives,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaveSection {
    Blocked,
    Held,
}
