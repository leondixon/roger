//! Shows web surfaces in a real window for a few seconds and checks what the pages report.
//!
//! `cargo run -p roger-shell --example web_view -- <folder for pictures> [video file]`
//!
//! The window stays on top without taking the keyboard. The exit code is 1 when a check fails.

use anyhow::{bail, Context, Result};
use roger_core::{PageExit, Rect, Size, WebAuth, WebContent, WebEvent, WebEventKind, WebSurface};
use roger_shell::web::{WebBackend, WebHost};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

const TOKEN: &str = "example-token";
const TIMEOUT: Duration = Duration::from_secs(20);

const HELLO_PAGE: &str = r#"<!DOCTYPE html>
<body style="margin:0;font:16px system-ui;background:linear-gradient(135deg,#4b2be3,#e32b8a);color:#fff">
<h1 style="margin:16px">Hello from HTML</h1><p id="out" style="margin:16px">waiting</p>
<script>
  addEventListener('message', (event) => {
    if (event.data.type !== 'ping') return;
    document.getElementById('out').textContent = 'Rust said: ' + event.data.text;
    parent.postMessage({ type: 'pong', text: event.data.text }, '*');
  });
  parent.postMessage({ type: 'hello' }, '*');
</script>"#;

const FORM_PAGE: &str = r#"<!DOCTYPE html>
<body style="margin:0;background:#fff"><input id="first"><input id="last">
<script>
  let keep = true;
  addEventListener('focusin', (e) => parent.postMessage({ type: 'focus', id: e.target.id }, '*'));
  addEventListener('keydown', (e) => {
    if (e.key !== 'Escape' || !keep) return;
    keep = false;
    e.preventDefault();
    parent.postMessage({ type: 'focus', id: 'kept Escape' }, '*');
  });
</script>"#;

/// Keys pressed in the form, and what has to happen before the next one.
const KEYS: [(Key, &str); 11] = [
    (Key::Enter, "entered"),
    (Key::Tab, "first"),
    (Key::Tab, "last"),
    (Key::Tab, "left Next"),
    (Key::Enter, "entered"),
    (Key::BackTab, "last"),
    (Key::BackTab, "first"),
    (Key::BackTab, "left Previous"),
    (Key::Enter, "entered"),
    (Key::Escape, "kept Escape"),
    (Key::Escape, "left Escape"),
];

#[derive(Debug, Clone, Copy)]
enum Key {
    /// Not a key: the canvas gives the page the keyboard.
    Enter,
    Tab,
    BackTab,
    Escape,
}

fn hostile_page(server: &str) -> String {
    format!(
        r#"<!DOCTYPE html><body style="margin:0;background:#222;color:#fff">hostile
<script>
  const attempt = async (name, run) => {{
    let got = 'blocked';
    try {{ got = (await run()) || 'blocked'; }} catch {{}}
    return [name, got];
  }};
  Promise.all([
    attempt('fetch', async () => (await fetch('{server}/leak?by=fetch')).status),
    attempt('cookie', () => document.cookie = 'a=b' && document.cookie),
    attempt('storage', () => {{ localStorage.setItem('a', 'b'); return localStorage.getItem('a'); }}),
    attempt('bridge', () => window.webkit?.messageHandlers?.roger && 'reached'),
    attempt('popup', () => window.open('{server}/leak?by=popup') && 'opened')
  ]).then((results) => {{
    parent.postMessage({{ type: 'attempts', results: Object.fromEntries(results) }}, '*');
    const link = document.createElement('a');
    link.href = '{server}/leak?by=link';
    link.click();
    location.href = '{server}/leak?by=location';
  }});
</script>"#
    )
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let pictures = args.next().context("pass a folder for the pictures")?;
    std::fs::create_dir_all(&pictures)?;
    let video = args.next().map(std::fs::canonicalize).transpose()?;

    let requests = Arc::new(Mutex::new(Vec::new()));
    let server = serve(video.clone(), Arc::clone(&requests))?;

    let event_loop = build_event_loop()?;
    let mut example = Example {
        proxy: event_loop.create_proxy(),
        surfaces: surfaces(&server, video.as_deref())?,
        server,
        pictures,
        requests,
        window: None,
        host: None,
        remaining: BTreeSet::new(),
        keys_done: 0,
        waiting_for: None,
        problems: Vec::new(),
        started: Instant::now(),
    };
    event_loop.run_app(&mut example)?;

    let requests = example.requests.lock().expect("server thread").clone();
    println!("the server answered {} requests", requests.len());
    if let Some(leak) = requests.iter().find(|request| request.contains("/leak")) {
        example.problems.push(format!("a page reached {leak}"));
    }
    if !example.problems.is_empty() {
        bail!("{}", example.problems.join("\n"));
    }
    println!("all checks passed in {:?}", example.started.elapsed());
    Ok(())
}

fn build_event_loop() -> Result<EventLoop<Event>> {
    let mut builder = EventLoop::with_user_event();
    #[cfg(target_os = "macos")]
    {
        use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
        builder
            .with_activation_policy(ActivationPolicy::Accessory)
            .with_activate_ignoring_other_apps(false);
    }
    Ok(builder.build()?)
}

fn surfaces(server: &str, video: Option<&Path>) -> Result<Vec<WebSurface>> {
    let surface = |id: &str, column: f32, row: f32, content| WebSurface {
        id: id.to_string(),
        content,
        bounds: Rect::new(20.0 + column * 320.0, 20.0 + row * 220.0, 300.0, 200.0),
        clip: None,
        occluders: Vec::new(),
        corner_radius: 8.0,
    };
    let html = |html: String| WebContent::Html { html };
    let mut surfaces = vec![
        WebSurface {
            occluders: vec![Rect::new(120.0, 80.0, 60.0, 40.0)],
            ..surface("hello", 0.0, 0.0, html(HELLO_PAGE.to_string()))
        },
        surface("form", 2.0, 0.0, html(FORM_PAGE.to_string())),
        surface("hostile", 1.0, 0.0, html(hostile_page(server))),
        surface(
            "private-page",
            0.0,
            1.0,
            WebContent::Url {
                url: format!("{server}/page"),
                auth: WebAuth::Backend,
            },
        ),
    ];
    if let Some(video) = video {
        let media = |url, auth| WebContent::Media {
            url,
            title: "Example".to_string(),
            auth,
        };
        let file = url::Url::from_file_path(video)
            .map_err(|()| anyhow::anyhow!("{} is not absolute", video.display()))?;
        surfaces.push(surface(
            "local-video",
            1.0,
            1.0,
            media(file.to_string(), WebAuth::None),
        ));
        surfaces.push(surface(
            "private-video",
            2.0,
            1.0,
            media(format!("{server}/video.mp4"), WebAuth::Backend),
        ));
    }
    Ok(surfaces)
}

enum Event {
    Web(WebEvent),
    Picture(String, Result<Vec<u8>>),
    VideoSettled(String),
}

struct Example {
    proxy: EventLoopProxy<Event>,
    surfaces: Vec<WebSurface>,
    server: String,
    pictures: PathBuf,
    requests: Arc<Mutex<Vec<String>>>,
    window: Option<Window>,
    host: Option<WebHost>,
    remaining: BTreeSet<String>,
    keys_done: usize,
    waiting_for: Option<&'static str>,
    problems: Vec<String>,
    started: Instant,
}

impl Example {
    fn start(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let window = event_loop.create_window(
            Window::default_attributes()
                .with_title("Roger web view example")
                .with_inner_size(LogicalSize::new(980.0, 460.0))
                .with_active(false)
                // why: WebKit does not draw a page whose window is behind others.
                .with_window_level(WindowLevel::AlwaysOnTop),
        )?;
        let backend = WebBackend::new(&self.server, Some(TOKEN.to_string()))?;
        let proxy = self.proxy.clone();
        let mut host = WebHost::new(&window, Some(backend), move |event| {
            let _ = proxy.send_event(Event::Web(event));
        })?;
        host.sync(&self.surfaces, Size::new(980.0, 460.0), 1.0);
        self.remaining = self.surfaces.iter().map(|s| s.id.clone()).collect();
        self.host = Some(host);
        self.window = Some(window);
        Ok(())
    }

    fn on_web_event(&mut self, event: WebEvent) -> Result<()> {
        println!("{:>13}: {:?}", event.surface_id, event.kind);
        let host = self.host.as_ref().context("no host")?;
        let id = event.surface_id.as_str();
        match event.kind {
            WebEventKind::Loaded if id == "form" => self.take_picture(id)?,
            WebEventKind::Loaded => {}
            WebEventKind::Entered => self.on_key_result("entered")?,
            WebEventKind::Left(exit) => {
                // why: a page that only lost the keyboard still reports it, which nothing awaits.
                if exit != PageExit::Other {
                    self.on_key_result(&format!("left {exit:?}"))?;
                }
            }
            WebEventKind::Failed(reason) => bail!("{id} failed: {reason}"),
            WebEventKind::Message(json) => {
                let message: serde_json::Value = serde_json::from_str(&json)?;
                match message["type"].as_str().unwrap_or_default() {
                    "hello" => {
                        host.post_message(id, r#"{"type":"ping","text":"it's \u2028 fine"}"#)?;
                    }
                    "pong" => {
                        if message["text"] != "it's \u{2028} fine" {
                            bail!("the message changed on its way: {json}");
                        }
                        self.take_picture(id)?;
                    }
                    "attempts" => {
                        let results: BTreeMap<String, serde_json::Value> =
                            serde_json::from_value(message["results"].clone())?;
                        for (name, result) in results {
                            if result != "blocked" {
                                bail!("the hostile page got {name}: {result}");
                            }
                        }
                        self.take_picture(id)?;
                    }
                    "focus" => {
                        let id = message["id"].as_str().unwrap_or_default().to_string();
                        self.on_key_result(&id)?;
                    }
                    "page" => self.take_picture(id)?,
                    "roger:media" if message["state"] == "ready" => {
                        // why: the player reports its size before the first frame is on screen.
                        let (proxy, id) = (self.proxy.clone(), id.to_string());
                        std::thread::spawn(move || {
                            std::thread::sleep(Duration::from_secs(2));
                            let _ = proxy.send_event(Event::VideoSettled(id));
                        });
                    }
                    _ => bail!("{id} sent {json}"),
                }
            }
        }
        Ok(())
    }

    fn on_key_result(&mut self, happened: &str) -> Result<()> {
        if self.waiting_for != Some(happened) {
            return Ok(());
        }
        self.waiting_for = None;
        self.keys_done += 1;
        Ok(())
    }

    fn press_next_key(&mut self) -> Result<()> {
        let Some((key, expected)) = KEYS.get(self.keys_done).copied() else {
            return Ok(());
        };
        if self.waiting_for.is_some() {
            return Ok(());
        }
        self.waiting_for = Some(expected);
        match key {
            Key::Enter => {
                if !self.host.as_ref().context("no host")?.enter("form") {
                    bail!("the form did not take the keyboard");
                }
                Ok(())
            }
            key => press(key),
        }
    }

    fn take_picture(&self, id: &str) -> Result<()> {
        let proxy = self.proxy.clone();
        let name = id.to_string();
        self.host
            .as_ref()
            .context("no host")?
            .capture_png(id, move |picture| {
                let _ = proxy.send_event(Event::Picture(name.clone(), picture));
            })
    }

    fn check(&mut self, result: Result<()>) {
        if let Err(error) = result {
            self.problems.push(format!("{error:#}"));
        }
    }

    #[cfg(target_os = "macos")]
    fn check_clicks(&self) -> Result<()> {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;
        use objc2_foundation::NSPoint;

        let mtm = MainThreadMarker::new().context("not on the main thread")?;
        let windows = NSApplication::sharedApplication(mtm).windows();
        let view = windows
            .iter()
            .filter_map(|window| window.contentView())
            .find(|view| view.bounds().size.width >= 900.0)
            .context("no content view")?;
        let height = view.bounds().size.height;
        let owner = |x: f64, y: f64| {
            view.hitTest(NSPoint::new(x, height - y))
                .map(|hit| hit.class().name().to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let (page, hole, canvas) = (owner(40.0, 40.0), owner(150.0, 100.0), owner(5.0, 5.0));
        println!("clicks go to: page {page}, hole {hole}, canvas {canvas}");
        if hole != canvas || page == canvas {
            bail!("clicks reach the wrong view");
        }
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    fn check_clicks(&self) -> Result<()> {
        Ok(())
    }
}

impl ApplicationHandler<Event> for Example {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            let started = self.start(event_loop);
            self.check(started);
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: Event) {
        let result = match event {
            Event::Web(event) => self.on_web_event(event),
            Event::VideoSettled(id) => self.take_picture(&id),
            Event::Picture(id, picture) => {
                self.remaining.remove(&id);
                picture.and_then(|png| {
                    Ok(std::fs::write(
                        self.pictures.join(format!("{id}.png")),
                        png,
                    )?)
                })
            }
        };
        self.check(result);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        if event == WindowEvent::CloseRequested {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if event_loop.exiting() {
            return;
        }
        // why: the hostile page tries to leave only after it has reported, so it gets some time.
        if self.remaining.is_empty() {
            let pressed = self.press_next_key();
            self.check(pressed);
        }
        let is_done = self.remaining.is_empty()
            && self.keys_done == KEYS.len()
            && self.started.elapsed() > Duration::from_secs(3);
        if is_done || !self.problems.is_empty() || self.started.elapsed() > TIMEOUT {
            if !self.remaining.is_empty() {
                let problem = format!("no picture of {:?}", self.remaining);
                self.problems.push(problem);
            }
            if self.keys_done < KEYS.len() {
                self.problems.push(format!(
                    "no {:?} after key {} of the form",
                    self.waiting_for, self.keys_done
                ));
            }
            let clicks = self.check_clicks();
            self.check(clicks);
            self.host = None;
            event_loop.exit();
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(100),
        ));
    }
}

/// Hands a key to the window itself, which works without making it the active one.
#[cfg(target_os = "macos")]
fn press(key: Key) -> Result<()> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
    use objc2_foundation::{NSPoint, NSString};

    let mtm = MainThreadMarker::new().context("not on the main thread")?;
    let window = NSApplication::sharedApplication(mtm)
        .windows()
        .iter()
        .find(|window| window.frame().size.width >= 900.0)
        .context("no window")?;
    let (characters, code, flags) = match key {
        Key::BackTab => ("\u{19}", 48, NSEventModifierFlags::Shift),
        Key::Escape => ("\u{1b}", 53, NSEventModifierFlags::empty()),
        Key::Tab | Key::Enter => ("\t", 48, NSEventModifierFlags::empty()),
    };
    let characters = NSString::from_str(characters);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::ZERO,
            flags,
            0.0,
            window.windowNumber(),
            None,
            &characters,
            &characters,
            false,
            code,
        )
        .context("no key event")?;
        window.sendEvent(&event);
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn press(_key: Key) -> Result<()> {
    Ok(())
}

/// A stand-in for the backend that answers only requests with the token.
fn serve(video: Option<PathBuf>, requests: Arc<Mutex<Vec<String>>>) -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = format!("http://{}", listener.local_addr()?);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (video, requests) = (video.clone(), Arc::clone(&requests));
            std::thread::spawn(move || {
                // why: WebKit hangs up on a video once it has read enough of it.
                let _ = answer(stream, video.as_deref(), &requests);
            });
        }
    });
    Ok(address)
}

fn answer(
    mut stream: TcpStream,
    video: Option<&Path>,
    requests: &Mutex<Vec<String>>,
) -> Result<()> {
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    let target = lines.next().context("no request")??;
    let mut headers = BTreeMap::new();
    for line in lines {
        let line = line?;
        let Some((name, value)) = line.split_once(": ") else {
            break;
        };
        headers.insert(name.to_ascii_lowercase(), value.to_string());
    }
    let is_authorized = headers.get("authorization").map(String::as_str)
        == Some(format!("Bearer {TOKEN}").as_str());
    let range = headers.get("range").cloned();
    requests.lock().expect("example thread").push(format!(
        "{target} authorized={is_authorized} range={range:?}"
    ));
    let path = target.split(' ').nth(1).unwrap_or_default();
    match (path, video) {
        _ if !is_authorized => write!(
            stream,
            "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?,
        ("/page", _) => {
            let body = "<body style='background:#0a7'><h1>Behind the token</h1><script>\
                        parent.postMessage({type:'page'}, '*')</script>";
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            )?;
        }
        ("/video.mp4", Some(video)) => {
            let mut file = std::fs::File::open(video)?;
            let len = file.metadata()?.len();
            let (first, last) = range
                .as_deref()
                .and_then(|range| range.strip_prefix("bytes=")?.split_once('-'))
                .map_or((0, len - 1), |(first, last)| {
                    let last = last.parse().unwrap_or(len - 1);
                    (first.parse().unwrap_or(0), last.min(len - 1))
                });
            write!(
                stream,
                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\n\
                 Content-Range: bytes {first}-{last}/{len}\r\nAccept-Ranges: bytes\r\n\
                 Connection: close\r\n\r\n",
                last - first + 1
            )?;
            file.seek(SeekFrom::Start(first))?;
            std::io::copy(&mut file.take(last - first + 1), &mut stream)?;
        }
        _ => write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )?,
    }
    Ok(())
}
