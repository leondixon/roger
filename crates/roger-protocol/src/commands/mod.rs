use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ApiRequest {
    pub method: HttpMethod,
    pub path: String,
    pub body: Option<Value>,
    pub mutating: bool,
    /// Completes "Couldn't …".
    pub label: &'static str,
}

impl ApiRequest {
    /// Two commands with one key are the same operation on the same thing.
    pub fn key(&self) -> String {
        format!("{} {}", self.method.as_str(), self.path)
    }
}

/// A response whose content nothing reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Ack;

impl<'de> Deserialize<'de> for Ack {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer).map(|_| Self)
    }
}

/// Matches JavaScript's `encodeURIComponent`.
pub fn encode_component(raw: &str) -> String {
    let mut encoded = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn with_query(path: &str, params: &[(&str, Option<&str>)]) -> String {
    let query: Vec<String> = params
        .iter()
        .filter_map(|(name, value)| value.map(|v| format!("{name}={}", encode_component(v))))
        .collect();
    if query.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", query.join("&"))
    }
}

fn flag(enabled: bool) -> Option<&'static str> {
    enabled.then_some("true")
}

fn json_body(body: &impl Serialize) -> Option<Value> {
    // why: every body is a plain struct, map or string, which cannot fail to serialize.
    Some(serde_json::to_value(body).expect("request bodies serialize"))
}

macro_rules! route {
    ($template:literal $(, $segment:expr)* $(,)?) => {
        format!($template $(, $crate::commands::encode_component($segment.as_ref()))*)
    };
}

macro_rules! is_mutating {
    (read) => {
        false
    };
    (write) => {
        true
    };
}

/// One line per backend route: access, name and fields, method, path, optional body, response
/// type and failure label.
macro_rules! api_commands {
    ($command:ident, $response:ident;
     $($access:ident $variant:ident { $($field:ident: $ty:ty),* $(,)? } $method:ident $path:expr $(, $body:expr)? => $result:ty, $label:literal;)+) => {
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        pub enum $command {
            $($variant { $($field: $ty),* },)+
        }

        #[derive(Debug, Clone, serde::Serialize)]
        #[serde(untagged)]
        pub enum $response {
            $($variant(Box<$result>),)+
        }

        impl $command {
            pub fn request(&self) -> $crate::commands::ApiRequest {
                match self {
                    $(Self::$variant { $($field),* } => {
                        #[allow(unused_mut, unused_assignments)]
                        let mut body = None;
                        $(body = $body;)?
                        $crate::commands::ApiRequest {
                            method: $crate::commands::HttpMethod::$method,
                            path: ($path).to_string(),
                            body,
                            mutating: is_mutating!($access),
                            label: $label,
                        }
                    })+
                }
            }

            pub fn decode(&self, raw: serde_json::Value) -> Result<$response, serde_json::Error> {
                match self {
                    $(Self::$variant { .. } => {
                        serde_json::from_value(raw).map($response::$variant)
                    })+
                }
            }
        }
    };
}

mod artifacts;
mod chats;
mod decisions;
mod file_paths;
mod linear;
mod mcp;
mod plans;
mod projects;
mod reviews;
mod runs;
mod settings;
mod slack;
mod streams;
mod tasks;
mod workers;

pub use artifacts::*;
pub use chats::*;
pub use decisions::*;
pub use file_paths::*;
pub use linear::*;
pub use mcp::*;
pub use plans::*;
pub use projects::*;
pub use reviews::*;
pub use runs::*;
pub use settings::*;
pub use slack::*;
pub use streams::*;
pub use tasks::*;
pub use workers::*;

macro_rules! command_groups {
    ($($group:ident($command:ident, $response:ident)),+ $(,)?) => {
        /// Every backend operation the UI can ask for, apart from streams and uploads.
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        pub enum ApiCommand {
            $($group($command),)+
        }

        #[derive(Debug, Clone, Serialize)]
        #[serde(untagged)]
        pub enum ApiResponse {
            $($group($response),)+
        }

        impl ApiCommand {
            pub fn request(&self) -> ApiRequest {
                match self {
                    $(Self::$group(command) => command.request(),)+
                }
            }

            pub fn decode(&self, raw: Value) -> Result<ApiResponse, serde_json::Error> {
                match self {
                    $(Self::$group(command) => command.decode(raw).map(ApiResponse::$group),)+
                }
            }

            pub fn is_mutating(&self) -> bool {
                self.request().mutating
            }

            pub fn key(&self) -> String {
                self.request().key()
            }
        }

        $(impl From<$command> for ApiCommand {
            fn from(command: $command) -> Self {
                Self::$group(command)
            }
        })+
    };
}

command_groups! {
    Task(TaskCommand, TaskReply),
    Decision(DecisionCommand, DecisionReply),
    Plan(PlanCommand, PlanReply),
    Artifact(ArtifactCommand, ArtifactReply),
    Chat(ChatCommand, ChatReply),
    Review(ReviewCommand, ReviewReply),
    Project(ProjectCommand, ProjectReply),
    Settings(SettingsCommand, SettingsReply),
    Mcp(McpCommand, McpReply),
    Linear(LinearCommand, LinearReply),
    Slack(SlackCommand, SlackReply),
    Run(RunCommand, RunReply),
    Worker(WorkerCommand, WorkerReply),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn path_segments_and_queries_are_encoded() {
        let request = ReviewCommand::ReadFile {
            task_id: "a/b".into(),
            path: "src/über file.rs".into(),
        }
        .request();
        assert_eq!(
            request.path,
            "/api/orchestrator/tasks/a%2Fb/file?path=src%2F%C3%BCber%20file.rs"
        );
        assert!(!request.mutating);
    }

    #[test]
    fn optional_bodies_and_nulls_reach_the_wire() {
        let merge = TaskCommand::Merge {
            task_id: "t".into(),
            body: None,
        };
        assert_eq!(merge.request().body, None);
        let clear_loop = TaskCommand::SetLoop {
            task_id: "t".into(),
            config: None,
        };
        assert_eq!(clear_loop.request().body, Some(json!({ "config": null })));
        let forget = McpCommand::SetWorkspaceTrust {
            root: "/repo".into(),
            trusted: None,
        };
        assert_eq!(
            forget.request().body,
            Some(json!({ "root": "/repo", "trusted": null }))
        );
    }

    #[test]
    fn responses_decode_by_command_and_acks_accept_anything() {
        let command: ApiCommand = TaskCommand::CheckMerge {
            task_id: "t".into(),
            recheck: true,
        }
        .into();
        let reply = command.decode(json!({ "task": { "id": "t" } })).unwrap();
        assert!(matches!(reply, ApiResponse::Task(TaskReply::CheckMerge(r)) if r.task.id == "t"));

        let ack: ApiCommand = RunCommand::HeartbeatSandbox { id: "s".into() }.into();
        assert!(ack.decode(Value::Null).is_ok());
        assert!(ack.decode(json!({ "ok": true })).is_ok());
    }
}
