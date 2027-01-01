mod annotations;
mod artifacts;
mod decisions;
mod events;
mod messages;
mod plan_replies;
mod remote_runs;
mod routing_feedback;
#[cfg(feature = "desktop")]
mod side_chats;
mod tasks;
mod thread_proposals;

pub use annotations::*;
pub use artifacts::*;
pub use decisions::*;
pub use events::*;
pub use messages::*;
pub use plan_replies::*;
pub use remote_runs::*;
pub use routing_feedback::*;
#[cfg(test)]
pub use roger_db::init_orchestrator_tables;
#[cfg(feature = "desktop")]
pub use side_chats::*;
pub use tasks::*;
pub use thread_proposals::*;

use chrono::{SecondsFormat, Utc};

const MAX_TITLE_CHARS: usize = 200;
pub(crate) const MAX_SUMMARY_CHARS: usize = 8_000;
const MAX_ARTIFACT_CONTENT_CHARS: usize = 512_000;


pub(crate) const PLAN_REPLY_ID_PREFIX: &str = "oprep_";


pub(crate) const PLAN_SIDE_CHAT_ID_PREFIX: &str = "pschat_";


#[cfg(feature = "desktop")]
pub(crate) const ARTIFACT_SIDE_CHAT_ID_PREFIX: &str = "aschat_";


#[cfg(feature = "desktop")]
pub(crate) const STANDALONE_CHAT_ID_PREFIX: &str = "oschat_";


pub(crate) const THREAD_PROPOSAL_ID_PREFIX: &str = "tprop_";


pub fn now_rfc3339() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}


fn opt_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}


fn to_optional_json<T: serde::Serialize>(value: Option<&T>) -> Result<Option<String>, String> {
    value
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())
}

