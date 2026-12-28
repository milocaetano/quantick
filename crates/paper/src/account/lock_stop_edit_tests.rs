// A stop edit gets the answer the same stop gets elsewhere: on a resting add,
// that of the order placed with it; on the position, the same at any price.

use super::*;
use crate::trading_lock::LockRule::{self, StopBudget};
use crate::trading_lock::Reason;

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

/// Long 2 at 1000 with its stop at `stop`, under [`forty_left`].
fn long_at_1000(dir: &ScratchDir, stop: Option<i64>) -> PaperAccount {
    let (mut account, _lock) = account_under(dir, forty_left());
    account.on_trade(&print(1, 1000));
    let bracket = Bracket::whole(stop.map(Decimal::from), None);
    assert!(account.market(Side::Buy, Decimal::from(1000), bracket, &env(2)));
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
    for (name, held, stop, edited, placed) in [
        ("far past the position's", Some(997), 500, far, far),
        ("farther, within the day", Some(997), 990, goes, goes),
        ("nearer than the position's", Some(980), 985, goes, far),
        ("the first stop there is", None, 500, goes, far),
    ] {
        let dir = ScratchDir::new("account-lock-add-stop");
        let mut account = long_at_1000(&dir, held);
        assert!(rest_buy(&mut account, 999, Bracket::none()));
        let id = (account.working_orders()[0]).id;
        let target = Bracket::whole(None, Some(Decimal::from(1100)));
        assert!(account.set_order_bracket(id, target).is_ok(), "{name}");
        let with_stop = Bracket::whole(Some(Decimal::from(stop)), None);
        let answer = account.set_order_bracket(id, with_stop);
        assert_eq!(rule_of(answer), edited.map(LockRule::id), "{name}");
        account.cancel_order(id);
        let order = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(999));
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

/// #2737 row 3: what is open is lost once, at the stop.
#[test]
fn a_held_stop_gets_the_same_answer_at_any_price() {
    for price in [986, 990, 1000, 1015] {
        for (stop, refused) in [(984, None), (980, None), (979, Some(StopBudget))] {
            let dir = ScratchDir::new("account-lock-open-once");
            let mut account = long_at_1000(&dir, Some(985));
            account.on_trade(&print(3, price));
            let answer = account.set_position_bracket(Some(Decimal::from(stop)), None);
            let refused = refused.map(LockRule::id);
            assert_eq!(rule_of(answer), refused, "to {stop} at {price}");
        }
    }
}
