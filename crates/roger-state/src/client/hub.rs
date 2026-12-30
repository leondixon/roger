#[cfg(not(target_arch = "wasm32"))]
use super::BackendClient;
#[cfg(not(target_arch = "wasm32"))]
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
#[cfg(not(target_arch = "wasm32"))]
use roger_protocol::{
    JoinSyncHubRequest, JoinSyncHubResponse, SyncHubConfig, TransferAsk, TransferOverview,
    TransferReport, TransferStatus,
};
use roger_protocol::{HubInfo, SyncStatus};
use std::net::Ipv4Addr;
use std::time::Duration;
use url::{Host, Url};

pub const HUB_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
/// why: the check reaches both Macs and can take up to a minute.
#[cfg(not(target_arch = "wasm32"))]
const TRANSFER_CHECK_TIMEOUT: Duration = Duration::from_secs(90);
#[cfg(not(target_arch = "wasm32"))]
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncApiOutcome {
    Status(SyncStatus),
    Refused(String),
    NotSupported,
    RefusedNonLoopback,
    ReadOnly,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HubProbeOutcome {
    Connected(HubInfo),
    NotAHub { name: String },
    WrongToken,
    OlderBackend,
    TimedOut,
    Unreachable,
    InvalidAddress(String),
    SecretStoreError(String),
    Refused(String),
}

pub fn is_loopback_backend_url(raw: &str) -> bool {
    let Ok(url) = Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Some(Host::Domain(raw)) => raw.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        None => false,
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl BackendClient {
    fn sync_http_client(&self, timeout: Duration) -> Option<reqwest::Client> {
        let mut headers = HeaderMap::new();
        if let Some(token) = &self.auth_token {
            let mut value = HeaderValue::from_str(&format!("Bearer {token}")).ok()?;
            value.set_sensitive(true);
            headers.insert(AUTHORIZATION, value);
        }
        // why: disable redirects and proxies so neither the local auth token nor the hub token can leak.
        reqwest::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(timeout)
            .timeout(timeout)
            .build()
            .ok()
    }

    pub async fn put_sync_hub(&self, config: &SyncHubConfig) -> SyncApiOutcome {
        if self.read_only {
            return SyncApiOutcome::ReadOnly;
        }
        if !is_loopback_backend_url(&self.base_url) {
            return SyncApiOutcome::RefusedNonLoopback;
        }
        let Some(client) = self.sync_http_client(HUB_PROBE_TIMEOUT) else {
            return SyncApiOutcome::Unavailable;
        };
        let request = client.put(self.endpoint("/api/sync/hub")).json(config);
        send_sync_request(request).await
    }

    pub async fn join_sync_hub(
        &self,
        request: &JoinSyncHubRequest,
    ) -> Result<JoinSyncHubResponse, String> {
        if self.read_only {
            return Err("Roger is read-only.".to_string());
        }
        let builder = self.transfer_request(
            reqwest::Method::POST,
            "/api/sync/hub/join",
            TRANSFER_TIMEOUT,
        )?;
        read_json(send_transfer(builder.json(request)).await?).await
    }

    pub async fn delete_sync_hub(&self) -> SyncApiOutcome {
        if self.read_only {
            return SyncApiOutcome::ReadOnly;
        }
        if !is_loopback_backend_url(&self.base_url) {
            return SyncApiOutcome::RefusedNonLoopback;
        }
        let Some(client) = self.sync_http_client(HUB_PROBE_TIMEOUT) else {
            return SyncApiOutcome::Unavailable;
        };
        let request = client.delete(self.endpoint("/api/sync/hub"));
        send_sync_request(request).await
    }

    pub async fn get_sync_status(&self) -> SyncApiOutcome {
        if !is_loopback_backend_url(&self.base_url) {
            return SyncApiOutcome::RefusedNonLoopback;
        }
        let Some(client) = self.sync_http_client(HUB_PROBE_TIMEOUT) else {
            return SyncApiOutcome::Unavailable;
        };
        let request = client.get(self.endpoint("/api/sync/status"));
        send_sync_request(request).await
    }

    fn transfer_request(
        &self,
        method: reqwest::Method,
        path: &str,
        timeout: Duration,
    ) -> Result<reqwest::RequestBuilder, String> {
        if !is_loopback_backend_url(&self.base_url) {
            return Err("Transferring the hub requires a local Roger backend.".to_string());
        }
        let client = self
            .sync_http_client(timeout)
            .ok_or_else(|| UNANSWERED.to_string())?;
        Ok(client.request(method, self.endpoint(path)))
    }

    pub async fn check_hub_transfer(&self, node_id: &str) -> Result<TransferReport, String> {
        let ask = TransferAsk {
            node_id: node_id.to_string(),
        };
        let request = self.transfer_request(
            reqwest::Method::POST,
            "/api/hub/transfer/check",
            TRANSFER_CHECK_TIMEOUT,
        )?;
        read_json(send_transfer(request.json(&ask)).await?).await
    }

    pub async fn start_hub_transfer(&self, node_id: &str) -> Result<TransferStatus, String> {
        let ask = TransferAsk {
            node_id: node_id.to_string(),
        };
        let request = self.transfer_request(
            reqwest::Method::POST,
            "/api/hub/transfer",
            TRANSFER_TIMEOUT,
        )?;
        read_json(send_transfer(request.json(&ask)).await?).await
    }

    pub async fn hub_transfer_status(&self) -> Result<Option<TransferStatus>, String> {
        let request = self.transfer_request(
            reqwest::Method::GET,
            "/api/hub/transfer",
            TRANSFER_TIMEOUT,
        )?;
        let overview: TransferOverview = read_json(send_transfer(request).await?).await?;
        Ok(overview.status)
    }

    /// why: `None` once the connection has been acknowledged.
    pub async fn hub_transfer_connection(&self) -> Result<Option<SyncHubConfig>, String> {
        let request = self.transfer_request(
            reqwest::Method::GET,
            "/api/hub/transfer/connection",
            TRANSFER_TIMEOUT,
        )?;
        let response = request.send().await.map_err(|_| UNANSWERED.to_string())?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        read_json(accept_transfer(response).await?).await.map(Some)
    }

    pub async fn acknowledge_hub_transfer(&self) -> Result<(), String> {
        let request = self.transfer_request(
            reqwest::Method::DELETE,
            "/api/hub/transfer/connection",
            TRANSFER_TIMEOUT,
        )?;
        send_transfer(request).await.map(|_| ())
    }
}

#[cfg(not(target_arch = "wasm32"))]
const UNANSWERED: &str = "Roger's backend did not answer.";

#[cfg(not(target_arch = "wasm32"))]
async fn send_transfer(request: reqwest::RequestBuilder) -> Result<reqwest::Response, String> {
    let response = request.send().await.map_err(|_| UNANSWERED.to_string())?;
    accept_transfer(response).await
}

#[cfg(not(target_arch = "wasm32"))]
async fn accept_transfer(response: reqwest::Response) -> Result<reqwest::Response, String> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let detail = response
        .json::<serde_json::Value>()
        .await
        .ok()
        .and_then(|body| body["error"].as_str().map(str::trim).map(str::to_string))
        .filter(|detail| !detail.is_empty());
    Err(detail.unwrap_or_else(|| format!("Roger's backend answered {status}.")))
}

/// why: a decode error can quote the body, which may hold the hub token, so it is not passed on.
#[cfg(not(target_arch = "wasm32"))]
async fn read_json<T: serde::de::DeserializeOwned>(response: reqwest::Response) -> Result<T, String> {
    response
        .json()
        .await
        .map_err(|_| "Roger's backend sent an answer this app can't read.".to_string())
}

#[cfg(not(target_arch = "wasm32"))]
async fn send_sync_request(request: reqwest::RequestBuilder) -> SyncApiOutcome {
    let Ok(response) = request.send().await else {
        return SyncApiOutcome::Unavailable;
    };
    match response.status().as_u16() {
        404 => SyncApiOutcome::NotSupported,
        400 | 409 => {
            let detail = response
                .text()
                .await
                .ok()
                .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
                .and_then(|value| value["error"].as_str().map(str::trim).map(str::to_string))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Hub refused the connection.".to_string());
            SyncApiOutcome::Refused(detail)
        }
        200..=299 => {
            let Ok(body) = response.text().await else {
                return SyncApiOutcome::Unavailable;
            };
            serde_json::from_str::<SyncStatus>(&body)
                .map(SyncApiOutcome::Status)
                .unwrap_or(SyncApiOutcome::Unavailable)
        }
        _ => SyncApiOutcome::Unavailable,
    }
}

fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 100 && (64..=127).contains(&b)
}

fn is_tailscale_domain(domain: &str) -> bool {
    domain
        .strip_suffix(".ts.net")
        .is_some_and(|prefix| !prefix.is_empty() && !prefix.ends_with('.'))
}

fn is_allowed_plain_http_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(raw) => {
            let domain = raw.trim_end_matches('.').to_ascii_lowercase();
            domain == "localhost" || domain.ends_with(".localhost") || is_tailscale_domain(&domain)
        }
        Host::Ipv4(ip) => ip.is_loopback() || is_tailscale_ipv4(*ip),
        Host::Ipv6(ip) => {
            ip.is_loopback()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v4| v4.is_loopback() || is_tailscale_ipv4(v4))
        }
    }
}

pub fn validate_hub_address(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a hub address.".to_string());
    }
    let url = Url::parse(trimmed)
        .map_err(|_| "Enter a valid address starting with http:// or https://.".to_string())?;
    match url.scheme() {
        "http" | "https" => {}
        _ => return Err("Address must start with http:// or https://.".to_string()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("Don't put credentials in the hub address.".to_string());
    }
    let Some(host) = url.host() else {
        return Err("Enter a valid host in the hub address.".to_string());
    };
    if url.scheme() == "http" && !is_allowed_plain_http_host(&host) {
        return Err(
            "Plain HTTP is only allowed for localhost or Tailscale (100.64.0.0/10, *.ts.net). Use https:// instead."
                .to_string(),
        );
    }
    let normalized = url.origin().ascii_serialization();
    if normalized == "null" {
        return Err("Enter a valid hub address.".to_string());
    }
    Ok(normalized)
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn probe_hub(address: &str, token: Option<&str>, timeout: Duration) -> HubProbeOutcome {
    let normalized = match validate_hub_address(address) {
        Ok(addr) => addr,
        Err(msg) => return HubProbeOutcome::InvalidAddress(msg),
    };
    // why: disable redirects so an Authorization bearer token can never be forwarded to another host.
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        // why: a system proxy would see the token on plain HTTP.
        .no_proxy()
        .connect_timeout(timeout)
        .timeout(timeout)
        .build()
    else {
        return HubProbeOutcome::Unreachable;
    };
    let mut request = client.get(format!("{normalized}/api/hub"));
    if let Some(token) = token.map(str::trim).filter(|t| !t.is_empty()) {
        let Ok(mut header) = HeaderValue::from_str(&format!("Bearer {token}")) else {
            return HubProbeOutcome::WrongToken;
        };
        header.set_sensitive(true);
        request = request.header(AUTHORIZATION, header);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return if error.is_timeout() {
                HubProbeOutcome::TimedOut
            } else {
                HubProbeOutcome::Unreachable
            };
        }
    };
    match response.status().as_u16() {
        401 => HubProbeOutcome::WrongToken,
        404 => HubProbeOutcome::OlderBackend,
        200..=299 => {
            let Ok(body) = response.text().await else {
                return HubProbeOutcome::Unreachable;
            };
            match serde_json::from_str::<HubInfo>(&body) {
                Ok(info) if info.hub => HubProbeOutcome::Connected(info),
                Ok(info) => HubProbeOutcome::NotAHub { name: info.name },
                Err(_) => HubProbeOutcome::Unreachable,
            }
        }
        _ => HubProbeOutcome::Unreachable,
    }
}
