#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The chart reads over a session tab on the test shell: the framing the
//! window publishes through `TabPane`, the rest off the pane's own core.

use std::collections::BTreeMap;

use quantick_chart::geometry::PixelRect;
use quantick_control_wire::chart::BarStateDto;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_layers::ChartLayer;
use quantick_session::pane_stack::DrawnChart;
use quantick_session::tab::Tab;
use quantick_session::tab::test_support::{FakePort, TestTab, test_config, trade};
use quantick_session::tab_core::Now;
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::footprint_config::{FootprintConfig, FootprintStyle};
use quantick_stores::pane_setting::PaneSettingValue;

use super::{PaneRead, bar_snapshot, tab_provenance, viewport_snapshot};
use crate::chart::ChartPaneSource;

/// A tab on `binance`/`TESTUSDT` showing 50-tick bars.
fn tab() -> TestTab {
    let now = Now {
        at: std::time::Instant::now(),
        wall_ms: 0,
    };
    let dir = crate::scratch::thread_dir("chart-tab-pane");
    let (feed, symbol, port) = ("binance".into(), "TESTUSDT".into(), FakePort::default());
    Tab::new(0, feed, symbol, TICK.of(50), port, dir, now)
}

/// The tab with `count` prints backfilled and drained.
fn tab_with_prints(count: u64) -> TestTab {
    let mut tab = tab();
    let trades = (1..=count).map(trade).collect();
    tab.port.events.push_back(FeedEvent::Backfilled(trades));
    tab.drain_feed(0);
    tab
}

#[test]
fn a_manual_price_range_is_reported_before_the_first_automatic_fit() {
    let mut tab = tab();
    let pane = &mut tab.flow_pane;
    assert!(
        pane.price_view_mut(quantick_orderflow::LaneSide::Trail)
            .set_manual_range(90.0, 110.0)
    );
    let snapshot = viewport_snapshot(pane);
    assert!(!snapshot.price_auto_fit);
    let range = snapshot
        .price_range
        .expect("manual framing exists before the first print");
    assert_eq!((range.low.as_str(), range.high.as_str()), ("90", "110"));
}

/// The fitted range is read on its own: a pane whose chart is not laid out
/// still reports it, and says its geometry is unavailable.
#[test]
fn the_auto_fit_is_read_without_a_drawn_chart() {
    let mut tab = tab();
    let pane = &mut tab.flow_pane;
    let empty = viewport_snapshot(pane);
    assert!(!empty.geometry_available && empty.price_range.is_none());
    assert_eq!(empty.visible_end_slot_exclusive.0, 0);
    pane.fitted(95.5, 101.5);
    let snapshot = viewport_snapshot(pane);
    assert!(!snapshot.geometry_available);
    assert!(snapshot.chart_width_px.is_none());
    assert!(snapshot.price_auto_fit);
    let range = snapshot.price_range.expect("the auto fit");
    assert_eq!((range.low.as_str(), range.high.as_str()), ("95.5", "101.5"));
}

/// The read follows the pane's own axis, open until it is closed.
#[test]
fn the_price_axis_reads_open_until_it_is_closed() {
    let mut tab = tab();
    let pane = &mut tab.flow_pane;
    assert_eq!(viewport_snapshot(pane).price_axis_open, Some(true));
    assert!(
        pane.price_view_mut(quantick_orderflow::LaneSide::Trail)
            .set_axis_open(false)
    );
    assert_eq!(viewport_snapshot(pane).price_axis_open, Some(false));
}

/// The settings follow the pane's own state: its axis, and its footprint style
/// over the window's.
#[test]
fn the_settings_read_the_panes_own_axis_and_footprint_over_the_windows() {
    let (mut tab, config) = (tab(), test_config());
    let window = FootprintConfig {
        style: FootprintStyle::Split,
        ..FootprintConfig::default()
    };
    let read = |tab: &TestTab| {
        let pane = &tab.flow_pane;
        let settings = PaneRead {
            tab,
            pane,
            config: &config,
        }
        .settings(Some(&window))
        .expect("a session pane keeps settings");
        (
            settings["price_axis"].clone(),
            settings["footprint_style"].clone(),
        )
    };
    let word = |word: &str| PaneSettingValue::Picked(word.to_owned());
    assert_eq!(read(&tab), (PaneSettingValue::On(true), word("split")));
    let pane = &mut tab.flow_pane;
    assert!(
        pane.price_view_mut(quantick_orderflow::LaneSide::Trail)
            .set_axis_open(false)
    );
    let footprint = &mut pane.presentation.footprint.config;
    footprint.pin_style(FootprintStyle::Ladder, &window);
    assert_eq!(read(&tab), (PaneSettingValue::On(false), word("ladder")));
}

/// The chart's width runs to where the candles end, else to its right edge.
#[test]
fn the_drawn_chart_is_as_wide_as_its_candles() {
    let mut tab = tab();
    let pane = &mut tab.flow_pane;
    let area = PixelRect {
        left: 40.0,
        right: 640.0,
        top: 0.0,
        bottom: 400.0,
    };
    for (candles_right, width) in [(None, "600"), (Some(520.0), "480"), (Some(10.0), "0")] {
        pane.chart_drawn_at(DrawnChart {
            area,
            candles_right,
        });
        let snapshot = viewport_snapshot(pane);
        assert!(snapshot.geometry_available);
        let read = snapshot.chart_width_px.expect("a drawn chart's width");
        assert_eq!(read.as_str(), width, "{candles_right:?}");
    }
}

/// Hiding the candles behind the tape: the read follows the live edge the
/// frame shows, while the stored view waits where the trader left it.
#[test]
fn a_tape_only_pane_reads_the_live_edge_while_the_stored_view_waits() {
    let mut tab = tab_with_prints(500);
    let pane = &mut tab.flow_pane;
    let total = pane.slots();
    pane.model.viewport.pan_pixels(400.0, total);
    assert!(!viewport_snapshot(pane).follows_live, "panned back");
    let states = BTreeMap::from([(ChartLayer::TapeChart, true), (ChartLayer::TapeOnly, true)]);
    quantick_layers::apply_states(&mut pane.layer_write(), &states);
    assert!(pane.tape_modes().0, "the tape shows alone");
    let snapshot = viewport_snapshot(pane);
    assert!(snapshot.follows_live, "the frame reads live");
    assert!(!pane.model.viewport.follows_live(), "the view waits");
    assert!(snapshot.tape.is_some(), "the native tape's frame");
}

/// A bar's provenance is the tab's market data's, in the feed scope's words.
#[test]
fn a_bar_carries_the_provenance_the_feed_scope_reports() {
    let tab = tab_with_prints(120);
    let config = test_config();
    let feed = tab_provenance(&tab, &config);
    assert_eq!(feed.price, "venue_or_broker_trade");
    let pane = &tab.flow_pane;
    let bar = &pane.series.state.bars()[1];
    let snapshot = bar_snapshot(&tab, pane, 1, bar, BarStateDto::Closed, &config);
    let read = snapshot.provenance;
    assert_eq!(
        (read.price, read.volume, read.aggressor_side),
        (feed.price, feed.volume, feed.aggressor_side)
    );
    assert_eq!(read.completeness, "complete");
}
