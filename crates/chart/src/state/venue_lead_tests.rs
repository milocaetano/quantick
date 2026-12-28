use super::*;
use quantick_engine::bar_registry::definitions::{TICK, TIME};
use quantick_engine::time_bucket::DAY_MS;
use quantick_engine::{Side, Trade};
use rust_decimal::Decimal;

const HOUR: i64 = 3_600_000;
/// 06:14:03 on day 9 after the epoch.
const FIRST_PRINT: i64 = 9 * DAY_MS + 6 * HOUR + 14 * 60_000 + 3_000;

fn print(at: i64, price: i64) -> Trade {
    Trade {
        agg_id: u64::try_from(at).unwrap(),
        timestamp_ms: at,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// The venue's 00:00 to 06:13 of day 9.
fn lead() -> Bar {
    Bar {
        open_time: 9 * DAY_MS,
        close_time: FIRST_PRINT - 4_000,
        open: Decimal::from(90),
        high: Decimal::from(130),
        low: Decimal::from(80),
        close: Decimal::from(99),
        buy_volume: Decimal::from(40),
        sell_volume: Decimal::from(60),
        trade_count: 500,
    }
}

fn chart() -> ChartState {
    let mut chart = ChartState::new(TIME.of(DAY_MS));
    chart.ingest_backfill(&[print(FIRST_PRINT, 100), print(FIRST_PRINT + HOUR, 101)]);
    chart
}

/// The forming day opens at 00:00 on the venue's open, and holds the
/// venue's part and the prints' part, each once — and keeps doing so as
/// prints land.
#[test]
fn the_forming_first_bar_carries_the_lead_through_every_print() {
    let mut chart = chart();
    let raw = chart.partial().cloned().unwrap();
    assert!(chart.set_venue_lead(Some(lead()), true));
    let expected = merged(&lead(), &raw);
    assert_eq!(chart.partial(), Some(&expected));
    assert_eq!(chart.partial().unwrap().open_time, 9 * DAY_MS);
    assert_eq!(chart.partial().unwrap().trade_count, 502);
    assert_eq!(chart.venue_lead(), Some(&lead()));
    assert_eq!(chart.first_print_open_ms(), Some(FIRST_PRINT));

    chart.ingest_live(&print(FIRST_PRINT + 2 * HOUR, 140));
    let forming = chart.partial().unwrap();
    assert_eq!(forming.open, Decimal::from(90));
    assert_eq!(forming.high, Decimal::from(140));
    assert_eq!(forming.low, Decimal::from(80));
    assert_eq!(forming.close, Decimal::from(140));
    assert_eq!(forming.trade_count, 503, "nothing counted twice");
    assert!(
        !chart.set_venue_lead(Some(lead()), true),
        "the same lead is no news"
    );
}

/// Once the first day closes, the closed bar keeps the lead and the next
/// day is the prints' alone; a rebuild cuts the same bars again.
#[test]
fn the_closed_first_bar_keeps_the_lead_and_a_rebuild_reapplies_it() {
    let mut chart = chart();
    chart.set_venue_lead(Some(lead()), true);
    chart.ingest_live(&print(10 * DAY_MS + HOUR, 102));
    assert_eq!(chart.bars().len(), 1);
    assert_eq!(chart.bars()[0].open_time, 9 * DAY_MS);
    assert_eq!(chart.bars()[0].trade_count, 502);
    assert_eq!(chart.partial().unwrap().trade_count, 1, "day 10 is its own");
    assert_eq!(chart.venue_lead(), Some(&lead()));

    let shown = chart.bars().to_vec();
    chart.rebuild_bars();
    assert_eq!(chart.bars(), shown.as_slice(), "deterministic");

    // A new lead replaces the old one rather than piling onto it.
    let shorter = Bar {
        close_time: 9 * DAY_MS + HOUR,
        trade_count: 10,
        ..lead()
    };
    chart.set_venue_lead(Some(shorter), true);
    assert_eq!(chart.bars()[0].trade_count, 12);
    chart.set_venue_lead(None, true);
    assert_eq!(
        chart.bars()[0].open_time,
        FIRST_PRINT,
        "the prints' own bar"
    );
    assert_eq!(chart.bars()[0].trade_count, 2);
    assert_eq!(chart.venue_lead(), None);
}

/// A lead of another bucket, or one reaching the first print, is not
/// merged — the first bar moved, or the lead would count prints twice.
#[test]
fn a_lead_that_does_not_fit_the_first_bar_is_left_out() {
    let mut chart = chart();
    let raw = chart.partial().cloned();
    let yesterday = Bar {
        open_time: 8 * DAY_MS,
        close_time: 8 * DAY_MS + HOUR,
        ..lead()
    };
    chart.set_venue_lead(Some(yesterday), true);
    assert_eq!(chart.partial().cloned(), raw);
    assert_eq!(chart.venue_lead(), None);
    let overlapping = Bar {
        close_time: FIRST_PRINT,
        ..lead()
    };
    chart.set_venue_lead(Some(overlapping), true);
    assert_eq!(chart.partial().cloned(), raw);

    // Older prints move the first bar back a day: the lead cut for the
    // old one no longer fits, and the prints' own answer stands.
    chart.set_venue_lead(Some(lead()), true);
    chart.prepend_history(&[print(8 * DAY_MS + HOUR, 95)]);
    assert_eq!(chart.bars()[0].open_time, 8 * DAY_MS + HOUR);
    assert_eq!(chart.venue_lead(), None);
    assert_eq!(chart.partial().unwrap().open_time, FIRST_PRINT);
}

/// The forming day misses 00:00 to the first print until a lead reaching
/// that print is merged; one that stops short, or none, leaves it
/// partial, and so does a lead from another bucket that cannot be merged.
#[test]
fn the_seam_bar_is_partial_unless_a_merged_lead_reaches_its_first_print() {
    let mut chart = chart();
    assert!(
        chart.seam_bar_partial(),
        "the prints' own day opens at 06:14"
    );
    chart.set_venue_lead(Some(lead()), false);
    assert!(chart.seam_bar_partial(), "a lead short of the first print");
    assert!(chart.set_venue_lead(Some(lead()), true), "news: now whole");
    assert!(!chart.seam_bar_partial());
    let yesterday = Bar {
        open_time: 8 * DAY_MS,
        close_time: 8 * DAY_MS + HOUR,
        ..lead()
    };
    chart.set_venue_lead(Some(yesterday), true);
    assert!(chart.seam_bar_partial(), "a lead that is not merged");
    chart.set_venue_lead(None, true);
    assert!(
        !chart.seam_bar_partial(),
        "nothing missing, nothing to merge"
    );
    let mut on_the_hour = ChartState::new(TIME.of(HOUR));
    on_the_hour.ingest_backfill(&[print(9 * DAY_MS + 6 * HOUR, 100)]);
    assert!(
        !on_the_hour.seam_bar_partial(),
        "a bucket opening on a print"
    );
    let mut ticks = ChartState::new(TICK.of(10));
    ticks.ingest_backfill(&[print(FIRST_PRINT, 100)]);
    assert!(!ticks.seam_bar_partial(), "no bucket at all");
}

/// A tick chart has no bucket to lead into; a new spec drops the lead.
#[test]
fn only_a_time_chart_takes_a_lead_and_a_new_spec_drops_it() {
    let mut ticks = ChartState::new(TICK.of(10));
    ticks.ingest_backfill(&[print(FIRST_PRINT, 100)]);
    ticks.set_venue_lead(Some(lead()), true);
    assert_eq!(ticks.venue_lead(), None);
    assert_eq!(ticks.partial().unwrap().trade_count, 1);

    let mut chart = chart();
    chart.set_venue_lead(Some(lead()), true);
    chart.set_spec(TIME.of(2 * DAY_MS));
    assert_eq!(chart.venue_lead(), None);
    assert_eq!(chart.partial().unwrap().open_time, FIRST_PRINT);
}
