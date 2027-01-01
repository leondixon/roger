use futures_util::StreamExt;
use gloo_net::http::{Request, Response};
use gloo_net::websocket::{futures::WebSocket, Message};
use roger_protocol::{
    OrchTask, PermissionDecisionReq, PermissionRequestEvent, ResolveDecisionBody,
    SendTaskMessageBody, ServerEvent, TaskDetailResponse, TasksResponse,
};
use serde::de::DeserializeOwned;
use serde::Serialize;

fn encode(segment: &str) -> String {
    js_sys::encode_uri_component(segment).into()
}

async fn checked(response: Response, what: &str) -> Result<Response, String> {
    if response.ok() {
        return Ok(response);
    }
    if response.status() == 401 {
        // why: boot.js asks a revoked or unpaired phone for a new pairing code on load.
        if let Some(window) = web_sys::window() {
            let _ = window.location().reload();
        }
    }
    let body = response.text().await.unwrap_or_default();
    Err(format!("{what} failed ({}): {body}", response.status()))
}

async fn get<T: DeserializeOwned>(path: &str) -> Result<T, String> {
    let response = Request::get(path)
        .send()
        .await
        .map_err(|err| format!("{path}: {err}"))?;
    checked(response, path)
        .await?
        .json()
        .await
        .map_err(|err| format!("{path}: {err}"))
}

async fn post<B: Serialize>(path: &str, body: &B) -> Result<(), String> {
    let response = Request::post(path)
        .json(body)
        .map_err(|err| format!("{path}: {err}"))?
        .send()
        .await
        .map_err(|err| format!("{path}: {err}"))?;
    checked(response, path).await.map(|_| ())
}

pub async fn tasks() -> Result<Vec<OrchTask>, String> {
    get::<TasksResponse>("/api/orchestrator/tasks")
        .await
        .map(|r| r.tasks)
}

pub async fn task(id: &str) -> Result<TaskDetailResponse, String> {
    get(&format!("/api/orchestrator/tasks/{}", encode(id))).await
}

pub async fn send(id: &str, content: String) -> Result<(), String> {
    let body = SendTaskMessageBody {
        content,
        ..Default::default()
    };
    post(
        &format!("/api/orchestrator/tasks/{}/send", encode(id)),
        &body,
    )
    .await
}

pub async fn resolve_decision(id: &str, body: ResolveDecisionBody) -> Result<(), String> {
    post(
        &format!("/api/orchestrator/decisions/{}/resolve", encode(id)),
        &body,
    )
    .await
}

pub async fn permissions() -> Result<Vec<PermissionRequestEvent>, String> {
    get("/api/permissions").await
}

pub async fn respond_permission(id: &str, option_id: Option<String>) -> Result<(), String> {
    let body = PermissionDecisionReq {
        outcome: if option_id.is_some() {
            "selected".into()
        } else {
            "cancelled".into()
        },
        option_id,
    };
    post(&format!("/api/permissions/{}/respond", encode(id)), &body).await
}

fn socket_url() -> Option<String> {
    let location = web_sys::window()?.location();
    let scheme = if location.protocol().ok()? == "https:" {
        "wss"
    } else {
        "ws"
    };
    Some(format!("{scheme}://{}/api/ws", location.host().ok()?))
}

pub async fn listen(mut on_event: impl FnMut(Option<ServerEvent>)) {
    let mut delay = 500;
    loop {
        if let Some(Ok(socket)) = socket_url().map(|url| WebSocket::open(&url)) {
            delay = 500;
            on_event(None);
            let (_, mut read) = socket.split();
            while let Some(Ok(message)) = read.next().await {
                if let Message::Text(text) = message {
                    if let Ok(event) = serde_json::from_str::<ServerEvent>(&text) {
                        on_event(Some(event));
                    }
                }
            }
        }
        gloo_timers::future::TimeoutFuture::new(delay).await;
        delay = (delay * 2).min(10_000);
    }
}
