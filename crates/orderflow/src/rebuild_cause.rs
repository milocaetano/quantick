//! Why the engine rebuilt a projection: the closed set of causes a settled
//! rebuild, a live rebuild, a refused pan and a refolded native tape can name,
//! and the bounded record of them the health summary reports.
//!
//! Contract: every cause is a code from a closed list, never prose. The
//! engine names the cause at the rebuild point (`engine_project.rs`); this
//! module owns the codes and the counting. Counts are cumulative since the
//! engine started or changed symbol; a [`RebuildRecord`] holds at most one
//! entry per code plus [`RECENT_SETTLED`] recent settled causes.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use crate::HeatmapConfig;
use crate::config::exact::FirstDifference;
use crate::engine::ProjectionRequest;

/// Settled rebuilds the record keeps in order, newest last.
pub const RECENT_SETTLED: usize = 16;

/// The first [`HeatmapConfig`] field a change touched, by its field name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConfigField(&'static str);

impl ConfigField {
    /// The first field, in declaration order, `new` differs from `old` in;
    /// `None` for [identical](HeatmapConfig::identical) configurations.
    #[must_use]
    pub fn changed(old: &HeatmapConfig, new: &HeatmapConfig) -> Option<Self> {
        old.first_difference(new).map(Self)
    }

    #[must_use]
    pub const fn code(self) -> &'static str {
        self.0
    }
}

/// What dropped the settled cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Invalidation {
    /// A visual setting changed; the field it changed first.
    Config(ConfigField),
    /// The capture bucket was reset.
    Grouping,
    /// Capture was switched on or off.
    Capture,
    /// The feed is being restarted.
    Restart,
    /// A depth snapshot replaced the book.
    Snapshot,
    /// A gap opened in the book's coverage.
    Gap,
    /// A depth delta was refused.
    DeltaRejected,
}

/// Which part of the projection layout a request moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LayoutPart {
    FirstBar,
    SlotCount,
    /// The view's zoom: the slots the cell cap is shared over.
    ZoomSlots,
    Lane,
    NewestBar,
    /// The quantized price window: a vertical pan or zoom, or an auto-fit.
    PriceRows,
}

/// Why the settled half was rebuilt instead of reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SettledCause {
    /// Nothing was cached: the engine's first frame.
    First,
    /// The cache was dropped.
    Invalidated(Invalidation),
    /// The view asked for another layout.
    Layout(LayoutPart),
    /// The candles crossed a volume-dot ladder step.
    DotRungs,
    /// The seam between settled and live moved to a new bar.
    Seam,
    /// The bar timeline changed, and the caller's cadence let history in.
    Timeline,
    /// New book or trade history, and the caller's cadence let it in.
    NewData,
}

/// Which field of the projection request differed from the last frame's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RequestPart {
    TimelineRevision,
    FirstBar,
    ZoomSlots,
    ClosedBars,
    PartialBar,
    Lane,
    OnNewestBar,
    LaneReference,
    LaneNow,
    LaneEndCap,
    PriceRange,
    DotZoom,
}

impl RequestPart {
    /// The first field, in declaration order, `new` differs from `old` in.
    #[must_use]
    pub fn changed(old: &ProjectionRequest, new: &ProjectionRequest) -> Option<Self> {
        let ProjectionRequest {
            timeline_revision,
            first_bar_index,
            zoom_slots,
            closed,
            partial,
            lane,
            on_newest_bar,
            lane_reference_ms,
            lane_now_ms,
            lane_end_cap_ms,
            price_range,
            dot_zoom,
        } = old;
        [
            (
                *timeline_revision != new.timeline_revision,
                Self::TimelineRevision,
            ),
            (*first_bar_index != new.first_bar_index, Self::FirstBar),
            (*zoom_slots != new.zoom_slots, Self::ZoomSlots),
            (*closed != new.closed, Self::ClosedBars),
            (*partial != new.partial, Self::PartialBar),
            (*lane != new.lane, Self::Lane),
            (*on_newest_bar != new.on_newest_bar, Self::OnNewestBar),
            (
                *lane_reference_ms != new.lane_reference_ms,
                Self::LaneReference,
            ),
            (*lane_now_ms != new.lane_now_ms, Self::LaneNow),
            (*lane_end_cap_ms != new.lane_end_cap_ms, Self::LaneEndCap),
            (*price_range != new.price_range, Self::PriceRange),
            (*dot_zoom != new.dot_zoom, Self::DotZoom),
        ]
        .into_iter()
        .find_map(|(differs, part)| differs.then_some(part))
    }
}

/// Why the live half was rebuilt instead of the last frame reused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LiveCause {
    /// No frame to reuse.
    First,
    /// The settled half under it was rebuilt.
    SettledRebuilt,
    /// The tape's window moved (a wheel notch or a divider drag).
    TapeWindow,
    /// New book or trade history.
    NewData,
    /// A setting changed.
    Config,
    /// The tape was held or let go: only a live tape draws the live book's
    /// lines. Moving a held end rebuilds no live half, only the held tape.
    TapeEnd,
    /// The view asked for something else.
    Request(RequestPart),
}

/// Why a pan was not answered with the last frame, forcing a settled rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PanRefusal {
    /// The newest bar is in view: its prints may not wait.
    NewestBar,
    /// No frame has been drawn since the last change.
    NoFrame,
    /// The price rows or the lane moved, not only the bars.
    RowsOrLane,
    /// The bar timeline changed.
    Timeline,
    /// The tape is held in the past and the price axis moved: its marks are
    /// folded on the axis.
    TapeHeld,
    /// The caller's clock says the last build is older than the pan
    /// interval ([`crate::engine::SettledAge`]).
    Interval,
}

/// Why the live pass folded the native tape again from its start instead of
/// continuing the last publication's seal (`projection/tape_reuse.rs`), or a
/// held tape every block instead of continuing its last fold
/// (`projection/past_fold.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TapeRefold {
    /// No earlier publication sealed a native tape; for a held tape, none
    /// was folded since it was held.
    Unsealed,
    /// A setting the fold reads changed ([`crate::HeatmapConfig::tape_fold`]).
    FoldSettings,
    /// The native window the cells are keyed on changed.
    Window,
    /// The native price bucket the cells are keyed on changed.
    Bucket,
    /// The tape is drawn coarser than one tick, so it is not native.
    Level,
    /// The book coverage before the seal changed.
    Coverage,
    /// The tape now begins before the sealed one did, or before the live half.
    LaneStart,
    /// History was cut behind the seal: prints since it were evicted, the
    /// eviction horizon moved back, or the history was reset.
    HistoryCut,
    /// A print arrived behind the seal.
    LatePrint,
    /// The depth evidence the last pass allocated no longer matches: switched
    /// on or off, another grid or price window, or its prints gone.
    Evidence,
    /// A held tape moved to blocks its last fold shares none of; for its
    /// book, to other blocks, lead, price rows or grouping.
    Moved,
    /// A held tape's book was coloured with no heat scale, against a
    /// reference new bands move.
    Unscaled,
}

/// What one live pass did with the native tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TapeFold {
    /// Copied the sealed cells and folded only the prints after the seal.
    Continued,
    /// Folded every print of the tape again.
    Refolded(TapeRefold),
}

/// The engine's rebuilds, counted by cause.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RebuildRecord {
    pub settled: BTreeMap<SettledCause, u64>,
    pub live: BTreeMap<LiveCause, u64>,
    pub pan_refused: BTreeMap<PanRefusal, u64>,
    /// Requests that only moved the lane's clock (and perhaps the axis),
    /// answered by sliding the last live half instead of building one.
    pub lane_slides: u64,
    /// Live passes that continued the sealed native tape.
    pub tape_continued: u64,
    /// Live passes that folded the native tape again, by cause.
    pub tape_refolded: BTreeMap<TapeRefold, u64>,
    /// Folds of a held tape that continued its last fold, folding only the
    /// new prints and the blocks a pan exposed.
    pub held_tape_continued: u64,
    /// Folds of a held tape that folded every block again, by cause.
    pub held_tape_refolded: BTreeMap<TapeRefold, u64>,
    /// What the newest fold of a held tape cost, by the caller's clock, in
    /// microseconds; zero before one or without a clock.
    pub held_tape_fold_us: u64,
    /// Reads of a held tape's book that went on from the last one, cutting
    /// only the runs that changed since (`projection/past_book.rs`).
    pub held_book_continued: u64,
    /// Reads of a held tape's whole book, by cause.
    pub held_book_reread: BTreeMap<TapeRefold, u64>,
    /// What the newest read of a held tape's book cost, as
    /// [`Self::held_tape_fold_us`].
    pub held_book_read_us: u64,
    /// Pieces of market time the newest pass of a held tape's fold reached
    /// (`HELD_FOLD_PIECES_PER_PASS` at most).
    pub held_fold_pass_pieces: u64,
    /// Pieces left before the held tape is whole and drawn; zero once it is.
    pub held_fold_pending_pieces: u64,
    /// The worker's busy time and depth traffic over the newest second.
    pub duty: crate::duty_cycle::DutyCycle,
    /// The newest settled rebuilds' causes, oldest first.
    pub recent_settled: VecDeque<SettledCause>,
    /// What last dropped the cache, until a rebuild names it.
    invalidated: Option<Invalidation>,
    /// A settled rebuild the next live rebuild sits on.
    settled_fresh: bool,
    /// The last live pass's native tape fold.
    last_tape: Option<TapeFold>,
    /// The last fold of a held tape.
    last_held_tape: Option<TapeFold>,
    /// The last read of a held tape's book.
    last_held_book: Option<TapeFold>,
}

impl RebuildRecord {
    pub(crate) fn note_invalidation(&mut self, cause: Invalidation) {
        self.invalidated = Some(cause);
    }

    pub(crate) fn take_invalidation(&mut self) -> Option<Invalidation> {
        self.invalidated.take()
    }

    pub(crate) fn note_settled(&mut self, cause: SettledCause) {
        bump(&mut self.settled, cause);
        if self.recent_settled.len() == RECENT_SETTLED {
            self.recent_settled.pop_front();
        }
        self.recent_settled.push_back(cause);
        self.settled_fresh = true;
    }

    /// Whether the settled half was rebuilt since the last live rebuild.
    pub(crate) fn take_settled_fresh(&mut self) -> bool {
        std::mem::take(&mut self.settled_fresh)
    }

    pub(crate) fn note_live(&mut self, cause: LiveCause) {
        bump(&mut self.live, cause);
    }

    /// Count why a pan was not answered with the last frame; `None` is a
    /// request that moved nothing to pan.
    pub(crate) fn note_pan_refused(&mut self, refusal: Option<PanRefusal>) {
        if let Some(refusal) = refusal {
            bump(&mut self.pan_refused, refusal);
        }
    }

    /// Count what a live pass did with the native tape; `true` when it did
    /// something else than the pass before, so the change is worth a journal line.
    pub(crate) fn note_tape(&mut self, fold: TapeFold) -> bool {
        match fold {
            TapeFold::Continued => self.tape_continued = self.tape_continued.saturating_add(1),
            TapeFold::Refolded(cause) => bump(&mut self.tape_refolded, cause),
        }
        self.last_tape.replace(fold) != Some(fold)
    }

    /// Count what a fold of a held tape did and what it cost; `true` when it
    /// did something else than the fold before, as [`Self::note_tape`].
    pub(crate) fn note_held_tape(&mut self, fold: TapeFold, cost_us: u64) -> bool {
        match fold {
            TapeFold::Continued => {
                self.held_tape_continued = self.held_tape_continued.saturating_add(1);
            }
            TapeFold::Refolded(cause) => bump(&mut self.held_tape_refolded, cause),
        }
        self.held_tape_fold_us = cost_us;
        self.last_held_tape.replace(fold) != Some(fold)
    }

    /// Note a pass of a held tape's fold; `true` when a fold in pieces
    /// starts or ends, the two moments worth a journal line.
    pub(crate) fn note_held_pass(&mut self, folded: usize, pending: usize) -> bool {
        let was = self.held_fold_pending_pieces;
        let wide = |pieces: usize| u64::try_from(pieces).unwrap_or(u64::MAX);
        self.held_fold_pass_pieces = wide(folded);
        self.held_fold_pending_pieces = wide(pending);
        (was == 0) != (pending == 0)
    }

    /// Count what a read of a held tape's book did and what it cost; `true`
    /// when it did something else than the read before, as [`Self::note_tape`].
    pub(crate) fn note_held_book(&mut self, read: TapeFold, cost_us: u64) -> bool {
        match read {
            TapeFold::Continued => {
                self.held_book_continued = self.held_book_continued.saturating_add(1);
            }
            TapeFold::Refolded(cause) => bump(&mut self.held_book_reread, cause),
        }
        self.held_book_read_us = cost_us;
        self.last_held_book.replace(read) != Some(read)
    }
}

fn bump<K: Ord>(counts: &mut BTreeMap<K, u64>, key: K) {
    let count = counts.entry(key).or_default();
    *count = count.saturating_add(1);
}

impl fmt::Display for Invalidation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(field) => write!(f, "config.{}", field.code()),
            Self::Grouping => f.write_str("grouping"),
            Self::Capture => f.write_str("capture"),
            Self::Restart => f.write_str("restart"),
            Self::Snapshot => f.write_str("snapshot"),
            Self::Gap => f.write_str("gap"),
            Self::DeltaRejected => f.write_str("delta_rejected"),
        }
    }
}

impl fmt::Display for LayoutPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FirstBar => "first_bar",
            Self::SlotCount => "slot_count",
            Self::ZoomSlots => "zoom_slots",
            Self::Lane => "lane",
            Self::NewestBar => "newest_bar",
            Self::PriceRows => "price_rows",
        })
    }
}

impl fmt::Display for SettledCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::First => f.write_str("first"),
            Self::Invalidated(cause) => write!(f, "invalidated.{cause}"),
            Self::Layout(part) => write!(f, "layout.{part}"),
            Self::DotRungs => f.write_str("dot_rungs"),
            Self::Seam => f.write_str("seam"),
            Self::Timeline => f.write_str("timeline"),
            Self::NewData => f.write_str("new_data"),
        }
    }
}

impl fmt::Display for RequestPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TimelineRevision => "timeline_revision",
            Self::FirstBar => "first_bar",
            Self::ZoomSlots => "zoom_slots",
            Self::ClosedBars => "closed_bars",
            Self::PartialBar => "partial_bar",
            Self::Lane => "lane",
            Self::OnNewestBar => "on_newest_bar",
            Self::LaneReference => "lane_reference",
            Self::LaneNow => "lane_now",
            Self::LaneEndCap => "lane_end_cap",
            Self::PriceRange => "price_range",
            Self::DotZoom => "dot_zoom",
        })
    }
}

impl fmt::Display for LiveCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::First => f.write_str("first"),
            Self::SettledRebuilt => f.write_str("settled_rebuilt"),
            Self::TapeWindow => f.write_str("tape_window"),
            Self::NewData => f.write_str("new_data"),
            Self::Config => f.write_str("config"),
            Self::TapeEnd => f.write_str("tape_end"),
            Self::Request(part) => write!(f, "request.{part}"),
        }
    }
}

impl fmt::Display for PanRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NewestBar => "newest_bar",
            Self::NoFrame => "no_frame",
            Self::RowsOrLane => "rows_or_lane",
            Self::Timeline => "timeline",
            Self::TapeHeld => "tape_held",
            Self::Interval => "interval",
        })
    }
}

impl fmt::Display for TapeRefold {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsealed => "unsealed",
            Self::FoldSettings => "fold_settings",
            Self::Window => "window",
            Self::Bucket => "bucket",
            Self::Level => "level",
            Self::Coverage => "coverage",
            Self::LaneStart => "lane_start",
            Self::HistoryCut => "history_cut",
            Self::LatePrint => "late_print",
            Self::Evidence => "evidence",
            Self::Moved => "moved",
            Self::Unscaled => "unscaled",
        })
    }
}

#[cfg(test)]
#[path = "rebuild_cause_tests.rs"]
mod tests;
