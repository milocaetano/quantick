//! What the window says while the kill switch is on, over a broker double
//! whose account is 51234567 at XPMT5-PRD.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::{Mismatch, MismatchKind, SymbolSummary};

use super::*;

fn account(login: u64) -> HaltedAccount {
    HaltedAccount {
        login,
        server: "XPMT5-PRD".to_owned(),
    }
}

/// The halt pressed on the account logged in, confirmed, nothing open.
fn done(script: &mut Script) {
    script.halted_on = vec![account(51_234_567)];
    script.halt_confirmed = true;
    script.foreign = Some((0, 0));
}

fn mismatch(kind: MismatchKind) -> Mismatch {
    Mismatch {
        symbol: "WDOF27".to_owned(),
        ticket: None,
        kind,
    }
}

/// What a script does to the broker, and what is then said of it.
type Case = (&'static str, fn(&mut Script), KillState, &'static str);

#[test]
fn the_broker_is_called_flat_only_when_everything_was_read_there() {
    use KillState::{Closing, Flat, NotConfirmed, NotKnown, OtherAccount};
    let unknown = "What is open on the REAL account is not known: check the terminal.";
    let cases: [Case; 13] = [
        ("done", |_| {}, Flat, "The REAL account is flat."),
        (
            "another robot's position",
            |script| script.foreign = Some((1, 0)),
            Flat,
            "Quantick has nothing open on the REAL account.",
        ),
        (
            "two accounts",
            |script| script.halted_on.push(account(7)),
            Flat,
            "The REAL account is flat. It is on for another account too.",
        ),
        (
            "not confirmed",
            |script| script.halt_confirmed = false,
            NotConfirmed,
            "The REAL account has not confirmed it yet: check the terminal.",
        ),
        (
            "another account",
            |script| script.halted_on = vec![account(7)],
            OtherAccount,
            "At the broker it is for another account, not the REAL account logged in.",
        ),
        (
            "no account named",
            |script| script.halted_on.clear(),
            NotKnown,
            "The broker account it is for is not known.",
        ),
        (
            "link lost",
            |script| script.link = Some(LinkState::Lost),
            NotKnown,
            "There is no link with the broker: what is open there is not known.",
        ),
        (
            "logged out",
            |script| script.logged_out = true,
            NotKnown,
            "The terminal names no account: what is open there is not known.",
        ),
        ("not read", |script| script.unread = true, NotKnown, unknown),
        (
            "position unknown",
            |script| script.position_unknown = true,
            NotKnown,
            unknown,
        ),
        (
            "account unread",
            |script| script.reconcile.account_unread = true,
            NotKnown,
            unknown,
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
        ),
        (
            "open on another symbol",
            |script| {
                let kind = MismatchKind::ExposureElsewhere(SymbolSummary::default());
                script.reconcile.mismatches = vec![mismatch(kind)];
            },
            Closing,
            "Positions and orders on the REAL account are being closed.",
        ),
    ];
    let tabs = Tabs::new();
    let charts: Vec<_> = tabs.accounts.values().collect();
    for (name, change, state, words) in cases {
        let (mut venue, script) = broker(TradeMode::Real);
        let _ = venue.halt();
        done(&mut script.borrow_mut());
        change(&mut script.borrow_mut());
        let read = KillNotice::read(true, true, Some(&*venue), charts[0], &charts);
        let notice = read.expect(name);
        assert_eq!(notice.state, state, "{name}");
        let lead = "Kill switch on: orders are blocked. Simulated is flat.";
        assert_eq!(notice.sentence, format!("{lead} {words}"), "{name}");
    }
}

#[test]
fn the_simulator_alone_says_closing_until_the_next_trade_then_flat() {
    let mut tabs = Tabs::new();
    let read = |tabs: &Tabs, tripped| {
        let charts: Vec<_> = tabs.accounts.values().collect();
        KillNotice::read(tripped, false, None, charts[1], &charts)
    };
    go_long(tabs.active());
    assert_eq!(read(&tabs, false), None, "off, nothing is said");
    tabs.active().halt_sim();
    let closing = read(&tabs, true).expect("on");
    assert_eq!(closing.state, KillState::Closing, "of any chart");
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
    let notice = KillNotice::read(false, true, Some(&*venue), charts[0], &charts).expect("on");
    assert_eq!(notice.status, "kill switch on for the REAL account · flat");
    assert_eq!(
        notice.sentence,
        "Kill switch on for the REAL account: orders there are blocked. The REAL account is flat."
    );
}

#[test]
fn a_broker_chart_says_closing_then_flat_and_names_the_simulator_only_while_open() {
    let (_desk, mut tabs, script) = armed(TradeMode::Demo);
    go_long(tabs.active());
    done(&mut script.borrow_mut());
    let _ = tabs.active().halt_all(true);
    let read = |tabs: &Tabs| {
        let charts: Vec<_> = tabs.accounts.values().collect();
        KillNotice::read(true, true, charts[0].broker(), charts[0], &charts).expect("on")
    };
    let closing = read(&tabs);
    assert_eq!(closing.state, KillState::Closing);
    assert_eq!(
        closing.sentence,
        "Kill switch on: orders are blocked. Positions and orders on the DEMO account are being closed."
    );
    tabs.active().on_trade(&print(2, 100));
    assert_eq!(
        read(&tabs).sentence,
        "Kill switch on: orders are blocked. The DEMO account is flat."
    );
}
