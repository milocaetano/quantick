//! The field names, and their order, of every line the health summary
//! writes: `APP_HEALTH_SUMMARY`, its four breach warnings and
//! `CANDLE_STYLE_CHANGED`.
//!
//! Readers parse these lines by name (`tools/live_envelope/frame_timing.py`,
//! `tools/stress/replay_stress.py`, app's layer_control and worker_progress
//! tests), so the lists below are the contract, copied from the declarations
//! before the line left `app`.
//!
//! A log-capture test, alone in its binary on purpose: tracing caches
//! callsite interest process-wide, so a second test reaching these callsites
//! on another thread can blank this capture. Do not add one here.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable
)]

use std::sync::{Arc, Mutex};

use quantick_chart::health_summary::{HealthReading, WindowGeometry, emit_style_changed};
use quantick_chart::state::ChartState;
use quantick_chart::style::ChartStyle;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

#[path = "../src/health_summary_fixture_tests.rs"]
mod fixture;

/// One captured line: its level, target, `event_code` and declared fields.
#[derive(Debug)]
struct Line {
    level: Level,
    target: String,
    code: String,
    fields: Vec<&'static str>,
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Line>>>);

struct CodeVisitor(String);

impl Visit for CodeVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "event_code" {
            value.clone_into(&mut self.0);
        }
    }
    fn record_debug(&mut self, _: &Field, _: &dyn std::fmt::Debug) {}
}

impl Subscriber for Recorder {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        let mut code = CodeVisitor(String::new());
        event.record(&mut code);
        let meta = event.metadata();
        self.0.lock().unwrap().push(Line {
            level: *meta.level(),
            target: meta.target().to_owned(),
            code: code.0,
            fields: (meta.fields().iter())
                .map(|field| field.name())
                .filter(|name| *name != "message")
                .collect(),
        });
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

const SUMMARY: &str = "schema_version event_code tabs tab fps frame_avg_ms frame_cpu_ms frame_worst_ms feed_arrival_ms trades_per_s live_trades worker_backlog worker_parked worker_deferred worker_coalesced worker_output_blocked retained_trades live_rate bar_spec tape_price_step tape_reference_price footprint_rows canvas_layout screen_pt_w screen_pt_h client_px_w client_px_h scale native_scale zoom_factor time_pane_spec time_pane_count drawings shared_drawings book_enabled book_status book_generation book_last_update_id book_last_event_ms book_snapshot_observed_ms book_arrival_ms tape_age_ms tape_age_kind book_updates_per_s book_updates_total book_queue_len book_channel_closed book_bid_levels book_ask_levels heatmap_active_levels heatmap_archived_runs aggression_count heatmap_history_bytes heatmap_cells heatmap_aggressions heatmap_liquidity_events heatmap_effective_grouping heatmap_effective_grouping_multiple heatmap_dropped_cells heatmap_folded_aggressions heatmap_dropped_liquidity_events heatmap_projection_ms heatmap_live_ms heatmap_projection_builds heatmap_projection_cache_hits heatmap_config_revision heatmap_snapshots heatmap_gaps heatmap_aggressions_evicted heatmap_runs_evicted candle_style_revision candle_preset candle_body_mode candle_fill_opacity candle_outline_opacity candle_outline_width_px chart_background_enabled chart_grid_enabled chart_time_grid_enabled replay_active replay_speed replay_playing replay_progress replay_played replay_total action";
const SLOW_FRAMES: &str = "schema_version event_code frame_avg_ms threshold_ms heatmap_enabled heatmap_projection_ms heatmap_cells action";
const HIGH_TRADE_LAG: &str = "schema_version event_code feed_lag_ms threshold_ms action";
const HIGH_ARRIVAL: &str =
    "schema_version event_code symbol book_arrival_ms threshold_ms book_status action";
const PROJECTION_CAPPED: &str =
    "schema_version event_code symbol dropped_cells dropped_liquidity_events action";
const STYLE_CHANGED: &str = "schema_version event_code revision preset body_mode fill_opacity outline_opacity outline_width_px body_width_fraction wick_mode wick_width_px chart_background_enabled chart_grid_enabled chart_time_grid_enabled action";

#[test]
fn every_line_keeps_its_field_names_in_order() {
    let owned = fixture::Owned::framed_at(fixture::SLOW_FRAME_MS * 2.0);
    let mut reading = owned.reading();
    reading.feed_arrival_ms = Some(fixture::HIGH_LAG_MS + 1);
    reading.book.enabled = true;
    reading.book.arrival_latency_ms = Some(fixture::HIGH_LAG_MS + 1);
    reading.book.dropped_cells = 1;

    let recorder = Recorder::default();
    tracing::subscriber::with_default(recorder.clone(), || {
        reading.log();
        reading.warn_breaches();
        emit_style_changed(&owned.style, 3, None);
    });

    let lines = recorder.0.lock().unwrap();
    let expected = [
        (Level::INFO, "APP_HEALTH_SUMMARY", SUMMARY),
        (Level::WARN, "APP_SLOW_FRAMES", SLOW_FRAMES),
        (Level::WARN, "APP_HIGH_TRADE_LAG", HIGH_TRADE_LAG),
        (Level::WARN, "HEATMAP_HIGH_ARRIVAL", HIGH_ARRIVAL),
        (Level::WARN, "HEATMAP_PROJECTION_CAPPED", PROJECTION_CAPPED),
        (Level::INFO, "CANDLE_STYLE_CHANGED", STYLE_CHANGED),
    ];
    assert_eq!(lines.len(), expected.len(), "lines: {lines:#?}");
    for (line, (level, code, fields)) in lines.iter().zip(expected) {
        assert_eq!(line.code, code);
        assert_eq!(line.level, level, "{code}");
        assert_eq!(line.target, "quantick::app", "{code}");
        assert_eq!(line.fields.join(" "), fields, "{code}");
    }
}
