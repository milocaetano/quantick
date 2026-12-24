//! A tab's source changes as commands: switch the market, open or close a
//! recording, reconnect or reload the live feed.
//!
//! Contract: the window lends its tab as [`SourceOwners`] — the headless
//! state as disjoint borrows ([`SourceParts`]) plus one method per effect only
//! the window can carry out: spawning and attaching a feed, the panes, the
//! paper account, the book capture and the asset's bubble look. Every decision
//! is made here, once: what refuses, and the order the effects run in — the
//! paper flattens under the session that owned the position, the resume floor
//! is taken before the spawn, the readings are put aside before a reset and
//! come back after the respawn. A recording stays opaque (`Recording`), so
//! this owner never names the feed crate's request type.

use quantick_engine::DealSample;
use quantick_sources::config::ProviderKind;
use quantick_sources::recovery::AutoRoll;
use quantick_sources::seams::TimelineSeams;
use quantick_stores::config::AppConfig;

use super::{Selection, TabCore};

/// One change to what feeds the tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceCommand<R> {
    /// Stream the selection the core holds ([`TabCore::select`]) when it
    /// differs from what runs.
    Switch,
    /// Make this recording the source, replacing whatever runs.
    OpenRecording(R),
    /// Leave the recording and put the live selection back.
    CloseRecording,
    /// Respawn the transport and keep the timeline.
    Reconnect,
    /// Respawn the transport and rebuild the timeline from zero.
    Reload,
}

/// What the window knows about the running source, read before the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SourceFacts {
    /// A recording is the source.
    pub recording_attached: bool,
    /// The running source has a transport to reconnect
    /// ([`quantick_sources::config::FeedCapabilities::transport`]).
    pub transport: bool,
    /// Market time of the newest print the chart holds.
    pub latest_trade_ms: Option<i64>,
    /// Something is open at the broker on the chart's asset, which must stay
    /// on it ([`quantick_paper::PaperAccount::leave_block`]).
    pub broker_holds: bool,
}

/// Why a command changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRefusal {
    /// The selection already streams, or no recording plays to close.
    Unchanged,
    /// A recording is the source; a live switch would respawn under it.
    RecordingOwnsSource,
    /// The running source has no transport to recover.
    NoTransport,
    /// The tab's feed id is not in the config.
    UnknownFeed,
    /// Something is open at the broker on the chart's asset; the selection
    /// went back to it.
    BrokerHolds,
}

/// What one command did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceOutcome {
    /// The source changed.
    Applied,
    /// The selected feed is not in the config; the selection was restored to
    /// what runs, and nothing was spawned.
    SnappedBack,
    Refused(SourceRefusal),
}

impl SourceOutcome {
    /// Whether the source really changed: a caller told `true` when nothing
    /// happened is the inferred-versus-observed lie the honesty rule forbids.
    #[must_use]
    pub fn applied(self) -> bool {
        self == Self::Applied
    }

    /// Whether the tab's selection moved, spawned or snapped back, so the
    /// layout follows the settled tab.
    #[must_use]
    pub fn selection_changed(self) -> bool {
        matches!(
            self,
            Self::Applied | Self::SnappedBack | Self::Refused(SourceRefusal::BrokerHolds)
        )
    }
}

/// The tab's headless state for one command, as disjoint borrows.
pub struct SourceParts<'a, D> {
    pub core: &'a mut TabCore<D>,
    /// The resume floor and the remembered gaps.
    pub seams: &'a mut TimelineSeams,
    /// The contract roll armed on the running feed.
    pub auto_roll: &'a mut AutoRoll,
}

/// The tab a source command acts on: reads and effects only, no decisions.
pub trait SourceOwners {
    /// The drawing key the tab's strategies ride.
    type Drawing: Copy + PartialEq;
    /// A recorded session to play, opaque here.
    type Recording;
    /// The headless state, lent for one step.
    fn parts(&mut self) -> SourceParts<'_, Self::Drawing>;
    /// Name `recording` for the log: its label, file, prints and speed.
    fn describe(&self, recording: &Self::Recording) -> RecordingNote;
    /// Spawn `provider` on the core's symbol and attach it, keeping the
    /// timeline's records when `keep_timeline`.
    fn spawn_live(&mut self, provider: ProviderKind, keep_timeline: bool);
    /// Spawn `recording` and attach it; the symbol it plays, if it says.
    fn spawn_recording(&mut self, recording: Self::Recording) -> Option<String>;
    /// Drop the attached recording.
    fn detach_recording(&mut self);
    /// Close the paper position at its last mark, labeled and journaled.
    fn flatten_paper(&mut self);
    /// Every pane's candles belong to another market now.
    fn candles_market_changed(&mut self);
    /// Rebuild every pane's series empty and drop gestures in flight.
    fn reset_panes(&mut self);
    /// The drawings stay, marked as drawn on the market that left.
    fn mark_drawings_market_changed(&mut self);
    /// The new feed opens with one backfill in flight and a fresh tape.
    fn await_opening_fill(&mut self);
    /// Throw the timeline away; `keep_readings` keeps the deal readings.
    fn reset_market_state(&mut self, keep_readings: bool);
    /// Put the flow pane's deal readings aside in the core's recorder.
    fn stash_readings(&mut self);
    /// Hand every pane back `readings`.
    fn restore_readings(&mut self, readings: &[DealSample]);
    /// Wear the arrived-at asset's bubble settings.
    fn apply_asset_bubbles(&mut self);
    /// Stop drawing a book: a recording carries no depth.
    fn disable_book(&mut self);
    /// Keep the book recorder running when the feed can stream depth.
    fn ensure_book_capture(&mut self);
    /// Ask the new feed to refill from where the chart's tape ends.
    fn send_resume_seam(&mut self);
}

/// A recording as the log names it.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordingNote {
    pub label: String,
    pub file: String,
    pub trades: usize,
    pub speed: f32,
}

/// Carry out `command` on the tab `owners` lends, judged on `facts`.
pub fn execute<O: SourceOwners>(
    command: SourceCommand<O::Recording>,
    config: &AppConfig,
    facts: SourceFacts,
    owners: &mut O,
) -> SourceOutcome {
    match command {
        SourceCommand::Switch => switch(config, facts, owners),
        SourceCommand::OpenRecording(_) if facts.broker_holds => {
            SourceOutcome::Refused(SourceRefusal::BrokerHolds)
        }
        SourceCommand::OpenRecording(recording) => {
            open_recording(config, recording, owners);
            SourceOutcome::Applied
        }
        SourceCommand::CloseRecording => close_recording(config, facts, owners),
        SourceCommand::Reconnect => recover(config, facts, true, owners),
        SourceCommand::Reload => recover(config, facts, false, owners),
    }
}

fn switch<O: SourceOwners>(
    config: &AppConfig,
    facts: SourceFacts,
    owners: &mut O,
) -> SourceOutcome {
    if facts.recording_attached {
        return SourceOutcome::Refused(SourceRefusal::RecordingOwnsSource);
    }
    let parts = owners.parts();
    if facts.broker_holds && parts.core.symbol != parts.core.active.1 {
        (parts.core.feed_id, parts.core.symbol) = parts.core.active.clone();
        return SourceOutcome::Refused(SourceRefusal::BrokerHolds);
    }
    let provider = match parts.core.settle_selection(config) {
        Selection::Unchanged => return SourceOutcome::Refused(SourceRefusal::Unchanged),
        Selection::SnappedBack => return SourceOutcome::SnappedBack,
        Selection::Switch(provider) => provider,
    };
    // The recorder follows the feed, not the toggle; logged here, started by
    // the window's one book-capture decision below.
    let resume_book_capture = provider.capabilities().book_capture;
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "FEED_SWITCH",
        feed = %parts.core.feed_id,
        symbol = %parts.core.symbol,
        provider = ?provider,
        resume_book_capture,
        action = "reset_market_state",
        "switching feed/symbol; resetting chart"
    );
    // Before the attach, which takes a roll that reached this symbol.
    parts.auto_roll.switched_to(&parts.core.symbol);
    owners.spawn_live(provider, false);
    // Every pane rebuilds from scratch, each keeping its own bar spec:
    // retained trades from the old symbol must not leak in.
    owners.candles_market_changed();
    owners.reset_panes();
    owners.parts().core.commit_switch(config);
    // Time survives a symbol switch and price does not: a BTC level must not
    // paint at full strength over an index chart.
    owners.mark_drawings_market_changed();
    owners.await_opening_fill();
    // The position cannot follow the tab onto another market. The journal
    // still targets the old symbol until the next drain moves it.
    owners.flatten_paper();
    owners.ensure_book_capture();
    owners.apply_asset_bubbles();
    SourceOutcome::Applied
}

/// The live selection is untouched, so closing comes back to exactly the
/// feed and symbol that streamed before.
fn open_recording<O: SourceOwners>(config: &AppConfig, recording: O::Recording, owners: &mut O) {
    owners.candles_market_changed();
    let note = owners.describe(&recording);
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "REPLAY_OPENED",
        session = %note.label,
        file = %note.file,
        trades = note.trades,
        speed = note.speed,
        action = "replace_feed_source",
        "opening a recorded session"
    );
    // A position belongs to the session that is ending: flattened while the
    // journal still carries that session's source, before the attach flips
    // it — else a live trade is filed under the practice record.
    owners.flatten_paper();
    let symbol = owners.spawn_recording(recording);
    let core = owners.parts().core;
    if let Some(symbol) = symbol {
        core.symbol = symbol;
    }
    core.refresh_chip_label(config);
    // A recording is its symbol's asset, and wears that asset's settings.
    owners.apply_asset_bubbles();
    owners.disable_book();
    // The reset drops the readings with the series: the live market's are
    // put aside, to come back with it.
    owners.stash_readings();
    owners.reset_market_state(false);
}

fn close_recording<O: SourceOwners>(
    config: &AppConfig,
    facts: SourceFacts,
    owners: &mut O,
) -> SourceOutcome {
    if !facts.recording_attached {
        return SourceOutcome::Refused(SourceRefusal::Unchanged);
    }
    owners.detach_recording();
    owners.candles_market_changed();
    let core = owners.parts().core;
    (core.feed_id, core.symbol) = core.active.clone();
    core.refresh_chip_label(config);
    let provider = config.provider_of(&core.feed_id);
    tracing::info!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "REPLAY_CLOSED",
        feed = %core.feed_id,
        symbol = %core.symbol,
        action = "respawn_live_feed",
        "leaving market replay"
    );
    owners.apply_asset_bubbles();
    let Some(provider) = provider else {
        // The config changed under us: nothing to go back to, so the chart
        // stays rather than dying.
        owners.reset_market_state(false);
        return SourceOutcome::Applied;
    };
    // The replay position journals under the replay source, before the
    // attach flips the journal back to live.
    owners.flatten_paper();
    owners.spawn_live(provider, false);
    owners.reset_market_state(false);
    // The live market's readings return ahead of the backfill.
    let readings = owners.parts().core.deal_recorder.take_stash();
    owners.restore_readings(&readings);
    SourceOutcome::Applied
}

/// A reconnect keeps bars, drawings, strategies and the paper position; a
/// reload throws the timeline away, which disarms and flattens.
fn recover<O: SourceOwners>(
    config: &AppConfig,
    facts: SourceFacts,
    reconnect: bool,
    owners: &mut O,
) -> SourceOutcome {
    // A recording owns the chart while it plays, whatever its handle claims.
    if facts.recording_attached {
        return SourceOutcome::Refused(SourceRefusal::RecordingOwnsSource);
    }
    let parts = owners.parts();
    let Some(provider) = config.provider_of(&parts.core.feed_id) else {
        return SourceOutcome::Refused(SourceRefusal::UnknownFeed);
    };
    if !facts.transport {
        return SourceOutcome::Refused(SourceRefusal::NoTransport);
    }
    if reconnect {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_RECONNECTED_BY_USER",
            feed = %parts.core.feed_id,
            symbol = %parts.core.symbol,
            action = "respawn_feed_keeping_timeline",
            resume_floor_ms = facts.latest_trade_ms,
            "reconnecting the feed and keeping the timeline"
        );
        // The new session replays its own recent window: prints at or before
        // the floor are overlap and dropped, and the first print past it
        // decides whether the silence was a marked gap
        // ([`quantick_sources::feed_event::past_resume_floor`]). A fact about
        // the chart, not the session: taken before the handle is swapped so
        // it survives the attach.
        parts.seams.arm(facts.latest_trade_ms);
        owners.spawn_live(provider, true);
        owners.send_resume_seam();
    } else {
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "FEED_RELOADED_BY_USER",
            feed = %parts.core.feed_id,
            symbol = %parts.core.symbol,
            action = "respawn_feed",
            "rebuilding the chart from a new feed session"
        );
        // A rebuild has no timeline to resume onto: no floor, no seam.
        parts.seams.disarm();
        owners.spawn_live(provider, false);
        owners.reset_market_state(true);
    }
    // The new session opens with a complete book snapshot; nothing to reset.
    owners.ensure_book_capture();
    SourceOutcome::Applied
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
