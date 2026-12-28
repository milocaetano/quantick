// An entry whose stop the price has passed when it fills closes that part at
// the next print, and nothing else: not contracts sent without a stop, nor
// those held before, nor twice when something else closes too.

use quantick_trading::{ExitPart, ExitReason, OrderRole};

use super::lock_tests::{account_under, env, print};
use super::*;
use crate::scratch::ScratchDir;
use crate::trading_lock::LockRules;

/// (contracts, stop, target); 0 is none.
type Part = (i64, i64, i64);
/// What stays open once the next print came: contracts, their stops and
/// their targets as (contracts, level).
type Left = (i64, &'static [(i64, i64)], &'static [(i64, i64)]);

/// What a position holds, as [`Left`].
type Holds = (Decimal, Vec<(Decimal, Decimal)>, Vec<(Decimal, Decimal)>);
/// A name, contracts held and their exits, contracts bought and theirs.
type Case = (
    &'static str,
    i64,
    &'static [Part],
    i64,
    &'static [Part],
    Left,
);

fn some(level: i64) -> Option<Decimal> {
    (level != 0).then(|| Decimal::from(level))
}

fn bracket(parts: &[Part]) -> Bracket {
    if let [(0, stop, target)] = parts {
        return Bracket::whole(some(*stop), some(*target));
    }
    let parts: Vec<ExitPart> = (parts.iter())
        .map(|(quantity, stop, target)| ExitPart {
            quantity: some(*quantity),
            stop_loss: some(*stop),
            take_profit: some(*target),
        })
        .collect();
    Bracket::ladder(&parts).expect("a few parts")
}

fn enter(account: &mut PaperAccount, side: Side, quantity: i64, parts: &[Part]) {
    let intent = OrderIntent::market(side, Decimal::from(quantity)).with_bracket(bracket(parts));
    let _ = account.place_intent(intent);
}

/// An account marked at 100 with the lock off.
fn free(dir: &ScratchDir) -> PaperAccount {
    account_under(dir, LockRules::default()).0
}

fn open(account: &PaperAccount) -> Decimal {
    (account.position_summary()).map_or(Decimal::ZERO, |open| open.quantity)
}

fn left(account: &PaperAccount) -> Holds {
    let Some(held) = account.venue().position() else {
        return (Decimal::ZERO, Vec::new(), Vec::new());
    };
    let levels = |role: OrderRole, whole: Option<Decimal>| {
        let legs = account.working_orders().iter();
        legs.filter(|leg| leg.role == role)
            .filter_map(|leg| Some((leg.quantity, leg.price?)))
            .chain(whole.map(|level| (held.quantity, level)))
            .collect()
    };
    (
        held.quantity,
        levels(OrderRole::StopLoss, held.stop_loss),
        levels(OrderRole::TakeProfit, held.take_profit),
    )
}

#[test]
fn only_the_contracts_that_lost_their_stop_close() {
    // Held at 100, then a buy at 100 that fills at 93; the next print is 93.
    let cases: &[Case] = &[
        ("one stop", 0, &[], 2, &[(0, 95, 110)], (0, &[], &[])),
        ("at the fill", 0, &[], 2, &[(0, 93, 110)], (0, &[], &[])),
        (
            "still ahead",
            0,
            &[],
            2,
            &[(0, 90, 0)],
            (2, &[(2, 90)], &[]),
        ),
        (
            "sent without",
            0,
            &[],
            2,
            &[(0, 0, 110)],
            (2, &[], &[(2, 110)]),
        ),
        (
            "the near part",
            0,
            &[],
            4,
            &[(2, 80, 120), (2, 95, 110)],
            (2, &[(2, 80)], &[(2, 120)]),
        ),
        (
            "beside a part without a stop",
            0,
            &[],
            4,
            &[(2, 0, 120), (2, 95, 110)],
            (2, &[], &[(2, 120)]),
        ),
        (
            "two parts with one target",
            0,
            &[],
            4,
            &[(3, 0, 110), (1, 95, 110)],
            (3, &[], &[(3, 110)]),
        ),
        (
            "a held target at the add's",
            2,
            &[(1, 0, 110), (1, 90, 130)],
            2,
            &[(1, 95, 110), (1, 96, 120)],
            (2, &[(1, 90)], &[(1, 110), (1, 130)]),
        ),
        (
            "an add over a whole bracket",
            3,
            &[(0, 90, 130)],
            2,
            &[(0, 95, 110)],
            (3, &[(3, 90)], &[(3, 130)]),
        ),
        (
            "an add over a position without a stop",
            3,
            &[(0, 0, 130)],
            2,
            &[(1, 95, 110), (1, 96, 120)],
            (3, &[], &[(3, 130)]),
        ),
        (
            "an add over a ladder",
            2,
            &[(1, 90, 130), (1, 85, 140)],
            2,
            &[(1, 95, 110), (1, 96, 120)],
            (2, &[(1, 90), (1, 85)], &[(1, 130), (1, 140)]),
        ),
        (
            "an add that replaced the ladder",
            2,
            &[(1, 90, 130), (1, 85, 140)],
            2,
            &[(1, 80, 110), (1, 96, 120)],
            (3, &[(3, 90)], &[]),
        ),
        (
            "a held stop that fires in the same print",
            3,
            &[(1, 87, 105), (1, 94, 0), (1, 0, 107)],
            1,
            &[(0, 95, 0)],
            (2, &[(1, 87)], &[(1, 105), (1, 107)]),
        ),
        (
            "an add that took the place of a held target",
            1,
            &[(1, 0, 130)],
            1,
            &[(1, 95, 110)],
            (1, &[], &[]),
        ),
        (
            "a reversal",
            -1,
            &[(0, 120, 0)],
            3,
            &[(0, 95, 110)],
            (0, &[], &[]),
        ),
    ];
    for (name, held, theirs, quantity, parts, (stay, stops, targets)) in cases {
        for side in [Side::Buy, Side::Sell] {
            // A sell is the same picture turned over at 100.
            let turned = |level: i64| match side {
                Side::Sell if level != 0 => 200 - level,
                _ => level,
            };
            let turn = |parts: &[Part]| -> Vec<Part> {
                let turn = |part: &Part| (part.0, turned(part.1), turned(part.2));
                parts.iter().map(turn).collect()
            };
            let name = format!("{name}, {side:?}");
            let dir = ScratchDir::new("passed-stop");
            let mut account = free(&dir);
            if *held != 0 {
                let of = if *held > 0 { side } else { side.opposite() };
                enter(&mut account, of, held.abs(), &turn(theirs));
                account.on_trade(&print(1, 100));
            }
            enter(&mut account, side, *quantity, &turn(parts));
            account.on_trade(&print(2, turned(93)));
            let toast = account.take_toast().unwrap_or_default();
            let replaced = name.starts_with("an add that replaced");
            assert_eq!(toast.contains("The rest has one stop"), replaced, "{name}");
            let bare = name.starts_with("an add that took the place");
            assert_eq!(toast.contains("The rest has no target"), bare, "{name}");
            if name.starts_with("at the fill") {
                assert_eq!(account.passed_stop, Decimal::ZERO, "{name}");
            }
            account.on_trade(&print(3, turned(93)));
            let want = |levels: &[(i64, i64)]| -> Vec<(Decimal, Decimal)> {
                let level = |level: &(i64, i64)| (level.0.into(), turned(level.1).into());
                levels.iter().map(level).collect()
            };
            assert_eq!(
                left(&account),
                (Decimal::from(*stay), want(stops), want(targets)),
                "{name}"
            );
        }
    }
}

#[test]
fn the_close_says_why_and_is_counted_once_under_a_lock() {
    let dir = ScratchDir::new("passed-stop-lock");
    let mut rules = LockRules::default();
    rules.pause.enabled = true;
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::TWO;
    let (mut account, lock) = account_under(&dir, rules);
    let near = bracket(&[(2, 80, 120), (2, 95, 110)]);
    assert!(account.market(Side::Buy, Decimal::from(100), near, &env(4)));
    account.on_trade(&print(1, 93));
    assert_eq!(open(&account), Decimal::TWO, "the lock trimmed it to 2");
    let toast = account.take_toast().expect("said");
    assert!(
        toast.contains("the price had passed the stop when the order filled - closing 2 now"),
        "{toast}"
    );
    account.on_trade(&print(2, 92));
    assert_eq!(open(&account), Decimal::ZERO);
    let toast = account.take_toast().expect("said");
    assert!(toast.contains("stop already passed at the fill"), "{toast}");
    let trades = account.session_trades();
    assert_eq!(trades.len(), 1);
    assert_eq!(trades[0].exit_price, Decimal::from(92));
    assert_eq!(trades[0].exit_reason, ExitReason::Manual);
    account.on_trade(&print(3, 92));
    assert_eq!(account.session_trades().len(), 1);
    assert_eq!(
        lock.report().routes[0].losing_streak,
        1,
        "the day counts it"
    );
}

/// Another close of the same contracts, asked for before or after the fill.
#[test]
fn nothing_closes_twice() {
    type Act = fn(&mut PaperAccount);
    let nothing: Act = |_| {};
    let cases: [(&str, Act, Act, ExitReason); 7] = [
        ("alone", nothing, nothing, ExitReason::Manual),
        (
            "a hand close in the same print",
            |account| {
                let _ = account.apply_strategy_command(Command::PlaceMarket {
                    side: Side::Sell,
                    quantity: Decimal::TWO,
                    bracket: Bracket::none(),
                });
            },
            nothing,
            ExitReason::Reversal,
        ),
        (
            "a hand close",
            nothing,
            |account| drop(account.close_position()),
            ExitReason::Manual,
        ),
        (
            "a flatten",
            nothing,
            |account| drop(account.flatten_by_hand()),
            ExitReason::Manual,
        ),
        (
            "the lock's flatten",
            nothing,
            |account| drop(account.flatten()),
            ExitReason::Manual,
        ),
        (
            "the kill switch",
            nothing,
            PaperAccount::halt_all,
            ExitReason::KillSwitch,
        ),
        (
            "an armed strategy's own answer",
            nothing,
            |account| drop(account.apply_strategy_command(Command::ClosePosition)),
            ExitReason::Manual,
        ),
    ];
    for (name, before, after, reason) in cases {
        let dir = ScratchDir::new("passed-stop-twice");
        let mut account = free(&dir);
        let _ = account.apply_strategy_command(Command::PlaceMarket {
            side: Side::Buy,
            quantity: Decimal::TWO,
            bracket: bracket(&[(0, 95, 110)]),
        });
        before(&mut account);
        account.on_trade(&print(1, 93));
        after(&mut account);
        account.on_trade(&print(2, 92));
        account.on_trade(&print(3, 91));
        assert_eq!(open(&account), Decimal::ZERO, "{name}");
        let closed: Vec<_> = (account.session_trades().iter())
            .map(|trade| (trade.quantity, trade.exit_reason))
            .collect();
        assert_eq!(closed, [(Decimal::TWO, reason)], "{name}");
    }
}

/// Getting out by hand while the close waits counts against it: what is open
/// closes once, and only what goes beyond opens the other side.
#[test]
fn getting_out_meanwhile_counts_against_the_close() {
    type Act = fn(&mut PaperAccount, Side);
    type Row = (&'static str, &'static [Part], i64, Act, i64);
    fn send(account: &mut PaperAccount, side: Side, quantity: i64) {
        enter(account, side, quantity, &[]);
    }
    // 2 of the contracts open lost their stop; the acts are for a long.
    let lost_all: &'static [Part] = &[(0, 95, 110)];
    let lost_half: &'static [Part] = &[(2, 80, 120), (2, 95, 110)];
    let rows: [Row; 13] = [
        ("nothing", lost_all, 2, |_, _| {}, 0),
        ("sell 1", lost_all, 2, |on, out| send(on, out, 1), 0),
        ("sell 2", lost_all, 2, |on, out| send(on, out, 2), 0),
        ("sell 3", lost_all, 2, |on, out| send(on, out, 3), -1),
        (
            "sell 1 twice",
            lost_all,
            2,
            |on, out| {
                send(on, out, 1);
                send(on, out, 1);
            },
            0,
        ),
        (
            "reverse",
            lost_all,
            2,
            |on, _| on.reverse_position(Bracket::none()),
            -2,
        ),
        ("close", lost_all, 2, |on, _| drop(on.close_position()), 0),
        (
            "close half",
            lost_all,
            2,
            |on, _| drop(on.close_half(Decimal::ONE)),
            0,
        ),
        ("sell 1 of 4", lost_half, 4, |on, out| send(on, out, 1), 2),
        ("sell 3 of 4", lost_half, 4, |on, out| send(on, out, 3), 1),
        (
            "close half of 4",
            lost_half,
            4,
            |on, _| drop(on.close_half(Decimal::TWO)),
            2,
        ),
        (
            "reverse 4",
            lost_half,
            4,
            |on, _| on.reverse_position(Bracket::none()),
            -4,
        ),
        (
            "buy 1 more",
            lost_all,
            2,
            |on, out| send(on, out.opposite(), 1),
            1,
        ),
    ];
    for (name, parts, quantity, act, stays) in rows {
        for side in [Side::Buy, Side::Sell] {
            let name = format!("{name}, {side:?}");
            let turned = |level: i64| match side {
                Side::Sell => 200 - level,
                Side::Buy => level,
            };
            let parts: Vec<Part> = (parts.iter())
                .map(|part| (part.0, turned(part.1), turned(part.2)))
                .collect();
            let dir = ScratchDir::new("passed-stop-meanwhile");
            let mut account = free(&dir);
            enter(&mut account, side, quantity, &parts);
            account.on_trade(&print(1, turned(93)));
            act(&mut account, side.opposite());
            for id in 2..5 {
                account.on_trade(&print(id, turned(93)));
                let held = account.venue().position().map_or(Decimal::ZERO, |held| {
                    if held.side == side {
                        held.quantity
                    } else {
                        -held.quantity
                    }
                });
                assert_eq!(held, Decimal::from(stays), "{name}, print {id}");
            }
        }
    }
}

/// What an order sent meanwhile opens is not the close's to take, whatever ends
/// the old position on that print, and it takes over no target.
#[test]
fn the_close_takes_nothing_of_a_new_entry() {
    /// Bought first, then sent meanwhile, the next print and what stays.
    type Row = (&'static str, &'static [Part], i64, Side, i64, i64);
    let whole: &'static [Part] = &[(0, 95, 110)];
    let spread: &'static [Part] = &[(2, 95, 0), (2, 80, 120)];
    let rows: [Row; 6] = [
        ("past the old target", whole, 2, Side::Buy, 111, 1),
        ("no exit", whole, 2, Side::Buy, 90, 1),
        ("the last leg covers all", spread, 4, Side::Buy, 79, 1),
        ("its target too", spread, 4, Side::Buy, 120, 1),
        ("the other side", spread, 4, Side::Sell, 79, -1),
        (
            "the other side at the target",
            spread,
            4,
            Side::Sell,
            120,
            -1,
        ),
    ];
    for (name, parts, quantity, side, next, stays) in rows {
        let dir = ScratchDir::new("passed-stop-new-entry");
        let mut account = free(&dir);
        enter(&mut account, Side::Buy, quantity, parts);
        account.on_trade(&print(1, 93));
        enter(&mut account, side, 1, &[]);
        account.on_trade(&print(2, next));
        account.on_trade(&print(3, next));
        let position = account.venue().position().expect(name);
        let held = match position.side {
            Side::Buy => position.quantity,
            Side::Sell => -position.quantity,
        };
        assert_eq!(held, Decimal::from(stays), "{name}");
        assert_eq!(position.take_profit, None, "{name}");
    }
}

#[test]
fn an_entry_of_the_same_print_keeps_a_stop() {
    let dir = ScratchDir::new("passed-stop-two-entries");
    let mut account = free(&dir);
    enter(&mut account, Side::Buy, 3, &[(1, 90, 0), (2, 88, 0)]);
    // Its ladder takes the place of the first one, and one part goes.
    enter(&mut account, Side::Buy, 2, &[(1, 93, 107), (1, 98, 108)]);
    account.on_trade(&print(2, 93));
    account.on_trade(&print(3, 93));
    let (quantity, stops, _) = left(&account);
    let four = Decimal::from(4);
    assert_eq!((quantity, stops), (four, vec![(four, Decimal::from(90))]));
}

#[test]
fn a_part_that_covers_lost_contracts_too_closes_them_once() {
    /// The parts bought at 93, the stop of one more bought meanwhile, the next
    /// print, and the contracts and stop that stay.
    type Row = (&'static [Part], i64, i64, i64, &'static [(i64, i64)]);
    let two_beside: &[Part] = &[(1, 80, 0), (1, 90, 0), (2, 98, 0)];
    let rows: [Row; 5] = [
        (two_beside, 0, 89, 1, &[(1, 80)]),
        // The 80 covers one of the two lost ones; the other had a target.
        (&[(1, 95, 110), (1, 96, 0), (1, 80, 0)], 0, 79, 0, &[]),
        // Its target covers them as its stop does, and so does one without a stop.
        (
            &[(1, 80, 120), (1, 85, 101), (2, 98, 0)],
            0,
            102,
            1,
            &[(1, 80)],
        ),
        (
            &[(1, 80, 120), (1, 0, 101), (2, 98, 0)],
            0,
            102,
            1,
            &[(1, 80)],
        ),
        // The new buy loses its stop too, and only it goes.
        (two_beside, 92, 89, 1, &[(1, 80)]),
    ];
    for (parts, meanwhile, next, stay, stops) in rows {
        let name = format!("{parts:?}, then {meanwhile}");
        let dir = ScratchDir::new("passed-stop-stretched");
        let mut account = free(&dir);
        let quantity = parts.iter().map(|part| part.0).sum();
        enter(&mut account, Side::Buy, quantity, parts);
        account.on_trade(&print(2, 93));
        if meanwhile != 0 {
            enter(&mut account, Side::Buy, 1, &[(0, meanwhile, 0)]);
        }
        account.on_trade(&print(3, next));
        account.on_trade(&print(4, next));
        let (open, stands, _) = left(&account);
        let want: Vec<_> = (stops.iter())
            .map(|stop| (Decimal::from(stop.0), Decimal::from(stop.1)))
            .collect();
        assert_eq!((open, stands), (Decimal::from(stay), want), "{name}");
    }
}
