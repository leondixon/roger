use roger_phone::{Attachment, BackendAccess, SessionConfig};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

const SESSIONS_DIR: &str = "phone-views";
const LOCAL_SESSION: &str = "local";
const DEMO_SESSION: &str = "demo";
const SESSION_END_WAIT: Duration = Duration::from_secs(10);

pub(crate) type AttachSession = Box<dyn Fn() -> Option<Attachment> + Send + Sync>;
pub(crate) type SpawnSession =
    Arc<dyn Fn(SessionConfig) -> std::io::Result<AttachSession> + Send + Sync>;

#[derive(Clone, Copy)]
pub(crate) struct ViewLimits {
    pub keep_detached: Duration,
    pub ping_every: Duration,
    pub max_silence: Duration,
    pub max_sessions: usize,
}

impl Default for ViewLimits {
    fn default() -> Self {
        Self {
            keep_detached: Duration::from_secs(30 * 60),
            ping_every: Duration::from_secs(25),
            max_silence: Duration::from_secs(60),
            max_sessions: 16,
        }
    }
}

pub(crate) enum Viewer {
    Device(String),
    Local,
    Demo,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub base_url: String,
    pub headers: Vec<(String, String)>,
    pub public_origin: String,
}

#[derive(Debug)]
pub(crate) enum OpenError {
    BadDeviceId,
    Full,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ending {
    TakenOver,
    Revoked,
    ShuttingDown,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Key {
    Device(String),
    Socket(u64),
}

struct Slot {
    attach: AttachSession,
    access: Access,
    socket: u64,
    end_socket: Option<oneshot::Sender<Ending>>,
    detached_at: Option<Instant>,
}

impl Slot {
    fn end_socket(&mut self, ending: Ending) {
        if let Some(end) = self.end_socket.take() {
            let _ = end.send(ending);
        }
    }
}

#[derive(Default)]
struct Slots {
    by_key: HashMap<Key, Slot>,
    last_socket: u64,
}

struct Inner {
    data_dir: PathBuf,
    spawn: SpawnSession,
    limits: ViewLimits,
    address: Mutex<SocketAddr>,
    slots: Mutex<Slots>,
}

#[derive(Clone)]
pub struct ViewSessions(Arc<Inner>);

pub(crate) struct Connection {
    pub attachment: Attachment,
    pub ended: oneshot::Receiver<Ending>,
    pub lease: Lease,
}

// why: dropped on every way out, including an upgrade that never finishes.
pub(crate) struct Lease {
    sessions: Weak<Inner>,
    key: Key,
    socket: u64,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(inner) = self.sessions.upgrade() {
            ViewSessions(inner).release(&self.key, self.socket);
        }
    }
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn remove_folder(dir: &Path) {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("[view] could not delete {}: {e}", dir.display()),
    }
}

impl ViewSessions {
    pub(crate) fn new(data_dir: PathBuf, port: u16) -> Self {
        let sessions = Self::configured(
            data_dir,
            Arc::new(|config| {
                let session = roger_phone::spawn(config)?;
                Ok(Box::new(move || session.attach()) as AttachSession)
            }),
            ViewLimits::default(),
        );
        sessions.set_address(SocketAddr::from((Ipv4Addr::LOCALHOST, port)));
        sessions
    }

    pub(crate) fn configured(data_dir: PathBuf, spawn: SpawnSession, limits: ViewLimits) -> Self {
        Self(Arc::new(Inner {
            data_dir,
            spawn,
            limits,
            address: Mutex::new(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))),
            slots: Mutex::default(),
        }))
    }

    pub(crate) fn limits(&self) -> ViewLimits {
        self.0.limits
    }

    pub(crate) fn set_address(&self, bound: SocketAddr) {
        let ip = if bound.ip().is_unspecified() {
            IpAddr::from(Ipv4Addr::LOCALHOST)
        } else {
            bound.ip()
        };
        *locked(&self.0.address) = SocketAddr::new(ip, bound.port());
    }

    pub(crate) fn base_url(&self) -> String {
        let address = *locked(&self.0.address);
        // why: clients leave port 80 out of `Host`, and the origin has to match it.
        match (address.port(), address.ip()) {
            (80, IpAddr::V6(ip)) => format!("http://[{ip}]"),
            (80, ip) => format!("http://{ip}"),
            _ => format!("http://{address}"),
        }
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.0.data_dir.join(SESSIONS_DIR).join(name)
    }

    pub(crate) fn open(&self, viewer: Viewer, access: Access) -> Result<Connection, OpenError> {
        let mut slots = locked(&self.0.slots);
        slots.last_socket += 1;
        let socket = slots.last_socket;
        let (key, folder) = match &viewer {
            Viewer::Device(id) if !safe_id(id) => return Err(OpenError::BadDeviceId),
            Viewer::Device(id) => (Key::Device(id.clone()), self.folder(id)),
            Viewer::Local => (Key::Socket(socket), self.folder(LOCAL_SESSION)),
            Viewer::Demo => (Key::Socket(socket), self.folder(DEMO_SESSION)),
        };
        let (end_socket, ended) = oneshot::channel();
        let lease = Lease {
            sessions: Arc::downgrade(&self.0),
            key: key.clone(),
            socket,
        };

        if let Some(slot) = slots.by_key.get_mut(&key) {
            // why: before attaching, so the earlier socket knows why its frames stopped.
            slot.end_socket(Ending::TakenOver);
            if slot.access == access {
                if let Some(attachment) = (slot.attach)() {
                    slot.socket = socket;
                    slot.end_socket = Some(end_socket);
                    slot.detached_at = None;
                    drop(slots);
                    return Ok(Connection {
                        attachment,
                        ended,
                        lease,
                    });
                }
            }
            slots.by_key.remove(&key);
        }

        if slots.by_key.len() >= self.0.limits.max_sessions {
            let oldest = slots
                .by_key
                .iter()
                .filter_map(|(key, slot)| Some((slot.detached_at?, key)))
                .min_by_key(|(at, _)| *at)
                .map(|(_, key)| key.clone())
                .ok_or(OpenError::Full);
            match oldest {
                Ok(oldest) => slots.by_key.remove(&oldest),
                Err(full) => {
                    drop(slots);
                    return Err(full);
                }
            };
        }

        let started = self.start(&viewer, &access, folder);
        let (attach, attachment) = match started {
            Ok(started) => started,
            Err(e) => {
                drop(slots);
                return Err(OpenError::Failed(e));
            }
        };
        slots.by_key.insert(
            key,
            Slot {
                attach,
                access,
                socket,
                end_socket: Some(end_socket),
                detached_at: None,
            },
        );
        drop(slots);
        Ok(Connection {
            attachment,
            ended,
            lease,
        })
    }

    fn start(
        &self,
        viewer: &Viewer,
        access: &Access,
        prefs_dir: PathBuf,
    ) -> Result<(AttachSession, Attachment), String> {
        let backend = if matches!(viewer, Viewer::Demo) {
            None
        } else {
            std::fs::create_dir_all(&prefs_dir)
                .map_err(|e| format!("could not create {}: {e}", prefs_dir.display()))?;
            Some(BackendAccess {
                base_url: access.base_url.clone(),
                headers: access.headers.clone(),
            })
        };
        let attach = (self.0.spawn)(SessionConfig {
            backend,
            public_origin: access.public_origin.clone(),
            prefs_dir,
        })
        .map_err(|e| format!("could not start the view: {e}"))?;
        let attachment = attach().ok_or("the view ended as it started")?;
        Ok((attach, attachment))
    }

    fn release(&self, key: &Key, socket: u64) {
        let mut slots = locked(&self.0.slots);
        let Some(slot) = slots.by_key.get_mut(key).filter(|s| s.socket == socket) else {
            return;
        };
        let runtime = tokio::runtime::Handle::try_current();
        let (Key::Device(_), Ok(runtime)) = (key, runtime) else {
            slots.by_key.remove(key);
            return;
        };
        slot.end_socket = None;
        slot.detached_at = Some(Instant::now());
        let sessions = Arc::downgrade(&self.0);
        let keep = self.0.limits.keep_detached;
        let key = key.clone();
        runtime.spawn(async move {
            tokio::time::sleep(keep).await;
            if let Some(inner) = sessions.upgrade() {
                let mut slots = locked(&inner.slots);
                if slots.by_key.get(&key).is_some_and(|s| s.socket == socket) {
                    slots.by_key.remove(&key);
                }
            }
        });
    }

    pub(crate) fn forget_device(&self, id: &str) {
        if !safe_id(id) {
            return;
        }
        let slot = locked(&self.0.slots)
            .by_key
            .remove(&Key::Device(id.to_string()));
        let folder = self.folder(id);
        if let Some(mut slot) = slot {
            slot.end_socket(Ending::Revoked);
            // why: a session may still save as it ends, which would bring the folder back.
            if let Some(mut last) = (slot.attach)() {
                let folder = folder.clone();
                tokio::spawn(async move {
                    let ended = async { while last.from_session.recv().await.is_some() {} };
                    let _ = tokio::time::timeout(SESSION_END_WAIT, ended).await;
                    let _ = tokio::task::spawn_blocking(move || remove_folder(&folder)).await;
                });
            }
        }
        remove_folder(&folder);
    }

    // why: a session keeps requests open to this same server, which would hold up its shutdown.
    pub(crate) fn close(&self) {
        let slots = std::mem::take(&mut locked(&self.0.slots).by_key);
        for mut slot in slots.into_values() {
            slot.end_socket(Ending::ShuttingDown);
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        locked(&self.0.slots).by_key.len()
    }
}
