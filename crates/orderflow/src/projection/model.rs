//! The read model of a projection: the normalized primitives a renderer
//! draws, the two halves of a frame they arrive in, and the rules a reader
//! shares with the pipeline that built them (intensity, area, the reduction
//! marker cap, and the `(low, high)` price span of a set of marks).
//!
//! Nothing here walks the tape or the book; [`SettledProjection::with_live`]
//! is the one operation these values carry themselves.

use std::cmp::Reverse;
use std::sync::Arc;

use quantick_orderbook::BookSide;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive as _, ToPrimitive as _};

use crate::config::HeatmapConfig;
use crate::grouping::EffectiveGrouping;
use crate::history::{AggressorSide, RestingSide};
use crate::interaction::{LiquidityEvent, LiquidityEvidence};
use crate::projection::heat_blocks::bar_dots::BarDots;

/// Identity of the exact book read when a projection was built, retained with
/// cached frames rather than borrowed from newer independently published health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BookSource {
    pub update_id: Option<u64>,
    /// Source update time or snapshot effective coverage start, not arrival time.
    pub event_ms: i64,
}

/// A displayed resting-liquidity cell resolved under the pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlowCellHit {
    pub generation: u64,
    pub side: BookSide,
    pub price_bucket: Decimal,
    pub price_span: Decimal,
    pub quantity: Decimal,
    pub start_slot: usize,
    pub end_slot_exclusive: usize,
    pub live_lane: bool,
    /// Where the tape is held when the cell is a held tape's book.
    pub held_tape_end_ms: Option<i64>,
    /// The live book carried past its last confirmation, not observed there.
    pub carried: bool,
    /// Quantity is a duration-weighted mean over this displayed interval.
    pub time_averaged: bool,
    /// Current snapshot displayed in chart forward space, with no time claim.
    pub current_book_preview: bool,
    pub current_book_source: Option<BookSource>,
}

/// Timeline and presentation provenance for a semantic cell hit.
pub struct CellHitContext {
    pub first_bar_index: usize,
    pub slot_count: usize,
    pub has_lane: bool,
    pub held_tape_end_ms: Option<i64>,
    pub held: bool,
    pub current_book_preview: bool,
    pub current_book_source: Option<BookSource>,
}

impl FlowCellHit {
    pub fn from_cell(
        cell: &HeatmapCell,
        price_span: Decimal,
        context: CellHitContext,
    ) -> Option<Self> {
        let regions = context.slot_count.max(1);
        if regions.saturating_sub(usize::from(context.has_lane)) == 0 {
            return None;
        }
        // A lead band sits at the opening with no width there: it is the
        // tape's, older than its window, never a candle's.
        let (first, after, touches_lane) = match cell.lead_span {
            Some(_) if context.has_lane => (regions - 1, regions - 1, true),
            _ => super::depth_cell_slots(cell.x0, cell.x1, regions, context.has_lane),
        };
        Some(Self {
            generation: cell.generation,
            side: cell.side,
            price_bucket: cell.price_bucket,
            price_span,
            quantity: cell.quantity,
            start_slot: context.first_bar_index + first,
            end_slot_exclusive: context.first_bar_index + after,
            live_lane: touches_lane && !context.held,
            held_tape_end_ms: context.held_tape_end_ms,
            carried: cell.carried,
            time_averaged: cell.time_averaged,
            current_book_preview: context.current_book_preview,
            current_book_source: context.current_book_source.filter(|_| cell.current_book),
        })
    }
}

/// Exact visible price interval. `high` maps to y=0 and `low` to y=1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceWindow {
    pub low: Decimal,
    pub high: Decimal,
}

impl PriceWindow {
    /// Construct a non-degenerate price window.
    #[must_use]
    pub fn new(low: Decimal, high: Decimal) -> Option<Self> {
        (high > low).then_some(Self { low, high })
    }

    /// The exact window of a `(low, high)` chart axis range; `None` when
    /// either bound is not a finite decimal or the window is degenerate.
    #[must_use]
    pub fn from_f64_range(range: (f64, f64)) -> Option<Self> {
        Decimal::from_f64(range.0)
            .zip(Decimal::from_f64(range.1))
            .and_then(|(low, high)| Self::new(low, high))
    }

    /// Map a visible price to normalized screen y.
    #[must_use]
    pub fn y(&self, price: Decimal) -> Option<f64> {
        if price < self.low || price > self.high {
            return None;
        }
        self.y_unclamped(price)
    }

    /// Map any price to normalized screen y, outside `[0, 1]` when it is off
    /// the window (the painter clips).
    #[must_use]
    pub fn y_unclamped(&self, price: Decimal) -> Option<f64> {
        ((self.high - price) / (self.high - self.low)).to_f64()
    }
}

/// One clipped liquidity rectangle ready for a backend to colour.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapCell {
    pub generation: u64,
    pub side: RestingSide,
    /// Exact lower bucket edge before clipping.
    pub price_bucket: Decimal,
    pub quantity: Decimal,
    /// Normalized left and right positions.
    pub x0: f64,
    pub x1: f64,
    /// Normalized top and bottom positions.
    pub y0: f64,
    pub y1: f64,
    /// Colour-ramp position of the band's largest base level on the book's
    /// [`HeatScale`](super::HeatScale) in force when the band began; at
    /// least the presence band whenever `quantity` is positive.
    pub intensity: f32,
    /// Final alpha after applying configured opacity.
    pub alpha: f32,
    /// The live book carried past its last update to the lane's live edge
    /// ([`BookCarry`](super::BookCarry)): no update changed the level over
    /// this stretch, so it is drawn as the level stands. Also a band standing
    /// in for a read still on its way ([`Self::carried_over`]), drawn fainter.
    pub carried: bool,
    /// Quantity is a duration-weighted mean over this displayed interval.
    pub time_averaged: bool,
    /// Exact current-book row, read from [`HeatmapProjection::current_book`];
    /// zero-width at the confirmation instant, and at the live edge when the
    /// lane's own runs carry the book there (depth averaging off).
    pub current_book: bool,
    /// Where a lane cell outside the lane's window runs on the tape's own
    /// clock, as lane fractions `(from, to)`: zero is the opening (the
    /// oldest dot), one is NOW. Below zero is the inset left of the oldest dot;
    /// above one (held tape only), the depth recorded in the inset past
    /// it ([`TapeHorizontalGeometry::book_span_px`](super::TapeHorizontalGeometry::book_span_px)).
    /// `x0` and `x1` both stand at a lane edge; [`FlowCellHit::from_cell`]
    /// reports it on the lane. `None` for every other cell.
    pub lead_span: Option<(f64, f64)>,
}

impl HeatmapCell {
    /// This band standing in over `x0..x1` for a read still on its way:
    /// marked carried and fainter
    /// ([`CARRIED_BOOK_ALPHA`](super::CARRIED_BOOK_ALPHA)). Never applied to
    /// its own answer, which would fade it twice.
    #[must_use]
    pub fn carried_over(&self, (x0, x1): (f64, f64)) -> Self {
        Self {
            x0,
            x1,
            carried: true,
            alpha: self.alpha * super::CARRIED_BOOK_ALPHA,
            ..self.clone()
        }
    }
}

/// One aggressive execution ready for circles, footprint cells or tooltips.
#[derive(Debug, Clone, PartialEq)]
pub struct AggressionPrimitive {
    /// Representative aggregate-trade id.
    pub agg_id: u64,
    /// Every aggregate-trade id represented by this bubble.
    pub agg_ids: Vec<u64>,
    /// Coverage generation derived from exchange timestamp.
    pub generation: Option<u64>,
    pub side: AggressorSide,
    /// Passive side this trade attempted to consume.
    pub consumed_side: RestingSide,
    pub quantity: Decimal,
    /// `[0,1]` share of [`quantity`](Self::quantity) taken by buyers.
    ///
    /// `1.0` or `0.0` on single-sided tape bubbles, between on a closed-bar pie;
    /// computed here so the per-frame renderer never divides `Decimal`s.
    pub buy_share: f32,
    /// Whether this bubble is in the live lane — the reserved band right of
    /// the forming bar, where the lane's own radius range applies.
    pub live: bool,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Exact price height the range covers from [`price_bucket`](Self::price_bucket):
    /// one visual row for a plain bubble, the whole region for a regional fold.
    pub price_span: Decimal,
    /// The cluster's quantity-weighted price. Native tape dots retain it without
    /// rounding and draw at this price. Legacy mixed-pane volume dots retain
    /// their tick-rounded price and draw at their level's centre.
    pub price: Decimal,
    pub trade_count: usize,
    /// Earliest exchange timestamp represented by this bubble.
    pub first_timestamp_ms: i64,
    /// Latest exchange timestamp represented by this bubble.
    pub last_timestamp_ms: i64,
    /// Exact sum of exchange timestamp times quantity. This retains execution
    /// time even while a forming dot's displayed position follows NOW.
    pub timestamp_quantity: Decimal,
    /// Exact bubble quantity aligned with compatible liquidity reductions.
    pub matched_quantity: Decimal,
    /// The exact bought share of [`quantity`](Self::quantity), which
    /// `buy_share` only approximates; the sold share is the rest.
    pub buy_quantity: Decimal,
    /// `[0,1]` fraction of bubble quantity aligned with reductions.
    pub matched_fraction: f32,
    /// Factual liquidity-event ids receiving matched bubble quantity.
    pub liquidity_event_ids: Vec<u64>,
    /// Normalized chart coordinates.
    pub x: f64,
    pub y: f64,
    /// `[0,1]` size factor whose square is proportional to quantity.
    pub size: f32,
    /// How many separate marks the frame's budget folded into this one: zero on
    /// an untouched bubble; above one the renderer marks it as a fold, so it
    /// never reads as a single execution of that size.
    pub folded_marks: u32,
}

/// One factual displayed-liquidity reduction ready for an overlay.
#[derive(Debug, Clone, PartialEq)]
pub struct LiquidityEventPrimitive {
    /// Deterministic frame-local id.
    pub event_id: u64,
    pub generation: u64,
    pub side: RestingSide,
    /// Inclusive lower edge of the visual price range.
    pub price_bucket: Decimal,
    /// Exchange timestamp of the before/after observation.
    pub timestamp_ms: i64,
    /// Opening quantity of the run held before the reduction, not the live depth: the
    /// run's total may have drifted up to 10% (churn band) since it opened, so `before`
    /// and `removed` carry that tolerance and reductions under 10% are not events.
    pub before: Decimal,
    /// Displayed quantity immediately after the reduction.
    pub after: Decimal,
    /// `before - after`, within the same band.
    pub removed: Decimal,
    /// `[0,1]` reduction fraction relative to `before`.
    pub fraction: f32,
    /// Whether the displayed visual range became empty.
    pub full_removal: bool,
    /// Exact compatible aggression quantity allocated to this event.
    pub matched_quantity: Decimal,
    /// `[0,1]` matched fraction relative to `removed`.
    pub matched_fraction: f32,
    /// Available factual evidence without a causal label.
    pub evidence: LiquidityEvidence,
    /// The evidence it is drawn with once it stands on a candle; `None` draws
    /// none there. Beside a native tape closed bars match no reduction with a
    /// print, so one matched on the tape leaves its match there.
    pub on_candles: Option<LiquidityEvidence>,
    /// Normalized horizontal observation coordinate.
    pub x: f64,
    /// Normalized top of the affected visual price range.
    pub y0: f64,
    pub y1: f64,
}

/// Reason recorded for the stretch of chart older than the first snapshot this
/// session captured. It is the only gap that can span most of the viewport, so
/// renderers mark it differently from an interior discontinuity.
/// Exported so a renderer's label table matches on it, not on the literal.
pub const BEFORE_CAPTURE: &str = "book_unavailable_before_capture";

/// Reason for the stretch whose book was recorded and then evicted by
/// retention or a cap ([`LiquidityHistory::book_eviction`](crate::LiquidityHistory::book_eviction)):
/// history beyond retention, never an empty book.
pub const HISTORY_EVICTED: &str = "book_evicted_beyond_retention";

/// Reason for the stretch of a held tape whose book has not been read yet: a
/// drag outran the published blocks. Unknown, never an empty book.
pub const BOOK_PENDING: &str = "book_pending_for_held_tape";

/// Reason for the part of a native tape's inset farther from its window than
/// the book it reads beside it
/// ([`MAX_LEAD_SHARE`](crate::projection::MAX_LEAD_SHARE)): recorded, but
/// not read this far out. Never an empty book.
pub const BOOK_BEYOND_LEAD: &str = "book_not_read_beyond_tape_lead";

/// Reason for the stretch of a held tape past the book it read: the book
/// went on, and the tape shows none there until it reads again.
pub const BOOK_NOT_CURRENT: &str = "book_not_current_past_now";

/// A visible interval that must not be filled or connected.
#[derive(Debug, Clone, PartialEq)]
pub struct GapPrimitive {
    /// Previous synchronized generation.
    pub from_generation: Option<u64>,
    /// Replacement generation.
    pub to_generation: Option<u64>,
    /// Normalized horizontal interval.
    pub x0: f64,
    pub x1: f64,
    /// Diagnostic reason copied from history.
    pub reason: String,
    /// A gap outside the lane's window, in one of the native tape's insets:
    /// lane fractions, as [`HeatmapCell::lead_span`], an infinite end
    /// reaching the pane's edge; `x0` and `x1` stand at a lane edge. `None`
    /// for every other gap.
    pub lead_span: Option<(f64, f64)>,
}

impl GapPrimitive {
    /// Whether this is the leading stretch with no kept book — before local
    /// capture, or evicted by retention — as opposed to a discontinuity
    /// inside covered time.
    #[must_use]
    pub fn precedes_capture(&self) -> bool {
        self.reason == BEFORE_CAPTURE || self.reason == HISTORY_EVICTED
    }

    /// Whether this gap has no left boundary to mark: the stretch with no
    /// kept book across the chart begins at the viewport, not at a moment
    /// coverage ended. Before the first book it keeps the pane's background and
    /// one line marks its end; in a native tape's inset it keeps both boundaries.
    #[must_use]
    pub fn marks_boundary_only(&self) -> bool {
        self.precedes_capture() && self.lead_span.is_none()
    }
}

/// Complete pure output for one chart frame.
#[derive(Debug, Clone, PartialEq)]
pub struct HeatmapProjection {
    /// The heat profile the bands were ranked in, whose ramp paints them;
    /// `None` leaves it to the painter's settings.
    pub heat_profile: Option<crate::heat_profile::HeatProfile>,
    /// Whether the feature was enabled in sanitized configuration.
    pub enabled: bool,
    /// Exact quantity the trader's own display floor
    /// ([`BubbleStyle::min_quantity`]) kept off the canvas.
    /// Zero unless the floor is set.
    pub floored_quantity: Decimal,
    /// Whether this frame's candle marks are bar summaries rather than raw
    /// clusters.
    /// A summary counts a print in its bar *and* leaves it on the tape, so a
    /// consumer summing both panes counts the same contract twice.
    pub summarized: bool,
    /// Visible heatmap rectangles.
    ///
    /// Shared: rebuilt on the projection cadence, the frame around it per frame.
    /// The sealed bars' bands are in [`tiles`](Self::tiles): read both, placed,
    /// through [`Self::heat_cells`].
    pub cells: Arc<Vec<HeatmapCell>>,
    /// The sealed bars' bands, one tile a bar, placed by the painter
    /// ([`super::HeatTile`]).
    pub tiles: Arc<Vec<super::HeatTile>>,
    pub aggressions: Vec<AggressionPrimitive>,
    /// Native tape facts before the user floor, for exact pending handoff.
    pub tape_facts: Option<Arc<TapeFacts>>,
    /// Whether [`aggressions`](Self::aggressions) are volume dots
    /// ([`HeatmapConfig::volume_dots`]): one mark per bar, window of
    /// market time and price level, both sides in it, on one per-pane
    /// size scale and one radius range for both panes, listed smallest first
    /// so the biggest paints on top.
    pub volume_dots: bool,
    /// Visible factual displayed-liquidity reductions.
    pub liquidity_events: FrameEvents,
    /// Visible continuity gaps. Shared for the reason [`cells`](Self::cells) is.
    pub gaps: Arc<Vec<GapPrimitive>>,
    /// The tape's best bid and best ask as stepped lines
    /// ([`super::project_bbo_paths`]), set by the engine on a live tape;
    /// empty while their switch is off or the tape is held.
    pub bbo_lines: Arc<Vec<super::BboPath>>,
    /// The synchronized book the lane was drawn from, with its last stamp:
    /// what a pane counts the book's age from
    /// ([`super::book_age_caption`]). `None` when the frame read none.
    pub current_book: Option<BookSource>,
    /// Normalized x the live edge has reached inside the lane, and the signal
    /// that this frame has a lane at all. `None` when it follows no live edge.
    pub live_now_x: Option<f64>,
    /// The lane's `(start, end)` market time its cells, gaps and reductions
    /// were placed on, which a painter maps onto the tape's clock
    /// ([`MarketTransform`](super::MarketTransform)); `None` keeps them where they are.
    pub lane_ms: Option<(i64, i64)>,
    /// The forming bar's slot `(start, end)` market time its reductions were
    /// placed on while it stretches to the live edge, which a painter
    /// stretches to the clock it paints
    /// ([`MarketTransform`](super::MarketTransform)); `None` when it does not.
    pub forming_ms: Option<(i64, i64)>,
    /// The price window its rows, gaps, reductions and best bid and ask were
    /// placed on, which a painter maps onto the axis it paints now
    /// ([`MarketTransform`](super::MarketTransform)); `None` keeps them where they are.
    pub price_window: Option<PriceWindow>,
    /// Exact visual grouping resolved for this frame.
    pub effective_grouping: EffectiveGrouping,
    /// Quantity that maps to full aggression size for a single-print bubble.
    pub aggression_reference: Decimal,
    /// Quantity that maps to full size for a closed-bar summary. Equal to
    /// [`aggression_reference`](Self::aggression_reference) whenever nothing
    /// is summarized, which is when both regions share one size scale.
    pub summary_reference: Decimal,
    /// The tape's book past its share of the cell cap: the longest column of
    /// market time its runs were merged in, each row showing its largest size
    /// there. Rows read off the screen count. `None` when no run was merged;
    /// rows left out are in [`dropped_cells`](Self::dropped_cells) alone.
    pub heat_column_ms: Option<i64>,
    /// Cells omitted by the configured primitive cap.
    pub dropped_cells: usize,
    /// Aggressions omitted by the configured primitive cap.
    pub folded_aggressions: usize,
    /// Liquidity events omitted by the visible-cell safety cap.
    pub dropped_liquidity_events: usize,
    /// The live tape marks this frame leaves to its sealed tape cells
    /// ([`tape_facts`](Self::tape_facts)), which the painter places itself;
    /// `None` while [`aggressions`](Self::aggressions) carries them.
    pub unbuilt_live_marks: Option<UnbuiltMarks>,
}

/// Exact native dots and their retention horizon across an asynchronous swap.
///
/// Equal when the facts are: the [`carry`](Self::carry) is the worker's
/// bookkeeping for its next pass, and a painter's frame never holds one.
#[derive(Debug, Clone, Default)]
pub struct TapeFacts {
    pub clusters: super::NativeCells,
    pub evicted_through_ms: Option<i64>,
    pub floored_quantity: Decimal,
    /// First recorded native window per recent UTC date, not the visible front.
    pub opening_bursts: Vec<i64>,
    /// The display floor the frame's marks were cut at.
    pub floor: crate::config::DisplayFloor,
    /// The cells a painter may keep from an earlier frame; `None` rereads all.
    pub seal: Option<super::TapeSeal>,
    /// What the next live pass needs to continue this tape exactly, depth
    /// evidence included; `None` folds the whole tape again.
    pub carry: Option<Arc<super::TapeCarry>>,
}

impl PartialEq for TapeFacts {
    fn eq(&self, other: &Self) -> bool {
        let Self {
            clusters,
            evicted_through_ms,
            floored_quantity,
            opening_bursts,
            floor,
            seal,
            carry: _,
        } = self;
        *clusters == other.clusters
            && *evicted_through_ms == other.evicted_through_ms
            && *floored_quantity == other.floored_quantity
            && *opening_bursts == other.opening_bursts
            && *floor == other.floor
            && *seal == other.seal
    }
}

impl HeatmapProjection {
    /// Whether the candles hold every print their bars traded while the tape
    /// also shows the newest ones: a bar summary, or volume dots, whose tape
    /// is a zoom of its own. A consumer summing a bar reads the candles
    /// alone, or it counts the tape's contracts twice.
    #[must_use]
    pub fn candles_hold_every_print(&self) -> bool {
        self.summarized || self.volume_dots
    }

    /// A frame with nothing to draw: the seed the chart's render tests build a
    /// projection from, so they exercise the same struct the pipeline emits.
    /// Not `cfg(test)`: those tests live in the crate that links this one.
    pub fn empty(enabled: bool, effective_grouping: EffectiveGrouping) -> Self {
        Self {
            heat_profile: None,
            enabled,
            summarized: false,
            floored_quantity: Decimal::ZERO,
            cells: Arc::new(Vec::new()),
            tiles: Arc::new(Vec::new()),
            aggressions: Vec::new(),
            tape_facts: None,
            volume_dots: false,
            liquidity_events: FrameEvents::default(),
            gaps: Arc::new(Vec::new()),
            bbo_lines: Arc::new(Vec::new()),
            current_book: None,
            live_now_x: None,
            lane_ms: None,
            forming_ms: None,
            price_window: None,
            effective_grouping,
            aggression_reference: Decimal::ZERO,
            summary_reference: Decimal::ZERO,
            heat_column_ms: None,
            dropped_cells: 0,
            folded_aggressions: 0,
            dropped_liquidity_events: 0,
            unbuilt_live_marks: None,
        }
    }
}

/// The half of a frame that is finished, and can therefore be kept.
///
/// Its bars are closed, so nothing here changes until the layout does;
/// [`LiveMarks`] is the half still moving.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledProjection {
    pub floored_quantity: Decimal,
    /// Whether this half's marks are bar summaries. See
    /// [`HeatmapProjection::summarized`].
    pub summarized: bool,
    /// Whether this half's marks are volume dots. See
    /// [`HeatmapProjection::volume_dots`].
    pub volume_dots: bool,
    pub enabled: bool,
    pub cells: Arc<Vec<HeatmapCell>>,
    /// The sealed bars' bands ([`HeatmapProjection::tiles`]).
    pub tiles: Arc<Vec<super::HeatTile>>,
    /// Bubbles of the bars that are done.
    pub aggressions: Vec<AggressionPrimitive>,
    /// Shared with every frame built on this half ([`FrameEvents`]).
    pub liquidity_events: Arc<Vec<LiquidityEventPrimitive>>,
    pub gaps: Arc<Vec<GapPrimitive>>,
    pub effective_grouping: EffectiveGrouping,
    /// The scale in force at the newest book
    /// ([`LiquidityHistory::heat_scale_at`](crate::history::LiquidityHistory::heat_scale_at));
    /// each band colours on the one in force when it began, on both halves.
    /// `None` when no book was measured.
    pub heat_scale: Option<super::HeatScale>,
    pub aggression_reference: Decimal,
    pub summary_reference: Decimal,
    pub dropped_cells: usize,
    /// Bubbles this half was already over the primitive cap by.
    ///
    /// Capping here too keeps the per-frame merge proportional to what can be
    /// drawn; a mark the frame keeps is among this half's strongest anyway.
    pub folded_aggressions: usize,
    pub dropped_liquidity_events: usize,
    /// Exchange time this half stops at, and the live half takes over from.
    ///
    /// Snapped to a bar's open time, so no bar is summarized twice, once per half.
    pub live_from_ms: Option<i64>,
    /// Reductions timestamped inside the live half, still unallocated.
    ///
    /// Handed over rather than matched: the prints that could account for them
    /// are the ones the live half rebuilds.
    pub live_events: HandedReductions,
    /// Those of [`live_events`](Self::live_events) drawn even when no print
    /// matches them.
    pub live_unmatched: HandedReductions,
    /// [`live_events`](Self::live_events) holds every reduction up to and
    /// including this instant; the live half sweeps the book after it itself,
    /// so a reduction never waits for this half's cadence.
    pub live_events_through_ms: Option<i64>,
    /// Whether [`live_events`](Self::live_events) starts at
    /// [`live_from_ms`](Self::live_from_ms): not while the open bar's book is
    /// still being read.
    pub live_events_whole: bool,
    /// With the tape closed, the volume dots of the bars that can still
    /// change, which the live half draws.
    pub(crate) open_dots: Option<Vec<Arc<BarDots>>>,
}

/// Reductions a [`HandedReductions`] chunk holds at most.
const HANDED_CHUNK: usize = 4_096;

/// Reductions in time order, held in shared chunks: a half that keeps the
/// ones it was handed before copies none of them.
#[derive(Debug, Clone, Default)]
pub struct HandedReductions {
    /// None is empty.
    chunks: Vec<Arc<Vec<LiquidityEvent>>>,
}

impl PartialEq for HandedReductions {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl From<Vec<LiquidityEvent>> for HandedReductions {
    fn from(events: Vec<LiquidityEvent>) -> Self {
        let mut handed = Self::default();
        handed.extend(events);
        handed
    }
}

impl HandedReductions {
    pub fn iter(&self) -> impl Iterator<Item = &LiquidityEvent> {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    /// Chunks whose newest reduction `gone` accepts: they come first.
    fn chunks_while(&self, gone: impl Fn(i64) -> bool) -> usize {
        self.chunks
            .partition_point(|chunk| chunk.last().is_none_or(|event| gone(event.timestamp_ms)))
    }

    /// The reductions at or after `from_ms`.
    #[must_use]
    pub(crate) fn since(&self, from_ms: i64) -> Vec<LiquidityEvent> {
        self.iter_since(from_ms).cloned().collect()
    }

    /// [`Self::since`], copying none.
    pub(crate) fn iter_since(&self, from_ms: i64) -> impl Iterator<Item = &LiquidityEvent> {
        let first = self.chunks_while(|time_ms| time_ms < from_ms);
        self.chunks[first..].iter().flat_map(move |chunk| {
            let skip = chunk.partition_point(|event| event.timestamp_ms < from_ms);
            chunk[skip..].iter()
        })
    }

    /// Add `events`, which follow every reduction held, in time order.
    pub(crate) fn extend(&mut self, events: Vec<LiquidityEvent>) {
        let mut events = events.into_iter();
        if let Some(last) = self.chunks.last_mut()
            && last.len() < HANDED_CHUNK
            && events.len() > 0
        {
            let room = HANDED_CHUNK - last.len();
            Arc::make_mut(last).extend(events.by_ref().take(room));
        }
        while events.len() > 0 {
            let chunk = events.by_ref().take(HANDED_CHUNK).collect();
            self.chunks.push(Arc::new(chunk));
        }
    }

    /// Forget the reductions at or before `after_ms`.
    pub(crate) fn drop_through(&mut self, after_ms: i64) {
        let gone = self.chunks_while(|time_ms| time_ms <= after_ms);
        self.chunks.drain(..gone);
        if let Some(first) = self.chunks.first_mut() {
            let cut = first.partition_point(|event| event.timestamp_ms <= after_ms);
            if cut > 0 {
                Arc::make_mut(first).drain(..cut);
            }
        }
    }

    /// Add `events`, which precede every reduction held, in time order.
    pub(crate) fn prepend(&mut self, events: Vec<LiquidityEvent>) {
        let front = events
            .chunks(HANDED_CHUNK)
            .map(|chunk| Arc::new(chunk.to_vec()));
        self.chunks.splice(0..0, front);
    }

    /// The reductions in `(after_ms, through_ms]`, sharing every chunk that
    /// lies whole inside it.
    #[must_use]
    pub(crate) fn between(&self, after_ms: i64, through_ms: i64) -> Self {
        let inside = |time_ms: i64| time_ms > after_ms && time_ms <= through_ms;
        let first = self.chunks_while(|time_ms| time_ms <= after_ms);
        let mut chunks = Vec::new();
        for chunk in &self.chunks[first..] {
            let from = chunk.partition_point(|event| event.timestamp_ms <= after_ms);
            let to = chunk.partition_point(|event| event.timestamp_ms <= through_ms);
            match (from, to) {
                (0, to) if to == chunk.len() => chunks.push(Arc::clone(chunk)),
                (from, to) if from < to => chunks.push(Arc::new(chunk[from..to].to_vec())),
                _ => {}
            }
            if chunk
                .last()
                .is_some_and(|event| !inside(event.timestamp_ms))
            {
                break;
            }
        }
        Self { chunks }
    }
}

/// The marks of the part of the chart that is still moving.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LiveMarks {
    /// Bubbles for the prints after [`SettledProjection::live_from_ms`].
    pub aggressions: Vec<AggressionPrimitive>,
    /// Native facts for the independent tape, before its display floor.
    pub tape_facts: Option<Arc<TapeFacts>>,
    /// Markers for the reductions those same prints were matched against.
    pub liquidity_events: Vec<LiquidityEventPrimitive>,
    /// Reductions the safety cap left out of this half.
    pub dropped_liquidity_events: usize,
    /// Marks this half folded into a neighbour to fit its pane's budget.
    pub folded_aggressions: usize,
    /// Exact quantity this half's display floor kept off the canvas.
    pub floored_quantity: Decimal,
    pub live_now_x: Option<f64>,
    /// The book on the tape, read on this frame's clock and carried to its
    /// live edge (`lane_heat`).
    pub cells: Vec<HeatmapCell>,
    /// The coverage gaps inside the tape's lead (`lane_heat::lead_gaps`).
    pub gaps: Vec<GapPrimitive>,
    /// Tape bands the visible-cell cap merged or left out.
    pub dropped_cells: usize,
    /// [`HeatmapProjection::heat_column_ms`].
    pub heat_column_ms: Option<i64>,
    /// The book the current rows among [`cells`](Self::cells) were read from.
    pub current_book: Option<BookSource>,
    /// The tape marks this half left to its native cells
    /// ([`HeatmapProjection::unbuilt_live_marks`]).
    pub unbuilt: Option<UnbuiltMarks>,
}

impl SettledProjection {
    pub fn empty(enabled: bool, effective_grouping: EffectiveGrouping) -> Self {
        Self {
            enabled,
            summarized: false,
            volume_dots: false,
            floored_quantity: Decimal::ZERO,
            cells: Arc::new(Vec::new()),
            tiles: Arc::new(Vec::new()),
            aggressions: Vec::new(),
            liquidity_events: Arc::new(Vec::new()),
            gaps: Arc::new(Vec::new()),
            effective_grouping,
            heat_scale: None,
            aggression_reference: Decimal::ZERO,
            summary_reference: Decimal::ZERO,
            dropped_cells: 0,
            folded_aggressions: 0,
            dropped_liquidity_events: 0,
            live_from_ms: None,
            live_events: HandedReductions::default(),
            live_unmatched: HandedReductions::default(),
            live_events_through_ms: None,
            live_events_whole: true,
            open_dots: None,
        }
    }

    /// Put the two halves together into the frame a renderer draws.
    ///
    /// Each pane arrives already inside its own share of the bubble budget, so
    /// joining is a concatenation, never a competition: a shared budget let
    /// zooming the candles out empty the tape.
    #[must_use]
    pub fn with_live(&self, live: LiveMarks, config: &HeatmapConfig) -> HeatmapProjection {
        let folded_aggressions = self.folded_aggressions + live.folded_aggressions;
        // Folded first, then ordered by time, so a chart over the budget stacks its
        // bubbles the same way as one under it; dots, smallest first. This half
        // was put in that order when it was built (`order_marks`), so only the
        // live half is sorted here and the two runs are merged, ties to this
        // half: the order one stable sort of both, this half first, gives.
        let mut live_marks = live.aggressions;
        order_marks(&mut live_marks, self.volume_dots);
        let mut aggressions = Vec::with_capacity(self.aggressions.len() + live_marks.len());
        let mut settled = self.aggressions.iter().peekable();
        let mut live_marks = live_marks.into_iter().peekable();
        while let (Some(left), Some(right)) = (settled.peek(), live_marks.peek()) {
            if mark_order(right, left, self.volume_dots).is_lt() {
                aggressions.extend(live_marks.next());
            } else {
                aggressions.extend(settled.next().cloned());
            }
        }
        aggressions.extend(settled.cloned());
        aggressions.extend(live_marks);

        // The display switches are not applied here: the projection is the observed
        // fact several surfaces read (bubbles, consumption carve, the live strip's
        // histogram). Each renderer decides what it draws — see `RenderContext::bubbles`.

        // Both halves capped themselves; the join is capped again so the markers a
        // frame draws stay inside one budget rather than one per half.
        let joined = self.liquidity_events.len() + live.liquidity_events.len();
        let dropped_liquidity_events = self.dropped_liquidity_events
            + live.dropped_liquidity_events
            + joined.saturating_sub(config.max_visible_cells);
        let liquidity_events = if joined <= config.max_visible_cells {
            FrameEvents {
                settled: Arc::clone(&self.liquidity_events),
                live: live.liquidity_events,
            }
        } else {
            let mut events = Vec::with_capacity(joined);
            events.extend(self.liquidity_events.iter().cloned());
            events.extend(live.liquidity_events);
            cap_events(&mut events, config.max_visible_cells);
            FrameEvents::from(events)
        };

        HeatmapProjection {
            heat_profile: Some(config.heat_profile),
            enabled: self.enabled,
            summarized: self.summarized,
            floored_quantity: self.floored_quantity + live.floored_quantity,
            // The candles' bands, then the tape's: they never overlap, and a
            // frame with no book on the tape shares the settled bands as-is.
            cells: if live.cells.is_empty() {
                Arc::clone(&self.cells)
            } else {
                Arc::new(self.cells.iter().cloned().chain(live.cells).collect())
            },
            tiles: Arc::clone(&self.tiles),
            aggressions,
            tape_facts: live.tape_facts,
            volume_dots: self.volume_dots,
            liquidity_events,
            gaps: if live.gaps.is_empty() {
                Arc::clone(&self.gaps)
            } else {
                Arc::new(self.gaps.iter().cloned().chain(live.gaps).collect())
            },
            bbo_lines: Arc::new(Vec::new()),
            current_book: live.current_book,
            live_now_x: live.live_now_x,
            lane_ms: None,
            forming_ms: None,
            price_window: None,
            effective_grouping: self.effective_grouping,
            aggression_reference: self.aggression_reference,
            summary_reference: self.summary_reference,
            heat_column_ms: live.heat_column_ms,
            dropped_cells: self.dropped_cells + live.dropped_cells,
            folded_aggressions,
            dropped_liquidity_events,
            unbuilt_live_marks: live.unbuilt,
        }
    }
}

/// A frame's reductions: the settled half's, shared by every frame built on
/// that half instead of copied into each, then the live half's. Read as one
/// list, in that order.
#[derive(Debug, Clone, Default)]
pub struct FrameEvents {
    settled: Arc<Vec<LiquidityEventPrimitive>>,
    live: Vec<LiquidityEventPrimitive>,
}

impl FrameEvents {
    pub fn iter(&self) -> impl Iterator<Item = &LiquidityEventPrimitive> {
        self.settled.iter().chain(&self.live)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.settled.len() + self.live.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl From<Vec<LiquidityEventPrimitive>> for FrameEvents {
    fn from(live: Vec<LiquidityEventPrimitive>) -> Self {
        Self {
            settled: Arc::default(),
            live,
        }
    }
}

impl<'a> IntoIterator for &'a FrameEvents {
    type Item = &'a LiquidityEventPrimitive;
    type IntoIter = std::iter::Chain<
        std::slice::Iter<'a, LiquidityEventPrimitive>,
        std::slice::Iter<'a, LiquidityEventPrimitive>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.settled.iter().chain(self.live.iter())
    }
}

impl std::ops::Index<usize> for FrameEvents {
    type Output = LiquidityEventPrimitive;

    fn index(&self, index: usize) -> &Self::Output {
        match index.checked_sub(self.settled.len()) {
            None => &self.settled[index],
            Some(live) => &self.live[live],
        }
    }
}

impl PartialEq for FrameEvents {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl PartialEq<Vec<LiquidityEventPrimitive>> for FrameEvents {
    fn eq(&self, other: &Vec<LiquidityEventPrimitive>) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

/// What a frame's readers ask of the live marks it left unbuilt
/// ([`HeatmapProjection::unbuilt_live_marks`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UnbuiltMarks {
    /// How many live marks the frame would carry.
    pub count: usize,
    /// Where they traded, `(low, high)`: [`super::tape_price_range`] of them.
    pub price_range: Option<(f64, f64)>,
}

impl HeatmapProjection {
    /// The marks the frame carries, live marks it left unbuilt included.
    #[must_use]
    pub fn mark_count(&self) -> usize {
        self.aggressions.len() + self.unbuilt_live_marks.map_or(0, |unbuilt| unbuilt.count)
    }

    /// Where the frame's live marks traded, `(low, high)`, built or not.
    #[must_use]
    pub fn live_price_range(&self) -> Option<(f64, f64)> {
        match self.unbuilt_live_marks {
            Some(unbuilt) => unbuilt.price_range,
            None => super::tape_price_range(&self.aggressions),
        }
    }
}

/// The order a frame paints its marks in ([`SettledProjection::with_live`]):
/// by time (first and last print, settled before live, range, id) and, for
/// dots, by quantity first, so the smallest paints first and the biggest stays
/// on top.
pub(super) fn mark_order(
    a: &AggressionPrimitive,
    b: &AggressionPrimitive,
    volume_dots: bool,
) -> std::cmp::Ordering {
    let key = |mark: &AggressionPrimitive| {
        mark_key(
            mark,
            volume_dots.then_some(mark.quantity),
            mark.price_bucket,
        )
    };
    key(a).cmp(&key(b))
}

/// [`mark_order`]'s key, its quantity (`None` without dots) and range as
/// decimals or as [`exact_keys`].
fn mark_key<Q: Ord>(
    mark: &AggressionPrimitive,
    quantity: Option<Q>,
    bucket: Q,
) -> (Option<Q>, i64, i64, bool, Q, u64) {
    (
        quantity,
        mark.first_timestamp_ms,
        mark.last_timestamp_ms,
        mark.live,
        bucket,
        mark.agg_id,
    )
}

/// Put one half's marks in paint order ([`mark_order`]), stably, on
/// [`exact_keys`].
pub(super) fn order_marks(marks: &mut Vec<AggressionPrimitive>, volume_dots: bool) {
    let quantities = if volume_dots {
        exact_keys(marks.iter().map(|mark| mark.quantity))
    } else {
        Vec::new()
    };
    let buckets = exact_keys(marks.iter().map(|mark| mark.price_bucket));
    keep_ranked(marks, usize::MAX, |index, mark| {
        mark_key(mark, volume_dots.then(|| quantities[index]), buckets[index])
    });
}

/// Keep the `limit` items `key` ranks first, in its order. Equal keys keep
/// their original order, as a stable sort and truncate would, but each item
/// moves once and only the keys are sorted.
pub(super) fn keep_ranked<T, K: Ord>(
    items: &mut Vec<T>,
    limit: usize,
    key: impl Fn(usize, &T) -> K,
) {
    let mut keys: Vec<(K, usize)> = items
        .iter()
        .enumerate()
        .map(|(index, item)| (key(index, item), index))
        .collect();
    if limit < keys.len() {
        keys.select_nth_unstable(limit);
        keys.truncate(limit);
    }
    // The index makes every key distinct, so unstable is the stable order.
    keys.sort_unstable();
    // Reordered in place, never through a copy of the items: the rank each
    // kept item takes, by its index, none for a dropped one.
    let mut rank = vec![usize::MAX; items.len()];
    for (position, &(_, index)) in keys.iter().enumerate() {
        rank[index] = position;
    }
    drop(keys);
    let mut index = 0;
    items.retain(|_| {
        index += 1;
        rank[index - 1] != usize::MAX
    });
    rank.retain(|&position| position != usize::MAX);
    // Each swap puts one item at its rank, so the cycles end.
    for start in 0..rank.len() {
        while rank[start] != start {
            let target = rank[start];
            items.swap(start, target);
            rank.swap(start, target);
        }
    }
}

/// A decimal ranked without rescaling: as an integer on its column's
/// largest scale, or as itself when a value of the column does not fit an
/// `i128` there. [`exact_keys`] gives a column one variant, so the derived
/// order is the decimals'.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum DecimalKey {
    Scaled(i128),
    Decimal(Decimal),
}

/// `values` as [`DecimalKey`] keys, ordered as the decimals are.
pub(super) fn exact_keys(values: impl Iterator<Item = Decimal> + Clone) -> Vec<DecimalKey> {
    let scale = values.clone().map(|value| value.scale()).max().unwrap_or(0);
    // Sized up front: collecting through an `Option` cannot see the length.
    let mut scaled = Vec::with_capacity(values.size_hint().0);
    for value in values.clone() {
        let key = 10_i128
            .checked_pow(scale - value.scale())
            .and_then(|factor| factor.checked_mul(value.mantissa()));
        match key {
            Some(key) => scaled.push(DecimalKey::Scaled(key)),
            None => return values.map(DecimalKey::Decimal).collect(),
        }
    }
    scaled
}

/// How the safety cap ranks reductions, wherever it is applied: aligned
/// evidence first, because it is what a bubble points at, then the biggest
/// reduction, then time and id so the same book always yields the same markers.
/// `removed` is the decimal or its [`DecimalKey`] key.
pub(super) fn event_cap_key<Q: Ord>(
    evidence: LiquidityEvidence,
    removed: Q,
    timestamp_ms: i64,
    event_id: u64,
) -> (Reverse<bool>, Reverse<Q>, i64, u64) {
    (
        Reverse(matches!(evidence, LiquidityEvidence::AggressionAligned)),
        Reverse(removed),
        timestamp_ms,
        event_id,
    )
}

/// Keep the strongest `limit` reductions of a whole frame.
fn cap_events(events: &mut Vec<LiquidityEventPrimitive>, limit: usize) {
    if events.len() <= limit {
        return;
    }
    let removed = exact_keys(events.iter().map(|event| event.removed));
    keep_ranked(events, limit, |index, event| {
        event_cap_key(
            event.evidence,
            removed[index],
            event.timestamp_ms,
            event.event_id,
        )
    });
}

/// Shared with the live strip's aggression histogram, which sizes its bars by
/// the same square-root area rule the bubbles use — twice the quantity reads
/// as twice the ink, on both.
pub fn normalized_area_size(quantity: Decimal, reference: Decimal) -> f32 {
    if quantity <= Decimal::ZERO || reference <= Decimal::ZERO {
        return 0.0;
    }
    (quantity / reference)
        .to_f64()
        .unwrap_or(0.0)
        .clamp(0.0, 1.0)
        .sqrt() as f32
}

/// The `(low, high)` of `prices`, as `f64`, or `None` when there are none.
/// Folded exactly in [`Decimal`] and converted once at the ends.
pub(crate) fn price_span(prices: impl IntoIterator<Item = Decimal>) -> Option<(f64, f64)> {
    let mut prices = prices.into_iter();
    let first = prices.next()?;
    let (low, high) = prices.fold((first, first), |(low, high), price| {
        (low.min(price), high.max(price))
    });
    Some((low.to_f64()?, high.to_f64()?))
}

/// The `(low, high)` of already converted `prices`, or `None` when empty.
pub(crate) fn f64_span(prices: impl IntoIterator<Item = f64>) -> Option<(f64, f64)> {
    prices.into_iter().fold(None, |range, price| {
        Some(range.map_or((price, price), |(low, high): (f64, f64)| {
            (low.min(price), high.max(price))
        }))
    })
}
