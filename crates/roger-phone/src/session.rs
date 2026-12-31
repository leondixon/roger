use crate::wire::{ClientMessage, ServerMessage};
use std::path::PathBuf;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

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

pub fn spawn(_config: SessionConfig) -> std::io::Result<SessionHandle> {
    let (attach, _attached) = unbounded_channel();
    Ok(SessionHandle { attach })
}
