use std::cell::RefCell;
use std::rc::Rc;

use quantick_engine::{Side, Trade};
use quantick_trading::broker::UNCLEAR_CLOSE;
use quantick_trading::{OrderIntent, TradeMode};
use rust_decimal::Decimal;

use super::*;
use crate::account::POSITION_TURNED;
use crate::fake_broker::{Script, broker};
use crate::scratch::ScratchDir;

const NOW: i64 = 1_000_000;

fn print(agg_id: u64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// Long 2 on a broker route, with the close `s1-2` unanswered.
fn unclear(dir: &ScratchDir) -> (PaperAccount, Rc<RefCell<Script>>) {
    let mut account = PaperAccount::with_trades_dir(dir.path().join("paper"));
    account.set_symbol("WINZ26");
    let (venue, script) = broker(TradeMode::Real);
    account.attach_broker(venue);
    account.on_trade(&print(1));
    account
        .venue_mut()
        .submit(OrderIntent::market(Side::Buy, Decimal::TWO));
    account.on_trade(&print(2));
    account.poll_broker(NOW);
    account.take_toast();
    script.borrow_mut().unclear = vec!["s1-2".to_owned()];
    (account, script)
}

fn painted(account: &mut PaperAccount, shown: &AccountNotice) {
    account.toast_painted(shown.kind, &shown.words);
}

/// What a window does once a frame: paint what it holds, then take the next.
fn frame(account: &mut PaperAccount, screen: &mut Option<AccountNotice>, now_ms: i64) {
    if let Some(shown) = screen {
        painted(account, shown);
    }
    *screen = account.take_notice().or(screen.take());
    account.poll_broker(now_ms);
}

/// The presses that reached the venue, by whether each was a second one.
fn presses(script: &Rc<RefCell<Script>>) -> Vec<bool> {
    std::mem::take(&mut script.borrow_mut().by_hand)
}

#[test]
fn the_second_press_counts_once_the_warning_was_painted() {
    let dir = ScratchDir::new("unclear-close-painted");
    let (mut account, script) = unclear(&dir);
    let mut screen = None;
    account.flatten_by_hand();
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, false], "not on screen yet");
    frame(&mut account, &mut screen, NOW + 16);
    let shown = screen.as_ref().map(|shown| shown.words.clone());
    assert_eq!(shown, Some(format!("REAL: {UNCLEAR_CLOSE}")));
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false], "taken and not painted");
    frame(&mut account, &mut screen, NOW + 32);
    frame(&mut account, &mut screen, NOW + 48);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [true]);
    // Used up: the next press is a first one again.
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false]);
}

#[test]
fn a_warning_that_no_longer_fits_asks_again() {
    type Change = fn(&mut PaperAccount, &Rc<RefCell<Script>>);
    let cases: [(&str, bool, Change); 10] = [
        ("nothing changed", true, |_, _| {}),
        ("the last moment", true, |account, _| {
            account.poll_broker(NOW + WARNING_HOLDS_MS - 1);
        }),
        ("too late", false, |account, _| {
            account.poll_broker(NOW + WARNING_HOLDS_MS);
        }),
        ("the clock went back", false, |account, _| {
            account.poll_broker(NOW - 1);
        }),
        ("the link was lost", false, |account, script| {
            let lost = VenueEvent::Notice(VenueNotice::LinkLost);
            script.borrow_mut().said.push(lost);
            account.poll_broker(NOW + 16);
        }),
        ("another account", false, |account, script| {
            script.borrow_mut().login = Some(7);
            account.poll_broker(NOW + 16);
        }),
        ("a note in its words", false, |account, _| {
            account.toast_painted(ToastKind::Note, &format!("REAL: {UNCLEAR_CLOSE}"));
        }),
        ("a background chart's warning", false, |account, _| {
            let words = format!("WDOZ26 \u{b7} REAL: {UNCLEAR_CLOSE}");
            account.toast_painted(ToastKind::FlattenAgain, &words);
        }),
        ("another symbol", false, |account, _| {
            account.set_symbol("WDOZ26");
        }),
        ("another hand", false, |account, _| {
            account.set_origin(TradeOrigin::Agent("a".to_owned()));
        }),
    ];
    for (case, counts, change) in cases {
        let dir = ScratchDir::new("unclear-close-fits");
        let (mut account, script) = unclear(&dir);
        account.flatten_by_hand();
        let warning = account.take_notice().expect("a warning");
        painted(&mut account, &warning);
        change(&mut account, &script);
        presses(&script);
        account.flatten_by_hand();
        assert_eq!(presses(&script), [counts], "{case}");
    }
}

/// The next press goes beside the closes warned of only: a new one is warned
/// of in its turn.
#[test]
fn a_new_unclear_close_needs_its_own_warning() {
    let dir = ScratchDir::new("unclear-close-new");
    let (mut account, script) = unclear(&dir);
    account.flatten_by_hand();
    let warning = account.take_notice().expect("a warning");
    painted(&mut account, &warning);
    script.borrow_mut().unclear.push("s1-3".to_owned());
    account.flatten_by_hand();
    assert_eq!(account.take_notice(), Some(warning));
    assert_eq!(script.borrow().flattens, 0);
}

/// Part closed, part waiting: one toast says both, and it is a warning too.
#[test]
fn a_part_closed_says_what_still_waits() {
    let dir = ScratchDir::new("unclear-close-part");
    let (mut account, script) = unclear(&dir);
    script.borrow_mut().free_part = Some((Decimal::ONE, Decimal::ONE));
    account.flatten_by_hand();
    let said = account.take_notice().expect("a warning");
    assert_eq!(
        said.words,
        "REAL: closing 1; 1 more is waiting on an earlier close with no answer - flatten again to send another"
    );
    painted(&mut account, &said);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, true]);
    // Nothing covered: said, and no press is asked for.
    script.borrow_mut().free_part = Some((Decimal::ONE, Decimal::ZERO));
    account.flatten_by_hand();
    let said = account.take_notice().expect("a toast");
    painted(&mut account, &said);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, false]);
}

/// The free part fills at once, as a rule: its toast says what still waits,
/// and a press counts only while that is on screen.
#[test]
fn the_fill_of_the_free_part_keeps_the_warning_on_screen() {
    let dir = ScratchDir::new("unclear-close-kept");
    let (mut account, script) = unclear(&dir);
    script.borrow_mut().free_part = Some((Decimal::ONE, Decimal::ONE));
    let mut screen = None;
    account.flatten_by_hand();
    frame(&mut account, &mut screen, NOW + 16);
    frame(&mut account, &mut screen, NOW + 32);
    account.set_toast("REAL closed: LONG 1 for 0 pts".to_owned());
    frame(&mut account, &mut screen, NOW + 200);
    assert_eq!(
        screen.as_ref().map(|shown| shown.words.as_str()),
        Some(
            "REAL closed: LONG 1 for 0 pts - an earlier close may still fill: flatten again to send another"
        )
    );
    frame(&mut account, &mut screen, NOW + 216);
    // Another window's notice took the slot: warn again.
    account.toast_painted(ToastKind::Note, "SIM: something else");
    account.flatten_by_hand();
    frame(&mut account, &mut screen, NOW + 232);
    frame(&mut account, &mut screen, NOW + 248);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, false, true]);
    // Nothing unclear any more: a toast is only itself.
    account.flatten_by_hand();
    script.borrow_mut().unclear.clear();
    account.set_toast("REAL: plain".to_owned());
    assert_eq!(account.take_toast().as_deref(), Some("REAL: plain"));
}

/// An agent reads its answer, not the screen: a call of the same tick is no
/// second one.
#[test]
fn an_agents_second_call_counts_after_its_first_was_answered() {
    let dir = ScratchDir::new("unclear-close-agent");
    let (mut account, script) = unclear(&dir);
    account.set_origin(TradeOrigin::Agent("a".to_owned()));
    let said = account.flatten_by_hand();
    let [VenueEvent::Rejected(why)] = &said[..] else {
        panic!("{said:?}");
    };
    assert_eq!(why.to_string(), UNCLEAR_CLOSE);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, false]);
    account.poll_broker(NOW + 16);
    account.set_origin(TradeOrigin::Agent("b".to_owned()));
    account.flatten_by_hand();
    account.poll_broker(NOW + 32);
    account.flatten_by_hand();
    assert_eq!(presses(&script), [false, true], "each agent for itself");
}

#[test]
fn a_settled_close_and_the_simulator_take_one_press() {
    let dir = ScratchDir::new("unclear-close-settled");
    let (mut account, script) = unclear(&dir);
    account.flatten_by_hand();
    script.borrow_mut().unclear.clear();
    account.flatten_by_hand();
    assert_eq!(script.borrow().flattens, 1);

    // The lock's way and "Flatten first" never ask.
    let (mut account, script) = unclear(&dir);
    account.flatten();
    assert_eq!(script.borrow().flattens, 1);
    assert_eq!(presses(&script), Vec::<bool>::new());

    let mut account = PaperAccount::with_trades_dir(dir.path().join("sim"));
    account.on_trade(&print(1));
    account
        .venue_mut()
        .submit(OrderIntent::market(Side::Buy, Decimal::ONE));
    account.on_trade(&print(2));
    account.flatten_by_hand();
    account.on_trade(&print(3));
    assert!(account.is_flat());
}

#[test]
fn a_turned_position_is_a_popup_and_a_toast() {
    let dir = ScratchDir::new("unclear-close-turned");
    let (mut account, script) = unclear(&dir);
    let turned = VenueNotice::CloseTurned {
        side: Side::Sell,
        quantity: Decimal::TWO,
    };
    let sentence = turned.to_string();
    script.borrow_mut().said.push(VenueEvent::Notice(turned));
    account.poll_broker(NOW + 16);
    let popup = account.take_lock_close().expect("a popup");
    assert_eq!(popup.title, POSITION_TURNED);
    assert_eq!(popup.message, format!("WINZ26: {sentence}."));
    assert_eq!(account.take_toast(), Some(format!("REAL: {sentence}")));
    assert_eq!(account.take_lock_close(), None);
}
