use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct FileViewerContent {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub resolved_path: String,
    #[serde(default)]
    pub display_path: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub viewer_kind: String,
    #[serde(default)]
    pub content: Option<String>,
    #[serde(default)]
    pub raw_url: String,
    #[serde(default)]
    pub modified_at: Option<String>,
    #[serde(default)]
    pub byte_size: u64,
    #[serde(default)]
    pub line_count: usize,
    #[serde(default)]
    pub content_hash: Option<String>,
    #[serde(default)]
    pub is_markdown: bool,
    #[serde(default)]
    pub supports_comments: bool,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub outside_workspace: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ErrorReportSource {
    #[default]
    Js,
    Promise,
    Api,
    Media,
    Mermaid,
    Toast,
    Alert,
    BackendCrash,
    WindowCrash,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ErrorReportApiCall {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub status: Option<i64>,
    #[serde(default)]
    pub duration_ms: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ErrorReportConsoleLine {
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ErrorReport {
    #[serde(default)]
    pub source: ErrorReportSource,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub displayed_as: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_calls: Option<Vec<ErrorReportApiCall>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<Vec<ErrorReportConsoleLine>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_log: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend_stale: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot_png_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct ErrorReportResponse {
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub signature: String,
    #[serde(default)]
    pub occurrences: i64,
    #[serde(default)]
    pub task_id: Option<String>,
}
