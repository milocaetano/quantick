//! The chart projections driven through a fake window over real chart
//! models: the summary's wire shape, the window read's refusals and pages,
//! and the marks a bar short of its bucket carries.

use quantick_control::id::InstanceId;
use quantick_control_wire::chart::ChartWindowRange;

use super::*;
use crate::test_support::{FakePane, FakeTab, FakeWindow, trade};

/// One tab with a tick-2 flow pane over five prints — two closed bars and a
/// forming one — and a time-side pane with nothing in it.
fn window() -> FakeWindow {
    let mut tab = FakeTab::new(4, "BTCUSDT");
    tab.panes = vec![
        FakePane::with_trades(10, 2, (1..=5).map(|id| trade(id, 100 + id as i64))),
        FakePane::with_trades(11, 2, []),
    ];
    FakeWindow::new(vec![tab])
}

fn instance() -> InstanceId {
    InstanceId::from_bytes([3; quantick_control::limits::CONTROL_RUNTIME_ID_BYTES])
}

/// Every closed slot of the pane, in one page.
fn all_slots() -> ChartWindowRange {
    ChartWindowRange::Slots {
        start_slot: WireU64::new(0),
        end_slot_exclusive: WireU64::new(16),
    }
}

fn query(pane_id: u64, range: ChartWindowRange) -> ChartWindowQuery {
    ChartWindowQuery {
        range,
        ..ChartWindowQuery::visible(4, pane_id)
    }
}

fn read(window: &FakeWindow, query: &ChartWindowQuery) -> Result<ChartWindowPage, ControlError> {
    let canonical = serde_json::to_value(query).expect("a query serializes");
    chart_window_prevalidated(window, &instance(), query, &canonical, None, 1_234)
}

#[test]
fn the_summary_reports_every_pane_with_its_framing_and_coverage() {
    let summary = snapshot(&window());
    assert_eq!(summary.panes.len(), 2);
    let flow = &summary.panes[0];
    assert_eq!(flow.pane_id, WireU64::new(10));
    assert_eq!(flow.side, PaneSideDto::Flow);
    assert!(flow.visible && flow.focused);
    assert_eq!(flow.closed_bar_count, WireU64::new(2));
    assert!(flow.has_in_progress_bar);
    assert_eq!(flow.venue_history_bar_count, WireU64::new(0));
    assert_eq!(flow.coverage.oldest_open_time_unix_ms, Some(1_000));
    assert_eq!(flow.coverage.newest_close_time_unix_ms, Some(5_000));
    assert!(!flow.coverage.venue_prefix_present);
    assert!(flow.coverage.older_history_paging_supported);
    let empty = &summary.panes[1];
    assert_eq!(empty.side, PaneSideDto::Time);
    assert!(!empty.focused);
    assert_eq!(empty.coverage.oldest_open_time_unix_ms, None);
    // The forming bar holds the fifth print of two: one of two ticks.
    let progress = flow.bar_progress.as_ref().expect("a forming bar reads");
    assert_eq!(progress.done.as_str(), "1");
    assert_eq!(progress.target.as_ref().map(|t| t.as_str()), Some("2"));
    assert_eq!(progress.unit, "ticks");
    assert_eq!(flow.price_tag_progress, Some(true));
    let wire = serde_json::to_value(flow).expect("a pane serializes");
    assert_eq!(
        wire["bar_progress"],
        serde_json::json!({"done": "1", "target": "2", "unit": "ticks"})
    );
}

/// Only the tab on screen frames its panes as visible and focused and has its
/// market clock read; a pane its canvas does not lay out reads hidden even
/// there. The one-pane read agrees on the clock.
#[test]
fn only_the_tab_on_screen_frames_its_panes_and_reads_its_clock() {
    let mut window = window();
    window.tabs[0].market_clock_ms = Some(9_000);
    let mut front = FakeTab::new(5, "ETHUSDT");
    front.panes = vec![
        FakePane::with_trades(20, 2, []),
        FakePane::with_trades(21, 2, []),
    ];
    front.hidden_panes = vec![21];
    front.market_clock_ms = Some(7_000);
    window.tabs.push(front);
    window.active = 1;
    let mut seen = Vec::new();
    visit_chart_panes(&window, &mut |entry, framing| {
        let pane = entry.pane.pane_id();
        seen.push((entry.tab_id, pane, framing, entry.market_clock_ms));
    });
    let framed = |visible, focused| PaneFraming { visible, focused };
    assert_eq!(
        seen,
        [
            (4, 10, framed(false, false), None),
            (4, 11, framed(false, false), None),
            (5, 20, framed(true, true), Some(7_000)),
            (5, 21, framed(false, false), Some(7_000)),
        ]
    );
    let mut clock = Some(0);
    visit_chart_pane(&window, 4, 10, &mut |entry| clock = entry.market_clock_ms)
        .expect("the pane is open");
    assert_eq!(clock, None, "a tab behind the one on screen reads no clock");
}

#[test]
fn coverage_pages_older_history_only_when_the_panes_tab_can() {
    let mut window = window();
    window.tabs[0].history_paging = false;
    let summary = snapshot(&window);
    assert!(
        summary
            .panes
            .iter()
            .all(|pane| !pane.coverage.older_history_paging_supported)
    );
}

#[test]
fn a_window_read_names_the_part_of_its_address_that_is_missing() {
    let window = window();
    let mut unknown_tab = query(10, all_slots());
    unknown_tab.tab_id = WireU64::new(99);
    assert_eq!(
        read(&window, &unknown_tab).unwrap_err().message,
        "chart window names an unknown tab"
    );
    assert_eq!(
        read(&window, &query(77, all_slots())).unwrap_err().message,
        "chart window names an unknown pane on the requested tab"
    );
}

#[test]
fn a_window_read_pages_closed_bars_and_carries_the_forming_one() {
    let page = read(&window(), &query(10, all_slots())).expect("a page");
    assert_eq!(page.captured_at_unix_ms, 1_234);
    assert_eq!(page.side, PaneSideDto::Flow);
    assert_eq!(page.symbol, "BTCUSDT");
    let slots: Vec<_> = page.bars.items.iter().map(|bar| bar.slot).collect();
    assert_eq!(slots, [WireU64::new(0), WireU64::new(1)]);
    assert!(
        page.bars
            .items
            .iter()
            .all(|bar| bar.provenance.source == "live_trades")
    );
    let forming = page.in_progress_bar.expect("the forming bar rides along");
    assert_eq!(forming.slot, WireU64::new(2));
    assert_eq!(forming.state, BarStateDto::InProgress);
    assert_eq!(
        page.omitted_modules
            .iter()
            .map(ModuleId::as_str)
            .collect::<Vec<_>>(),
        OMITTED_WINDOW_MODULE_IDS
    );
}

/// A well-formed question the pane cannot answer yet: unavailable and
/// retryable, with a next step, never "malformed".
#[test]
fn a_visible_read_before_any_frame_laid_the_pane_out_is_refused() {
    let error = read(&window(), &query(10, ChartWindowRange::Visible)).unwrap_err();
    assert_eq!(
        error.code.as_str(),
        quantick_control::error::codes::CAPABILITY_UNAVAILABLE
    );
    assert!(error.retryable);
    assert!(!error.context.next_steps.is_empty());
}

/// A cursor survives a live append and reads on from where it stopped; a
/// rewrite of the prefix moves the pane's pagination revision and the same
/// cursor is refused as stale and retryable.
#[test]
fn a_cursor_survives_an_append_and_goes_stale_on_a_prefix_change() {
    let mut window = window();
    let pane = &mut window.tabs[0].panes[0];
    for id in 6..=9 {
        pane.state.ingest_live(&trade(id, 100 + id as i64));
    }
    let paged = ChartWindowQuery {
        page_size: 2,
        ..query(10, all_slots())
    };
    let first = read(&window, &paged).expect("a page");
    let slots = |page: &ChartWindowPage| -> Vec<u64> {
        page.bars.items.iter().map(|bar| bar.slot.get()).collect()
    };
    assert_eq!(slots(&first), [0, 1]);
    let cursor = first.bars.next_cursor.expect("more closed bars remain");

    let pane = &mut window.tabs[0].panes[0];
    pane.state.ingest_live(&trade(10, 110));
    let canonical = serde_json::to_value(&paged).expect("a query serializes");
    let reread = |window: &FakeWindow| {
        chart_window_prevalidated(
            window,
            &instance(),
            &paged,
            &canonical,
            Some(&cursor),
            1_234,
        )
    };
    assert_eq!(slots(&reread(&window).expect("an append")), [2, 3]);

    window.tabs[0].panes[0].pagination_revision += 1;
    let error = reread(&window).unwrap_err();
    assert_eq!(
        error.code.as_str(),
        quantick_control::error::codes::PAGE_STALE
    );
    assert!(error.retryable);
}

#[test]
fn venue_bars_before_the_seam_say_where_they_came_from() {
    let mut window = window();
    let venue = window.tabs[0].panes[0].state.bars()[0].clone();
    window.tabs[0].panes[0].prefix = vec![venue];
    window.tabs[0].panes[0].record_starts_inside = true;
    let page = read(&window, &query(10, all_slots())).expect("a page");
    let first = &page.bars.items[0];
    assert_eq!(first.provenance.source, "venue_ohlcv");
    assert_eq!(first.provenance.price, "venue_candle");
    // A tick bar has no interval, so the record's start cannot cut it.
    assert_eq!(first.provenance.completeness, "complete");
    assert_eq!(page.bars.items[1].provenance.source, "live_trades");
}
