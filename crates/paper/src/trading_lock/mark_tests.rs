//! The price-axis marks, on the approved mock's day: -340 so far, a limit of
//! 1200, a long of 2 at 172400 locking at 171970 and breaking even at 172570.

use super::*;

const ENTRY: i64 = 172_400;

fn dec(value: i64) -> Decimal {
    Decimal::from(value)
}

/// A SIM day under `rules` whose closes summed to `pnl` (one close each).
fn day_of(rules: LockRules, pnls: &[i64]) -> TradingLock {
    let mut lock = lock_on(rules);
    for (index, pnl) in pnls.iter().enumerate() {
        let opened = at(i64::try_from(index).unwrap() * 10);
        lock.tell(opened, today(), ClockTime::hm(9, 0));
        lock.record_close(Route::Sim, &closed(opened, 1, *pnl));
    }
    lock
}

fn held(long: bool, quantity: i64) -> MarkBasis {
    MarkBasis::Position {
        long,
        entry: dec(ENTRY),
        quantity: dec(quantity),
    }
}

/// `(long, lock, break_even)` per side.
fn prices(marks: &LockMarks) -> Vec<(bool, Option<Decimal>, Option<Decimal>)> {
    (marks.sides.iter())
        .map(|side| (side.long, side.lock, side.break_even))
        .collect()
}

/// A table row: its name, the day's closes, the basis, the lock price and
/// the break-even price.
type Row = (&'static str, &'static [i64], MarkBasis, Option<i64>, i64);

#[test]
fn a_position_marks_where_its_close_locks_the_day_and_where_it_is_back_to_zero() {
    let net = loss_on(LossBasis::Net, 1200);
    let rows: [Row; 6] = [
        (
            "the mock's long of 2",
            &[-340],
            held(true, 2),
            Some(171_970),
            172_570,
        ),
        (
            "its mirror short",
            &[-340],
            held(false, 2),
            Some(172_830),
            172_230,
        ),
        (
            "one lot doubles both distances",
            &[-340],
            held(true, 1),
            Some(171_540),
            172_740,
        ),
        (
            "four lots halve them",
            &[-340],
            held(true, 4),
            Some(172_185),
            172_485,
        ),
        (
            "a day in profit gives the gain back below",
            &[300],
            held(true, 2),
            Some(171_650),
            172_250,
        ),
        (
            "a flat day breaks even at the entry",
            &[],
            held(true, 2),
            Some(171_800),
            ENTRY,
        ),
    ];
    for (row, pnls, basis, lock, break_even) in rows {
        let lock_state = day_of(net.clone(), pnls);
        let marks = lock_state
            .marks(Route::Sim, &basis, Decimal::ONE)
            .expect(row);
        let long = matches!(basis, MarkBasis::Position { long: true, .. });
        assert_eq!(
            prices(&marks),
            [(long, lock.map(dec), Some(dec(break_even)))],
            "{row}"
        );
        assert!(marks.position, "{row}");
        assert_eq!(marks.reference, dec(ENTRY), "{row}");
    }
}

#[test]
fn flat_the_marks_are_an_entry_of_the_ticket_quantity_either_way() {
    let lock = day_of(loss_on(LossBasis::Net, 1200), &[-340]);
    let flat = |quantity| MarkBasis::Flat {
        price: dec(ENTRY),
        quantity: dec(quantity),
    };
    let two = lock.marks(Route::Sim, &flat(2), Decimal::ONE).unwrap();
    assert!(!two.position);
    assert_eq!(
        prices(&two),
        [
            (true, Some(dec(171_970)), Some(dec(172_570))),
            (false, Some(dec(172_830)), Some(dec(172_230))),
        ]
    );
    let one = lock.marks(Route::Sim, &flat(1), Decimal::ONE).unwrap();
    assert_eq!(
        (
            one.distance(one.sides[0].lock.unwrap()),
            two.distance(two.sides[0].lock.unwrap())
        ),
        (dec(860), dec(430)),
        "a smaller ticket stands further away"
    );
    let even = day_of(loss_on(LossBasis::Net, 1200), &[]);
    let fresh = even.marks(Route::Sim, &flat(2), Decimal::ONE).unwrap();
    assert!(
        fresh.sides.iter().all(|side| side.break_even.is_none()),
        "a day at zero has nothing to win back"
    );
    assert_eq!(
        lock.marks(Route::Sim, &flat(0), Decimal::ONE),
        None,
        "no size, no marks"
    );
}

#[test]
fn each_loss_basis_leaves_its_own_budget() {
    // +600 then -500: net +100, gross 500, a fall of 500 from the best.
    let pnls = [600, -500];
    // (basis, lock price of a long of 2 at the entry)
    let rows = [
        (LossBasis::Net, 171_750),
        (LossBasis::Gross, 172_050),
        (LossBasis::Peak, 172_050),
    ];
    for (basis, lock) in rows {
        let state = day_of(loss_on(basis, 1200), &pnls);
        let marks = state
            .marks(Route::Sim, &held(true, 2), Decimal::ONE)
            .unwrap();
        assert_eq!(marks.sides[0].lock, Some(dec(lock)), "{basis:?}");
        assert_eq!(marks.sides[0].break_even, Some(dec(172_350)), "{basis:?}");
    }
}

#[test]
fn the_rule_off_hides_the_marks_and_a_locked_day_keeps_only_break_even() {
    let off = day_of(LockRules::default(), &[-340]);
    assert_eq!(off.marks(Route::Sim, &held(true, 2), Decimal::ONE), None);

    let locked = day_of(loss_on(LossBasis::Net, 1200), &[-1300]);
    let marks = locked
        .marks(Route::Sim, &held(true, 2), Decimal::ONE)
        .unwrap();
    assert!(marks.locked);
    assert_eq!(prices(&marks), [(true, None, Some(dec(173_050)))]);
    let flat = MarkBasis::Flat {
        price: dec(ENTRY),
        quantity: dec(2),
    };
    assert_eq!(
        locked.marks(Route::Sim, &flat, Decimal::ONE),
        None,
        "no entry may open, so none is measured"
    );
    assert!(
        locked
            .marks(Route::Demo, &held(true, 2), Decimal::ONE)
            .unwrap()
            .sides[0]
            .lock
            .is_some(),
        "another route's day is its own"
    );
}

#[test]
fn marks_land_on_the_tick_where_the_close_still_counts() {
    // 860 left over 3 lots is 286.67 points; break-even 113.33 points.
    let state = day_of(loss_on(LossBasis::Net, 1200), &[-340]);
    let five = dec(5);
    let long = state.marks(Route::Sim, &held(true, 3), five).unwrap();
    assert_eq!(
        prices(&long),
        [(true, Some(dec(172_110)), Some(dec(172_515)))],
        "a long locks at the next tick down and is back to zero at the next tick up"
    );
    let short = state.marks(Route::Sim, &held(false, 3), five).unwrap();
    assert_eq!(
        prices(&short),
        [(false, Some(dec(172_690)), Some(dec(172_285)))]
    );
}
