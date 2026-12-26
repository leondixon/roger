use super::{ApiError, BackendClient};
use roger_protocol::{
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
    /// Loads everything the first screen needs. The orchestrator is required; each other part
    /// that fails is named in `failures`, so callers keep what they already had for it.
    pub async fn fetch_bootstrap(&self) -> Result<StateSnapshotBundle, ApiError> {
        let snapshot: ApiCommand = TaskCommand::Snapshot {}.into();
        let secondary: Vec<ApiCommand> = vec![
            ProjectCommand::List {}.into(),
            ProjectCommand::RepoIndexes {}.into(),
            SettingsCommand::Get {}.into(),
            WorkerCommand::Compute {}.into(),
            WorkerCommand::List {}.into(),
            SettingsCommand::ListAgents {}.into(),
            McpCommand::ListServers {}.into(),
            SlackCommand::Threads {}.into(),
            ChatCommand::ActiveStreams {}.into(),
        ];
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
