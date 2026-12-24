//! A halt beside what an exit can meet: an order on its way, one still
//! listed, one in doubt, a Flatten that waits, a link or a login that goes.

use quantick_broker_mt5::wire::EXEC_SCHEMA_VERSION;
use quantick_trading::{BrokerVenue, TradingVenue};
use serde_json::json;

use super::desk::{Desk, Exit};
use super::exchange::Answer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Beside {
    Nothing,
    Limit,
    /// A Reverse the broker lists and does not fill.
    Listed,
    /// A Reverse with no clear answer: it never goes out, or this much later.
    Doubt(Option<i64>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    Nothing,
    Link { same: bool },
    Login,
    LogOut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flatten {
    No,
    Before,
    After,
}

fn hello(desk: &mut Desk, same: bool) {
    let instance = desk.exchange.new_session(same);
    desk.exchange.bridge.connect(&instance);
    desk.exchange.bridge.push(&json!({
        "type": "exec_hello", "schema": EXEC_SCHEMA_VERSION, "instance": instance,
        "halts_by_account": desk.exchange.by_account,
    }));
    desk.poll();
}

fn one(by_account: bool, beside: Beside, flatten: Flatten, then: Then) -> Result<(), String> {
    let mut desk = Desk::commented(2);
    desk.exchange.by_account = by_account;
    desk.exchange.bridge.disconnect();
    desk.poll();
    hello(&mut desk, true);
    desk.pump(100);
    match beside {
        Beside::Nothing => {}
        Beside::Limit => desk.limit(1),
        Beside::Listed => desk.order(-4),
        Beside::Doubt(late) => {
            desk.exchange.answers.push_back(Answer::Code(10012, late));
            desk.order(-4);
        }
    }
    desk.pump(100);
    if flatten == Flatten::Before {
        desk.exit(Exit::Flatten);
    }
    let events = desk.venue.halt();
    desk.said.extend(events);
    if flatten == Flatten::After {
        desk.exit(Exit::Flatten);
    }
    match then {
        Then::Nothing => {}
        Then::Link { same } => {
            desk.exchange.accept();
            desk.exchange.mute = true;
            desk.exchange.bridge.disconnect();
            desk.poll();
            desk.now += 2_000;
            desk.poll();
            hello(&mut desk, same);
        }
        Then::Login | Then::LogOut => {
            desk.exchange.accept();
            desk.exchange.other_login = then == Then::Login;
            desk.exchange.logged_out = then == Then::LogOut;
            let sweeps = desk.log().matches("sweep").count();
            for _ in 0..30 {
                desk.pump(100);
            }
            if desk.log().matches("sweep").count() != sweeps {
                return Err(format!("swept while away: {}", desk.log()));
            }
            let note = desk.venue.kill_bridge().note.unwrap_or_default();
            if then == Then::Login && !note.contains("1234567 at Broker-1") {
                return Err(format!("on the other account it says {note:?}"));
            }
            desk.exchange.other_login = false;
            desk.exchange.logged_out = false;
            desk.pump(100);
            desk.pump(100);
            let (net, shown) = (desk.exchange.net, desk.shown());
            if net != shown {
                return Err(format!("back, holds {net}, shown {shown}: {}", desk.log()));
            }
        }
    }
    for _ in 0..3 {
        desk.settle();
    }
    let (net, shown) = (desk.exchange.net, desk.shown());
    if net != 0 || shown != 0 || desk.venue.exit_waits() || desk.forgotten_orders() > 0 {
        let waits = desk.venue.exit_waits();
        return Err(format!(
            "holds {net}, shown {shown}, waits {waits}: {}",
            desk.log()
        ));
    }
    // Cleared, nothing is swept any more and the account trades again.
    let events = desk.venue.resume();
    desk.said.extend(events);
    desk.settle();
    if desk.doubts() > 0 {
        desk.ack()
            .map_err(|why| format!("no acknowledgement: {why}"))?;
    }
    desk.order(1);
    desk.settle();
    if desk.exchange.net != 1 || desk.shown() != 1 {
        return Err(format!(
            "cleared, no entry: {:?}, {}",
            desk.venue.entry_block(),
            desk.log()
        ));
    }
    Ok(())
}

#[test]
fn a_halt_ends_flat_beside_anything_on_its_way() {
    let mut wrong = Vec::new();
    for by_account in [true, false] {
        for beside in [
            Beside::Nothing,
            Beside::Limit,
            Beside::Listed,
            Beside::Doubt(None),
            Beside::Doubt(Some(1_000)),
            Beside::Doubt(Some(20_000)),
        ] {
            for flatten in [Flatten::No, Flatten::Before, Flatten::After] {
                for then in [
                    Then::Nothing,
                    Then::Link { same: true },
                    Then::Link { same: false },
                    Then::Login,
                    Then::LogOut,
                ] {
                    if let Err(why) = one(by_account, beside, flatten, then) {
                        wrong.push(format!(
                            "by account {by_account}, {beside:?}, Flatten {flatten:?}, {then:?}: {why}"
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
