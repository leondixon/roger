use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::*;

fn default_explainer_scope() -> String {
    "plan".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BaseSyncStatus {
    FastForwarded,
    Merged,
    ConflictPrompted,
    DirtyDeferred,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrchEvent {
    TaskCreated {
        task: OrchTask,
    },
    TaskUpdated {
        task: OrchTask,
    },
    TaskProgress {
        task_id: String,
        #[serde(default)]
        activity: String,
        #[serde(default)]
        tool_call: Option<ToolCallRecord>,
        #[serde(default)]
        delta_preview: Option<String>,
    },
    TaskTurnFinished {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        assistant_message: String,
    },
    TaskCompleted {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        summary: String,
        #[serde(default)]
        artifacts: Vec<OrchArtifact>,
    },
    TaskFailed {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        error: String,
    },
    TaskCancelled {
        task_id: String,
        #[serde(default)]
        title: String,
    },
    TaskDeleted {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        merged: bool,
    },
    DecisionRequested {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        artifacts: Vec<OrchArtifact>,
    },
    DecisionUpdated {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
    },
    DecisionResolved {
        decision: OrchDecision,
        #[serde(default)]
        task_title: String,
    },
    ArtifactPublished {
        artifact: OrchArtifact,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        by_roger: bool,
    },
    ArtifactUpdated {
        artifact: OrchArtifact,
        #[serde(default)]
        task_title: String,
        #[serde(default)]
        by_roger: bool,
    },
    PermissionRequested {
        task_id: String,
        #[serde(default)]
        task_title: String,
        permission: PermissionRequestEvent,
    },
    PermissionResolved {
        task_id: String,
        #[serde(default)]
        permission_id: String,
        #[serde(default)]
        outcome: String,
    },
    ApprovalRequested {
        task_id: String,
        #[serde(default)]
        task_title: String,
        approval: ApprovalRequestRecord,
    },
    ApprovalResolved {
        task_id: String,
        approval: ApprovalRequestRecord,
    },
    TaskMergeCompleted {
        task_id: String,
        #[serde(default)]
        title: String,
        merge: OrchTaskMergeResult,
    },
    TaskMergeBlocked {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        error: String,
        #[serde(default)]
        blocker: Option<MergeBlockerInfo>,
    },
    PlanReplyUpdated {
        reply: OrchPlanReply,
    },
    PlanReplyProgress {
        task_id: String,
        decision_id: String,
        reply_id: String,
        #[serde(default)]
        activity: Option<String>,
        #[serde(default)]
        preview: String,
    },
    PlanSideChatUpdated {
        side_chat: OrchPlanSideChat,
    },
    PlanSideChatProgress {
        task_id: String,
        decision_id: String,
        chat_id: String,
        #[serde(default)]
        activity: Option<String>,
        #[serde(default)]
        preview: String,
    },
    ArtifactSideChatUpdated {
        side_chat: OrchArtifactSideChat,
    },
    StandaloneChatUpdated {
        side_chat: Box<OrchStandaloneChat>,
    },
    ThreadProposalUpdated {
        proposal: Box<OrchThreadProposal>,
    },
    PlanExplainerStatus {
        task_id: String,
        decision_id: String,
        #[serde(default = "default_explainer_scope")]
        scope: String,
        #[serde(default)]
        status: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        artifact_id: Option<String>,
    },
    McpSetupUpdated {
        #[serde(flatten)]
        update: McpSetupUpdate,
    },
    WorkerPairCardUpdated {
        #[serde(flatten)]
        update: WorkerPairCardUpdate,
    },
    WorkspaceRepoCardUpdated {
        #[serde(flatten)]
        update: WorkspaceRepoCardUpdate,
    },
    TerminalCardUpdated {
        #[serde(flatten)]
        update: TerminalCardUpdate,
    },
    VaultCardUpdated {
        #[serde(flatten)]
        update: VaultCardUpdate,
    },
    WakeupStatus {
        #[serde(default)]
        text: String,
    },
    TaskTestRunUpdated {
        task_id: String,
        #[serde(default)]
        run: Option<TaskTestRun>,
    },
    ProjectOriginStatus {
        project_id: String,
        #[serde(default)]
        origin_url: Option<String>,
        hub: BaseSyncOutcome,
        #[serde(default)]
        workers: Vec<(String, OriginSync)>,
    },
    RepoCheckoutUpdated {
        repo_id: String,
        node_id: String,
        state: CheckoutState,
    },
    RoutingCorrected {
        feedback: Box<OrchRoutingFeedback>,
        task: Box<OrchTask>,
        #[serde(default)]
        switched: bool,
    },
    ModelChanged {
        task_id: String,
        change: ModelChange,
    },
    TaskSteps {
        task_id: String,
        #[serde(default)]
        steps: Vec<OrchTaskStep>,
    },
    TaskBaseSynced {
        task_id: String,
        base_branch: String,
        base_sha: String,
        status: BaseSyncStatus,
        #[serde(default)]
        conflict_files: Vec<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerEvent {
    #[serde(rename = "chat:user_message")]
    ChatUserMessage(ChatMessage),
    #[serde(rename = "chat:updated")]
    ChatUpdated(Chat),
    #[serde(rename = "chat:stream_snapshot")]
    ChatStreamSnapshot(ActiveStreamSnapshot),
    #[serde(rename = "chat:delta")]
    ChatDelta {
        chat_id: String,
        text: String,
    },
    #[serde(rename = "chat:thought")]
    ChatThought {
        chat_id: String,
        text: String,
    },
    #[serde(rename = "chat:tool_call")]
    ChatToolCall {
        chat_id: String,
        tool_call: ToolCallRecord,
    },
    #[serde(rename = "chat:plan")]
    ChatPlan {
        chat_id: String,
        entries: Vec<PlanEntry>,
    },
    #[serde(rename = "chat:usage")]
    ChatUsage {
        chat_id: String,
        usage: ContextWindowUsage,
    },
    #[serde(rename = "chat:diff")]
    ChatDiff {
        chat_id: String,
        diff: GitDiffResponse,
    },
    #[serde(rename = "chat:done")]
    ChatDone {
        chat_id: String,
        message: Option<ChatMessage>,
    },
    #[serde(rename = "chat:error")]
    ChatError {
        chat_id: String,
        error: String,
    },
    #[serde(rename = "permission:requested")]
    PermissionRequested(PermissionRequestEvent),
    #[serde(rename = "permission:resolved")]
    PermissionResolved {
        id: String,
        chat_id: String,
        outcome: String,
        option_id: Option<String>,
    },
    #[serde(rename = "approval:requested")]
    ApprovalRequested(ApprovalRequestRecord),
    #[serde(rename = "approval:resolved")]
    ApprovalResolved(ApprovalRequestRecord),
    #[serde(rename = "browser:screenshot")]
    BrowserScreenshot(BrowserScreenshot),
    #[serde(rename = "skills:updated")]
    SkillsUpdated {
        agent_id: String,
        workspace_dir: String,
        skills: Vec<SkillInfo>,
    },
    #[serde(rename = "usage:claude_updated")]
    ClaudeUsageUpdated(AntigravityUsageResponse),
    #[serde(rename = "provider_limits:updated")]
    ProviderLimitsUpdated(ProviderLimitsStatus),
    #[serde(rename = "settings:updated")]
    SettingsUpdated(AppSettings),
    #[serde(rename = "terminal:output")]
    TerminalOutput {
        id: String,
        data_b64: String,
    },
    #[serde(rename = "terminal:exit")]
    TerminalExit {
        id: String,
        exit_code: Option<i32>,
    },
    #[serde(rename = "repo_index:updated")]
    RepoIndexUpdated(ProjectRepoIndex),
    #[serde(rename = "slack_thread:updated")]
    SlackThreadUpdated(SlackThread),
    #[serde(rename = "system:compute_updated")]
    SystemComputeUpdated(ComputeSnapshot),
    #[serde(rename = "workers:updated")]
    WorkersUpdated(Vec<WorkerNodeView>),
    #[serde(rename = "hub:transfer_updated")]
    HubTransferUpdated(TransferStatus),
    #[serde(rename = "hub:info_updated")]
    HubInfoUpdated(HubInfo),
    #[serde(rename = "hub:workers_updated")]
    HubWorkersUpdated(HubWorkersResponse),
    #[serde(rename = "hub:update_changed")]
    HubUpdateChanged(HubUpdateStatus),
    #[serde(rename = "devices:updated")]
    DevicesUpdated(Vec<DeviceView>),
    #[serde(rename = "orchestrator:event")]
    OrchestratorEvent(OrchEvent),
    Unknown {
        event_type: String,
        payload: Value,
    },
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WorkersPayload {
    List(Vec<WorkerNodeView>),
    Wrapped(WorkersResponse),
}

impl WorkersPayload {
    fn into_workers(self) -> Vec<WorkerNodeView> {
        match self {
            Self::List(workers) => workers,
            Self::Wrapped(response) => response.workers,
        }
    }
}

impl<'de> Deserialize<'de> for ServerEvent {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawEnvelope {
            #[serde(rename = "type")]
            event_type: String,
            #[serde(default)]
            payload: Value,
        }
        fn decode<T: serde::de::DeserializeOwned, E: serde::de::Error>(
            payload: Value,
        ) -> Result<T, E> {
            serde_json::from_value(payload).map_err(E::custom)
        }
        let RawEnvelope {
            event_type,
            payload,
        } = RawEnvelope::deserialize(deserializer)?;
        Ok(match event_type.as_str() {
            "chat:user_message" => Self::ChatUserMessage(decode(payload)?),
            "chat:updated" => Self::ChatUpdated(decode(payload)?),
            "chat:stream_snapshot" => Self::ChatStreamSnapshot(decode(payload)?),
            "chat:delta" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    text: String,
                }
                let P { chat_id, text } = decode(payload)?;
                Self::ChatDelta { chat_id, text }
            }
            "chat:thought" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    text: String,
                }
                let P { chat_id, text } = decode(payload)?;
                Self::ChatThought { chat_id, text }
            }
            "chat:tool_call" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    tool_call: ToolCallRecord,
                }
                let P { chat_id, tool_call } = decode(payload)?;
                Self::ChatToolCall { chat_id, tool_call }
            }
            "chat:plan" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    entries: Vec<PlanEntry>,
                }
                let P { chat_id, entries } = decode(payload)?;
                Self::ChatPlan { chat_id, entries }
            }
            "chat:usage" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    usage: ContextWindowUsage,
                }
                let P { chat_id, usage } = decode(payload)?;
                Self::ChatUsage { chat_id, usage }
            }
            "chat:diff" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    diff: GitDiffResponse,
                }
                let P { chat_id, diff } = decode(payload)?;
                Self::ChatDiff { chat_id, diff }
            }
            "chat:done" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    message: Option<ChatMessage>,
                }
                let P { chat_id, message } = decode(payload)?;
                Self::ChatDone { chat_id, message }
            }
            "chat:error" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    error: String,
                }
                let P { chat_id, error } = decode(payload)?;
                Self::ChatError { chat_id, error }
            }
            "permission:requested" => Self::PermissionRequested(decode(payload)?),
            "permission:resolved" => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    chat_id: String,
                    outcome: String,
                    option_id: Option<String>,
                }
                let P {
                    id,
                    chat_id,
                    outcome,
                    option_id,
                } = decode(payload)?;
                Self::PermissionResolved {
                    id,
                    chat_id,
                    outcome,
                    option_id,
                }
            }
            "approval:requested" => Self::ApprovalRequested(decode(payload)?),
            "approval:resolved" => Self::ApprovalResolved(decode(payload)?),
            "browser:screenshot" => Self::BrowserScreenshot(decode(payload)?),
            "skills:updated" => {
                #[derive(Deserialize)]
                struct P {
                    agent_id: String,
                    workspace_dir: String,
                    skills: Vec<SkillInfo>,
                }
                let P {
                    agent_id,
                    workspace_dir,
                    skills,
                } = decode(payload)?;
                Self::SkillsUpdated {
                    agent_id,
                    workspace_dir,
                    skills,
                }
            }
            "usage:claude_updated" => Self::ClaudeUsageUpdated(decode(payload)?),
            "provider_limits:updated" => Self::ProviderLimitsUpdated(decode(payload)?),
            "settings:updated" => Self::SettingsUpdated(decode(payload)?),
            "terminal:output" => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    data_b64: String,
                }
                let P { id, data_b64 } = decode(payload)?;
                Self::TerminalOutput { id, data_b64 }
            }
            "terminal:exit" => {
                #[derive(Deserialize)]
                struct P {
                    id: String,
                    exit_code: Option<i32>,
                }
                let P { id, exit_code } = decode(payload)?;
                Self::TerminalExit { id, exit_code }
            }
            "repo_index:updated" => Self::RepoIndexUpdated(decode(payload)?),
            "slack_thread:updated" => Self::SlackThreadUpdated(decode(payload)?),
            "system:compute_updated" => Self::SystemComputeUpdated(decode(payload)?),
            "workers:updated" => {
                Self::WorkersUpdated(decode::<WorkersPayload, D::Error>(payload)?.into_workers())
            }
            "hub:transfer_updated" => Self::HubTransferUpdated(decode(payload)?),
            "hub:info_updated" => Self::HubInfoUpdated(decode(payload)?),
            "hub:workers_updated" => Self::HubWorkersUpdated(decode(payload)?),
            "hub:update_changed" => Self::HubUpdateChanged(decode(payload)?),
            "devices:updated" => {
                Self::DevicesUpdated(decode::<DevicesResponse, D::Error>(payload)?.devices)
            }
            "orchestrator:event" => Self::OrchestratorEvent(decode(payload)?),
            _ => Self::Unknown {
                event_type,
                payload,
            },
        })
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "type", content = "payload")]
pub enum ClientWsMessage {
    #[serde(rename = "ping")]
    Ping,
    #[serde(rename = "permission:respond")]
    PermissionRespond {
        id: String,
        #[serde(flatten)]
        decision: PermissionDecisionReq,
    },
    #[serde(rename = "approval:respond")]
    ApprovalRespond {
        id: String,
        #[serde(flatten)]
        decision: ApprovalDecisionReq,
    },
    #[serde(rename = "terminal:input")]
    TerminalInput { id: String, data: String },
    #[serde(rename = "terminal:resize")]
    TerminalResize { id: String, cols: u16, rows: u16 },
}
