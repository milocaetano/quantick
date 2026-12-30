// The door for locks beside the trading lock, with a stand-in behind it: where
// it asks, what each answer and failure does to the order, and that nothing
// that closes or protects ever gets there.

use std::cell::RefCell;

use quantick_trading::{BracketTarget, Command, EntryKind, ExitPart, OrderIntent, TradeMode};

use super::super::lock_tests::{account_under, env, print};
use super::*;
use crate::account::{LockQuestion, STRATEGY_ENTRY_LOCKED, STRATEGY_STOP_LOCKED};
use crate::plugin_api::notices::{Level, Tighten, YesNo};
use crate::scratch::ScratchDir;
use crate::trading_lock::{LockMode, LockRules};

type Said = Result<Answer, Failure>;

/// Answers every question the same, and keeps what it was asked and told.
#[derive(Debug)]
struct StandIn {
    said: Said,
    asked: RefCell<Vec<(Ask, LockQuestion)>>,
    told: RefCell<Vec<(u64, String)>>,
}

impl OrderLocks for StandIn {
    fn asks(&self) -> bool {
        true
    }

    fn judge(&self, question: &Question<'_>, order: &LockQuestion, _: &LockHandle) -> Said {
        self.asked.borrow_mut().push((question.ask, order.clone()));
        self.said.clone()
    }

    fn standing(&self, _: &LockHandle) -> Answer {
        self.said.clone().unwrap_or(Answer::Pass)
    }

    fn became(&self, order: u64, what: Became<'_>) {
        let what = match what {
            Became::Refused(why) => format!("refused: {}", why.sentence),
            Became::Sent { quantity, events } => format!("sent {quantity} {}", events.len()),
        };
        self.told.borrow_mut().push((order, what));
    }
}

fn beside(account: &mut PaperAccount, said: Said) -> Rc<StandIn> {
    let locks = Rc::new(StandIn {
        said,
        asked: RefCell::default(),
        told: RefCell::default(),
    });
    account.set_order_locks(Some(Rc::clone(&locks) as _));
    locks
}

fn reason(sentence: &str) -> Reason {
    Reason {
        rule: Rule {
            id: "stand_in",
            name: "stand-in",
        },
        sentence: sentence.to_owned(),
        question: None,
    }
}

fn trim(to: i64) -> Said {
    Ok(Answer::Trim {
        to: Decimal::from(to),
        note: reason(&format!("only {to}")),
    })
}

fn refuse() -> Said {
    Ok(Answer::Refuse(reason("not now")))
}

/// One contract a rung, each with its stop.
fn rungs(stops: &[Option<i64>]) -> Bracket {
    let part = |stop: &Option<i64>| ExitPart {
        quantity: Some(Decimal::ONE),
        stop_loss: stop.map(Decimal::from),
        take_profit: Some(Decimal::from(150)),
    };
    let parts: Vec<_> = stops.iter().map(part).collect();
    Bracket::ladder(&parts).expect("rungs")
}

fn stopped(stop: i64) -> Bracket {
    Bracket::whole(Some(Decimal::from(stop)), None)
}

/// Long 2 at 100 stopped at 90, with a buy limit of 2 at 80 stopped at 70.
fn long_two(dir: &ScratchDir, rules: LockRules) -> PaperAccount {
    open_two(account_under(dir, rules).0)
}

/// [`long_two`] on `account`, on whatever it routes to.
fn open_two(mut account: PaperAccount) -> PaperAccount {
    account.set_lock_asset("LOCKX");
    assert!(account.market(Side::Buy, Decimal::from(100), stopped(90), &env(2)));
    account.on_trade(&print(1, 100));
    let price = Decimal::from(80);
    assert!(account.place_resting(Side::Buy, EntryKind::Limit, price, stopped(70), &env(2)));
    let _ = account.take_toast();
    account
}

fn working(account: &PaperAccount) -> OrderId {
    let mut orders = account.working_orders().iter();
    orders
        .find(|order| !order.is_protective())
        .expect("it rests")
        .id
}

fn held(account: &PaperAccount) -> i64 {
    account.position_summary().map_or(0, |open| {
        let quantity = i64::try_from(open.quantity).expect("whole");
        if open.side == Side::Buy {
            quantity
        } else {
            -quantity
        }
    })
}

/// What the door did: sent something, or gave the refusal's sentence.
type Door = fn(&mut PaperAccount) -> Result<(), String>;

fn toasted(account: &mut PaperAccount, went: bool) -> Result<(), String> {
    if went {
        return Ok(());
    }
    Err(account.take_toast().unwrap_or_default())
}

fn by_strategy(account: &mut PaperAccount, command: Command) -> Result<(), String> {
    let events = account.apply_strategy_command(command);
    match events.as_slice() {
        [VenueEvent::Rejected(why)] => Err(why.to_string()),
        _ => Ok(()),
    }
}

const ENTRIES: [(&str, Door); 6] = [
    ("a market buy", |account| {
        let went = account.market(Side::Buy, Decimal::from(100), Bracket::none(), &env(3));
        toasted(account, went)
    }),
    ("a resting buy", |account| {
        let (price, limit) = (Decimal::from(85), EntryKind::Limit);
        let went = account.place_resting(Side::Buy, limit, price, Bracket::none(), &env(3));
        toasted(account, went)
    }),
    ("a named buy", |account| {
        let buy = OrderIntent::market(Side::Buy, Decimal::from(3));
        let sent = account.try_place_intent(buy);
        sent.map(drop).map_err(|why| why.sentence())
    }),
    ("a strategy's buy", |account| {
        by_strategy(
            account,
            Command::PlaceMarket {
                side: Side::Buy,
                quantity: Decimal::from(3),
                bracket: Bracket::none(),
            },
        )
    }),
    ("a reversal", |account| {
        let sent = account.try_reverse_position(Bracket::none());
        sent.map(drop).map_err(|why| why.sentence())
    }),
    ("a reprice", |account| {
        let id = working(account);
        let went = !account.amend_order_price(id, Decimal::from(81)).is_empty();
        toasted(account, went)
    }),
];

const LOOSER_STOPS: [(&str, Door); 4] = [
    ("the position's stop farther", |account| {
        let sent = account.set_position_bracket(Some(Decimal::from(85)), None);
        sent.map(drop).map_err(|why| why.sentence)
    }),
    ("the position's stop off", |account| {
        let sent = account.set_position_bracket(None, None);
        sent.map(drop).map_err(|why| why.sentence)
    }),
    ("the order's stop farther", |account| {
        let sent = account.set_order_bracket(working(account), stopped(60));
        sent.map(drop).map_err(|why| why.sentence)
    }),
    ("a strategy's stop farther", |account| {
        by_strategy(
            account,
            Command::SetBracket {
                stop_loss: Some(Decimal::from(85)),
                take_profit: None,
            },
        )
    }),
];

/// Everything that closes or protects, and the door it must not reach.
const EXITS: [(&str, Door); 10] = [
    ("the kill switch", |account| {
        account.halt_all();
        toasted(account, true)
    }),
    ("a sell of what is held", |account| {
        let went = account.market(Side::Sell, Decimal::from(100), Bracket::none(), &env(2));
        toasted(account, went)
    }),
    ("a named sell of a part", |account| {
        let sell = OrderIntent::market(Side::Sell, Decimal::ONE);
        let sent = account.try_place_intent(sell);
        sent.map(drop).map_err(|why| why.sentence())
    }),
    ("a strategy's sell of a part", |account| {
        by_strategy(
            account,
            Command::PlaceMarket {
                side: Side::Sell,
                quantity: Decimal::ONE,
                bracket: Bracket::none(),
            },
        )
    }),
    ("a close", |account| {
        let _ = account.close_position();
        account.on_trade(&print(3, 100));
        toasted(account, held(account) == 0)
    }),
    ("a flatten", |account| {
        let _ = account.flatten();
        account.on_trade(&print(3, 100));
        toasted(account, held(account) == 0)
    }),
    ("a cancel", |account| {
        let went = !account.cancel_order(working(account)).is_empty();
        toasted(account, went)
    }),
    ("the position's stop closer", |account| {
        let sent = account.set_position_bracket(Some(Decimal::from(95)), None);
        sent.map(drop).map_err(|why| why.sentence)
    }),
    ("the order's stop closer", |account| {
        let sent = account.set_order_bracket(working(account), stopped(75));
        sent.map(drop).map_err(|why| why.sentence)
    }),
    ("a target", |account| {
        let sent = account.set_position_bracket(Some(Decimal::from(90)), Some(Decimal::from(130)));
        sent.map(drop).map_err(|why| why.sentence)
    }),
];

#[test]
fn every_entry_and_looser_stop_waits_for_the_answer_and_a_failure_refuses() {
    let failures = [
        Failure::Missing,
        Failure::Crashed,
        Failure::Late,
        Failure::WrongVersion,
        Failure::Nonsense,
    ];
    let mut answers = vec![refuse(), Ok(Answer::Pass)];
    answers.push(Ok(Answer::Warn(reason("careful"))));
    answers.extend(failures.map(Err));
    for said in answers {
        for (name, door) in ENTRIES.iter().chain(&LOOSER_STOPS) {
            let name = format!("{name}: {said:?}");
            let dir = ScratchDir::new("order-locks-doors");
            let mut account = long_two(&dir, LockRules::default());
            let locks = beside(&mut account, said.clone());
            let went = door(&mut account);
            assert_eq!(locks.asked.borrow().len(), 1, "{name}: asked once");
            let told = locks.told.borrow();
            match &said {
                Ok(Answer::Pass | Answer::Warn(_)) => {
                    assert_eq!(went, Ok(()), "{name}");
                    assert_eq!(told.len(), 1, "{name}: {told:?}");
                    assert!(told[0].1.starts_with("sent "), "{name}: {told:?}");
                    let toast = account.take_toast().unwrap_or_default();
                    let warned = toast.contains("lock warning - careful");
                    assert_eq!(warned, said != Ok(Answer::Pass), "{name}: {toast}");
                }
                _ => {
                    let why = went.expect_err(&name);
                    let by_strategy = [STRATEGY_ENTRY_LOCKED, STRATEGY_STOP_LOCKED];
                    let says = match &said {
                        Err(_) => why.contains("your trading lock should be on, but"),
                        _ => why.contains("not now"),
                    };
                    let says = says || by_strategy.iter().any(|fixed| why.contains(fixed));
                    assert!(says, "{name}: {why}");
                    assert!(told.is_empty(), "{name}: {told:?}");
                }
            }
        }
    }
}

#[test]
fn what_closes_or_protects_never_gets_there() {
    let routes = [None, Some(TradeMode::Demo), Some(TradeMode::Real)];
    for (route, (name, door)) in routes.iter().flat_map(|r| EXITS.map(|exit| (r, exit))) {
        // Strategies trade the simulator only.
        if route.is_some() && name.contains("strategy") {
            continue;
        }
        let dir = ScratchDir::new("order-locks-exits");
        let mut account = match route {
            None => long_two(&dir, LockRules::default()),
            Some(mode) => {
                let (mut account, _) = account_under(&dir, LockRules::default());
                account.attach_broker(crate::fake_broker::broker(*mode).0);
                account.seed(&print(0, 100));
                open_two(account)
            }
        };
        let locks = beside(&mut account, Err(Failure::Late));
        assert_eq!(door(&mut account), Ok(()), "{route:?} {name}");
        assert!(locks.asked.borrow().is_empty(), "{route:?} {name}");
    }
}

#[test]
fn the_order_told_is_the_one_the_trading_lock_let_go() {
    let dir = ScratchDir::new("order-locks-order");
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::from(3);
    let (mut account, _) = account_under(&dir, rules);
    let locks = beside(&mut account, Ok(Answer::Pass));
    let stops = [None, Some(90), Some(91), Some(92)];
    let four = OrderIntent::market(Side::Buy, Decimal::from(4)).with_bracket(rungs(&stops));
    account.try_place_intent(four).expect("it goes trimmed");
    let asked = locks.asked.borrow();
    let (Ask::Entry(entry), order) = &asked[0] else {
        panic!("{asked:?}")
    };
    assert_eq!(entry.quantity, Decimal::from(3));
    assert_eq!(entry.stop_points, Some(Decimal::TEN));
    assert_eq!(
        (order.asked, order.admitted),
        (Decimal::from(4), Decimal::from(3))
    );
    assert_eq!(order.bracket.parts().count(), 3, "the bare one is gone");
    assert_eq!(*locks.told.borrow(), [(order.id, "sent 3 1".to_owned())]);
}

/// The stops the locks were told of the last order asked about, with their sizes.
fn told_stops(locks: &StandIn) -> Vec<(Decimal, Option<Decimal>)> {
    let asked = locks.asked.borrow();
    let (_, order) = asked.last().expect("asked");
    (order.bracket.fitted_parts(order.admitted).into_iter())
        .map(|part| (part.quantity.unwrap_or_default(), part.stop_loss))
        .collect()
}

/// #2823: such a part would cover contracts held before, unknown to the locks.
#[test]
fn a_ladder_part_beyond_the_orders_size_never_goes_untold() {
    let one = Decimal::ONE;
    for beyond in [Some(80), None] {
        let dir = ScratchDir::new("order-locks-beyond");
        let (mut account, _) = account_under(&dir, LockRules::default());
        let two = OrderIntent::market(Side::Buy, Decimal::TWO);
        let two = two.with_bracket(rungs(&[Some(90), Some(91)]));
        account.try_place_intent(two).expect("it goes");
        account.on_trade(&print(1, 100));
        let locks = beside(&mut account, Ok(Answer::Pass));
        let add = OrderIntent::market(Side::Buy, one).with_bracket(rungs(&[Some(95), beyond]));
        account.try_place_intent(add).expect("the add goes");
        assert_eq!(
            told_stops(&locks),
            [(one, Some(Decimal::from(95)))],
            "{beyond:?}"
        );
        let words = account.take_lock_words();
        assert!(words[0].text.contains("beyond its size"), "{words:?}");
        account.on_trade(&print(2, 100));
        let guards: Vec<_> = (account.working_orders().iter())
            .filter(|order| order.role == quantick_trading::OrderRole::StopLoss)
            .map(|order| (order.quantity, order.price))
            .collect();
        assert_eq!(guards.len(), 1);
        assert_eq!(
            guards[0],
            (Decimal::from(3), Some(Decimal::from(95))),
            "all three stop where the locks were told"
        );
    }
}

/// Of three contracts the trading lock leaves two and a script one.
#[test]
fn a_part_beyond_the_size_stays_out_of_a_trimmed_order_too() {
    let dir = ScratchDir::new("order-locks-beyond-trim");
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::TWO;
    let (mut account, _) = account_under(&dir, rules);
    let locks = beside(&mut account, trim(1));
    let ladder = rungs(&[Some(93), Some(94), Some(95), Some(80)]);
    let three = OrderIntent::market(Side::Buy, Decimal::from(3)).with_bracket(ladder);
    account.try_place_intent(three).expect("it goes trimmed");
    assert_eq!(
        told_stops(&locks),
        [94, 95].map(|stop| (Decimal::ONE, Some(Decimal::from(stop))))
    );
    account.on_trade(&print(1, 100));
    let stops: Vec<_> = (account.working_orders().iter())
        .filter(|order| order.role == quantick_trading::OrderRole::StopLoss)
        .map(|order| (order.quantity, order.price))
        .collect();
    assert_eq!(
        stops,
        [95].map(|stop| (Decimal::ONE, Some(Decimal::from(stop))))
    );
}

/// One that rests has its ladder already: it stays as it is.
#[test]
fn a_resting_order_with_a_part_beyond_its_size_is_not_moved_or_loosened() {
    let dir = ScratchDir::new("order-locks-beyond-resting");
    let (mut account, _) = account_under(&dir, LockRules::default());
    let price = Decimal::from(90);
    let beyond = rungs(&[Some(80), None]);
    let rest = OrderIntent::limit(Side::Buy, Decimal::ONE, price).with_bracket(beyond);
    account
        .try_place_intent(rest)
        .expect("nobody else is asked");
    let locks = beside(&mut account, Ok(Answer::Pass));
    let id = working(&account);
    assert!(account.amend_order_price(id, Decimal::from(91)).is_empty());
    let farther = rungs(&[Some(70), None]);
    let refused = account.set_order_bracket(id, farther).expect_err("refused");
    assert!(refused.sentence.contains("beyond its size"), "{refused:?}");
    assert!(locks.asked.borrow().is_empty());
    let words = account.take_lock_words();
    assert_eq!(words.len(), 2, "{words:?}");
    // Nor is the part beyond its size moved farther behind a stop that stays;
    // closer it goes.
    account
        .set_order_bracket(id, rungs(&[Some(80), Some(85)]))
        .expect("a stop where none was");
    let refused = account
        .set_order_bracket(id, rungs(&[Some(80), Some(82)]))
        .expect_err("refused");
    assert!(refused.sentence.contains("beyond its size"), "{refused:?}");
    account
        .set_order_bracket(id, rungs(&[Some(80), Some(86)]))
        .expect("closer");
    // Another size of a part changes what the others cover.
    let mut parts: Vec<_> = (rungs(&[Some(80), Some(86)]).parts().copied()).collect();
    parts[1].quantity = Some(Decimal::from(5));
    let sized = Bracket::ladder(&parts).expect("a ladder");
    let refused = account.set_order_bracket(id, sized).expect_err("refused");
    assert!(refused.sentence.contains("beyond its size"), "{refused:?}");
    // Nor is it given one, no farther than its stop is.
    let fits = rungs(&[Some(80)]);
    let long = rungs(&[Some(80), Some(80)]);
    account.set_order_bracket(id, fits).expect("tighter");
    let refused = account.set_order_bracket(id, long).expect_err("given one");
    assert!(refused.sentence.contains("beyond its size"), "{refused:?}");
    // Its ladder within its size, it moves again.
    account
        .set_order_bracket(id, rungs(&[Some(80)]))
        .expect("nothing farther");
    assert!(!account.amend_order_price(id, Decimal::from(91)).is_empty());
}

#[test]
fn a_trim_keeps_the_stops_and_is_judged_again() {
    // Four asked, a bare contract first; the trading lock leaves `native`, the
    // locks beside it `to`, and `rests` are the stops that go with it.
    let cases: [(i64, i64, &[i64]); 3] = [(4, 3, &[93, 94, 95]), (3, 2, &[94, 95]), (3, 1, &[95])];
    for (native, to, rests) in cases {
        let dir = ScratchDir::new("order-locks-trim");
        let mut rules = LockRules::default();
        rules.max_size.enabled = true;
        rules.max_size.contracts = Decimal::from(native);
        let (mut account, _) = account_under(&dir, rules);
        let _locks = beside(&mut account, trim(to));
        let stops = [None, Some(93), Some(94), Some(95)];
        let four = OrderIntent::market(Side::Buy, Decimal::from(4)).with_bracket(rungs(&stops));
        account.try_place_intent(four).expect("it goes trimmed");
        let toast = account.take_toast().unwrap_or_default();
        assert_eq!(toast, format!("SIM: only {to}"));
        account.on_trade(&print(1, 100));
        assert_eq!(held(&account), to);
        let mut left: Vec<i64> = (account.working_orders().iter())
            .filter(|order| order.role == quantick_trading::OrderRole::StopLoss)
            .map(|order| i64::try_from(order.price.expect("priced")).expect("whole"))
            .collect();
        left.sort_unstable();
        assert_eq!(left, rests, "{native} then {to}");
    }
}

#[test]
fn both_locks_words_on_a_trimmed_order_are_read() {
    let dir = ScratchDir::new("order-locks-again");
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules.mode = LockMode::Warn;
    let (mut account, _) = account_under(&dir, rules);
    let locks = beside(&mut account, trim(1));
    let two = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(stopped(80));
    account.try_place_intent(two).expect("it only warns");
    let toast = account.take_toast().unwrap_or_default();
    assert!(toast.starts_with("SIM: only 1; "), "both are read: {toast}");
    assert_eq!(locks.told.borrow()[0].1, "sent 1 1");
}

#[test]
fn a_reversal_trimmed_to_what_it_closes_closes() {
    let dir = ScratchDir::new("order-locks-reverse");
    let mut account = long_two(&dir, LockRules::default());
    let locks = beside(&mut account, trim(2));
    (account.try_reverse_position(Bracket::none())).expect("the close goes");
    account.on_trade(&print(2, 100));
    assert_eq!(held(&account), 0);
    assert!(locks.told.borrow()[0].1.starts_with("sent 2 "));
    // The trading lock leaves only the close: nobody is asked about it.
    let mut account = long_two(&dir, LockRules::default());
    let mut rules = LockRules::default();
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::ZERO;
    let lock = LockHandle::new(crate::trading_lock::TradingLock::new(rules, None));
    let day = quantick_engine::civil::CivilDate::from_ymd(2026, 12, 3);
    lock.tell(0, day, crate::trading_lock::ClockTime::hm(9, 0));
    account.set_trading_lock(lock);
    let locks = beside(&mut account, Err(Failure::Late));
    let sent = account.try_reverse_position(Bracket::none());
    let went = sent.map(drop).map_err(|why| why.sentence());
    account.on_trade(&print(3, 100));
    assert_eq!((went, held(&account)), (Ok(()), 0));
    assert!(locks.asked.borrow().is_empty());
}

#[test]
fn a_flat_only_order_against_the_position_asks() {
    let dir = ScratchDir::new("order-locks-flat-only");
    let mut account = long_two(&dir, LockRules::default());
    let locks = beside(&mut account, refuse());
    let order = Command::PlaceLimit {
        side: Side::Sell,
        quantity: Decimal::ONE,
        price: Decimal::from(120),
        bracket: Bracket::none(),
        cancel_at: None,
        flat_only: true,
    };
    let refused = by_strategy(&mut account, order).expect_err("it opens once flat");
    assert!(refused.contains(STRATEGY_ENTRY_LOCKED), "{refused}");
    let asked = locks.asked.borrow();
    assert!(matches!(asked[0].0, Ask::Entry(entry) if entry.reducing.is_zero()));
}

/// #2831: told the position, a lock would take it for the close it never is.
#[test]
fn a_flat_only_order_is_told_flat_however_it_is_changed() {
    let price = |points: i64| Decimal::from(points);
    for flat_only in [true, false] {
        let dir = ScratchDir::new("order-locks-flat-only-moved");
        let mut account = long_two(&dir, LockRules::default());
        let locks = beside(&mut account, Ok(Answer::Pass));
        let order = Command::PlaceLimit {
            side: Side::Sell,
            quantity: price(3),
            price: price(120),
            bracket: stopped(125),
            cancel_at: None,
            flat_only,
        };
        by_strategy(&mut account, order).expect("it rests");
        let resting = account.working_orders().iter();
        let id = resting.map(|order| order.id).max().expect("one rests");
        assert!(!account.amend_order_price(id, price(110)).is_empty());
        (account.set_order_bracket(id, stopped(130))).expect("nobody refuses");
        let asked = locks.asked.borrow();
        let kinds = asked.iter().map(|(_, order)| order.kind);
        let loosened = QuestionKind::StopLoosened(BracketTarget::Order(id));
        assert!(kinds.eq([QuestionKind::Entry, QuestionKind::Reprice(id), loosened]));
        for (_, order) in asked.iter() {
            let position = order.position.as_ref().expect("known");
            assert_eq!(position.is_none(), flat_only, "{:?}", order.kind);
        }
    }
}

#[test]
fn a_ladders_own_stop_asks_when_it_is_moved_away_alone() {
    let dir = ScratchDir::new("order-locks-leg");
    let (mut account, _) = account_under(&dir, LockRules::default());
    let two =
        OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(rungs(&[Some(90), Some(95)]));
    account.try_place_intent(two).expect("it goes");
    account.on_trade(&print(1, 100));
    account.on_trade(&print(2, 98));
    let leg = |account: &PaperAccount, at: i64| {
        let mut orders = account.working_orders().iter();
        let leg = orders.find(|order| order.price == Some(Decimal::from(at)));
        leg.map(|leg| leg.id)
    };
    let locks = beside(&mut account, refuse());
    let nearer = leg(&account, 90).expect("a rung");
    let _ = account.amend_order_price(nearer, Decimal::from(92));
    assert!(locks.asked.borrow().is_empty(), "closer never asks");
    assert!(leg(&account, 92).is_some());
    let farther = leg(&account, 95).expect("a rung");
    let _ = account.amend_order_price(farther, Decimal::from(85));
    assert!(leg(&account, 95).is_some(), "it stays");
    let asked = locks.asked.borrow();
    let own = Decimal::from(-4);
    assert!(
        matches!(asked[0].0, Ask::LooserStop { own: told, .. } if told == own),
        "told what the position is losing, as the trading lock is"
    );
    assert_eq!(asked[0].1.bracket.parts().count(), 1);
    let target = BracketTarget::Order(farther);
    assert_eq!(asked[0].1.kind, QuestionKind::StopLoosened(target));
}

#[test]
fn a_trimmed_new_price_is_refused_and_told() {
    let dir = ScratchDir::new("order-locks-reprice");
    let mut account = long_two(&dir, LockRules::default());
    let locks = beside(&mut account, trim(1));
    let id = working(&account);
    assert!(account.amend_order_price(id, Decimal::from(81)).is_empty());
    let toast = account.take_toast().unwrap_or_default();
    assert!(
        toast.contains("a working order of 2 goes whole or not at all"),
        "{toast}"
    );
    assert!(toast.contains("only 1"), "{toast}");
    let told = locks.told.borrow();
    assert!(
        told.len() == 1 && told[0].1.starts_with("refused: "),
        "{told:?}"
    );
}

/// #2758: an exit still resting once the position is gone is asked about, once.
#[test]
fn an_exit_left_resting_asks_as_the_entry_it_has_become() {
    for (said, stays) in [
        (Ok(Answer::Pass), true),
        (refuse(), false),
        (trim(1), false),
        (Err(Failure::Late), false),
    ] {
        let dir = ScratchDir::new("order-locks-left");
        let mut account = long_two(&dir, LockRules::default());
        let _ = account.cancel_order(working(&account));
        let locks = beside(&mut account, said.clone());
        let sell = OrderIntent::limit(Side::Sell, Decimal::TWO, Decimal::from(105));
        account.try_place_intent(sell).expect("it only reduces");
        let id = working(&account);
        let _ = account.close_position();
        // The same print takes the position and reaches the order.
        account.on_trade(&print(2, 106));
        assert_eq!(held(&account), 0, "{said:?}: it waits for the answer");
        assert_eq!(account.working_orders().len(), usize::from(stays));
        {
            let asked = locks.asked.borrow();
            assert_eq!(asked.len(), 1, "{said:?}");
            assert_eq!(asked[0].1.kind, QuestionKind::Reprice(id));
            let told = locks.told.borrow();
            let sent = told.first().is_some_and(|(_, what)| what == "sent 2 0");
            assert_eq!(sent, stays, "{said:?}: {told:?}");
        }
        account.on_trade(&print(3, 106));
        assert_eq!(held(&account), if stays { -2 } else { 0 }, "{said:?}");
        assert_eq!(locks.asked.borrow().len(), 1, "{said:?}: asked once");
    }
}

/// #2767: let go, it is not asked about again while an entry on its way has
/// opened nothing against it yet.
#[test]
fn an_exit_let_go_is_not_asked_about_again_for_an_entry_on_its_way() {
    let dir = ScratchDir::new("order-locks-once");
    let mut account = long_two(&dir, LockRules::default());
    let _ = account.cancel_order(working(&account));
    let locks = beside(&mut account, Ok(Answer::Pass));
    let sell = OrderIntent::limit(Side::Sell, Decimal::TWO, Decimal::from(120));
    account.try_place_intent(sell).expect("it only reduces");
    let _ = account.close_position();
    account.on_trade(&print(2, 100));
    assert_eq!(locks.asked.borrow().len(), 1, "with nothing left to reduce");
    // Short 3, then a buy on its way against it.
    let short = OrderIntent::market(Side::Sell, Decimal::from(3));
    account.try_place_intent(short).expect("let go");
    account.on_trade(&print(3, 100));
    let buy = OrderIntent::market(Side::Buy, Decimal::ONE);
    account.try_place_intent(buy).expect("it reduces");
    account.watch_reductions();
    account.on_trade(&print(4, 100));
    let asked = locks.asked.borrow();
    let again = (asked.iter()).filter(|(_, asked)| matches!(asked.kind, QuestionKind::Reprice(_)));
    assert_eq!(again.count(), 1, "{asked:?}");
}

/// Asked about beside a close on its way, it opens on the print of that close.
#[test]
fn an_order_beside_a_close_is_asked_about_once_and_fills_with_it() {
    let dir = ScratchDir::new("order-locks-beside-close");
    let mut account = long_two(&dir, LockRules::default());
    let locks = beside(&mut account, Ok(Answer::Pass));
    let _ = account.close_position();
    let sell = OrderIntent::market(Side::Sell, Decimal::TWO);
    account.try_place_intent(sell).expect("it may open");
    account.on_trade(&print(2, 100));
    assert_eq!(held(&account), -2);
    account.on_trade(&print(3, 100));
    assert_eq!(locks.asked.borrow().len(), 1);
}

/// #2758: a stop moved back within a profit risks nothing of the day, so the
/// trading lock leaves it alone; the locks beside are asked.
#[test]
fn a_stop_moved_back_within_a_profit_asks_here_alone() {
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::ONE;
    let one: Door = |account| {
        let sent = account.set_position_bracket(Some(Decimal::from(105)), None);
        sent.map(drop).map_err(|why| why.sentence)
    };
    let rung: Door = |account| {
        let mut legs = account.working_orders().iter();
        let stop = legs.find(|leg| leg.role == quantick_trading::OrderRole::StopLoss);
        let id = stop.expect("a rung").id;
        let went = !account.amend_order_price(id, Decimal::from(105)).is_empty();
        toasted(account, went)
    };
    for (name, bracket, door) in [
        ("one stop", stopped(90), one),
        ("a rung", rungs(&[Some(90), Some(95)]), rung),
    ] {
        for said in [None, Some(Ok(Answer::Pass)), Some(refuse())] {
            let dir = ScratchDir::new("order-locks-profit");
            let (mut account, _) = account_under(&dir, LockRules::default());
            let two = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(bracket);
            account.try_place_intent(two).expect("it goes");
            account.on_trade(&print(1, 100));
            account.on_trade(&print(2, 120));
            let trailed = Some(Decimal::from(115));
            let legs: Vec<_> = (account.working_orders().iter())
                .filter(|leg| leg.role == quantick_trading::OrderRole::StopLoss)
                .map(|leg| leg.id)
                .collect();
            if legs.is_empty() {
                (account.set_position_bracket(trailed, None)).expect("closer");
            }
            for leg in legs {
                let _ = account.amend_order_price(leg, Decimal::from(115));
            }
            let (_, lock) = account_under(&dir, rules.clone());
            account.set_trading_lock(lock);
            let locks = said.clone().map(|said| beside(&mut account, said));
            let went = door(&mut account);
            assert_eq!(went.is_ok(), said != Some(refuse()), "{name}: {went:?}");
            if let Some(locks) = locks {
                assert_eq!(locks.asked.borrow().len(), 1, "{name}");
            }
        }
    }
}

/// Neither the close of a contract whose stop the price had passed when it
/// filled, nor the one stop that then guards the rest, waits for a word here.
#[test]
fn a_stop_passed_at_the_fill_closes_without_asking() {
    let dir = ScratchDir::new("order-locks-passed-stop");
    let (mut account, _) = account_under(&dir, LockRules::default());
    let hundred = Decimal::from(100);
    let held_by = rungs(&[Some(90), Some(85)]);
    assert!(account.market(Side::Buy, hundred, held_by, &env(2)));
    account.on_trade(&print(1, 100));
    let add = rungs(&[Some(80), Some(96)]);
    assert!(account.market(Side::Buy, hundred, add, &env(2)));
    let locks = beside(&mut account, refuse());
    account.on_trade(&print(2, 93));
    account.on_trade(&print(3, 93));
    assert_eq!(held(&account), 3);
    let position = account.venue().position().expect("open");
    assert_eq!(position.stop_loss, Some(Decimal::from(90)));
    assert!(locks.asked.borrow().is_empty());
}

#[test]
fn what_stands_beside_the_trading_lock_is_only_on_the_buttons() {
    let dir = ScratchDir::new("order-locks-standing");
    let mut account = long_two(&dir, LockRules::default());
    let desk = crate::desk::Desk::default();
    let warn = Ok(Answer::Warn(reason("careful")));
    for (said, held, warned) in [
        (refuse(), true, false),
        (warn, false, true),
        (trim(1), false, false),
    ] {
        let locks = beside(&mut account, said);
        let bar = desk.trade_bar(&account, "");
        let blocked = held.then_some("locked by your stand-in rule - not now");
        assert_eq!((bar.blocked.as_deref(), bar.rule_locked), (blocked, held));
        let warning = "lock warning - your stand-in rule - careful";
        assert_eq!(
            bar.buy.hover.starts_with(warning),
            warned,
            "{}",
            bar.buy.hover
        );
        assert!(matches!(account.lock_standing(), Answer::Pass));
        assert!(locks.asked.borrow().is_empty(), "no order");
    }
}

/// `said`, by a lock script.
fn by_script(mut said: Said) -> Said {
    if let Ok(Answer::Refuse(said) | Answer::Warn(said) | Answer::Trim { note: said, .. }) =
        &mut said
    {
        said.rule = SCRIPT_LOCK;
    }
    said
}

/// The strip's words since the last take.
fn strip(account: &mut PaperAccount) -> Vec<(String, Level)> {
    let words = account.take_lock_words().into_iter();
    words.map(|word| (word.text, word.level)).collect()
}

#[test]
fn a_lock_scripts_word_is_said_once_on_the_strip_and_never_as_the_toast() {
    let warn = || Ok(Answer::Warn(reason("careful")));
    for (said, text, level) in [
        (refuse(), "not now", Level::Block),
        (warn(), "careful", Level::Warn),
    ] {
        for (name, door) in ENTRIES.iter().chain(&LOOSER_STOPS) {
            let dir = ScratchDir::new("order-locks-strip");
            let mut account = long_two(&dir, LockRules::default());
            let _ = beside(&mut account, by_script(said.clone()));
            let _ = door(&mut account);
            let words = strip(&mut account);
            // A strategy tries again at every print: its refusal stays silent.
            if name.contains("strategy") && level == Level::Block {
                assert!(words.is_empty(), "{name}: {words:?}");
            } else {
                assert_eq!(words, [(text.to_owned(), level)], "{name}");
            }
            let toast = account.take_toast().unwrap_or_default();
            assert!(!toast.contains(text), "{name}: {toast}");
        }
    }
}

#[test]
fn a_toasting_door_leaves_a_scripts_refusal_to_the_strip() {
    let dir = ScratchDir::new("order-locks-strip-doors");
    let mut account = long_two(&dir, LockRules::default());
    let _ = beside(&mut account, by_script(refuse()));
    account.reverse_position(Bracket::none());
    let _ = account.place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    let once = ("not now".to_owned(), Level::Block);
    assert_eq!(strip(&mut account), [once.clone(), once]);
    assert_eq!(account.take_toast(), None);
}

#[test]
fn a_scripts_trim_leaves_the_fill_its_toast_and_is_dropped_with_a_rejected_order() {
    let dir = ScratchDir::new("order-locks-strip-trim");
    let mut account = long_two(&dir, LockRules::default());
    let _ = beside(&mut account, by_script(trim(1)));
    let two = || OrderIntent::market(Side::Buy, Decimal::TWO);
    account.try_place_intent(two()).expect("one goes");
    assert_eq!(strip(&mut account), [("only 1".to_owned(), Level::Info)]);
    account.on_trade(&print(2, 100));
    let toast = account.take_toast().unwrap_or_default();
    assert!(!toast.is_empty() && !toast.contains("only 1"), "{toast}");
    // A buy limit above the market is on the wrong side.
    let wrong = OrderIntent::limit(Side::Buy, Decimal::TWO, Decimal::from(200));
    let events = account.try_place_intent(wrong).expect("the venue answers");
    assert!(matches!(events[..], [VenueEvent::Rejected(_)]));
    assert!(strip(&mut account).is_empty());
    assert!(account.take_toast().is_some(), "the venue's reason");
}

#[test]
fn a_word_of_both_locks_is_the_scripts_and_the_oldest_of_many_goes_first() {
    let dir = ScratchDir::new("order-locks-strip-both");
    let mut rules = LockRules::default();
    rules.stop.enabled = true;
    rules.stop.max_points_per_contract = Decimal::TEN;
    rules.mode = LockMode::Warn;
    let (mut account, _) = account_under(&dir, rules);
    let _ = beside(&mut account, by_script(trim(1)));
    let two = OrderIntent::market(Side::Buy, Decimal::TWO).with_bracket(stopped(80));
    account.try_place_intent(two).expect("it only warns");
    let words = strip(&mut account);
    assert!(words[0].0.starts_with("only 1; "), "{words:?}");
    assert_eq!(words[0].1, Level::Warn, "the stronger of the two");
    let _ = beside(&mut account, by_script(refuse()));
    for quantity in 1..=9 {
        let buy = OrderIntent::market(Side::Buy, Decimal::from(quantity));
        assert!(account.try_place_intent(buy).is_err());
    }
    assert_eq!(strip(&mut account).len(), 8);
}

#[test]
fn what_a_lock_script_said_of_the_market_before_is_not_said_on_the_next() {
    use crate::report::SessionSource::{Live, Replay};
    let asks = YesNo {
        by: "risk.js".to_owned(),
        id: "pause".to_owned(),
        text: "Pause?".to_owned(),
        seconds: 10,
        yes: "Pause".to_owned(),
        no: "Not now".to_owned(),
        on_yes: Tighten::LockDay,
    };
    for (before, after) in [(Live, None), (Live, Some(Replay)), (Replay, Some(Replay))] {
        let dir = ScratchDir::new("order-locks-moved-on");
        let mut account = long_two(&dir, LockRules::default());
        account.set_session_source(before);
        let mut said = by_script(refuse());
        if let Ok(Answer::Refuse(why)) = &mut said {
            why.question = Some(Box::new(asks.clone()));
        }
        let _ = beside(&mut account, said);
        let _ = ENTRIES[0].1(&mut account);
        assert_eq!(account.outbox.lock_asks.len(), 1);
        match after {
            Some(source) => account.set_session_source(source),
            None => _ = account.set_symbol("OTHER"),
        }
        assert!(strip(&mut account).is_empty());
        assert!(account.take_lock_asks().is_empty());
    }
}
