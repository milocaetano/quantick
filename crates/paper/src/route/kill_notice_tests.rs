//! What the window says while the kill switch is on, over a broker double
//! whose account is 51234567 at XPMT5-PRD.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::{Mismatch, MismatchKind};

use super::*;

fn account(login: u64) -> HaltedAccount {
    HaltedAccount {
        login,
        server: "XPMT5-PRD".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    }
}

/// The halt pressed on the account logged in, confirmed, nothing open.
fn done(script: &mut Script) {
    script.halted_on = vec![account(51_234_567)];
    script.kill.held_here = true;
}

fn mismatch(kind: MismatchKind) -> Mismatch {
    Mismatch {
        symbol: "WDOF27".to_owned(),
        ticket: None,
        kind,
    }
}

/// What a script does to the broker, what is then said of it, and why the
/// switch may not be cleared.
type Case = (
    &'static str,
    fn(&mut Script),
    KillState,
    &'static str,
    Option<&'static str>,
);

#[test]
fn the_broker_is_called_closed_only_when_it_was_read_there() {
    use KillState::{Closing, NotClosed, NotConfirmed, NotKnown, NothingOpen, OtherAccount};
    let nothing = "Quantick has nothing open on the REAL account.";
    let unknown = "What is open on the REAL account is not known: check the terminal.";
    let closing = Some("Not yet: positions are still being closed.");
    let other = Some("Log in to that account first: it is not confirmed flat.");
    let not_known = Some("Not yet: what is open at the broker is not known. Check the terminal.");
    let cases: [Case; 16] = [
        ("done", |_| {}, NothingOpen, nothing, None),
        (
            "an older bridge, which sweeps any account",
            |script| script.halted_on.clear(),
            NothingOpen,
            nothing,
            None,
        ),
        (
            "not closed in time",
            |script| {
                script.kill.open_elsewhere = true;
                script.kill.late = true;
            },
            NotClosed,
            "Something on the REAL account is still not closed: check the terminal.",
            closing,
        ),
        (
            "two accounts",
            |script| script.halted_on.push(account(7)),
            NothingOpen,
            "Quantick has nothing open on the REAL account. It is on for another account too.",
            None,
        ),
        (
            "pressed on the demo account of the same login and server",
            |script| {
                script.halted_on[0].trade_mode = quantick_trading::TradeMode::Demo;
                script.kill.held_here = false;
            },
            OtherAccount,
            "At the broker it is for another account, not the REAL account logged in.",
            other,
        ),
        (
            "not confirmed",
            |script| script.kill.held_here = false,
            NotConfirmed,
            "The REAL account has not confirmed it yet: check the terminal.",
            not_known,
        ),
        (
            "another account",
            |script| {
                script.halted_on = vec![account(7)];
                script.kill.held_here = false;
            },
            OtherAccount,
            "At the broker it is for another account, not the REAL account logged in.",
            other,
        ),
        (
            "no account named",
            |script| {
                script.halted_on.clear();
                script.kill.held_here = false;
            },
            NotKnown,
            "The broker account it is for is not known.",
            not_known,
        ),
        (
            "link lost",
            |script| script.link = Some(LinkState::Lost),
            NotKnown,
            "No link with the broker, what is open there is not known: check the terminal.",
            Some("Not yet: there is no link with the broker."),
        ),
        (
            "logged out",
            |script| script.logged_out = true,
            NotKnown,
            "No broker account can be read: what is open there is not known.",
            not_known,
        ),
        (
            "not read",
            |script| script.unread = true,
            NotKnown,
            unknown,
            not_known,
        ),
        (
            "position unknown",
            |script| script.position_unknown = true,
            NotKnown,
            unknown,
            not_known,
        ),
        (
            "account unread",
            |script| script.reconcile.account_unread = true,
            NotKnown,
            unknown,
            not_known,
        ),
        (
            "the book disagrees",
            |script| {
                let kind = MismatchKind::PositionUnbooked {
                    broker: Decimal::ONE,
                };
                script.reconcile.mismatches = vec![mismatch(kind)];
            },
            NotKnown,
            unknown,
            not_known,
        ),
        (
            "the comparison waits",
            |script| script.reconcile.paused = true,
            NotKnown,
            unknown,
            not_known,
        ),
        (
            "open on another symbol",
            |script| script.kill.open_elsewhere = true,
            Closing,
            "Positions and orders on the REAL account are being closed.",
            closing,
        ),
    ];
    let tabs = Tabs::new();
    let charts: Vec<_> = tabs.accounts.values().collect();
    for (name, change, state, words, refused) in cases {
        let (mut venue, script) = broker(TradeMode::Real);
        let _ = venue.halt();
        done(&mut script.borrow_mut());
        change(&mut script.borrow_mut());
        let read = KillNotice::read(true, true, Some(&*venue), charts[0], &charts, false);
        let notice = read.expect(name);
        assert_eq!(notice.state, state, "{name}");
        let lead = "Kill switch on: orders are blocked. Simulated is flat.";
        assert_eq!(notice.sentence, format!("{lead} {words}"), "{name}");
        let row = notice.row.expect("on");
        let off = refused.map_or(RowState::Enabled, |_| RowState::Off);
        assert_eq!(row.state, off, "{name}");
        assert_eq!(row.subs.first().map(String::as_str), refused, "{name}");
    }
}

#[test]
fn the_simulator_alone_says_closing_until_the_next_trade_then_flat() {
    let mut tabs = Tabs::new();
    let read = |tabs: &Tabs, tripped| {
        let charts: Vec<_> = tabs.accounts.values().collect();
        KillNotice::read(tripped, false, None, charts[1], &charts, false)
    };
    go_long(tabs.active());
    assert_eq!(read(&tabs, false), None, "off, nothing is said");
    tabs.active().halt_sim();
    let closing = read(&tabs, true).expect("on");
    assert_eq!(closing.state, KillState::Closing, "of any chart");
    let row = closing.row.expect("on");
    assert_eq!(row.subs, ["Not yet: positions are still being closed."]);
    assert_eq!(
        closing.sentence,
        "Kill switch on: orders are blocked. Simulated positions close at the next trade."
    );
    tabs.active().on_trade(&print(2, 100));
    let flat = read(&tabs, true).expect("on for as long as it stands");
    assert_eq!(flat.status, "kill switch on · orders blocked · flat");
    assert_eq!(
        flat.sentence,
        "Kill switch on: orders are blocked. Simulated is flat."
    );
}

#[test]
fn a_halt_the_broker_alone_holds_never_says_that_the_simulator_is_blocked() {
    let (mut venue, script) = broker(TradeMode::Real);
    let _ = venue.halt();
    done(&mut script.borrow_mut());
    let tabs = Tabs::new();
    let charts: Vec<_> = tabs.accounts.values().collect();
    let notice =
        KillNotice::read(false, true, Some(&*venue), charts[0], &charts, false).expect("on");
    assert_eq!(
        notice.status,
        "kill switch on for the REAL account · quantick has nothing open"
    );
    assert_eq!(
        notice.sentence,
        "Kill switch on for the REAL account: orders there are blocked. Quantick has nothing open on the REAL account."
    );
}

#[test]
fn a_broker_chart_says_closing_then_flat_and_names_the_simulator_only_while_open() {
    let (_desk, mut tabs, script) = armed(TradeMode::Demo);
    go_long(tabs.active());
    done(&mut script.borrow_mut());
    tabs.active().halt_all();
    let read = |tabs: &Tabs| {
        let charts: Vec<_> = tabs.accounts.values().collect();
        KillNotice::read(true, true, charts[0].broker(), charts[0], &charts, false).expect("on")
    };
    let closing = read(&tabs);
    assert_eq!(closing.state, KillState::Closing);
    let why = |notice: KillNotice| notice.row.expect("on").subs;
    assert_eq!(
        why(closing.clone()),
        ["Not yet: positions are still being closed."]
    );
    script.borrow_mut().flat = true;
    let sent = ["Not yet: a close may still fill. Check the terminal."];
    assert_eq!(
        why(read(&tabs)),
        sent,
        "gone from the list, the close not done"
    );
    script.borrow_mut().flat = false;
    assert_eq!(
        closing.sentence,
        "Kill switch on: orders are blocked. Positions and orders on the DEMO account are being closed."
    );
    tabs.active().on_trade(&print(2, 100));
    assert_eq!(
        read(&tabs).sentence,
        "Kill switch on: orders are blocked. Quantick has nothing open on the DEMO account."
    );
}
