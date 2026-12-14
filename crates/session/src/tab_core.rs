//! One tab's market state, headless: what the tab shows and streams, the
//! records it keeps of that market, and the decisions a selection change makes.
//!
//! The window's `Tab` holds one [`TabCore`] as a named field, the way a chart
//! pane holds its [`crate::pane_core::PaneCore`], and keeps for itself only
//! what is app-bound: the feed link, the loading overlay, paper trading's
//! dialogs and the panes. Headless state and policy a tab gains later dock
//! here, never on the window's tab. The core is told whether a replay plays
//! (and its file), never handed the feed link.

use std::path::Path;

use quantick_chart::connection_state::ConnectionTracker;
use quantick_drawings::LentMarks;
use quantick_replay::recorder::DealRecorder;
use quantick_sources::config::ProviderKind;
use quantick_stores::config::AppConfig;
use quantick_stores::script_alarms::{AlarmLabels, SourceRef};
use quantick_strategy::DisarmReason;

use crate::TabSession;
use crate::live_sync::LiveSync;
use crate::market::TabMarket;

pub mod book;
pub mod bus;
pub mod deals;
pub mod drain;
pub mod source;

/// The time a tab is told ([`TabCore::now`]), read once a tick by the shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    /// The monotonic instant, for durations (a note's linger).
    pub at: std::time::Instant,
    /// The wall clock in epoch milliseconds, for stamps and ages.
    pub wall_ms: i64,
}

impl Now {
    /// A drain's clock that always reads this wall time.
    pub fn clock(self) -> impl FnMut() -> i64 {
        move || self.wall_ms
    }
}

#[cfg(test)]
/// A test tab's time: the instant it is built, at the epoch.
pub(crate) fn test_now() -> Now {
    let at = std::time::Instant::now();
    Now { at, wall_ms: 0 }
}

/// How many older trades one *load older* press pulls on a new tab.
pub const DEFAULT_HISTORY_STEP: usize = 2000;

/// One tab's market state; `D` is the drawing id its strategies anchor to.
pub struct TabCore<D> {
    // Feed & asset selection, driven by the configuration. `feed_id`/`symbol`
    // are what the selectors show (the desired selection); `active` is what the
    // running feed thread is actually streaming. When they diverge, the feed is
    // respawned. Nothing here is hard-coded — it all comes from `config`.
    pub feed_id: String,
    pub symbol: String,
    pub active: (String, String),

    /// What every surface says about this feed; read after the frame observed.
    pub connection: ConnectionTracker,
    /// The venue's deal counter and its optional durable recording.
    pub deal_recorder: DealRecorder,

    // How many older trades to pull per "load older" click, and how many
    // trades have been backfilled in total (for the readout).
    pub history_step: usize,
    pub history_trades: usize,
    /// This tab's reaching back — the venue's candles folded in front of
    /// the tape, and the trade-history run a *load older* press starts —
    /// behind one command bus. Every press, reply and poll reaches it through
    /// the window tab's `run_session`; see [`crate::TabSession`].
    pub session: TabSession,
    /// The "All windows" marks of layouts no pane here holds, painted on
    /// every pane and never copied into a set.
    pub lent_marks: LentMarks,
    /// The strategies armed on the panes' drawings and the alarm sounds
    /// they raised, walked through each live print; the app plays the
    /// sounds through its alert sink.
    pub market: TabMarket<D>,
    /// The markets its bars closed on, by the tag each close carries to the
    /// indicators and each script alarm echoes back.
    pub alarm_labels: AlarmLabels,
    /// `SYMBOL · venue`, as the strip shows it — see [`Self::chip_label`].
    chip_label: String,
    /// The time the shell told this tab, once a tick: a tab never reads a clock.
    pub now: Now,
}

/// What a diverged selection asks of the window, from
/// [`TabCore::settle_selection`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    /// Nothing to do: a replay plays, or the selection is what streams.
    Unchanged,
    /// The selected feed is not in the config; the selection was restored to
    /// what is actually running.
    SnappedBack,
    /// Spawn this provider for the selection, then [`TabCore::commit_switch`].
    Switch(ProviderKind),
}

impl<D> TabCore<D> {
    /// A tab on `feed_id`/`symbol` that streams what it shows, before the app
    /// knows its market's recorder or chip label.
    #[must_use]
    pub fn new(feed_id: String, symbol: String, now: Now) -> Self {
        Self {
            active: (feed_id.clone(), symbol.clone()),
            connection: ConnectionTracker::new(),
            deal_recorder: DealRecorder::placeholder(symbol.clone()),
            history_step: DEFAULT_HISTORY_STEP,
            history_trades: 0,
            session: TabSession::new(),
            lent_marks: LentMarks::default(),
            market: TabMarket::default(),
            alarm_labels: AlarmLabels::default(),
            chip_label: String::new(),
            now,
            feed_id,
            symbol,
        }
    }

    /// Where this tab's bars close: the replay it plays (`replay_path`), or its
    /// live feed. An associated function so a caller can hold it beside a
    /// mutable borrow of another field, such as [`Self::alarm_labels`].
    #[must_use]
    pub fn alert_source<'a>(
        active: &'a (String, String),
        replay_path: Option<&'a Path>,
    ) -> SourceRef<'a> {
        replay_path.map_or(SourceRef::Live(&active.0), SourceRef::Replay)
    }

    /// The display name of the currently selected feed, or its id as a
    /// fallback.
    pub fn feed_display_name<'a>(&'a self, config: &'a AppConfig) -> &'a str {
        config.feed_name(&self.feed_id)
    }

    /// This tab's chip label, `SYMBOL · venue`.
    ///
    /// Composed when the market changes rather than every frame: the strip
    /// redraws at frame rate and the string only moves when the selection
    /// does. [`Self::refresh_chip_label`] is what keeps the two in step.
    #[must_use]
    pub fn chip_label(&self) -> &str {
        &self.chip_label
    }

    /// Recompose the chip label after a write to `feed_id` or `symbol`.
    pub fn refresh_chip_label(&mut self, config: &AppConfig) {
        let venue = config.feed_name(&self.feed_id);
        self.chip_label.clear();
        self.chip_label.push_str(&self.symbol);
        self.chip_label.push_str(" · ");
        self.chip_label.push_str(venue);
    }

    /// What the config declares for the selected market, for the paper to
    /// follow: its widget tick and its fill costs.
    #[must_use]
    pub fn declared_sync(&self, config: &AppConfig) -> LiveSync {
        let feed = config.feed(&self.feed_id);
        let tick = feed.and_then(|f| f.widget_tick(&self.symbol));
        let costs = config.fill_costs(&self.feed_id, &self.symbol);
        LiveSync::Declared { tick, costs }
    }

    /// Keep `symbol` valid for the selected feed: if the feed changed and no
    /// longer offers the current symbol, fall back to its first symbol.
    pub fn ensure_symbol_valid(&mut self, config: &AppConfig) {
        if let Some(symbol) = config.resolve_symbol(&self.feed_id, &self.symbol) {
            self.symbol = symbol;
        }
    }

    /// Settle a write to the source: a newly picked feed may not offer the
    /// current symbol. Never while `replaying`: the recorded instrument belongs
    /// to no live feed's menu, and snapping it away would relabel the whole
    /// session — the status bar and the logs must keep naming what is actually
    /// playing.
    pub fn settle_source(&mut self, config: &AppConfig, replaying: bool) {
        if !replaying {
            self.ensure_symbol_valid(config);
            self.refresh_chip_label(config);
        }
    }

    /// Point the selectors at `feed_id`/`symbol`; nothing streams it until
    /// [`Self::settle_selection`] and the window's switch run.
    pub fn select(&mut self, feed_id: &str, symbol: &str) {
        (self.feed_id, self.symbol) = (feed_id.to_owned(), symbol.to_owned());
    }

    /// Decide what a selection that may have diverged from `active` asks for.
    ///
    /// A replay owning the chart is refused before this runs
    /// ([`source::SourceRefusal::RecordingOwnsSource`]).
    pub fn settle_selection(&mut self, config: &AppConfig) -> Selection {
        if self.active.0 == self.feed_id && self.active.1 == self.symbol {
            return Selection::Unchanged;
        }
        let Some(provider) = config.provider_of(&self.feed_id) else {
            tracing::warn!(
                target: "quantick::app",
                feed = %self.feed_id,
                "selected feed is not in the config; ignoring switch"
            );
            // Snap the selection back to what is actually running.
            (self.feed_id, self.symbol) = self.active.clone();
            return Selection::SnappedBack;
        };
        Selection::Switch(provider)
    }
}

impl<D: Copy + PartialEq> TabCore<D> {
    /// Record that the selection now streams: what the old market left behind
    /// in this core is forgotten.
    ///
    /// The regions the armed instances watched belong to the market that just
    /// left; a bot must never fire on a level from another instrument. They are
    /// disarmed by name, never silently dropped. Their pending entries need no
    /// sweep here: the window's paper reset cancels every order with the honest
    /// `reset` label.
    pub fn commit_switch(&mut self, config: &AppConfig) {
        let _ = self
            .market
            .strategies
            .disarm_all(DisarmReason::MarketChanged);
        self.history_trades = 0;
        self.active = (self.feed_id.clone(), self.symbol.clone());
        self.refresh_chip_label(config);
    }
}
