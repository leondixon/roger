use roger_protocol::{Sandbox, SandboxListResponse, SandboxStatus};
use serde::{Deserialize, Serialize};

pub const SANDBOX_POLL_MS: i64 = 500;
pub const SANDBOX_HEARTBEAT_MS: i64 = 60_000;
const MAX_POLL_FAILURES: u32 = 20;
const GONE_NOTICE: &str = "The sandbox stopped, so the preview is no longer connected.";
const START_ERROR: &str = "The sandbox could not start.";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxPhase {
    /// Sandboxes are unsupported here, or that is not known yet.
    #[default]
    Hidden,
    Idle,
    Starting,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxConnection {
    pub id: String,
    /// Changes whenever the preview must reload.
    pub load: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxState {
    pub phase: SandboxPhase,
    /// Sandbox the preview is connected to.
    pub connection: Option<SandboxConnection>,
    pub model_available: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
}

impl Default for SandboxState {
    fn default() -> Self {
        Self {
            phase: SandboxPhase::Hidden,
            connection: None,
            model_available: true,
            error: None,
            notice: None,
        }
    }
}

/// What the owner must ask the backend for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxAction {
    List,
    /// Delete `replaces` first when set, ignoring a failure, then create.
    Create {
        artifact_id: String,
        replaces: Option<String>,
    },
    Get {
        id: String,
        failures: u32,
    },
    /// Send a heartbeat, then get the sandbox.
    ///
    /// why: a heartbeat says nothing about health, so the status is read too.
    Beat {
        id: String,
    },
    Reset {
        id: String,
    },
    Stop {
        id: String,
    },
    /// Send a heartbeat and ignore the result.
    KeepAlive {
        id: String,
    },
    /// Delete and ignore the result.
    Discard {
        id: String,
    },
}

/// One request, to be handed back with its answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxCall {
    pub action: SandboxAction,
    run: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxError {
    /// HTTP status, or None when the backend was not reached.
    pub status: Option<u16>,
    pub message: String,
}

impl SandboxError {
    fn is_gone(&self) -> bool {
        self.status == Some(404)
    }

    fn message_or(self, fallback: &str) -> String {
        if self.message.is_empty() {
            fallback.into()
        } else {
            self.message
        }
    }
}

/// State of the sandbox behind one artifact's preview. Use one session per artifact and drop it
/// when the canvas closes; the sandbox itself keeps running until stopped or idle.
///
/// The owner sends each `SandboxCall` it is given and passes the answer to `on_list`, `on_sandbox`
/// or `on_stopped`, and calls `poll` once `next_call_at` has passed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SandboxSession {
    artifact_id: String,
    state: SandboxState,
    sandbox_id: Option<String>,
    next: Option<(i64, SandboxCall)>,
    /// Raised by every user action and lost sandbox, so late answers to older requests are ignored.
    run: u64,
    loads: u64,
}

impl SandboxSession {
    pub fn new(artifact_id: impl Into<String>) -> Self {
        Self {
            artifact_id: artifact_id.into(),
            ..Default::default()
        }
    }

    pub fn state(&self) -> &SandboxState {
        &self.state
    }

    pub fn next_call_at(&self) -> Option<i64> {
        self.next.as_ref().map(|(at, _)| *at)
    }

    pub fn poll(&mut self, now_ms: i64) -> Option<SandboxCall> {
        self.next
            .take_if(|(at, _)| now_ms >= *at)
            .map(|(_, call)| call)
    }

    /// Reconnects to a sandbox already running for this artifact.
    pub fn init(&self) -> SandboxCall {
        self.call(SandboxAction::List)
    }

    /// Also "Try again" after a failure.
    pub fn start(&mut self) -> Option<SandboxCall> {
        let replaces = match self.state.phase {
            SandboxPhase::Idle => None,
            SandboxPhase::Failed => self.sandbox_id.take(),
            _ => return None,
        };
        self.next_run();
        self.sandbox_id = None;
        self.state = SandboxState {
            phase: SandboxPhase::Starting,
            ..self.disconnected()
        };
        Some(self.call(SandboxAction::Create {
            artifact_id: self.artifact_id.clone(),
            replaces,
        }))
    }

    /// The preview stays connected until the sandbox is ready again.
    pub fn reset(&mut self) -> Option<SandboxCall> {
        if self.state.phase != SandboxPhase::Ready {
            return None;
        }
        let id = self.sandbox_id.clone()?;
        self.next_run();
        self.state.phase = SandboxPhase::Starting;
        Some(self.call(SandboxAction::Reset { id }))
    }

    pub fn stop(&mut self) -> Option<SandboxCall> {
        let id = self.sandbox_id.clone()?;
        self.next_run();
        self.go_idle(None);
        Some(self.call(SandboxAction::Stop { id }))
    }

    /// Closes a failure or a notice.
    pub fn dismiss(&mut self) -> Option<SandboxCall> {
        if self.state.phase != SandboxPhase::Failed {
            self.state.notice = None;
            return None;
        }
        let id = self.sandbox_id.take();
        self.next_run();
        self.go_idle(None);
        id.map(|id| self.call(SandboxAction::Discard { id }))
    }

    /// Call only when the list was read: a backend without sandboxes keeps the button hidden.
    pub fn on_list(
        &mut self,
        call: &SandboxCall,
        list: SandboxListResponse,
        now_ms: i64,
    ) -> Option<SandboxCall> {
        if self.is_stale(call) || !list.supported {
            return None;
        }
        let own = list
            .sandboxes
            .into_iter()
            .filter(|sandbox| sandbox.artifact_id == self.artifact_id)
            .min_by_key(|sandbox| match sandbox.status {
                SandboxStatus::Ready => 0,
                SandboxStatus::Starting => 1,
                SandboxStatus::Failed | SandboxStatus::Unknown => 2,
            });
        let Some(existing) = own else {
            self.go_idle(None);
            return None;
        };
        // why: reopening the canvas counts as use, so the idle stop must not win the first minute.
        let keep_alive = (existing.status == SandboxStatus::Ready).then(|| {
            self.call(SandboxAction::KeepAlive {
                id: existing.id.clone(),
            })
        });
        self.apply(existing, now_ms);
        keep_alive
    }

    /// The answer to a create, get, beat or reset.
    pub fn on_sandbox(
        &mut self,
        call: &SandboxCall,
        answer: Result<Sandbox, SandboxError>,
        now_ms: i64,
    ) {
        if self.is_stale(call) {
            return;
        }
        let error = match (answer, &call.action) {
            (Ok(sandbox), SandboxAction::Beat { .. }) if sandbox.status == SandboxStatus::Ready => {
                self.state.model_available = sandbox.model_available;
                self.schedule(call.action.clone(), now_ms + SANDBOX_HEARTBEAT_MS);
                return;
            }
            (Ok(sandbox), _) => return self.apply(sandbox, now_ms),
            (Err(error), _) => error,
        };
        match &call.action {
            SandboxAction::Create { .. } => self.fail(error.message_or(START_ERROR)),
            _ if error.is_gone() => {
                self.next_run();
                self.go_idle(Some(GONE_NOTICE));
            }
            SandboxAction::Beat { .. } => {
                self.schedule(call.action.clone(), now_ms + SANDBOX_HEARTBEAT_MS);
            }
            SandboxAction::Get { id, failures } if failures + 1 < MAX_POLL_FAILURES => {
                let action = SandboxAction::Get {
                    id: id.clone(),
                    failures: failures + 1,
                };
                self.schedule(action, now_ms + SANDBOX_POLL_MS);
            }
            SandboxAction::Reset { .. } => {
                self.fail(error.message_or("The sandbox could not be reset."));
            }
            _ => self.fail(error.message_or("Could not reach the sandbox.")),
        }
    }

    pub fn on_stopped(&mut self, call: &SandboxCall, answer: Result<(), SandboxError>) {
        if !self.is_stale(call) && answer.is_err_and(|error| !error.is_gone()) {
            self.state.notice =
                Some("Could not stop the sandbox. It stops by itself after 30 minutes.".into());
        }
    }

    fn call(&self, action: SandboxAction) -> SandboxCall {
        SandboxCall {
            action,
            run: self.run,
        }
    }

    fn is_stale(&self, call: &SandboxCall) -> bool {
        call.run != self.run
    }

    fn next_run(&mut self) {
        self.next = None;
        self.run += 1;
    }

    fn schedule(&mut self, action: SandboxAction, at: i64) {
        self.next = Some((at, self.call(action)));
    }

    fn disconnected(&self) -> SandboxState {
        SandboxState {
            model_available: self.state.model_available,
            ..Default::default()
        }
    }

    fn go_idle(&mut self, notice: Option<&str>) {
        self.sandbox_id = None;
        self.state = SandboxState {
            phase: SandboxPhase::Idle,
            notice: notice.map(str::to_owned),
            ..self.disconnected()
        };
    }

    fn fail(&mut self, error: String) {
        self.state = SandboxState {
            phase: SandboxPhase::Failed,
            error: Some(error),
            ..self.disconnected()
        };
    }

    fn apply(&mut self, sandbox: Sandbox, now_ms: i64) {
        let id = sandbox.id;
        self.sandbox_id = Some(id.clone());
        self.next = None;
        match sandbox.status {
            SandboxStatus::Failed => {
                let error = sandbox.error.filter(|error| !error.is_empty());
                self.fail(error.unwrap_or_else(|| START_ERROR.into()));
            }
            SandboxStatus::Starting => {
                self.state.phase = SandboxPhase::Starting;
                self.state.error = None;
                self.state.notice = None;
                let action = SandboxAction::Get { id, failures: 0 };
                self.schedule(action, now_ms + SANDBOX_POLL_MS);
            }
            SandboxStatus::Ready | SandboxStatus::Unknown => {
                self.loads += 1;
                self.state = SandboxState {
                    phase: SandboxPhase::Ready,
                    connection: Some(SandboxConnection {
                        id: id.clone(),
                        load: self.loads,
                    }),
                    model_available: sandbox.model_available,
                    error: None,
                    notice: None,
                };
                self.schedule(SandboxAction::Beat { id }, now_ms + SANDBOX_HEARTBEAT_MS);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SandboxPhase::{Failed, Hidden, Idle, Ready, Starting};

    fn sandbox(status: SandboxStatus) -> Sandbox {
        Sandbox {
            id: "s1".into(),
            artifact_id: "art_1".into(),
            status,
            model_available: true,
            ..Default::default()
        }
    }

    fn list(sandboxes: Vec<Sandbox>) -> SandboxListResponse {
        SandboxListResponse {
            supported: true,
            sandboxes,
            ..Default::default()
        }
    }

    fn error(status: Option<u16>, message: &str) -> SandboxError {
        SandboxError {
            status,
            message: message.into(),
        }
    }

    fn offline() -> SandboxError {
        error(None, "Failed to fetch")
    }

    fn gone() -> SandboxError {
        error(Some(404), "Sandbox not found")
    }

    fn idle() -> SandboxSession {
        let mut session = SandboxSession::new("art_1");
        let call = session.init();
        assert_eq!(session.on_list(&call, list(vec![]), 0), None);
        assert_eq!(session.state().phase, Idle);
        session
    }

    fn started(answer: Result<Sandbox, SandboxError>) -> SandboxSession {
        let mut session = idle();
        let call = session.start().unwrap();
        session.on_sandbox(&call, answer, 0);
        session
    }

    fn ready() -> SandboxSession {
        let session = started(Ok(sandbox(SandboxStatus::Ready)));
        assert_eq!(session.state().phase, Ready);
        session
    }

    fn load(session: &SandboxSession) -> Option<u64> {
        let connection = session.state().connection.as_ref();
        connection.map(|connection| connection.load)
    }

    #[test]
    fn stays_hidden_when_sandboxes_are_unsupported() {
        let mut session = SandboxSession::new("art_1");
        let call = session.init();
        session.on_list(&call, SandboxListResponse::default(), 0);
        assert_eq!(session.state().phase, Hidden);
        assert_eq!(session.start(), None);
    }

    #[test]
    fn polls_until_ready_then_beats_every_minute() {
        let mut session = started(Ok(sandbox(SandboxStatus::Starting)));
        assert_eq!(session.state().phase, Starting);
        assert_eq!(session.state().connection, None);

        assert_eq!(session.poll(499), None);
        let call = session.poll(500).unwrap();
        assert_eq!(session.poll(500), None);
        session.on_sandbox(&call, Ok(sandbox(SandboxStatus::Starting)), 500);
        let call = session.poll(1000).unwrap();
        let without_model = Sandbox {
            model_available: false,
            ..sandbox(SandboxStatus::Ready)
        };
        session.on_sandbox(&call, Ok(without_model), 1000);
        assert_eq!(session.state().phase, Ready);
        assert!(!session.state().model_available);
        assert_eq!(load(&session), Some(1));

        assert_eq!(session.poll(60_999), None);
        let call = session.poll(61_000).unwrap();
        assert_eq!(call.action, SandboxAction::Beat { id: "s1".into() });
        session.on_sandbox(&call, Ok(sandbox(SandboxStatus::Ready)), 61_000);
        assert!(session.state().model_available);
        assert_eq!(load(&session), Some(1));
        assert_eq!(session.next_call_at(), Some(121_000));
    }

    #[test]
    fn reconnects_to_this_artifacts_sandbox_and_ignores_others() {
        let mut session = SandboxSession::new("art_1");
        let call = session.init();
        let own = |id: &str, status| Sandbox {
            id: id.into(),
            ..sandbox(status)
        };
        let other = Sandbox {
            artifact_id: "art_2".into(),
            ..own("other", SandboxStatus::Ready)
        };
        let sandboxes = vec![
            other,
            own("broken", SandboxStatus::Failed),
            own("mine", SandboxStatus::Ready),
        ];
        let next = session.on_list(&call, list(sandboxes), 0).unwrap();
        assert_eq!(next.action, SandboxAction::KeepAlive { id: "mine".into() });
        assert_eq!(session.state().phase, Ready);
        assert_eq!(session.state().connection.as_ref().unwrap().id, "mine");
    }

    #[test]
    fn try_again_replaces_a_failed_sandbox() {
        let mut session = started(Ok(Sandbox {
            error: Some("Git is missing".into()),
            ..sandbox(SandboxStatus::Failed)
        }));
        assert_eq!(session.state().phase, Failed);
        assert_eq!(session.state().error.as_deref(), Some("Git is missing"));
        assert_eq!(session.next_call_at(), None);

        let call = session.start().unwrap();
        assert_eq!(
            call.action,
            SandboxAction::Create {
                artifact_id: "art_1".into(),
                replaces: Some("s1".into())
            }
        );
        session.on_sandbox(&call, Ok(sandbox(SandboxStatus::Ready)), 0);
        assert_eq!(session.state().phase, Ready);
    }

    #[test]
    fn a_refused_start_says_why_and_can_be_dismissed() {
        let mut session = started(Err(error(Some(409), "Too many sandboxes")));
        assert_eq!(session.state().phase, Failed);
        assert_eq!(session.state().error.as_deref(), Some("Too many sandboxes"));
        assert_eq!(session.dismiss(), None);
        assert_eq!(
            (session.state().phase, &session.state().error),
            (Idle, &None)
        );

        let silent = started(Err(error(Some(500), "")));
        assert_eq!(silent.state().error.as_deref(), Some(START_ERROR));
    }

    #[test]
    fn dismissing_a_failed_sandbox_deletes_it() {
        let mut session = started(Ok(sandbox(SandboxStatus::Failed)));
        let call = session.dismiss().unwrap();
        assert_eq!(call.action, SandboxAction::Discard { id: "s1".into() });
        assert_eq!(session.state().phase, Idle);
    }

    #[test]
    fn a_beat_that_finds_the_sandbox_gone_disconnects_with_a_notice() {
        let mut session = ready();
        let call = session.poll(60_000).unwrap();
        session.on_sandbox(&call, Err(gone()), 60_000);
        assert_eq!(session.state().phase, Idle);
        assert_eq!(session.state().connection, None);
        assert_eq!(session.state().notice.as_deref(), Some(GONE_NOTICE));
        assert_eq!(session.next_call_at(), None);
        session.dismiss();
        assert_eq!(session.state().notice, None);
    }

    #[test]
    fn a_failed_beat_keeps_the_connection() {
        let mut session = ready();
        let call = session.poll(60_000).unwrap();
        session.on_sandbox(&call, Err(offline()), 60_000);
        assert_eq!(session.state().phase, Ready);
        assert!(session.poll(120_000).is_some());
    }

    #[test]
    fn gives_up_on_a_sandbox_that_cannot_be_checked() {
        let mut session = started(Ok(sandbox(SandboxStatus::Starting)));
        for attempt in 1..=20 {
            assert_eq!(session.state().phase, Starting, "attempt {attempt}");
            let now = attempt * SANDBOX_POLL_MS;
            let call = session.poll(now).unwrap();
            session.on_sandbox(&call, Err(offline()), now);
        }
        assert_eq!(session.state().phase, Failed);
        assert_eq!(session.state().error.as_deref(), Some("Failed to fetch"));
        assert_eq!(session.next_call_at(), None);
    }

    #[test]
    fn a_reset_keeps_the_preview_until_it_can_reload() {
        let mut session = ready();
        let call = session.reset().unwrap();
        assert_eq!(call.action, SandboxAction::Reset { id: "s1".into() });
        session.on_sandbox(&call, Ok(sandbox(SandboxStatus::Starting)), 0);
        assert_eq!((session.state().phase, load(&session)), (Starting, Some(1)));
        let call = session.poll(500).unwrap();
        session.on_sandbox(&call, Ok(sandbox(SandboxStatus::Ready)), 500);
        assert_eq!((session.state().phase, load(&session)), (Ready, Some(2)));
    }

    #[test]
    fn a_stop_ignores_a_beat_still_in_flight() {
        let mut session = ready();
        let beat = session.poll(60_000).unwrap();
        let stop = session.stop().unwrap();
        assert_eq!(stop.action, SandboxAction::Stop { id: "s1".into() });
        session.on_sandbox(&beat, Ok(sandbox(SandboxStatus::Ready)), 60_100);
        session.on_stopped(&stop, Ok(()));
        assert_eq!(session.state().phase, Idle);
        assert_eq!((load(&session), &session.state().notice), (None, &None));
        assert_eq!(session.next_call_at(), None);
    }

    #[test]
    fn a_failed_stop_says_when_the_sandbox_ends_by_itself() {
        for (answer, has_notice) in [(gone(), false), (offline(), true)] {
            let mut session = ready();
            let stop = session.stop().unwrap();
            session.on_stopped(&stop, Err(answer));
            assert_eq!(session.state().notice.is_some(), has_notice);
        }
    }

    #[test]
    fn survives_a_round_trip_through_json() {
        let session = ready();
        let json = serde_json::to_string(&session).unwrap();
        assert_eq!(
            serde_json::from_str::<SandboxSession>(&json).unwrap(),
            session
        );
    }
}
