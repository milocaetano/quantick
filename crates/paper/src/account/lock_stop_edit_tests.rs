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
