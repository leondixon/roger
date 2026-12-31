use crate::screen::{Look, Screen};
use crate::wire::{ClientMessage, Frame, PaintPatch, ServerMessage, Surface, WIRE_VERSION};
use roger_core::{PaintList, WebContent};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::Notify;
use tokio::task::LocalSet;
use tokio::time::Instant;

const STACK_BYTES: usize = 8 * 1024 * 1024;
const FRAME_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 30 + 1);

#[derive(Clone)]
pub struct BackendAccess {
    pub base_url: String,
    // why: the phone's own credentials, so its session can never do more than the phone may.
    pub headers: Vec<(String, String)>,
}

pub struct SessionConfig {
    // why: `None` shows the made-up demo data.
    pub backend: Option<BackendAccess>,
    pub public_origin: String,
    pub prefs_dir: PathBuf,
}

// why: dropping every handle ends the session; dropping an attachment only pauses it.
#[derive(Clone)]
pub struct SessionHandle {
    attach: UnboundedSender<SessionSide>,
}

pub struct Attachment {
    pub to_session: UnboundedSender<ClientMessage>,
    pub from_session: UnboundedReceiver<ServerMessage>,
}

pub(crate) struct SessionSide {
    pub(crate) from_phone: UnboundedReceiver<ClientMessage>,
    pub(crate) to_phone: UnboundedSender<ServerMessage>,
}

impl SessionHandle {
    // why: the newest attachment wins; the earlier one's `from_session` ends.
    pub fn attach(&self) -> Option<Attachment> {
        let (to_session, from_phone) = unbounded_channel();
        let (to_phone, from_session) = unbounded_channel();
        self.attach
            .send(SessionSide {
                from_phone,
                to_phone,
            })
            .ok()?;
        Some(Attachment {
            to_session,
            from_session,
        })
    }
}

pub fn spawn(config: SessionConfig) -> std::io::Result<SessionHandle> {
    let (attach, attached) = unbounded_channel();
    std::thread::Builder::new()
        .name("phone-session".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(move || host(config, attached))?;
    Ok(SessionHandle { attach })
}

fn host(config: SessionConfig, attached: UnboundedReceiver<SessionSide>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            tracing::error!(%error, "a phone session could not start");
            return;
        }
    };
    // why: a broken view must end this phone's session only, and be named in the log.
    let ended = catch_unwind(AssertUnwindSafe(|| {
        LocalSet::new().block_on(&runtime, run(config, attached));
    }));
    if ended.is_err() {
        tracing::error!("a phone session crashed and was closed");
    }
    // why: a name lookup still running must not keep the thread alive.
    runtime.shutdown_background();
}

async fn run(config: SessionConfig, mut attached: UnboundedReceiver<SessionSide>) {
    let wake = Arc::new(Notify::new());
    let waker = Arc::clone(&wake);
    let mut screen = Screen::open(config, Arc::new(move || waker.notify_one()));
    let mut phone: Option<Phone> = None;
    loop {
        let due = phone.as_ref().and_then(|phone| phone.due(&screen));
        let tick = phone
            .as_ref()
            .filter(|phone| phone.greeted)
            .and_then(|_| screen.next_tick())
            .map(Instant::from_std);
        // why: rendering comes before reading, so a flood of input cannot stop the picture.
        tokio::select! {
            biased;
            side = attached.recv() => {
                let Some(side) = side else {
                    return;
                };
                detach(&mut phone, &mut screen);
                phone = Some(Phone::new(side));
            }
            () = at(due) => {
                if phone.as_mut().is_some_and(|phone| phone.render(&mut screen).is_err()) {
                    detach(&mut phone, &mut screen);
                }
            }
            () = at(tick) => {
                let changed = screen.tick();
                if let Some(phone) = &mut phone {
                    phone.dirty |= changed;
                }
            }
            message = next_message(&mut phone) => {
                let kept = message.is_some_and(|message| {
                    phone.as_mut().is_some_and(|phone| phone.receive(message, &mut screen).is_ok())
                });
                if !kept {
                    detach(&mut phone, &mut screen);
                }
            }
            () = wake.notified() => {
                let changed = screen.drain();
                if let Some(phone) = &mut phone {
                    phone.dirty |= changed;
                }
            }
        }
    }
}

async fn at(due: Option<Instant>) {
    match due {
        Some(due) => tokio::time::sleep_until(due).await,
        None => std::future::pending().await,
    }
}

async fn next_message(phone: &mut Option<Phone>) -> Option<ClientMessage> {
    match phone {
        Some(phone) => phone.side.from_phone.recv().await,
        None => std::future::pending().await,
    }
}

fn detach(phone: &mut Option<Phone>, screen: &mut Screen) {
    if phone.take().is_some_and(|phone| phone.greeted) {
        screen.release();
    }
}

struct Detached;

struct Phone {
    side: SessionSide,
    greeted: bool,
    dirty: bool,
    seq: u64,
    unpainted: Option<u64>,
    rendered_at: Option<Instant>,
    shown: Option<Look>,
    contents: HashMap<String, WebContent>,
}

impl Phone {
    fn new(side: SessionSide) -> Self {
        Self {
            side,
            greeted: false,
            dirty: false,
            seq: 0,
            unpainted: None,
            rendered_at: None,
            shown: None,
            contents: HashMap::new(),
        }
    }

    fn send(&self, message: ServerMessage) -> Result<(), Detached> {
        self.side.to_phone.send(message).map_err(|_| Detached)
    }

    fn due(&self, screen: &Screen) -> Option<Instant> {
        let wanted = self.greeted
            && self.unpainted.is_none()
            && (self.dirty || screen.wants_redraw());
        wanted.then(|| {
            self.rendered_at
                .map_or_else(Instant::now, |at| at + FRAME_INTERVAL)
        })
    }

    fn receive(&mut self, first: ClientMessage, screen: &mut Screen) -> Result<(), Detached> {
        self.apply(first, screen)?;
        // why: what has already arrived belongs in the same frame.
        for _ in 0..self.side.from_phone.len() {
            let Ok(message) = self.side.from_phone.try_recv() else {
                break;
            };
            self.apply(message, screen)?;
        }
        self.flush(screen)
    }

    fn apply(&mut self, message: ClientMessage, screen: &mut Screen) -> Result<(), Detached> {
        match message {
            ClientMessage::Hello { version, viewport } if !self.greeted => {
                if version != WIRE_VERSION {
                    self.send(ServerMessage::Outdated {
                        version: WIRE_VERSION,
                    })?;
                    return Err(Detached);
                }
                self.greeted = true;
                self.dirty = true;
                screen.set_visible(true);
                screen.resize(viewport);
            }
            _ if !self.greeted => return Err(Detached),
            ClientMessage::Hello { .. } => return Err(Detached),
            ClientMessage::Resize(viewport) => {
                screen.resize(viewport);
                self.dirty = true;
            }
            ClientMessage::Input(events) => {
                for event in events {
                    screen.input(event);
                }
                self.dirty = true;
            }
            ClientMessage::Painted { seq } => {
                if self.unpainted == Some(seq) {
                    self.unpainted = None;
                }
            }
        }
        Ok(())
    }

    fn flush(&self, screen: &mut Screen) -> Result<(), Detached> {
        screen
            .take_messages()
            .into_iter()
            .try_for_each(|message| self.send(message))
    }

    fn render(&mut self, screen: &mut Screen) -> Result<(), Detached> {
        self.dirty = false;
        screen.layout();
        self.flush(screen)?;
        let look = screen.look();
        let surfaces = self.surfaces(&look);
        let is_new = surfaces.iter().any(|surface| surface.content.is_some());
        if is_new || self.shown.as_ref() != Some(&look) {
            self.seq += 1;
            let nothing = PaintList::default();
            let before = self.shown.as_ref().map_or(&nothing, Look::paint);
            self.send(ServerMessage::Frame(Box::new(Frame {
                seq: self.seq,
                background: look.background,
                paint: PaintPatch::between(before, look.paint()),
                surfaces,
                caret: look.caret,
                text_fields: look.text_fields.clone(),
                status: look.status.clone(),
            })))?;
            self.unpainted = Some(self.seq);
            self.shown = Some(look);
        }
        // why: measured from the end, so a slow render still leaves time for the sockets.
        self.rendered_at = Some(Instant::now());
        Ok(())
    }

    fn surfaces(&mut self, look: &Look) -> Vec<Surface> {
        // why: the phone drops a page once a frame leaves it out, so its content must be sent again.
        self.contents
            .retain(|id, _| look.surfaces().any(|(surface, _)| surface.id == *id));
        look.surfaces()
            .map(|(surface, visible)| {
                let is_known = self.contents.get(&surface.id) == Some(&surface.content);
                if !is_known {
                    self.contents
                        .insert(surface.id.clone(), surface.content.clone());
                }
                Surface {
                    id: surface.id.clone(),
                    content: (!is_known).then(|| surface.content.clone()),
                    bounds: surface.bounds,
                    visible,
                    corner_radius: surface.corner_radius,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Phone, SessionSide};
    use crate::screen::Look;
    use crate::wire::Status;
    use roger_core::{Color, FrameOutput, Rect, Size, WebContent, WebSurface};
    use std::rc::Rc;
    use tokio::sync::mpsc::unbounded_channel;

    fn look(pages: &[&str]) -> Look {
        let bounds = Rect::new(0.0, 0.0, 100.0, 100.0);
        let web_surfaces = pages.iter().map(|id| WebSurface {
            id: (*id).to_owned(),
            content: WebContent::Html {
                html: format!("<p>{id}</p>"),
            },
            bounds,
            clip: None,
            occluders: Vec::new(),
            corner_radius: 0.0,
            zoom: 1.0,
        });
        Look {
            background: Color::TRANSPARENT,
            caret: None,
            text_fields: Vec::new(),
            status: Status::default(),
            viewport: Size::new(390.0, 844.0),
            frame: Rc::new(FrameOutput {
                web_surfaces: web_surfaces.collect(),
                ..FrameOutput::default()
            }),
        }
    }

    #[test]
    fn a_page_is_sent_once_and_again_after_it_left_the_screen() {
        let (to_phone, _phone) = unbounded_channel();
        let (_to_session, from_phone) = unbounded_channel();
        let mut phone = Phone::new(SessionSide {
            from_phone,
            to_phone,
        });
        let mut has_content = |pages: &[&str]| -> Vec<bool> {
            let sent = phone.surfaces(&look(pages));
            sent.iter().map(|page| page.content.is_some()).collect()
        };
        assert_eq!(has_content(&["a"]), [true]);
        assert_eq!(has_content(&["a", "b"]), [false, true]);
        assert_eq!(has_content(&["b"]), [false]);
        assert_eq!(has_content(&["a", "b"]), [true, false]);
    }
}
