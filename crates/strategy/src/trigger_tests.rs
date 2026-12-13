use super::*;
use core::str::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

/// A bar with explicit wicks, for fixtures whose whole range is
/// smaller than the point `bar` pads by.
fn tight(open: &str, close: &str, high: &str, low: &str) -> Bar {
    Bar {
        open_time: 0,
        close_time: 0,
        open: dec(open),
        high: dec(high),
        low: dec(low),
        close: dec(close),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn bar(open: &str, close: &str) -> Bar {
    let open = dec(open);
    let close = dec(close);
    Bar {
        open_time: 0,
        close_time: 0,
        open,
        high: open.max(close) + Decimal::ONE,
        low: open.min(close) - Decimal::ONE,
        close,
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

/// Judge `bar` with no history: the force ruler reads none.
fn judge(trigger: &mut ForceTrigger, bar: &Bar) -> Option<Signal> {
    trigger.on_closed_bar(&TriggerContext::new(bar, &[]))
}

#[test]
fn closed_bars_keep_the_newest_bound_oldest_first() {
    let mut closed = ClosedBars::default();
    let (a, b, c) = (bar("1", "2"), bar("2", "3"), bar("3", "4"));
    closed.record(&a, 2);
    closed.record(&b, 2);
    closed.record(&c, 2);
    let judged = bar("4", "5");
    let cx = closed.context(&judged);
    assert_eq!(cx.history, [b, c.clone()]);
    assert_eq!(cx.bar, &judged);
    closed.record(&c, 0);
    assert!(
        closed.context(&judged).history.is_empty(),
        "bound 0 keeps nothing"
    );
}

#[test]
fn force_trigger_reads_no_history() {
    assert_eq!(
        ForceTrigger::new(ForceParams::default_band()).history_bars(),
        0
    );
}

#[test]
fn fires_only_on_force_and_reports_the_bars_facts() {
    let mut trigger = ForceTrigger::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: Decimal::ZERO,
    });
    assert_eq!(judge(&mut trigger, &bar("100", "101")), None);
    assert_eq!(judge(&mut trigger, &bar("101", "102")), None);
    let signal = judge(&mut trigger, &bar("102", "106")).expect("body 4 over average 2 is force");
    assert_eq!(signal.side, Side::Buy);
    assert_eq!(signal.reference, dec("106"));
    // Range: high 107, low 101.
    assert_eq!(signal.projection, dec("6"));
    assert_eq!(trigger.status(), "force 2×");
}

#[test]
fn status_narrates_the_non_firing_states() {
    let mut trigger = ForceTrigger::new(ForceParams {
        window: 2,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: Decimal::ZERO,
    });
    assert_eq!(trigger.status(), "waiting for bars 0/2");
    judge(&mut trigger, &bar("100", "101"));
    assert_eq!(trigger.status(), "warmup 1/2");
    judge(&mut trigger, &bar("100", "101"));
    assert_eq!(trigger.status(), "quiet 1×");
}

/// The one user-visible sentence this change rewrote, pinned.
///
/// The arm went from naming the body to naming the candle, and gained a
/// `normalize()` whose whole justification is how the number reads on
/// instruments of different scale. Neither half was asserted anywhere,
/// so a regression to `round_dp(2)` — which prints `candle 0.00` on a
/// market whose entire range is thousandths — would have shipped green.
#[test]
fn the_under_floor_line_names_the_candle_and_reads_at_any_scale() {
    // Whole numbers: no trailing noise, and the candle, not the body.
    let mut trigger = ForceTrigger::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("1000"),
    });
    judge(&mut trigger, &bar("100", "110"));
    judge(&mut trigger, &bar("110", "120"));
    judge(&mut trigger, &bar("120", "140"));
    assert_eq!(
        trigger.status(),
        "1.50× in band · candle 22 under floor",
        "the candle is what the floor measured, and 22 is not 22.00000000"
    );

    // A market whose whole range is thousandths still gets a number it
    // can act on, which rounding to two places would have erased.
    let mut trigger = ForceTrigger::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("1"),
    });
    // The span has to be one that `round_dp(2)` would actually erase,
    // or the assertion cannot fail for the regression it names: a range
    // of 0.022 rounds to 0.02 and reads fine, which is why an earlier
    // version of this test proved nothing.
    judge(&mut trigger, &tight("0.1000", "0.1010", "0.1011", "0.0999"));
    judge(&mut trigger, &tight("0.1010", "0.1020", "0.1021", "0.1009"));
    judge(&mut trigger, &tight("0.1020", "0.1040", "0.1041", "0.1019"));
    assert_eq!(
        trigger.status(),
        "1.50× in band · candle 0.0022 under floor",
        "a span of 0.0022 survives whole; `round_dp(2)` would print 0.00"
    );
}
