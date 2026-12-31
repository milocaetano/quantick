#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The trading lock's gate on a paper account, over any sequence of orders
//! and prints: an order that opens or grows exposure past a rule is refused,
//! and an order that only reduces the position is never refused.

use proptest::prelude::*;
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{LockHandle, LockRules, TradingLock};
use quantick_test_support::scratch;
use quantick_trading::{Bracket, Command, OrderIntent};
use rust_decimal::Decimal;

scratch!();

const PRICE: i64 = 100;
/// A stop no print here reaches.
const FAR_STOP: i64 = 50;
/// The farthest a stop may sit from the entry, in points per contract.
const STOP_LIMIT: i64 = 10;
/// The largest position the size rule allows.
const SIZE_LIMIT: i64 = 3;

fn print(count: u64, price: i64) -> Trade {
    Trade {
        agg_id: count,
        timestamp_ms: i64::try_from(count).expect("a small count") * 1_000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A SIM account marked at `PRICE` that answers to a lock under `rules`.
fn account_under(dir: &ScratchDir, rules: LockRules) -> PaperAccount {
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("GATEX");
    account.set_trading_lock(lock);
    account.seed(&print(0, PRICE));
    account
}

/// The open position in contracts, long positive.
fn signed(account: &PaperAccount) -> i64 {
    account.position_summary().map_or(0, |open| {
        let size = i64::try_from(open.quantity.mantissa() / 10_i128.pow(open.quantity.scale()))
            .expect("a small position");
        if open.side == Side::Buy { size } else { -size }
    })
}

/// Whether an order of `quantity` on `side` only takes contracts off `held`.
fn reduces(held: i64, side: Side, quantity: i64) -> bool {
    let against = match side {
        Side::Buy => held < 0,
        Side::Sell => held > 0,
    };
    against && quantity <= held.abs()
}

fn side_of(buy: bool) -> Side {
    if buy { Side::Buy } else { Side::Sell }
}

/// An order: its side, its size and how far its stop sits, if it has one.
#[derive(Debug, Clone, Copy)]
struct Order {
    buy: bool,
    quantity: i64,
    stop: Option<i64>,
}

fn order() -> impl Strategy<Value = Order> {
    (any::<bool>(), 1_i64..=5, prop::option::of(1_i64..=25)).prop_map(|(buy, quantity, stop)| {
        Order {
            buy,
            quantity,
            stop,
        }
    })
}

fn bracket(order: Order) -> Bracket {
    let Some(away) = order.stop else {
        return Bracket::none();
    };
    let stop = if order.buy {
        PRICE - away
    } else {
        PRICE + away
    };
    Bracket::whole(Some(Decimal::from(stop)), None)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Every entry must carry a stop within the limit and no position may pass
    /// the size rule: whichever orders come, an entry that breaks the stop
    /// rule is refused, a reduction is never refused, and what is held never
    /// passes the size allowed.
    #[test]
    fn stop_and_size_rules_refuse_growth_and_never_a_reduction(
        orders in prop::collection::vec(order(), 1..24),
    ) {
        let mut rules = LockRules::default();
        rules.stop.enabled = true;
        rules.stop.max_points_per_contract = Decimal::from(STOP_LIMIT);
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::from(SIZE_LIMIT);
        let dir = ScratchDir::new("gate-stop-size");
        let mut account = account_under(&dir, rules);
        for (count, order) in (1_u64..).zip(orders) {
            let held = signed(&account);
            let intent = OrderIntent::market(side_of(order.buy), Decimal::from(order.quantity));
            let verdict = account.try_place_intent(intent.with_bracket(bracket(order)));
            // At the size allowed, a larger opposite order goes as its close
            // alone, and no stop is judged.
            let closes_only = reduces(held, side_of(order.buy), held.abs()) && held.abs() == SIZE_LIMIT;
            if reduces(held, side_of(order.buy), order.quantity) {
                prop_assert!(verdict.is_ok(), "a reduction was refused: {order:?} on {held}");
            } else if closes_only {
                prop_assert!(verdict.is_ok(), "the close was refused: {order:?} on {held}");
            } else if order.stop.is_none_or(|away| away > STOP_LIMIT) {
                prop_assert!(verdict.is_err(), "a breach went: {order:?} on {held}");
            }
            account.on_trade(&print(count, PRICE));
            prop_assert!(
                signed(&account).abs() <= SIZE_LIMIT,
                "{order:?} left {} over {SIZE_LIMIT}",
                signed(&account),
            );
        }
    }
}

/// What the account is told next once the day is lost.
#[derive(Debug, Clone, Copy)]
enum Step {
    Order(bool, i64),
    Print(i64),
    Close(i64),
    /// A sell resting above the last print, or a stop below it: how far, and its size.
    Rest(bool, i64, i64),
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        (any::<bool>(), 1_i64..=5).prop_map(|(buy, quantity)| Step::Order(buy, quantity)),
        (80_i64..=120).prop_map(Step::Print),
        (1_i64..=3).prop_map(Step::Close),
        (any::<bool>(), 1_i64..=15, 1_i64..=5)
            .prop_map(|(above, away, quantity)| Step::Rest(above, away, quantity)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Once the day's loss passes its limit the lock stands for good: from a
    /// long position with the day already lost, whichever orders, prints and
    /// partial closes follow, no order that opens or grows is accepted, no
    /// reduction is refused, what is held only shrinks and never turns, however
    /// many exits rest, and it keeps its stop.
    #[test]
    fn a_standing_lock_refuses_growth_for_any_sequence_and_never_a_reduction(
        steps in prop::collection::vec(step(), 1..30),
    ) {
        let mut rules = LockRules::default();
        rules.daily_loss.enabled = true;
        rules.daily_loss.limit_points = Decimal::from(5);
        rules.daily_loss.contract_margin_points = Decimal::ONE;
        rules.daily_loss.final_contract_points = Decimal::ONE;
        let dir = ScratchDir::new("gate-standing");
        let mut account = account_under(&dir, rules);
        let open = OrderIntent::market(Side::Buy, Decimal::from(3));
        account.try_place_intent(open).expect("the day is not lost yet");
        account.on_trade(&print(1, PRICE));
        let events = account.dispatch(Command::ClosePartial { quantity: Decimal::ONE });
        account.handle_events(events);
        account.on_trade(&print(2, PRICE - 10));
        prop_assert_eq!(account.session_trades().len(), 1, "the day lost 10 points");
        let stop = Some(Decimal::from(FAR_STOP));
        account.set_position_bracket(stop, None).expect("a first stop goes");
        let mut mark = PRICE - 10;
        for (count, step) in (3_u64..).zip(steps) {
            let held = signed(&account);
            match step {
                Step::Order(buy, quantity) => {
                    let intent = OrderIntent::market(side_of(buy), Decimal::from(quantity));
                    let verdict = account.try_place_intent(intent);
                    if reduces(held, side_of(buy), quantity) {
                        prop_assert!(verdict.is_ok(), "a reduction was refused: {step:?} on {held}");
                    } else {
                        prop_assert!(verdict.is_err(), "growth went: {step:?} on {held}");
                    }
                }
                Step::Close(quantity) => {
                    let events = account.dispatch(Command::ClosePartial {
                        quantity: Decimal::from(quantity),
                    });
                    account.handle_events(events);
                }
                Step::Rest(above, away, quantity) => {
                    let size = Decimal::from(quantity);
                    let intent = if above {
                        OrderIntent::limit(Side::Sell, size, Decimal::from(mark + away))
                    } else {
                        OrderIntent::stop(Side::Sell, size, Decimal::from(mark - away))
                    };
                    let went = account.try_place_intent(intent).is_ok();
                    prop_assert_eq!(went, reduces(held, Side::Sell, quantity), "{:?} on {}", step, held);
                }
                Step::Print(_) => {}
            }
            mark = if let Step::Print(price) = step { price } else { PRICE };
            account.on_trade(&print(count, mark));
            let left = signed(&account);
            prop_assert!((0..=held).contains(&left), "{step:?} took {held} to {left}");
            let kept = account.venue().position().map(|open| open.stop_loss);
            prop_assert!(kept.is_none_or(|kept| kept == stop), "{step:?} left {kept:?}");
        }
    }
}
