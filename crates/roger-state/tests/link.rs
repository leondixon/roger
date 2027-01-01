#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use futures_util::SinkExt;
use roger_protocol::*;
use roger_state::{
    AppState, BackendClient, ConnectionStatus, LinkEvent, DEFAULT_BACKEND_URL,
};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, Notify};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

const WAIT: Duration = Duration::from_secs(20);

struct Read {
    answer: oneshot::Sender<OrchestratorSnapshot>,
}

struct Stub {
    url: String,
    sockets: UnboundedReceiver<TcpStream>,
    reads: UnboundedReceiver<Read>,
}

async fn stub() -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (socket_tx, sockets) = unbounded_channel();
    let (read_tx, reads) = unbounded_channel();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(serve(stream, socket_tx.clone(), read_tx.clone()));
        }
    });
    Stub {
        url,
        sockets,
        reads,
    }
}

async fn serve(
    mut stream: TcpStream,
    sockets: UnboundedSender<TcpStream>,
    reads: UnboundedSender<Read>,
) {
    let mut buffer = vec![0; 4096];
    let head = loop {
        let size = stream.peek(&mut buffer).await.unwrap();
        if size == 0 {
            return;
        }
        let head = String::from_utf8_lossy(&buffer[..size]).to_lowercase();
        if head.contains("\r\n\r\n") {
            break head;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    if head.contains("upgrade: websocket") {
        let _ = sockets.send(stream);
        return;
    }
    let size = stream.read(&mut buffer).await.unwrap();
    assert!(size > 0);
    let (status, body) = if head.starts_with("get /api/orchestrator ") {
        let (answer, answered) = oneshot::channel();
        let _ = reads.send(Read { answer });
        let Ok(snapshot) = answered.await else {
            return;
        };
        ("200 OK", serde_json::to_string(&snapshot).unwrap())
    } else {
        ("404 Not Found", String::new())
    };
    let reply = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(reply.as_bytes()).await;
}

struct Client {
    state: AppState,
    events: UnboundedReceiver<LinkEvent>,
    _outbound: UnboundedSender<ClientWsMessage>,
}

fn client(url: &str) -> Client {
    let (events_tx, events) = unbounded_channel();
    let (outbound, outbound_rx) = unbounded_channel();
    let woken = Arc::new(Notify::new());
    BackendClient::new(url, None).spawn_link(
        events_tx,
        outbound_rx,
        Some(Arc::new(move || woken.notify_one())),
    );
    Client {
        state: AppState::empty_live(DEFAULT_BACKEND_URL, false),
        events,
        _outbound: outbound,
    }
}

impl Client {
    async fn apply_until(&mut self, wanted: impl Fn(&LinkEvent) -> bool) {
        loop {
            let event = timeout(WAIT, self.events.recv()).await.unwrap().unwrap();
            let found = wanted(&event);
            match event {
                LinkEvent::Status(status) => self.state.set_connection(status),
                LinkEvent::Server(event) => self.state.apply_server_event(event),
                LinkEvent::Resynced(bundle) => self.state.resync_after_reconnect(*bundle),
                LinkEvent::ResyncFailed(_) => self.state.resync_failed(),
                LinkEvent::SyncStarted => self.state.begin_resync(),
            }
            if found {
                return;
            }
        }
    }
}

fn is_connected(event: &LinkEvent) -> bool {
    matches!(event, LinkEvent::Status(ConnectionStatus::Connected))
}

fn is_reconnecting(event: &LinkEvent) -> bool {
    matches!(
        event,
        LinkEvent::Status(ConnectionStatus::Reconnecting { .. })
    )
}

async fn accept(stub: &mut Stub) -> WebSocketStream<TcpStream> {
    let stream = timeout(WAIT, stub.sockets.recv()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

async fn send(socket: &mut WebSocketStream<TcpStream>, event: ServerEvent) {
    let text = serde_json::to_string(&event).unwrap();
    socket.send(Message::Text(text.into())).await.unwrap();
}

fn task(id: &str) -> OrchTask {
    OrchTask {
        id: id.into(),
        title: format!("Thread {id}"),
        status: OrchTaskStatus::Running,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_slow_resync_does_not_undo_what_arrived_meanwhile() {
    let mut stub = stub().await;
    let mut client = client(&stub.url);
    let mut first = accept(&mut stub).await;
    client.apply_until(is_connected).await;
    first.close(None).await.unwrap();
    drop(first);
    client.apply_until(is_reconnecting).await;
    let mut second = accept(&mut stub).await;
    client.apply_until(is_connected).await;

    let read = timeout(WAIT, stub.reads.recv()).await.unwrap().unwrap();
    let older = OrchestratorSnapshot {
        tasks: vec![task("a")],
        ..Default::default()
    };
    send(
        &mut second,
        ServerEvent::OrchestratorEvent(OrchEvent::TaskCreated { task: task("c") }),
    )
    .await;
    client
        .apply_until(|event| matches!(event, LinkEvent::Server(_)))
        .await;
    read.answer.send(older).unwrap();
    client
        .apply_until(|event| matches!(event, LinkEvent::Resynced(_)))
        .await;

    assert!(client.state.task_by_id("a").is_some());
    assert!(
        client.state.task_by_id("c").is_some(),
        "the new thread vanished"
    );
}
