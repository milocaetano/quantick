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
use crate::engine::ProjectionRequest;

/// Settled rebuilds the record keeps in order, newest last.
pub const RECENT_SETTLED: usize = 16;

/// The first [`HeatmapConfig`] field a change touched, by its field name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConfigField(&'static str);

impl ConfigField {
    /// The first field, in declaration order, `new` differs from `old` in;
    /// `None` for equal configurations.
    #[must_use]
    pub fn changed(old: &HeatmapConfig, new: &HeatmapConfig) -> Option<Self> {
        // Destructured, so a field added to the config fails to compile here
        // until it is named.
        let HeatmapConfig {
            enabled,
            retention_ms,
            price_grouping,
            display_grouping,
            opacity,
            gamma,
            show_aggressions,
            projection_demand,
            bubble_cluster_ms,
            bubble_dust_merge_ms,
            bubble_region_rows,
            bubble_region_ms,
            bubble_candle_summary,
            volume_dots,
            bubbles,
            live_lane,
            show_depth,
            show_liquidity,
            show_buy_aggressions,
            show_sell_aggressions,
            show_aligned_depletion,
            show_unattributed_reductions,
            show_gaps,
            min_unattributed_reduction,
            min_unattributed_pull_share,
            liquidity_correlation_ms,
            show_legend,
            show_status_badge,
            palette,
            max_history_runs,
            max_history_bytes,
            max_aggressions,
            max_visible_cells,
            max_aggression_primitives,
            intensity_mode,
            heat_profile,
        } = old;
        macro_rules! first_changed {
            ($($field:ident),* $(,)?) => {
                $(if *$field != new.$field {
                    return Some(Self(stringify!($field)));
                })*
            };
        }
        first_changed!(
            enabled,
            retention_ms,
            price_grouping,
            display_grouping,
            opacity,
            gamma,
            show_aggressions,
            projection_demand,
            bubble_cluster_ms,
            bubble_dust_merge_ms,
            bubble_region_rows,
            bubble_region_ms,
            bubble_candle_summary,
            volume_dots,
            bubbles,
            live_lane,
            show_depth,
            show_liquidity,
            show_buy_aggressions,
            show_sell_aggressions,
            show_aligned_depletion,
            show_unattributed_reductions,
            show_gaps,
            min_unattributed_reduction,
            min_unattributed_pull_share,
            liquidity_correlation_ms,
            show_legend,
            show_status_badge,
            palette,
            max_history_runs,
            max_history_bytes,
            max_aggressions,
            max_visible_cells,
            max_aggression_primitives,
            intensity_mode,
            heat_profile,
        );
        None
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
    /// The tape is held in the past and the price axis moved: its book is
    /// read on the axis.
    TapeHeld,
    /// The caller's clock says the last build is older than the pan
    /// interval ([`crate::engine::SettledAge`]).
    Interval,
}

/// Why the live pass folded the native tape again from its start instead of
/// continuing the last publication's seal (`projection/tape_reuse.rs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum TapeRefold {
    /// No earlier publication sealed a native tape.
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
    /// Live passes that continued the sealed native tape.
    pub tape_continued: u64,
    /// Live passes that folded the native tape again, by cause.
    pub tape_refolded: BTreeMap<TapeRefold, u64>,
    /// The newest settled rebuilds' causes, oldest first.
    pub recent_settled: VecDeque<SettledCause>,
    /// What last dropped the cache, until a rebuild names it.
    invalidated: Option<Invalidation>,
    /// A settled rebuild the next live rebuild sits on.
    settled_fresh: bool,
    /// The last live pass's native tape fold.
    last_tape: Option<TapeFold>,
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
        })
    }
}

#[cfg(test)]
#[path = "rebuild_cause_tests.rs"]
mod tests;
