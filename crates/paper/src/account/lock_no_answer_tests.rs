//! A lock that should be on and fails, at every door of an account on each
//! route: no entry and no stop moved away goes, each says why; every exit goes,
//! and none asks.

use std::cell::Cell;
use std::rc::Rc;

use super::*;
use crate::order_gate::tests::{Fake, failing};
use crate::plugin_api::{Ask, Failure, OrderGate, Question};

/// Counts what is asked of the gate about an order.
#[derive(Debug)]
struct Watched {
    gate: Fake,
    asked: Cell<usize>,
}

impl OrderGate for Watched {
    fn contract(&self) -> u32 {
        self.gate.contract()
    }

    fn judge(&self, question: &Question<'_>) -> Result<Answer, Failure> {
        let order = !matches!(question.ask, Ask::Standing);
        self.asked.set(self.asked.get() + usize::from(order));
        self.gate.judge(question)
    }
}

/// Four long at 100, stopped at 95 with a target at 120, and a buy working at 80
/// under its own stop, on the account a broker of that mode holds or on the
/// simulator; from then on `gate` answers.
fn held(dir: &ScratchDir, mode: LockMode, broker: Option<TradeMode>, gate: Fake) -> Held {
    let mut rules = LockRules {
        mode,
        ..LockRules::default()
    };
    rules.max_size.enabled = true;
    rules.max_size.contracts = Decimal::from(99);
    let (mut account, lock) = account_under(dir, rules);
    account.set_lock_asset("LOCKX");
    if let Some(mode) = broker {
        account.attach_broker(crate::fake_broker::broker(mode).0);
        account.seed(&print(0, 100));
    }
    let bracket = whole(Some(95), 120);
    assert!(account.market(Side::Buy, Decimal::from(100), bracket, &env(4)));
    account.on_trade(&print(1, 100));
    assert!(rest_buy(&mut account, 80, whole(Some(75), 120)));
    let _ = account.take_toast();
    let gate = Rc::new(Watched {
        gate,
        asked: Cell::new(0),
    });
    lock.answer_by(gate.clone());
    Held { account, gate }
}

struct Held {
    account: PaperAccount,
    gate: Rc<Watched>,
}

impl Held {
    /// What is held, its stop, and each order working with its price and stop.
    fn state(&self) -> String {
        let position = (self.account.venue().position())
            .map(|open| (open.side, open.quantity, open.stop_loss, open.take_profit));
        let orders: Vec<_> = (self.account.working_orders().iter())
            .map(|order| (order.id, order.side, order.quantity, order.price))
            .collect();
        format!("{position:?} {orders:?}")
    }
}

/// Whether the door says it let the order go.
type Act = fn(&mut PaperAccount) -> bool;

fn resting_buy(account: &PaperAccount) -> OrderId {
    let working = account.working_orders();
    let order = working
        .iter()
        .find(|order| order.price == Some(Decimal::from(80)));
    order.expect("the buy at 80").id
}

const ENTRIES: [(&str, Act); 9] = [
    ("market", |account| MARKET(account, Side::Buy, 1)),
    ("named", |account| NAMED(account, Side::Buy, 1)),
    ("resting", |account| RESTING(account, Side::Buy, 1)),
    ("over what is held", |account| {
        MARKET(account, Side::Sell, 5)
    }),
    ("reverse", |account| {
        account.try_reverse_position(Bracket::none()).is_ok()
    }),
    ("strategy", |account| STRATEGY(account, Side::Buy, 1)),
    ("reprice", |account| {
        let id = resting_buy(account);
        !account.amend_order_price(id, Decimal::from(85)).is_empty()
    }),
    ("stop moved away", |account| {
        let (stop, target) = (Decimal::from(90), Decimal::from(120));
        account
            .set_position_bracket(Some(stop), Some(target))
            .is_ok()
    }),
    ("stop taken off", |account| {
        account
            .set_position_bracket(None, Some(Decimal::from(120)))
            .is_ok()
    }),
];

/// Doors that must go; the state after a print says whether they did.
type Exit = (&'static str, fn(&mut PaperAccount));

const EXITS: [Exit; 10] = [
    ("close", |account| drop(account.close_position())),
    ("part of it", |account| {
        let quantity = Decimal::ONE;
        drop(account.dispatch(Command::ClosePartial { quantity }));
    }),
    ("market reduction", |account| {
        _ = MARKET(account, Side::Sell, 4)
    }),
    ("named reduction", |account| {
        _ = NAMED(account, Side::Sell, 2)
    }),
    ("resting reduction", |account| {
        _ = RESTING(account, Side::Sell, 2)
    }),
    ("cancel", |account| {
        let id = resting_buy(account);
        drop(account.cancel_order(id));
    }),
    ("tighter stop", |account| {
        let (stop, target) = (Decimal::from(97), Decimal::from(120));
        _ = account.set_position_bracket(Some(stop), Some(target));
    }),
    ("target", |account| {
        let (stop, target) = (Decimal::from(95), Decimal::from(110));
        _ = account.set_position_bracket(Some(stop), Some(target));
    }),
    ("flatten", |account| drop(account.flatten_by_hand())),
    ("kill switch", |account| {
        account.halt_all();
        drop(account.flatten());
    }),
];

const ROUTES: [Option<TradeMode>; 3] = [None, Some(TradeMode::Demo), Some(TradeMode::Real)];

#[test]
fn a_failing_lock_refuses_every_entry_and_never_an_exit_on_each_route() {
    for mode in [LockMode::Refuse, LockMode::Warn] {
        for broker in ROUTES {
            for failure in 0..failing().len() {
                let of = |failure: usize| {
                    let mut gates = failing().into_iter();
                    gates.nth(failure).expect("one of them")
                };
                for (door, act) in ENTRIES {
                    if broker.is_some() && door == "strategy" {
                        continue; // It trades the simulator only.
                    }
                    let (gate, words) = of(failure);
                    let name = format!("{door} {mode:?} {broker:?} {words}");
                    let dir = ScratchDir::new("account-lock-no-answer");
                    let mut held = held(&dir, mode, broker, gate);
                    let before = held.state();
                    assert!(!act(&mut held.account), "{name}: it went");
                    held.account.on_trade(&print(2, 100));
                    assert_eq!(held.state(), before, "{name}");
                    let standing = held.account.lock_standing();
                    let Answer::Refuse(why) = standing else {
                        panic!("{name}: {standing:?}");
                    };
                    assert!(why.sentence.contains(words), "{name}: {why:?}");
                    if matches!(door, "market" | "resting" | "reprice") {
                        let toast = held.account.take_toast().unwrap_or_default();
                        assert!(toast.contains(words), "{name}: {toast}");
                    }
                }
                for (door, act) in EXITS {
                    let (gate, words) = of(failure);
                    let name = format!("{door} {mode:?} {broker:?} {words}");
                    let dir = ScratchDir::new("account-lock-no-answer");
                    let mut held = held(&dir, mode, broker, gate);
                    let before = held.state();
                    act(&mut held.account);
                    held.account.on_trade(&print(2, 100));
                    assert_ne!(held.state(), before, "{name}: nothing changed");
                    assert_eq!(held.gate.asked.get(), 0, "{name}: the lock was asked");
                }
            }
        }
    }
}
