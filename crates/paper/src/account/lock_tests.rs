// The account's doors to the trading lock: every entry door refuses while
// the lock stands, every reducing door goes, the size counts every order
// already on its way, a reprice is measured where it lands, a close is
// counted where it is journaled — parked broker included — and the
// journal's files are not where the lock reads its day. A working entry's
// bracket edit, and the open position's from the card or a chart drag,
// asks only when it loosens the stop, and only the stop rules.

use quantick_engine::civil::CivilDate;
use quantick_trading::{BracketTarget, EntryKind, OrderId, RejectReason, TradeMode};

use super::*;
use crate::scratch::ScratchDir;
use crate::trading_lock::{
    Answer, ClockTime, LockHandle, LockMode, LockRule, LockRules, RouteDay, TradingLock,
};

pub(super) fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: i64::try_from(agg_id).expect("small test ids") * 1000,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

pub(super) fn env(quantity: i64) -> AccountEnv {
    AccountEnv {
        ruler_levels: None,
        form: TicketForm {
            quantity: Ok(Decimal::from(quantity)),
            offsets: Some((None, None)),
        },
    }
}

/// A SIM account marked at 100 that answers to a lock under `rules`. Its
/// journals sit one folder down, so a broker's sibling `real-trades` stays
/// inside `dir` too.
pub(super) fn account_under(dir: &ScratchDir, rules: LockRules) -> (PaperAccount, LockHandle) {
    let lock = LockHandle::new(TradingLock::new(rules, None));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("LOCKX");
    account.set_trading_lock(lock.clone());
    account.seed(&print(0, 100));
    (account, lock)
}

fn rest_buy(account: &mut PaperAccount, price: i64, bracket: Bracket) -> bool {
    account.place_resting(
        Side::Buy,
        EntryKind::Limit,
        Decimal::from(price),
        bracket,
        &env(1),
    )
}

/// Long 1 at 100 with a buy limit working at 80, after a partial exit of
/// -10 points passed a daily limit of 5, a point a contract: the lock
/// stands on SIM.
fn locked_account(dir: &ScratchDir, mode: LockMode) -> (PaperAccount, LockHandle) {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    lost_a_contract(dir, rules)
}

/// The toolbar's button that only reduces stays live under the lock; one that
/// would open, by side or by size, stays locked.
#[test]
fn the_toolbar_keeps_the_reducing_side_live_and_the_opening_side_locked() {
    let dir = ScratchDir::new("lock-toolbar-reduces");
    let (account, _lock) = locked_account(&dir, LockMode::Refuse);
    let mut desk = crate::desk::Desk::default();
    for (size, sell_off) in [("1", false), ("2", true)] {
        desk.ticket.qty_text = size.to_owned();
        let bar = desk.trade_bar(&account, "");
        assert!(bar.entry_block(Side::Buy).is_some(), "size {size}");
        assert_eq!(
            bar.entry_block(Side::Sell).is_some(),
            sell_off,
            "size {size}"
        );
    }
}

/// Long 1 at 100 with a buy limit working at 80 under `rules`, after a
/// partial exit of -10 points.
fn lost_a_contract(dir: &ScratchDir, rules: LockRules) -> (PaperAccount, LockHandle) {
    let (mut account, lock) = account_under(dir, rules);
    account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(2));
    account.on_trade(&print(1, 100));
    assert!(rest_buy(&mut account, 80, Bracket::none()));
    let events = account.dispatch(Command::ClosePartial {
        quantity: Decimal::ONE,
    });
    account.handle_events(events);
    account.on_trade(&print(2, 90));
    assert_eq!(account.session_trades().len(), 1, "the partial exit closed");
    let _ = account.take_toast();
    (account, lock)
}

type Door = fn(&mut PaperAccount) -> bool;

/// Whether a refusal comes back typed to its caller rather than toasted.
const TYPED: bool = true;

#[test]
fn entry_doors_refuse_and_reducing_doors_go_while_the_lock_stands() {
    let cases: [(&str, Door, bool, bool); 10] = [
        (
            "a market buy",
            |account| account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)),
            false,
            !TYPED,
        ),
        (
            "a resting buy",
            |account| rest_buy(account, 85, Bracket::none()),
            false,
            !TYPED,
        ),
        (
            "a named buy",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Buy, Decimal::ONE))
                    .is_ok()
            },
            false,
            TYPED,
        ),
        (
            "a reversal",
            |account| account.try_reverse_position(Bracket::none()).is_ok(),
            false,
            TYPED,
        ),
        (
            "a strategy's buy",
            |account| {
                let events = account.apply_strategy_command(Command::PlaceMarket {
                    side: Side::Buy,
                    quantity: Decimal::ONE,
                    bracket: Bracket::none(),
                });
                events
                    != [VenueEvent::Rejected(RejectReason::Blocked(
                        STRATEGY_ENTRY_LOCKED,
                    ))]
            },
            false,
            TYPED,
        ),
        (
            "a reprice of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.amend_order_price(id, Decimal::from(85)).is_empty()
            },
            false,
            !TYPED,
        ),
        (
            "a market sell of the open contract",
            |account| account.market(Side::Sell, Decimal::from(90), Bracket::none(), &env(1)),
            true,
            !TYPED,
        ),
        (
            "a named sell of the open contract",
            |account| {
                account
                    .try_place_intent(OrderIntent::market(Side::Sell, Decimal::ONE))
                    .is_ok()
            },
            true,
            TYPED,
        ),
        (
            "a cancel of the working buy",
            |account| {
                let id = account.working_orders()[0].id;
                !account.cancel_order(id).is_empty()
            },
            true,
            !TYPED,
        ),
        (
            "a close",
            |account| {
                let _ = account.close_position();
                account.on_trade(&print(3, 90));
                account.position_summary().is_none()
            },
            true,
            !TYPED,
        ),
    ];
    for (name, door, goes, typed) in cases {
        let dir = ScratchDir::new("account-lock-doors");
        let (mut account, _lock) = locked_account(&dir, LockMode::Refuse);
        assert_eq!(door(&mut account), goes, "{name}");
        let toast = account.take_toast().unwrap_or_default();
        let named = toast.contains("day loss -10 passed your limit of -5 pts");
        assert_eq!(named, !goes && !typed, "{name}: {toast}");
    }
}

/// Whether an order of `quantity` on `side` was sent, and not refused by the
/// lock.
type Send = fn(&mut PaperAccount, Side, i64) -> bool;

const MARKET: Send = |account, side, quantity| {
    let mark = Decimal::from(100);
    account.market(side, mark, Bracket::none(), &env(quantity))
};
const NAMED: Send = |account, side, quantity| {
    let intent = OrderIntent::market(side, Decimal::from(quantity));
    account.try_place_intent(intent).is_ok()
};
const RESTING: Send = |account, side, quantity| {
    let at = if side == Side::Buy { 80 } else { 120 };
    let (at, bracket) = (Decimal::from(at), Bracket::none());
    account.place_resting(side, EntryKind::Limit, at, bracket, &env(quantity))
};
const STRATEGY: Send = |account, side, quantity| {
    let events = account.apply_strategy_command(Command::PlaceMarket {
        side,
        quantity: Decimal::from(quantity),
        bracket: Bracket::none(),
    });
    matches!(events[..], [VenueEvent::Placed(_)])
};

/// Four held on `side`, at a broker or on the simulator. No entry goes: the day
/// is locked, or, as that lock is never only a warning, none has the stop a rule
/// warns about.
fn four_held(
    dir: &ScratchDir,
    mode: LockMode,
    side: Side,
    broker: bool,
    bracket: Bracket,
) -> PaperAccount {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.stop.enabled = mode == LockMode::Warn;
    let (mut account, lock) = account_under(dir, rules);
    account.set_lock_asset("LOCKX");
    if broker {
        account.attach_broker(crate::fake_broker::broker(TradeMode::Demo).0);
        account.seed(&print(0, 100));
    }
    let four = OrderIntent::market(side, Decimal::from(4)).with_bracket(bracket);
    account.try_place_intent(four).expect("nothing stands yet");
    account.on_trade(&print(1, 100));
    if mode == LockMode::Refuse {
        lock.lock_now(account.lock_at()).expect("a date is told");
    }
    account
}

#[test]
fn an_opposite_order_beside_a_close_goes_only_for_what_the_close_leaves() {
    // What closes on their way take off the 4 held, the opposite order's size,
    // and whether it only reduces.
    let cases: [(&[Option<i64>], i64, bool); 10] = [
        (&[], 4, true),
        (&[], 5, false),
        (&[None], 1, false),
        (&[None], 4, false),
        (&[Some(1)], 3, true),
        (&[Some(1)], 4, false),
        (&[Some(1), Some(2)], 1, true),
        (&[Some(1), Some(2)], 2, false),
        (&[Some(9)], 1, false),
        (&[None, None], 1, false),
    ];
    for (closes, quantity, reduces) in cases {
        for (side, broker) in [(Side::Buy, false), (Side::Sell, false), (Side::Buy, true)] {
            for (door, send) in [
                ("market", MARKET),
                ("named", NAMED),
                ("resting", RESTING),
                ("strategy", STRATEGY),
            ] {
                if broker && door == "strategy" {
                    continue; // It trades the simulator only.
                }
                // Its own stops and targets close, and change nothing.
                let laddered = held_ladder(side, 2, true);
                for (mode, bracket) in [
                    (LockMode::Refuse, Bracket::none()),
                    (LockMode::Refuse, laddered),
                    (LockMode::Warn, Bracket::none()),
                    (LockMode::Warn, laddered),
                ] {
                    let name = format!(
                        "{closes:?} {quantity} {side:?} {door} {mode:?} {broker} {bracket:?}"
                    );
                    let dir = ScratchDir::new("account-lock-closing");
                    let mut account = four_held(&dir, mode, side, broker, bracket);
                    for close in closes {
                        let _ = match close {
                            None => account.close_position(),
                            Some(some) => account.dispatch(Command::ClosePartial {
                                quantity: Decimal::from(*some),
                            }),
                        };
                    }
                    let _ = account.take_toast();
                    let went = send(&mut account, side.opposite(), quantity);
                    assert_eq!(went, reduces || mode == LockMode::Warn, "{name}");
                    let toast = account.take_toast().unwrap_or_default();
                    let warned = toast.contains("lock warning");
                    assert_eq!(
                        warned,
                        !reduces && mode == LockMode::Warn,
                        "{name}: {toast}"
                    );
                    account.on_trade(&print(2, 100));
                    let left = account.position_summary();
                    let opened = left.is_some_and(|open| open.side != side);
                    assert!(!opened || mode == LockMode::Warn, "{name}: it opened");
                }
            }
        }
    }
}

/// Two parts of `size`, for a long at 100: stops at 95 and 97, and with
/// `targets` those at 110 and 120. A short has them mirrored.
pub(super) fn held_ladder(side: Side, size: i64, targets: bool) -> Bracket {
    let at = |level: i64| {
        Decimal::from(if side == Side::Buy {
            level
        } else {
            200 - level
        })
    };
    let part = |stop, target| quantick_trading::ExitPart {
        quantity: Some(Decimal::from(size)),
        stop_loss: Some(at(stop)),
        take_profit: targets.then(|| at(target)),
    };
    Bracket::ladder(&[part(95, 110), part(97, 120)]).expect("two parts")
}

/// A ladder keeps its stops as working orders, moved by their price: one is
/// judged as the position's whole stop is, whatever the day holds and whatever
/// else the ladder has.
#[test]
fn a_ladders_own_stop_is_held_to_the_stop_rules_only_when_it_moves_farther() {
    // The price printed last, a leg's level, where it goes, and how far that is
    // when it is farther than the rule allows; for a long at 100.
    let rows = [
        (100, 95, 96, None),
        (100, 95, 92, None),
        (100, 95, 60, Some(40)),
        (100, 97, 89, Some(11)),
        // Trailed past the entry it risks nothing, so back to it is no farther.
        (109, 95, 105, None),
        (109, 105, 102, None),
        (109, 105, 98, None),
        (109, 105, 60, Some(40)),
        (100, 110, 115, None),
    ];
    let doors = [(Side::Buy, false), (Side::Sell, false), (Side::Buy, true)];
    for (targets, (side, broker)) in [true, false]
        .into_iter()
        .flat_map(|targets| doors.map(|door| (targets, door)))
    {
        for (mode, by_strategy) in [
            (LockMode::Refuse, false),
            (LockMode::Refuse, true),
            (LockMode::Warn, false),
        ] {
            if broker && by_strategy {
                continue; // It trades the simulator only.
            }
            let dir = ScratchDir::new("account-lock-ladder-leg");
            let mut rules = LockRules {
                mode,
                ..LockRules::default()
            };
            rules.stop.enabled = true;
            rules.stop.max_points_per_contract = Decimal::TEN;
            for (mark, from, to, too_far) in rows {
                if from == 110 && !targets {
                    continue;
                }
                let name = format!("{mark} {from} to {to} {side:?} {broker} {mode:?} {targets}");
                let (mut account, lock) = account_under(&dir, rules.clone());
                account.set_lock_asset("LOCKX");
                if broker {
                    account.attach_broker(crate::fake_broker::broker(TradeMode::Demo).0);
                    account.seed(&print(0, 100));
                }
                let level = |level: i64| {
                    if side == Side::Buy {
                        level
                    } else {
                        200 - level
                    }
                };
                let held = OrderIntent::market(side, Decimal::TWO);
                let held = held.with_bracket(held_ladder(side, 1, targets));
                account.try_place_intent(held).expect("within the rules");
                account.on_trade(&print(1, 100));
                lock.lock_now(account.lock_at()).expect("a date is told");
                account.on_trade(&print(2, level(mark)));
                let leg = |account: &PaperAccount, at: i64| {
                    let mut orders = account.working_orders().iter();
                    let at = Some(Decimal::from(level(at)));
                    orders.find(|leg| leg.price == at).map(|leg| leg.id)
                };
                if from == 105 {
                    let id = leg(&account, 95).expect("the farther stop");
                    let _ = account.amend_order_price(id, Decimal::from(level(105)));
                }
                let id = leg(&account, from).unwrap_or_else(|| panic!("no leg: {name}"));
                let _ = account.take_toast();
                let price = Decimal::from(level(to));
                let events = if by_strategy {
                    account.apply_strategy_command(Command::ModifyOrder { id, price })
                } else {
                    account.amend_order_price(id, price)
                };
                let goes = too_far.is_none() || mode == LockMode::Warn;
                let moved = matches!(events[..], [VenueEvent::Updated(_)]);
                assert_eq!(moved, goes, "{name}: {events:?}");
                assert_eq!(leg(&account, to), goes.then_some(id), "{name}");
                let toast = account.take_toast().unwrap_or_default();
                let said = too_far.filter(|_| !by_strategy);
                let said = said.map(|away| format!("stop is {away} pts away per contract"));
                match said {
                    Some(said) => assert!(toast.contains(&said), "{name}: {toast}"),
                    None => assert!(!toast.contains("stop"), "{name}: {toast}"),
                }
            }
        }
    }
}

/// A whole stop beside the ladder closes everything, however far a rung goes.
#[test]
fn a_rung_moved_behind_a_whole_stop_is_judged_at_the_whole_stop() {
    let dir = ScratchDir::new("account-lock-ladder-whole");
    let mut account = locked_after(&dir, RouteDay::default(), |account| {
        let whole = Bracket::whole(Some(Decimal::from(98)), None);
        let first = OrderIntent::market(Side::Buy, Decimal::ONE).with_bracket(whole);
        account.try_place_intent(first).expect("no lock yet");
        account.on_trade(&print(1, 100));
        let rungs = OrderIntent::market(Side::Buy, Decimal::TWO);
        let rungs = rungs.with_bracket(ladder([Some(99), Some(98)]));
        account.try_place_intent(rungs).expect("no lock yet");
        account.on_trade(&print(2, 100));
    });
    let mut orders = account.working_orders().iter();
    let rung = orders.find(|leg| leg.price == Some(Decimal::from(99)));
    let id = rung.expect("the first rung").id;
    let events = account.amend_order_price(id, Decimal::from(60));
    assert!(!events.is_empty(), "{:?}", account.take_toast());
}

/// Long 2 with 20 points left for the day: 9 points away fits, 11 does not.
#[test]
fn a_ladders_stop_moved_farther_is_held_to_what_is_left_of_the_day() {
    let dir = ScratchDir::new("account-lock-ladder-day");
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(20);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    rules.auto_flatten.overshoot_points = Decimal::ZERO;
    let (mut account, _lock) = account_under(&dir, rules);
    let long = OrderIntent::market(Side::Buy, Decimal::TWO);
    let long = long.with_bracket(held_ladder(Side::Buy, 1, true));
    account.try_place_intent(long).expect("it fits");
    account.on_trade(&print(1, 100));
    let mut legs = account.working_orders().iter();
    let leg = legs.find(|leg| leg.price == Some(Decimal::from(95)));
    let id = leg.expect("the farther stop").id;
    for (to, goes) in [(91, true), (92, true), (89, false), (96, true)] {
        let events = account.amend_order_price(id, Decimal::from(to));
        assert_eq!(!events.is_empty(), goes, "{to}: {:?}", account.take_toast());
    }
}

/// Beside a ladder an opposite market order on its way still counts; one resting
/// is one more way out, judged once it has nothing left to reduce.
#[test]
fn beside_a_ladder_opposite_orders_go_for_what_they_leave_together() {
    let doors: [(Send, i64, bool); 4] = [
        (MARKET, 2, true),
        (MARKET, 3, false),
        (RESTING, 3, true),
        (RESTING, 5, false),
    ];
    for (first, second, goes) in doors {
        let dir = ScratchDir::new("account-lock-ladder-together");
        let ladder = held_ladder(Side::Buy, 2, true);
        let mut account = four_held(&dir, LockMode::Refuse, Side::Buy, false, ladder);
        assert!(first(&mut account, Side::Sell, 2), "it only reduces");
        assert_eq!(NAMED(&mut account, Side::Sell, second), goes, "{second}");
    }
}

/// The stop of the position may fill before an order against it, which then
/// opens whole: that too stays within the size allowed.
#[test]
fn an_order_against_a_position_its_stop_takes_first_opens_no_more_than_the_size_allowed() {
    let reverse: Door = |account| account.try_reverse_position(Bracket::none()).is_ok();
    let sell: Door = |account| {
        let four = OrderIntent::market(Side::Sell, Decimal::from(4));
        account.try_place_intent(four).is_ok()
    };
    let twice: Door = |account| {
        let three = OrderIntent::market(Side::Sell, Decimal::from(3));
        account.try_place_intent(three).is_ok() && account.try_place_intent(three).is_ok()
    };
    let both: Door = |account| {
        let three = OrderIntent::market(Side::Sell, Decimal::from(3));
        account.try_reverse_position(Bracket::none()).is_ok()
            && account.try_place_intent(three).is_ok()
    };
    // (the order against long 2, largest size, the price it fills at, net after).
    for (name, send, size, at, net) in [
        ("reverse, the stop first", reverse, 2, 90, 0),
        ("a market sell 4, the stop first", sell, 2, 90, 0),
        ("reverse with room, the stop first", reverse, 4, 90, -4),
        ("reverse with room", reverse, 4, 100, -2),
        ("reverse with no room", reverse, 2, 100, 0),
        ("two sells of 3, the stop first", twice, 4, 90, -3),
        ("reverse and a sell of 3, the stop first", both, 5, 90, -4),
    ] {
        let dir = ScratchDir::new("account-lock-stop-first");
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::from(size);
        let (mut account, _lock) = account_under(&dir, rules);
        let long = OrderIntent::market(Side::Buy, Decimal::TWO);
        let long = long.with_bracket(Bracket::whole(Some(Decimal::from(90)), None));
        account.try_place_intent(long).expect("two are allowed");
        account.on_trade(&print(1, 100));
        assert!(send(&mut account), "{name}");
        account.on_trade(&print(2, at));
        let open = account.position_summary();
        let open = open.map_or(Decimal::ZERO, |open| match open.side {
            Side::Buy => open.quantity,
            Side::Sell => -open.quantity,
        });
        assert_eq!(open, Decimal::from(net), "{name}");
    }
}

/// The size rule counts what an order leaves open, never the ladder it closes.
#[test]
fn a_ladder_is_turned_around_at_the_size_allowed() {
    let dir = ScratchDir::new("account-lock-ladder-reverse");
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::from(4);
    let (mut account, _lock) = account_under(&dir, rules);
    let long = OrderIntent::market(Side::Buy, Decimal::TWO);
    let long = long.with_bracket(held_ladder(Side::Buy, 1, true));
    account.try_place_intent(long).expect("two are allowed");
    account.on_trade(&print(1, 100));
    assert!(account.try_reverse_position(Bracket::none()).is_ok());
    account.on_trade(&print(2, 100));
    let open = account.position_summary().expect("short");
    assert_eq!((open.side, open.quantity), (Side::Sell, Decimal::TWO));
}

/// With a close of everything on its way, what no lock may refuse still goes,
/// and an order that opens is held to its size and its stop whole.
#[test]
fn beside_a_close_exits_go_and_an_opposite_order_is_the_entry_it_is() {
    let dir = ScratchDir::new("account-lock-closing-exits");
    let mut account = four_held(&dir, LockMode::Refuse, Side::Buy, false, Bracket::none());
    assert!(RESTING(&mut account, Side::Sell, 4), "it only reduces");
    let id = account.working_orders()[0].id;
    let _ = account.close_position();
    assert!(
        account.amend_order_price(id, Decimal::from(110)).is_empty(),
        "repriced, it may open"
    );
    assert!(!account.cancel_order(id).is_empty());
    let tighter = account.set_position_bracket(Some(Decimal::from(95)), None);
    assert!(tighter.is_ok());
    assert!(account.close_position().is_empty(), "never refused");
    let _ = account.flatten();
    account.on_trade(&print(2, 100));
    assert!(account.position_summary().is_none());

    let dir = ScratchDir::new("account-lock-closing-rules");
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules.max_size.enabled = true;
    let (mut account, _lock) = account_under(&dir, rules);
    let entry = |side, quantity: i64, stop: Option<i64>| {
        let stop = stop.map(Decimal::from);
        let bracket = Bracket::whole(stop, None);
        OrderIntent::market(side, Decimal::from(quantity)).with_bracket(bracket)
    };
    let long = entry(Side::Buy, 2, Some(95));
    account.try_place_intent(long).expect("within the rules");
    account.on_trade(&print(1, 100));
    let _ = account.close_position();
    for (sell, goes) in [
        (entry(Side::Sell, 2, None), false),
        (entry(Side::Sell, 2, Some(140)), false),
        (entry(Side::Sell, 3, Some(105)), true),
    ] {
        assert_eq!(account.try_place_intent(sell).is_ok(), goes, "{sell:?}");
    }
    account.on_trade(&print(2, 100));
    let open = account.position_summary().expect("short");
    let trimmed = (Side::Sell, Decimal::TWO);
    assert_eq!((open.side, open.quantity), trimmed, "to the size allowed");
}

#[test]
fn from_the_cutoff_on_a_losing_day_an_entry_is_refused_and_a_reduction_goes() {
    let dir = ScratchDir::new("account-lock-cutoff");
    let mut rules = LockRules::default();
    rules.cutoff.enabled = true;
    let (mut account, lock) = lost_a_contract(&dir, rules);
    assert!(rest_buy(&mut account, 79, Bracket::none()), "before 12:00");
    lock.tell(1, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(12, 0));
    assert!(!account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
    let toast = account.take_toast().unwrap_or_default();
    assert!(
        toast.contains("from 12:00 the day is at -10 pts"),
        "{toast}"
    );
    assert!(account.market(Side::Sell, Decimal::from(90), Bracket::none(), &env(1)));
}

#[test]
fn lock_now_refuses_the_accounts_asset_only_and_a_reduction_goes() {
    let dir = ScratchDir::new("account-lock-now");
    let (mut win, lock) = account_under(&dir, LockRules::default());
    win.set_lock_asset("WIN");
    win.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(2));
    win.on_trade(&print(1, 100));
    lock.lock_now(win.lock_at()).expect("a date is told");
    assert!(!win.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    let toast = win.take_toast().unwrap_or_default();
    assert!(toast.contains("you locked entries here"), "{toast}");
    assert!(win.market(Side::Sell, Decimal::from(100), Bracket::none(), &env(1)));
    win.on_trade(&print(2, 90));
    let report = lock.report();
    let row = (report.routes.iter()).find(|view| view.asset.as_deref() == Some("WIN"));
    assert_eq!(
        row.map(|view| view.result_points.as_str()),
        Some("-10"),
        "the close is WIN's"
    );

    let mut btc = PaperAccount::with_trades_dir(dir.path().join("btc"));
    btc.set_trading_lock(lock.clone());
    btc.set_lock_asset("BTC");
    btc.seed(&print(0, 100));
    assert!(btc.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
}

#[test]
fn the_size_counts_every_order_already_working_or_in_flight() {
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    let dir = ScratchDir::new("account-lock-stacked");
    let (mut account, _lock) = account_under(&dir, rules.clone());
    assert!(rest_buy(&mut account, 90, Bracket::none()));
    assert!(
        rest_buy(&mut account, 85, Bracket::none()),
        "two resting: 2 contracts"
    );
    assert!(
        !rest_buy(&mut account, 80, Bracket::none()),
        "a third stacks to 3"
    );
    assert_eq!(
        account.take_toast().as_deref(),
        Some("SIM: this order leaves 3 contracts open - your max size is 2"),
    );

    let dir = ScratchDir::new("account-lock-in-flight");
    let (mut account, _lock) = account_under(&dir, rules);
    let buy = |quantity| OrderIntent::market(Side::Buy, Decimal::from(quantity));
    assert!(account.try_place_intent(buy(2)).is_ok(), "2 from flat");
    assert_eq!(
        account.venue().in_flight(),
        1,
        "it waits for the next print"
    );
    assert!(
        matches!(account.try_place_intent(buy(1)), Err(EntryRefusal::Lock(_))),
        "a second press before the fill stacks to 3",
    );
}

#[test]
fn a_reprice_measures_the_stop_from_where_the_order_lands() {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::from(10);
    let dir = ScratchDir::new("account-lock-reprice");
    let (mut account, _lock) = account_under(&dir, rules);
    let stop_at_90 = Bracket::whole(Some(Decimal::from(90)), None);
    assert!(
        rest_buy(&mut account, 95, stop_at_90),
        "5 pts from its stop"
    );
    let id = account.working_orders()[0].id;
    assert!(
        account.amend_order_price(id, Decimal::from(105)).is_empty(),
        "15 pts away"
    );
    assert_eq!(
        account.take_toast().as_deref(),
        Some("SIM: this entry's stop is 15 pts away per contract - over your limit of 10 pts"),
    );
    assert!(
        !account.amend_order_price(id, Decimal::from(99)).is_empty(),
        "9 pts away"
    );
}

#[test]
fn a_warned_entry_goes_and_says_the_breach_over_its_fill() {
    let dir = ScratchDir::new("account-lock-warn");
    let (mut account, _lock) = locked_account(&dir, LockMode::Warn);
    assert!(account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
    assert_eq!(
        account.take_toast().as_deref(),
        Some(
            "SIM: lock warning - day loss -10 passed your limit of -5 pts - no entries until tomorrow"
        ),
    );
}

#[test]
fn a_close_at_a_parked_broker_counts_on_its_route() {
    let dir = ScratchDir::new("account-lock-parked");
    let (mut account, lock) = locked_account(&dir, LockMode::Refuse);
    let trade = account.session_trades()[0].clone();
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.park_broker();
    script.borrow_mut().on_tick.push(VenueEvent::Closed {
        trade,
        broker_account: Some(TradeMode::Demo),
    });
    let _ = account.poll_broker(0);
    let report = lock.report();
    let demo = &report.routes[1];
    assert_eq!(
        (demo.route.as_str(), demo.result_points.as_str()),
        ("demo", "-10")
    );
    assert_eq!(report.routes[0].result_points, "-10", "SIM kept its own");
}

fn unattributed(price: i64, pnl_points: Option<i64>) -> VenueEvent {
    VenueEvent::Notice(quantick_trading::VenueNotice::UnattributedClose {
        side: Side::Sell,
        volume: Decimal::ONE,
        price: Decimal::from(price),
        reason: "sl".to_owned(),
        pnl_points: pnl_points.map(Decimal::from),
    })
}

#[test]
fn a_losing_unattributed_close_at_the_broker_trips_the_daily_limit_and_is_journaled() {
    let dir = ScratchDir::new("account-lock-unattributed");
    let mut rules = LockRules::default();
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    let (mut account, lock) = account_under(&dir, rules);
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.on_trade(&print(1, 100));
    script.borrow_mut().on_tick.push(unattributed(94, Some(-6)));
    script.borrow_mut().on_tick.push(unattributed(95, None));
    let _ = account.poll_broker(0);
    let report = lock.report();
    let demo = report.routes.iter().find(|r| r.route == "demo").unwrap();
    assert_eq!(demo.result_points, "-6", "on DEMO's day");
    assert_eq!(demo.losing_streak, 0, "no round trip, so no losing run");
    let at = crate::trading_lock::RouteAsset {
        route: crate::route::Route::Demo,
        asset: account.lock_at().asset,
    };
    let verdict = lock.judge(at, None);
    assert!(
        matches!(verdict, Answer::Refuse(_)),
        "the limit stands: {verdict:?}"
    );
    assert!(
        account.session_trades().is_empty(),
        "no round trip invented"
    );
    let folder = dir.path().join("real-trades").join("LOCKX");
    let file = std::fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
    let text = std::fs::read_to_string(file.path()).unwrap();
    for row in [
        "# unattributed broker close: sell 1 @ 94 (sl), -6 points\n",
        "# unattributed broker close: sell 1 @ 95 (sl), P&L unknown\n",
    ] {
        assert!(text.contains(row), "{text}");
    }
    let parsed = quantick_sim::history::parse(&text).unwrap();
    assert!(parsed.trades.is_empty() && parsed.problems.is_empty());
}

#[test]
fn an_unattributed_close_at_a_parked_broker_counts_on_its_own_route() {
    let dir = ScratchDir::new("account-lock-unattributed-parked");
    let (mut account, lock) = account_under(&dir, LockRules::default());
    let (venue, script) = crate::fake_broker::broker(TradeMode::Demo);
    account.attach_broker(venue);
    account.on_trade(&print(1, 100));
    account.park_broker();
    script.borrow_mut().on_tick.push(unattributed(97, Some(-3)));
    let _ = account.poll_broker(0);
    let report = lock.report();
    let demo = report.routes.iter().find(|r| r.route == "demo").unwrap();
    assert_eq!(demo.result_points, "-3", "the broker's route, not SIM's");
}

#[test]
fn deleting_the_journal_leaves_the_day_as_it_was() {
    let dir = ScratchDir::new("account-lock-history");
    let (mut account, lock) = locked_account(&dir, LockMode::Refuse);
    let before = lock.report();
    assert_eq!(
        before.routes[0].result_points, "-10",
        "the close was counted"
    );
    std::fs::remove_dir_all(dir.path().join("paper/LOCKX")).expect("the journal folder existed");
    assert_eq!(lock.report(), before);
    assert!(matches!(
        lock.judge(crate::route::Route::Sim, None),
        Answer::Refuse(_)
    ));
    assert!(!account.market(Side::Buy, Decimal::from(90), Bracket::none(), &env(1)));
}

#[test]
fn the_entry_buttons_wear_the_rule_that_stands_or_say_its_warning() {
    let desk = crate::desk::Desk::default();
    let dir = ScratchDir::new("account-lock-bar");
    let (account, _lock) = locked_account(&dir, LockMode::Refuse);
    let bar = desk.trade_bar(&account, "Shift+R");
    assert!(bar.rule_locked);
    assert_eq!(
        bar.blocked.as_deref(),
        Some(
            "locked by your day loss limit rule - day loss -10 passed your limit of -5 pts - no entries until tomorrow"
        ),
    );
    let actions = desk.position_actions(&account);
    assert_eq!(
        actions.reverse_block, bar.blocked,
        "reverse opens a position"
    );

    let dir = ScratchDir::new("account-lock-bar-warn");
    let (account, lock) = locked_account(&dir, LockMode::Warn);
    let bar = desk.trade_bar(&account, "Shift+R");
    assert_eq!(
        (bar.blocked, bar.rule_locked),
        (None, false),
        "warn lets it go"
    );
    assert!(
        bar.buy.hover.starts_with(
            "lock warning - your day loss limit rule - day loss -10 passed your limit of -5 pts"
        ),
        "{}",
        bar.buy.hover
    );

    let [(gate, words), ..] = crate::order_gate::tests::failing();
    lock.answer_by(std::rc::Rc::new(gate));
    let blocked = desk
        .trade_bar(&account, "Shift+R")
        .blocked
        .expect("blocked");
    let start = format!("your trading lock should be on, but {words} - ");
    assert!(blocked.starts_with(&start), "in warn mode too: {blocked}");
}

/// Every rule a bracket edit can meet: a stop within 10 pts, a day limit of
/// 5 pts at a point a contract with a 2 pts overshoot, and a pause. The
/// auto-flatten is off, so a day seeded past its limit stays as seeded.
fn bracket_rules() -> LockRules {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules.daily_loss.enabled = true;
    rules.daily_loss.limit_points = Decimal::from(5);
    rules.daily_loss.contract_margin_points = Decimal::ONE;
    rules.daily_loss.final_contract_points = Decimal::ONE;
    rules.auto_flatten.enabled = false;
    rules.auto_flatten.overshoot_points = Decimal::TWO;
    rules.pause.enabled = true;
    rules
}

/// The days a bracket edit is tried on: clean, then locked by a pause, by
/// the day's loss, and by both.
fn bracket_days() -> [(&'static str, RouteDay); 4] {
    let paused = |mut day: RouteDay| {
        day.pause_until_ms = Some(600_000);
        day
    };
    let past_limit = |mut day: RouteDay| {
        day.net_points = Decimal::from(-10);
        day.gross_loss_points = Decimal::TEN;
        day.locked = Some("day loss -10 passed your limit of -5 pts".to_owned());
        day
    };
    [
        ("a clean day", RouteDay::default()),
        ("a paused day", paused(RouteDay::default())),
        ("a day past its limit", past_limit(RouteDay::default())),
        (
            "a paused day past its limit",
            paused(past_limit(RouteDay::default())),
        ),
    ]
}

/// A flat SIM account marked at 100 with a buy limit of 1 working at 90
/// under `bracket`, rested before the lock, whose day stands as `day`.
fn working_entry(dir: &ScratchDir, day: RouteDay, bracket: Bracket) -> PaperAccount {
    locked_after(dir, day, |account| {
        assert!(rest_buy(account, 90, bracket), "rested before the lock");
    })
}

/// A SIM account marked at 100 under [`bracket_rules`] on a day standing as
/// `day`, once `before` ran on it with no lock yet.
fn locked_after(
    dir: &ScratchDir,
    day: RouteDay,
    before: impl FnOnce(&mut PaperAccount),
) -> PaperAccount {
    locked_by(bracket_rules(), dir, day, before)
}

/// [`locked_after`] under `rules`.
fn locked_by(
    rules: LockRules,
    dir: &ScratchDir,
    day: RouteDay,
    before: impl FnOnce(&mut PaperAccount),
) -> PaperAccount {
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("LOCKX");
    account.seed(&print(0, 100));
    before(&mut account);
    let today = crate::trading_lock::LockDay {
        session_date: "2026-12-03".to_owned(),
        rules: rules.clone(),
        routes: [("sim".to_owned(), day)].into(),
        killed: false,
    };
    let lock = LockHandle::new(TradingLock::new(rules, Some(today)));
    lock.tell(0, CivilDate::from_ymd(2026, 12, 3), ClockTime::hm(9, 0));
    account.set_trading_lock(lock);
    account
}

fn whole(stop: Option<i64>, target: i64) -> Bracket {
    Bracket::whole(stop.map(Decimal::from), Some(Decimal::from(target)))
}

/// Two parts over the whole fill, targets 110 and 120, with `stops`.
fn ladder(stops: [Option<i64>; 2]) -> Bracket {
    let part = |stop: Option<i64>, target| quantick_trading::ExitPart {
        quantity: None,
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(target)),
    };
    Bracket::ladder(&[part(stops[0], 110), part(stops[1], 120)]).expect("two parts")
}

#[test]
fn a_bracket_edit_asks_only_when_it_loosens_the_stop_and_never_meets_the_day_rules() {
    use crate::trading_lock::LockRule::{Stop, StopBudget};
    let protected = whole(Some(85), 110);
    let rows = [
        (
            "strips the stop",
            protected,
            whole(None, 110),
            [Some(Stop); 4],
        ),
        (
            "widens past the stop rule",
            protected,
            whole(Some(75), 110),
            [Some(Stop); 4],
        ),
        (
            "widens past the day's budget",
            protected,
            whole(Some(82), 110),
            [Some(StopBudget); 4],
        ),
        (
            "widens within both",
            protected,
            whole(Some(84), 110),
            [None, None, Some(StopBudget), Some(StopBudget)],
        ),
        (
            "tightens the stop",
            protected,
            whole(Some(88), 110),
            [None; 4],
        ),
        (
            "moves only the target",
            protected,
            whole(Some(85), 115),
            [None; 4],
        ),
        (
            "tightens a stop the rules already refuse",
            whole(Some(70), 110),
            whole(Some(75), 110),
            [None; 4],
        ),
        (
            "adds a stop to an entry without one",
            whole(None, 110),
            whole(Some(75), 110),
            [None; 4],
        ),
        (
            "strips one of a ladder's two stops",
            ladder([Some(85), Some(87)]),
            ladder([None, Some(87)]),
            [Some(Stop); 4],
        ),
        (
            "strips a ladder's stop beside a part that has none",
            ladder([Some(85), None]),
            ladder([None, None]),
            [Some(Stop); 4],
        ),
    ];
    for (name, from, to, refused) in rows {
        for ((day_name, day), refused) in bracket_days().into_iter().zip(refused) {
            let dir = ScratchDir::new("account-lock-bracket");
            let mut account = working_entry(&dir, day, from);
            let locked = matches!(account.lock_standing(), Answer::Refuse(_));
            assert_eq!(locked, day_name != "a clean day", "{name} on {day_name}");
            let id = account.working_orders()[0].id;
            let answer = account.set_order_bracket(id, to);
            assert_eq!(
                answer.as_ref().err().map(|refusal| refusal.rule.id),
                refused.map(LockRule::id),
                "{name} on {day_name}: {answer:?}"
            );
            let kept = if refused.is_some() { from } else { to };
            assert_eq!(
                account.working_orders()[0].bracket,
                kept,
                "{name} on {day_name}"
            );
        }
    }
}

#[test]
fn every_bracket_door_refuses_a_stripped_stop_and_lets_a_tighter_one_through() {
    type Edit = fn(&mut PaperAccount, OrderId, Option<Decimal>);
    let doors: [(&str, Edit, bool); 3] = [
        (
            "a dragged stop",
            |account, id, stop| {
                account.amend_leg(BracketTarget::Order(id), Leg::StopLoss, stop);
            },
            !TYPED,
        ),
        (
            "a rung's stop",
            |account, id, stop| account.amend_rung(id, 0, Leg::StopLoss, stop),
            !TYPED,
        ),
        (
            "a strategy's bracket",
            |account, id, stop| {
                let bracket = Bracket::whole(stop, Some(Decimal::from(110)));
                let events =
                    account.apply_strategy_command(Command::SetOrderBracket { id, bracket });
                let blocked = VenueEvent::Rejected(RejectReason::Blocked(STRATEGY_STOP_LOCKED));
                assert_eq!(events == [blocked], stop.is_none(), "{events:?}");
            },
            TYPED,
        ),
    ];
    let (_, locked) = bracket_days()[3].clone();
    for (name, edit, typed) in doors {
        for stop in [None, Some(Decimal::from(88))] {
            let dir = ScratchDir::new("account-lock-bracket-doors");
            let mut account = working_entry(&dir, locked.clone(), whole(Some(85), 110));
            let id = account.working_orders()[0].id;
            edit(&mut account, id, stop);
            let lands = stop.is_some();
            let now = account.working_orders()[0].bracket.stop_loss();
            let kept = Some(Decimal::from(85));
            assert_eq!(now, if lands { stop } else { kept }, "{name}");
            let toast = account.take_toast().unwrap_or_default();
            let said = toast.contains("this entry carries no stop");
            assert_eq!(said, !lands && !typed, "{name}: {toast}");
        }
    }
}

/// Under a day limit alone, whose rules ask no entry for a stop, taking a stop
/// off gets the answer a stop moved very far gets, through every door.
#[test]
fn under_a_day_limit_alone_a_stop_taken_off_is_judged_like_one_moved_very_far() {
    type Edit = fn(&mut PaperAccount, Option<Decimal>);
    let part = |stop: Option<i64>| quantick_trading::ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(110)),
    };
    let half_bare =
        Bracket::ladder(&[part(Some(85)), part(Some(87)), part(None)]).expect("three parts");
    let doors: [(&str, Option<Bracket>, Edit); 6] = [
        (
            "an entry's stop",
            Some(whole(Some(85), 110)),
            |account, stop| {
                let id = account.working_orders()[0].id;
                account.amend_leg(BracketTarget::Order(id), Leg::StopLoss, stop);
            },
        ),
        (
            "a rung's stop",
            Some(ladder([Some(85), Some(87)])),
            |account, stop| {
                let id = account.working_orders()[0].id;
                account.amend_rung(id, 1, Leg::StopLoss, stop);
            },
        ),
        (
            "a rung's stop beside one that has none",
            Some(half_bare),
            |account, stop| {
                let id = account.working_orders()[0].id;
                account.amend_rung(id, 1, Leg::StopLoss, stop);
            },
        ),
        (
            "a strategy's bracket",
            Some(whole(Some(85), 110)),
            |account, stop| {
                let id = account.working_orders()[0].id;
                let bracket = Bracket::whole(stop, Some(Decimal::from(110)));
                account.apply_strategy_command(Command::SetOrderBracket { id, bracket });
            },
        ),
        ("the position's stop", None, |account, stop| {
            account.amend_leg(BracketTarget::Position, Leg::StopLoss, stop);
        }),
        ("a strategy's position stop", None, |account, stop| {
            account.apply_strategy_command(Command::SetBracket {
                stop_loss: stop,
                take_profit: None,
            });
        }),
    ];
    let stops = |account: &PaperAccount| -> Vec<Option<Decimal>> {
        match account.venue().position() {
            Some(open) => vec![open.stop_loss],
            None => (account.working_orders()[0].bracket.parts())
                .map(|part| part.stop_loss)
                .collect(),
        }
    };
    for (name, entry, edit) in doors {
        for (mode, limited, refused) in [
            (LockMode::Refuse, true, true),
            (LockMode::Warn, true, false),
            (LockMode::Refuse, false, false),
        ] {
            for stop in [Some(Decimal::ONE), None] {
                let dir = ScratchDir::new("account-lock-limit-alone");
                let mut rules = bracket_rules();
                rules.mode = mode;
                rules.stop.enabled = false;
                rules.daily_loss.enabled = limited;
                let mut account = locked_by(rules, &dir, RouteDay::default(), |account| {
                    let size = Decimal::from(4);
                    let intent = match entry {
                        Some(bracket) => OrderIntent::limit(Side::Buy, size, Decimal::from(90))
                            .with_bracket(bracket),
                        None => OrderIntent::market(Side::Buy, size)
                            .with_bracket(Bracket::whole(Some(Decimal::from(99)), None)),
                    };
                    account.try_place_intent(intent).expect("no lock yet");
                    account.on_trade(&print(1, 100));
                });
                let before = stops(&account);
                let _ = account.take_toast();
                edit(&mut account, stop);
                let name = format!("{name} to {stop:?}, {mode:?}, limited {limited}");
                assert_eq!(stops(&account) == before, refused, "{name}");
                let toast = account.take_toast().unwrap_or_default();
                let typed = name.starts_with("a strategy") && refused;
                let said = toast.contains("day limit");
                assert_eq!(said, limited && !typed, "{name}: {toast}");
                assert_eq!(toast.contains("without that stop"), said && stop.is_none());
                // Tighter, and an entry that never had a stop, go as before.
                let tighter = Some(Decimal::new(if entry.is_some() { 890 } else { 995 }, 1));
                edit(&mut account, tighter);
                assert!(stops(&account).contains(&tighter), "{name}: tighter");
                let bare = OrderIntent::limit(Side::Buy, Decimal::ONE, Decimal::from(80));
                assert!(account.try_place_intent(bare).is_ok(), "{name}");
            }
        }
    }
}

/// An edit the venue rejects changes no stop: its reason is said, not a warning.
#[test]
fn a_warned_edit_the_venue_rejects_says_the_rejection() {
    let dir = ScratchDir::new("account-lock-warned-rejected");
    let mut rules = bracket_rules();
    rules.mode = LockMode::Warn;
    let mut account = locked_by(rules, &dir, RouteDay::default(), |account| {
        let bracket = Bracket::whole(Some(Decimal::from(95)), None);
        assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(1)));
        account.on_trade(&print(1, 100));
    });
    let events = account.set_position_bracket(None, Some(Decimal::from(90)));
    assert!(matches!(events.as_deref(), Ok([VenueEvent::Rejected(_)])));
    let toast = account.take_toast().unwrap_or_default();
    assert!(toast.contains("take profit"), "{toast}");
}

/// The open position's stop is judged as a working entry's is, measured
/// from its average entry: only an edit that loosens it asks, and only the
/// stop rules answer, so a pause or a day past its loss never stands in the
/// way of protection.
#[test]
fn a_position_stop_edit_asks_only_when_it_loosens_and_never_meets_the_day_rules() {
    use crate::trading_lock::LockRule::{Stop, StopBudget};
    let rows = [
        ("strips the stop", Some(95), None, 110, [Some(Stop); 4]),
        (
            "widens past the stop rule",
            Some(95),
            Some(85),
            110,
            [Some(Stop); 4],
        ),
        (
            "widens past the day's budget",
            Some(95),
            Some(92),
            110,
            [Some(StopBudget); 4],
        ),
        (
            "widens within both",
            Some(95),
            Some(94),
            110,
            [None, None, Some(StopBudget), Some(StopBudget)],
        ),
        ("tightens the stop", Some(95), Some(97), 110, [None; 4]),
        ("moves only the target", Some(95), Some(95), 115, [None; 4]),
        (
            "adds a stop to a position without one",
            None,
            Some(85),
            110,
            [None; 4],
        ),
    ];
    for (name, from, to, target, refused) in rows {
        let (from, to) = (from.map(Decimal::from), to.map(Decimal::from));
        for ((day_name, day), refused) in bracket_days().into_iter().zip(refused) {
            let dir = ScratchDir::new("account-lock-position");
            let mut account = locked_after(&dir, day, |account| {
                let bracket = Bracket::whole(from, Some(Decimal::from(110)));
                assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(1)));
                account.on_trade(&print(1, 100));
            });
            let answer = account.set_position_bracket(to, Some(Decimal::from(target)));
            assert_eq!(
                answer.as_ref().err().map(|refusal| refusal.rule.id),
                refused.map(LockRule::id),
                "{name} on {day_name}: {answer:?}"
            );
            let position = account.venue().position().expect("still long");
            let kept = if refused.is_some() { from } else { to };
            assert_eq!(position.stop_loss, kept, "{name} on {day_name}");
        }
    }
}

/// A position's stop is measured on its loss side: trailed past the entry
/// it risks nothing, so the trail never asks; brought back past the entry
/// it is measured from there, and the stop rule answers.
#[test]
fn a_position_stop_past_the_entry_is_measured_on_the_loss_side() {
    use crate::trading_lock::LockRule::Stop;
    let dir = ScratchDir::new("account-lock-position-trail");
    let mut account = locked_after(&dir, RouteDay::default(), |account| {
        let bracket = Bracket::whole(Some(Decimal::from(95)), None);
        assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(1)));
        account.on_trade(&print(1, 100));
        account.on_trade(&print(2, 120));
    });
    let steps = [
        ("trails past the entry", 112, None),
        ("flips back past the stop rule", 85, Some(Stop)),
        ("flips back within it", 98, None),
    ];
    for (name, stop, refused) in steps {
        let answer = account.set_position_bracket(Some(Decimal::from(stop)), None);
        assert_eq!(
            answer.as_ref().err().map(|refusal| refusal.rule.id),
            refused.map(LockRule::id),
            "{name}: {answer:?}"
        );
    }
    let position = account.venue().position().expect("still long");
    assert_eq!(position.stop_loss, Some(Decimal::from(98)));
}

/// Under a ladder the position's own levels are empty; the lock judges
/// against the rungs' stops, and the summary says it is a ladder rather
/// than reading as unprotected.
#[test]
fn a_laddered_position_is_judged_by_its_rungs_and_reads_as_a_ladder() {
    use crate::trading_lock::LockRule::Stop;
    let dir = ScratchDir::new("account-lock-position-ladder");
    let mut account = locked_after(&dir, RouteDay::default(), |account| {
        assert!(account.market(
            Side::Buy,
            Decimal::from(100),
            ladder([Some(95), Some(97)]),
            &env(2)
        ));
        account.on_trade(&print(1, 100));
    });
    let summary = account.position_summary().expect("long");
    assert!(summary.laddered, "{summary:?}");
    assert_eq!((summary.stop_loss, summary.take_profit), (None, None));
    let stripped = account.set_position_bracket(None, Some(Decimal::from(110)));
    assert_eq!(
        stripped.err().map(|refusal| refusal.rule.id),
        Some(Stop.id())
    );
    assert!(account.position_summary().expect("long").laddered, "kept");
}

/// A whole stop the position keeps beside rungs added later still fires,
/// so the summary still reads it and the lock measures from it.
#[test]
fn a_whole_stop_beside_rungs_is_still_read_and_judged() {
    use crate::trading_lock::LockRule::Stop;
    let dir = ScratchDir::new("account-lock-position-mixed");
    let mut account = locked_after(&dir, RouteDay::default(), |account| {
        let whole = Bracket::whole(Some(Decimal::from(95)), None);
        assert!(account.market(Side::Buy, Decimal::from(100), whole, &env(1)));
        account.on_trade(&print(1, 100));
        let rungs = ladder([Some(97), Some(98)]);
        assert!(account.market(Side::Buy, Decimal::from(100), rungs, &env(2)));
        account.on_trade(&print(2, 100));
    });
    let summary = account.position_summary().expect("long");
    assert_eq!(
        (summary.stop_loss, summary.laddered),
        (Some(Decimal::from(95)), true),
        "{summary:?}"
    );
    let widened = account.set_position_bracket(Some(Decimal::from(85)), None);
    assert_eq!(
        widened.err().map(|refusal| refusal.rule.id),
        Some(Stop.id())
    );
}

/// However the stops are held and whoever moves them, a stop taken off or moved
/// past the rule is refused, and any other edit goes.
#[test]
fn a_strategys_bracket_and_a_stack_of_ladders_are_judged_as_one_stop_by_hand() {
    // Two entries of three contracts, each contract with its stop: more than one
    // bracket holds.
    let stops_of = |side: Side, stops: [i64; 3]| {
        let part = |stop: i64| quantick_trading::ExitPart {
            quantity: Some(Decimal::ONE),
            stop_loss: Some(Decimal::from(if side == Side::Buy {
                stop
            } else {
                200 - stop
            })),
            take_profit: None,
        };
        Bracket::ladder(&stops.map(part)).expect("three parts")
    };
    let rows = [
        ("removed", None, None, false),
        ("removed, a target set", None, Some(110), false),
        ("past the rule", Some(50), None, false),
        ("farther, within the rule", Some(92), None, true),
        ("tighter", Some(97), Some(110), true),
    ];
    for (name, stop, target, goes) in rows {
        for (shape, by_strategy) in [
            ("one stop", false),
            ("one stop", true),
            ("six stops", false),
            ("six stops", true),
        ] {
            for (side, mode) in [
                (Side::Buy, LockMode::Refuse),
                (Side::Sell, LockMode::Refuse),
                (Side::Buy, LockMode::Warn),
            ] {
                let name = format!("{name}, {shape}, by strategy {by_strategy}, {side:?} {mode:?}");
                let dir = ScratchDir::new("account-lock-strategy-bracket");
                let mut rules = LockRules {
                    mode,
                    ..LockRules::default()
                };
                rules.stop.enabled = true;
                rules.stop.max_points_per_contract = Decimal::TEN;
                let (mut account, _lock) = account_under(&dir, rules);
                let at = |level: i64| {
                    Decimal::from(if side == Side::Buy {
                        level
                    } else {
                        200 - level
                    })
                };
                let bracket = if shape == "one stop" {
                    Bracket::whole(Some(at(95)), None)
                } else {
                    stops_of(side, [95, 96, 97])
                };
                let entry = OrderIntent::market(side, Decimal::from(3)).with_bracket(bracket);
                account.try_place_intent(entry).expect("within the rule");
                if shape == "six stops" {
                    let limit = OrderIntent::limit(side, Decimal::from(3), at(99));
                    let limit = limit.with_bracket(stops_of(side, [93, 94, 95]));
                    account.try_place_intent(limit).expect("within the rule");
                }
                account.on_trade(&print(1, 100));
                account.on_trade(&print(2, if side == Side::Buy { 98 } else { 102 }));
                let stops = |account: &PaperAccount| {
                    let whole = account.venue().position().expect("held").stop_loss;
                    (whole, account.working_orders().len())
                };
                let before = stops(&account);
                let _ = account.take_toast();
                let (stop, target) = (stop.map(at), target.map(at));
                let answered = if by_strategy {
                    let events = account.apply_strategy_command(Command::SetBracket {
                        stop_loss: stop,
                        take_profit: target,
                    });
                    let refused = RejectReason::Blocked(STRATEGY_STOP_LOCKED);
                    events != [VenueEvent::Rejected(refused)]
                } else {
                    account.set_position_bracket(stop, target).is_ok()
                };
                assert_eq!(answered, goes || mode == LockMode::Warn, "{name}");
                let after = if answered { (stop, 0) } else { before };
                assert_eq!(stops(&account), after, "{name}");
                let toast = account.take_toast().unwrap_or_default();
                let warned = toast.contains("lock warning");
                assert_eq!(warned, !goes && mode == LockMode::Warn, "{name}: {toast}");
            }
        }
    }
}

/// A chart drag of the open position's legs meets the same loosen-only
/// judgement as the card's edit, on a day both paused and past its loss:
/// a tighter stop and a target go, a stripped or widened stop is refused
/// with the stop rule's own sentence and leaves the stop where it was.
#[test]
fn a_dragged_position_leg_asks_only_when_it_loosens_the_stop() {
    let rows = [
        ("tightens the stop", Leg::StopLoss, Some(97), None),
        ("moves the target", Leg::TakeProfit, Some(115), None),
        (
            "strips the stop",
            Leg::StopLoss,
            None,
            Some("this entry carries no stop"),
        ),
        (
            "widens past the stop rule",
            Leg::StopLoss,
            Some(85),
            Some("stop is 15 pts away per contract - over your limit of 10 pts"),
        ),
    ];
    let (_, locked) = bracket_days()[3].clone();
    for (name, leg, level, refusal) in rows {
        let dir = ScratchDir::new("account-lock-position-drag");
        let mut account = locked_after(&dir, locked.clone(), |account| {
            let bracket = whole(Some(95), 110);
            assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(1)));
            account.on_trade(&print(1, 100));
        });
        account.take_toast();
        let level = level.map(Decimal::from);
        account.amend_leg(BracketTarget::Position, leg, level);
        let position = account.venue().position().expect("still long");
        let now = leg.level(Bracket::whole(position.stop_loss, position.take_profit));
        let before = leg.level(whole(Some(95), 110));
        let expected = if refusal.is_some() { before } else { level };
        assert_eq!(now, expected, "{name}");
        let toast = account.take_toast().unwrap_or_default();
        match refusal {
            Some(sentence) => assert!(toast.contains(sentence), "{name}: {toast}"),
            None => assert!(!toast.contains("stop"), "{name}: {toast}"),
        }
    }
}

#[path = "lock_budget_tests.rs"]
mod lock_budget_tests;
#[path = "lock_no_answer_tests.rs"]
mod lock_no_answer_tests;

#[test]
fn a_kill_switch_trip_refuses_every_asset_for_the_rest_of_the_day_and_the_next_allows() {
    let dir = ScratchDir::new("account-kill-lock");
    let (mut win, lock) = account_under(&dir, LockRules::default());
    assert!(win.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    lock.trip_day().expect("a date is told");
    assert!(!win.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    let toast = win.take_toast().unwrap_or_default();
    assert!(toast.contains("kill switch tripped today"), "{toast}");

    // A chart opened since, on another asset, after the kill switch cleared.
    let mut btc = PaperAccount::with_trades_dir(dir.path().join("btc"));
    btc.set_trading_lock(lock.clone());
    btc.set_lock_asset("BTC");
    btc.seed(&print(0, 100));
    assert!(!btc.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
    let saved = lock.take_changed().expect("kept with the day");
    assert!(saved.killed, "a restart keeps it");

    lock.tell(
        86_400_000,
        CivilDate::from_ymd(2026, 12, 4),
        ClockTime::hm(9, 0),
    );
    assert!(btc.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(1)));
}
