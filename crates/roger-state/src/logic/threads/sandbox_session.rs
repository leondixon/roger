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
    pub load: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxState {
    pub phase: SandboxPhase,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxAction {
    List,
    /// why: a failure to delete `replaces` is ignored.
    Create {
        artifact_id: String,
        replaces: Option<String>,
    },
    Get {
        id: String,
        failures: u32,
    },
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
    KeepAlive {
        id: String,
    },
    Discard {
        id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxCall {
    pub action: SandboxAction,
    run: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxError {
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

/// why: the sandbox outlives a dropped session; it runs until stopped or idle.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SandboxSession {
    artifact_id: String,
    state: SandboxState,
    sandbox_id: Option<String>,
    next: Option<(i64, SandboxCall)>,
    /// why: late answers to older requests are recognised by it and ignored.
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

    pub fn init(&self) -> SandboxCall {
        self.call(SandboxAction::List)
    }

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

    /// why: call only if the list was read, so a backend without sandboxes keeps the button hidden.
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
