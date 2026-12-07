//! The replay transport as `replay.transport.set` drives it: each tab's
//! command queue to its replay worker, the one the transport bar's clicks
//! go through. The call, its refusals and its answer are
//! [`quantick_control_handlers::replay`]'s.

use quantick_control_handlers::replay::ReplayTransport;
use quantick_feed::{FeedCommand, ReplayControl};

use crate::tab::Tab;

impl ReplayTransport for Tab {
    fn is_replaying(&self) -> bool {
        self.link.replay.is_some()
    }
    fn send_control(&mut self, control: ReplayControl) -> bool {
        // A dropped click is not worth a retry queue: the worker drains
        // commands every 8 ms, so a full channel means the click was already
        // superseded. A call hears it as a retryable refusal.
        let Err(e) = self.link.commands.try_send(FeedCommand::Replay(control)) else {
            return true;
        };
        tracing::debug!(target: "quantick::app", event_code = "REPLAY_COMMAND_DROPPED", reason = %e, "transport command not queued");
        false
    }
}
