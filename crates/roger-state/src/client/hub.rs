use reqwest::header::{HeaderValue, AUTHORIZATION};
use roger_protocol::HubInfo;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use std::time::Duration;
use url::{Host, Url};

pub const HUB_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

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
}
