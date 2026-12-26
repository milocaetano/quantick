//! The pane's layer reads, on the tab's test pane: what a menu, a header
//! and the plot split ask before they draw.

use quantick_chart::indicator_session::IndicatorSource;
use quantick_chart::indicator_views::{MAX_PANES, PaneSizing};
use quantick_chart::side_columns::candle::LIVE_STRIP_WIDTH_PX;
use quantick_chart::style::ChartStyle;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_layers::ChartLayer;
use quantick_orderflow::ConfigDoor;
use quantick_sources::config::FeedCapabilities;

use crate::pane_stack::TabPane;
use crate::tab::test_support::TestPane;

fn flow_pane() -> TestPane {
    TestPane::flow(1, TICK.of(50), "TESTUSDT".to_owned())
}

/// A feed that prints traded volume but captures no book.
fn prints_only() -> FeedCapabilities {
    FeedCapabilities {
        transport: true,
        traded_volume: true,
        ..FeedCapabilities::none()
    }
}

/// A feed that captures the book and prints traded volume.
fn book_and_prints() -> FeedCapabilities {
    FeedCapabilities {
        book_capture: true,
        ..prints_only()
    }
}

#[test]
fn a_layer_is_blocked_only_by_a_capability_the_feed_lacks() {
    let mut pane = flow_pane();
    // Dots on the candles also wait for a price grid; print bubbles do not.
    let flow = pane.orderflow.as_mut().expect("a flow pane");
    assert!(flow.edit_config(&mut crate::pane_flow::test_support::wear_prints));
    let rows = [
        (
            "heatmap without a book",
            ChartLayer::Heatmap,
            prints_only(),
            true,
        ),
        (
            "heatmap on a book",
            ChartLayer::Heatmap,
            book_and_prints(),
            false,
        ),
        (
            "bubbles without prints",
            ChartLayer::Bubbles,
            FeedCapabilities::none(),
            true,
        ),
        (
            "bubbles on prints",
            ChartLayer::Bubbles,
            prints_only(),
            false,
        ),
        (
            "grid on nothing",
            ChartLayer::Grid,
            FeedCapabilities::none(),
            false,
        ),
    ];
    for (row, layer, feed, blocked) in rows {
        assert_eq!(pane.layer_blocked(layer, feed).is_some(), blocked, "{row}");
    }
}

#[test]
fn a_layer_is_visible_only_while_its_owner_shows_it() {
    let mut pane = flow_pane();
    let style = ChartStyle::default();
    assert!(pane.layer_visible(ChartLayer::Drawings, &style));
    pane.drawings.set_all_hidden(true);
    assert!(
        !pane.layer_visible(ChartLayer::Drawings, &style),
        "the drawings owner hid them, so the layer reads hidden"
    );
}

#[test]
fn the_live_strip_is_reserved_only_beside_the_candles_of_a_feed_that_fills_it() {
    let rows = [
        (
            "prints beside the candles",
            prints_only(),
            false,
            LIVE_STRIP_WIDTH_PX,
        ),
        (
            "a feed with neither book nor prints",
            FeedCapabilities::none(),
            false,
            0.0,
        ),
        ("the tape alone", prints_only(), true, 0.0),
    ];
    for (row, feed, tape_only, width) in rows {
        let mut pane = flow_pane();
        _ = pane.layers.set(ChartLayer::LiveStrip, true);
        let flow = pane.orderflow.as_mut().expect("a flow pane has a tape");
        flow.edit_config(&mut |config| _ = config.live_lane.set_tape_only(tape_only));
        assert_eq!(pane.live_strip_width(feed), width, "{row}");
    }
    let time = TestPane::time(2, 60_000);
    assert_eq!(
        time.live_strip_width(book_and_prints()),
        0.0,
        "a time pane has no tape"
    );
}

#[test]
fn the_tape_alone_shows_the_live_edge_and_keeps_the_parked_view() {
    let mut pane = flow_pane();
    pane.model.viewport.pan_pixels(200.0, 100);
    let parked = pane.model.viewport.right_edge_bar(100);
    assert!(parked < 99.0, "the fixture parks the view in the past");
    let shown = pane.shown_viewport();
    assert!(
        !shown.follows_live(),
        "beside the candles, the stored view shows"
    );
    assert_eq!(shown.right_edge_bar(100), parked);

    let flow = pane.orderflow.as_mut().expect("a flow pane has a tape");
    flow.edit_config(&mut |config| _ = config.live_lane.set_tape_only(true));
    assert!(
        pane.shown_viewport().follows_live(),
        "the tape alone reads live"
    );
    assert_eq!(
        pane.model.viewport.right_edge_bar(100),
        parked,
        "the parked view waits for the candles"
    );
}

#[test]
fn a_sub_pane_asks_no_height_of_the_tape_alone_and_its_own_again_beside_it() {
    let mut pane = flow_pane();
    pane.add_indicator(IndicatorSource::Native {
        id: "native.cvd".to_owned(),
        values: Vec::new(),
    });
    pane.indicator_worker.flush();
    pane.apply_indicator_events();
    let dragged = PaneSizing::Manual(128.0);
    let cvd = pane.indicators.visible_panes_mut().next();
    cvd.expect("a sub-pane").sizing = dragged;
    for (tape_only, asked) in [(false, &[dragged][..]), (true, &[]), (false, &[dragged])] {
        let flow = pane.orderflow.as_mut().expect("a flow pane has a tape");
        flow.edit_config(&mut |config| _ = config.live_lane.set_tape_only(tape_only));
        let mut buffer = [PaneSizing::Auto; MAX_PANES];
        assert_eq!(pane.pane_sizing(&mut buffer), asked, "{tape_only}");
    }
}
