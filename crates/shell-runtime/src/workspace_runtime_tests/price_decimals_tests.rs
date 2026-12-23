//! A tab's price axes against its chip: both write one price one way.

use quantick_chart::price_tag::price_text;
use quantick_engine::{Side, Trade};
use quantick_orderflow::LaneSide;
use quantick_sources::feed_event::FeedEvent;
use quantick_stores::config::WidgetSetup;

use super::*;
use crate::tab_chips::tab_face;

/// The tick the config declares, the decimals the venue says, whether the
/// print came live, and the text the chip and every axis write.
type Row = (Option<&'static str>, Option<u32>, bool, &'static str);

#[test]
fn every_price_axis_of_a_tab_writes_the_price_its_chip_shows() {
    let dir = ScratchDir::new("price-decimals");
    let rows: [Row; 4] = [
        (Some("5"), Some(2), true, "46953"),
        (None, Some(3), true, "46953.430"),
        (None, None, true, "46953.43"),
        (None, None, false, "46953.43"),
    ];
    for row @ (tick, venue, live, expected) in rows {
        let mut config = test_config();
        if let Some(tick) = tick {
            let setup = WidgetSetup {
                tick: Some(tick.to_owned()),
                ..WidgetSetup::default()
            };
            (config.feeds[0].symbol_widgets).insert("TESTUSDT".to_owned(), setup);
        }
        let print = Trade {
            agg_id: 1,
            timestamp_ms: 1_000,
            price: "46953.43000000".parse().expect("a price"),
            quantity: 1.into(),
            side: Side::Buy,
        };
        let mut tab = tab_in(&dir, "tab", 10);
        let events = &mut tab.port.events;
        events.extend(venue.map(FeedEvent::PriceDecimals));
        events.push_back(if live {
            FeedEvent::LiveBatch(vec![print])
        } else {
            FeedEvent::Backfilled(vec![print])
        });
        tab.drain_feed(0);
        // The second context pane is built by the call that tells the axes,
        // so its first frame already reads right.
        tab.time_panes.pop();
        let (style, mut ids) = (Default::default(), PaneIdAllocator::new());
        tab.apply_pending_layout(0, &config, &style, &mut ids);
        assert_eq!(tab.time_panes.len(), 2, "{row:?}: the pane is rebuilt");

        let (_, quote) = tab_face(&tab, &config);
        assert_eq!(quote.price.as_deref(), Some(expected), "{row:?}: the chip");
        for pane in tab.panes_mut() {
            for side in [LaneSide::Trail, LaneSide::Tape] {
                let view = pane.price_view_of(side);
                let decimals = view.scale((0.0, 1.0), 0.0, 100.0).decimals();
                let axis = price_text(46953.43, decimals);
                assert_eq!(axis, expected, "{row:?}: an axis");
            }
        }
    }
}
