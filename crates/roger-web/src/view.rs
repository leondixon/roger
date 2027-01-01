use crate::host::{listen, request_frame};
use crate::input::{
    is_urgent, retry_delay_ms, FieldFocus, FocusChange, InputBatch, FOCUS_GRACE_MS,
};
use crate::notices::{self, Bar};
use crate::source::{FrameSource, Redraw};
use crate::text_input::Raise;
use crate::{handoff, surfaces, text_input};
use gloo_timers::callback::Timeout;
use roger_core::{Color, InputEvent, PaintList, Point, Rect, Size};
use roger_phone::wire::{
    ClientMessage, Frame, ServerMessage, Status, MAX_CLIENT_MESSAGE_BYTES, VIEW_PATH, WIRE_VERSION,
};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    BinaryType, CloseEvent, MessageEvent, Response, ServiceWorkerRegistration, VisibilityState,
    WebSocket,
};

const TAKEN_OVER: u16 = 4000;
const UNAUTHORIZED: u16 = 401;
const OPEN_TIMEOUT_MS: u32 = 10_000;
const NOTICE_AFTER_MS: u32 = 1000;
const STALE_AFTER_HIDDEN_MS: f64 = 10_000.0;
const UPDATE_TIMEOUT_MS: u32 = 20_000;
const START_BACKGROUND: Color = Color {
    r: 0.07,
    g: 0.07,
    b: 0.09,
    a: 1.0,
};

type Shared = Rc<RefCell<View>>;

struct Socket {
    ws: WebSocket,
    open_timeout: Option<Timeout>,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(MessageEvent)>,
    _on_close: Closure<dyn FnMut(CloseEvent)>,
}

impl Drop for Socket {
    fn drop(&mut self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        let _ = self.ws.close();
    }
}

struct View {
    demo: bool,
    viewport: Size,
    started: bool,
    socket: Option<Socket>,
    open: bool,
    live: bool,
    // why: another tab or a newer build has to act first, so retrying alone would only fight it.
    parked: bool,
    failures: u32,
    retry: Option<Timeout>,
    notice: Option<Timeout>,
    checking_sign_in: bool,
    hidden_at: Option<f64>,
    paint: PaintList,
    background: Color,
    surfaces: Vec<surfaces::Placed>,
    text_fields: Vec<Rect>,
    status: Status,
    seq: u64,
    painted: Option<u64>,
    unpainted: bool,
    batch: InputBatch,
    focus: FieldFocus,
    grace: Option<Timeout>,
}

impl View {
    fn send(&self, message: &ClientMessage) {
        let Some(socket) = self.socket.as_ref().filter(|_| self.open) else {
            return;
        };
        match message.encode() {
            Ok(bytes) if bytes.len() > MAX_CLIENT_MESSAGE_BYTES => {
                web_sys::console::warn_1(&"Roger dropped input that is too large to send".into());
            }
            Ok(bytes) => {
                let _ = socket.ws.send_with_u8_array(&bytes);
            }
            Err(error) => web_sys::console::error_1(&error.to_string().into()),
        }
    }

    fn flush(&mut self) {
        let events = self.batch.take();
        if !events.is_empty() {
            self.send(&ClientMessage::Input(events));
        }
    }

    fn disconnect(&mut self) {
        self.socket = None;
        self.retry = None;
        self.open = false;
        self.live = false;
        self.unpainted = false;
        self.batch.clear();
    }

    fn apply(&mut self, frame: Frame) -> Result<(), String> {
        let (mut fresh, no_surfaces) = (PaintList::default(), Vec::new());
        let list = if self.live {
            &mut self.paint
        } else {
            &mut fresh
        };
        frame.paint.apply(list).map_err(|error| error.to_string())?;
        let before = if self.live {
            &self.surfaces
        } else {
            &no_surfaces
        };
        self.surfaces = surfaces::resolve(frame.surfaces, before)?;
        if !self.live {
            self.paint = fresh;
        }
        self.live = true;
        self.unpainted = true;
        self.failures = 0;
        self.notice = None;
        self.seq = frame.seq;
        self.background = frame.background;
        self.text_fields = frame.text_fields;
        self.status = frame.status;
        Ok(())
    }
}

pub(crate) struct LiveView {
    view: Shared,
}

impl LiveView {
    pub(crate) fn new(demo: bool) -> Self {
        Self {
            view: Rc::new(RefCell::new(View {
                demo,
                viewport: Size::new(1.0, 1.0),
                started: false,
                socket: None,
                open: false,
                live: false,
                parked: false,
                failures: 0,
                retry: None,
                notice: None,
                checking_sign_in: false,
                hidden_at: None,
                paint: PaintList::default(),
                background: START_BACKGROUND,
                surfaces: Vec::new(),
                text_fields: Vec::new(),
                status: Status::default(),
                seq: 0,
                painted: None,
                unpainted: false,
                batch: InputBatch::default(),
                focus: FieldFocus::default(),
                grace: None,
            })),
        }
    }
}

impl FrameSource for LiveView {
    fn paint(&mut self, _viewport: Size, _time_sec: f64, draw: &mut dyn FnMut(&PaintList)) {
        draw(&self.view.borrow().paint);
    }

    fn input(&mut self, events: Vec<InputEvent>) -> Redraw {
        let mut view = self.view.borrow_mut();
        if view.live {
            let urgent = events.iter().any(is_urgent);
            for event in events {
                view.batch.push(event);
            }
            if urgent {
                view.flush();
            }
        }
        Redraw::NotNeeded
    }

    fn resize(&mut self, viewport: Size) {
        let starting = {
            let mut view = self.view.borrow_mut();
            view.viewport = viewport;
            view.flush();
            view.send(&ClientMessage::Resize(viewport));
            !std::mem::replace(&mut view.started, true)
        };
        if starting {
            start(&self.view);
        }
    }

    fn flush(&mut self) {
        self.view.borrow_mut().flush();
    }

    fn drawn(&mut self) {
        let mut view = self.view.borrow_mut();
        surfaces::sync(&view.surfaces);
        if std::mem::take(&mut view.unpainted) {
            let seq = view.seq;
            view.painted = Some(seq);
            view.send(&ClientMessage::Painted { seq });
        }
    }

    fn tap_field(&mut self, point: Point) -> Option<Rect> {
        let mut view = self.view.borrow_mut();
        if !view.live {
            return None;
        }
        let field = view
            .text_fields
            .iter()
            .rev()
            .copied()
            .find(|field| field.contains(point))?;
        view.focus.tapped();
        let shared = Rc::clone(&self.view);
        view.grace = Some(Timeout::new(FOCUS_GRACE_MS, move || {
            let change = shared.borrow_mut().focus.grace_over();
            move_focus(change);
        }));
        Some(field)
    }

    fn background(&self) -> Color {
        self.view.borrow().background
    }

    fn status(&self) -> String {
        let view = self.view.borrow();
        if view.live {
            view.status.connection.clone()
        } else {
            "Reconnecting".to_owned()
        }
    }

    fn attributes(&self) -> Vec<(&'static str, String)> {
        let status = &self.view.borrow().status;
        vec![
            ("data-tab", status.tab.clone()),
            ("data-card", status.card.clone()),
            ("data-notices", status.notices.to_string()),
        ]
    }

    fn seq(&self) -> Option<u64> {
        self.view.borrow().painted
    }
}

// why: focus() and blur() can end a composition, which sends input, so the view must not be borrowed.
fn move_focus(change: FocusChange) {
    match change {
        FocusChange::Focus(area) => {
            text_input::place_text_input(surfaces::on_page(area), Raise::OutsideTap);
        }
        FocusChange::Place(area) => {
            text_input::place_text_input(surfaces::on_page(area), Raise::Never);
        }
        FocusChange::Blur => text_input::blur_text_input(),
        FocusChange::Keep => {}
    }
}

// why: the clock behind performance.now() can stop while a phone sleeps.
fn wall_ms() -> f64 {
    js_sys::Date::now()
}

fn start(shared: &Shared) {
    notices::install();
    if let Err(error) = watch_page(shared) {
        web_sys::console::error_1(&error);
    }
    connect(shared);
}

fn watch_page(shared: &Shared) -> Result<(), JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;

    let page = document.clone();
    let view = Rc::clone(shared);
    listen(
        document.as_ref(),
        "visibilitychange",
        move |_: web_sys::Event| {
            if page.visibility_state() == VisibilityState::Hidden {
                let mut view = view.borrow_mut();
                view.hidden_at = Some(wall_ms());
                view.flush();
                view.send(&seen(false));
            } else {
                wake(&view);
            }
        },
    )?;
    let view = Rc::clone(shared);
    listen(window.as_ref(), "pageshow", move |_: web_sys::Event| {
        wake(&view)
    })?;
    let view = Rc::clone(shared);
    listen(window.as_ref(), "online", move |_: web_sys::Event| {
        reconnect_now(&view);
    })?;
    Ok(())
}

fn seen(visible: bool) -> ClientMessage {
    ClientMessage::Input(vec![InputEvent::WindowFocus(visible)])
}

fn wake(shared: &Shared) {
    let stale = {
        let mut view = shared.borrow_mut();
        let slept = view
            .hidden_at
            .take()
            .is_some_and(|since| wall_ms() - since > STALE_AFTER_HIDDEN_MS);
        let alive = view.socket.as_ref().is_some_and(|socket| {
            matches!(
                socket.ws.ready_state(),
                WebSocket::OPEN | WebSocket::CONNECTING
            )
        });
        slept || !alive
    };
    if stale {
        reconnect_now(shared);
    } else {
        shared.borrow().send(&seen(true));
    }
}

fn reconnect_now(shared: &Shared) {
    if shared.borrow().parked {
        return;
    }
    shared.borrow_mut().failures = 0;
    connect(shared);
}

fn socket_url(demo: bool) -> Result<String, JsValue> {
    let location = web_sys::window().ok_or("no window")?.location();
    let scheme = if location.protocol()? == "http:" {
        "ws"
    } else {
        "wss"
    };
    let query = if demo { "?demo=1" } else { "" };
    Ok(format!("{scheme}://{}{VIEW_PATH}{query}", location.host()?))
}

fn connect(shared: &Shared) {
    shared.borrow_mut().disconnect();
    warn_when_slow(shared);
    request_frame(Redraw::NotNeeded);
    let demo = shared.borrow().demo;
    match open_socket(shared, demo) {
        Ok(socket) => shared.borrow_mut().socket = Some(socket),
        Err(error) => {
            web_sys::console::warn_1(&error);
            retry_later(shared);
        }
    }
}

fn open_socket(shared: &Shared, demo: bool) -> Result<Socket, JsValue> {
    let ws = WebSocket::new(&socket_url(demo)?)?;
    ws.set_binary_type(BinaryType::Arraybuffer);

    let view = Rc::clone(shared);
    let on_open = Closure::<dyn FnMut()>::new(move || {
        let mut view = view.borrow_mut();
        view.open = true;
        if let Some(socket) = view.socket.as_mut() {
            socket.open_timeout = None;
        }
        view.send(&ClientMessage::Hello {
            version: WIRE_VERSION,
            viewport: view.viewport,
        });
        if view.hidden_at.is_some() {
            view.send(&seen(false));
        }
    });
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));

    let view = Rc::clone(shared);
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if let Err(error) = receive(&view, &event) {
            web_sys::console::warn_1(&format!("Roger reconnects: {error}").into());
            lost(&view);
        }
    });
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

    let view = Rc::clone(shared);
    let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
        if event.code() == TAKEN_OVER {
            taken_over(&view);
        } else {
            lost(&view);
        }
    });
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

    let view = Rc::clone(shared);
    let open_timeout = Timeout::new(OPEN_TIMEOUT_MS, move || lost(&view));
    Ok(Socket {
        ws,
        open_timeout: Some(open_timeout),
        _on_open: on_open,
        _on_message: on_message,
        _on_close: on_close,
    })
}

fn receive(shared: &Shared, event: &MessageEvent) -> Result<(), String> {
    let data = event
        .data()
        .dyn_into::<js_sys::ArrayBuffer>()
        .map_err(|_| "the server sent text".to_owned())?;
    let bytes = js_sys::Uint8Array::new(&data).to_vec();
    match ServerMessage::decode(&bytes).map_err(|error| error.to_string())? {
        ServerMessage::Frame(frame) => {
            let caret = frame.caret;
            let change = {
                let mut view = shared.borrow_mut();
                view.apply(*frame)?;
                view.focus.frame(caret)
            };
            notices::set_status("");
            request_frame(Redraw::Needed);
            move_focus(change);
        }
        ServerMessage::Open { url } => handoff::open_link(url),
        ServerMessage::Copy { text } => handoff::copy_text(text),
        ServerMessage::Outdated { .. } => outdated(shared),
    }
    Ok(())
}

fn lost(shared: &Shared) {
    shared.borrow_mut().disconnect();
    warn_when_slow(shared);
    request_frame(Redraw::NotNeeded);
    retry_later(shared);
    check_sign_in(shared);
}

fn retry_later(shared: &Shared) {
    let again = Rc::clone(shared);
    let mut view = shared.borrow_mut();
    let delay = retry_delay_ms(view.failures);
    view.failures = view.failures.saturating_add(1);
    view.retry = Some(Timeout::new(delay, move || connect(&again)));
}

fn warn_when_slow(shared: &Shared) {
    let mut view = shared.borrow_mut();
    if view.notice.is_none() {
        view.notice = Some(Timeout::new(NOTICE_AFTER_MS, || {
            notices::set_status("Reconnecting…");
        }));
    }
}

fn park(shared: &Shared, status: &str) {
    {
        let mut view = shared.borrow_mut();
        view.disconnect();
        view.parked = true;
        view.notice = None;
    }
    notices::set_status(status);
    request_frame(Redraw::NotNeeded);
}

fn taken_over(shared: &Shared) {
    park(shared, "");
    let view = Rc::clone(shared);
    notices::show_bar(
        Bar::Connection,
        "Roger is open in another tab",
        "Use here",
        move || {
            notices::close_bar(Bar::Connection);
            view.borrow_mut().parked = false;
            reconnect_now(&view);
        },
    );
}

async fn status_of(path: &str) -> Result<u16, JsValue> {
    let window = web_sys::window().ok_or("no window")?;
    let response: Response = JsFuture::from(window.fetch_with_str(path))
        .await?
        .dyn_into()?;
    Ok(response.status())
}

// why: mirrors `signedIn` in boot.js, so a reload always ends at the pairing form and never loops.
async fn is_signed_out() -> Result<bool, JsValue> {
    Ok(status_of("/api/devices/me").await? == UNAUTHORIZED
        && status_of("/api/agents").await? == UNAUTHORIZED)
}

fn check_sign_in(shared: &Shared) {
    if std::mem::replace(&mut shared.borrow_mut().checking_sign_in, true) {
        return;
    }
    let shared = Rc::clone(shared);
    spawn_local(async move {
        let signed_out = is_signed_out().await.unwrap_or(false);
        shared.borrow_mut().checking_sign_in = false;
        if signed_out {
            reload();
        }
    });
}

fn reload() {
    if let Some(window) = web_sys::window() {
        let _ = window.location().reload();
    }
}

fn ask_to_reload() {
    notices::set_status("");
    notices::show_bar(Bar::Connection, "Reload to update Roger", "Reload", reload);
}

// why: the page never reloads itself here; boot.js does it once, when a newer service worker takes over.
fn outdated(shared: &Shared) {
    park(shared, "Updating Roger…");
    spawn_local(async {
        if matches!(newer_build_is_coming().await, Ok(true)) {
            Timeout::new(UPDATE_TIMEOUT_MS, ask_to_reload).forget();
        } else {
            ask_to_reload();
        }
    });
}

async fn newer_build_is_coming() -> Result<bool, JsValue> {
    let navigator = web_sys::window().ok_or("no window")?.navigator();
    // why: pages without HTTPS have no service worker, and calling a missing one throws through wasm.
    if js_sys::Reflect::get(&navigator, &"serviceWorker".into())?.is_undefined() {
        return Ok(false);
    }
    let found = JsFuture::from(navigator.service_worker().get_registration()).await?;
    let Ok(registration) = found.dyn_into::<ServiceWorkerRegistration>() else {
        return Ok(false);
    };
    JsFuture::from(registration.update()?).await?;
    Ok(registration.installing().is_some() || registration.waiting().is_some())
}
