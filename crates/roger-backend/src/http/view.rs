use super::err_resp;
use super::view_sessions::{Access, Connection, Ending, OpenError, ViewLimits, Viewer};
use crate::app::{AuthContext, ServerState};
use crate::auth::{devices, query_token, PreviewSigner};
use axum::{
    extract::{
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade},
        Extension, State,
    },
    http::{header, HeaderMap, StatusCode, Uri},
    response::Response,
    routing::get,
    Router,
};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use roger_phone::wire::{ClientMessage, ServerMessage, MAX_CLIENT_MESSAGE_BYTES, VIEW_PATH};
use roger_protocol::DEVICE_COOKIE_NAME;
use std::time::Duration;
use tokio::sync::broadcast;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::time::Instant;

const CLOSE_TAKEN_OVER: u16 = 4000;
const CLOSE_GOING_AWAY: u16 = 1001;
const CLOSE_UNREADABLE: u16 = 1003;
const CLOSE_REVOKED: u16 = 1008;
const CLOSE_SESSION_ENDED: u16 = 1011;
const CLOSE_WAIT: Duration = Duration::from_secs(5);

pub fn router() -> Router<ServerState> {
    Router::new().route(VIEW_PATH, get(open_view))
}

fn text(headers: &HeaderMap, name: impl header::AsHeaderName) -> Option<&str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn host_origin(headers: &HeaderMap) -> Option<String> {
    let host = text(headers, header::HOST)?.trim();
    let secure = text(headers, "x-forwarded-proto").is_some_and(|p| p.trim() == "https");
    let scheme = if secure { "https" } else { "http" };
    Some(format!("{scheme}://{host}"))
}

fn credentials(
    viewer: &Viewer,
    headers: &HeaderMap,
    uri: &Uri,
    master: &str,
) -> Option<(String, String)> {
    match viewer {
        Viewer::Demo => None,
        Viewer::Device(_) => devices::cookie_token(headers)
            .map(|token| ("cookie".to_string(), format!("{DEVICE_COOKIE_NAME}={token}"))),
        Viewer::Local => query_token(master, uri.query())
            .map(|token| format!("Bearer {token}"))
            .or_else(|| text(headers, header::AUTHORIZATION).map(str::to_string))
            .map(|value| ("authorization".to_string(), value)),
    }
}

fn is_active(state: &ServerState, device: &str) -> bool {
    matches!(state.db.get_device(device), Ok(Some(rec)) if rec.revoked_at.is_none())
}

async fn open_view(
    ws: WebSocketUpgrade,
    State(state): State<ServerState>,
    auth: Option<Extension<AuthContext>>,
    signer: Option<Extension<PreviewSigner>>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let device = match auth {
        Some(Extension(AuthContext::Device(id))) => Some(id),
        Some(Extension(AuthContext::UiClient)) => None,
        _ => return err_resp(StatusCode::FORBIDDEN, "Forbidden".to_string()),
    };
    let origin = text(&headers, header::ORIGIN);
    if headers.contains_key(header::ORIGIN) && !state.devices.origin_allowed(origin, &headers) {
        return err_resp(
            StatusCode::FORBIDDEN,
            "Forbidden: request origin is not allowed".to_string(),
        );
    }

    let revoked = device
        .as_deref()
        .map(|id| state.devices.watch_revocation(id));
    let gone = || err_resp(StatusCode::UNAUTHORIZED, "Unauthorized".to_string());
    if device.as_deref().is_some_and(|id| !is_active(&state, id)) {
        return gone();
    }

    let demo = uri
        .query()
        .is_some_and(|q| q.split('&').any(|pair| pair == "demo=1"));
    let viewer = match device.clone() {
        _ if demo => Viewer::Demo,
        Some(id) => Viewer::Device(id),
        None => Viewer::Local,
    };
    let base_url = state.views.base_url();
    let master = signer.as_ref().map_or("", |s| s.0 .0.as_str());
    let mut sent: Vec<_> = credentials(&viewer, &headers, &uri, master)
        .into_iter()
        .collect();
    sent.push(("origin".to_string(), base_url.clone()));
    let access = Access {
        public_origin: origin
            .map(|o| o.trim().trim_end_matches('/').to_string())
            .or_else(|| host_origin(&headers))
            .unwrap_or_else(|| base_url.clone()),
        base_url,
        headers: sent,
    };

    let connection = match state.views.open(viewer, access) {
        Ok(connection) => connection,
        Err(OpenError::BadDeviceId) => {
            return err_resp(StatusCode::FORBIDDEN, "Forbidden".to_string())
        }
        Err(OpenError::Full) => {
            return err_resp(
                StatusCode::SERVICE_UNAVAILABLE,
                "Too many phones are connected. Close Roger on one of them.".to_string(),
            )
        }
        Err(OpenError::Failed(e)) => {
            eprintln!("[view] {e}");
            return err_resp(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    };
    // why: a revoke that landed before the session was stored had nothing to drop.
    if let Some(id) = device.as_deref().filter(|id| !is_active(&state, id)) {
        state.views.forget_device(id);
        return gone();
    }

    let limits = state.views.limits();
    ws.max_message_size(MAX_CLIENT_MESSAGE_BYTES)
        .max_frame_size(MAX_CLIENT_MESSAGE_BYTES)
        .on_upgrade(move |socket| run(socket, connection, revoked, limits))
}

async fn run(
    socket: WebSocket,
    connection: Connection,
    mut revoked: Option<broadcast::Receiver<()>>,
    limits: ViewLimits,
) {
    let Connection {
        attachment,
        mut ended,
        lease,
    } = connection;
    let (mut sender, mut receiver) = socket.split();
    let to_session = attachment.to_session;
    let mut from_session = attachment.from_session;

    let revocation = async {
        match revoked.as_mut() {
            Some(rx) => {
                let _ = rx.recv().await;
            }
            None => std::future::pending().await,
        }
    };
    let mut code = tokio::select! {
        biased;
        ending = &mut ended => Some(close_code(ending.unwrap_or(Ending::ShuttingDown))),
        () = revocation => Some(CLOSE_REVOKED),
        code = read_input(&mut receiver, &to_session, limits.max_silence) => code,
        code = write_frames(&mut sender, &mut from_session, limits.ping_every) => code,
    };
    if code == Some(CLOSE_SESSION_ENDED) {
        if let Ok(ending) = ended.try_recv() {
            code = Some(close_code(ending));
        }
    }
    drop((to_session, from_session, lease));

    if let Some(code) = code {
        let close = Message::Close(Some(CloseFrame {
            code,
            reason: "".into(),
        }));
        let _ = tokio::time::timeout(CLOSE_WAIT, sender.send(close)).await;
    }
}

fn close_code(ending: Ending) -> u16 {
    match ending {
        Ending::TakenOver => CLOSE_TAKEN_OVER,
        Ending::Revoked => CLOSE_REVOKED,
        Ending::ShuttingDown => CLOSE_GOING_AWAY,
    }
}

async fn read_input(
    receiver: &mut (impl Stream<Item = Result<Message, axum::Error>> + Unpin),
    to_session: &UnboundedSender<ClientMessage>,
    max_silence: Duration,
) -> Option<u16> {
    loop {
        let Ok(next) = tokio::time::timeout(max_silence, receiver.next()).await else {
            return Some(CLOSE_GOING_AWAY);
        };
        match next {
            Some(Ok(Message::Binary(bytes))) => match ClientMessage::decode(&bytes) {
                Ok(message) => {
                    if to_session.send(message).is_err() {
                        return Some(CLOSE_SESSION_ENDED);
                    }
                }
                Err(_) => return Some(CLOSE_UNREADABLE),
            },
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            Some(Ok(Message::Text(_))) => return Some(CLOSE_UNREADABLE),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
        }
    }
}

async fn write_frames(
    sender: &mut (impl Sink<Message> + Unpin),
    from_session: &mut UnboundedReceiver<ServerMessage>,
    ping_every: Duration,
) -> Option<u16> {
    let mut ping = tokio::time::interval_at(Instant::now() + ping_every, ping_every);
    loop {
        let message = tokio::select! {
            message = from_session.recv() => {
                let Some(message) = message else {
                    return Some(CLOSE_SESSION_ENDED);
                };
                // why: packing a big frame takes milliseconds, which would stall other sockets.
                let packed = tokio::task::spawn_blocking(move || message.encode()).await;
                match packed {
                    Ok(Ok(bytes)) => Message::Binary(bytes.into()),
                    Ok(Err(e)) => {
                        eprintln!("[view] could not pack a frame: {e}");
                        return Some(CLOSE_SESSION_ENDED);
                    }
                    Err(_) => return Some(CLOSE_SESSION_ENDED),
                }
            }
            _ = ping.tick() => Message::Ping(Vec::new().into()),
        };
        if sender.send(message).await.is_err() {
            return None;
        }
    }
}
