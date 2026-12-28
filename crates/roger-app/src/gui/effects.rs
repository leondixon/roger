use roger_protocol::{
    ApiCommand, ApiResponse, Attachment, ClientWsMessage, ServerEvent, StateSnapshotBundle,
    StreamCommand, StreamEvent, StreamTarget,
};
use roger_state::{
    ApiError, AppState, BackendClient, BackendEffect, LinkEvent, WakeCallback,
};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::AbortHandle;

pub(super) enum Answer {
    Loaded(Result<Box<StateSnapshotBundle>, ApiError>),
    Finished(Box<ApiCommand>, Result<ApiResponse, ApiError>, u64),
    Streamed(u64, StreamTarget, StreamEvent),
    StreamEnded(u64, StreamTarget, Result<(), ApiError>),
    Uploaded {
        draft: String,
        key: String,
        result: Result<Attachment, String>,
    },
}

pub(super) enum Arrival {
    Link(Box<LinkEvent>),
    Answer(Answer),
}

impl Arrival {
    pub(super) fn streams_text(&self) -> bool {
        match self {
            Self::Link(link) => matches!(
                link.as_ref(),
                LinkEvent::Server(ServerEvent::ChatDelta { .. } | ServerEvent::ChatThought { .. })
            ),
            Self::Answer(answer) => matches!(
                answer,
                Answer::Streamed(_, _, StreamEvent::Delta(_) | StreamEvent::Thought(_))
            ),
        }
    }
}

pub(super) struct EventReplay {
    pub(super) events: Vec<ServerEvent>,
    pub(super) every: Duration,
    pub(super) sent: usize,
    pub(super) count: usize,
    pub(super) next_at: Instant,
}

impl EventReplay {
    pub(super) fn next_due(&mut self, now: Instant) -> Option<Arrival> {
        if self.sent >= self.count || now < self.next_at {
            return None;
        }
        let event = self.events[self.sent % self.events.len()].clone();
        self.sent += 1;
        self.next_at += self.every;
        Some(Arrival::Link(Box::new(LinkEvent::Server(event))))
    }

    pub(super) fn wakes_at(&self) -> Option<Instant> {
        (self.sent < self.count).then_some(self.next_at)
    }
}

pub(super) struct BackendLink {
    runtime: Runtime,
    client: BackendClient,
    wake: WakeCallback,
    link: UnboundedReceiver<LinkEvent>,
    outbound: UnboundedSender<ClientWsMessage>,
    socket: AbortHandle,
    answers_tx: UnboundedSender<Answer>,
    answers: UnboundedReceiver<Answer>,
    /// why: the number tells a reply from a stopped earlier one whose last parts may still arrive.
    streams: HashMap<StreamTarget, (u64, AbortHandle)>,
    last_stream: u64,
}

impl BackendLink {
    pub(super) fn open(client: BackendClient, wake: WakeCallback) -> std::io::Result<Self> {
        let runtime = Runtime::new()?;
        let (link, outbound, socket) = open_socket(&runtime, &client, &wake);
        let (answers_tx, answers) = unbounded_channel();
        let opened = Self {
            runtime,
            client,
            wake,
            link,
            outbound,
            socket,
            answers_tx,
            answers,
            streams: HashMap::new(),
            last_stream: 0,
        };
        opened.load();
        Ok(opened)
    }

    fn reconnect(&mut self) {
        self.socket.abort();
        (self.link, self.outbound, self.socket) =
            open_socket(&self.runtime, &self.client, &self.wake);
        self.load();
    }

    fn answer_with(&self, work: impl Future<Output = Answer> + Send + 'static) {
        let (answers, wake) = (self.answers_tx.clone(), self.wake.clone());
        self.runtime.spawn(async move {
            // why: sending fails only once the window is closed, when nobody waits for the answer.
            let _ = answers.send(work.await);
            wake();
        });
    }

    fn load(&self) {
        let client = self.client.clone();
        self.answer_with(
            async move { Answer::Loaded(client.fetch_bootstrap().await.map(Box::new)) },
        );
    }

    pub(super) fn run(&mut self, effect: BackendEffect, state: &mut AppState) {
        match effect {
            BackendEffect::Api(command) => {
                let client = self.client.clone();
                self.answer_with(async move {
                    let started = Instant::now();
                    let result = client.execute(&command).await;
                    Answer::Finished(command, result, elapsed_ms(started))
                });
            }
            BackendEffect::Batch(commands) => {
                let (client, answers, wake) = (
                    self.client.clone(),
                    self.answers_tx.clone(),
                    self.wake.clone(),
                );
                self.runtime.spawn(async move {
                    for command in commands {
                        let started = Instant::now();
                        let result = client.execute(&command).await;
                        let took = elapsed_ms(started);
                        let _ = answers.send(Answer::Finished(Box::new(command), result, took));
                        wake();
                    }
                });
            }
            BackendEffect::Stream(command) => self.start_stream(*command),
            BackendEffect::StopStream(target) => {
                if let Some((_, reading)) = self.streams.remove(&target) {
                    reading.abort();
                }
                state.apply_stream_stopped(&target);
            }
            BackendEffect::Upload { draft, key, path } => {
                let client = self.client.clone();
                self.answer_with(async move {
                    let result = upload(&client, path).await;
                    Answer::Uploaded { draft, key, result }
                });
            }
            BackendEffect::Socket(message) => {
                // why: the connection task only ends together with this window.
                let _ = self.outbound.send(message);
            }
            BackendEffect::RefreshBootstrap => self.load(),
            BackendEffect::Reconnect => self.reconnect(),
            BackendEffect::SavePrefs
            | BackendEffect::Hub(_)
            | BackendEffect::ReloadTokens
            | BackendEffect::ReloadViews
            | BackendEffect::ReloadDevBackend
            | BackendEffect::SetDevAutoSync(_)
            | BackendEffect::ToggleQuickEntry
            | BackendEffect::Native(_)
            | BackendEffect::Ui(_) => unreachable!("the window carries this out itself"),
        }
    }

    fn start_stream(&mut self, command: StreamCommand) {
        self.last_stream += 1;
        let (id, target) = (self.last_stream, command.target());
        let (client, answers, wake) = (
            self.client.clone(),
            self.answers_tx.clone(),
            self.wake.clone(),
        );
        let to = target.clone();
        let reading = self.runtime.spawn(async move {
            let result = client
                .stream(&command, |event| {
                    let _ = answers.send(Answer::Streamed(id, to.clone(), event));
                    wake();
                })
                .await;
            let _ = answers.send(Answer::StreamEnded(id, to.clone(), result));
            wake();
        });
        let earlier = self.streams.insert(target, (id, reading.abort_handle()));
        if let Some((_, reading)) = earlier {
            reading.abort();
        }
    }

    fn is_current(&self, id: u64, target: &StreamTarget) -> bool {
        self.streams
            .get(target)
            .is_some_and(|(current, _)| *current == id)
    }

    pub(super) fn try_next(&mut self) -> Option<Arrival> {
        if let Ok(event) = self.link.try_recv() {
            return Some(Arrival::Link(Box::new(event)));
        }
        self.answers.try_recv().ok().map(Arrival::Answer)
    }

    pub(super) fn apply(&mut self, arrival: Arrival, state: &mut AppState) {
        let answer = match arrival {
            Arrival::Link(event) => return apply_link_event(*event, state),
            Arrival::Answer(answer) => answer,
        };
        match answer {
            Answer::Loaded(Ok(bundle)) => {
                state.apply_bootstrap(*bundle);
            }
            Answer::Loaded(Err(error)) => {
                state.load_failed(&error.message);
            }
            Answer::Finished(command, result, took) => {
                state.record_api_call(&command, result.as_ref().err(), took);
                match result {
                    Ok(response) => state.apply_response(&command, response),
                    Err(error) => state.apply_failure(&command, &error),
                }
            }
            Answer::Streamed(id, target, event) => {
                if self.is_current(id, &target) {
                    state.apply_stream_event(&target, event);
                }
            }
            Answer::StreamEnded(id, target, result) => {
                if self.is_current(id, &target) {
                    self.streams.remove(&target);
                    state.apply_stream_end(&target, result);
                }
            }
            Answer::Uploaded { draft, key, result } => state.apply_upload(&draft, &key, result),
        }
    }
}

type Socket = (
    UnboundedReceiver<LinkEvent>,
    UnboundedSender<ClientWsMessage>,
    AbortHandle,
);

fn open_socket(runtime: &Runtime, client: &BackendClient, wake: &WakeCallback) -> Socket {
    let (link_tx, link) = unbounded_channel();
    let (outbound, outbound_rx) = unbounded_channel();
    let _guard = runtime.enter();
    let socket = client.spawn_link(link_tx, outbound_rx, Some(wake.clone()));
    (link, outbound, socket.abort_handle())
}

pub(super) fn apply_link_event(event: LinkEvent, state: &mut AppState) {
    match event {
        LinkEvent::Status(status) => state.set_connection(status),
        LinkEvent::Server(event) => state.apply_server_event(event),
        LinkEvent::Resynced(bundle) => {
            state.resync_after_reconnect(*bundle);
        }
        LinkEvent::ResyncFailed(_) => {
            state.resync_failed();
        }
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

async fn upload(client: &BackendClient, path: PathBuf) -> Result<Attachment, String> {
    let read = tokio::task::spawn_blocking(move || read_attachment(&path));
    let (name, mime, bytes) = read
        .await
        .map_err(|error| error.to_string())?
        .map_err(|error| why_unreadable(&error))?;
    client
        .upload_attachment(&name, &mime, bytes)
        .await
        .map_err(|error| error.message)
}

fn why_unreadable(error: &anyhow::Error) -> String {
    if !error.chain().any(|cause| cause.is::<std::io::Error>()) {
        return error.to_string();
    }
    tracing::warn!(detail = %format!("{error:#}"), "could not read a file to attach");
    "The file couldn't be read. Check it is still there, then attach it again.".into()
}

fn read_attachment(path: &Path) -> anyhow::Result<(String, String, Vec<u8>)> {
    let file = roger_shell::files::describe_picked_file(path)?;
    let bytes = std::fs::read(path)?;
    Ok((file.name, file.mime, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_read_is_explained_without_the_system_error() {
        let missing = read_attachment(Path::new("/nonexistent/till.png")).unwrap_err();
        assert_eq!(
            why_unreadable(&missing),
            "The file couldn't be read. Check it is still there, then attach it again."
        );
        let folder = read_attachment(Path::new("/tmp")).unwrap_err();
        assert_eq!(why_unreadable(&folder), "\"tmp\" is not a file.");
    }
}
