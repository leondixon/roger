mod bootstrap;
mod discovery;
mod error;
mod socket;
mod stream;
mod urls;

pub use discovery::{default_runtime_manifest_path, discover_runtime_manifest};
pub use error::ApiError;
pub use socket::{parse_server_event, reconnect_backoff_ms, LinkEvent, WakeCallback};
pub use urls::{artifact_preview_token, ArtifactPreviewOptions};

use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use roger_protocol::{
    encode_component, ApiCommand, ApiRequest, ApiResponse, Attachment, HealthResponse, HttpMethod,
};
use serde_json::Value;
use std::time::Duration;

pub const DEFAULT_BACKEND_URL: &str = "http://127.0.0.1:47821";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);
const CATCH_UP_HTTP_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub struct BackendClient {
    base_url: String,
    auth_token: Option<String>,
    read_only: bool,
    http: reqwest::Client,
}

impl Default for BackendClient {
    fn default() -> Self {
        Self::new(DEFAULT_BACKEND_URL, None)
    }
}

impl BackendClient {
    pub fn new(base_url: impl Into<String>, auth_token: Option<String>) -> Self {
        let raw_base = base_url.into();
        let trimmed = raw_base.trim().trim_end_matches('/');
        let base_url = if trimmed.is_empty() {
            DEFAULT_BACKEND_URL.to_string()
        } else {
            trimmed.to_string()
        };
        let auth_token = auth_token
            .map(|token| token.trim().to_string())
            .filter(|token| !token.is_empty());

        let mut headers = HeaderMap::new();
        if let Some(token) = &auth_token {
            match HeaderValue::from_str(&format!("Bearer {token}")) {
                Ok(mut value) => {
                    value.set_sensitive(true);
                    headers.insert(AUTHORIZATION, value);
                }
                Err(error) => tracing::warn!(%error, "the backend token is not a valid header"),
            }
        }
        // why: no total timeout. Replies stream for minutes, and merges, summaries and
        // installs finish in their own time.
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .expect("the HTTP client builds");

        Self {
            base_url,
            auth_token,
            read_only: false,
            http,
        }
    }

    pub fn with_read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_token(&self) -> Option<&str> {
        self.auth_token.as_deref()
    }

    fn ensure_writable(&self, action: &str) -> Result<(), ApiError> {
        if self.read_only {
            return Err(ApiError::local(format!(
                "Read-only mode can't {action}. Launch with --writable to change live state"
            )));
        }
        Ok(())
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    fn prepare(&self, request: &ApiRequest) -> Result<reqwest::RequestBuilder, ApiError> {
        if request.mutating {
            self.ensure_writable(request.label)?;
        }
        let method = match request.method {
            HttpMethod::Get => reqwest::Method::GET,
            HttpMethod::Post => reqwest::Method::POST,
            HttpMethod::Put => reqwest::Method::PUT,
            HttpMethod::Patch => reqwest::Method::PATCH,
            HttpMethod::Delete => reqwest::Method::DELETE,
        };
        let builder = self.http.request(method, self.endpoint(&request.path));
        Ok(match &request.body {
            Some(body) => builder.json(body),
            None => builder,
        })
    }

    /// why: changes are refused in read-only mode before they are sent.
    pub async fn execute(&self, command: &ApiCommand) -> Result<ApiResponse, ApiError> {
        let request = command.request();
        let mut builder = self.prepare(&request)?;
        if matches!(
            command,
            ApiCommand::Task(roger_protocol::TaskCommand::CatchUp { .. })
        ) {
            builder = builder.timeout(CATCH_UP_HTTP_TIMEOUT);
        }
        let raw = read_json(&request.key(), builder).await?;
        command
            .decode(raw)
            .map_err(|error| ApiError::unreadable(&request.key(), error))
    }

    pub async fn health(&self) -> Result<HealthResponse, ApiError> {
        let key = "GET /api/health";
        let builder = self
            .http
            .get(self.endpoint("/api/health"))
            .timeout(HEALTH_TIMEOUT);
        serde_json::from_value(read_json(key, builder).await?)
            .map_err(|error| ApiError::unreadable(key, error))
    }

    pub async fn upload_attachment(
        &self,
        name: &str,
        mime: &str,
        bytes: Vec<u8>,
    ) -> Result<Attachment, ApiError> {
        self.ensure_writable("upload the file")?;
        let or = |value: &str, fallback: &str| {
            encode_component(if value.is_empty() { fallback } else { value })
        };
        let path = format!(
            "/api/attachments/raw?name={}&mime={}",
            or(name, "attachment"),
            or(mime, "application/octet-stream")
        );
        let builder = self
            .http
            .post(self.endpoint(&path))
            .header(CONTENT_TYPE, "application/octet-stream")
            .body(bytes);
        let key = "POST /api/attachments/raw";
        serde_json::from_value(read_json(key, builder).await?)
            .map_err(|error| ApiError::unreadable(key, error))
    }

    pub async fn fetch_media(&self, url: &str) -> Result<Vec<u8>, ApiError> {
        let target = self.resolve_media_url(url);
        let owned = self.owns_url(&target);
        let failed = |error: reqwest::Error| {
            let error = error.without_url();
            if owned {
                ApiError::transport("load media", &error)
            } else {
                ApiError::media_host(&error)
            }
        };
        // why: this client's default headers carry the backend token, which no other host may
        // see.
        let http = if owned {
            self.http.clone()
        } else {
            reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .build()
                .map_err(failed)?
        };
        let response = http.get(&target).send().await.map_err(failed)?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.map_err(failed)?;
            return Err(ApiError::from_body(status.as_u16(), &body));
        }
        Ok(response.bytes().await.map_err(failed)?.to_vec())
    }
}

async fn read_json(key: &str, builder: reqwest::RequestBuilder) -> Result<Value, ApiError> {
    let failed = |error: reqwest::Error| ApiError::transport(key, &error);
    let response = builder.send().await.map_err(failed)?;
    let status = response.status();
    let body = response.text().await.map_err(failed)?;
    if !status.is_success() {
        return Err(ApiError::from_body(status.as_u16(), &body));
    }
    if body.trim().is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_str(&body).map_err(|error| ApiError::unreadable(key, error))
}
