// A stop edit gets the answer the same stop gets elsewhere: on a resting add,
// that of the order placed with it; on the position, the same at any price.

use super::*;
use crate::trading_lock::LockRule::{self, StopBudget};
use crate::trading_lock::{LossBasis, Reason};

/// A day limit of 38 with 2 of overshoot, a point a contract, and no other rule.
fn forty_left() -> LockRules {
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(38);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    rules.auto_flatten.enabled = false;
    rules.auto_flatten.overshoot_points = Decimal::TWO;
    rules
}

const SIDES: [Side; 2] = [Side::Buy, Side::Sell];

/// `price` for a buy, and as far on the other side of 1000 for a sell.
fn at(side: Side, price: i64) -> Decimal {
    Decimal::from(level(side, price))
}

fn level(side: Side, price: i64) -> i64 {
    if side == Side::Buy {
        price
    } else {
        2000 - price
    }
}

/// 2 open on `side` at 1000 under `bracket`, with [`forty_left`] on `basis`.
fn two_at_1000(dir: &ScratchDir, side: Side, bracket: Bracket, basis: LossBasis) -> PaperAccount {
    let mut rules = forty_left();
    rules.daily_loss.basis = basis;
    let (mut account, _lock) = account_under(dir, rules);
    account.on_trade(&print(1, 1000));
    assert!(account.market(side, Decimal::from(1000), bracket, &env(2)));
    account.on_trade(&print(2, 1000));
    account
}

fn rule_of(answer: Result<Vec<VenueEvent>, Reason>) -> Option<&'static str> {
    answer.err().map(|refusal| refusal.rule.id)
}

/// #2737 row 2: filled, the add's stop takes the place of the position's. A
/// nearer stop and the first there is go also where the order placed with them
/// would not: they only take risk off.
#[test]
fn a_stop_given_to_an_add_is_judged_as_the_order_placed_with_it() {
    let (goes, far): (_, Option<LockRule>) = (None, Some(StopBudget));
    let rows = [
        ("far past the position's", Some(997), false, 500, far, far),
        ("farther, within the day", Some(997), false, 990, goes, goes),
        (
            "nearer than the position's",
            Some(980),
            false,
            985,
            goes,
            far,
        ),
        ("the first stop there is", None, false, 500, goes, far),
        ("it fills only while flat", Some(997), true, 980, goes, far),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, held, flat_only, stop, edited, placed) = row;
        let name = format!("{side:?}, {name}");
        let dir = ScratchDir::new("account-lock-add-stop");
        let held = Bracket::whole(held.map(|stop| at(side, stop)), None);
        let mut account = two_at_1000(&dir, side, held, LossBasis::Net);
        let mut order = OrderIntent::limit(side, Decimal::ONE, at(side, 999));
        order.flat_only = flat_only;
        assert!(account.try_place_intent(order).is_ok(), "{name}");
        let id = account.working_orders()[0].id;
        let target = Bracket::whole(None, Some(at(side, 1100)));
        assert!(account.set_order_bracket(id, target).is_ok(), "{name}");
        let with_stop = Bracket::whole(Some(at(side, stop)), None);
        let answer = account.set_order_bracket(id, with_stop);
        assert_eq!(rule_of(answer), edited.map(LockRule::id), "{name}");
        account.cancel_order(id);
        let answer = account.try_place_intent(order.with_bracket(with_stop));
        assert_eq!(answer.is_err(), placed.is_some(), "{name}: placed with it");
    }
}

/// The same between two entries of one side: the one that fills last leaves
/// its stop on both.
#[test]
fn a_stop_given_beside_another_entry_is_judged_too() {
    let dir = ScratchDir::new("account-lock-beside-stop");
    let (mut account, _lock) = account_under(&dir, forty_left());
    account.on_trade(&print(1, 1000));
    let stopped = Bracket::whole(Some(Decimal::from(990)), None);
    assert!(rest_buy(&mut account, 999, stopped));
    assert!(rest_buy(&mut account, 998, Bracket::none()));
    let id = account.working_orders()[1].id;
    let far = Bracket::whole(Some(Decimal::from(500)), None);
    assert_eq!(
        rule_of(account.set_order_bracket(id, far)),
        Some(StopBudget.id())
    );
}

/// Another entry's far stop does not hide the position's, whichever way it rests.
#[test]
fn a_far_stop_beside_does_not_let_an_add_take_one() {
    for flat_only in [true, false] {
        let dir = ScratchDir::new("account-lock-hidden-stop");
        let (mut account, _lock) = account_under(&dir, forty_left());
        account.on_trade(&print(1, 1000));
        let far = Bracket::whole(Some(Decimal::from(970)), None);
        let mut beside = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(999));
        beside.flat_only = flat_only;
        assert!(account.try_place_intent(beside.with_bracket(far)).is_ok());
        let held = Bracket::whole(Some(Decimal::from(997)), None);
        assert!(account.market(Side::Buy, Decimal::from(1000), held, &env(2)));
        account.on_trade(&print(2, 1000));
        assert!(rest_buy(&mut account, 999, Bracket::none()));
        let id = account.working_orders()[1].id;
        let answer = account.set_order_bracket(id, far);
        assert_eq!(rule_of(answer), Some(StopBudget.id()), "{flat_only}");
    }
}

/// #2737 row 3: what is open is lost once, at the stop. Moved whole, or as the
/// far rung of a ladder, however the day counts its loss.
#[test]
fn a_held_stop_gets_the_same_answer_at_any_price() {
    let rung = |stop| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: Some(stop),
        take_profit: None,
    };
    let bases = [LossBasis::Net, LossBasis::Gross, LossBasis::Peak];
    for (basis, side) in bases
        .iter()
        .flat_map(|basis| SIDES.map(|side| (*basis, side)))
    {
        for price in [986, 990, 1000, 1015] {
            for (stop, refused) in [(984, None), (980, None), (979, Some(StopBudget))] {
                let name = format!("{basis:?}, {side:?}, to {stop} at {price}");
                let refused = refused.map(LockRule::id);
                let dir = ScratchDir::new("account-lock-open-once");
                let from = Bracket::whole(Some(at(side, 985)), None);
                let mut account = two_at_1000(&dir, side, from, basis);
                account.on_trade(&print(3, level(side, price)));
                let answer = account.set_position_bracket(Some(at(side, stop)), None);
                assert_eq!(rule_of(answer), refused, "{name}");

                let ladder = [rung(at(side, 984)), rung(at(side, 985))];
                let ladder = Bracket::ladder(&ladder).expect("two rungs");
                let dir = ScratchDir::new("account-lock-open-once-rung");
                let mut account = two_at_1000(&dir, side, ladder, basis);
                account.on_trade(&print(3, level(side, price)));
                let id = account.working_orders()[0].id;
                let moved = !account.amend_order_price(id, at(side, stop)).is_empty();
                assert_eq!(moved, refused.is_none(), "{name}: a rung");
            }
        }
    }
}

/// #2758: what a ladder risks is what its contracts risk together, not what its
/// farthest stop does: 80 of the 100 left at first, 2 at 10 points and 2 at 30.
#[test]
fn a_ladders_nearer_stop_moved_away_is_judged_by_the_whole_risk() {
    type Edit = fn(&mut PaperAccount, Side, i64) -> bool;
    let whole: Edit = |account, side, stop| {
        let stop = Some(at(side, stop));
        account.set_position_bracket(stop, None).is_ok()
    };
    let rung: Edit = |account, side, stop| {
        let mut legs = account.working_orders().iter();
        let near = legs.find(|leg| leg.price == Some(at(side, 990)));
        let id = near.expect("the nearer stop").id;
        !account.amend_order_price(id, at(side, stop)).is_empty()
    };
    let resting: Edit = |account, side, stop| {
        let id = account.working_orders()[0].id;
        let bracket = Bracket::whole(Some(at(side, stop)), None);
        account.set_order_bracket(id, bracket).is_ok()
    };
    let rows = [
        ("one stop for all", whole, 976, true),
        ("one stop for all", whole, 972, false),
        ("the nearer rung", rung, 980, true),
        ("the nearer rung", rung, 979, false),
        ("one stop for all of an order", resting, 976, true),
        ("one stop for all of an order", resting, 972, false),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, edit, stop, goes) = row;
        let name = format!("{side:?}, {name} to {stop}");
        let dir = ScratchDir::new("account-lock-whole-risk");
        let (mut account, _) = account_under(&dir, LockRules::default());
        account.on_trade(&print(1, level(side, 1001)));
        let part = |stop| quantick_trading::ExitPart {
            quantity: Some(Decimal::TWO),
            stop_loss: Some(at(side, stop)),
            take_profit: None,
        };
        let ladder = Bracket::ladder(&[part(990), part(970)]).expect("two rungs");
        let four = OrderIntent::limit(side, Decimal::from(4), at(side, 1000));
        let sent = account.try_place_intent(four.with_bracket(ladder));
        assert!(sent.is_ok(), "{name}");
        if !name.contains("of an order") {
            account.on_trade(&print(2, 1000));
        }
        let mut rules = forty_left();
        rules.daily_loss.limit_points = Decimal::from(98);
        let (_, lock) = account_under(&dir, rules);
        account.set_trading_lock(lock);
        assert_eq!(edit(&mut account, side, stop), goes, "{name}");
    }
}

/// A ladder with one bare part, given to an add: beside a whole stop, which
/// stays and covers all, it goes; over a ladder, which it would replace, it is
/// refused in words that say why.
#[test]
fn a_part_without_a_stop_is_refused_where_it_takes_one_away() {
    let rung = |stop: Option<Decimal>, side| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: stop,
        take_profit: Some(at(side, 1100)),
    };
    for side in SIDES {
        let near = Some(at(side, 997));
        let ladder = |stops: [Option<Decimal>; 2]| {
            Bracket::ladder(&stops.map(|stop| rung(stop, side))).expect("two rungs")
        };
        for (held, refused) in [
            (Bracket::whole(near, None), false),
            (ladder([near, near]), true),
        ] {
            let dir = ScratchDir::new("account-lock-bare-part");
            let mut account = two_at_1000(&dir, side, held, LossBasis::Net);
            let order = OrderIntent::limit(side, Decimal::TWO, at(side, 999));
            assert!(account.try_place_intent(order).is_ok());
            let mut orders = account.working_orders().iter();
            let id = (orders.find(|order| !order.is_protective()))
                .expect("rests")
                .id;
            let exits = ladder([Some(at(side, 998)), None]);
            let answer = account.set_order_bracket(id, exits);
            let said = answer
                .as_ref()
                .err()
                .map_or("", |why| why.sentence.as_str());
            assert_eq!(
                said.contains("one part has none"),
                refused,
                "{side:?}: {said}"
            );
            assert_eq!(answer.is_err(), refused, "{side:?}");
            account.on_trade(&print(3, level(side, 998)));
            let stop = account.venue().position().and_then(|open| open.stop_loss);
            assert_eq!(stop.is_some(), !refused, "{side:?}: the whole stop stays");
        }
    }
}

/// A whole stop is replaced by a whole one alone, whatever ladder the add had
/// in between, and one still on another entry counts as the position's does.
#[test]
fn a_ladder_in_between_does_not_hide_a_whole_stop() {
    let rung = |stop: i64, side| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: (stop != 0).then(|| at(side, stop)),
        take_profit: Some(at(side, 1100)),
    };
    for side in SIDES {
        let ladder = |stops: [i64; 2]| {
            Bracket::ladder(&stops.map(|stop| rung(stop, side))).expect("two rungs")
        };
        let whole = |stop| Bracket::whole(Some(at(side, stop)), None);
        let rows = [[995, 0], [500, 500]].map(|stops| [(stops, false), (stops, true)]);
        for (stops, resting) in rows.into_iter().flatten() {
            let name = format!("{side:?}, {stops:?}, resting {resting}");
            let dir = ScratchDir::new("account-lock-between");
            let (mut account, _lock) = account_under(&dir, forty_left());
            account.on_trade(&print(1, 1000));
            let first = if resting {
                OrderIntent::limit(side, Decimal::ONE, at(side, 999)).with_bracket(whole(990))
            } else {
                OrderIntent::market(side, Decimal::TWO).with_bracket(whole(997))
            };
            assert!(account.try_place_intent(first).is_ok());
            account.on_trade(&print(2, 1000));
            let add = OrderIntent::limit(side, Decimal::TWO, at(side, 998));
            assert!(account.try_place_intent(add).is_ok());
            let id = account.working_orders().last().expect("rests").id;
            let answer = account.set_order_bracket(id, ladder(stops));
            assert_eq!(rule_of(answer), None, "{name}");
            let answer = account.set_order_bracket(id, whole(500));
            let far = Some(StopBudget.id());
            assert_eq!(rule_of(answer), far, "{name}");
            let answer = account.set_order_bracket(id, whole(996));
            assert_eq!(rule_of(answer), None, "{name}");
        }
    }
}

/// Contracts, stop and target as a buy at 1000 has them, 0 for none.
type Rung = (i64, i64, i64);
type Rungs<'a> = &'a [Rung];

fn rungs(side: Side, parts: Rungs) -> Bracket {
    let level = |price: i64| (price != 0).then(|| at(side, price));
    let parts: Vec<_> = (parts.iter())
        .map(|&(quantity, stop, target)| quantick_trading::ExitPart {
            quantity: Some(Decimal::from(quantity)),
            stop_loss: level(stop),
            take_profit: level(target),
        })
        .collect();
    Bracket::ladder(&parts).expect("a ladder")
}

/// `quantity` on `side` resting at 999, or at `price`, under `bracket`.
fn resting(side: Side, quantity: i64, price: i64, bracket: Bracket) -> OrderIntent {
    OrderIntent::limit(side, Decimal::from(quantity), at(side, price)).with_bracket(bracket)
}

/// The entry that rests on `account`.
fn entry(account: &PaperAccount) -> quantick_trading::Order {
    let mut orders = account.working_orders().iter();
    let order = orders.find(|order| !order.is_protective());
    order.expect("it rests").clone()
}

/// `account` answers from here on to a lock with `points` left of its day.
fn left_of_day(account: &mut PaperAccount, dir: &ScratchDir, points: i64) {
    let mut rules = forty_left();
    rules.daily_loss.limit_points = Decimal::from(points - 2);
    let (_, lock) = account_under(dir, rules);
    account.set_trading_lock(lock);
}

/// #2737 row 4: one part without a stop does not hide how far the others' are,
/// placed there or moved there. A stopless entry goes as it did.
#[test]
fn a_part_without_a_stop_hides_no_far_one() {
    let bare = [(2, 980, 0), (1, 0, 1900)];
    // The exits, where the order goes, and whether 3 contracts may.
    let rows = [
        ("near", &bare[..], 990, true),
        ("within the day", &bare[..], 993, true),
        ("past it", &bare[..], 994, false),
        ("far", &bare[..], 999, false),
        ("no stop at all", &bare[1..], 999, true),
        (
            "a far one that covers nothing",
            &[(2, 980, 0), (1, 0, 1900), (1, 500, 0)],
            990,
            true,
        ),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, parts, price, goes) = row;
        let dir = ScratchDir::new("account-lock-bare-far");
        let (mut account, _lock) = account_under(&dir, forty_left());
        account.on_trade(&print(1, 1000));
        let exits = rungs(side, parts);
        let placed = account.try_place_intent(resting(side, 3, price, exits));
        assert_eq!(placed.is_ok(), goes, "{side:?}, {name}: placed");
        account.cancel_all_orders();
        assert!(
            (account.try_place_intent(resting(side, 3, 985, exits))).is_ok(),
            "{side:?}, {name}"
        );
        let id = entry(&account).id;
        let moved = !account.amend_order_price(id, at(side, price)).is_empty();
        assert_eq!(moved, goes, "{side:?}, {name}: moved");
    }
}

/// The part without a stop is what the size cuts: a far one beyond the order then
/// still covers nothing.
#[test]
fn a_trimmed_order_is_not_judged_by_a_stop_that_covers_nothing() {
    for side in SIDES {
        let dir = ScratchDir::new("account-lock-trim-far");
        let mut rules = forty_left();
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::TWO;
        let (mut account, _lock) = account_under(&dir, rules);
        account.on_trade(&print(1, 1000));
        let exits = rungs(side, &[(2, 995, 0), (1, 0, 1900), (1, 500, 0)]);
        let placed = account.try_place_intent(resting(side, 3, 999, exits));
        assert!(placed.is_ok(), "{side:?}");
        assert_eq!(entry(&account).quantity, Decimal::TWO, "{side:?}");
    }
}

/// #2737: a reversal with such a part is judged by the stops of the others at its
/// whole size once its position is gone, and opens nothing before.
#[test]
fn a_reversal_with_a_bare_part_is_judged_by_its_stops_again() {
    for (side, hit) in SIDES
        .iter()
        .flat_map(|side| [(*side, true), (*side, false)])
    {
        for (stop, rests) in [(970, false), (985, true)] {
            let dir = ScratchDir::new("account-lock-bare-reversal");
            let (mut account, _lock) = account_under(&dir, forty_left());
            account.on_trade(&print(1, 1000));
            let open = OrderIntent::market(side.opposite(), Decimal::from(4));
            assert!(account.try_place_intent(open).is_ok());
            account.on_trade(&print(2, 1000));
            let exits = rungs(side, &[(4, stop, 0), (1, 0, 1900)]);
            let placed = account.try_place_intent(resting(side, 5, 990, exits));
            assert!(placed.is_ok(), "{side:?}: it opens 1");
            let _ = account.close_position();
            account.on_trade(&print(3, if hit { level(side, 989) } else { 1000 }));
            let name = format!("{side:?}, stop {stop}, hit {hit}");
            let opened = account.venue().position().map(|open| open.quantity);
            let whole = (hit && rests).then_some(Decimal::from(5));
            assert_eq!(opened, whole, "{name}");
            let left = account.working_orders().iter();
            let entries = left.filter(|order| !order.is_protective()).count();
            assert_eq!(entries == 1, rests && !hit, "{name}");
        }
    }
}

/// #2737 row 5: a part beyond the order's size covers nothing and takes no stop
/// off. It stays out, so that nothing another order opens first is left to it.
#[test]
fn a_part_beyond_the_order_is_left_out_and_refuses_nothing() {
    let three = [(1, 995, 0), (1, 994, 0), (1, 993, 0)];
    let surplus = |stop| [three[0], three[1], three[2], (1, stop, 1100)];
    for side in SIDES {
        for (mode, stop, kept) in [
            (LockMode::Refuse, 0, 3),
            (LockMode::Refuse, 992, 4),
            (LockMode::Warn, 0, 3),
        ] {
            let dir = ScratchDir::new("account-lock-surplus");
            let rules = LockRules {
                mode,
                ..forty_left()
            };
            let (mut account, _lock) = account_under(&dir, rules);
            account.on_trade(&print(1, 1000));
            let order = resting(side, 3, 999, rungs(side, &three));
            assert!(account.try_place_intent(order).is_ok());
            let id = entry(&account).id;
            let answer = account.set_order_bracket(id, rungs(side, &surplus(stop)));
            assert_eq!(rule_of(answer), None, "{side:?}, {stop}");
            let parts = entry(&account).bracket.parts().count();
            assert_eq!(parts, kept, "{side:?}, {stop}");
            let toast = account.take_toast().unwrap_or_default();
            let said = toast.contains("beyond the order's 3 contracts are left out");
            assert_eq!(said, stop == 0, "{side:?}, {stop}: {toast}");
            // A part that covers one of the three still takes its stop off.
            let short = rungs(side, &[three[0], three[1], (1, 0, 1100)]);
            let refused = rule_of(account.set_order_bracket(id, short));
            let refuses = mode == LockMode::Refuse;
            assert_eq!(refused, refuses.then_some(StopBudget.id()));
        }
    }
}

/// #2737: placed with a part that has no stop, an add may leave the position with
/// fewer stops than it has. The same is refused as an edit.
#[test]
fn an_add_placed_with_a_bare_part_takes_no_stops_away() {
    let (near, bare) = ((1, 997, 0), (1, 0, 1100));
    // The exits of the 2 held, those of the 2 added, and what is refused.
    let rows: [(&str, Rungs, [Rung; 2], bool); 6] = [
        ("one stop for two", &[near, near], [near, bare], true),
        ("all stopped", &[near, near], [near, near], false),
        (
            "as many stops as before",
            &[near, bare],
            [near, bare],
            false,
        ),
        ("a whole stop stays", &[], [near, bare], false),
        ("none held", &[bare, bare], [near, bare], false),
        ("dropped by the venue", &[near, near], [bare, bare], false),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, held, add, refused) = row;
        let name = format!("{side:?}, {name}");
        let dir = ScratchDir::new("account-lock-bare-add");
        let held = if held.is_empty() {
            Bracket::whole(Some(at(side, 997)), None)
        } else {
            rungs(side, held)
        };
        let mut account = two_at_1000(&dir, side, held, LossBasis::Net);
        let exits = rungs(side, &add);
        let add = OrderIntent::market(side, Decimal::TWO).with_bracket(exits);
        let answer = account.try_place_intent(add);
        let said = (answer.as_ref().err()).map_or(String::new(), EntryRefusal::sentence);
        let words = said.contains("replace the stops already there and one part has none");
        assert_eq!(words, refused, "{name}: {said}");
        assert_eq!(answer.is_err(), refused, "{name}");
    }
}

/// #2737: 3 contracts at 3 points and 1 at 20 risk 29. An add of 1 whose exits
/// reach no farther, but for more of them, is judged as the add placed with them.
#[test]
fn an_adds_ladder_moves_the_nearer_stops_of_the_position_by_the_day() {
    let near = [(3, 997, 0), (2, 980, 0)];
    let far = [(1, 997, 0), (4, 980, 0)];
    let nearer = [(3, 997, 0), (2, 985, 0)];
    for (row, side) in [
        ("spread within the day", 100, far, true),
        ("spread past the day", 99, far, false),
        ("as near as before", 99, near, true),
        ("nearer", 99, nearer, true),
    ]
    .iter()
    .flat_map(|row| SIDES.map(|side| (row, side)))
    {
        let &(name, left, exits, goes) = row;
        let dir = ScratchDir::new("account-lock-spread");
        let (mut account, _lock) = account_under(&dir, LockRules::default());
        account.on_trade(&print(1, 1000));
        let held = rungs(side, &[(3, 997, 0), (1, 980, 0)]);
        let four = OrderIntent::market(side, Decimal::from(4)).with_bracket(held);
        assert!(account.try_place_intent(four).is_ok());
        account.on_trade(&print(2, 1000));
        let add = resting(side, 1, 1000 - 1, Bracket::none());
        assert!(account.try_place_intent(add).is_ok());
        // Stops are measured from the add's price, a point nearer.
        left_of_day(&mut account, &dir, left - 5);
        let id = entry(&account).id;
        let answer = account.set_order_bracket(id, rungs(side, &exits));
        assert_eq!(rule_of(answer).is_none(), goes, "{side:?}, {name}");
    }
}

/// #2737: an add that has a ladder already is judged by what its next one makes
/// of the position's stops, not only by what it makes of its own contract's.
#[test]
fn a_second_ladder_of_an_add_is_judged_by_what_the_position_keeps() {
    let (near, bare, all) = ((1, 997, 0), (1, 0, 1100), (2, 997, 0));
    // The exits held, those the add of 1 has, its next ones, and whether they go.
    let rows: [(&str, Rungs, Rungs, Rungs, bool); 7] = [
        (
            "more far ones",
            &[(3, 997, 0), (1, 980, 0)],
            &[(3, 997, 0), (2, 980, 0)],
            &[(1, 997, 0), (4, 980, 0)],
            false,
        ),
        (
            "a rung beyond the add",
            &[(3, 997, 0), (1, 980, 0)],
            &[near, all, (2, 980, 0)],
            &[near, (2, 981, 0), (2, 980, 0)],
            false,
        ),
        (
            "nearer again",
            &[(3, 997, 0), (1, 980, 0)],
            &[near, all, (2, 980, 0)],
            &[near, all, (2, 981, 0)],
            true,
        ),
        (
            "fewer stops",
            &[near, near],
            &[all, bare],
            &[near, bare],
            false,
        ),
        ("as many", &[near, near], &[all, bare], &[all, near], true),
        (
            "dropped by the venue",
            &[near, near],
            &[],
            &[bare, bare],
            true,
        ),
        ("none held", &[bare, bare], &[], &[bare, bare], true),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, held, has, next, goes) = row;
        let dir = ScratchDir::new("account-lock-second-ladder");
        let (mut account, _lock) = account_under(&dir, LockRules::default());
        account.on_trade(&print(1, 1000));
        let size = held.iter().map(|(size, ..)| *size).sum::<i64>();
        let open = OrderIntent::market(side, Decimal::from(size));
        let open = open.with_bracket(rungs(side, held));
        assert!(account.try_place_intent(open).is_ok());
        account.on_trade(&print(2, 1000));
        let exits = if has.is_empty() {
            Bracket::none()
        } else {
            rungs(side, has)
        };
        let add = resting(side, 1, 999, exits);
        assert!(account.try_place_intent(add).is_ok());
        let id = entry(&account).id;
        left_of_day(&mut account, &dir, 40);
        let answer = account.set_order_bracket(id, rungs(side, next));
        assert_eq!(rule_of(answer).is_none(), goes, "{side:?}, {name}");
    }
}

/// #2737: 2 contracts at 10 points and 2 at 30, 100 left: what they risk
/// together decides, or the stop moved where that is more, as on the position.
/// The same order placed anew is still judged by its farthest stop, and so is one
/// whose exits may come to cover what another order opened.
#[test]
fn a_resting_orders_nearer_stop_is_judged_by_what_all_risk() {
    let two = |near| [(2, near, 0), (2, 970, 0)];
    // The new exits, whether another entry rests beside it, and whether they go.
    let rows = [
        ("12 points risk 84", two(988), false, true),
        ("20 points risk 100", two(980), false, true),
        ("21 points risk 102", two(979), false, false),
        ("4 of 31 points", [(2, 990, 0), (2, 969, 0)], false, false),
        ("beside another", two(988), true, false),
    ];
    for (row, side) in rows.iter().flat_map(|row| SIDES.map(|side| (row, side))) {
        let &(name, exits, beside, goes) = row;
        let dir = ScratchDir::new("account-lock-near-rung");
        let (mut account, _lock) = account_under(&dir, LockRules::default());
        account.on_trade(&print(1, level(side, 1001)));
        let order = resting(side, 4, 1000, rungs(side, &two(990)));
        assert!(account.try_place_intent(order).is_ok());
        let id = entry(&account).id;
        if beside {
            let other = resting(side, 1, 1000, Bracket::none());
            assert!(account.try_place_intent(other).is_ok());
        }
        left_of_day(&mut account, &dir, 100);
        let answer = account.set_order_bracket(id, rungs(side, &exits));
        assert_eq!(rule_of(answer).is_none(), goes, "{side:?}, {name}");
        account.cancel_order(id);
        let placed = account.try_place_intent(order);
        assert!(placed.is_err(), "{side:?}, {name}: 4 of 30 points");
    }
}

/// #2737: an entry moved to a price the venue rejects stays where it is, and its
/// reason is what is said, not the lock's warning.
#[test]
fn a_price_the_venue_rejects_says_the_venues_reason() {
    let dir = ScratchDir::new("account-lock-rejected-price");
    let mut rules = forty_left();
    rules.mode = LockMode::Warn;
    let (mut account, _lock) = account_under(&dir, rules);
    account.on_trade(&print(1, 1000));
    let far = Bracket::whole(Some(Decimal::from(900)), None);
    assert!(rest_buy(&mut account, 999, far));
    let id = entry(&account).id;
    for (price, warned) in [(998, true), (1005, false)] {
        let _ = account.take_toast();
        let _ = account.amend_order_price(id, Decimal::from(price));
        let toast = account.take_toast().unwrap_or_default();
        assert_eq!(toast.contains("lock warning"), warned, "{price}: {toast}");
        assert!(!toast.is_empty(), "{price}");
    }
}
