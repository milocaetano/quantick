//! The row held to clear the kill switch: what lets the switch go, and
//! everything that must not.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

/// The time between two frames.
const FRAME_MS: i64 = 16;

struct Desk {
    session: BrokerSession,
    host: Host,
    script: Rc<RefCell<Script>>,
}

impl Desk {
    /// Tripped on a broker that confirmed it, holds nothing and answers a
    /// clear only once `clears` says so.
    fn tripped() -> Self {
        let (session, wiring) = session(Some(TradeMode::Real), None);
        let mut session = session.halt_file(Some("no-such-folder/kill-switch.halt".into()));
        let mut host = Host::new(LIVE);
        session
            .kill(&mut host, true, Actor::Trader)
            .expect("tripped");
        let script = wiring.borrow().script.clone().expect("built");
        {
            let mut script = script.borrow_mut();
            script.halted_on = vec![account(51_234_567)];
            script.kill.held_here = true;
            script.clears = Some(false);
        }
        session.frame(&mut host);
        Self {
            session,
            host,
            script,
        }
    }

    /// A frame `after` ms later, its row painted and reported.
    fn report(&mut self, after: i64, fresh: bool) {
        self.host.now_ms += after;
        self.session.frame(&mut self.host);
        self.session
            .press(&mut self.host, RoutePress::HoldToClear { fresh });
    }

    /// Frames with the button still down, for `ms`.
    fn keep(&mut self, ms: i64) {
        for _ in 0..ms / FRAME_MS {
            self.report(FRAME_MS, false);
        }
    }

    fn row(&self) -> AccountRow {
        let view = &self.host.tabs.accounts[&1];
        let notice = self.session.kill_notice(view, &[view]).expect("on");
        notice.row.expect("while it is on")
    }

    fn asked(&self) -> bool {
        self.session.read(&self.host).kill.clear.is_some()
    }
}

fn account(login: u64) -> HaltedAccount {
    HaltedAccount {
        login,
        server: "XPMT5-PRD".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    }
}

#[test]
fn a_full_second_asks_the_bridge_once_and_the_row_says_what_it_answered() {
    let mut desk = Desk::tripped();
    let idle = desk.row();
    assert_eq!((idle.state, idle.progress), (RowState::Enabled, None));
    assert_eq!(idle.hint, "keep pressed 1 s");
    let heard = Rc::new(RefCell::new(Vec::new()));
    desk.script.borrow_mut().heard = ("broker", Rc::clone(&heard));

    desk.report(0, true);
    for (after, progress) in [(200, 0.2), (200, 0.4), (200, 0.6), (200, 0.8), (199, 0.999)] {
        desk.report(after, false);
        assert_eq!(desk.row().progress, Some(progress));
    }
    assert!(!desk.asked(), "1 ms short of it");
    desk.report(1, false);
    desk.keep(3_000);
    assert_eq!(
        heard.take(),
        ["resume broker"],
        "once, however long it is held"
    );
    let row = desk.row();
    assert_eq!((row.state, row.progress), (RowState::Off, None));
    assert_eq!(row.subs, ["Clearing…"]);

    desk.script.borrow_mut().kill.kept = Some("1 position is open".to_owned());
    desk.keep(FRAME_MS);
    let row = desk.row();
    let why = "Still on: at the last try the bridge could not clear it: 1 position is open.";
    assert_eq!(
        (row.state, row.subs),
        (RowState::Enabled, vec![why.to_owned()])
    );
    desk.keep(2_000);
    assert!(heard.take().is_empty(), "asked again only by a new press");

    desk.script.borrow_mut().kill.kept = None;
    desk.report(FRAME_MS, true);
    desk.keep(1_100);
    assert_eq!(heard.take(), ["resume broker"]);
    desk.script.borrow_mut().clears = Some(true);
    desk.session.frame(&mut desk.host);
    let kill = desk.session.read(&desk.host).kill;
    assert!(!kill.tripped && !kill.simulators_halted);
}

/// What happens half a second into a hold. The button then stays down.
type Break = (&'static str, fn(&mut Desk));

#[test]
fn a_hold_broken_in_any_way_clears_nothing_until_a_new_press() {
    let breaks: [Break; 8] = [
        ("let go, or the panel closed, for one frame", |desk| {
            desk.host.now_ms += FRAME_MS;
            desk.session.frame(&mut desk.host);
        }),
        ("a gap between two frames", |desk| desk.report(251, false)),
        ("a gap as long as the hold", |desk| {
            desk.report(1_000, false)
        }),
        ("a clock set back", |desk| desk.report(-1, false)),
        ("something open, for one frame", |desk| {
            desk.script.borrow_mut().kill.open_elsewhere = true;
            desk.report(FRAME_MS, false);
            assert_eq!(desk.row().state, RowState::Off);
            desk.script.borrow_mut().kill.open_elsewhere = false;
        }),
        ("a refusal at the very end", |desk| {
            desk.keep(480);
            desk.script.borrow_mut().link = Some(LinkState::Lost);
            desk.report(FRAME_MS * 2, false);
            desk.script.borrow_mut().link = None;
        }),
        ("another account halted too, logged in", |desk| {
            desk.script.borrow_mut().halted_on.push(account(7));
            desk.script.borrow_mut().login = Some(7);
        }),
        ("the kill switch pressed again, by anybody", |desk| {
            let pressed = desk.session.kill(&mut desk.host, true, Actor::Agent);
            pressed.expect("tripped");
        }),
    ];
    for (name, broken) in breaks {
        let mut desk = Desk::tripped();
        desk.report(0, true);
        desk.keep(500);
        assert!(desk.row().progress.is_some(), "{name}: held");
        broken(&mut desk);
        desk.keep(3_000);
        assert!(!desk.asked(), "{name}: the bridge is not asked");
        let row = desk.row();
        assert_eq!(
            (row.state, row.progress),
            (RowState::Enabled, None),
            "{name}"
        );
        desk.report(FRAME_MS, true);
        desk.keep(1_100);
        assert!(desk.asked(), "{name}: a new press does");
    }
}

#[test]
fn a_button_down_before_the_row_could_be_held_clears_nothing() {
    let mut desk = Desk::tripped();
    desk.keep(3_000);
    assert!(!desk.asked(), "down before the row was there");
    desk.script.borrow_mut().kill.open_elsewhere = true;
    desk.report(FRAME_MS, true);
    desk.script.borrow_mut().kill.open_elsewhere = false;
    desk.keep(3_000);
    assert!(!desk.asked(), "pressed while it was off");
}

#[test]
fn a_row_asks_only_for_a_button_down_on_it_and_nothing_while_it_is_off() {
    let mut row = Desk::tripped().row();
    let asks = |fresh| Some(RoutePress::HoldToClear { fresh });
    for (pressed, held, asked) in [
        (true, true, asks(true)),
        (false, true, asks(false)),
        (true, false, None),
        (false, false, None),
    ] {
        assert_eq!(row.clear_press(pressed, held), asked, "{pressed} {held}");
    }
    row.state = RowState::Off;
    assert_eq!(row.clear_press(true, true), None);
}

/// With no broker the hold clears at once, the halt file with it. The row says
/// whether entries stay locked: they do not on a day after the press.
#[test]
fn without_a_broker_the_hold_clears_at_once_and_says_what_stays() {
    let (session, _wiring) = session(None, None);
    let (mut session, _dir, file) = restarted(session);
    let mut host = Host::new(SourceFacts::default());
    session.frame(&mut host);
    let row = |session: &BrokerSession, host: &Host| {
        let view = &host.tabs.accounts[&1];
        let notice = session.kill_notice(view, &[view]);
        notice.and_then(|notice| notice.row)
    };
    let before = row(&session, &host).expect("on since an earlier run");
    assert_eq!(before.subs, ["After it, the kill switch blocks no orders."]);
    session
        .kill(&mut host, true, Actor::Trader)
        .expect("tripped");
    let today = row(&session, &host).expect("on");
    assert_eq!(today.subs, ["Entries stay locked until tomorrow."]);
    for now_ms in (0..=1_000).step_by(100) {
        host.now_ms = now_ms;
        session.frame(&mut host);
        let fresh = now_ms == 0;
        session.press(&mut host, RoutePress::HoldToClear { fresh });
    }
    assert!(row(&session, &host).is_none() && !file.exists());
    assert!(!session.read(&host).kill.tripped);
}

/// Nothing here calls an account flat that nobody saw flat: the trader is told
/// how to go on instead.
#[test]
fn a_halt_the_window_cannot_clear_says_what_the_trader_can_do() {
    let way_out = "An account that can no longer be logged in to: ask its broker that nothing is open there. When every other account here has nothing open too, close quantick and delete no-such-folder/kill-switch.halt.";
    let desk = Desk::tripped();
    desk.script.borrow_mut().halted_on = vec![account(7)];
    desk.script.borrow_mut().kill.held_here = false;
    let first = "Log in to that account first: it is not confirmed flat.";
    assert_eq!(desk.row().subs, [first, way_out]);
    desk.script.borrow_mut().kill.open_elsewhere = true;
    let here = "Something of quantick's is open on the account logged in. The kill switch does not close it: close it yourself.";
    assert_eq!(desk.row().subs, [first, here, way_out]);

    // Another login, then the demo account of the one logged in.
    let mut demo = account(51_234_567);
    demo.trade_mode = quantick_trading::TradeMode::Demo;
    let why = "that account was not seen flat for 12 seconds: log in to it";
    let refused = format!("Still on: at the last try the bridge could not clear it: {why}.");
    let [_, desk] = [account(7), demo].map(|other| {
        let mut desk = Desk::tripped();
        desk.script.borrow_mut().halted_on[0].trade_mode = quantick_trading::TradeMode::Real;
        desk.script.borrow_mut().halted_on.push(other);
        desk.report(0, true);
        desk.keep(1_100);
        desk.script.borrow_mut().kill.kept = Some(why.to_owned());
        desk.session.frame(&mut desk.host);
        assert_eq!(desk.row().subs, [refused.as_str(), way_out]);
        desk
    });
    desk.script.borrow_mut().kill.open_elsewhere = true;
    let closing = "Not yet: positions are still being closed.";
    assert_eq!(desk.row().subs, [closing], "no file to delete meanwhile");

    let desk = Desk::tripped();
    desk.script.borrow_mut().halted_on.clear();
    desk.script.borrow_mut().kill.held_here = false;
    let unknown = "Not yet: what is open at the broker is not known. Check the terminal.";
    let again =
        "Press the kill switch again on this account, which closes its open positions and locks the day, then clear it.";
    assert_eq!(desk.row().subs, [unknown, again]);
}
