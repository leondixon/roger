use super::{ApiError, BackendClient};
use roger_protocol::{
    HubCommand, HubReply,
    ApiCommand, ApiResponse, ChatCommand, ChatReply, LoadFailure, McpCommand, McpReply,
    ProjectCommand, ProjectReply, SettingsCommand, SettingsReply, SlackCommand, SlackReply,
    StateSnapshotBundle, TaskCommand, TaskReply, WorkerCommand, WorkerReply,
    SNAPSHOT_BUNDLE_SCHEMA_VERSION,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn unix_timestamp_string() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("unix:{secs}")
}

impl BackendClient {
    /// why: a failed optional part is named in `failures`, so callers keep what they had for it.
    pub async fn fetch_bootstrap(&self) -> Result<StateSnapshotBundle, ApiError> {
        let snapshot: ApiCommand = TaskCommand::Snapshot {}.into();
        let mut secondary: Vec<ApiCommand> = vec![
            ProjectCommand::List {}.into(),
            ProjectCommand::RepoIndexes {}.into(),
            SettingsCommand::Get {}.into(),
            WorkerCommand::Compute {}.into(),
            WorkerCommand::List {}.into(),
            SettingsCommand::ListAgents {}.into(),
            McpCommand::ListServers {}.into(),
            SlackCommand::Threads {}.into(),
            ChatCommand::ActiveStreams {}.into(),
            HubCommand::Info {}.into(),
            HubCommand::Workers {}.into(),
        ];
        secondary.retain(|command| self.access.allows(&command.request()));
        let (orchestrator, replies) = tokio::join!(
            self.execute(&snapshot),
            futures_util::future::join_all(secondary.iter().map(|command| self.execute(command)))
        );
        let ApiResponse::Task(TaskReply::Snapshot(orchestrator)) = orchestrator? else {
            unreachable!("a command decodes to its own reply")
        };
        let mut bundle = StateSnapshotBundle {
            schema_version: SNAPSHOT_BUNDLE_SCHEMA_VERSION,
            captured_at: unix_timestamp_string(),
            source_url: Some(self.base_url.clone()),
            orchestrator: *orchestrator,
            ..Default::default()
        };
        if let Some(chat) = &bundle.orchestrator.chat {
            let messages: ApiCommand = ChatCommand::Messages {
                chat_id: chat.id.clone(),
            }
            .into();
            let reply = self.execute(&messages).await;
            absorb(&mut bundle, &messages, reply);
        }
        for (command, reply) in secondary.iter().zip(replies) {
            absorb(&mut bundle, command, reply);
        }
        // why: a newer hub may refuse more routes than this app knows about.
        bundle
            .failures
            .retain(|failure| !self.access.is_refusal(&failure.error));
        Ok(bundle)
    }
}

fn absorb(
    bundle: &mut StateSnapshotBundle,
    command: &ApiCommand,
    reply: Result<ApiResponse, ApiError>,
) {
    match reply {
        Ok(ApiResponse::Project(ProjectReply::List(projects))) => bundle.projects = *projects,
        Ok(ApiResponse::Project(ProjectReply::RepoIndexes(reply))) => {
            bundle.repo_indexes = reply.indexes;
        }
        Ok(ApiResponse::Settings(SettingsReply::Get(settings))) => {
            bundle.settings = Some(*settings);
        }
        Ok(ApiResponse::Settings(SettingsReply::ListAgents(agents))) => bundle.agents = *agents,
        Ok(ApiResponse::Worker(WorkerReply::Compute(compute))) => bundle.compute = Some(*compute),
        Ok(ApiResponse::Worker(WorkerReply::List(reply))) => bundle.workers = reply.workers,
        Ok(ApiResponse::Hub(HubReply::Info(info))) => bundle.this_machine = *info,
        Ok(ApiResponse::Hub(HubReply::Workers(roster))) => bundle.hub_workers = *roster,
        Ok(ApiResponse::Mcp(McpReply::ListServers(servers))) => bundle.mcp_servers = *servers,
        Ok(ApiResponse::Slack(SlackReply::Threads(reply))) => {
            bundle.slack_threads = reply.threads;
        }
        Ok(ApiResponse::Chat(ChatReply::ActiveStreams(streams))) => {
            bundle.active_streams = *streams;
        }
        Ok(ApiResponse::Chat(ChatReply::Messages(messages))) => bundle.chat_messages = *messages,
        Ok(other) => unreachable!("not part of the bootstrap: {other:?}"),
        Err(error) => {
            let request = command.request();
            tracing::warn!(request = %request.key(), %error, "part of the bootstrap failed");
            bundle.failures.push(LoadFailure {
                key: request.key(),
                label: request.label.to_string(),
                error: error.to_string(),
            });
        }
    }
}
