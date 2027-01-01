use super::view_sessions::{AttachSession, SpawnSession, ViewLimits, ViewSessions};
use crate::devices_tests::{start_custom, status_of, Hub, MASTER};
use axum::http::StatusCode;
use futures_util::{SinkExt, StreamExt};
use roger_core::{Color, Size};
use roger_phone::wire::{
    ClientMessage, Frame, PaintPatch, ServerMessage, Status, MAX_CLIENT_MESSAGE_BYTES,
    WIRE_VERSION,
};
use roger_phone::{Attachment, SessionConfig};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

type PhoneSide = (UnboundedReceiver<ClientMessage>, UnboundedSender<ServerMessage>);

const WAIT: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct Started {
    backend: Option<(String, Vec<(String, String)>)>,
    public_origin: String,
    prefs_dir: PathBuf,
}

#[derive(Clone, Default)]
struct Fake {
    started: Arc<Mutex<Vec<Started>>>,
    alive: Arc<AtomicUsize>,
}

fn echo(session: usize, seq: u64) -> ServerMessage {
    ServerMessage::Frame(Box::new(Frame {
        seq,
        background: Color::rgb(0.0, 0.0, 0.0),
        paint: PaintPatch::default(),
        surfaces: Vec::new(),
        caret: None,
        text_fields: Vec::new(),
        status: Status {
            connection: format!("session {session}"),
            ..Status::default()
        },
    }))
}

impl Fake {
    fn spawner(&self) -> SpawnSession {
        let fake = self.clone();
        Arc::new(move |config| Ok(fake.spawn(config)))
    }

    fn spawn(&self, config: SessionConfig) -> AttachSession {
        let started = Started {
            backend: config.backend.map(|b| (b.base_url, b.headers)),
            public_origin: config.public_origin,
            prefs_dir: config.prefs_dir,
        };
        let saves_to = started.backend.is_some().then(|| started.prefs_dir.clone());
        let session = {
            let mut all = self.started.lock().unwrap();
            all.push(started);
            all.len()
        };
        let alive = self.alive.clone();
        alive.fetch_add(1, Ordering::SeqCst);
        let (sides, mut attached) = unbounded_channel();
        tokio::spawn(async move {
            let mut phone: Option<PhoneSide> = None;
            let mut seq = 0;
            loop {
                let message = async {
                    match phone.as_mut() {
                        Some((from_phone, _)) => from_phone.recv().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    side = attached.recv() => match side {
                        Some(side) => phone = Some(side),
                        None => break,
                    },
                    message = message => match (message, phone.as_ref()) {
                        (Some(_), Some((_, to_phone))) => {
                            seq += 1;
                            let _ = to_phone.send(echo(session, seq));
                        }
                        _ => phone = None,
                    },
                }
            }
            if let Some(dir) = saves_to {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("prefs.json"), "{}").unwrap();
            }
            alive.fetch_sub(1, Ordering::SeqCst);
        });
        Box::new(move || {
            let (to_session, from_phone) = unbounded_channel();
            let (to_phone, from_session) = unbounded_channel();
            sides.send((from_phone, to_phone)).ok()?;
            Some(Attachment {
                to_session,
                from_session,
            })
        })
    }

    fn started(&self) -> Vec<Started> {
        self.started.lock().unwrap().clone()
    }

    fn alive(&self) -> usize {
        self.alive.load(Ordering::SeqCst)
    }
}

async fn hub_with(token: &str, limits: ViewLimits) -> (Hub, Fake) {
    let fake = Fake::default();
    let spawn = fake.spawner();
    let hub = start_custom(token, |state| {
        state.views = ViewSessions::configured(state.data_dir.clone(), spawn, limits);
    })
    .await;
    (hub, fake)
}

async fn hub() -> (Hub, Fake) {
    hub_with(MASTER, ViewLimits::default()).await
}

async fn connect(hub: &Hub, query: &str, headers: &[(&'static str, &str)]) -> Result<Socket, WsError> {
    let mut request = format!("ws://{}/api/view{query}", hub.addr)
        .into_client_request()
        .unwrap();
    for (name, value) in headers {
        request.headers_mut().insert(*name, value.parse().unwrap());
    }
    tokio_tungstenite::connect_async(request).await.map(|(s, _)| s)
}

async fn connect_phone(hub: &Hub, cookie: &str) -> Socket {
    connect(hub, "", &[("cookie", cookie), ("origin", &hub.origin())])
        .await
        .unwrap()
}

async fn refused(hub: &Hub, query: &str, headers: &[(&'static str, &str)]) -> StatusCode {
    status_of(connect(hub, query, headers).await.unwrap_err())
}

fn hello() -> Message {
    let hello = ClientMessage::Hello {
        version: WIRE_VERSION,
        viewport: Size::new(390.0, 844.0),
    };
    Message::Binary(hello.encode().unwrap().into())
}

async fn next_frame(socket: &mut Socket) -> Frame {
    tokio::time::timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Binary(bytes))) => match ServerMessage::decode(&bytes).unwrap() {
                    ServerMessage::Frame(frame) => break *frame,
                    other => panic!("expected a frame, got {other:?}"),
                },
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                other => panic!("expected a frame, got {other:?}"),
            }
        }
    })
    .await
    .expect("no frame arrived")
}

async fn say_hello(socket: &mut Socket) -> String {
    socket.send(hello()).await.unwrap();
    next_frame(socket).await.status.connection
}

async fn close_code(socket: &mut Socket) -> Option<u16> {
    tokio::time::timeout(WAIT, async {
        loop {
            match socket.next().await {
                Some(Ok(Message::Close(frame))) => break frame.map(|f| f.code.into()),
                None | Some(Err(_)) => break None,
                Some(Ok(_)) => {}
            }
        }
    })
    .await
    .expect("the socket stayed open")
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    tokio::time::timeout(WAIT, async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never happened: {what}"));
}

async fn revoke(hub: &Hub, device: &str) {
    let resp = hub
        .client
        .delete(hub.url(&format!("/api/devices/{device}")))
        .bearer_auth(MASTER)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn only_a_paired_phone_on_an_allowed_origin_gets_in() {
    let (hub, fake) = hub().await;
    let origin = hub.origin();
    assert_eq!(refused(&hub, "", &[("origin", &origin)]).await, StatusCode::UNAUTHORIZED);

    let (_, cookie) = hub.pair().await;
    assert_eq!(refused(&hub, "", &[("cookie", &cookie)]).await, StatusCode::FORBIDDEN);
    let foreign = [("cookie", cookie.as_str()), ("origin", "https://evil.example")];
    assert_eq!(refused(&hub, "", &foreign).await, StatusCode::FORBIDDEN);

    let dir = hub.state.data_dir.to_string_lossy().to_string();
    let agent = hub.state.session_tokens.mint("chat-1", "claude", &dir).token;
    let bearer = format!("Bearer {agent}");
    assert_eq!(refused(&hub, "", &[("authorization", &bearer)]).await, StatusCode::FORBIDDEN);
    assert!(fake.started().is_empty());

    let mut socket = connect_phone(&hub, &cookie).await;
    assert_eq!(say_hello(&mut socket).await, "session 1");
}

#[tokio::test]
async fn a_tokenless_backend_refuses_pages_from_other_sites() {
    let (hub, fake) = hub_with("", ViewLimits::default()).await;
    for origin in ["https://evil.example", "null"] {
        assert_eq!(refused(&hub, "", &[("origin", origin)]).await, StatusCode::FORBIDDEN);
        assert_eq!(refused(&hub, "?demo=1", &[("origin", origin)]).await, StatusCode::FORBIDDEN);
    }
    assert!(fake.started().is_empty());

    let mut socket = connect(&hub, "", &[]).await.unwrap();
    assert_eq!(say_hello(&mut socket).await, "session 1");
    let started = &fake.started()[0];
    assert_eq!(started.public_origin, hub.origin());
    assert_eq!(
        started.backend,
        Some((hub.origin(), vec![("origin".to_string(), hub.origin())]))
    );
    assert_eq!(started.prefs_dir, hub.state.data_dir.join("phone-views/local"));

    drop(socket);
    until("the session ends with its socket", || fake.alive() == 0).await;
    assert_eq!(hub.state.views.count(), 0);
}

#[tokio::test]
async fn a_session_gets_the_callers_credentials_and_no_others() {
    let (hub, fake) = hub().await;
    let (device, cookie) = hub.pair().await;
    let crowded = format!("theme=dark; {cookie}; other=1");
    let headers = [
        ("cookie", crowded.as_str()),
        ("origin", &hub.origin()),
        ("authorization", "Bearer wrong"),
    ];
    let _phone = connect(&hub, "", &headers).await.unwrap();
    let phone = fake.started().pop().unwrap();
    let (base_url, sent) = phone.backend.unwrap();
    assert_eq!(base_url, hub.origin());
    assert_eq!(
        sent,
        [("cookie".to_string(), cookie), ("origin".to_string(), hub.origin())]
    );
    assert_eq!(phone.public_origin, hub.origin());
    assert_eq!(phone.prefs_dir, hub.state.data_dir.join("phone-views").join(device));

    let mut write = hub
        .client
        .patch(format!("{base_url}/api/settings"))
        .json(&json!({ "theme": "dark" }));
    for (name, value) in &sent {
        write = write.header(name, value);
    }
    assert_eq!(write.send().await.unwrap().status(), StatusCode::OK);

    let bearer = format!("Bearer {MASTER}");
    let _by_header = connect(&hub, "", &[("authorization", &bearer)]).await.unwrap();
    let _by_query = connect(&hub, &format!("?token={MASTER}"), &[]).await.unwrap();
    for own in &fake.started()[1..] {
        assert_eq!(
            own.backend.as_ref().unwrap().1[0],
            ("authorization".to_string(), bearer.clone())
        );
    }
}

#[tokio::test]
async fn a_second_connection_takes_the_session_over() {
    let (hub, fake) = hub().await;
    let (_, cookie) = hub.pair().await;
    let mut first = connect_phone(&hub, &cookie).await;
    assert_eq!(say_hello(&mut first).await, "session 1");
    let mut second = connect_phone(&hub, &cookie).await;
    assert_eq!(close_code(&mut first).await, Some(4000));
    assert_eq!(say_hello(&mut second).await, "session 1");
    assert_eq!(fake.started().len(), 1);
    assert_eq!(hub.state.views.count(), 1);
}

#[tokio::test]
async fn a_reconnect_finds_its_session_until_the_grace_period_ends() {
    let (hub, _fake) = hub().await;
    let (_, cookie) = hub.pair().await;
    let mut socket = connect_phone(&hub, &cookie).await;
    assert_eq!(say_hello(&mut socket).await, "session 1");
    socket.close(None).await.unwrap();
    assert_eq!(say_hello(&mut connect_phone(&hub, &cookie).await).await, "session 1");

    let brief = ViewLimits {
        keep_detached: Duration::from_millis(50),
        ..ViewLimits::default()
    };
    let (hub, fake) = hub_with(MASTER, brief).await;
    let (_, cookie) = hub.pair().await;
    let mut socket = connect_phone(&hub, &cookie).await;
    assert_eq!(say_hello(&mut socket).await, "session 1");
    drop(socket);
    until("the session is dropped", || fake.alive() == 0).await;
    assert_eq!(say_hello(&mut connect_phone(&hub, &cookie).await).await, "session 2");
}

#[tokio::test]
async fn a_new_public_origin_starts_a_new_session() {
    let (hub, fake) = hub().await;
    let (_, cookie) = hub.pair().await;
    let mut first = connect_phone(&hub, &cookie).await;
    let moved = [
        ("cookie", cookie.as_str()),
        ("origin", "https://phone.example"),
        ("x-forwarded-host", "phone.example"),
    ];
    let mut second = connect(&hub, "", &moved).await.unwrap();
    assert_eq!(close_code(&mut first).await, Some(4000));
    assert_eq!(say_hello(&mut second).await, "session 2");
    assert_eq!(fake.started()[1].public_origin, "https://phone.example");
    until("the first session ends", || fake.alive() == 1).await;
}

#[tokio::test]
async fn a_session_that_died_is_replaced_once() {
    let calls = Arc::new(AtomicUsize::new(0));
    let fake = Fake::default();
    let counted = calls.clone();
    let healthy = fake.clone();
    let spawn: SpawnSession = Arc::new(move |config| {
        let attach = healthy.spawn(config);
        if counted.fetch_add(1, Ordering::SeqCst) > 0 {
            return Ok(attach);
        }
        let used = AtomicUsize::new(0);
        Ok(Box::new(move || (used.fetch_add(1, Ordering::SeqCst) == 0).then(&attach)?) as AttachSession)
    });
    let hub = start_custom(MASTER, |state| {
        state.views =
            ViewSessions::configured(state.data_dir.clone(), spawn, ViewLimits::default());
    })
    .await;
    let (_, cookie) = hub.pair().await;
    drop(connect_phone(&hub, &cookie).await);
    assert_eq!(say_hello(&mut connect_phone(&hub, &cookie).await).await, "session 2");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn revoking_ends_the_session_and_deletes_its_folder() {
    for attached in [true, false] {
        let (hub, fake) = hub().await;
        let (device, cookie) = hub.pair().await;
        let folder = hub.state.data_dir.join("phone-views").join(&device);
        let mut socket = connect_phone(&hub, &cookie).await;
        say_hello(&mut socket).await;
        assert!(folder.is_dir());
        if !attached {
            socket.close(None).await.unwrap();
            close_code(&mut socket).await;
        }

        revoke(&hub, &device).await;
        assert_eq!(hub.state.views.count(), 0);
        if attached {
            assert_eq!(close_code(&mut socket).await, Some(1008));
        }
        until("the session ends", || fake.alive() == 0).await;
        until("the folder is gone", || !folder.exists()).await;
        assert_eq!(
            refused(&hub, "", &[("cookie", &cookie), ("origin", &hub.origin())]).await,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[tokio::test]
async fn a_demo_leaves_nothing_behind() {
    let (hub, fake) = hub().await;
    let (_, cookie) = hub.pair().await;
    let headers = [("cookie", cookie.as_str()), ("origin", &hub.origin())];
    let mut socket = connect(&hub, "?demo=1", &headers).await.unwrap();
    assert_eq!(say_hello(&mut socket).await, "session 1");
    assert!(fake.started()[0].backend.is_none());
    drop(socket);
    until("the demo ends", || fake.alive() == 0).await;
    assert_eq!(hub.state.views.count(), 0);
    assert!(!hub.state.data_dir.join("phone-views").exists());
}

#[tokio::test]
async fn a_full_backend_drops_the_longest_detached_session_or_refuses() {
    let one = ViewLimits {
        max_sessions: 1,
        ..ViewLimits::default()
    };
    let (hub, fake) = hub_with(MASTER, one).await;
    let (_, first) = hub.pair().await;
    let (_, second) = hub.pair().await;
    let mut socket = connect_phone(&hub, &first).await;
    let headers = [("cookie", second.as_str()), ("origin", &hub.origin())];
    assert_eq!(refused(&hub, "", &headers).await, StatusCode::SERVICE_UNAVAILABLE);

    socket.close(None).await.unwrap();
    close_code(&mut socket).await;
    assert_eq!(say_hello(&mut connect_phone(&hub, &second).await).await, "session 2");
    until("the detached session ends", || fake.alive() == 1).await;
}

#[tokio::test]
async fn unreadable_messages_close_the_socket() {
    let (hub, _fake) = hub().await;
    let (_, cookie) = hub.pair().await;
    for junk in [
        Message::Binary(vec![0xff; 64].into()),
        Message::Text("hello".into()),
    ] {
        let mut socket = connect_phone(&hub, &cookie).await;
        socket.send(junk).await.unwrap();
        assert_eq!(close_code(&mut socket).await, Some(1003));
    }
    let mut socket = connect_phone(&hub, &cookie).await;
    let _ = socket
        .send(Message::Binary(vec![0; MAX_CLIENT_MESSAGE_BYTES + 1].into()))
        .await;
    close_code(&mut socket).await;
}

#[tokio::test]
async fn a_silent_phone_is_let_go_and_an_idle_one_is_kept() {
    let quick = ViewLimits {
        ping_every: Duration::from_millis(100),
        max_silence: Duration::from_millis(1000),
        ..ViewLimits::default()
    };
    let (hub, fake) = hub_with("", quick).await;
    let _silent = connect(&hub, "", &[]).await.unwrap();
    let mut idle = connect(&hub, "", &[]).await.unwrap();
    let pongs = tokio::time::timeout(Duration::from_millis(2500), async {
        while let Some(Ok(_)) = idle.next().await {}
    });
    assert!(pongs.await.is_err(), "a phone that answers pings was let go");
    until("the silent phone is let go", || fake.alive() == 1).await;
}

#[tokio::test]
async fn an_open_view_does_not_hold_up_shutdown() {
    let (hub, fake) = hub_with("", ViewLimits::default()).await;
    let app = crate::build_app(hub.state.clone(), Arc::new(String::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let views = hub.state.views.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = stopped.await;
                views.close();
            })
            .await
    });
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/api/view"))
        .await
        .unwrap();
    say_hello(&mut socket).await;
    stop.send(()).unwrap();
    assert_eq!(close_code(&mut socket).await, Some(1001));
    tokio::time::timeout(WAIT, server)
        .await
        .expect("the server kept running")
        .unwrap()
        .unwrap();
    until("the session ends", || fake.alive() == 0).await;
}

#[tokio::test]
async fn a_session_calls_the_address_the_backend_listens_on() {
    let (hub, _fake) = hub().await;
    for (bound, expected) in [
        ("0.0.0.0:4100", "http://127.0.0.1:4100"),
        ("[::]:4100", "http://127.0.0.1:4100"),
        ("127.0.0.1:4100", "http://127.0.0.1:4100"),
        ("100.64.0.9:4100", "http://100.64.0.9:4100"),
        ("[fd7a::9]:4100", "http://[fd7a::9]:4100"),
        ("127.0.0.1:80", "http://127.0.0.1"),
    ] {
        hub.state.views.set_address(bound.parse().unwrap());
        assert_eq!(hub.state.views.base_url(), expected);
    }
}

#[tokio::test]
async fn a_paired_phone_sees_the_real_ui_connect() {
    let hub = start_custom(MASTER, |_| {}).await;
    let (_, cookie) = hub.pair().await;
    let mut socket = connect_phone(&hub, &cookie).await;
    socket.send(hello()).await.unwrap();
    let mut painted = roger_core::PaintList::default();
    let connected = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let frame = next_frame(&mut socket).await;
            frame.paint.apply(&mut painted).unwrap();
            let ack = ClientMessage::Painted { seq: frame.seq };
            socket
                .send(Message::Binary(ack.encode().unwrap().into()))
                .await
                .unwrap();
            if frame.status.connection == "Connected" && painted.commands.len() > 20 {
                break;
            }
        }
    });
    connected.await.expect("the phone never showed a connected UI");
}
