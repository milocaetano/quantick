//! Lazy pane worker with a bounded source mailbox and one replaceable view
//! request, started on its host's threads ([`WorkerThreads`]).
use super::{FlowChunk, FlowRequest, FlowRunner, FlowTapeFrame, FlowWorkerCache};
use crate::book_worker::recovered;
use quantick_backpressure::worker::{WorkerLife, WorkerThreads};
use std::marker::PhantomData;
use std::sync::{
    Arc, Mutex, TryLockError,
    mpsc::{self, Receiver, SyncSender},
};

/// Capacity of the FLOW worker's bounded input queue, in chunks; one wake drains at most this many.
const QUEUE_CHUNKS: usize = 2;

enum Message {
    Chunk(FlowChunk),
    Wake,
}
struct Channels {
    input: SyncSender<Message>,
    request: Arc<Mutex<FlowRequest>>,
    output: Arc<Mutex<Option<Arc<FlowTapeFrame>>>>,
    thread: Box<dyn WorkerLife>,
}
/// The FLOW execution worker, started on `T` by the first request.
pub struct FlowThread<T> {
    channels: Option<Channels>,
    host: PhantomData<fn() -> T>,
}
impl<T> Default for FlowThread<T> {
    fn default() -> Self {
        Self {
            channels: None,
            host: PhantomData,
        }
    }
}
impl<T: WorkerThreads> FlowRunner for FlowThread<T> {
    /// Returns true when a disconnected worker was reseeded and needs its source again.
    fn request(&mut self, request: &FlowRequest, notify: bool) -> bool {
        let stopped = self
            .channels
            .as_ref()
            .is_some_and(|channels| channels.thread.is_finished());
        if stopped {
            tracing::error!(target:"quantick::app", schema_version=1_u8,
                event_code="FLOW_EXECUTION_WORKER_DOWN", action="reseed_retained_source",
                "the FLOW execution worker stopped");
            self.channels = None;
        }
        let channels = self
            .channels
            .get_or_insert_with(|| start::<T>(request.clone()));
        *recovered(&channels.request) = request.clone();
        if notify {
            let _ = channels.input.try_send(Message::Wake);
        }
        stopped
    }
    #[expect(
        clippy::unreachable,
        reason = "submit only ever sends `Message::Chunk`"
    )]
    fn submit(&self, chunk: FlowChunk) -> Result<(), Box<FlowChunk>> {
        let Some(channels) = &self.channels else {
            return Err(Box::new(chunk));
        };
        channels
            .input
            .try_send(Message::Chunk(chunk))
            .map_err(|error| match error {
                mpsc::TrySendError::Full(Message::Chunk(chunk))
                | mpsc::TrySendError::Disconnected(Message::Chunk(chunk)) => Box::new(chunk),
                _ => unreachable!("submit only sends Message::Chunk"),
            })
    }
    fn finished(&self) -> Option<Arc<FlowTapeFrame>> {
        let output = &self.channels.as_ref()?.output;
        match output.try_lock() {
            Ok(mut held) => held.take(),
            // A poisoned mailbox still holds the last whole frame; see `recovered`.
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().take(),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}
fn start<T: WorkerThreads>(initial: FlowRequest) -> Channels {
    let (input, inbox) = mpsc::sync_channel(QUEUE_CHUNKS);
    let request = Arc::new(Mutex::new(initial));
    let output = Arc::new(Mutex::new(None));
    let worker_request = Arc::clone(&request);
    let worker_output = Arc::clone(&output);
    let thread = T::start(
        "quantick-flow-executions",
        Box::new(move || run::<T>(&inbox, &worker_request, &worker_output)),
    );
    Channels {
        input,
        request,
        output,
        thread,
    }
}
fn run<T: WorkerThreads>(
    inbox: &Receiver<Message>,
    worker_request: &Mutex<FlowRequest>,
    worker_output: &Mutex<Option<Arc<FlowTapeFrame>>>,
) {
    let mut cache = FlowWorkerCache::default();
    let mut pending = false;
    loop {
        // A stalled partial is flushed after the host's idle wait.
        let first = if pending {
            match T::recv_or_idle(inbox) {
                Ok(message) => message,
                Err(_) => break,
            }
        } else {
            match inbox.recv() {
                Ok(message) => Some(message),
                Err(_) => break,
            }
        };
        let quiet = first.is_none();
        // Collect before reading the request: a packet cannot outrun its epoch.
        let messages = first
            .into_iter()
            .chain(inbox.try_iter().take(QUEUE_CHUNKS - 1))
            .collect::<Vec<_>>();
        let request = recovered(worker_request).clone();
        cache.select_request(&request);
        // Fold every packet; the headless gate schedules expensive regional projections.
        for message in messages {
            if let Message::Chunk(chunk) = message {
                cache.append(&chunk);
            }
        }
        if let Some(frame) = cache.project_if_due(&request, quiet) {
            let retired = recovered(worker_output).replace(frame);
            drop(retired);
        }
        pending = cache.publication_pending(&request);
    }
}

#[cfg(test)]
#[path = "tests/runner.rs"]
mod tests;
