use crate::AppState;
use roger_protocol::{OrchEvent, ServerEvent, StateSnapshotBundle};

/// why: a snapshot can be older than events that arrived while it was on its way,
/// so those events are kept and applied again on top of it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Loads {
    last: u64,
    applied: u64,
    open: Vec<OpenLoad>,
    log: Vec<ServerEvent>,
    resync: Option<u64>,
    replaying: bool,
}

#[derive(Debug, Clone, Copy)]
struct OpenLoad {
    id: u64,
    log_start: usize,
}

impl Loads {
    fn begin(&mut self) -> u64 {
        self.last += 1;
        self.open.push(OpenLoad {
            id: self.last,
            log_start: self.log.len(),
        });
        self.last
    }

    fn discard(&mut self, id: u64) {
        self.open.retain(|load| load.id != id);
        if self.open.is_empty() {
            self.log.clear();
        }
    }

    fn discard_resync(&mut self) {
        if let Some(id) = self.resync.take() {
            self.discard(id);
        }
    }

    /// why: `None` means a newer snapshot is already shown.
    fn finish(&mut self, id: u64) -> Option<Vec<ServerEvent>> {
        if id < self.applied {
            self.discard(id);
            return None;
        }
        self.applied = id;
        let load = self.open.iter().find(|load| load.id == id);
        let missed = load.map_or_else(Vec::new, |load| self.log[load.log_start..].to_vec());
        self.discard(id);
        Some(missed)
    }

    pub(crate) fn is_replaying(&self) -> bool {
        self.replaying
    }
}

impl AppState {
    pub fn begin_load_sync(&mut self) -> u64 {
        self.features.shell.loads.begin()
    }

    pub fn apply_load(&mut self, id: u64, bundle: StateSnapshotBundle) {
        if let Some(missed) = self.features.shell.loads.finish(id) {
            self.apply_bootstrap(bundle);
            self.replay(missed);
        }
    }

    pub fn fail_load(&mut self, id: u64, message: &str) {
        self.features.shell.loads.discard(id);
        self.load_failed(message);
    }

    pub fn begin_resync(&mut self) {
        let loads = &mut self.features.shell.loads;
        loads.discard_resync();
        loads.resync = Some(loads.begin());
    }

    pub(crate) fn apply_resync(&mut self, bundle: StateSnapshotBundle) {
        match self.features.shell.loads.resync.take() {
            Some(id) => self.apply_load(id, bundle),
            None => self.apply_bootstrap(bundle),
        }
    }

    pub(crate) fn discard_resync(&mut self) {
        self.features.shell.loads.discard_resync();
    }

    pub(crate) fn record_for_loads(&mut self, event: &ServerEvent) {
        let loads = &mut self.features.shell.loads;
        if !loads.open.is_empty() && !loads.replaying && changes_snapshot(event) {
            loads.log.push(event.clone());
        }
    }

    fn replay(&mut self, missed: Vec<ServerEvent>) {
        self.features.shell.loads.replaying = true;
        for event in missed {
            match event {
                ServerEvent::ChatUserMessage(message)
                | ServerEvent::ChatDone {
                    message: Some(message),
                    ..
                } => self.receive_message(message),
                event => self.apply_server_event(event),
            }
        }
        self.features.shell.loads.replaying = false;
        self.bump_rev();
    }
}

fn changes_snapshot(event: &ServerEvent) -> bool {
    match event {
        ServerEvent::OrchestratorEvent(event) => changes_orchestrator(event),
        ServerEvent::ChatUserMessage(_)
        | ServerEvent::ChatUpdated(_)
        | ServerEvent::PermissionRequested(_)
        | ServerEvent::PermissionResolved { .. }
        | ServerEvent::ApprovalRequested(_)
        | ServerEvent::ApprovalResolved(_)
        | ServerEvent::SettingsUpdated(_)
        | ServerEvent::RepoIndexUpdated(_)
        | ServerEvent::SlackThreadUpdated(_)
        | ServerEvent::SystemComputeUpdated(_)
        | ServerEvent::WorkersUpdated(_)
        | ServerEvent::HubInfoUpdated(_)
        | ServerEvent::HubWorkersUpdated(_) => true,
        ServerEvent::ChatDone { message, .. } => message.is_some(),
        ServerEvent::ChatStreamSnapshot(_)
        | ServerEvent::ChatDelta { .. }
        | ServerEvent::ChatThought { .. }
        | ServerEvent::ChatToolCall { .. }
        | ServerEvent::ChatPlan { .. }
        | ServerEvent::ChatUsage { .. }
        | ServerEvent::ChatDiff { .. }
        | ServerEvent::ChatError { .. }
        | ServerEvent::BrowserScreenshot(_)
        | ServerEvent::SkillsUpdated { .. }
        | ServerEvent::ClaudeUsageUpdated(_)
        | ServerEvent::ProviderLimitsUpdated(_)
        | ServerEvent::TerminalOutput { .. }
        | ServerEvent::TerminalExit { .. }
        | ServerEvent::HubTransferUpdated(_)
        | ServerEvent::HubUpdateChanged(_)
        | ServerEvent::DevicesUpdated(_)
        | ServerEvent::Unknown { .. } => false,
    }
}

fn changes_orchestrator(event: &OrchEvent) -> bool {
    match event {
        OrchEvent::TaskCreated { .. }
        | OrchEvent::TaskUpdated { .. }
        | OrchEvent::TaskTurnFinished { .. }
        | OrchEvent::TaskCompleted { .. }
        | OrchEvent::TaskFailed { .. }
        | OrchEvent::TaskCancelled { .. }
        | OrchEvent::TaskDeleted { .. }
        | OrchEvent::TaskSteps { .. }
        | OrchEvent::TaskMergeCompleted { .. }
        | OrchEvent::TaskMergeBlocked { .. }
        | OrchEvent::DecisionRequested { .. }
        | OrchEvent::DecisionUpdated { .. }
        | OrchEvent::DecisionResolved { .. }
        | OrchEvent::ArtifactPublished { .. }
        | OrchEvent::ArtifactUpdated { .. }
        | OrchEvent::PermissionRequested { .. }
        | OrchEvent::PermissionResolved { .. }
        | OrchEvent::ApprovalRequested { .. }
        | OrchEvent::ApprovalResolved { .. }
        | OrchEvent::PlanReplyUpdated { .. }
        | OrchEvent::PlanSideChatUpdated { .. }
        | OrchEvent::StandaloneChatUpdated { .. }
        | OrchEvent::ThreadProposalUpdated { .. }
        | OrchEvent::RoutingCorrected { .. } => true,
        OrchEvent::TaskProgress { .. }
        | OrchEvent::PlanReplyProgress { .. }
        | OrchEvent::PlanSideChatProgress { .. }
        | OrchEvent::ArtifactSideChatUpdated { .. }
        | OrchEvent::PlanExplainerStatus { .. }
        | OrchEvent::McpSetupUpdated { .. }
        | OrchEvent::WorkerPairCardUpdated { .. }
        | OrchEvent::WorkspaceRepoCardUpdated { .. }
        | OrchEvent::TerminalCardUpdated { .. }
        | OrchEvent::VaultCardUpdated { .. }
        | OrchEvent::WakeupStatus { .. }
        | OrchEvent::TaskTestRunUpdated { .. }
        | OrchEvent::ProjectOriginStatus { .. }
        | OrchEvent::RepoCheckoutUpdated { .. }
        | OrchEvent::ModelChanged { .. }
        | OrchEvent::TaskBaseSynced { .. }
        | OrchEvent::Unknown => false,
    }
}
