//! A tab's order-book capture: when the depth recorder is asked to start,
//! stop or restart, and what the tape commits when the feed answers.
//!
//! Contract: the window lends its tab as [`BookOwners`] — whether the tape
//! records, the capture epoch, the feed's command channel and the tape's
//! three commits — and states the [`BookFacts`] only it can read. Every
//! command allocates its generation before the send, so a failed send still
//! burns the epoch; the tape commits only a queued command.

use crate::Delivery;
use quantick_sources::link_request::BookCommand;

/// Each UI capture epoch reserves room for reconnect generations. This keeps
/// late events from an aborted task below the next accepted generation floor.
pub const BOOK_GENERATION_STRIDE: u64 = 1_000_000;

/// Advance the capture `epoch` and return the generation it opens: well above
/// every reconnect generation of the previous epoch.
pub fn next_generation(epoch: &mut u64) -> u64 {
    *epoch = epoch.saturating_add(1);
    epoch.saturating_mul(BOOK_GENERATION_STRIDE)
}

/// What the window knows about the selected source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookFacts<'a> {
    /// The running source can stream depth.
    pub supported: bool,
    pub feed: &'a str,
    pub symbol: &'a str,
}

/// The window's half of book capture: the tape's state and commits, the
/// capture epoch and the feed's command channel.
pub trait BookOwners {
    /// The tape is recording.
    fn capturing(&self) -> bool;
    /// The capture epoch generations are allocated from.
    fn epoch(&mut self) -> &mut u64;
    /// Whether the attached feed session was asked for the book.
    fn session_asked(&mut self) -> &mut bool;
    /// Put `command` on the feed's channel.
    fn send(&mut self, command: BookCommand) -> Delivery;
    /// Commit a queued start or stop to the tape.
    fn set_enabled(&mut self, enabled: bool, generation: u64);
    /// Commit a queued restart: the tape's staged reset takes effect.
    fn accept_restart(&mut self, generation: u64);
    /// Drop the tape's staged reset: the restart never reached the feed.
    fn reject_restart(&mut self, reason: &'static str);
}

/// Keep the recorder running for any source that can stream depth.
///
/// Capture is a data concern: it starts with the feed and stops only when
/// the market itself changes (feed/symbol switch, or a replay taking the
/// chart over). Showing and hiding the map never reaches this far, which is
/// what lets a hidden heatmap come back with its history intact.
///
/// Recording with nobody watching stays inside the retention budget the
/// heatmap already had — `retention_ms` (10 h by default) bounded by
/// `max_history_runs` / `max_history_bytes` — so the ceiling is the same
/// one an open map pays for, not a new one.
///
/// Idempotent, so the frame loop can call it as a heartbeat: already
/// recording sends nothing and burns no generation.
pub fn ensure(facts: BookFacts<'_>, owners: &mut impl BookOwners) {
    if !facts.supported {
        return;
    }
    // A stopped tape (a reset) restarts whoever was asked before; only a
    // tape still recording skips a session that already has its book.
    if owners.capturing() {
        if !*owners.session_asked() {
            resume(facts, owners);
        }
        return;
    }
    request(facts, true, owners);
}

/// Ask a freshly attached feed session for the book the tape is still
/// recording. A reconnect keeps the tab's history but not the old session's
/// subscription: without this the new session never streams depth.
fn resume(facts: BookFacts<'_>, owners: &mut impl BookOwners) {
    let generation = next_generation(owners.epoch());
    let command = BookCommand::SetCapture {
        enabled: true,
        initial_generation: generation,
    };
    match owners.send(command) {
        Delivery::Sent => *owners.session_asked() = true,
        Delivery::Busy => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_COMMAND_BACKPRESSURE",
            symbol = facts.symbol,
            enabled = true,
            generation,
            action = "retry_on_next_frame",
            "book capture command channel is full"
        ),
        Delivery::Gone => {}
    }
}

/// Start or stop the depth pipeline without touching trades or candle
/// construction. The tape changes only if the command is queued.
pub fn request(facts: BookFacts<'_>, enabled: bool, owners: &mut impl BookOwners) {
    if !facts.supported {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_PROVIDER_UNSUPPORTED",
            feed = facts.feed,
            symbol = facts.symbol,
            enabled,
            action = "leave_capture_disabled",
            "selected provider has no order-book pipeline"
        );
        return;
    }

    let generation = next_generation(owners.epoch());
    // A session already streaming keeps its capture and sends only changes:
    // a tape that lost its book needs a restart, which opens on a snapshot.
    let command = if enabled && *owners.session_asked() {
        BookCommand::Restart {
            initial_generation: generation,
        }
    } else {
        BookCommand::SetCapture {
            enabled,
            initial_generation: generation,
        }
    };
    match owners.send(command) {
        Delivery::Sent => {
            *owners.session_asked() = enabled;
            owners.set_enabled(enabled, generation);
        }
        Delivery::Busy => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_COMMAND_BACKPRESSURE",
            symbol = facts.symbol,
            enabled,
            generation,
            action = "retry_on_next_frame",
            "book capture command channel is full"
        ),
        Delivery::Gone => tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "HEATMAP_COMMAND_CHANNEL_CLOSED",
            symbol = facts.symbol,
            enabled,
            generation,
            action = "keep_current_capture_state",
            "book capture command channel is closed"
        ),
    }
}

/// Restart capture after a semantic configuration change such as base price
/// grouping. The tape commits its staged reset only once the command is
/// queued, preserving current history on backpressure. Only `facts.symbol`
/// is read: a running capture already proved its source streams depth.
pub fn restart(facts: BookFacts<'_>, owners: &mut impl BookOwners) {
    if !owners.capturing() {
        return;
    }
    let generation = next_generation(owners.epoch());
    let command = BookCommand::Restart {
        initial_generation: generation,
    };
    match owners.send(command) {
        Delivery::Sent => owners.accept_restart(generation),
        Delivery::Busy => {
            owners.reject_restart("command_channel_full");
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_RESTART_BACKPRESSURE",
                symbol = facts.symbol,
                generation,
                action = "keep_existing_capture",
                "book restart command channel is full"
            );
        }
        Delivery::Gone => {
            owners.reject_restart("command_channel_closed");
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HEATMAP_RESTART_CHANNEL_CLOSED",
                symbol = facts.symbol,
                generation,
                action = "keep_existing_capture",
                "book restart command channel is closed"
            );
        }
    }
}

#[cfg(test)]
#[path = "book_tests.rs"]
mod tests;
