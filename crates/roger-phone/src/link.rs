use futures_util::future::{abortable, AbortHandle};
use roger_protocol::{
    ApiCommand, ApiResponse, ClientWsMessage, StateSnapshotBundle, StreamCommand, StreamEvent,
    StreamTarget, DEVICE_FORBIDDEN,
};
use roger_state::{ApiError, AppState, BackendClient, BackendEffect, LinkEvent, WakeCallback};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::rc::Rc;
use std::time::Instant;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::task::{spawn_local, JoinHandle};

const NO_FILE_UPLOADS: &str = "Attaching files from a path isn't available on the phone yet.";

enum Answer {
    Loaded(Result<Box<StateSnapshotBundle>, ApiError>),
    Finished(Box<ApiCommand>, Result<ApiResponse, ApiError>, u64),
    Streamed(u64, StreamTarget, StreamEvent),
    StreamEnded(u64, StreamTarget, Result<(), ApiError>),
}

type Answers = Rc<RefCell<VecDeque<Answer>>>;

pub(crate) struct Link {
    client: BackendClient,
    wake: WakeCallback,
    link: UnboundedReceiver<LinkEvent>,
    outbound: UnboundedSender<ClientWsMessage>,
    socket: JoinHandle<()>,
    answers: Answers,
    streams: HashMap<StreamTarget, (u64, AbortHandle)>,
    last_stream: u64,
}

impl Link {
    pub(crate) fn open(client: BackendClient, wake: WakeCallback) -> Self {
        let (link, outbound, socket) = open_socket(&client, &wake);
        let opened = Self {
            client,
            wake,
            link,
            outbound,
            socket,
            answers: Rc::default(),
            streams: HashMap::new(),
            last_stream: 0,
        };
        opened.load();
        opened
    }

    fn answer_with(&self, work: impl Future<Output = Answer> + 'static) {
        let (answers, wake) = (Rc::clone(&self.answers), self.wake.clone());
        spawn_local(async move {
            let answer = work.await;
            answers.borrow_mut().push_back(answer);
            wake();
        });
    }

    fn load(&self) {
        let client = self.client.clone();
        self.answer_with(
            async move { Answer::Loaded(client.fetch_bootstrap().await.map(Box::new)) },
        );
    }

    fn reconnect(&mut self) {
        self.socket.abort();
        (self.link, self.outbound, self.socket) = open_socket(&self.client, &self.wake);
        self.load();
    }

    pub(crate) fn has_pending(&self) -> bool {
        !self.link.is_empty() || !self.answers.borrow().is_empty()
    }

    pub(crate) fn run(&mut self, effect: BackendEffect, state: &mut AppState) {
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
                    Rc::clone(&self.answers),
                    self.wake.clone(),
                );
                spawn_local(async move {
                    for command in commands {
                        let started = Instant::now();
                        let result = client.execute(&command).await;
                        let took = elapsed_ms(started);
                        answers
                            .borrow_mut()
                            .push_back(Answer::Finished(Box::new(command), result, took));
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
            BackendEffect::Upload { draft, key, .. } => {
                state.apply_upload(&draft, &key, Err(NO_FILE_UPLOADS.to_owned()));
            }
            BackendEffect::Socket(message) => {
                let _ = self.outbound.send(message);
            }
            BackendEffect::RefreshBootstrap => self.load(),
            BackendEffect::Reconnect => self.reconnect(),
            _ => {}
        }
    }

    fn start_stream(&mut self, command: StreamCommand) {
        self.last_stream += 1;
        let (id, target) = (self.last_stream, command.target());
        let (client, answers, wake) = (
            self.client.clone(),
            Rc::clone(&self.answers),
            self.wake.clone(),
        );
        let to = target.clone();
        let (reading, handle) = abortable(async move {
            let streamed = Rc::clone(&answers);
            let woken = wake.clone();
            let from = to.clone();
            let result = client
                .stream(&command, move |event| {
                    streamed
                        .borrow_mut()
                        .push_back(Answer::Streamed(id, from.clone(), event));
                    woken();
                })
                .await;
            answers
                .borrow_mut()
                .push_back(Answer::StreamEnded(id, to, result));
            wake();
        });
        spawn_local(async move {
            let _ = reading.await;
        });
        if let Some((_, earlier)) = self.streams.insert(target, (id, handle)) {
            earlier.abort();
        }
    }

    fn is_current(&self, id: u64, target: &StreamTarget) -> bool {
        self.streams
            .get(target)
            .is_some_and(|(current, _)| *current == id)
    }

    pub(crate) fn drain(&mut self, state: &mut AppState) -> bool {
        let mut changed = false;
        while let Ok(event) = self.link.try_recv() {
            apply_link_event(event, state);
            changed = true;
        }
        loop {
            let next = self.answers.borrow_mut().pop_front();
            let Some(answer) = next else {
                break;
            };
            self.apply(answer, state);
            changed = true;
        }
        changed
    }

    fn apply(&mut self, answer: Answer, state: &mut AppState) {
        match answer {
            Answer::Loaded(Ok(mut bundle)) => {
                bundle
                    .failures
                    .retain(|failure| !failure.error.starts_with(DEVICE_FORBIDDEN));
                state.apply_bootstrap(*bundle);
            }
            Answer::Loaded(Err(error)) => state.load_failed(&error.message),
            Answer::Finished(command, result, took) => {
                state.record_api_call(&command, result.as_ref().err(), took);
                match result {
                    Ok(response) => state.apply_response(&command, response),
                    Err(error) if error.message.starts_with(DEVICE_FORBIDDEN) => {}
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
        }
    }
}

type Socket = (
    UnboundedReceiver<LinkEvent>,
    UnboundedSender<ClientWsMessage>,
    JoinHandle<()>,
);

fn open_socket(client: &BackendClient, wake: &WakeCallback) -> Socket {
    let (link_tx, link) = unbounded_channel();
    let (outbound, outbound_rx) = unbounded_channel();
    let socket = client.spawn_link(link_tx, outbound_rx, Some(wake.clone()));
    (link, outbound, socket)
}

fn apply_link_event(event: LinkEvent, state: &mut AppState) {
    match event {
        LinkEvent::Status(status) => state.set_connection(status),
        LinkEvent::Server(event) => state.apply_server_event(event),
        LinkEvent::Resynced(bundle) => state.resync_after_reconnect(*bundle),
        LinkEvent::ResyncFailed(_) => state.resync_failed(),
    }
}

fn elapsed_ms(started: Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}
