use super::BackendClient;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use roger_protocol::{HubInfo, SyncHubConfig, SyncStatus};
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::time::Duration;
use url::{Host, Url};

pub const HUB_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncApiOutcome {
    Status(SyncStatus),
    Refused(String),
    NotSupported,
    RefusedNonLoopback,
    ReadOnly,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HubProbeOutcome {
    Connected(HubInfo),
    NotAHub { name: String },
    WrongToken,
    OlderBackend,
    TimedOut,
    Unreachable,
    InvalidAddress(String),
    KeychainError,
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
}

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
            domain == "localhost"
                || domain.ends_with(".localhost")
                || is_tailscale_domain(&domain)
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

pub async fn probe_hub(
    address: &str,
    token: Option<&str>,
    timeout: Duration,
) -> HubProbeOutcome {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_loopback_tailscale_and_https_addresses() {
        assert_eq!(
            validate_hub_address("  http://127.0.0.1:48330/api/hub/  ").unwrap(),
            "http://127.0.0.1:48330"
        );
        assert_eq!(
            validate_hub_address("http://localhost:47821/").unwrap(),
            "http://localhost:47821"
        );
        assert_eq!(
            validate_hub_address("http://[::1]:47821/foo/bar?x=1").unwrap(),
            "http://[::1]:47821"
        );
        assert_eq!(
            validate_hub_address("http://100.64.0.1:47821/").unwrap(),
            "http://100.64.0.1:47821"
        );
        assert_eq!(
            validate_hub_address("http://100.127.255.254:47821/extra").unwrap(),
            "http://100.127.255.254:47821"
        );
        assert_eq!(
            validate_hub_address("http://Mac-Mini.tail1234.ts.net:47821/").unwrap(),
            "http://mac-mini.tail1234.ts.net:47821"
        );
        assert_eq!(
            validate_hub_address("https://hub.example.com/some/path").unwrap(),
            "https://hub.example.com"
        );
    }

    #[test]
    fn rejects_non_tailscale_plain_http_bad_schemes_and_embedded_credentials() {
        for bad in [
            "",
            "   ",
            "100.64.0.1:47821",
            "ftp://127.0.0.1:47821",
            "http://user:pass@127.0.0.1:47821",
            "http://token@localhost:47821",
            "http://192.168.1.5:47821",
            "http://10.0.0.1:47821",
            "http://100.63.255.255:47821",
            "http://100.128.0.0:47821",
            "http://example.com:47821",
            "http://ts.net:47821",
            "http://evil-ts.net:47821",
        ] {
            assert!(
                validate_hub_address(bad).is_err(),
                "expected '{bad}' to be rejected"
            );
        }
    }

    #[test]
    fn loopback_check_allows_only_loopback_addresses() {
        for good in [
            "http://127.0.0.1:47821",
            "http://127.0.0.2:48000",
            "http://localhost:47821",
            "http://LOCALHOST.:47821",
            "http://[::1]:47821",
            "https://127.0.0.1:47821",
        ] {
            assert!(is_loopback_backend_url(good), "expected loopback: {good}");
        }
        for bad in [
            "",
            "http://100.64.1.2:47821",
            "http://mini.tail123.ts.net:47821",
            "http://192.168.1.10:47821",
            "http://10.0.0.5:47821",
            "http://0.0.0.0:47821",
            "https://example.com:47821",
            "ftp://127.0.0.1:47821",
        ] {
            assert!(
                !is_loopback_backend_url(bad),
                "expected non-loopback: {bad}"
            );
        }
    }

    #[tokio::test]
    async fn put_sync_hub_refuses_non_loopback_without_network() {
        let client = BackendClient::new("http://100.64.1.2:47821", Some("local-auth".into()));
        let cfg = SyncHubConfig {
            address: "http://mini.tail123.ts.net:47820".into(),
            token: "secret-hub-token".into(),
        };
        assert_eq!(
            client.put_sync_hub(&cfg).await,
            SyncApiOutcome::RefusedNonLoopback
        );
        assert_eq!(
            client.delete_sync_hub().await,
            SyncApiOutcome::RefusedNonLoopback
        );
        assert_eq!(
            client.get_sync_status().await,
            SyncApiOutcome::RefusedNonLoopback
        );
    }

    async fn read_http_request(stream: &mut tokio::net::TcpStream) -> String {
        use tokio::io::AsyncReadExt;

        let mut data = Vec::new();
        let mut buf = [0u8; 2048];
        let mut expected_total: Option<usize> = None;
        loop {
            let n = stream.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            if expected_total.is_none() {
                if let Some(pos) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let header_end = pos + 4;
                    let headers = String::from_utf8_lossy(&data[..header_end]);
                    let content_len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    expected_total = Some(header_end + content_len);
                }
            }
            if let Some(total) = expected_total {
                if data.len() >= total {
                    break;
                }
            }
        }
        String::from_utf8_lossy(&data).into_owned()
    }

    #[tokio::test]
    async fn sync_client_sends_authenticated_put_get_delete_and_handles_404() {
        use roger_protocol::SyncState;
        use std::sync::{Arc, Mutex};
        use tokio::io::AsyncWriteExt;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let mode = Arc::new(Mutex::new("ok".to_string()));
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let server_mode = Arc::clone(&mode);
        let server_seen = Arc::clone(&seen);
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mode = Arc::clone(&server_mode);
                let seen = Arc::clone(&server_seen);
                tokio::spawn(async move {
                    let req = read_http_request(&mut stream).await;
                    seen.lock().unwrap().push(req.clone());
                    let current = mode.lock().unwrap().clone();
                    let (status, body) = if current == "404" {
                        ("404 Not Found", "")
                    } else if current == "409" {
                        ("409 Conflict", r#"{"error":"This Roger is the hub."}"#)
                    } else if current == "400" {
                        ("400 Bad Request", r#"{"error":"The hub token is missing."}"#)
                    } else if !(req.contains("authorization: Bearer local-auth")
                        || req.contains("Authorization: Bearer local-auth"))
                    {
                        ("401 Unauthorized", "")
                    } else if req.starts_with("DELETE /api/sync/hub ") {
                        (
                            "200 OK",
                            r#"{"on":false,"hub_name":null,"state":"off","detail":null,"waiting":0,"last_synced_at":null,"clashes":0,"machines":[]}"#,
                        )
                    } else {
                        (
                            "200 OK",
                            r#"{"on":true,"hub_name":"mini","state":"up_to_date","detail":null,"waiting":0,"last_synced_at":"2026-12-27T10:00:00Z","clashes":0,"machines":[]}"#,
                        )
                    };
                    let response = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });

        let url = format!("http://127.0.0.1:{}", addr.port());
        let client = BackendClient::new(url.clone(), Some("local-auth".into()));
        let cfg = SyncHubConfig {
            address: "http://100.64.1.2:47820".into(),
            token: "hub-secret-token".into(),
        };

        let put = client.put_sync_hub(&cfg).await;
        assert!(
            matches!(
                put,
                SyncApiOutcome::Status(ref s)
                    if s.on && s.state == SyncState::UpToDate && s.hub_name.as_deref() == Some("mini")
            ),
            "unexpected put outcome: {put:?}"
        );

        let status = client.get_sync_status().await;
        assert!(matches!(
            status,
            SyncApiOutcome::Status(ref s) if s.state == SyncState::UpToDate
        ));

        let deleted = client.delete_sync_hub().await;
        assert!(matches!(
            deleted,
            SyncApiOutcome::Status(ref s) if !s.on && s.state == SyncState::Off
        ));

        let ro = BackendClient::new(url, Some("local-auth".into())).with_read_only(true);
        assert_eq!(ro.put_sync_hub(&cfg).await, SyncApiOutcome::ReadOnly);
        assert_eq!(ro.delete_sync_hub().await, SyncApiOutcome::ReadOnly);

        *mode.lock().unwrap() = "404".to_string();
        assert_eq!(client.put_sync_hub(&cfg).await, SyncApiOutcome::NotSupported);
        assert_eq!(
            client.get_sync_status().await,
            SyncApiOutcome::NotSupported
        );

        *mode.lock().unwrap() = "409".to_string();
        assert_eq!(
            client.put_sync_hub(&cfg).await,
            SyncApiOutcome::Refused("This Roger is the hub.".into())
        );

        *mode.lock().unwrap() = "400".to_string();
        assert_eq!(
            client.put_sync_hub(&cfg).await,
            SyncApiOutcome::Refused("The hub token is missing.".into())
        );

        let requests = seen.lock().unwrap();
        assert!(requests[0].starts_with("PUT /api/sync/hub "));
        assert!(requests[0].contains(r#""address":"http://100.64.1.2:47820""#));
        assert!(requests[0].contains(r#""token":"hub-secret-token""#));
        assert!(!requests[0].lines().next().unwrap().contains("hub-secret-token"));
        assert!(requests[1].starts_with("GET /api/sync/status "));
        assert!(requests[2].starts_with("DELETE /api/sync/hub "));
    }
}
