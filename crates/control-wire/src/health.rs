//! Frame, loading, indicator, and order-flow health projection.

use quantick_control::annotation::PaneSideDto;
use quantick_control::wire::{canonical_decimal, canonical_f32, wire_usize};

use quantick_control::wire::{CanonicalDecimal, WireU64};

use schemars::JsonSchema;

use serde::{Deserialize, Serialize};

use quantick_orderflow::HeldLimit;
use quantick_orderflow::duty_cycle::DutyReading;
use quantick_orderflow::engine::OrderflowHealth;
use quantick_orderflow::frame_stages::StageReading;
use quantick_orderflow::rebuild_cause::RebuildRecord;
use rust_decimal::Decimal;
use std::collections::BTreeMap;
use std::fmt::Display;

pub const SCOPE_ID: &str = "health.summary";

pub const MODULE_ID: &str = "health";

pub const SCHEMA_VERSION: u32 = 1;

pub const METRIC_DECIMAL_PLACES: u32 = 6;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HealthSnapshot {
    pub frame: FrameHealthSnapshot,
    pub tabs: Vec<TabHealthSnapshot>,
    /// Present when this session writes no store (decision DS7): the
    /// `QUANTICK_*` names set at launch that this build does not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saves_off_unread_hooks: Option<Vec<String>>,
}

impl HealthSnapshot {
    /// The module's revision key: per-tab subsystem state, without frame
    /// averages. Those move on every painted frame, and a revision that
    /// advanced on every capture would mark nothing.
    ///
    /// Tape figures are coarsened for the same reason: arrival latency is
    /// rewritten on every drained print, so carrying it verbatim would wake
    /// every change waiter on every trade. The key reports that the tape
    /// became late or that its dominant hop changed. Exact milliseconds stay
    /// in the snapshot. The caller supplies the chart's own late threshold.
    pub fn revision_keys(self, high_lag_ms: i64) -> Vec<TabHealthRevisionKey> {
        self.tabs
            .into_iter()
            .map(|mut tab| {
                let tape = tab.tape.as_ref().map(|tape| TapeRevisionKey {
                    dominant_hop: tape.dominant_hop.clone(),
                    late: tape.arrival_latency_ms.is_some_and(|ms| ms > high_lag_ms),
                });
                tab.tape = None;
                // Stage costs and rebuild counts move on every painted frame.
                for pane in &mut tab.panes {
                    pane.flow_diagnosis = None;
                }
                // The pause's edges and cause move it; its ageing figures do not.
                let trade_gate = tab.trade_gate.take().map(|gate| (gate.reading, gate.link));
                TabHealthRevisionKey {
                    tab,
                    tape,
                    trade_gate,
                }
            })
            .collect()
    }
}

/// Never serialized: per-print milliseconds are replaced with a coarse
/// readiness reading so ordinary trade arrival does not invalidate watchers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TabHealthRevisionKey {
    tab: TabHealthSnapshot,
    tape: Option<TapeRevisionKey>,
    trade_gate: Option<(String, String)>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TapeRevisionKey {
    dominant_hop: Option<String>,
    late: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameHealthSnapshot {
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub wall_average_ms: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub wall_worst_ms: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "frames_per_second"))]
    pub frames_per_second: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub cpu_average_ms: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub cpu_worst_ms: Option<CanonicalDecimal>,
}

impl FrameHealthSnapshot {
    pub fn from_measurements(
        wall_average_ms: Option<f32>,
        wall_worst_ms: Option<f32>,
        frames_per_second: Option<f32>,
        cpu_average_ms: Option<f32>,
        cpu_worst_ms: Option<f32>,
    ) -> Self {
        let canonical = |value: Option<f32>| {
            value.and_then(|value| canonical_f32(value, METRIC_DECIMAL_PLACES))
        };
        Self {
            wall_average_ms: canonical(wall_average_ms),
            wall_worst_ms: canonical(wall_worst_ms),
            frames_per_second: canonical(frames_per_second),
            cpu_average_ms: canonical(cpu_average_ms),
            cpu_worst_ms: canonical(cpu_worst_ms),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TabHealthSnapshot {
    pub tab_id: WireU64,
    /// Cumulative source diagnostics, independent of latency and gap eviction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feed_integrity: Option<FeedIntegritySnapshot>,
    pub active_loading_tasks: Vec<LoadingTaskSnapshot>,
    pub panes: Vec<PaneHealthSnapshot>,
    /// How late this tab's tape is, and where the time is going. `None` while
    /// replaying — a recording's prints are as old as the day they were
    /// captured and the playback clock decides when they appear.
    pub tape: Option<TapeHealthSnapshot>,
    /// Why new entries are paused on this tab; `null` while they are not.
    #[serde(default)]
    pub trade_gate: Option<TradeGateSnapshot>,
}

/// New entries are paused because the chart is out of sync with its feed;
/// exits still work. Every reading is the one the pause was judged on.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TradeGateSnapshot {
    /// Which reading paused entries: `link`, `latency` or `tape_age`.
    pub reading: String,
    /// The chart's link to the feed: `up`, `attempting` or `offline`.
    pub link: String,
    /// The provider's measured arrival latency; `null` without a split.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub latency_ms: Option<i64>,
    /// The provider's name for the hop that owns most of it.
    pub latency_hop: Option<String>,
    /// Wall clock minus the newest event on the tape.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub tape_age_ms: Option<i64>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub max_latency_ms: i64,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub max_tape_age_ms: i64,
    /// What the feed's own notice says, when it says anything.
    pub notice: Option<String>,
    /// The refusal an entry answers with, as the toast says it.
    pub sentence: String,
}

/// Counts source messages, never estimates how many executed trades were lost.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FeedIntegritySnapshot {
    pub anomalies: WireU64,
    pub missing_messages: WireU64,
    pub unknown_loss: WireU64,
    pub non_monotonic: WireU64,
}

/// Where a tab's tape delay is being spent.
///
/// The whole point of the breakdown is that "the chart is eighteen seconds
/// behind" is not actionable on its own: it reads the same whether the venue's
/// adapter was late, the wire was late, or this process drained late, and those
/// have different fixes. An investigation that starts here can name the hop
/// without a screenshot and without a person watching the corner of a window.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeHealthSnapshot {
    /// Signed local receipt stamp minus venue stamp, including clock disagreement.
    /// Without a provider breakdown this is not transport latency. Local worker
    /// residence and processing are measured separately on a monotonic clock.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub arrival_latency_ms: Option<i64>,
    /// Provider receipt stamp minus venue stamp, one hop before chart drain.
    /// Different clock domains may produce signed offsets; separately sampled
    /// chart/provider values do not establish precise local queue residence.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub feed_arrival_latency_ms: Option<i64>,
    /// Venue stamp to the source handing the print over: everything upstream
    /// of quantick.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub source_latency_ms: Option<i64>,
    /// The worst `source_latency_ms` over the sampled prints.
    ///
    /// The only peak reported, and deliberately: it is two source-side stamps
    /// subtracted per print, so every print contributes with no clock involved.
    /// A peak on the arrival or wire figures would need the reader's clock
    /// applied to a print that arrived earlier, which measures that print's age
    /// rather than its delay — on a quiet tape, the sampling interval itself.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub source_latency_peak_ms: Option<i64>,
    /// The source handing it over to quantick reading it: the wire.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub transport_latency_ms: Option<i64>,
    /// The provider's own name for the hop that owns most of the delay.
    pub dominant_hop: Option<String>,
    /// How many live prints the split covers.
    pub sampled_prints: WireU64,
    /// Always `null`: no longer measured; read `drain_time`. Kept so a
    /// version 1 reader still finds the field it was published with; the
    /// drain-time figures never travel under this name, because they
    /// measure something else.
    // Boxed so the empty field costs a capture one pointer, not the whole shape.
    // Retired (control contract section 2.2): `#[deprecated]` emits the
    // standard `deprecated` keyword and `x-retired` says the value is always
    // `null` until the field is removed.
    #[deprecated(note = "retired: always `null`; read `drain_time`")]
    #[schemars(extend("x-retired" = true))]
    pub intake_lag: Option<Box<IntakeLagSnapshot>>,
    /// The whole drain's duration, per live print, over the newest prints;
    /// `None` before the feed session's first live print. Added to version 1
    /// as an optional field.
    #[serde(default)]
    pub drain_time: Option<DrainTimeSnapshot>,
}

/// The shape `intake_lag` was published with. Nothing builds one any more;
/// the field is always `null`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IntakeLagSnapshot {
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub p50_ms: i64,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub p99_ms: i64,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub max_ms: i64,
    pub samples: WireU64,
    pub clamped: WireU64,
}

/// Drain time: from drain start to drain end, per live print. Every print of
/// one drain records that drain's whole duration, over a bounded window of the
/// newest prints (nearest-rank). It is not how long any one print waited for
/// any one stage, and time queued before the drain began is not included;
/// `arrival_latency_ms` carries that. Wall-clock milliseconds: a sub-millisecond
/// drain reads zero, and a forward clock step reads as drain time.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DrainTimeSnapshot {
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub p50_ms: i64,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub p99_ms: i64,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub max_ms: i64,
    /// Prints the window covers.
    pub samples: WireU64,
    /// Of the prints the window covers, those whose drain-end stamp preceded
    /// the drain-start stamp (a wall-clock step back), counted as zero rather
    /// than dropped.
    pub clamped: WireU64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LoadingTaskSnapshot {
    pub task: String,
    pub operation_count: WireU64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PaneHealthSnapshot {
    pub pane_id: WireU64,
    pub side: PaneSideDto,
    pub indicator_count: WireU64,
    pub indicator_error_count: WireU64,
    pub indicator_stale_count: WireU64,
    pub indicator_issues: Vec<IndicatorIssueSnapshot>,
    pub orderflow: Option<OrderflowHealthSnapshot>,
    /// Why an order-flow pane is slow: where its frame time goes and why its
    /// projection rebuilt; absent without order flow. Added to version 1 as
    /// an optional field; not part of the revision key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_diagnosis: Option<FlowDiagnosisSnapshot>,
}

/// An order-flow pane's frame stages and projection rebuilds by cause.
/// Every code is from a closed list (`quantick_orderflow::frame_stages`,
/// `quantick_orderflow::rebuild_cause`); counts run since the engine started
/// or changed symbol.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FlowDiagnosisSnapshot {
    /// The frame's stages over its recent frames, in frame order.
    pub frame_stages: Vec<FrameStageSnapshot>,
    /// Settled-half rebuilds by cause: `first`, `invalidated.<what>`
    /// (`config.<field>`, `grouping`, `capture`, `restart`, `snapshot`,
    /// `gap`, `delta_rejected`), `layout.<part>` (`first_bar`, `slot_count`,
    /// `lane`, `newest_bar`, `price_rows`), `dot_rungs`, `seam`, `timeline`,
    /// `new_data`. Each one also writes `HEATMAP_SETTLED_REBUILT`.
    /// `layout.price_rows` counts rebuilds because the quantized price window
    /// moved (a vertical pan, a zoom or an auto-fit); a count that keeps
    /// climbing while the chart is idle means the axis is being refit every frame.
    pub settled_rebuild_causes: BTreeMap<String, WireU64>,
    /// The newest settled rebuilds' causes, oldest first, at most 16.
    pub recent_settled_rebuild_causes: Vec<String>,
    /// Live-half rebuilds by cause: `first`, `settled_rebuilt`,
    /// `tape_window`, `new_data`, `config`, `tape_end`, `request.<field>`.
    pub live_rebuild_causes: BTreeMap<String, WireU64>,
    /// Live passes that continued the last publication's sealed native tape,
    /// folding only the prints after its seal.
    pub tape_continued: WireU64,
    /// Live passes that folded the whole native tape again, by cause:
    /// `unsealed`, `fold_settings`, `window`, `bucket`, `level`, `coverage`,
    /// `lane_start`, `history_cut`, `late_print`, `evidence`. A change of
    /// outcome or cause also writes `HEATMAP_TAPE_FOLD_CHANGED`.
    pub tape_refold_causes: BTreeMap<String, WireU64>,
    /// Reads of a tape held in the past out of its sealed 30 s chunks, folding
    /// only new prints and the chunks a pan exposed. A held tape is folded
    /// beside the live half, so its cost is not in `live_projection_ms`.
    pub held_tape_continued: WireU64,
    /// Reads of a held tape that found no chunk sealed, by cause: `unsealed`
    /// (none ever was), `moved` (a jump to chunks none of which was) and the
    /// live tape's codes. A change of outcome or
    /// cause also writes `HEATMAP_TAPE_FOLD_CHANGED` with `tape` `held`.
    pub held_tape_refold_causes: BTreeMap<String, WireU64>,
    /// What the newest fold of a held tape cost, its book included; absent
    /// before one.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub held_tape_fold_ms: Option<CanonicalDecimal>,
    /// Thirty-second chunks of the recorded book sealed for the tape, live or
    /// held. A tick, or a drag over time already read, adds none.
    pub tape_tiles_built: WireU64,
    /// The tape on screen has more book than its cell cap: its heat is merged
    /// in columns of up to this much market time, each row showing its largest
    /// size there. Absent when every size is drawn as it was. A change also
    /// writes `HEATMAP_TAPE_MERGED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub tape_heat_column_ms: Option<i64>,
    /// What the newest read of a held tape's book cost; absent before one.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub held_book_read_ms: Option<CanonicalDecimal>,
    /// Thirty-second chunks left before a held tape is whole. A hold, a pan
    /// or a tape setting folds a few a worker pass, so the app never freezes
    /// on it; those read so far are drawn. Zero once whole; a longer fold
    /// also writes `HEATMAP_TAPE_FOLD_CHANGED` with `tape` `held` and
    /// `outcome` `folding` where it starts, and `folded` where it ends or
    /// `dropped` where the hold let it go.
    pub held_fold_pending_pieces: WireU64,
    /// Passes that dropped a held tape's fold because their request drew no
    /// held tape; the tape published before stays drawn.
    pub held_tape_dropped: WireU64,
    /// Market-time right edge of the held tape published, whole or partial;
    /// absent with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub held_shown_end_unix_ms: Option<i64>,
    /// The book worker's busy time and depth traffic over its newest closed
    /// one-second window; absent before one closes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_duty: Option<WorkerDutySnapshot>,
}

/// What the book worker did over one window, per second. Measurement only:
/// the worker never changes what it does because of these figures.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkerDutySnapshot {
    /// How long the window ran.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub window_ms: CanonicalDecimal,
    /// Settled-half rebuild time per second of window.
    #[schemars(extend("x-unit" = "milliseconds_per_second"))]
    pub settled_busy_ms_per_s: CanonicalDecimal,
    /// Live-half rebuild time per second; one second is a worker that never rests.
    #[schemars(extend("x-unit" = "milliseconds_per_second"))]
    pub live_busy_ms_per_s: CanonicalDecimal,
    /// Held-tape fold time per second, its book read apart.
    #[schemars(extend("x-unit" = "milliseconds_per_second"))]
    pub held_tape_busy_ms_per_s: CanonicalDecimal,
    /// Held-tape book read time per second.
    #[schemars(extend("x-unit" = "milliseconds_per_second"))]
    pub held_book_busy_ms_per_s: CanonicalDecimal,
    /// Depth updates the worker received per second.
    #[schemars(extend("x-unit" = "per_second"))]
    pub depth_updates_received_per_s: CanonicalDecimal,
    /// Depth updates per second that a published frame covered; below
    /// `depth_updates_received_per_s` while the worker folds several into one frame.
    #[schemars(extend("x-unit" = "per_second"))]
    pub depth_updates_projected_per_s: CanonicalDecimal,
}

impl WorkerDutySnapshot {
    fn new(reading: &DutyReading) -> Option<Self> {
        let window = u128::from(reading.window_us);
        let per_second = |amount: u64, unit: u64| {
            let scaled = u128::from(amount) * u128::from(unit) * 1_000 / window.max(1);
            canonical_decimal(Decimal::new(i64::try_from(scaled).unwrap_or(i64::MAX), 3))
        };
        (window > 0).then(|| Self {
            window_ms: canonical_decimal(Decimal::new(
                i64::try_from(reading.window_us).unwrap_or(i64::MAX),
                3,
            )),
            settled_busy_ms_per_s: per_second(reading.settled_us, 1_000),
            live_busy_ms_per_s: per_second(reading.live_us, 1_000),
            held_tape_busy_ms_per_s: per_second(reading.held_tape_us, 1_000),
            held_book_busy_ms_per_s: per_second(reading.held_book_us, 1_000),
            depth_updates_received_per_s: per_second(reading.received, 1_000_000),
            depth_updates_projected_per_s: per_second(reading.projected, 1_000_000),
        })
    }
}

impl FlowDiagnosisSnapshot {
    #[must_use]
    pub fn new(stages: &[StageReading], rebuilds: &RebuildRecord) -> Self {
        Self {
            frame_stages: stages.iter().map(FrameStageSnapshot::from).collect(),
            settled_rebuild_causes: counted(&rebuilds.settled),
            recent_settled_rebuild_causes: (rebuilds.recent_settled.iter())
                .map(ToString::to_string)
                .collect(),
            live_rebuild_causes: counted(&rebuilds.live),
            tape_continued: WireU64::new(rebuilds.tape_continued),
            tape_refold_causes: counted(&rebuilds.tape_refolded),
            held_tape_continued: WireU64::new(rebuilds.held_tape_continued),
            held_tape_refold_causes: counted(&rebuilds.held_tape_refolded),
            held_tape_fold_ms: milliseconds(rebuilds.held_tape_fold_us),
            tape_tiles_built: WireU64::new(rebuilds.tape_tiles_built),
            tape_heat_column_ms: rebuilds.tape_heat_column_ms,
            held_book_read_ms: milliseconds(rebuilds.held_book_read_us),
            held_fold_pending_pieces: WireU64::new(rebuilds.held_fold_pending_pieces),
            held_tape_dropped: WireU64::new(rebuilds.held_dropped),
            held_shown_end_unix_ms: rebuilds.held_shown_end_ms,
            worker_duty: rebuilds
                .duty
                .last
                .as_ref()
                .and_then(WorkerDutySnapshot::new),
        }
    }
}

/// `micros` in milliseconds; absent when zero, before any reading.
fn milliseconds(micros: u64) -> Option<CanonicalDecimal> {
    (micros > 0).then(|| {
        let micros = i64::try_from(micros).unwrap_or(i64::MAX);
        canonical_decimal(Decimal::new(micros, 3))
    })
}

fn counted<K: Display>(counts: &BTreeMap<K, u64>) -> BTreeMap<String, WireU64> {
    counts
        .iter()
        .map(|(cause, count)| (cause.to_string(), WireU64::new(*count)))
        .collect()
}

/// One stage of an order-flow pane's frame over its recent frames.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameStageSnapshot {
    /// `flow_executions`, `request`, `pending_tape`, `bubble_placement`,
    /// `heat_cells`, `coverage`, `bbo_lines`, `lane_marks`,
    /// `liquidity_events`, `bubbles`, `footprint` or `paint`.
    pub stage: String,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub average_ms: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub worst_ms: Option<CanonicalDecimal>,
    /// Frames the figures cover.
    pub frames: WireU64,
    /// Scene primitives the newest frame drew in this stage; `null` for a
    /// stage that draws none it counts.
    pub primitives: Option<WireU64>,
    /// Frames since the pane opened that drew under half the primitives of
    /// both the frame before and the frame after: marks gone for a frame and
    /// back. Zero is the steady pane.
    pub blinks: WireU64,
}

impl From<&StageReading> for FrameStageSnapshot {
    fn from(reading: &StageReading) -> Self {
        let ms = |elapsed: std::time::Duration| {
            canonical_f32(elapsed.as_secs_f32() * 1000.0, METRIC_DECIMAL_PLACES)
        };
        Self {
            stage: reading.stage.code().to_owned(),
            average_ms: ms(reading.average),
            worst_ms: ms(reading.worst),
            frames: wire_usize(reading.frames),
            primitives: reading.primitives.map(wire_usize),
            blinks: WireU64::new(reading.blinks),
        }
    }
}

/// Borrowed indicator facts; diagnostics never carry private script text.
pub struct IndicatorHealthRead<'a> {
    pub slot_id: u64,
    pub kind: &'a str,
    pub error_bar_index: Option<usize>,
    pub stale: bool,
}

impl PaneHealthSnapshot {
    pub fn from_indicators<'a>(
        pane_id: u64,
        side: PaneSideDto,
        indicators: impl IntoIterator<Item = IndicatorHealthRead<'a>>,
        orderflow: Option<&OrderflowHealth>,
    ) -> Self {
        let mut count = 0;
        let mut errors = 0;
        let mut stale = 0;
        let mut issues = Vec::new();
        for indicator in indicators {
            count += 1;
            let source_kind = if indicator.kind.starts_with("native.") {
                "native"
            } else {
                "script"
            };
            let mut issue = |state: &str, detail: &str, bar_index| {
                issues.push(IndicatorIssueSnapshot {
                    slot_id: WireU64::new(indicator.slot_id),
                    source_kind: source_kind.to_owned(),
                    state: state.to_owned(),
                    detail: detail.to_owned(),
                    user_text_redacted: source_kind == "script",
                    bar_index,
                });
            };
            if let Some(bar_index) = indicator.error_bar_index {
                errors += 1;
                issue(
                    "error",
                    "runtime_evaluation_failed",
                    Some(wire_usize(bar_index)),
                );
            }
            if indicator.stale {
                stale += 1;
                issue("stale", "reload_failed_running_version_retained", None);
            }
        }
        Self {
            pane_id: WireU64::new(pane_id),
            side,
            indicator_count: wire_usize(count),
            indicator_error_count: wire_usize(errors),
            indicator_stale_count: wire_usize(stale),
            indicator_issues: issues,
            orderflow: orderflow.map(orderflow_health),
            flow_diagnosis: None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct IndicatorIssueSnapshot {
    pub slot_id: WireU64,
    pub source_kind: String,
    pub state: String,
    pub detail: String,
    pub user_text_redacted: bool,
    pub bar_index: Option<WireU64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OrderflowHealthSnapshot {
    pub enabled: bool,
    pub status: String,
    pub generation: Option<WireU64>,
    pub last_update_id: Option<WireU64>,
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub last_event_unix_ms: Option<i64>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub arrival_latency_ms: Option<i64>,
    pub bid_levels: WireU64,
    pub ask_levels: WireU64,
    pub active_levels: WireU64,
    pub archived_runs: WireU64,
    pub aggression_count: WireU64,
    #[schemars(extend("x-unit" = "bytes"))]
    pub history_bytes: WireU64,
    /// Market time from the oldest book held to the newest, gaps included;
    /// absent before any book.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub book_held_ms: Option<i64>,
    /// What ends the held book at its old side: `start` (nothing, it is held
    /// since capture began), `retention` or `memory`. Absent with
    /// `book_held_ms`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub book_held_limit: Option<String>,
    pub projection_cells: WireU64,
    pub projection_aggressions: WireU64,
    pub projection_liquidity_events: WireU64,
    pub dropped_cells: WireU64,
    /// Aggressions the projection budget folded into a neighbour instead of
    /// drawing alone. Folded, not dropped: the quantity is still on the canvas.
    pub folded_aggressions: WireU64,
    /// Exact quantity the trader's own display floor kept off the canvas.
    pub floored_quantity: CanonicalDecimal,
    pub dropped_liquidity_events: WireU64,
    pub effective_price_grouping: CanonicalDecimal,
    pub effective_grouping_multiple: u32,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub projection_ms: Option<CanonicalDecimal>,
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub live_projection_ms: Option<CanonicalDecimal>,
    pub projection_builds: WireU64,
    pub projection_cache_hits: WireU64,
    pub config_revision: WireU64,
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub last_snapshot_observed_unix_ms: Option<i64>,
    pub depth_updates: WireU64,
    pub depth_updates_since_summary: WireU64,
    pub snapshots: WireU64,
    pub gaps: WireU64,
}

pub fn orderflow_health(health: &OrderflowHealth) -> OrderflowHealthSnapshot {
    OrderflowHealthSnapshot {
        enabled: health.enabled,
        status: health.status.to_owned(),
        generation: health.generation.map(WireU64::new),
        last_update_id: health.last_update_id.map(WireU64::new),
        last_event_unix_ms: health.last_event_ms,
        arrival_latency_ms: health.arrival_latency_ms,
        bid_levels: wire_usize(health.bid_levels),
        ask_levels: wire_usize(health.ask_levels),
        active_levels: wire_usize(health.active_levels),
        archived_runs: wire_usize(health.archived_runs),
        aggression_count: wire_usize(health.aggression_count),
        history_bytes: wire_usize(health.history_bytes),
        book_held_ms: health.book_held.map(|held| held.span_ms),
        book_held_limit: (health.book_held).map(|held| {
            match held.limit {
                HeldLimit::Start => "start",
                HeldLimit::Retention => "retention",
                HeldLimit::Memory => "memory",
            }
            .to_owned()
        }),
        projection_cells: wire_usize(health.projection_cells),
        projection_aggressions: wire_usize(health.projection_aggressions),
        projection_liquidity_events: wire_usize(health.projection_liquidity_events),
        dropped_cells: wire_usize(health.dropped_cells),
        folded_aggressions: wire_usize(health.folded_aggressions),
        floored_quantity: canonical_decimal(health.floored_quantity),
        dropped_liquidity_events: wire_usize(health.dropped_liquidity_events),
        effective_price_grouping: canonical_decimal(health.effective_grouping),
        effective_grouping_multiple: health.effective_grouping_multiple,
        projection_ms: canonical_f32(health.projection_ms, METRIC_DECIMAL_PLACES),
        live_projection_ms: canonical_f32(health.live_ms, METRIC_DECIMAL_PLACES),
        projection_builds: WireU64::new(health.projection_builds),
        projection_cache_hits: WireU64::new(health.projection_cache_hits),
        config_revision: WireU64::new(health.config_revision),
        last_snapshot_observed_unix_ms: health.last_snapshot_observed_ms,
        depth_updates: WireU64::new(health.depth_updates),
        depth_updates_since_summary: WireU64::new(health.depth_updates_since_summary),
        snapshots: WireU64::new(health.snapshots),
        gaps: WireU64::new(health.gaps),
    }
}

#[cfg(test)]
#[path = "health_duty_tests.rs"]
mod duty_tests;
