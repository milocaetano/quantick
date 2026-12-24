//! The account cannot be read for a while and the position stays shown as it
//! was read last, true or not: what may be sent on it, and what is left after.

use quantick_trading::{BrokerVenue, RejectReason, VenueEvent};

use super::desk::{Desk, Exit};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meanwhile {
    Nothing,
    Stop,
    /// Traded by hand: a part closed, turned round, or opened.
    Hand(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Press {
    Never,
    Away,
    /// With the first state that names the account, or the second.
    Back(u32),
}

fn one(
    start: i64,
    passes: u32,
    meanwhile: Meanwhile,
    press: Press,
    exit: Exit,
) -> Result<(), String> {
    let mut desk = Desk::commented(start);
    desk.exchange.logged_out = true;
    desk.pump(100);
    match meanwhile {
        Meanwhile::Nothing => {}
        Meanwhile::Stop => desk.exchange.stop(),
        Meanwhile::Hand(signed) => desk.exchange.by_hand(signed),
    }
    for _ in 1..passes {
        desk.pump(100);
    }
    if desk.shown() != start {
        return Err(format!("away, {start} is shown as {}", desk.shown()));
    }
    let before = desk.exchange.log.len();
    desk.order(1);
    desk.pump(100);
    if desk.exchange.log.len() != before {
        return Err(format!("an entry was sent while away: {}", desk.log()));
    }
    let (true_net, from) = (desk.exchange.net, desk.exchange.log.len());
    if press == Press::Away {
        desk.exit(exit);
        for _ in 0..3 {
            desk.pump(100);
        }
    }
    desk.exchange.logged_out = false;
    let mut blocked = false;
    for read in 1..=2 {
        desk.pump(100);
        if press == Press::Back(read) {
            desk.said.clear();
            desk.exit(exit);
            blocked = (desk.said.iter())
                .any(|event| matches!(event, VenueEvent::Rejected(RejectReason::Blocked(_))));
        }
    }
    for _ in 0..5 {
        desk.pump(100);
    }
    let log = desk.exchange.log[from..].join(", ");
    if log.contains("close of nothing") {
        return Err(format!(
            "an exit was sent on a position that is gone: {log}"
        ));
    }
    if press == Press::Never && desk.exchange.net != true_net {
        return Err(format!("closed by itself: {log}"));
    }
    desk.settle();
    let (net, shown) = (desk.exchange.net, desk.shown());
    if net != shown {
        return Err(format!("back, holds {net}, shown {shown}: {log}"));
    }
    if matches!(press, Press::Back(_))
        && net != 0
        && !blocked
        && !desk.exit_said()
        && !desk.said_changing()
    {
        return Err(format!("open without a word: holds {net}, {log}"));
    }
    if press == Press::Away && net != 0 && desk.said.is_empty() {
        return Err(format!("refused without a word: holds {net}, {log}"));
    }
    if desk.doubts() > 0 {
        desk.ack()
            .map_err(|why| format!("no acknowledgement: {why}"))?;
    }
    if desk.venue.entry_block().is_some() || desk.venue.exit_waits() {
        return Err(format!(
            "no entries any more: {:?}",
            desk.venue.entry_block()
        ));
    }
    for _ in 0..2 {
        desk.exit(Exit::Flatten);
        desk.settle();
    }
    desk.flat().map_err(|why| format!("a new press: {why}"))
}

#[test]
fn a_position_kept_on_screen_is_never_closed_as_it_was() {
    let mut wrong = Vec::new();
    for start in [2, -2, 0] {
        for passes in [1, 3, 30, 200] {
            for meanwhile in [
                Meanwhile::Nothing,
                Meanwhile::Stop,
                Meanwhile::Hand(-1),
                Meanwhile::Hand(-5),
                Meanwhile::Hand(3),
            ] {
                for press in [Press::Never, Press::Away, Press::Back(1), Press::Back(2)] {
                    for exit in [Exit::Flatten, Exit::Close] {
                        if let Err(why) = one(start, passes, meanwhile, press, exit) {
                            wrong.push(format!(
                                "{start}, {passes} reads away, {meanwhile:?}, {press:?}, {exit:?}: {why}"
                            ));
                        }
                    }
                }
            }
        }
    }
    let shown: Vec<_> = wrong.iter().take(40).cloned().collect();
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), shown.join("\n"));
}

/// Another account logs in after it: nothing of the first is shown or closed.
#[test]
fn a_kept_position_goes_when_another_account_logs_in() {
    for pressed in [false, true] {
        let mut desk = Desk::commented(2);
        desk.exchange.logged_out = true;
        for _ in 0..3 {
            desk.pump(100);
        }
        assert_eq!(desk.shown(), 2);
        desk.exchange.other_login = true;
        desk.exchange.logged_out = false;
        let from = desk.exchange.log.len();
        desk.pump(100);
        if pressed {
            desk.exit(Exit::Flatten);
        }
        for _ in 0..10 {
            desk.pump(100);
        }
        assert_eq!(desk.shown(), 0, "pressed {pressed}");
        assert_eq!(desk.exchange.log[from..].len(), 0, "{}", desk.log());
        assert_eq!(desk.exchange.net, 2);
        desk.exchange.other_login = false;
        for _ in 0..4 {
            desk.pump(100);
        }
        assert_eq!(desk.shown(), 2);
    }
}

/// One list that failed: how long an exit is refused, that each refusal is
/// said, and that the first one taken closes the position.
#[test]
fn one_failed_read_refuses_an_exit_for_a_moment_and_says_so() {
    for start in [2, -3] {
        let mut desk = Desk::commented(start);
        desk.exchange.logged_out = true;
        desk.pump(50);
        desk.exchange.logged_out = false;
        let (from, mut refused) = (desk.now, 0);
        loop {
            desk.said.clear();
            let sent = desk.exchange.log.len();
            desk.exit(Exit::Flatten);
            let blocked = (desk.said.iter())
                .any(|event| matches!(event, VenueEvent::Rejected(RejectReason::Blocked(_))));
            desk.pump(50);
            if desk.exchange.log.len() > sent {
                break;
            }
            assert!(blocked, "neither sent nor refused aloud: {:?}", desk.said);
            refused += 1;
            assert!(refused < 20, "still refused after {} ms", desk.now - from);
        }
        assert!(
            refused <= 4,
            "refused {refused} times, {} ms",
            desk.now - from
        );
        desk.settle();
        assert_eq!(desk.flat(), Ok(()));
    }
}

/// A Flatten that waits for an order goes on after one failed list, once.
#[test]
fn a_waiting_flatten_outlives_one_failed_read() {
    for passes in [1, 5, 20] {
        let mut desk = Desk::commented(2);
        desk.order(-4);
        desk.pump(100);
        desk.exit(Exit::Flatten);
        assert!(desk.venue.exit_waits());
        desk.exchange.logged_out = true;
        for _ in 0..passes {
            desk.pump(100);
        }
        desk.exchange.logged_out = false;
        desk.pump(100);
        assert!(desk.venue.exit_waits(), "{passes}: {:?}", desk.said);
        desk.exchange.fill_all();
        desk.settle();
        assert_eq!(desk.flat(), Ok(()), "{passes}");
    }
}
