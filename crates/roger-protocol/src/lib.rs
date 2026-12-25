use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrchTaskStatus {
    #[default]
    Queued,
    Running,
    Paused,
    NeedsDecision,
    NeedsApproval,
    Testing,
    ReadyToShip,
    Shipping,
    Completed,
    Failed,
    Cancelled,
}

impl OrchTaskStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::Paused => "Paused",
            Self::NeedsDecision => "Needs decision",
            Self::NeedsApproval => "Needs approval",
            Self::Testing => "Testing",
            Self::ReadyToShip => "Ready to ship",
            Self::Shipping => "Shipping",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Cancelled => "Cancelled",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Testing | Self::Shipping
        )
    }

    pub fn needs_attention(self) -> bool {
        matches!(
            self,
            Self::NeedsDecision | Self::NeedsApproval | Self::ReadyToShip | Self::Failed
        )
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyMode {
    #[default]
    Off,
    Full,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Chat {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub agent_id: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChatMessage {
    pub id: String,
    #[serde(default)]
    pub chat_id: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchTaskBlocker {
    pub task_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchSuggestedAction {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    pub prompt: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub work_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchTask {
    pub id: String,
    #[serde(default)]
    pub ticket_number: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub status: OrchTaskStatus,
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    #[serde(default)]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub agent_id: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub work_key: Option<String>,
    #[serde(default)]
    pub latest_summary: String,
    #[serde(default)]
    pub current_activity: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub suggested_actions: Vec<OrchSuggestedAction>,
    #[serde(default)]
    pub merge_queued: bool,
    #[serde(default)]
    pub merge_in_progress: bool,
    #[serde(default)]
    pub merged_at: Option<String>,
    #[serde(default)]
    pub acknowledged_at: Option<String>,
    #[serde(default)]
    pub work_stage: String,
    #[serde(default)]
    pub blocked_by: Vec<OrchTaskBlocker>,
    #[serde(default)]
    pub block_note: Option<String>,
    #[serde(default)]
    pub changed_code: bool,
    #[serde(default)]
    pub parent_task_id: Option<String>,
    #[serde(default)]
    pub unfinished_subthreads: i64,
    #[serde(default)]
    pub autonomy_mode: AutonomyMode,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecisionOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecisionQuestion {
    pub id: String,
    pub prompt: String,
    #[serde(default)]
    pub section_heading: Option<String>,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default = "default_true")]
    pub allow_custom: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchDecision {
    pub id: String,
    pub task_id: String,
    #[serde(default = "default_decision_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub question: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub options: Vec<OrchDecisionOption>,
    #[serde(default)]
    pub questions: Vec<OrchDecisionQuestion>,
    #[serde(default = "default_pending")]
    pub status: String,
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub resolved_at: Option<String>,
}

fn default_decision_kind() -> String {
    "decision".to_string()
}

fn default_pending() -> String {
    "pending".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchArtifact {
    pub id: String,
    pub task_id: String,
    #[serde(default)]
    pub decision_id: Option<String>,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default = "default_version")]
    pub version: i64,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub edited_by_user: bool,
    #[serde(default)]
    pub metadata: Value,
    #[serde(default)]
    pub created_at: String,
}

fn default_version() -> i64 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct OrchestratorSnapshot {
    #[serde(default)]
    pub chat: Option<Chat>,
    #[serde(default)]
    pub tasks: Vec<OrchTask>,
    #[serde(default)]
    pub decisions: Vec<OrchDecision>,
    #[serde(default)]
    pub artifacts: Vec<OrchArtifact>,
    #[serde(default)]
    pub pending_permissions: Vec<Value>,
    #[serde(default)]
    pub pending_approvals: Vec<Value>,
    #[serde(default)]
    pub events: Vec<Value>,
    #[serde(default)]
    pub live_task_activity: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct HealthResponse {
    pub ok: bool,
    #[serde(default)]
    pub service: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResolveDecisionBody {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessageBody {
    pub content: String,
}

#[allow(clippy::large_enum_variant)]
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
        delta_preview: Option<String>,
    },
    TaskTurnFinished {
        task_id: String,
        #[serde(default)]
        title: String,
        #[serde(default)]
        summary: String,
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
    WakeupStatus {
        #[serde(default)]
        text: String,
    },
    #[serde(other)]
    Unknown,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "payload")]
pub enum ServerEvent {
    #[serde(rename = "orchestrator:event")]
    OrchestratorEvent(OrchEvent),
    #[serde(rename = "chat:user_message")]
    ChatUserMessage(ChatMessage),
    #[serde(rename = "chat:updated")]
    ChatUpdated(Chat),
    #[serde(rename = "chat:delta")]
    ChatDelta { chat_id: String, text: String },
    #[serde(rename = "chat:done")]
    ChatDone {
        chat_id: String,
        message: Option<ChatMessage>,
    },
    #[serde(rename = "chat:error")]
    ChatError { chat_id: String, error: String },
    Unknown {
        event_type: String,
        payload: Value,
    },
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
        let env = RawEnvelope::deserialize(deserializer)?;
        let map_err = serde::de::Error::custom;
        match env.event_type.as_str() {
            "orchestrator:event" => Ok(Self::OrchestratorEvent(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:user_message" => Ok(Self::ChatUserMessage(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:updated" => Ok(Self::ChatUpdated(
                serde_json::from_value(env.payload).map_err(map_err)?,
            )),
            "chat:delta" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    text: String,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatDelta {
                    chat_id: p.chat_id,
                    text: p.text,
                })
            }
            "chat:done" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    message: Option<ChatMessage>,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatDone {
                    chat_id: p.chat_id,
                    message: p.message,
                })
            }
            "chat:error" => {
                #[derive(Deserialize)]
                struct P {
                    chat_id: String,
                    error: String,
                }
                let p: P = serde_json::from_value(env.payload).map_err(map_err)?;
                Ok(Self::ChatError {
                    chat_id: p.chat_id,
                    error: p.error,
                })
            }
            _ => Ok(Self::Unknown {
                event_type: env.event_type,
                payload: env.payload,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_orchestrator_ws_envelope() {
        let raw = r#"{
            "type": "orchestrator:event",
            "payload": {
                "kind": "task_created",
                "task": {
                    "id": "otask_1",
                    "ticket_number": 42,
                    "title": "Build native renderer",
                    "goal": "Ship wgpu UI",
                    "status": "running",
                    "autonomy_mode": "full"
                }
            }
        }"#;
        let ev: ServerEvent = serde_json::from_str(raw).unwrap();
        match ev {
            ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated { task }) => {
                assert_eq!(task.id, "otask_1");
                assert_eq!(task.ticket_number, 42);
                assert_eq!(task.status, OrchTaskStatus::Running);
                assert_eq!(task.autonomy_mode, AutonomyMode::Full);
            }
            other => panic!("unexpected event: {:?}", other),
        }
    }

    #[test]
    fn tolerates_unknown_server_and_orch_events() {
        let unknown_server = r#"{"type":"future:event","payload":{"x":1}}"#;
        let ev: ServerEvent = serde_json::from_str(unknown_server).unwrap();
        assert!(matches!(ev, ServerEvent::Unknown { .. }));

        let unknown_orch = r#"{"type":"orchestrator:event","payload":{"kind":"future_orch_kind","foo":true}}"#;
        let ev2: ServerEvent = serde_json::from_str(unknown_orch).unwrap();
        assert!(matches!(
            ev2,
            ServerEvent::OrchestratorEvent(OrchEvent::Unknown)
        ));
    }

    #[test]
    fn parses_plan_decision_with_anchored_questions() {
        let raw = r#"{
            "id": "odec_1",
            "task_id": "otask_1",
            "kind": "plan",
            "title": "Architecture Plan",
            "summary": "Split workspace",
            "questions": [
                {
                    "id": "q1",
                    "prompt": "Workspace mode?",
                    "section_heading": "Scope",
                    "options": [
                        {"id": "sep", "label": "Separate", "recommended": true}
                    ]
                }
            ]
        }"#;
        let dec: OrchDecision = serde_json::from_str(raw).unwrap();
        assert_eq!(dec.kind, "plan");
        assert_eq!(dec.status, "pending");
        assert_eq!(dec.questions.len(), 1);
        assert!(dec.questions[0].allow_custom);
        assert!(dec.questions[0].options[0].recommended);
    }
}
