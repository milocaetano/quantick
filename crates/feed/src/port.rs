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
//! the old one drops.

use std::sync::Arc;

use quantick_replay::Session;
use quantick_replay::clock::{Playback, ReplayTransport};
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

    /// How many depth events wait on the book channel.
    #[must_use]
    pub fn book_queue_len(&self) -> usize {
        self.book_events.len()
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
        pull(self.events.try_recv())
    }

    fn next_depth(&mut self) -> Pull<DepthEvent> {
        pull(self.book_events.try_recv())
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
}

fn pull<T>(received: Result<T, mpsc::error::TryRecvError>) -> Pull<T> {
    match received {
        Ok(item) => Pull::Item(item),
        Err(mpsc::error::TryRecvError::Empty) => Pull::Empty,
        Err(mpsc::error::TryRecvError::Disconnected) => Pull::Closed,
    }
}

impl ReplayTransport for FeedPort {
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
