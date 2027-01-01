use super::wire::{
    Caller, Marks, Outcome, PhoneAppAsk, PullAsk, PullReply, PushAsk, PushReply, RepoUpdatedAsk,
    Request, RunAsk, StartAsk, FILES_ROUTE, PHONE_APP_ROUTE, PULL_ROUTE, PUSH_ROUTE, REPO_UPDATED_ROUTE, RUN_ROUTE,
    START_ROUTE,
};
use crate::coordination::orchestrator::spawn::SpawnTaskOutcome;
use roger_protocol::{JoinHubRequest, JoinHubResponse, PhoneApp};
use roger_sync::Change;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

pub const LONG_POLL: Duration = Duration::from_secs(25);
const ANSWER: Duration = Duration::from_secs(30);
const START_ANSWER: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    Unreachable(String),
    Refused(String),
    NeedsUpdate(String),
}

impl LinkError {
    pub fn text(&self) -> &str {
        match self {
            Self::Unreachable(text) | Self::Refused(text) | Self::NeedsUpdate(text) => text,
        }
    }
}

/// why: only a thread the hub certainly did not make may be started here instead.
#[derive(Debug)]
pub enum StartError {
    Unreachable,
    NotStarted(String),
    Unknown(String),
}

#[derive(Clone)]
pub struct Link {
    address: String,
    token: String,
    client: reqwest::Client,
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Link")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

fn hub_origin(address: &str) -> Result<String, String> {
    let url = reqwest::Url::parse(address.trim())
        .map_err(|_| "The hub address is not valid.".to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("The hub address is not valid.".to_string());
    }
    Ok(url.origin().ascii_serialization())
}

fn hub_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        // why: a redirect or a system proxy would hand the token to someone else.
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(4))
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("start the hub connection: {e}"))
}

#[derive(Debug)]
pub enum JoinError {
    Address(String),
    Unreachable,
    CodeRefused,
    Other(String),
}

impl JoinError {
    pub fn text(&self) -> &str {
        match self {
            Self::Address(text) | Self::Other(text) => text,
            Self::Unreachable => "The hub can't be reached.",
            Self::CodeRefused => "The hub did not accept the code. Ask for a new one.",
        }
    }
}

pub async fn join(address: &str, ask: &JoinHubRequest) -> Result<JoinHubResponse, JoinError> {
    let origin = hub_origin(address).map_err(JoinError::Address)?;
    let client = hub_client().map_err(JoinError::Other)?;
    let response = client
        .post(format!("{origin}/m/join"))
        .timeout(ANSWER)
        .json(ask)
        .send()
        .await
        .map_err(|_| JoinError::Unreachable)?;
    let status = response.status().as_u16();
    if response.status().is_success() {
        return response.json().await.map_err(|_| {
            JoinError::Other("The hub runs a different version of Roger.".to_string())
        });
    }
    let said = response
        .json::<Value>()
        .await
        .ok()
        .and_then(|body| body["error"].as_str().map(str::to_string));
    Err(match status {
        400 | 429 => JoinError::CodeRefused,
        404 | 405 => JoinError::Other("Update Roger on the hub.".to_string()),
        502..=504 => JoinError::Unreachable,
        _ => JoinError::Other(said.unwrap_or_else(|| format!("The hub answered {status}."))),
    })
}

impl Link {
    pub fn new(address: &str, token: &str) -> Result<Self, String> {
        let address = hub_origin(address)?;
        if token.trim().is_empty() {
            return Err("The hub token is missing.".to_string());
        }
        Ok(Self {
            address,
            token: token.trim().to_string(),
            client: hub_client()?,
        })
    }

    pub fn is_same(&self, other: &Self) -> bool {
        self.address == other.address && self.token == other.token
    }

    pub fn request(
        &self,
        method: reqwest::Method,
        path_and_query: &str,
    ) -> reqwest::RequestBuilder {
        self.client
            .request(method, format!("{}{path_and_query}", self.address))
            .bearer_auth(&self.token)
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<T, LinkError> {
        let sent = self
            .request(reqwest::Method::POST, path)
            .timeout(timeout)
            .json(body)
            .send()
            .await;
        read(sent).await
    }

    pub async fn pull(&self, ask: &PullAsk) -> Result<PullReply, LinkError> {
        self.post(PULL_ROUTE, ask, LONG_POLL + ANSWER).await
    }

    pub async fn push(
        &self,
        caller: Caller,
        pulled: i64,
        marks: Marks,
        changes: Vec<Change>,
    ) -> Result<PushReply, LinkError> {
        let ask = PushAsk {
            caller,
            pulled,
            marks,
            changes,
        };
        self.post(PUSH_ROUTE, &ask, Duration::from_secs(120)).await
    }

    pub async fn run(&self, caller: Caller, request: Request) -> Result<Outcome, LinkError> {
        self.post(RUN_ROUTE, &RunAsk { caller, request }, ANSWER)
            .await
    }

    pub async fn phone_app(&self, ask: &PhoneAppAsk) -> Result<PhoneApp, LinkError> {
        self.post(PHONE_APP_ROUTE, ask, Duration::from_secs(300)).await
    }

    pub async fn start(&self, ask: &StartAsk) -> Result<SpawnTaskOutcome, StartError> {
        let response = self
            .request(reqwest::Method::POST, START_ROUTE)
            .timeout(START_ANSWER)
            .json(ask)
            .send()
            .await
            .map_err(|e| match e.is_connect() {
                true => StartError::Unreachable,
                false => StartError::Unknown(unreachable(e).text().to_string()),
            })?;
        let status = response.status().as_u16();
        if response.status().is_success() {
            return response
                .json()
                .await
                .map_err(|e| StartError::Unknown(e.to_string()));
        }
        let said = response
            .json::<Value>()
            .await
            .ok()
            .and_then(|body| body["error"].as_str().map(str::to_string))
            .unwrap_or_else(|| format!("The hub answered {status}."));
        Err(match status {
            502..=504 => StartError::Unknown(said),
            _ => StartError::NotStarted(said),
        })
    }

    pub async fn notify_repo_updated(
        &self,
        caller: Caller,
        project_id: String,
        base_branch: String,
    ) -> Result<(), LinkError> {
        self.post::<Value>(
            REPO_UPDATED_ROUTE,
            &RepoUpdatedAsk {
                caller,
                project_id,
                base_branch,
            },
            ANSWER,
        )
        .await
        .map(|_| ())
    }

    pub async fn has_file(&self, name: &str) -> Result<bool, LinkError> {
        let sent = self
            .request(reqwest::Method::HEAD, &format!("{FILES_ROUTE}/{name}"))
            .timeout(ANSWER)
            .send()
            .await
            .map_err(unreachable)?;
        match sent.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            other => Err(LinkError::Refused(format!("The hub answered {other}."))),
        }
    }

    pub async fn send_file(&self, name: &str, bytes: Vec<u8>) -> Result<(), LinkError> {
        let sent = self
            .request(reqwest::Method::PUT, &format!("{FILES_ROUTE}/{name}"))
            .timeout(Duration::from_secs(300))
            .body(bytes)
            .send()
            .await;
        read::<Value>(sent).await.map(|_| ())
    }

    pub async fn fetch_file(&self, name: &str) -> Result<Option<Vec<u8>>, LinkError> {
        let got = self
            .request(reqwest::Method::GET, &format!("{FILES_ROUTE}/{name}"))
            .timeout(Duration::from_secs(300))
            .send()
            .await
            .map_err(unreachable)?;
        match got.status().as_u16() {
            200 => Ok(Some(got.bytes().await.map_err(unreachable)?.to_vec())),
            404 => Ok(None),
            other => Err(LinkError::Refused(format!("The hub answered {other}."))),
        }
    }
}

fn unreachable(error: reqwest::Error) -> LinkError {
    LinkError::Unreachable(if error.is_timeout() {
        "It took too long to answer.".to_string()
    } else {
        "It can't be reached.".to_string()
    })
}

async fn read<T: DeserializeOwned>(
    sent: Result<reqwest::Response, reqwest::Error>,
) -> Result<T, LinkError> {
    let response = sent.map_err(unreachable)?;
    let status = response.status().as_u16();
    if response.status().is_success() {
        return response.json().await.map_err(|e| {
            if e.is_decode() {
                LinkError::NeedsUpdate("The hub runs a different version of Roger.".to_string())
            } else {
                unreachable(e)
            }
        });
    }
    let said = response
        .json::<Value>()
        .await
        .ok()
        .and_then(|body| body["error"].as_str().map(str::to_string));
    Err(match status {
        401 | 403 => LinkError::Refused("The hub did not accept the token.".to_string()),
        404 => LinkError::NeedsUpdate("Update Roger on the hub.".to_string()),
        426 => LinkError::NeedsUpdate(said.unwrap_or_default()),
        502..=504 => LinkError::Unreachable("It can't be reached.".to_string()),
        _ => LinkError::Refused(said.unwrap_or_else(|| format!("The hub answered {status}."))),
    })
}
