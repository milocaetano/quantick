mod pane_model_tests;

use super::*;
use quantick_feed::replay::test_support as replay_test_support;

mod control_gateway_and_actions;
mod control_observer_budgets;
mod control_scene_and_cursor;

/// One client on the test gateway in `directory`, connected under `options`.
fn gateway_client(
    directory: &std::path::Path,
    options: &quantick_control_local::client::ConnectOptions,
) -> quantick_control_local::client::LocalClient {
    quantick_control_local::client::discover_in(directory, options)
        .unwrap()
        .select(None)
        .unwrap()
}

/// The gateway opened for an evidence test: the evidence tier granted (with
/// the screenshot scope when `screenshot`), and one evidence client on it.
fn evidence_gateway(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    name: &str,
    screenshot: bool,
    queue_capacity: usize,
) -> (
    std::path::PathBuf,
    quantick_control_local::client::LocalClient,
) {
    let directory = gateway_test_directory(&format!("evidence-{name}"));
    let grant = if screenshot {
        "all-reads,observe.evidence,observe.screenshot"
    } else {
        "all-reads,observe.evidence"
    };
    grant_annotate_for_test(app, grant);
    enable_test_gateway(app, ctx, &directory, queue_capacity);
    let client = gateway_client(&directory, &evidence_test_options());
    (directory, client)
}

/// Heap work one coherent capture of every scope may do on the loaded
/// fixture. Readings: 1285 allocations, 67368 bytes on Windows, 67358 on Linux;
/// 1287 allocations, 80979 bytes on Windows once the layout's scopes and
/// `appearance.state` were merged together; 81179 on Windows with the tab
/// strip's three tokens, each semantic color adding about 67 bytes to the
/// capture; 1303 allocations, 83242 bytes on Windows once main's venue candles
/// (#786) were merged in; 1317 allocations, 86540 bytes on Windows with the
/// settings panels' fourteen `panel_*` tokens; Light's paper plates add three
/// more tokens, about 200 bytes. No Linux reading of that tree yet, and Linux
/// has read a few bytes apart before, so the byte ceiling sits about 3.5%
/// above the Windows reading: room for a few more tokens, not for a new
/// scope. 1349 allocations, 90028 bytes on Windows once each drawing row
/// named its layout and All windows (forty rows on the fixture). 1461
/// allocations, 94144 bytes on Windows once each closed trade carried its
/// `fees_points` and the report its gross / fees / net row (93632 without
/// the trade field); the byte ceiling sits about 3.5% above that again.
/// 1455 allocations, 97432 bytes on Windows once each chart pane carried its
/// `late_prints`; the byte ceiling keeps the same few hundred bytes of room.
/// 1458 allocations, 97720 bytes on Windows once the heat took per-asset
/// profiles and a band its date; 98062 bytes once health counted held book reads; 98398 with the worker's duty cycle.
/// 1450 allocations, 98478 bytes on Windows once each paper session published its
/// `closed_position_count`.
const CORE_CAPTURE_MAX_ALLOCS: u64 = 1480;
const CORE_CAPTURE_MAX_ALLOC_BYTES: u64 = 98600;

/// Heap work one capture of the largest allowed chart-window page may do.
/// Readings: 481 allocations, 7973 bytes, on Windows and Linux.
const MAX_CHART_WINDOW_CAPTURE_MAX_ALLOCS: u64 = 555;
const MAX_CHART_WINDOW_CAPTURE_MAX_ALLOC_BYTES: u64 = 9200;
