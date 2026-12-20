//! The liquidity history read through the view's config: a display toggle
//! never changes what the history keeps or when its clock moves.

use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;
use std::str::FromStr as _;

use crate::{HeatmapConfig, LiquidityHistory};

fn dec(value: &str) -> Decimal {
    Decimal::from_str(value).unwrap()
}

fn enabled_config() -> HeatmapConfig {
    HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::ONE,
        ..HeatmapConfig::default()
    }
}

fn trade(id: u64, timestamp_ms: i64, side: Side) -> Trade {
    Trade {
        agg_id: id,
        timestamp_ms,
        price: dec("101"),
        quantity: dec("2"),
        side,
    }
}

#[test]
fn visual_aggression_toggle_preserves_bounded_factual_history() {
    let mut history = LiquidityHistory::new(enabled_config());
    history.record_aggression(&trade(1, 100, Side::Buy));
    history.record_aggression(&trade(2, 101, Side::Buy));
    assert_eq!(history.aggressions().count(), 2);

    let config = HeatmapConfig {
        show_aggressions: false,
        max_aggressions: 1,
        ..history.config().clone()
    };
    history.update_config(config).unwrap();
    assert_eq!(history.aggressions().count(), 1);
    assert_eq!(history.aggressions().next().unwrap().agg_id, 2);
    history.record_aggression(&trade(3, 102, Side::Sell));
    assert_eq!(history.aggressions().count(), 1);
    assert_eq!(history.aggressions().next().unwrap().agg_id, 3);
}

/// A feed that streams prints and no book still knows what time it is.
///
/// The chart's live edge — the instant the tape's right edge stands for —
/// used to be read off `latest_book_ms`, and only a depth snapshot or
/// delta ever writes that. MetaTrader without market depth and every
/// recorded replay therefore reported no live edge, so they had no tape at
/// all: the chip said "on" and the canvas stayed empty. The tape is drawn
/// from prints, so prints are what anchor it.
#[test]
fn a_print_moves_the_clock_with_no_book_at_all() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: false,
        show_aggressions: true,
        ..HeatmapConfig::default()
    });
    assert_eq!(history.latest_ms(), None, "nothing has arrived yet");

    history.record_aggression(&Trade {
        agg_id: 1,
        timestamp_ms: 1_700,
        price: Decimal::from(100),
        quantity: Decimal::from(3),
        side: Side::Buy,
    });
    assert_eq!(
        history.latest_book_ms(),
        None,
        "no book was captured, and none is claimed"
    );
    assert_eq!(
        history.latest_print_ms(),
        Some(1_700),
        "the tape has its own clock"
    );
    assert_eq!(
        history.latest_ms(),
        Some(1_700),
        "and the chart's now comes from whichever stream is running"
    );

    // An older print never rewinds the edge.
    history.record_aggression(&Trade {
        agg_id: 2,
        timestamp_ms: 1_200,
        price: Decimal::from(100),
        quantity: Decimal::from(1),
        side: Side::Sell,
    });
    assert_eq!(
        history.latest_ms(),
        Some(1_700),
        "the edge only moves forward"
    );
}
