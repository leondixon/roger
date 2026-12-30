use serde::{Deserialize, Serialize};

pub const MAX_BLOCK_BYTES: usize = 16 * 1024;
pub const MAX_AUTO_RUN_CHARS: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockDelivery {
    Run,
    Paste,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BlockOrigin {
    pub card_id: String,
    pub document: String,
    pub block: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRun {
    pub code: String,
    pub lang: String,
    pub delivery: BlockDelivery,
    pub origin: BlockOrigin,
}

pub fn is_runnable_lang(lang: &str) -> bool {
    matches!(lang.trim(), "bash" | "sh" | "shell")
}

pub fn validate_block(lang: &str, code: &str) -> Result<String, String> {
    if !is_runnable_lang(lang) {
        return Err("Only bash, sh and shell blocks can be run.".to_string());
    }
    let code = code.replace("\r\n", "\n");
    if code.len() > MAX_BLOCK_BYTES {
        return Err("This block is too long to run.".to_string());
    }
    for ch in code.chars() {
        if ch.is_control() && ch != '\n' && ch != '\t' {
            return Err("This block contains control characters.".to_string());
        }
        if matches!(
            ch,
            '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        ) {
            return Err("This block contains text direction override characters.".to_string());
        }
    }
    let first_command = code
        .lines()
        .map(str::trim_start)
        .find(|line| !line.is_empty() && !line.starts_with('#'));
    match first_command {
        None => Err("This block has no command to run.".to_string()),
        Some(line) if line.starts_with("$ ") => {
            Err("This block is a terminal transcript, not a command.".to_string())
        }
        Some(_) => Ok(code.trim_end().to_string()),
    }
}

pub fn delivery_for(code: &str) -> BlockDelivery {
    let code = code.trim_end();
    if code.contains('\n') || code.chars().count() > MAX_AUTO_RUN_CHARS {
        BlockDelivery::Paste
    } else {
        BlockDelivery::Run
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerminalTarget {
    #[default]
    Local,
    Worker {
        node_id: String,
    },
    #[serde(other)]
    Unknown,
}

impl TerminalTarget {
    pub fn key(&self) -> &str {
        match self {
            Self::Local => "local",
            Self::Worker { node_id } => node_id,
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalEndReason {
    Exited,
    EndedByUser,
    Idle,
    LinkLost,
    RogerRestarted,
    Failed,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum TerminalCardStatus {
    #[default]
    Ready,
    Connecting,
    Live {
        terminal_id: String,
    },
    Reconnecting {
        terminal_id: String,
    },
    Ended {
        reason: TerminalEndReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    #[serde(other)]
    Unknown,
}

pub const MAX_TERMINALS_PER_MACHINE: usize = 8;
pub const MAX_TERMINAL_TITLE_CHARS: usize = 60;
pub fn terminal_title_from(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_TERMINAL_TITLE_CHARS {
        return line;
    }
    let short: String = line.chars().take(MAX_TERMINAL_TITLE_CHARS - 1).collect();
    format!("{}…", short.trim_end())
}

pub const USER_TERMINAL_IDLE_SECS: u64 = 8 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCardOrigin {
    #[default]
    Agent,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TerminalCard {
    pub id: String,
    #[serde(default)]
    pub target: TerminalTarget,
    #[serde(default)]
    pub machine_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Box<BlockRun>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default)]
    pub state: TerminalCardStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handed_over_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub origin: TerminalCardOrigin,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<Box<crate::TerminalAction>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_state: Option<crate::ActionState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_terminal_id: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalCardUpdate {
    pub card_id: String,
    #[serde(default)]
    pub card: Option<Box<TerminalCard>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTerminalCardReq {
    pub target: TerminalTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<Box<BlockRun>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_task_id: Option<String>,
    #[serde(default)]
    pub open_in_deck: bool,
    #[serde(default)]
    pub start_immediately: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StartTerminalCardReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalCardCloseOutcome {
    Done,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseTerminalCardReq {
    pub outcome: TerminalCardCloseOutcome,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandOverTerminalEnvReq {
    pub name: String,
    pub value: String,
}

impl std::fmt::Debug for HandOverTerminalEnvReq {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandOverTerminalEnvReq")
            .field("name", &self.name)
            .field("value", &"[REDACTED]")
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameTerminalCardReq {
    pub title: String,
}
