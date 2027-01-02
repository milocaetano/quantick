//! One tab's runtime door to a running feed: the channels it drains and
//! commands, and the readings the feed publishes.
//!
//! Contract: [`FeedPort`] is the runtime half of a tab's feed; the state half
//! is `quantick_session::feed_state::FeedState`. The tab pulls and asks
//! through [`LinkPort`]; the window reads [`FeedPort::capabilities`],
//! [`FeedPort::latency`] and [`FeedPort::playback`] once a tick and tells them
//! to the tab's state. Every accessor answers a plain value, never a handle.
//! A port is replaced wholesale on every attach — a reconnect, a reload, a
//! market switch, a replay opened or closed — and its feed thread stops when
//! the old one drops. Only a recording passes to the next port, and only on
//! the same market ([`LinkPort::succeed`]).

use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use quantick_engine::Trade;
use quantick_replay::Session;
use quantick_replay::clock::{Playback, ReplayTransport};
use quantick_replay::recording::{BookShadow, RecordAsk, RecordStatus, RecordTarget, Recorder};
use quantick_sources::link_port::{LinkPort, Pull};
use quantick_sources::link_request::{Delivery, LinkRequest};
use tokio::sync::{mpsc, watch};

use crate::replay::ReplayStatus;
use crate::{FeedCommand, FeedHandle};
use quantick_orderbook::DepthEvent;
use quantick_sources::config::FeedCapabilities;
use quantick_sources::feed_event::{FeedEvent, FeedNotice};
use quantick_sources::timing::FeedLatency;

/// The channels and published readings of one running feed.
pub struct FeedPort {
    events: mpsc::Receiver<FeedEvent>,
    book_events: mpsc::Receiver<DepthEvent>,
    /// Connection trouble the feed wants the user to know about.
    notices: mpsc::Receiver<FeedNotice>,
    commands: mpsc::Sender<FeedCommand>,
    /// What the running feed can really do, narrowed as it finds out.
    capabilities: watch::Receiver<FeedCapabilities>,
    /// Where this feed's delay is being spent: a reading rather than an
    /// event, so a tick that skipped three samples sees the newest one.
    latency: watch::Receiver<Option<FeedLatency>>,
    /// The replay worker's playhead, while a recording is the source.
    pub(crate) replay: Option<Arc<ReplayStatus>>,
    /// The book as pulled so far, for a recording that starts mid-stream.
    book: BookShadow,
    /// The recording of what passes here; dropped with the port unless a
    /// successor on the same market takes it.
    tap: Option<Tap>,
}

impl FeedPort {
    /// Open the port of a freshly spawned `feed`, and hand back the recording
    /// it plays, if it plays one, for the tab's state.
    #[must_use]
    pub fn open(feed: FeedHandle) -> (Self, Option<Arc<Session>>) {
        let (recording, replay) = feed.replay.map(|link| (link.session, link.status)).unzip();
        let port = Self {
            events: feed.events,
            book_events: feed.book_events,
            notices: feed.notices,
            commands: feed.commands,
            capabilities: feed.capabilities,
            latency: feed.latency,
            replay,
            book: BookShadow::default(),
            tap: None,
        };
        (port, recording)
    }

    /// What the running feed can do, as it says now.
    #[must_use]
    pub fn capabilities(&self) -> FeedCapabilities {
        *self.capabilities.borrow()
    }

    /// The feed's newest latency split, if it has one.
    #[must_use]
    pub fn latency(&self) -> Option<FeedLatency> {
        *self.latency.borrow()
    }

    /// Where the recording's playhead stands, while one plays.
    #[must_use]
    pub fn playback(&self) -> Option<Playback> {
        self.replay.as_ref().map(|status| status.reading())
    }

    /// The recording stops being this port's source; its worker stops once
    /// the port is replaced.
    pub fn detach_recording(&mut self) {
        self.replay = None;
    }
}

impl LinkPort for FeedPort {
    type Depth = DepthEvent;

    fn next_event(&mut self) -> Pull<FeedEvent> {
        let pulled = pull(self.events.try_recv());
        if let (Pull::Item(event), Some(tap)) = (&pulled, self.tap.as_mut()) {
            tap.event(event);
        }
        pulled
    }

    fn next_depth(&mut self) -> Pull<DepthEvent> {
        let pulled = pull(self.book_events.try_recv());
        if let Pull::Item(event) = &pulled {
            self.book.observe(event);
            if let Some(tap) = self.tap.as_mut() {
                // After a hole the writer has lost the book: an image, not
                // the change, brings it back.
                match tap.resync.then(|| self.book.snapshot()).flatten() {
                    Some(image) => {
                        tap.resync = false;
                        tap.send(Passed::Depth(image));
                    }
                    None => tap.send(Passed::Depth(event.clone())),
                }
            }
        }
        pulled
    }

    fn book_queue_len(&self) -> usize {
        self.book_events.len()
    }

    fn next_notice(&mut self) -> Option<FeedNotice> {
        self.notices.try_recv().ok()
    }

    /// The tab's `request` as this host's command, without waiting.
    fn request(&mut self, request: LinkRequest) -> Delivery {
        match self.commands.try_send(request.into()) {
            Ok(()) => Delivery::Sent,
            Err(mpsc::error::TrySendError::Full(_)) => Delivery::Busy,
            Err(mpsc::error::TrySendError::Closed(_)) => Delivery::Gone,
        }
    }

    /// The recording goes on here. What passed between the two ports was
    /// missed, and the book the writer holds is no longer the market's.
    fn succeed(&mut self, previous: &mut Self) {
        self.tap = previous.tap.take();
        if let Some(tap) = self.tap.as_mut() {
            tap.send(Passed::Hole);
            tap.send(Passed::Depth(previous.book.lost()));
        }
    }
}

/// How far the writer may fall behind before a hole is marked.
const RECORD_QUEUE: usize = 16_384;
/// How long a quiet market leaves the last lines unwritten.
const RECORD_FLUSH: Duration = Duration::from_secs(1);

/// What passed through the port, on its way to the writer thread.
enum Passed {
    Trades(Vec<Trade>),
    Depth(DepthEvent),
    Hole,
}

/// The copy of the port's traffic a recording takes. Dropping the sender ends
/// the writer once it has written what it holds.
struct Tap {
    queue: Option<SyncSender<Passed>>,
    status: Arc<Mutex<RecordStatus>>,
    delivered: u64,
    /// Something was dropped: the writer is told as soon as there is room.
    behind: bool,
    /// A hole was told; the writer needs the book again.
    resync: bool,
    /// Kept after a stop: the next writer of this tab waits for this one.
    writer: Option<JoinHandle<()>>,
}

impl Tap {
    fn start(target: RecordTarget, previous: Option<JoinHandle<()>>) -> Self {
        let (queue, passed) = sync_channel(RECORD_QUEUE);
        let status = Arc::new(Mutex::new(RecordStatus::default()));
        let shared = Arc::clone(&status);
        let writer = std::thread::Builder::new()
            .name("quantick-record".into())
            .spawn(move || {
                // A writer stopped a moment ago may still hold the day.
                if let Some(previous) = previous {
                    let _ = previous.join();
                }
                write_recording(Recorder::new(target), &passed, &shared);
            });
        let (queue, writer) = match writer {
            Ok(writer) => (Some(queue), Some(writer)),
            Err(error) => {
                lock(&status).error = Some(error.to_string());
                (None, None)
            }
        };
        Self {
            queue,
            status,
            delivered: 0,
            behind: false,
            resync: false,
            writer,
        }
    }

    fn is_recording(&self) -> bool {
        self.queue.is_some() && lock(&self.status).error.is_none()
    }

    fn status(&self) -> RecordStatus {
        RecordStatus {
            recording: self.is_recording(),
            delivered: self.delivered,
            ..lock(&self.status).clone()
        }
    }

    fn stop(&mut self) {
        self.queue = None;
    }

    /// Live prints and the feed's own word on holes; history is not what passed.
    fn event(&mut self, event: &FeedEvent) {
        if self.queue.is_none() {
            return;
        }
        let trades = match event {
            FeedEvent::Live(trade) => vec![trade.clone()],
            FeedEvent::LiveBatch(trades) | FeedEvent::Refilled(trades) => trades.clone(),
            FeedEvent::Continuity(told)
                if told.gap.is_some() || told.missing_messages.is_some_and(|n| n > 0) =>
            {
                return self.send(Passed::Hole);
            }
            _ => return,
        };
        self.delivered += trades.len() as u64;
        self.send(Passed::Trades(trades));
    }

    /// Never waits: a full queue loses the item and marks a hole.
    fn send(&mut self, passed: Passed) {
        let Some(queue) = &self.queue else {
            return;
        };
        if self.behind {
            if queue.try_send(Passed::Hole).is_err() {
                return;
            }
            self.resync = true;
        }
        self.behind = queue.try_send(passed).is_err();
    }
}

fn lock(status: &Mutex<RecordStatus>) -> MutexGuard<'_, RecordStatus> {
    status.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The writer thread: everything that touches the disk.
fn write_recording(
    mut recorder: Recorder,
    passed: &Receiver<Passed>,
    status: &Mutex<RecordStatus>,
) {
    let mut flushed = Instant::now();
    let outcome = loop {
        let wrote = match passed.recv_timeout(RECORD_FLUSH) {
            Ok(Passed::Trades(trades)) => trades.iter().try_for_each(|t| recorder.trade(t)),
            Ok(Passed::Depth(event)) => recorder.depth(&event),
            Ok(Passed::Hole) => {
                recorder.hole();
                Ok(())
            }
            Err(RecvTimeoutError::Timeout) => Ok(()),
            Err(RecvTimeoutError::Disconnected) => break recorder.flush(),
        };
        let wrote = wrote.and_then(|()| {
            if flushed.elapsed() < RECORD_FLUSH {
                return Ok(());
            }
            flushed = Instant::now();
            recorder.flush()
        });
        lock(status).clone_from(&recorder.status);
        if let Err(error) = wrote {
            break Err(error);
        }
    };
    let mut last = recorder.status.clone();
    last.error = outcome.err().map(|error| error.to_string());
    if let Some(error) = &last.error {
        tracing::warn!(target: "quantick::feed", event_code = "RECORDING_FAILED", detail = %error, "the recording stopped");
    }
    tracing::info!(target: "quantick::feed", event_code = "RECORDING_ENDED", trades = last.trades, book_events = last.book_events, holes = last.holes, "recording closed");
    *lock(status) = last;
}

fn pull<T>(received: Result<T, mpsc::error::TryRecvError>) -> Pull<T> {
    match received {
        Ok(item) => Pull::Item(item),
        Err(mpsc::error::TryRecvError::Empty) => Pull::Empty,
        Err(mpsc::error::TryRecvError::Disconnected) => Pull::Closed,
    }
}

impl ReplayTransport for FeedPort {
    fn record(&mut self, ask: RecordAsk) -> Option<RecordStatus> {
        match ask {
            RecordAsk::Status => {}
            RecordAsk::Stop => {
                if let Some(tap) = self.tap.as_mut() {
                    tap.stop();
                }
            }
            RecordAsk::Start(target) => {
                if self.replay.is_some() {
                    return None;
                }
                if !self.tap.as_ref().is_some_and(Tap::is_recording) {
                    let writer = self.tap.take().and_then(|tap| tap.writer);
                    let mut tap = Tap::start(target, writer);
                    if let Some(image) = self.book.snapshot() {
                        tap.send(Passed::Depth(image));
                    }
                    self.tap = Some(tap);
                }
            }
        }
        let mut status = self.tap.as_ref().map(Tap::status).unwrap_or_default();
        status.book = self.book.is_synced();
        Some(status)
    }

    fn is_replaying(&self) -> bool {
        self.replay.is_some()
    }
    fn send_control(&mut self, control: quantick_replay::clock::ReplayControl) -> bool {
        // A dropped click is not worth a retry queue: the worker drains
        // commands every 8 ms, so a full channel means the click was already
        // superseded. A control call hears it as a retryable refusal.
        let Err(e) = self.commands.try_send(FeedCommand::Replay(control)) else {
            return true;
        };
        tracing::debug!(target: "quantick::feed", event_code = "REPLAY_COMMAND_DROPPED", reason = %e, "transport command not queued");
        false
    }
}

/// Test support for the shell's tab tests, published on purpose for the
/// reason [`crate::replay::test_support`] spells out: a test there drives the
/// port's channels as a feed thread would, and nothing in production can.
pub mod test_support {
    use tokio::sync::mpsc;

    use super::FeedPort;
    use crate::FeedCommand;
    use quantick_sources::config::FeedCapabilities;

    /// The command channel `port` sends on, for a test that tells two ports
    /// apart or watches what was sent.
    #[must_use]
    pub fn commands(port: &FeedPort) -> &mpsc::Sender<FeedCommand> {
        &port.commands
    }

    /// The replay worker's playhead `port` reads, while a recording is its
    /// source: a test that checks a rebind kept the same one.
    #[must_use]
    pub fn replay_status(port: &FeedPort) -> Option<&std::sync::Arc<crate::replay::ReplayStatus>> {
        port.replay.as_ref()
    }

    /// Send `port`'s commands on `commands` instead, for a test that needs a
    /// full or closed channel.
    pub fn set_commands(port: &mut FeedPort, commands: mpsc::Sender<FeedCommand>) {
        port.commands = commands;
    }

    /// Have the running feed say it can do `capabilities`, as a session that
    /// narrowed them would.
    pub fn set_capabilities(port: &mut FeedPort, capabilities: FeedCapabilities) {
        port.capabilities = crate::fixed_capabilities(capabilities);
    }
}

#[cfg(test)]
#[path = "port_tests.rs"]
mod tests;
