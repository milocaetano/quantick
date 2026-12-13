use super::*;
use core::str::FromStr;

fn dec(s: &str) -> Decimal {
    Decimal::from_str(s).unwrap()
}

/// A closed bar with the given open/close (and a high/low wrapping them
/// by one point either side, so range = |body| + 2).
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

/// A bar whose shadows reach past its body, so a fixture can separate
/// the body the ratio band reads from the candle the floor measures.
fn wicked(open: &str, close: &str, high: &str, low: &str) -> Bar {
    // A real bar satisfies `low <= open, close <= high`. Two fixtures on
    // this branch did not — a close *under* the low — and they were
    // carrying the diagnosis the whole mission turned on, asserting a
    // range the geometry could never have produced. Nothing in the engine
    // rejects such a bar, so the guard belongs where the fixture is
    // written.
    let (o, c, h, l) = (dec(open), dec(close), dec(high), dec(low));
    assert!(
        l <= o && o <= h && l <= c && c <= h,
        "not a bar a tape can print: open {o}, close {c} outside {l}..{h}"
    );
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

fn window(len: usize, min: &str, max: &str) -> ForceWindow {
    ForceWindow::new(ForceParams {
        window: len,
        min_factor: dec(min),
        max_factor: dec(max),
        min_range: Decimal::ZERO,
    })
}

#[test]
fn warmup_until_the_window_is_full() {
    let mut w = window(3, "1.5", "2.5");
    assert_eq!(
        w.classify(&bar("100", "101")),
        BarVerdict::Warmup { seen: 1, window: 3 }
    );
    assert_eq!(
        w.classify(&bar("101", "102")),
        BarVerdict::Warmup { seen: 2, window: 3 }
    );
    // Third bar: window full, verdict is real (ratio 1 → quiet).
    assert_eq!(
        w.classify(&bar("102", "103")),
        BarVerdict::Quiet {
            ratio: Decimal::ONE
        }
    );
}

#[test]
fn the_judged_bar_is_inside_its_own_average_like_ta_sma() {
    // Bodies 1, 1, then 4: average = (1 + 1 + 4) / 3 = 2, ratio = 2.
    // Were the judged bar excluded (average 1), the ratio would be 4 and
    // the verdict exhaustion — this pins the ta.sma semantics.
    let mut w = window(3, "1.5", "2.5");
    w.classify(&bar("100", "101"));
    w.classify(&bar("101", "102"));
    match w.classify(&bar("102", "106")) {
        BarVerdict::Force(force) => {
            assert_eq!(force.ratio, dec("2"));
            assert_eq!(force.side, Side::Buy);
            assert_eq!(force.body, dec("4"));
            assert_eq!(force.range, dec("6"));
        }
        other => panic!("expected force, got {other:?}"),
    }
}

#[test]
fn the_band_is_closed_and_above_it_is_exhaustion() {
    // Bodies 1, 1, 1, then 9 over window 4: sum 12, average 3, ratio 3.
    let mut w = window(4, "1.5", "2.5");
    for _ in 0..3 {
        w.classify(&bar("100", "101"));
    }
    match w.classify(&bar("100", "91")) {
        BarVerdict::Exhaustion { side, ratio } => {
            assert_eq!(side, Side::Sell);
            assert_eq!(ratio, dec("3"));
        }
        other => panic!("expected exhaustion, got {other:?}"),
    }
}

#[test]
fn exactly_the_band_edges_count_as_force() {
    // Bodies 2, 2, 2, X with window 4. For ratio r: X = 6r / (4 - r).
    // r = 1.5 → X = 3.6; r = 2.5 → X = 10.
    let mut w = window(4, "1.5", "2.5");
    for _ in 0..3 {
        w.classify(&bar("100", "102"));
    }
    match w.classify(&bar("100", "103.6")) {
        BarVerdict::Force(force) => assert_eq!(force.ratio, dec("1.5")),
        other => panic!("expected force at the lower edge, got {other:?}"),
    }

    let mut w = window(4, "1.5", "2.5");
    for _ in 0..3 {
        w.classify(&bar("100", "102"));
    }
    match w.classify(&bar("100", "110")) {
        BarVerdict::Force(force) => assert_eq!(force.ratio, dec("2.5")),
        other => panic!("expected force at the upper edge, got {other:?}"),
    }
}

#[test]
fn a_doji_has_no_side_and_an_all_doji_window_has_no_average() {
    let mut w = window(2, "1.5", "2.5");
    w.classify(&bar("100", "101"));
    assert_eq!(w.classify(&bar("100", "100")), BarVerdict::NoSide);

    let mut w = window(2, "1.5", "2.5");
    w.classify(&bar("100", "100"));
    assert_eq!(w.classify(&bar("100", "100")), BarVerdict::FlatAverage);
}

#[test]
fn the_window_slides_and_evicts_old_bodies() {
    // Window 2: bodies 8, 2 → avg 5; then 2, 3 → avg 2.5, ratio 1.2.
    let mut w = window(2, "1.1", "2.5");
    w.classify(&bar("100", "108"));
    w.classify(&bar("100", "102"));
    match w.classify(&bar("100", "103")) {
        BarVerdict::Force(force) => assert_eq!(force.ratio, dec("1.2")),
        other => panic!("expected force after eviction, got {other:?}"),
    }
}

/// The absolute floor: a ratio without a size is not an elephant. (The
/// 247/1,355 figures below were measured against the *body* floor this
/// gate replaced; see [`ForceParams::min_range`].) In
/// congestion the average body shrinks and modest bars clear the
/// relative band — measured on a real WINV26 session, the bare band
/// marked 247 of 1,355 volume bars as force; this gate is what turns
/// the ruler back into "elephant".
#[test]
fn the_candle_floor_holds_quiet_what_the_band_alone_would_call_force() {
    let mut gated = ForceWindow::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    });
    // Bodies 30, 30, then 60: ratio 1.5 — band says force, floor says
    // no, and the verdict names the floor rather than calling it quiet.
    gated.classify(&bar("100", "130"));
    gated.classify(&bar("130", "160"));
    assert_eq!(
        gated.classify(&bar("160", "220")),
        BarVerdict::UnderFloor {
            ratio: dec("1.5"),
            range: dec("62"),
        },
        "a 62-point candle is not an elephant under a 100-point floor"
    );

    // Bodies 100, 100, then 200: ratio 1.5 and body 200 — both gates pass.
    let mut gated = ForceWindow::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    });
    gated.classify(&bar("1000", "1100"));
    gated.classify(&bar("1100", "1200"));
    match gated.classify(&bar("1200", "1400")) {
        BarVerdict::Force(force) => {
            assert_eq!(force.body, dec("200"));
            assert_eq!(force.ratio, dec("1.5"));
        }
        other => panic!("a 200-point body at 1.5x is force, got {other:?}"),
    }
}

#[test]
fn swapped_band_edges_behave_like_the_scripts_min_max() {
    let mut swapped = window(3, "2.5", "1.5");
    let mut straight = window(3, "1.5", "2.5");
    for b in [bar("100", "101"), bar("101", "102"), bar("102", "106")] {
        assert_eq!(swapped.classify(&b), straight.classify(&b));
    }
}

/// One ruler, two ways of asking it. Weighing a bar must give the
/// verdict folding it in would give — through the warmup, across the
/// eviction boundary, and on every verdict the band can return —
/// because the alarm reads the forming bar through `weigh` and the
/// strategy reads the closed one through `classify`. A trader must
/// never hear an alarm the bar's own close then denies for a reason
/// no chart shows.
#[test]
fn weighing_a_bar_answers_exactly_what_folding_it_in_would() {
    // Bodies 1, 1, 4, 1, 1, 20 (exhaustion), 0 (doji), 2: a walk
    // through warmup, force, quiet, exhaustion, no-side, and well past
    // the point the window starts evicting.
    let tape = [
        bar("100", "101"),
        bar("101", "102"),
        bar("102", "106"),
        bar("106", "107"),
        bar("107", "108"),
        bar("108", "128"),
        bar("128", "128"),
        bar("128", "130"),
    ];
    let mut window = window(3, "1.5", "2.5");
    for (index, bar) in tape.iter().enumerate() {
        let weighed = window.weigh(bar);
        // Weighing twice must also be idempotent: nothing was folded.
        assert_eq!(weighed, window.weigh(bar), "weigh mutated the ruler");
        assert_eq!(
            weighed,
            window.classify(bar),
            "the two readings of bar {index} disagree"
        );
    }
}

/// The trader's own rule, and the bar it was written for: the floor
/// measures the **candle**, not the body.
///
/// A 95-point body sitting inside the band, on a candle reaching 140.
/// Under the old body floor of 100 this was `UnderFloor` and no order
/// was placed — the setup the trader watched go by at the top of a sell
/// zone. The candle is plainly an elephant; the body alone was what
/// could not see it.
#[test]
fn the_floor_measures_the_whole_candle_not_the_body() {
    let mut gated = ForceWindow::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    });
    // Two 30-point bodies warm the window, so the average is 30 until
    // the judged bar folds itself in.
    gated.classify(&bar("100", "130"));
    gated.classify(&bar("130", "160"));
    // Body 95 (ratio ~1.84, inside the band) on a 140-point candle.
    match gated.classify(&wicked("200", "105", "210", "70")) {
        BarVerdict::Force(force) => {
            assert_eq!(force.body, dec("95"), "the body the band judged");
            assert_eq!(force.range, dec("140"), "the candle the floor cleared");
            assert_eq!(force.side, Side::Sell, "close under open is a push down");
        }
        other => panic!(
            "a 95-point body on a 140-point candle clears a 100-point candle floor, got {other:?}"
        ),
    }
}

/// The exposure the candle floor takes on, written down as a test so it
/// is a known position rather than a surprise.
///
/// A bar that reaches far and closes nowhere clears the *floor* on reach
/// alone, where a body floor refused it. What still has to admit it is
/// the ratio band — and a doji's body makes a small ratio, so the two
/// gates in series stay narrower than this one read by itself. This test
/// is what would fail first if that second gate were ever loosened.
#[test]
fn a_wick_dominated_candle_clears_the_floor_and_the_band_still_refuses_it() {
    let mut gated = ForceWindow::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    });
    gated.classify(&bar("100", "130"));
    gated.classify(&bar("130", "160"));
    // Body 5 on a 200-point candle: the floor sees an elephant, the
    // band sees the doji it is.
    match gated.classify(&wicked("160", "165", "300", "100")) {
        BarVerdict::Quiet { ratio } => assert!(
            ratio < dec("1.5"),
            "the band is what refuses a candle the size floor let through, got {ratio}"
        ),
        other => panic!("a 5-point body is not force at any candle size, got {other:?}"),
    }
}

/// What the range floor lets through that the body floor did not, in
/// the regime the floor was added for.
///
/// The doji test above warms with 30-point bodies, so its ratio is far
/// under the band and the *band* refuses the bar whatever the floor
/// says — which proves the gates compose, and proves nothing about
/// congestion. This one is congestion: a shrunken average body, so the
/// ratio clears easily, and a bar whose body would have been refused
/// outright. It is the cost of the trader's decision written down as an
/// executable fact, so that "the floor is looser now" is a number
/// somebody can read rather than a worry somebody has.
///
/// The comparison is between the two *measurements* on one bar, not
/// between two rulers: `ForceParams` has no body-floor mode left to
/// build a second window from, and an earlier version of this test
/// pretended otherwise by constructing the same window twice.
#[test]
fn a_congested_tape_admits_more_than_the_body_floor_did() {
    let params = ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    };
    // Congestion: two 10-point bodies, so the average is small and a
    // modest body clears the band with room to spare.
    let warm = [bar("100", "110"), bar("110", "120")];
    // Body 25 (ratio 1.67, inside the band) on a 140-point candle.
    let judged = wicked("180000", "179975", "180100", "179960");

    let mut ranged = ForceWindow::new(params.clone());
    for bar in &warm {
        ranged.classify(bar);
    }
    match ranged.classify(&judged) {
        BarVerdict::Force(force) => {
            assert_eq!(force.body, dec("25"));
            assert_eq!(force.range, dec("140"));
        }
        other => panic!("the range floor admits this bar, got {other:?}"),
    }

    // The delta, stated honestly: this ruler has no body-floor mode to
    // compare against any more, so the comparison is between the two
    // measurements on this bar rather than between two windows. A body
    // of 25 against a floor of 100 could only ever have been refused;
    // the candle is what admits it.
    let body = (judged.close - judged.open).abs();
    let range = judged.high - judged.low;
    assert_eq!(body, dec("25"));
    assert_eq!(range, dec("140"));
    assert!(
        body < dec("100") && range >= dec("100"),
        "the fixture is exactly the bar the change is about: refused on its body, admitted on its candle"
    );
}

/// The stop a newly admitted bar arms is sized by its candle.
///
/// The floor and the bracket ruler are the same measurement, so
/// loosening one moves the other. This pins the arithmetic on the
/// branch's own congestion fixture: a body of 25 arming a projection of
/// 140. It is not asserting that this is *desirable* — it is asserting
/// that it is what happens, so a change to either the floor or the
/// projection has to come past a test that states the relationship.
#[test]
fn a_bar_admitted_on_its_candle_projects_off_that_candle() {
    let mut ruler = ForceWindow::new(ForceParams {
        window: 3,
        min_factor: dec("1.5"),
        max_factor: dec("2.5"),
        min_range: dec("100"),
    });
    ruler.classify(&bar("100", "110"));
    ruler.classify(&bar("110", "120"));
    match ruler.classify(&wicked("180000", "179975", "180100", "179960")) {
        BarVerdict::Force(force) => {
            assert_eq!(force.body, dec("25"), "the push the trader saw");
            assert_eq!(
                force.range,
                dec("140"),
                "and the ruler the bracket will project from"
            );
            assert!(
                force.range > force.body * dec("5"),
                "the projection is over five times the body that earned it, which is the risk consequence of measuring the candle"
            );
        }
        other => panic!("the range floor admits this bar, got {other:?}"),
    }
}

/// The trader's own preset, and the two regimes it splits the reported
/// bar into.
///
/// Every other fixture here runs the shipped band (1.5-2.5) over a
/// 3-bar window. `SellGainAlarm` runs **`window = 20`, `min_factor =
/// 2`, `max_factor = 4.5`, floor 100**, and that difference decides
/// whether this branch's change touches the reported bar at all: the
/// floor is consulted **only inside the band**, so a body under 2x the
/// 20-bar average is `Quiet` and never reaches any floor, of either
/// kind.
///
/// So the honest diagnosis is conditional, and this test is the
/// condition written down:
///
/// - body under 2x the average -> `Quiet`. The floor never ran, and
///   changing what it measures would not have fired the bar.
/// - body inside the band, candle over the floor -> the change is
///   exactly what fires it.
///
/// Which one the marked bar was cannot be settled from here: there is
/// no BTCUSDT recording of that session on disk, and the badge that
/// would have named the gate is the thing this branch repairs. It is a
/// question for the trader with the fix in hand, not a claim to make
/// without the tape.
#[test]
fn under_the_traders_own_band_the_floor_is_only_reached_inside_it() {
    let preset = || ForceParams {
        window: 20,
        min_factor: dec("2"),
        max_factor: dec("4.5"),
        min_range: dec("100"),
    };
    // Twenty 40-point bodies: a congested stretch, average body 40.
    let warm: Vec<Bar> = (0..20).map(|_| bar("100", "140")).collect();

    // Regime one: a 60-point body is 1.46x the average - under the
    // band's floor of 2x. `Quiet`, and no floor of any kind was read.
    let mut ruler = ForceWindow::new(preset());
    for b in &warm {
        ruler.classify(b);
    }
    match ruler.classify(&wicked("180000", "179940", "180010", "179930")) {
        BarVerdict::Quiet { ratio } => assert!(
            ratio < dec("2"),
            "under the band, so the floor is never consulted: {ratio}"
        ),
        other => panic!("a 60-point body against a 40-point average is quiet, got {other:?}"),
    }

    // Regime two: a 95-point body is 2.22x - inside the band, so the
    // floor decides. Its candle reaches 140, which clears 100.
    let mut ruler = ForceWindow::new(preset());
    for b in &warm {
        ruler.classify(b);
    }
    match ruler.classify(&wicked("180000", "179905", "180030", "179890")) {
        BarVerdict::Force(force) => {
            assert_eq!(force.body, dec("95"));
            assert_eq!(force.range, dec("140"));
            assert!(
                force.ratio >= dec("2") && force.ratio <= dec("4.5"),
                "inside the trader's band, which is what lets the floor \
                     decide at all: {}",
                force.ratio
            );
            assert!(
                force.body < dec("100"),
                "and the old body floor of 100 refused exactly this bar"
            );
        }
        other => {
            panic!("a 95-point body at 2.22x with a 140-point candle fires, got {other:?}")
        }
    }
}
