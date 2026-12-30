use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolId {
    Git,
    Node,
    ClaudeCode,
    GithubCli,
    Rust,
    CargoNextest,
    #[serde(other)]
    Unknown,
}

impl ToolId {
    pub const ALL: [ToolId; 6] = [
        Self::Git,
        Self::Node,
        Self::ClaudeCode,
        Self::GithubCli,
        Self::Rust,
        Self::CargoNextest,
    ];

    pub fn slug(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Node => "node",
            Self::ClaudeCode => "claude-code",
            Self::GithubCli => "github-cli",
            Self::Rust => "rust",
            Self::CargoNextest => "cargo-nextest",
            Self::Unknown => "unknown",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Git => "Git",
            Self::Node => "Node.js",
            Self::ClaudeCode => "Claude Code",
            Self::GithubCli => "GitHub CLI",
            Self::Rust => "Rust",
            Self::CargoNextest => "cargo nextest",
            Self::Unknown => "this tool",
        }
    }

    pub fn parse(slug: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tool| tool.slug() == slug)
    }

    pub fn can_sign_in(self) -> bool {
        matches!(self, Self::ClaudeCode | Self::GithubCli)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissingTool {
    pub tool: ToolId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    #[serde(default)]
    pub machine: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AfterInstall {
    RunMergeAgain { task_id: String },
    RetryThread { task_id: String },
}

impl AfterInstall {
    pub fn task_id(&self) -> &str {
        match self {
            Self::RunMergeAgain { task_id } | Self::RetryThread { task_id } => task_id,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInstall {
    pub tools: Vec<ToolId>,
    #[serde(default)]
    pub sign_in: bool,
}

impl ToolInstall {
    pub fn plan(tool: ToolId, req: &InstallToolReq) -> Self {
        let retries_agent = matches!(req.then, Some(AfterInstall::RetryThread { .. }));
        // why: Claude Code runs on Node.js, so a thread needs both before it can start.
        let needs_both = retries_agent && matches!(tool, ToolId::Node | ToolId::ClaudeCode);
        let tools = if needs_both && !req.sign_in_only {
            vec![ToolId::Node, ToolId::ClaudeCode]
        } else {
            vec![tool]
        };
        Self {
            sign_in: tools.iter().any(|tool| tool.can_sign_in()),
            tools,
        }
    }

    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["tools".to_string(), "install".to_string()];
        args.extend(self.tools.iter().map(|tool| tool.slug().to_string()));
        if self.sign_in {
            args.push("--sign-in".to_string());
        }
        args
    }

    pub fn command_text(&self) -> String {
        format!("roger-backend {}", self.args().join(" "))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TerminalAction {
    Command,
    InstallTool {
        tool: ToolId,
        install: ToolInstall,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        then: Vec<AfterInstall>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ActionState {
    Running,
    MayNeedInput,
    NeedsPassword,
    Succeeded,
    Failed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
}

impl ActionState {
    pub fn is_running(self) -> bool {
        matches!(
            self,
            Self::Running | Self::MayNeedInput | Self::NeedsPassword
        )
    }

    pub fn from_exit(exit_code: Option<i32>) -> Self {
        match exit_code {
            Some(0) => Self::Succeeded,
            exit_code => Self::Failed { exit_code },
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallToolReq {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<AfterInstall>,
    #[serde(default)]
    pub sign_in_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cols: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolFix {
    pub tool: ToolId,
    pub sign_in_only: bool,
}

pub const OPEN_SETUP_SUFFIX: &str = "Open setup to fix it.";

pub fn tool_fix_for_error(error: &str) -> Option<ToolFix> {
    let error = error.trim();
    let fix = |tool, sign_in_only| {
        Some(ToolFix {
            tool,
            sign_in_only,
        })
    };
    if error.starts_with("GitHub CLI (gh) is not installed") {
        return fix(ToolId::GithubCli, false);
    }
    if !error.ends_with(OPEN_SETUP_SUFFIX) {
        return None;
    }
    if error.contains("Claude Code isn't installed.") {
        fix(ToolId::ClaudeCode, false)
    } else if error.contains("Claude Code needs Node.js to run.") {
        fix(ToolId::Node, false)
    } else if error.contains("Claude Code is signed out.") {
        fix(ToolId::ClaudeCode, true)
    } else {
        None
    }
}
