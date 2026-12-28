use super::socket::{
    parse_server_event, reconnect_backoff_ms, LinkEvent, WakeCallback, CONNECT_TIMEOUT,
    HEARTBEAT_INTERVAL, PONG_TIMEOUT, RESYNC_ATTEMPTS,
};
use super::BackendClient;
use crate::ConnectionStatus;
use futures_util::future::{abortable, select, AbortHandle, Either};
use gloo_timers::future::sleep;
use roger_protocol::ClientWsMessage;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{CloseEvent, Event, MessageEvent, WebSocket};
use web_time::Instant;

pub type LinkHandle = AbortHandle;

const TICK: Duration = Duration::from_secs(1);

enum Incoming {
    Open,
    Text(String),
    Closed,
}

struct Connection {
    socket: WebSocket,
    incoming: UnboundedReceiver<Incoming>,
    _callbacks: Vec<Closure<dyn FnMut(JsValue)>>,
}

impl Connection {
    fn open(url: &str) -> Result<Self, String> {
        let socket = WebSocket::new(url).map_err(|error| format!("{error:?}"))?;
        let (tx, incoming) = unbounded_channel();
        let mut callbacks = Vec::new();
        let mut listen = |name: &str, handler: Box<dyn FnMut(JsValue)>| {
            let closure = Closure::<dyn FnMut(JsValue)>::new(handler);
            let handler = Some(closure.as_ref().unchecked_ref());
            match name {
                "open" => socket.set_onopen(handler),
                "message" => socket.set_onmessage(handler),
                "close" => socket.set_onclose(handler),
                _ => socket.set_onerror(handler),
            }
            callbacks.push(closure);
        };
        let sender: UnboundedSender<Incoming> = tx.clone();
        listen(
            "open",
            Box::new(move |_: JsValue| {
                let _ = sender.send(Incoming::Open);
            }),
        );
        let sender = tx.clone();
        listen(
            "message",
            Box::new(move |event: JsValue| {
                let event: MessageEvent = event.unchecked_into();
                if let Some(text) = event.data().as_string() {
                    let _ = sender.send(Incoming::Text(text));
                }
            }),
        );
        let sender = tx.clone();
        listen(
            "close",
            Box::new(move |event: JsValue| {
                let _: CloseEvent = event.unchecked_into();
                let _ = sender.send(Incoming::Closed);
            }),
        );
        let sender = tx;
        listen(
            "error",
            Box::new(move |event: JsValue| {
                let _: Event = event.unchecked_into();
                let _ = sender.send(Incoming::Closed);
            }),
        );
        Ok(Self {
            socket,
            incoming,
            _callbacks: callbacks,
        })
    }

    async fn opened(&mut self, timeout: Duration) -> bool {
        loop {
            let next = Box::pin(self.incoming.recv());
            match select(next, Box::pin(sleep(timeout))).await {
                Either::Left((Some(Incoming::Open), _)) => return true,
                Either::Left((Some(Incoming::Text(_)), _)) => {}
                Either::Left(_) | Either::Right(_) => return false,
            }
        }
    }

    fn send(&self, message: &ClientWsMessage) -> bool {
        let text = serde_json::to_string(message).expect("socket messages serialize");
        self.socket.send_with_str(&text).is_ok()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        self.socket.set_onerror(None);
        let _ = self.socket.close();
    }
}

async fn pump(
    mut connection: Connection,
    outbound: &mut UnboundedReceiver<ClientWsMessage>,
    report: &impl Fn(LinkEvent) -> bool,
) -> bool {
    let mut last_ping = Instant::now();
    let mut pong_deadline: Option<Instant> = None;
    loop {
        let event = {
            let incoming = Box::pin(connection.incoming.recv());
            let queued = Box::pin(outbound.recv());
            let tick = Box::pin(sleep(TICK));
            match select(select(incoming, queued), tick).await {
                Either::Left((Either::Left((incoming, _)), _)) => Pumped::Incoming(incoming),
                Either::Left((Either::Right((queued, _)), _)) => Pumped::Outbound(queued),
                Either::Right(_) => Pumped::Tick,
            }
        };
        match event {
            Pumped::Incoming(Some(Incoming::Text(text))) => {
                pong_deadline = None;
                if let Some(event) = parse_server_event(&text) {
                    if !report(LinkEvent::Server(event)) {
                        return false;
                    }
                }
            }
            Pumped::Incoming(Some(Incoming::Open)) => {}
            Pumped::Incoming(Some(Incoming::Closed) | None) => return true,
            Pumped::Outbound(Some(message)) => {
                if !connection.send(&message) {
                    return true;
                }
            }
            Pumped::Outbound(None) => return false,
            Pumped::Tick => {
                let now = Instant::now();
                if pong_deadline.is_some_and(|deadline| now >= deadline) {
                    tracing::warn!("live socket heartbeat timed out; reconnecting");
                    return true;
                }
                if now.duration_since(last_ping) >= HEARTBEAT_INTERVAL {
                    if !connection.send(&ClientWsMessage::Ping) {
                        return true;
                    }
                    last_ping = now;
                    pong_deadline.get_or_insert(now + PONG_TIMEOUT);
                }
            }
        }
    }
}

enum Pumped {
    Incoming(Option<Incoming>),
    Outbound(Option<ClientWsMessage>),
    Tick,
}

impl BackendClient {
    /// why: reloads state after each gap, and ends once `events` or `outbound` is dropped.
    pub fn spawn_link(
        &self,
        events: UnboundedSender<LinkEvent>,
        mut outbound: UnboundedReceiver<ClientWsMessage>,
        wake: Option<WakeCallback>,
    ) -> LinkHandle {
        let client = self.clone();
        let report = move |event: LinkEvent| {
            let delivered = events.send(event).is_ok();
            if let Some(wake) = &wake {
                wake();
            }
            delivered
        };
        let (task, handle) = abortable(async move {
            let ws_url = client.ws_url();
            let mut attempt: u32 = 0;
            let mut resync_task: Option<AbortHandle> = None;
            loop {
                let status = if attempt == 0 {
                    ConnectionStatus::Connecting
                } else {
                    ConnectionStatus::Reconnecting { attempt }
                };
                if !report(LinkEvent::Status(status)) {
                    abort(&mut resync_task);
                    return;
                }
                let mut connection = Connection::open(&ws_url).ok();
                let opened = match connection.as_mut() {
                    Some(connection) => connection.opened(CONNECT_TIMEOUT).await,
                    None => false,
                };
                match connection.filter(|_| opened) {
                    Some(connection) => {
                        if !report(LinkEvent::Status(ConnectionStatus::Connected)) {
                            abort(&mut resync_task);
                            return;
                        }
                        if attempt > 0 {
                            abort(&mut resync_task);
                            resync_task = Some(spawn_resync(client.clone(), report.clone()));
                        }
                        let keep_going = pump(connection, &mut outbound, &report).await;
                        abort(&mut resync_task);
                        if !keep_going {
                            return;
                        }
                        attempt = 1;
                    }
                    None => {
                        if attempt == 0
                            && !report(LinkEvent::Status(ConnectionStatus::Offline(
                                "Roger's backend isn't responding. Check Roger is running, then retry."
                                    .into(),
                            )))
                        {
                            return;
                        }
                        attempt = attempt.saturating_add(1);
                    }
                }
                sleep(Duration::from_millis(reconnect_backoff_ms(
                    attempt.saturating_sub(1),
                )))
                .await;
            }
        });
        wasm_bindgen_futures::spawn_local(async move {
            let _ = task.await;
        });
        handle
    }
}

fn abort(task: &mut Option<AbortHandle>) {
    if let Some(task) = task.take() {
        task.abort();
    }
}

fn spawn_resync(
    client: BackendClient,
    report: impl Fn(LinkEvent) -> bool + 'static,
) -> AbortHandle {
    let (task, handle) = abortable(async move {
        let mut last_error = String::new();
        for try_idx in 0..RESYNC_ATTEMPTS {
            match client.fetch_bootstrap().await {
                Ok(bundle) => {
                    report(LinkEvent::Resynced(Box::new(bundle)));
                    return;
                }
                Err(error) => {
                    last_error = error.to_string();
                    if try_idx + 1 < RESYNC_ATTEMPTS {
                        let delay = 500u64.saturating_mul(1u64 << try_idx);
                        sleep(Duration::from_millis(delay.min(4_000))).await;
                    }
                }
            }
        }
        report(LinkEvent::ResyncFailed(last_error));
    });
    wasm_bindgen_futures::spawn_local(async move {
        let _ = task.await;
    });
    handle
}
