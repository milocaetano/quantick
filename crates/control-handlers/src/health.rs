//! Frame, loading, indicator, and order-flow health projection.
//!
//! The window lends its frame cost through [`HealthScopePort`] and each of
//! its tabs through its read lend, [`OpenTabs`]; a tab answers through [`HealthTab`] with the readings only
//! it holds — the feed's integrity counters and latency split, its loading
//! tracker, and each pane's indicators and published order-flow health. What
//! is worth reporting is decided here: integrity only once something was
//! wrong, the loading work actually in flight, no tape at all while nothing
//! was measured, and a revision key that ignores the per-frame averages.

use quantick_chart::{
    indicator_views::IndicatorViews,
    loading::{LoadingTask, LoadingTracker},
};
use quantick_control::{
    annotation::PaneSideDto,
    id::{ModuleId, SnapshotScopeId},
    registry::ModuleDescriptor,
    wire::{WireU64, wire_usize},
};
use quantick_control_host::projection::ProjectionRegistryError;
use quantick_control_wire::health::{
    DrainTimeSnapshot, FeedIntegritySnapshot, FlowDiagnosisSnapshot, FrameHealthSnapshot,
    HealthSnapshot, IndicatorHealthRead, LoadingTaskSnapshot, MODULE_ID, PaneHealthSnapshot,
    SCHEMA_VERSION, SCOPE_ID, TabHealthRevisionKey, TabHealthSnapshot, TapeHealthSnapshot,
    TradeGateSnapshot,
};
use quantick_orderflow::engine::OrderflowHealth;
use quantick_orderflow::frame_stages::StageReading;
use quantick_orderflow::rebuild_cause::RebuildRecord;
use quantick_sources::sync::Desync;
use quantick_sources::timing::FeedLatency;

use crate::tabs::{OpenTabs, per_open_tab};
use quantick_control_host::projection::ProjectionRegistry;

/// The frame cost the window last measured; `None` before it measured any.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameReading {
    pub wall_average_ms: Option<f32>,
    pub wall_worst_ms: Option<f32>,
    pub frames_per_second: Option<f32>,
    pub cpu_average_ms: Option<f32>,
    pub cpu_worst_ms: Option<f32>,
}

/// One chart pane as the health scope reads it.
pub struct PaneHealthRead<'a> {
    pub pane_id: u64,
    pub side: PaneSideDto,
    pub indicators: &'a IndicatorViews,
    /// The health its order-flow engine last published, when it has one.
    pub orderflow: Option<&'a OrderflowHealth>,
    /// Its order-flow frame's stages over recent frames; empty without one.
    pub frame_stages: Vec<StageReading>,
    /// Its order-flow projection's rebuilds by cause; `None` without one.
    pub rebuilds: Option<&'a RebuildRecord>,
}

/// One tab as the health scope reads it.
pub trait HealthTab {
    /// The feed's cumulative source-message integrity counters.
    fn feed_integrity(&self) -> FeedIntegritySnapshot;
    /// The work the tab has in flight.
    fn loading(&self) -> &LoadingTracker;
    /// How late the newest live print arrived; `None` before one, and while
    /// replaying.
    fn arrival_latency_ms(&self) -> Option<i64>;
    /// Where that delay is spent, as the provider splits it; `None` while
    /// replaying and on a provider that cannot cut its own chain.
    fn latency_split(&self) -> Option<FeedLatency>;
    /// The whole drain's duration, recorded once per live print it carried;
    /// `None` before the feed session's first live print.
    fn drain_time(&self) -> Option<DrainTimeSnapshot>;
    /// Why new entries are paused on this tab, if they are.
    fn trade_gate(&self) -> Option<&Desync>;
    /// Hand `visit` the tab's panes in its order, as one sized iterator so
    /// the summary's list is allocated to fit.
    fn visit_panes(&self, visit: &mut dyn FnMut(&mut dyn Iterator<Item = PaneHealthRead<'_>>));
}

/// What only the window holds for the health scope: its frame timing. Its
/// tabs come through [`OpenTabs`], each read as a [`HealthTab`].
pub trait HealthScopePort {
    /// The arrival latency past which the chart calls its tape late.
    const HIGH_LAG_MS: i64;
    /// The frame cost last measured.
    fn frame(&self) -> FrameReading;
}

/// Dock the health module and its summary scope.
///
/// # Errors
/// A module or scope already docked.
pub fn register<H>(registry: &mut ProjectionRegistry<H>) -> Result<(), ProjectionRegistryError>
where
    H: HealthScopePort + OpenTabs<Tab: HealthTab> + ?Sized + 'static,
{
    let module_id = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module_id.clone(),
            title: "Health".to_owned(),
            description: "Frame cost and subsystem readiness observations.".to_owned(),
        },
        revision::<H>,
    )?;
    registry.register_scope(
        crate::ids::registry_id(SnapshotScopeId::new(SCOPE_ID))?,
        module_id,
        SCHEMA_VERSION,
        "Health summary",
        "Reports frame timing, active work, indicator failures, and the last published order-flow health.",
        &[
            "observe",
            "observe.health",
            "observe.indicators",
            "observe.orderflow",
        ],
        |host, _| snapshot(host),
    )
}

fn revision<H: HealthScopePort + OpenTabs<Tab: HealthTab> + ?Sized>(
    host: &H,
) -> Vec<TabHealthRevisionKey> {
    snapshot(host).revision_keys(H::HIGH_LAG_MS)
}

/// The health summary as the window reads now.
pub fn snapshot<H: HealthScopePort + OpenTabs<Tab: HealthTab> + ?Sized>(
    host: &H,
) -> HealthSnapshot {
    let frame = host.frame();
    let tabs = per_open_tab(host, |tab_id, tab| tab_health(tab_id, tab));
    HealthSnapshot {
        frame: FrameHealthSnapshot::from_measurements(
            frame.wall_average_ms,
            frame.wall_worst_ms,
            frame.frames_per_second,
            frame.cpu_average_ms,
            frame.cpu_worst_ms,
        ),
        tabs,
        saves_off_unread_hooks: quantick_workspace::write_refusal::writes_refused()
            .map(|refused| refused.hooks),
    }
}

/// Collect at the length the iterator promises: behind `dyn Iterator` the
/// exact length is lost, and `collect` would reserve room for four.
fn exact<T>(items: impl Iterator<Item = T>) -> Vec<T> {
    let mut collected = Vec::with_capacity(items.size_hint().0);
    collected.extend(items);
    collected
}

fn tab_health(tab_id: u64, tab: &dyn HealthTab) -> TabHealthSnapshot {
    let mut panes = Vec::new();
    tab.visit_panes(&mut |all| panes = exact(all.map(|pane| pane_health(&pane))));
    let integrity = tab.feed_integrity();
    TabHealthSnapshot {
        tab_id: WireU64::new(tab_id),
        feed_integrity: (integrity.anomalies.get() > 0).then_some(integrity),
        active_loading_tasks: loading_tasks(tab.loading()),
        panes,
        tape: tape_health(tab),
        trade_gate: tab.trade_gate().map(trade_gate),
    }
}

fn trade_gate(gate: &Desync) -> TradeGateSnapshot {
    TradeGateSnapshot {
        reading: gate.reading.word().to_owned(),
        link: gate.link.word().to_owned(),
        latency_ms: gate.latency_ms,
        latency_hop: gate.latency_hop.map(str::to_owned),
        tape_age_ms: gate.tape_age_ms,
        max_latency_ms: gate.limits.max_latency_ms,
        max_tape_age_ms: gate.limits.max_tape_age_ms,
        notice: gate.notice.clone(),
        sentence: gate.sentence(),
    }
}

/// The kinds of work in flight, in [`LoadingTask::ALL`]'s order.
fn loading_tasks(loading: &LoadingTracker) -> Vec<LoadingTaskSnapshot> {
    LoadingTask::ALL
        .into_iter()
        .filter_map(|task| {
            let count = loading.count(task);
            (count > 0).then(|| LoadingTaskSnapshot {
                task: task.id().to_owned(),
                operation_count: wire_usize(count),
            })
        })
        .collect()
}

/// This tab's tape delay, split as far as its provider can tell.
///
/// `None` when there is nothing measured to report at all: a tab that has not
/// seen a live print, and any tab playing a recording.
fn tape_health(tab: &dyn HealthTab) -> Option<TapeHealthSnapshot> {
    let arrival_latency_ms = tab.arrival_latency_ms();
    let split = tab.latency_split();
    if arrival_latency_ms.is_none() && split.is_none() {
        return None;
    }
    #[allow(
        deprecated,
        reason = "the retired `intake_lag` is still sent, always `null`, until its removal"
    )]
    Some(TapeHealthSnapshot {
        arrival_latency_ms,
        feed_arrival_latency_ms: split.map(|s| s.arrival_lag_ms),
        source_latency_ms: split.and_then(|s| s.source_lag_ms),
        source_latency_peak_ms: split.and_then(|s| s.source_lag_peak_ms),
        transport_latency_ms: split.and_then(|s| s.transport_lag_ms),
        dominant_hop: split.and_then(|s| s.hop).map(str::to_owned),
        sampled_prints: WireU64::new(u64::from(split.map_or(0, |s| s.prints))),
        intake_lag: None,
        drain_time: tab.drain_time(),
    })
}

fn pane_health(pane: &PaneHealthRead<'_>) -> PaneHealthSnapshot {
    let mut snapshot = PaneHealthSnapshot::from_indicators(
        pane.pane_id,
        pane.side,
        pane.indicators
            .all()
            .iter()
            .map(|view| IndicatorHealthRead {
                slot_id: view.slot.0,
                kind: &view.kind,
                error_bar_index: view.error.as_ref().map(|error| error.bar_index),
                stale: view.stale.is_some(),
            }),
        pane.orderflow,
    );
    snapshot.flow_diagnosis =
        (pane.rebuilds).map(|rebuilds| FlowDiagnosisSnapshot::new(&pane.frame_stages, rebuilds));
    snapshot
}

/// A feed's integrity counters as the health scope reports them.
pub fn feed_integrity_snapshot(
    integrity: quantick_sources::feed_event::FeedIntegrity,
) -> FeedIntegritySnapshot {
    FeedIntegritySnapshot {
        anomalies: WireU64::new(integrity.anomalies),
        missing_messages: WireU64::new(integrity.missing_messages),
        unknown_loss: WireU64::new(integrity.unknown_loss),
        non_monotonic: WireU64::new(integrity.non_monotonic),
    }
}

pub(crate) fn drain_time_snapshot(
    span: quantick_sources::drain_time::DrainTimeSummary,
) -> DrainTimeSnapshot {
    DrainTimeSnapshot {
        p50_ms: span.p50_ms,
        p99_ms: span.p99_ms,
        max_ms: span.max_ms,
        samples: WireU64::new(span.samples),
        clamped: WireU64::new(span.clamped),
    }
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
