//! Lazy pane worker with a bounded source mailbox and one replaceable view
//! request, started on its host's threads ([`WorkerThreads`]).
use super::{FlowChunk, FlowRequest, FlowRunner, FlowTapeFrame, FlowWorkerCache};
use quantick_backpressure::worker::WorkerThreads;
use std::marker::PhantomData;
use std::sync::{
    Arc, Mutex,
    mpsc::{self, Receiver, SyncSender},
};
use std::thread::JoinHandle;
use std::time::Duration;

/// Capacity of the FLOW worker's bounded input queue, in chunks; one wake drains at most this many.
const QUEUE_CHUNKS: usize = 2;
/// Flush a stalled partial without treating normal inter-frame packet gaps as idle.
const PARTIAL_IDLE_WAIT: Duration = Duration::from_millis(250);

enum Message {
    Chunk(FlowChunk),
    Wake,
}
struct Channels {
    input: SyncSender<Message>,
    request: Arc<Mutex<FlowRequest>>,
    output: Arc<Mutex<Option<Arc<FlowTapeFrame>>>>,
    thread: JoinHandle<()>,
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
        *channels.request.lock().expect("FLOW view request") = request.clone();
        if notify {
            let _ = channels.input.try_send(Message::Wake);
        }
        stopped
    }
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
                _ => unreachable!(),
            })
    }
    fn finished(&self) -> Option<Arc<FlowTapeFrame>> {
        self.channels.as_ref()?.output.try_lock().ok()?.take()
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
        Box::new(move || run(&inbox, &worker_request, &worker_output)),
    );
    Channels {
        input,
        request,
        output,
        thread,
    }
}
fn run(
    inbox: &Receiver<Message>,
    worker_request: &Mutex<FlowRequest>,
    worker_output: &Mutex<Option<Arc<FlowTapeFrame>>>,
) {
    let mut cache = FlowWorkerCache::default();
    let mut pending = false;
    loop {
        let first = if pending {
            match inbox.recv_timeout(PARTIAL_IDLE_WAIT) {
                Ok(message) => Some(message),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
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
        let request = worker_request.lock().expect("FLOW view request").clone();
        cache.select_request(&request);
        // Fold every packet; the headless gate schedules expensive regional projections.
        for message in messages {
            if let Message::Chunk(chunk) = message {
                cache.append(&chunk);
            }
        }
        if let Some(frame) = cache.project_if_due(&request, quiet) {
            let retired = worker_output.lock().expect("FLOW result").replace(frame);
            drop(retired);
        }
        pending = cache.publication_pending(&request);
    }
}

#[cfg(test)]
#[path = "tests/runner.rs"]
mod tests;
