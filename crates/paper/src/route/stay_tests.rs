//! The venue stays with the asset it has something open on: what the other
//! charts do meanwhile, what the tab may not do, and what always frees it.

use quantick_trading::broker::{Fact, SymbolReadout};
use quantick_trading::reconcile::{Mismatch, MismatchKind, ORDER_IN_DOUBT};

use super::*;

/// REAL armed on WIN in tab 1; tab 2 shows WDO.
fn win_and_wdo() -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let (desk, mut tabs, script) = armed(TradeMode::Real);
    let _ = tabs
        .accounts
        .get_mut(&2)
        .expect("tab 2")
        .set_symbol("WDOZ26");
    (desk, tabs, script)
}

fn show(desk: &mut BrokerDesk, tabs: &mut Tabs, tab: u64, now_ms: i64) {
    tabs.active = tab;
    desk.frame(tabs, LIVE, now_ms);
}

fn to_simulated(desk: &mut BrokerDesk, tabs: &mut Tabs, actor: Actor, leave: Option<Leave>) {
    (desk.request(tabs, LIVE, RouteRequest::new(Route::Sim, actor, leave)))
        .expect("the simulator is always there");
}

#[test]
fn a_chart_of_another_asset_stands_by_until_the_position_is_closed() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    show(&mut desk, &mut tabs, 2, 2_000);
    assert!(tabs.accounts[&1].broker_routed(), "still watched on WIN");
    let wdo = tabs.active();
    assert_eq!(wdo.entry_block(), Some(HELD_ENTRY_BLOCK));
    wdo.seed(&print(2, 5_000));
    let sent = wdo.place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    let blocked = RejectReason::Blocked(HELD_ENTRY_BLOCK);
    assert_eq!(sent, [VenueEvent::Rejected(blocked)]);
    assert_eq!(script.borrow().submits, 1, "only the WIN entry");

    let win = tabs.accounts.get_mut(&1).expect("WIN");
    let _ = win.flatten();
    win.on_trade(&print(3, 100));
    desk.frame(&mut tabs, LIVE, 3_000);
    desk.frame(&mut tabs, LIVE, 4_000);
    assert!(tabs.accounts[&2].broker_routed(), "flat: it follows again");
    assert_eq!(tabs.accounts[&2].entry_block(), None);
}

/// An exit is never blocked: where the asset on screen has something of its
/// own to close, or is the same asset, the venue comes.
#[test]
fn the_venue_moves_where_the_chart_can_close_something() {
    for (symbol, elsewhere, moves) in [
        ("WINZ26", None, true),
        ("WDOZ26", Some("WDOZ26"), true),
        ("WDOZ26", Some("INDZ26"), false),
    ] {
        let (mut desk, mut tabs, script) = win_and_wdo();
        let _ = tabs.accounts.get_mut(&2).expect("tab 2").set_symbol(symbol);
        go_long(tabs.active());
        script.borrow_mut().open_on = elsewhere.into_iter().map(str::to_owned).collect();
        show(&mut desk, &mut tabs, 2, 2_000);
        let moved = tabs.accounts[&2].broker_routed();
        assert_eq!(moved, moves, "{symbol} with own exposure on {elsewhere:?}");
    }
}

#[test]
fn a_tab_with_something_open_says_why_it_stays() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    assert_eq!(tabs.active().leave_block(), None, "flat: free");
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    let open = "WINZ26 has an open position: close it first or go back to Simulated";
    assert_eq!(tabs.active().leave_block().as_deref(), Some(open));

    script.borrow_mut().logged_out = true;
    desk.frame(&mut tabs, LIVE, 3_000);
    desk.frame(&mut tabs, LIVE, 3_000 + RECONNECT_GRACE_MS);
    assert_eq!(desk.route().route(), Route::Sim, "disarmed on its own");
    let unread = "WINZ26 may have an open position: close it first or press Simulated again";
    assert_eq!(tabs.active().leave_block().as_deref(), Some(unread));
    script.borrow_mut().logged_out = false;
    desk.frame(&mut tabs, LIVE, 40_000);
    let open = "WINZ26 has an open position: close it first or press Simulated again";
    assert_eq!(tabs.active().leave_block().as_deref(), Some(open));
}

/// Another login says nothing about the first one's position: the venue waits
/// on its tab, and the stop filled meanwhile is journaled at the return.
#[test]
fn another_login_keeps_the_tab_and_the_close_is_booked_at_the_return() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().login = Some(7);
    script.borrow_mut().flat = true;
    desk.frame(&mut tabs, LIVE, 3_000);
    desk.frame(&mut tabs, LIVE, 4_000);
    assert_eq!(desk.route().route(), Route::Sim, "disarmed: another login");
    assert!(tabs.active().leave_block().is_some());

    // Back, but nothing of it read yet: the other login's last state came in
    // the same poll.
    script.borrow_mut().login = Some(51_234_567);
    script.borrow_mut().unread = true;
    desk.frame(&mut tabs, LIVE, 4_500);
    desk.frame(&mut tabs, LIVE, 4_600);
    assert!(tabs.active().leave_block().is_some(), "not read as flat");
    script.borrow_mut().unread = false;
    script.borrow_mut().flat = false;
    desk.frame(&mut tabs, LIVE, 5_000);
    let _ = tabs.active().flatten();
    script.borrow_mut().poll_print = Some(print(9, 95));
    desk.frame(&mut tabs, LIVE, 6_000);
    assert_eq!(tabs.active().session_broker_journal_paths().len(), 1);
    desk.frame(&mut tabs, LIVE, 7_000);
    assert_eq!(tabs.active().leave_block(), None, "read flat");
    assert!(tabs.active().broker().is_none(), "and handed back");
}

/// What may be open goes with the venue to the next tab.
#[test]
fn the_next_tab_is_not_flat_until_it_is_read() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().logged_out = true;
    script.borrow_mut().open_on = vec!["WDOZ26".to_owned()];
    show(&mut desk, &mut tabs, 2, 3_000);
    assert!(tabs.accounts[&2].broker_routed(), "it can close there");
    assert!(tabs.accounts[&2].leave_block().is_some());
    show(&mut desk, &mut tabs, 2, 4_000);
    assert!(tabs.accounts[&2].leave_block().is_some(), "still not read");
}

/// An entry whose answer was lost may have filled: only a later read tells.
#[test]
fn an_entry_of_unknown_outcome_keeps_the_tab_until_the_next_read() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().flat = true;
    let lost = VenueEvent::Notice(VenueNotice::OutcomeUnknown {
        request: quantick_trading::VenueRequest::Submit,
        id: None,
    });
    script.borrow_mut().said = vec![lost];
    show(&mut desk, &mut tabs, 2, 3_000);
    assert!(tabs.accounts[&1].broker_routed(), "stays on WIN");
    assert!(tabs.accounts[&1].leave_block().is_some());
    desk.frame(&mut tabs, LIVE, 4_000);
    assert!(tabs.accounts[&2].broker_routed(), "read flat: free");
}

#[test]
fn an_order_on_its_way_or_resting_keeps_the_tab_too() {
    let (_desk, mut tabs, _script) = win_and_wdo();
    let win = tabs.active();
    win.seed(&print(0, 100));
    let sent = win
        .venue_mut()
        .submit(OrderIntent::market(Side::Buy, Decimal::ONE));
    win.handle_events(sent);
    assert_eq!(win.venue().position(), None, "in flight");
    let open = "WINZ26 has an open order: close it first or go back to Simulated";
    assert_eq!(win.leave_block().as_deref(), Some(open));
}

/// The trader's own way back frees the tab whatever the bridge does, and says
/// the position may still be there; nobody else's does.
#[test]
fn going_back_to_simulated_by_hand_always_frees_the_tab() {
    type Break = fn(&mut Script);
    let (up, gone, out): (Break, Break, Break) = (
        |_| {},
        |script| script.link = Some(LinkState::Lost),
        |script| script.logged_out = true,
    );
    for (name, broken) in [("read", up), ("link gone", gone), ("logged out", out)] {
        let (mut desk, mut tabs, script) = win_and_wdo();
        go_long(tabs.active());
        desk.frame(&mut tabs, LIVE, 2_000);
        broken(&mut script.borrow_mut());
        desk.frame(&mut tabs, LIVE, 3_000);
        let _ = desk.take_toast();
        to_simulated(
            &mut desk,
            &mut tabs,
            Actor::Agent,
            Some(Leave::LeaveAtBroker),
        );
        assert!(tabs.active().leave_block().is_some(), "{name}: an agent");
        to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
        assert_eq!(tabs.active().leave_block(), None, "{name}");
        assert_eq!(
            desk.take_toast().as_deref(),
            Some("Simulated: WINZ26 may still be open at the broker - check it in the terminal"),
            "{name}"
        );
        desk.frame(&mut tabs, LIVE, 4_000);
        assert_eq!(tabs.active().leave_block(), None, "{name}: and stays free");
        to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
        assert_eq!(desk.take_toast(), None, "{name}: said once");
    }
}

/// Flatten and leave: the close is still on its way, so the tab stays until
/// it fills or the trader presses Simulated again.
#[test]
fn a_flatten_on_its_way_out_still_keeps_the_tab() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().loses_flattens = true;
    to_simulated(
        &mut desk,
        &mut tabs,
        Actor::Trader,
        Some(Leave::FlattenFirst),
    );
    assert!(tabs.active().leave_block().is_some());
    to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
    assert_eq!(tabs.active().leave_block(), None);
}

#[test]
fn arming_from_another_asset_is_refused_while_the_parked_one_is_open() {
    let (mut desk, mut tabs, _script) = win_and_wdo();
    go_long(tabs.active());
    to_simulated(
        &mut desk,
        &mut tabs,
        Actor::Agent,
        Some(Leave::LeaveAtBroker),
    );
    show(&mut desk, &mut tabs, 2, 2_000);
    assert_eq!(
        desk.hold_start(&tabs, LIVE, 2_000),
        Err(Refusal::VenueCannotRoute(HELD_ENTRY_BLOCK))
    );
    show(&mut desk, &mut tabs, 1, 3_000);
    to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
    show(&mut desk, &mut tabs, 2, 4_000);
    assert_eq!(desk.hold_start(&tabs, LIVE, 4_000), Ok(()), "let go");
}

/// WIN flat with a close not read, WDO with a position of its own.
fn unread_on_win() -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let (desk, tabs, script) = win_and_wdo();
    script.borrow_mut().unread_on = vec!["WINZ26".to_owned()];
    script.borrow_mut().open_on = vec!["WDOZ26".to_owned()];
    (desk, tabs, script)
}

/// WIN's close never fills: WDO gets its exit after [`EXIT_READ_MS`] all the
/// same, its entries wait, and WIN's tab stays until its result is read.
#[test]
fn an_exit_waits_for_another_chart_s_unread_close_for_a_second_at_most() {
    let (mut desk, mut tabs, script) = unread_on_win();
    show(&mut desk, &mut tabs, 2, 2_000);
    show(&mut desk, &mut tabs, 2, 2_000 + EXIT_READ_MS - 1);
    assert!(tabs.accounts[&1].broker_routed(), "still reading WIN");
    let why = "WINZ26 has a result not read yet: wait for it or go back to Simulated";
    assert_eq!(tabs.accounts[&1].leave_block().as_deref(), Some(why));
    show(&mut desk, &mut tabs, 2, 2_000 + EXIT_READ_MS);
    assert!(tabs.accounts[&2].broker_routed(), "WDO can close");
    assert!(tabs.accounts[&1].leave_block().is_some());
    let wdo = tabs.active();
    assert_eq!(wdo.entry_block(), Some(UNREAD_ENTRY_BLOCK));
    wdo.seed(&print(2, 5_000));
    let sent = wdo.place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    let blocked = RejectReason::Blocked(UNREAD_ENTRY_BLOCK);
    assert_eq!(sent, [VenueEvent::Rejected(blocked)]);
    let _ = wdo.flatten();
    assert_eq!(script.borrow().flattens, 1, "the exit goes out");

    script.borrow_mut().unread_on.clear();
    show(&mut desk, &mut tabs, 1, 4_000);
    show(&mut desk, &mut tabs, 1, 4_500);
    assert_eq!(tabs.accounts[&1].leave_block(), None, "read");
    show(&mut desk, &mut tabs, 2, 5_000);
    assert_eq!(tabs.accounts[&2].entry_block(), None);
}

/// The venue goes back by itself once WIN filled; read or not, WDO has it
/// again within [`EXIT_READ_MS`].
#[test]
fn a_visit_for_a_result_ends_when_it_is_read_and_after_a_second_at_most() {
    for read in [true, false] {
        let (mut desk, mut tabs, script) = unread_on_win();
        show(&mut desk, &mut tabs, 2, 2_000);
        show(&mut desk, &mut tabs, 2, 3_000);
        assert!(tabs.accounts[&2].broker_routed());
        script.borrow_mut().filled_on = vec!["WINZ26".to_owned()];
        desk.frame(&mut tabs, LIVE, 5_000);
        assert!(tabs.accounts[&1].broker_routed(), "gone to read it");
        script.borrow_mut().filled_on.clear();
        if read {
            script.borrow_mut().unread_on.clear();
        }
        desk.frame(&mut tabs, LIVE, 5_100);
        assert_eq!(tabs.accounts[&2].broker_routed(), read);
        desk.frame(&mut tabs, LIVE, 5_000 + EXIT_READ_MS);
        assert!(tabs.accounts[&2].broker_routed(), "never longer");
        assert_eq!(tabs.accounts[&1].leave_block().is_none(), read);
    }
}

/// Where the venue does not know, the desk holds: a result that may be unread
/// keeps its tab and stops entries elsewhere, and the venue goes nowhere on a
/// guess. The same facts known let it go.
#[test]
fn what_the_venue_does_not_know_holds_entries_and_moves_nothing() {
    let read = |own_open, exit_unread, fill_to_fetch| SymbolReadout {
        own_open,
        exit_unread,
        fill_to_fetch,
    };
    for (name, wdo_open, fill, moves, back) in [
        ("exposure on WDO", Fact::Unknown, Fact::No, false, false),
        ("a fill on WIN", Fact::Yes, Fact::Unknown, true, false),
        ("both known", Fact::Yes, Fact::Yes, true, true),
    ] {
        let (mut desk, mut tabs, script) = win_and_wdo();
        script.borrow_mut().readouts = BTreeMap::from([
            ("WINZ26".to_owned(), read(Fact::No, Fact::Unknown, fill)),
            ("WDOZ26".to_owned(), read(wdo_open, Fact::No, Fact::No)),
        ]);
        show(&mut desk, &mut tabs, 2, 2_000);
        show(&mut desk, &mut tabs, 2, 2_000 + EXIT_READ_MS);
        assert_eq!(tabs.accounts[&2].broker_routed(), moves, "{name}");
        assert!(tabs.accounts[&1].leave_block().is_some(), "{name}");
        let why = if moves {
            UNREAD_ENTRY_BLOCK
        } else {
            HELD_ENTRY_BLOCK
        };
        assert_eq!(tabs.active().entry_block(), Some(why), "{name}");
        desk.frame(&mut tabs, LIVE, 5_000);
        assert_eq!(tabs.accounts[&1].broker_routed(), back || !moves, "{name}");
    }
}

/// The trader's way out holds here too, for a tab the venue already left.
#[test]
fn pressing_simulated_frees_a_tab_left_with_an_unread_result() {
    let (mut desk, mut tabs, _script) = unread_on_win();
    show(&mut desk, &mut tabs, 2, 2_000);
    show(&mut desk, &mut tabs, 2, 3_000);
    assert!(tabs.accounts[&1].leave_block().is_some());
    to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
    assert_eq!(tabs.accounts[&1].leave_block(), None);
    let told = "Simulated: WINZ26 may still be open at the broker - check it in the terminal";
    assert_eq!(desk.take_toast().as_deref(), Some(told));
    desk.frame(&mut tabs, LIVE, 4_000);
    assert_eq!(tabs.accounts[&1].leave_block(), None, "and stays free");
}

type Press = fn(&mut PaperAccount) -> Vec<VenueEvent>;

/// Every order action of an account but an entry.
const PRESSES: [Press; 8] = [
    PaperAccount::flatten,
    PaperAccount::close_position,
    PaperAccount::cancel_all_orders,
    |account| account.cancel_order(OrderId(1)),
    |account| account.amend_order_price(OrderId(1), Decimal::TEN),
    |account| (account.set_order_bracket(OrderId(1), Bracket::none())).expect("no lock"),
    |account| (account.try_reverse_position(Bracket::none())).expect("no lock"),
    |account| {
        let quantity = Decimal::ONE;
        let events = account.dispatch(quantick_trading::Command::ClosePartial { quantity });
        account.handle_events(events.clone());
        events
    },
];

/// Anything pressed while the venue is away is never lost in silence: it is
/// refused, and the next frame can send it.
#[test]
fn anything_pressed_meanwhile_is_refused_aloud_and_calls_the_venue_back() {
    for press in PRESSES {
        for visit in [false, true] {
            let (mut desk, mut tabs, script) = unread_on_win();
            let pressed_ms = if visit { 5_000 } else { 2_000 };
            show(&mut desk, &mut tabs, 2, 2_000);
            if visit {
                show(&mut desk, &mut tabs, 2, 3_000);
                script.borrow_mut().filled_on = vec!["WINZ26".to_owned()];
                desk.frame(&mut tabs, LIVE, 5_000);
            }
            assert!(tabs.accounts[&1].broker_routed(), "away, visit {visit}");
            let refused = VenueEvent::Rejected(RejectReason::Blocked(READING_BLOCK));
            assert_eq!(press(tabs.active()), [refused]);
            assert_eq!(script.borrow().flattens, 0, "nor on WIN");
            desk.frame(&mut tabs, LIVE, pressed_ms + 10);
            assert!(tabs.accounts[&2].broker_routed(), "at once, visit {visit}");
            desk.frame(&mut tabs, LIVE, pressed_ms + 20);
            assert!(tabs.accounts[&2].broker_routed(), "and it stays");
            let _ = tabs.active().flatten();
            assert_eq!(script.borrow().flattens, 1, "the next press goes out");
        }
    }
}

/// Just arrived, the venue shows nothing because it read nothing: a press is
/// told so, and goes to the venue as soon as the asset is read.
#[test]
fn anything_pressed_before_the_asset_is_read_is_refused_aloud() {
    for press in PRESSES {
        let (_desk, mut tabs, script) = armed(TradeMode::Real);
        script.borrow_mut().unread = true;
        let refused = VenueEvent::Rejected(RejectReason::Blocked(UNREAD_BLOCK));
        assert_eq!(press(tabs.active()), std::slice::from_ref(&refused));
        assert!(tabs.active().take_toast().is_some(), "on the chart too");
        script.borrow_mut().unread = false;
        assert!(!press(tabs.active()).contains(&refused), "read: it goes on");
    }
}

/// A press on the chart itself: a line let go while nothing was read, whose
/// owner is not to be seen.
#[test]
fn a_line_let_go_before_the_asset_is_read_is_refused_aloud() {
    let (_desk, mut tabs, script) = armed(TradeMode::Real);
    script.borrow_mut().unread = true;
    let command = crate::desk::gesture::ChartCommand::AmendLeg {
        owner: quantick_trading::BracketTarget::Position,
        leg: crate::account::Leg::StopLoss,
        price: Some(Decimal::TEN),
    };
    let carried = crate::desk::Desk::default().carry_out(tabs.active(), command);
    assert!(carried.is_ok());
    let toast = tabs.active().take_toast().expect("said");
    assert!(toast.contains(UNREAD_BLOCK), "{toast}");
}

/// A buy on WIN with no clear answer.
fn win_in_doubt() -> Mismatch {
    Mismatch {
        symbol: "WINZ26".to_owned(),
        ticket: None,
        kind: MismatchKind::OrderInDoubt {
            tag: "q-1".to_owned(),
            side: Side::Buy,
            volume: Decimal::ONE,
            price: None,
        },
    }
}

/// Whether an entry from the tab on screen reaches the broker.
fn enters(tabs: &mut Tabs, script: &RefCell<Script>) -> bool {
    let before = script.borrow().submits;
    tabs.active().seed(&print(2, 100));
    let _ = (tabs.active()).place_intent(OrderIntent::market(Side::Buy, Decimal::ONE));
    script.borrow().submits > before
}

/// Tab 1 holds the broker, flat, with an order in doubt; tab 2 shows WIN too.
fn in_doubt() -> (BrokerDesk, Tabs, Rc<RefCell<Script>>) {
    let (mut desk, mut tabs, script) = armed(TradeMode::Real);
    script.borrow_mut().reconcile.mismatches = vec![win_in_doubt()];
    desk.frame(&mut tabs, LIVE, 2_000);
    (desk, tabs, script)
}

#[test]
fn a_tab_with_an_order_in_doubt_stays_until_the_trader_acknowledges_it() {
    let (mut desk, mut tabs, script) = in_doubt();
    let why = tabs.active().leave_block().expect("it does not close");
    assert!(why.starts_with("WINZ26 has an order that may be live"));
    assert!(why.ends_with("or go back to Simulated"), "{why}");
    assert!(!enters(&mut tabs, &script));

    show(&mut desk, &mut tabs, 2, 3_000);
    assert!(
        tabs.accounts[&2].broker_routed(),
        "nothing open: it follows"
    );
    assert!(!enters(&mut tabs, &script), "from another tab");
    assert!(tabs.active().leave_block().is_some(), "this one stays now");
    assert!(desk.ack(&mut tabs, Actor::Agent, 0, 4_000).is_err());
    assert!(!enters(&mut tabs, &script), "not an agent's to clear");
    assert_eq!(desk.ack(&mut tabs, Actor::Trader, 0, 4_000), Ok(()));
    assert_eq!(tabs.active().leave_block(), None);
    assert!(enters(&mut tabs, &script));
}

/// Simulated frees the tab; the desk keeps the venue, and with it the doubt.
#[test]
fn an_order_in_doubt_outlives_its_tab_after_simulated() {
    let (mut desk, mut tabs, script) = in_doubt();
    to_simulated(&mut desk, &mut tabs, Actor::Trader, None);
    desk.frame(&mut tabs, LIVE, 3_000);
    assert_eq!(tabs.active().leave_block(), None, "free");
    assert!(tabs.active().broker().is_none(), "the desk has the venue");
    tabs.active = 2;
    tabs.accounts.remove(&1);

    desk.frame(&mut tabs, LIVE, 4_000);
    desk.hold_start(&tabs, LIVE, 5_000).expect("REAL is there");
    desk.hold_still(&mut tabs, LIVE, 5_000 + HOLD_TO_ARM_MS);
    desk.frame(&mut tabs, LIVE, 10_000);
    assert!(tabs.accounts[&2].broker_routed());
    assert_eq!(tabs.active().entry_block(), Some(ORDER_IN_DOUBT));
    assert!(!enters(&mut tabs, &script), "from the next tab");
    let _ = tabs.active().set_symbol("WDOZ26");
    desk.frame(&mut tabs, LIVE, 11_000);
    assert_eq!(tabs.active().entry_block(), None, "another asset");
    assert!(tabs.active().leave_block().is_some(), "still known here");
    let _ = tabs.active().set_symbol("WINZ26");
    desk.frame(&mut tabs, LIVE, 12_000);
    assert!(!enters(&mut tabs, &script), "and back");
    assert_eq!(desk.ack(&mut tabs, Actor::Trader, 0, 13_000), Ok(()));
    assert!(enters(&mut tabs, &script));
}

/// Simulated alone does not free a tab that also has a position: closed, it
/// would take the order in doubt with it. The acknowledgement does.
#[test]
fn an_order_in_doubt_keeps_a_tab_with_a_position_after_simulated_too() {
    let (mut desk, mut tabs, script) = win_and_wdo();
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().reconcile.mismatches = vec![win_in_doubt()];
    let leave = Some(Leave::LeaveAtBroker);
    to_simulated(&mut desk, &mut tabs, Actor::Trader, leave);
    desk.frame(&mut tabs, LIVE, 3_000);
    let why = "WINZ26 has an order that may be live: check the terminal and acknowledge it in the Trading panel of its chart";
    assert_eq!(tabs.active().leave_block().as_deref(), Some(why));
    script.borrow_mut().link = Some(LinkState::Lost);
    assert_eq!(desk.ack(&mut tabs, Actor::Trader, 0, 4_000), Ok(()));
    assert_eq!(tabs.active().leave_block(), None);
}

/// The account cannot be read: its position stays on screen, as that account's
/// and marked, before and after the route gives up.
#[test]
fn a_position_stays_in_view_while_its_account_cannot_be_read() {
    let (mut desk, mut tabs, script) = armed(TradeMode::Demo);
    go_long(tabs.active());
    desk.frame(&mut tabs, LIVE, 2_000);
    script.borrow_mut().logged_out = true;
    script.borrow_mut().remembers = true;
    desk.frame(&mut tabs, LIVE, 3_000);
    let gone = 3_000 + RECONNECT_GRACE_MS;
    for (now_ms, face) in [
        (4_000, "DEMO · RECONNECTING"),
        (gone, "account not readable · shown as last read"),
    ] {
        desk.frame(&mut tabs, LIVE, now_ms);
        let account = tabs.active();
        assert_eq!(
            account.position_chip().as_deref(),
            Some("DEMO LONG 1 (last read)")
        );
        assert!(account.position_summary().expect("shown").last_read);
        assert_eq!(account.route_tone(), RouteTone::Lost);
        let sheet = desk.sheet(&tabs, LIVE, None, now_ms);
        assert_eq!(sheet.notice.text, face);
        assert_eq!(sheet.title, "TRADING · DEMO");
        let status = sheet.status.expect("said");
        assert!(
            status.starts_with("the terminal is logged out for"),
            "{status}"
        );
    }
}

/// Two charts can say the same warning. It counts for the chart on screen,
/// whichever raised it, and even if that chart's own was never painted.
#[test]
fn the_same_warning_from_another_chart_counts_for_this_one() {
    for painted_here in [true, false] {
        let (mut desk, mut tabs, script) = win_and_wdo();
        go_long(tabs.active());
        script.borrow_mut().open_on = vec!["WINZ26".to_owned(), "WDOZ26".to_owned()];
        script.borrow_mut().unclear = vec!["s1-2".to_owned()];
        desk.frame(&mut tabs, LIVE, 2_000);
        let press = |desk: &mut BrokerDesk, tabs: &mut Tabs, tab, now_ms| {
            show(desk, tabs, tab, now_ms);
            show(desk, tabs, tab, now_ms + 16);
            tabs.active().take_toast();
            tabs.active().flatten_by_hand();
            tabs.active().take_notice().expect("a warning")
        };
        let win = press(&mut desk, &mut tabs, 1, 3_000);
        if painted_here {
            tabs.active().toast_painted(win.kind, &win.words);
        }
        let wdo = press(&mut desk, &mut tabs, 2, 4_000);
        assert_eq!(win, wdo, "the same words");
        tabs.active().toast_painted(wdo.kind, &wdo.words);
        show(&mut desk, &mut tabs, 1, 5_000);
        show(&mut desk, &mut tabs, 1, 5_016);
        tabs.active().toast_painted(wdo.kind, &wdo.words);
        tabs.active().flatten_by_hand();
        let presses = script.borrow().by_hand.clone();
        assert_eq!(presses, [false, false, true], "painted: {painted_here}");
        assert_eq!(script.borrow().flattens, 1);
    }
}
