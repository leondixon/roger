use crate::state::AppState;
use crate::events::ServerEvent;
use crate::worker::protocol::{WorkerTerminalHubMsg, WorkerTerminalWorkerMsg};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use futures_util::{SinkExt, StreamExt};
use roger_protocol::{TerminalBufferResponse, TerminalEndReason};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;

const MAX_REMOTE_SCROLLBACK_BYTES: usize = 256 * 1024;
const WS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const RECONNECT_MIN_BACKOFF: Duration = Duration::from_secs(1);
const RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(30);
const MAX_RECONNECT_WINDOW: Duration = Duration::from_secs(600);
const OUTPUT_BATCH_MAX_BYTES: usize = 16 * 1024;

pub struct RemoteTerminalOpenParams {
    pub card_id: String,
    pub terminal_id: String,
    pub worker_url: String,
    pub worker_token: String,
}

enum OutboundCmd {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

struct LinkInner {
    terminal_id: String,
    worker_url: String,
    worker_token: String,
    scrollback: Vec<u8>,
    status: String,
    exit_code: Option<i32>,
    keeps_output: bool,
    outbound_tx: mpsc::UnboundedSender<OutboundCmd>,
    stop_tx: watch::Sender<bool>,
}

impl LinkInner {
    fn forget_output(&mut self) {
        if !self.keeps_output {
            self.scrollback.clear();
            self.scrollback.shrink_to_fit();
        }
    }
}

type LinkMap = Arc<Mutex<HashMap<String, Arc<Mutex<LinkInner>>>>>;

#[derive(Clone, Default)]
pub struct RemoteTerminalRelay {
    links: LinkMap,
}

impl RemoteTerminalRelay {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn has_terminal(&self, id: &str) -> bool {
        self.links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(id)
    }

    pub fn get_buffer(&self, id: &str) -> Option<TerminalBufferResponse> {
        let link = self
            .links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()?;
        let guard = link.lock().unwrap_or_else(|e| e.into_inner());
        Some(TerminalBufferResponse {
            id: guard.terminal_id.clone(),
            data_b64: STANDARD.encode(&guard.scrollback),
            status: guard.status.clone(),
            exit_code: guard.exit_code,
        })
    }

    pub fn write_input(&self, id: &str, data: &[u8]) -> Result<(), String> {
        let tx = {
            let links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            let link = links
                .get(id)
                .ok_or_else(|| "Remote terminal session not found".to_string())?;
            let guard = link.lock().unwrap_or_else(|e| e.into_inner());
            if guard.status != "running" {
                return Err("Remote terminal session is not running".to_string());
            }
            guard.outbound_tx.clone()
        };
        tx.send(OutboundCmd::Input(data.to_vec()))
            .map_err(|_| "Remote terminal stream is closed".to_string())
    }

    pub fn resize(&self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        let tx = {
            let links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            let link = links
                .get(id)
                .ok_or_else(|| "Remote terminal session not found".to_string())?;
            let guard = link.lock().unwrap_or_else(|e| e.into_inner());
            if guard.status != "running" {
                return Err("Remote terminal session is not running".to_string());
            }
            guard.outbound_tx.clone()
        };
        tx.send(OutboundCmd::Resize {
            cols: cols.clamp(10, 500),
            rows: rows.clamp(2, 200),
        })
        .map_err(|_| "Remote terminal stream is closed".to_string())
    }

    #[cfg(test)]
    pub(crate) fn drop_links(&self) {
        let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
        for (_, link) in links.drain() {
            let guard = link.lock().unwrap_or_else(|e| e.into_inner());
            let _ = guard.stop_tx.send(true);
        }
    }

    pub async fn close_and_delete(&self, id: &str, http: &reqwest::Client) -> bool {
        let removed = self
            .links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        let Some(link) = removed else {
            return false;
        };
        let (worker_url, worker_token, stop_tx) = {
            let mut guard = link.lock().unwrap_or_else(|e| e.into_inner());
            guard.scrollback.clear();
            guard.scrollback.shrink_to_fit();
            guard.status = "exited".to_string();
            (
                guard.worker_url.clone(),
                guard.worker_token.clone(),
                guard.stop_tx.clone(),
            )
        };
        let _ = stop_tx.send(true);
        let delete_url = format!(
            "{}/worker/terminals/{}",
            worker_url.trim_end_matches('/'),
            id
        );
        let _ = http
            .delete(&delete_url)
            .header("Authorization", format!("Bearer {worker_token}"))
            .timeout(Duration::from_secs(10))
            .send()
            .await;
        true
    }

    pub async fn open_link(
        &self,
        state: AppState,
        params: RemoteTerminalOpenParams,
    ) -> Result<(), String> {
        let (ready_tx, ready_rx) = oneshot::channel::<Result<(), String>>();
        let terminal_id = params.terminal_id.clone();
        self.spawn_link(state, params, Some(ready_tx))?;

        match ready_rx.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => {
                self.remove_and_wipe(&self.links, &terminal_id);
                Err(err)
            }
            Err(_) => Err("Remote terminal link ended before connecting".to_string()),
        }
    }

    pub fn reattach_link(
        &self,
        state: AppState,
        params: RemoteTerminalOpenParams,
    ) -> Result<(), String> {
        self.spawn_link(state, params, None)
    }

    fn spawn_link(
        &self,
        state: AppState,
        params: RemoteTerminalOpenParams,
        ready_tx: Option<oneshot::Sender<Result<(), String>>>,
    ) -> Result<(), String> {
        let ws_url = http_to_ws_terminal_url(&params.worker_url, &params.terminal_id)?;
        let (outbound_tx, outbound_rx) = mpsc::unbounded_channel();
        let (stop_tx, stop_rx) = watch::channel(false);

        let inner = Arc::new(Mutex::new(LinkInner {
            terminal_id: params.terminal_id.clone(),
            worker_url: params.worker_url.clone(),
            worker_token: params.worker_token.clone(),
            scrollback: Vec::with_capacity(8192),
            status: "running".to_string(),
            exit_code: None,
            keeps_output: false,
            outbound_tx,
            stop_tx,
        }));

        {
            let mut links = self.links.lock().unwrap_or_else(|e| e.into_inner());
            links.insert(params.terminal_id.clone(), inner.clone());
        }

        let relay = self.clone();
        tokio::spawn(async move {
            relay
                .run_link_loop(
                    state,
                    params,
                    ws_url,
                    inner,
                    outbound_rx,
                    stop_rx,
                    ready_tx,
                )
                .await;
        });
        Ok(())
    }

    fn remove_and_wipe(&self, links: &LinkMap, terminal_id: &str) {
        if let Some(link) = links
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(terminal_id)
        {
            let mut guard = link.lock().unwrap_or_else(|e| e.into_inner());
            guard.scrollback.clear();
            guard.scrollback.shrink_to_fit();
            guard.status = "exited".to_string();
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal relay loop parameters")]
    async fn run_link_loop(
        self,
        state: AppState,
        params: RemoteTerminalOpenParams,
        ws_url: String,
        inner: Arc<Mutex<LinkInner>>,
        mut outbound_rx: mpsc::UnboundedReceiver<OutboundCmd>,
        mut stop_rx: watch::Receiver<bool>,
        mut ready_tx: Option<oneshot::Sender<Result<(), String>>>,
    ) {
        let mut backoff = RECONNECT_MIN_BACKOFF;
        let mut reconnect_started_at: Option<Instant> = None;
        let mut ever_connected = ready_tx.is_none();

        loop {
            if *stop_rx.borrow() {
                break;
            }

            let mut req = match ws_url.clone().into_client_request() {
                Ok(r) => r,
                Err(err) => {
                    let msg = format!("Invalid worker terminal WebSocket request: {err}");
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err(msg));
                    }
                    break;
                }
            };
            let auth_header = match HeaderValue::from_str(&format!("Bearer {}", params.worker_token))
            {
                Ok(v) => v,
                Err(err) => {
                    let msg = format!("Invalid worker bearer header: {err}");
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err(msg));
                    }
                    break;
                }
            };
            req.headers_mut().insert("authorization", auth_header);

            let connect_res = tokio::select! {
                res = tokio::time::timeout(WS_CONNECT_TIMEOUT, tokio_tungstenite::connect_async(req)) => res,
                _ = stop_rx.changed() => break,
            };

            let ws_stream = match connect_res {
                Ok(Ok((stream, _))) => {
                    ever_connected = true;
                    backoff = RECONNECT_MIN_BACKOFF;
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Ok(()));
                    }
                    stream
                }
                Ok(Err(err)) => {
                    let is_not_found = matches!(
                        &err,
                        tokio_tungstenite::tungstenite::Error::Http(resp)
                            if resp.status().as_u16() == 404
                    );
                    let msg = format_ws_connect_error(&err);
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err(msg));
                        break;
                    }
                    if is_not_found || !ever_connected {
                        self.finish_lost(&state, &params.card_id, &params.terminal_id, &inner);
                        break;
                    }
                    let started = reconnect_started_at.get_or_insert_with(Instant::now);
                    if started.elapsed() >= MAX_RECONNECT_WINDOW {
                        self.finish_lost(&state, &params.card_id, &params.terminal_id, &inner);
                        break;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
                    continue;
                }
                Err(_) => {
                    let msg = "Worker terminal stream connection timed out".to_string();
                    if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err(msg));
                        break;
                    }
                    let started = reconnect_started_at.get_or_insert_with(Instant::now);
                    if started.elapsed() >= MAX_RECONNECT_WINDOW {
                        self.finish_lost(&state, &params.card_id, &params.terminal_id, &inner);
                        break;
                    }
                    tokio::select! {
                        _ = tokio::time::sleep(backoff) => {}
                        _ = stop_rx.changed() => break,
                    }
                    backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
                    continue;
                }
            };

            let (mut ws_sink, mut ws_source) = ws_stream.split();
            let mut exited_cleanly = false;

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = ws_sink.close().await;
                        exited_cleanly = true;
                        break;
                    }
                    cmd = outbound_rx.recv() => {
                        match cmd {
                            Some(OutboundCmd::Input(bytes)) => {
                                if ws_sink.send(Message::Binary(bytes.into())).await.is_err() {
                                    break;
                                }
                            }
                            Some(OutboundCmd::Resize { cols, rows }) => {
                                if let Ok(txt) = serde_json::to_string(&WorkerTerminalHubMsg::Resize { cols, rows }) {
                                    if ws_sink.send(Message::Text(txt.into())).await.is_err() {
                                        break;
                                    }
                                }
                            }
                            None => {
                                let _ = ws_sink.close().await;
                                exited_cleanly = true;
                                break;
                            }
                        }
                    }
                    incoming = ws_source.next() => {
                        match incoming {
                            Some(Ok(Message::Binary(bytes))) => {
                                Self::handle_output_bytes(&state, &params.terminal_id, &inner, &bytes);
                            }
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(msg) = serde_json::from_str::<WorkerTerminalWorkerMsg>(&text) {
                                    match msg {
                                        WorkerTerminalWorkerMsg::Attached { .. } => {
                                            {
                                                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                                                guard.scrollback.clear();
                                                guard.status = "running".to_string();
                                            }
                                            state.terminal_cards.on_remote_live(
                                                &state,
                                                &params.card_id,
                                                &params.terminal_id,
                                            );
                                        }
                                        WorkerTerminalWorkerMsg::Action { state: action } => {
                                            inner
                                                .lock()
                                                .unwrap_or_else(|e| e.into_inner())
                                                .keeps_output = true;
                                            state.terminal_cards.on_action_state(
                                                &state,
                                                &params.card_id,
                                                &params.terminal_id,
                                                action,
                                            );
                                        }
                                        WorkerTerminalWorkerMsg::Exit { exit_code, reason } => {
                                            {
                                                let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                                                guard.forget_output();
                                                guard.status = "exited".to_string();
                                                guard.exit_code = exit_code;
                                            }
                                            state.events.publish(ServerEvent::TerminalExit {
                                                id: params.terminal_id.clone(),
                                                exit_code,
                                            });
                                            state.terminal_cards.on_session_ended(
                                                &state,
                                                &params.card_id,
                                                &params.terminal_id,
                                                reason,
                                                exit_code,
                                            );
                                            exited_cleanly = true;
                                            break;
                                        }
                                    }
                                }
                            }
                            Some(Ok(Message::Ping(payload))) => {
                                if ws_sink.send(Message::Pong(payload)).await.is_err() {
                                    break;
                                }
                            }
                            Some(Ok(Message::Pong(_))) => {}
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                                break;
                            }
                            Some(Ok(_)) => {}
                        }
                    }
                }
            }

            if exited_cleanly || *stop_rx.borrow() {
                break;
            }

            reconnect_started_at = Some(Instant::now());
            state.terminal_cards.on_remote_reconnecting(
                &state,
                &params.card_id,
                &params.terminal_id,
            );
            tokio::select! {
                _ = tokio::time::sleep(backoff) => {}
                _ = stop_rx.changed() => break,
            }
            backoff = (backoff * 2).min(RECONNECT_MAX_BACKOFF);
        }

        let keeps_output = {
            let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.keeps_output && guard.status == "exited" && !*stop_rx.borrow()
        };
        if !keeps_output {
            self.remove_and_wipe(&self.links, &params.terminal_id);
        }
    }

    fn handle_output_bytes(
        state: &AppState,
        terminal_id: &str,
        inner: &Arc<Mutex<LinkInner>>,
        bytes: &[u8],
    ) {
        if bytes.is_empty() {
            return;
        }
        {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.scrollback.extend_from_slice(bytes);
            if guard.scrollback.len() > MAX_REMOTE_SCROLLBACK_BYTES {
                let excess = guard.scrollback.len() - MAX_REMOTE_SCROLLBACK_BYTES;
                guard.scrollback.drain(0..excess);
            }
        }
        for chunk in bytes.chunks(OUTPUT_BATCH_MAX_BYTES) {
            state.events.publish(ServerEvent::TerminalOutput {
                id: terminal_id.to_string(),
                data_b64: STANDARD.encode(chunk),
            });
        }
    }

    fn finish_lost(
        &self,
        state: &AppState,
        card_id: &str,
        terminal_id: &str,
        inner: &Arc<Mutex<LinkInner>>,
    ) {
        {
            let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.forget_output();
            guard.status = "exited".to_string();
            guard.exit_code = None;
        }
        state.events.publish(ServerEvent::TerminalExit {
            id: terminal_id.to_string(),
            exit_code: None,
        });
        state.terminal_cards.on_session_ended(
            state,
            card_id,
            terminal_id,
            TerminalEndReason::LinkLost,
            None,
        );
    }
}

pub fn http_to_ws_terminal_url(http_url: &str, terminal_id: &str) -> Result<String, String> {
    let mut parsed = reqwest::Url::parse(http_url.trim())
        .map_err(|e| format!("Invalid worker URL '{http_url}': {e}"))?;
    let ws_scheme = match parsed.scheme() {
        "https" => "wss",
        "http" => "ws",
        other => return Err(format!("Unsupported worker URL scheme: {other}")),
    };
    parsed
        .set_scheme(ws_scheme)
        .map_err(|_| "Failed to switch worker URL scheme to WebSocket".to_string())?;
    parsed.set_path(&format!("/worker/terminals/{terminal_id}/stream"));
    parsed.set_query(None);
    Ok(parsed.to_string())
}

fn format_ws_connect_error(err: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match err {
        Error::Http(resp) => format!("Worker rejected terminal stream (HTTP {})", resp.status()),
        Error::Io(io_err) => format!("Worker terminal stream failed: {io_err}"),
        other => format!("Worker terminal stream failed: {other}"),
    }
}
