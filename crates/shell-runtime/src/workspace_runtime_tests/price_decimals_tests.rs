//! A tab's price axes against its chip: both write one price one way, and
//! the chip writes none while the venue states a newer one.

use quantick_chart::price_tag::price_text;
use quantick_engine::{Bar, Side, Trade};
use quantick_orderflow::LaneSide;
use quantick_sources::feed_event::FeedEvent;
use quantick_sources::ohlcv::{OHLCV_BASE_INTERVAL_MS, OhlcvSlice};
use quantick_stores::config::WidgetSetup;

use super::*;
use crate::tab_chips::tab_face;

fn prints(prices: &[&str]) -> Vec<Trade> {
    let print = |(id, price): (u64, &&str)| Trade {
        agg_id: id,
        timestamp_ms: id as i64 * 1_000,
        price: price.parse().expect("a price"),
        quantity: 1.into(),
        side: Side::Buy,
    };
    (1..).zip(prices).map(print).collect()
}

/// The name, the tick the config declares, what the feed sent, the newest
/// price, and the text every axis writes it in: the chip's too, once a print
/// gives it one.
type Row = (
    &'static str,
    Option<&'static str>,
    Vec<FeedEvent>,
    f64,
    &'static str,
);

#[test]
fn every_price_axis_of_a_tab_writes_the_price_its_chip_shows() {
    let dir = ScratchDir::new("price-decimals");
    let live = || FeedEvent::LiveBatch(prints(&["46953.43000000"]));
    let candles = FeedEvent::OhlcvHistory {
        interval_ms: OHLCV_BASE_INTERVAL_MS,
        bars: vec![Bar {
            open_time: 0,
            close_time: OHLCV_BASE_INTERVAL_MS - 1,
            ..Bar::opened_by(&prints(&["34.8"])[0])
        }],
        slice: OhlcvSlice::Last { complete: true },
    };
    let rows: [Row; 5] = [
        (
            "configured tick",
            Some("5"),
            vec![FeedEvent::PriceDecimals(2), live()],
            46953.43,
            "46953",
        ),
        (
            "venue decimals",
            None,
            vec![FeedEvent::PriceDecimals(3), live()],
            46953.43,
            "46953.430",
        ),
        ("live print", None, vec![live()], 46953.43, "46953.43"),
        (
            "backfill ending in zero",
            None,
            vec![FeedEvent::Backfilled(prints(&["5400.5", "5400.0"]))],
            5400.0,
            "5400.0",
        ),
        ("candles only", None, vec![candles], 35.2, "35.2"),
    ];
    for (row, tick, events, newest, expected) in rows {
        let mut config = test_config();
        let setup = WidgetSetup {
            tick: tick.map(str::to_owned),
            ..WidgetSetup::default()
        };
        (config.feeds[0].symbol_widgets).insert("TESTUSDT".to_owned(), setup);
        let mut tab = tab_in(&dir, "tab", 10);
        tab.port.events.extend(events);
        tab.drain_feed(0);
        // The second context pane is built by the call that tells the axes,
        // so its first frame already reads right.
        tab.time_panes.pop();
        let (style, mut ids) = (Default::default(), PaneIdAllocator::new());
        tab.apply_pending_layout(0, &config, &style, &mut ids);
        assert_eq!(tab.time_panes.len(), 2, "{row}: the pane is rebuilt");

        let printed = !tab.flow_pane.series.state.trades().is_empty();
        let (_, quote) = tab_face(&tab, &config);
        let chip = printed.then_some(expected);
        assert_eq!(quote.price.as_deref(), chip, "{row}: the chip");
        for pane in tab.panes_mut() {
            for side in [LaneSide::Trail, LaneSide::Tape] {
                let view = pane.price_view_of(side);
                let decimals = view.scale((0.0, 1.0), 0.0, 100.0).decimals();
                assert_eq!(price_text(newest, decimals), expected, "{row}: an axis");
            }
        }
    }
}

/// A tape that stopped early shows neither its old print as the current price
/// nor a day's change, whatever close the venue's reference has rolled to; the
/// first live print brings the price back.
#[test]
fn a_chip_shows_no_price_while_the_venue_states_a_newer_one() {
    use quantick_sources::day_reference::{DayReference, UTC_DAY_MS};
    let dir = ScratchDir::new("early-tape");
    let config = test_config();
    for prev_close in ["168000", "169818"] {
        let mut tab = tab_in(&dir, prev_close, 10);
        let close = prev_close.parse().expect("a price");
        let day = DayReference::previous_settlement(close, 0, UTC_DAY_MS);
        let mut shown = |event| {
            tab.port.events.push_back(event);
            tab.drain_feed(0);
            let (_, quote) = tab_face(&tab, &config);
            (quote.price, quote.change.is_some())
        };
        shown(FeedEvent::DayReference(Some(day)));
        let old = (Some("168120".to_owned()), true);
        assert_eq!(shown(FeedEvent::Backfilled(prints(&["168120"]))), old);
        let last = FeedEvent::VenueLast {
            price: "169820".parse().expect("a price"),
            at_ms: 60_000,
        };
        assert_eq!(shown(last), (None, false), "{prev_close}: the tape is old");
        let mut live = prints(&["168120", "169825"]);
        let live = FeedEvent::LiveBatch(live.split_off(1));
        let new = (Some("169825".to_owned()), true);
        assert_eq!(shown(live), new, "{prev_close}: live again");
    }
}
