#![expect(clippy::unwrap_used, reason = "integration test helpers")]
use roger_core::{
    InputEvent, Modifiers, PaintCommand, PaintList, Point, PointerButton, Rect, Size,
};
use roger_phone::wire::{ClientMessage, Frame, ServerMessage, WIRE_VERSION};
use roger_phone::{spawn, Attachment, BackendAccess, SessionConfig, SessionHandle};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(20);
const QUIET: Duration = Duration::from_millis(400);
const NOTICE: Duration = Duration::from_secs(9);
const PHONE: Size = Size {
    width: 390.0,
    height: 844.0,
};
const NEW_THREAD: Point = Point { x: 360.0, y: 22.0 };

fn demo(dir: &Path) -> SessionHandle {
    session(dir, None)
}

fn live(dir: &Path, base_url: String) -> SessionHandle {
    let headers = vec![("Cookie".to_owned(), "roger=phone-1".to_owned())];
    session(dir, Some(BackendAccess { base_url, headers }))
}

fn session(dir: &Path, backend: Option<BackendAccess>) -> SessionHandle {
    spawn(SessionConfig {
        backend,
        public_origin: "https://phone.test".to_owned(),
        prefs_dir: dir.to_owned(),
    })
    .unwrap()
}

fn tap(point: Point) -> [InputEvent; 2] {
    let button = PointerButton::Primary;
    [
        InputEvent::PointerDown {
            point,
            button,
            modifiers: Modifiers::default(),
        },
        InputEvent::PointerUp { point, button },
    ]
}

fn middle(rect: Rect) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

struct Phone {
    link: Attachment,
    shown: PaintList,
    text_fields: Vec<Rect>,
}

impl Phone {
    fn open(session: &SessionHandle) -> Self {
        let phone = Self {
            link: session.attach().unwrap(),
            shown: PaintList::default(),
            text_fields: Vec::new(),
        };
        phone.send(ClientMessage::Hello {
            version: WIRE_VERSION,
            viewport: PHONE,
        });
        phone
    }

    fn send(&self, message: ClientMessage) {
        self.link.to_session.send(message).unwrap();
    }

    fn input(&self, events: impl Into<Vec<InputEvent>>) {
        self.send(ClientMessage::Input(events.into()));
    }

    fn painted(&self, seq: u64) {
        self.send(ClientMessage::Painted { seq });
    }

    async fn frame_within(&mut self, wait: Duration) -> Option<Frame> {
        let message = timeout(wait, self.link.from_session.recv()).await.ok()?;
        let ServerMessage::Frame(frame) = message.unwrap() else {
            panic!("expected a frame");
        };
        frame.paint.clone().apply(&mut self.shown).unwrap();
        self.text_fields.clone_from(&frame.text_fields);
        Some(*frame)
    }

    async fn frame(&mut self) -> Frame {
        self.frame_within(WAIT).await.expect("a frame arrives")
    }

    async fn frame_where(&mut self, wanted: impl Fn(&Frame) -> bool) -> Frame {
        loop {
            let frame = self.frame().await;
            if wanted(&frame) {
                return frame;
            }
            self.painted(frame.seq);
        }
    }

    async fn settle(&mut self) {
        while let Some(frame) = self.frame_within(QUIET).await {
            self.painted(frame.seq);
        }
    }

    fn texts(&self) -> Vec<(&str, Rect)> {
        self.shown
            .commands
            .iter()
            .filter_map(|command| match command {
                PaintCommand::Text { text, bounds, .. } => Some((text.as_str(), *bounds)),
                _ => None,
            })
            .collect()
    }

    fn shows(&self, wanted: &str) -> bool {
        self.texts().iter().any(|(text, _)| *text == wanted)
    }

    fn find(&self, wanted: &str) -> Point {
        let texts = self.texts();
        let found = texts.iter().rev().find(|(text, _)| *text == wanted);
        middle(found.unwrap_or_else(|| panic!("no {wanted:?} in {texts:?}")).1)
    }

    async fn tap_text(&mut self, text: &str) {
        self.input(tap(self.find(text)));
        self.settle().await;
    }
}

#[tokio::test]
async fn a_tap_changes_the_screen_and_an_idle_screen_stays_quiet() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut phone = Phone::open(&session);
    let first = phone.frame().await;
    assert!(!first.paint.commands.is_empty());
    assert_eq!((first.paint.keep_head, first.paint.keep_tail), (0, 0));
    phone.painted(first.seq);
    phone.settle().await;
    let before = phone.shown.clone();

    phone.tap_text("More").await;
    assert_ne!(phone.shown, before);
    assert!(phone.shows("Settings"));

    phone.send(ClientMessage::Resize(PHONE));
    let again = phone.frame_within(QUIET).await;
    assert!(again.is_none(), "{again:?}");
}

#[tokio::test]
async fn input_is_applied_in_order_while_a_frame_is_unpainted() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut phone = Phone::open(&session);
    phone.settle().await;
    let more = phone.find("More");
    phone.tap_text("More").await;
    let models = phone.find("Models");
    phone.tap_text("Threads").await;

    phone.input(tap(phone.find("Orbit")));
    let unpainted = phone.frame().await;
    phone.input(tap(more));
    phone.input(tap(models));
    assert!(phone.frame_within(QUIET).await.is_none());

    phone.painted(unpainted.seq);
    phone.settle().await;
    assert!(phone.shows("Connect your AI engines"), "{:?}", phone.texts());
}

#[tokio::test]
async fn a_new_attachment_takes_over_where_the_user_was() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut first = Phone::open(&session);
    first.settle().await;
    first.tap_text("More").await;
    first.input([tap(first.find("Slack"))[0].clone()]);
    first.settle().await;

    let mut second = Phone::open(&session);
    let full = second.frame().await;
    assert_eq!((full.paint.keep_head, full.paint.keep_tail), (0, 0));
    second.painted(full.seq);
    second.settle().await;
    assert!(second.shows("Settings") && second.shows("Models"));
    assert!(timeout(WAIT, first.link.from_session.recv())
        .await
        .unwrap()
        .is_none());

    drop(second);
    let mut third = Phone::open(&session);
    third.settle().await;
    assert!(third.shows("Settings") && third.shows("Models"));
}

#[tokio::test]
async fn another_version_is_told_and_let_go() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut link = session.attach().unwrap();
    link.to_session
        .send(ClientMessage::Hello {
            version: WIRE_VERSION + 1,
            viewport: PHONE,
        })
        .unwrap();
    let answer = timeout(WAIT, link.from_session.recv()).await.unwrap();
    let version = WIRE_VERSION;
    assert_eq!(answer, Some(ServerMessage::Outdated { version }));
    assert_eq!(timeout(WAIT, link.from_session.recv()).await.unwrap(), None);

    let mut eager = session.attach().unwrap();
    eager.to_session.send(ClientMessage::Input(Vec::new())).unwrap();
    assert_eq!(timeout(WAIT, eager.from_session.recv()).await.unwrap(), None);
}

#[tokio::test]
async fn a_size_no_screen_has_is_brought_into_range() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut phone = Phone::open(&session);
    phone.settle().await;
    phone.send(ClientMessage::Resize(Size::new(f32::NAN, f32::INFINITY)));
    phone.settle().await;
    phone.send(ClientMessage::Resize(PHONE));
    phone.settle().await;
    assert!(phone.shows("More"));
}

#[tokio::test]
async fn the_new_thread_button_raises_the_keyboard_until_its_sheet_covers_it() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut phone = Phone::open(&session);
    phone.settle().await;
    let raises = |phone: &Phone| phone.text_fields.iter().any(|field| field.contains(NEW_THREAD));
    assert!(raises(&phone));
    phone.input(tap(NEW_THREAD));
    phone.settle().await;
    assert!(!raises(&phone) && !phone.text_fields.is_empty());
}

#[tokio::test]
async fn settings_offer_no_pairing() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    let mut phone = Phone::open(&session);
    phone.settle().await;
    phone.tap_text("Open Workers").await;
    phone.send(ClientMessage::Resize(Size::new(390.0, 8000.0)));
    phone.settle().await;
    let instead = "Workers and devices are managed on your Mac.";
    assert!(phone.shows(instead), "{:?}", phone.texts());
    for hidden in ["Phone app", "Pair a phone", "Devices", "Pair a Mac"] {
        assert!(!phone.shows(hidden), "{hidden} is shown");
    }
}

async fn write_a_draft(session: &SessionHandle) {
    let mut phone = Phone::open(session);
    phone.settle().await;
    phone.input(tap(NEW_THREAD));
    phone.settle().await;
    let field = *phone.text_fields.first().unwrap_or_else(|| panic!("{:?}", phone.texts()));
    phone.input(tap(middle(field)));
    phone.input([InputEvent::TextInput("Half a thought".to_owned())]);
    phone.settle().await;
}

async fn unreachable_backend() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

#[tokio::test]
async fn a_live_session_saves_preferences_but_keeps_a_damaged_file() {
    let dir = tempfile::tempdir().unwrap();
    let fresh = dir.path().join("phones/one");
    write_a_draft(&live(&fresh, unreachable_backend().await)).await;
    let saved = std::fs::read_to_string(fresh.join("ui-prefs.json")).unwrap();
    assert!(saved.contains("Half a thought"));

    let damaged = dir.path().join("ui-prefs.json");
    std::fs::write(&damaged, "{ nope").unwrap();
    write_a_draft(&live(dir.path(), unreachable_backend().await)).await;
    assert_eq!(std::fs::read_to_string(&damaged).unwrap(), "{ nope");
}

#[tokio::test]
async fn dropping_the_last_handle_closes_its_connections() {
    let dir = tempfile::tempdir().unwrap();
    let backend = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", backend.local_addr().unwrap());
    let session = live(dir.path(), base_url);
    let other = session.clone();
    let mut link = session.attach().unwrap();
    drop(session);
    let (mut connection, _) = timeout(WAIT, backend.accept()).await.unwrap().unwrap();
    let mut heard = vec![0; 4096];
    let size = connection.read(&mut heard).await.unwrap();
    let request = String::from_utf8_lossy(&heard[..size]).to_lowercase();
    assert!(request.contains("cookie: roger=phone-1"), "{request}");

    drop(other);
    let rest = timeout(WAIT, connection.read(&mut heard)).await.unwrap();
    assert!(matches!(rest, Ok(0) | Err(_)));
    assert_eq!(timeout(WAIT, link.from_session.recv()).await.unwrap(), None);
}

#[tokio::test]
async fn a_notice_goes_away_without_a_tap_but_waits_while_the_page_is_hidden() {
    let dir = tempfile::tempdir().unwrap();
    let session = demo(dir.path());
    write_a_draft(&session).await;
    let mut phone = Phone::open(&session);
    phone.settle().await;
    phone.input(tap(phone.find("Start thread")));
    let shown = phone.frame_where(|frame| frame.status.notices == 1).await;

    phone.input([InputEvent::WindowFocus(false)]);
    phone.painted(shown.seq);
    phone.settle().await;
    let hidden = phone.frame_within(NOTICE).await;
    assert!(hidden.is_none(), "{hidden:?}");

    phone.input([InputEvent::WindowFocus(true)]);
    phone.frame_where(|frame| frame.status.notices == 0).await;
}
