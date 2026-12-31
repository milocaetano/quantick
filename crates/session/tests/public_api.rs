//! The session crate through its public API only: a pane cutting bars from
//! live prints, and a tab switching its market. No private item is reached,
//! so a rename inside the crate does not touch this file.

use quantick_chart::state::ChartState;
use quantick_engine::bar_registry::definitions::TICK;
use quantick_engine::{Side, Trade};
use quantick_session::series::PaneSeries;
use quantick_session::tab_core::{Now, Selection, TabCore};
use quantick_sources::config::ProviderKind;
use quantick_stores::config::{AppConfig, FeedConfig};
use rust_decimal::Decimal;

fn print(id: u64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms: 1_000 + id as i64,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

fn config() -> AppConfig {
    AppConfig {
        default_feed: "binance".to_owned(),
        default_symbol: "BTCUSDT".to_owned(),
        feeds: vec![
            FeedConfig::new("binance", "Binance", ProviderKind::Binance, &["BTCUSDT"]),
            FeedConfig::new(
                "hyperliquid",
                "Hyperliquid",
                ProviderKind::Hyperliquid,
                &["BTC"],
            ),
        ],
        broker: Default::default(),
        metatrader: Default::default(),
        paper: Default::default(),
        deals: Default::default(),
        history: Default::default(),
        heat_profiles: Default::default(),
        declared_market: None,
    }
}

/// Seven prints into a pane cutting 3-trade bars: two bars close, in order,
/// and the seventh print opens the third.
#[test]
fn live_prints_close_tick_bars_in_order_and_leave_one_forming() {
    let mut series = PaneSeries::new(ChartState::new(TICK.of(3)));
    let prints = [
        print(1, 100, 1, Side::Buy),
        print(2, 102, 2, Side::Sell),
        print(3, 101, 1, Side::Buy),
        print(4, 101, 3, Side::Buy),
        print(5, 99, 1, Side::Sell),
        print(6, 100, 2, Side::Sell),
        print(7, 105, 1, Side::Buy),
    ];
    let closed: Vec<_> = prints
        .iter()
        .map(|trade| series.ingest_live(trade).closed)
        .collect();

    assert_eq!(closed[2], 0..1, "the third print closes the first bar");
    assert_eq!(closed[5], 1..2, "the sixth print closes the second bar");
    let quiet = [0, 1, 3, 4, 6];
    assert!(
        quiet.iter().all(|at| closed[*at].is_empty()),
        "no other print closes a bar: {closed:?}"
    );

    let bars = series.state.bars();
    assert_eq!(bars.len(), 2);
    let first = &bars[0];
    assert_eq!(first.open, Decimal::from(100));
    assert_eq!(first.high, Decimal::from(102));
    assert_eq!(first.low, Decimal::from(100));
    assert_eq!(first.close, Decimal::from(101));
    assert_eq!(first.trade_count, 3);
    assert_eq!(first.buy_volume, Decimal::from(2));
    assert_eq!(first.sell_volume, Decimal::from(2));
    assert_eq!(bars[1].open, Decimal::from(101));
    assert_eq!(bars[1].close, Decimal::from(100));

    let forming = series.forming().expect("the seventh print is forming");
    assert_eq!(forming.bar.trade_count, 1);
    assert_eq!(forming.bar.open, Decimal::from(105));
}

/// The same prints give the same bars: the series holds no clock or state
/// beyond what it was fed.
#[test]
fn the_same_prints_give_the_same_bars() {
    let run = || {
        let mut series = PaneSeries::new(ChartState::new(TICK.of(2)));
        for id in 1..=9 {
            series.ingest_live(&print(id, 100 + (id % 3) as i64, 1, Side::Buy));
        }
        series.state.bars().to_vec()
    };
    assert_eq!(run(), run());
    assert_eq!(run().len(), 4);
}

/// A tab opened on one market, pointed at another: the selection asks for the
/// provider to spawn, and committing it moves the chip to the new market. A
/// selection the config does not know snaps back to what is running.
#[test]
fn a_tab_switches_its_market_through_the_selection_and_snaps_back_on_an_unknown_feed() {
    let config = config();
    let now = Now {
        at: std::time::Instant::now(),
        wall_ms: 0,
    };
    let mut tab = TabCore::<u64>::new("binance".to_owned(), "BTCUSDT".to_owned(), now);
    assert_eq!(tab.settle_selection(&config), Selection::Unchanged);

    tab.select("hyperliquid", "BTC");
    assert_eq!(
        tab.settle_selection(&config),
        Selection::Switch(config.feed("hyperliquid").unwrap())
    );
    tab.commit_switch(&config);
    assert_eq!(tab.settle_selection(&config), Selection::Unchanged);
    assert!(
        tab.chip_label().contains("BTC"),
        "chip: {}",
        tab.chip_label()
    );

    tab.select("nowhere", "XYZ");
    assert_eq!(tab.settle_selection(&config), Selection::SnappedBack);
    assert_eq!(tab.settle_selection(&config), Selection::Unchanged);
}
