//! The kill switch on every contract of the symbol map.

use std::slice::from_ref;

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{
    HALT_CUT_OFF, HALT_MAPPED_ONLY, HALT_OWED, HALT_UNREAD, OWED_UNTAKEN, WAIT_MS,
};
use quantick_plugin_protocol::{
    MarginMode, OrderReport, OrderStatus, PluginToHostMsg, PositionReport, TradeMode,
};
use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::MismatchKind;
use quantick_trading::{CloseAmount, OrderIntent, RejectReason, VenueEvent};

use crate::rig::{
    CHART, LOGIN, OTHER, OTHER_CHART, Rig, SYMBOL, account, account_name, account_of, blocked,
    broker_link, config, dec, foreign, no_net, position_on, report,
};

fn halt(rig: &mut Rig) -> Vec<VenueEvent> {
    rig.press(|core| core.halt())
}

/// A halt that stands and was not pressed here.
fn held() -> Rig {
    let mut rig = Rig::ready();
    let here = HaltedAccount {
        login: LOGIN,
        server: "example-demo".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    };
    rig.press(|core| {
        core.hold_halt(&[here]);
        Vec::new()
    });
    rig
}

/// The numbers of the snapshots asked for of the contract that is not shown.
fn asked_there(rig: &Rig) -> Vec<u64> {
    rig.asked_for(OTHER)
}

/// Answer the newest of them.
fn there(rig: &mut Rig, rows: &[OrderReport], said: PositionReport, complete: bool) {
    let request = *asked_there(rig).last().expect("asked about it");
    rig.answer_to(request, OTHER, rows, said, complete);
}

/// The contracts a flatten left for, oldest first.
fn flattened(rig: &Rig) -> Vec<String> {
    let sent = rig.flattens().into_iter();
    sent.map(|(.., symbol)| symbol).collect()
}

/// An order of an earlier run at the other contract.
fn ours(status: OrderStatus) -> OrderReport {
    OrderReport {
        id: Some("a1b2-3".to_owned()),
        own: true,
        symbol: OTHER.to_owned(),
        ..foreign("7", status)
    }
}

fn unknown_there() -> PositionReport {
    PositionReport {
        symbol: OTHER.to_owned(),
        ..no_net()
    }
}

/// The contracts that the report says could not be read.
fn unread(rig: &Rig) -> Vec<String> {
    let listed = rig.core.reconcile_report().mismatches.into_iter();
    let unread = listed.filter(|line| {
        matches!(&line.kind, MismatchKind::ExitUnsent { said, .. } if said.contains(HALT_UNREAD))
    });
    unread.map(|line| line.symbol).collect()
}

fn acknowledge(rig: &mut Rig) {
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_reconcile(shown), Ok(()));
}

#[test]
fn the_switch_closes_the_contract_shown_at_once_and_asks_about_the_others() {
    let mut rig = Rig::open(config(), 2);
    assert!(asked_there(&rig).is_empty());
    halt(&mut rig);
    assert_eq!(flattened(&rig), [SYMBOL]);
    assert_eq!(asked_there(&rig).len(), 1);
    let kill = rig.core.kill_bridge();
    assert!(kill.held_here && kill.own_elsewhere_unknown && !kill.late);
    assert_eq!(kill.note.as_deref(), Some(HALT_MAPPED_ONLY));
    assert!(HALT_MAPPED_ONLY.contains("only the contracts"));
}

#[test]
fn a_position_elsewhere_gets_one_flatten_of_its_own_and_never_a_second() {
    let mut rig = Rig::open(config(), 2);
    halt(&mut rig);
    for _ in 0..8 {
        there(&mut rig, &[], position_on(OTHER, -3), true);
        rig.next_snapshot(2);
    }
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
    let sent = rig.flattens();
    assert_eq!(sent[1].1, account_name(LOGIN));
    assert!(sent[1].0 > sent[0].0);
    let kill = rig.core.kill_bridge();
    assert!(kill.open_elsewhere && !kill.own_elsewhere_unknown);
    // Another press is another request.
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, -3), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER, SYMBOL, OTHER]);
}

/// What was said of the contracts that the switch still owes.
fn cut_off(events: &[VenueEvent]) -> Vec<String> {
    let said = events.iter().filter_map(|event| match event {
        VenueEvent::Rejected(RejectReason::Venue { message, .. }) => Some(message.to_string()),
        _ => None,
    });
    said.collect()
}

#[test]
fn the_end_of_the_session_names_what_the_switch_has_not_closed() {
    let mut rig = Rig::open(config(), 2);
    halt(&mut rig);
    assert!(rig.core.needs_session());
    let events = rig.hear(ExecEvent::Disconnected);
    assert_eq!(cut_off(&events), [format!("{HALT_CUT_OFF}: {OTHER}")]);

    let mut rig = Rig::open(config(), 2);
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    assert!(!rig.core.needs_session());
    assert!(cut_off(&rig.hear(ExecEvent::Disconnected)).is_empty());
}

/// Whether it was pressed before the session was told to end or after, each contract
/// that got no flatten gets its one in the next session.
#[test]
fn a_press_while_the_session_ends_closes_in_the_next_one() {
    for before in [true, false] {
        let mut rig = Rig::open(config(), 2);
        if before {
            halt(&mut rig);
        }
        rig.core.hold_exits(true);
        if !before {
            let events = halt(&mut rig);
            assert_eq!(
                cut_off(&events),
                [format!("{HALT_CUT_OFF}: {OTHER}, {SYMBOL}")]
            );
        }
        let early = flattened(&rig);
        there(&mut rig, &[], position_on(OTHER, -3), true);
        rig.next_snapshot(2);
        assert_eq!(flattened(&rig), early, "before {before}");
        rig.reconnect(1_000, LOGIN);
        rig.core.hold_exits(false);
        for _ in 0..4 {
            rig.next_snapshot(2);
            there(&mut rig, &[], position_on(OTHER, -3), true);
        }
        assert_eq!(flattened(&rig), [SYMBOL, OTHER], "before {before}");
    }
}

/// A press flattens the contract shown without knowing its net, so one that waited for
/// the next session does too.
#[test]
fn a_kill_that_waited_flattens_the_contract_shown_without_its_net() {
    let mut rig = Rig::open(config(), 2);
    rig.core.hold_exits(true);
    halt(&mut rig);
    rig.reconnect(1_000, LOGIN);
    rig.core.hold_exits(false);
    assert!(flattened(&rig).is_empty());
    rig.after(1_000);
    rig.answer(&[], no_net(), true);
    assert_eq!(flattened(&rig), [SYMBOL]);

    // Shown only since a press that did not wait, a contract waits for its net.
    let mut rig = Rig::open(config(), 2);
    halt(&mut rig);
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    let request = *rig.asked_for(OTHER).last().expect("asked");
    let said = PositionReport {
        symbol: OTHER.to_owned(),
        ..no_net()
    };
    rig.answer_to(request, OTHER, &[], said, true);
    assert_eq!(flattened(&rig), [SYMBOL]);
}

#[test]
fn an_order_of_ours_elsewhere_is_cancelled_too_and_a_foreign_one_is_left() {
    for own in [true, false] {
        let mut rig = Rig::ready();
        halt(&mut rig);
        let mut row = foreign("7", OrderStatus::Working);
        row.symbol = OTHER.to_owned();
        if own {
            (row.id, row.own) = (Some("a1b2-3".to_owned()), true);
        }
        there(&mut rig, &[row], position_on(OTHER, 0), true);
        let wanted: &[&str] = if own { &[SYMBOL, OTHER] } else { &[SYMBOL] };
        assert_eq!(flattened(&rig), wanted, "own {own}");
        assert_eq!(rig.core.kill_bridge().open_elsewhere, own);
    }
}

#[test]
fn a_contract_with_nothing_open_gets_no_flatten_and_is_not_asked_about_again() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    let asked = asked_there(&rig).len();
    for _ in 0..4 {
        rig.next_snapshot(0);
    }
    assert_eq!(asked_there(&rig).len(), asked);
    assert_eq!(flattened(&rig), [SYMBOL]);
    let kill = rig.core.kill_bridge();
    assert!(!kill.own_elsewhere_unknown && !kill.open_elsewhere);
}

#[test]
fn only_a_complete_snapshot_with_a_position_says_what_is_there() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 0), false);
    rig.next_snapshot(0);
    there(&mut rig, &[], unknown_there(), true);
    rig.next_snapshot(0);
    let mut infers = position_on(OTHER, 0);
    infers.inferred = true;
    there(&mut rig, &[], infers, true);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
    rig.next_snapshot(0);
    assert_eq!(asked_there(&rig).len(), 4, "asked for again each time");
    assert_eq!(flattened(&rig), [SYMBOL]);
}

/// Sent before the press, the answer may be older than what is open now.
#[test]
fn an_answer_to_an_earlier_question_does_not_count() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    let early = *asked_there(&rig).last().unwrap();
    rig.after(1_000);
    halt(&mut rig);
    rig.answer_to(early, OTHER, &[], position_on(OTHER, 0), true);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
}

#[test]
fn a_contract_closed_by_the_switch_counts_as_closed_once_stated() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    let request = rig.flattens()[1].0;
    rig.flattened(request);
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    let kill = rig.core.kill_bridge();
    assert!(!kill.open_elsewhere && !kill.own_elsewhere_unknown);
    // Nothing of it holds an entry when the trader goes there.
    rig.core.resume();
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    assert_eq!(rig.core.closes_in_flight(), 0);
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_lost_link_makes_every_contract_be_read_again_and_repeats_no_flatten() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
    rig.reconnect(1_000, LOGIN);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
    rig.snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

#[test]
fn another_account_is_swept_by_no_press_made_on_the_first() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    let asked = asked_there(&rig).len();
    rig.say(account(LOGIN + 1));
    rig.next_snapshot(2);
    rig.next_snapshot(2);
    assert_eq!(asked_there(&rig).len(), asked);
    assert!(!rig.core.kill_bridge().held_here);
    rig.say(account(LOGIN));
    rig.next_snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER], "back, it is still owed");
}

#[test]
fn a_press_with_no_session_is_sent_once_when_the_account_is_named() {
    let mut rig = Rig::ready();
    rig.hear(ExecEvent::Disconnected);
    assert_eq!(blocked(&halt(&mut rig)), Some(HALT_OWED));
    rig.connect(LOGIN);
    rig.snapshot(2);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    rig.reconnect(1_000, LOGIN);
    rig.snapshot(2);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

#[test]
fn a_press_that_knew_no_account_is_not_sent_where_no_entry_may_go() {
    let mut rig = Rig::unconnected(config());
    halt(&mut rig);
    rig.start_session();
    rig.say(broker_link(true));
    let real = account_of(LOGIN, "example-real", TradeMode::Real, MarginMode::Netting);
    assert_eq!(blocked(&rig.say(real)), Some(OWED_UNTAKEN));
    rig.snapshot(2);
    assert!(rig.flattens().is_empty());
}

#[test]
fn a_halt_that_only_stands_reads_every_contract_and_closes_none() {
    let mut rig = held();
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert!(rig.flattens().is_empty());
    let kill = rig.core.kill_bridge();
    assert!(
        kill.open_elsewhere && !kill.late,
        "nothing closes it, so nothing is late"
    );
}

#[test]
fn a_contract_left_open_is_late_12_s_after_the_press() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    for _ in 0..11 {
        rig.next_snapshot(0);
    }
    assert!(!rig.core.kill_bridge().late);
    rig.next_snapshot(0);
    assert!(rig.core.kill_bridge().late);
}

#[test]
fn a_chart_moved_after_the_press_is_closed_like_the_others() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
    rig.press(|core| core.set_symbol(CHART));
    rig.next_snapshot(1);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER], "shown at the press");
}

/// A close sent there before the switch still counts, and its end is read there.
#[test]
fn an_exit_on_its_way_elsewhere_is_finished_by_the_reads_of_the_switch() {
    let mut rig = Rig::open(config(), 2);
    rig.press(|core| core.close(CloseAmount::All));
    let sent = rig.placed().pop().unwrap();
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    let request = *asked_there(&rig).last().unwrap();
    rig.answer_to(request, OTHER, &[], position_on(OTHER, 0), true);
    halt(&mut rig);
    rig.order(report(&sent, OrderStatus::Filled, 2));
    rig.flattened(rig.flattens()[1].0);
    rig.after(1_000);
    let request = *rig.asked_for(SYMBOL).last().unwrap();
    rig.answer_to(request, SYMBOL, &[], position_on(SYMBOL, 0), true);
    assert_eq!(flattened(&rig), [OTHER, SYMBOL], "known to be open");
    assert!(!rig.core.kill_bridge().open_elsewhere);
}

/// An own order or a position is known, whatever else the plugin cannot say.
#[test]
fn a_contract_known_to_be_open_is_closed_without_the_rest_of_its_state() {
    let row = ours(OrderStatus::Working);
    for (rows, said, complete) in [
        (vec![row], unknown_there(), true),
        (Vec::new(), position_on(OTHER, 3), false),
    ] {
        for shown in [false, true] {
            let mut rig = Rig::ready();
            halt(&mut rig);
            if shown {
                rig.press(|core| core.set_symbol(OTHER_CHART));
                rig.after(1_000);
            }
            there(&mut rig, &rows, said.clone(), complete);
            assert_eq!(flattened(&rig), [SYMBOL, OTHER], "shown {shown}");
            rig.after(1_000);
            there(&mut rig, &rows, said.clone(), complete);
            assert_eq!(flattened(&rig), [SYMBOL, OTHER], "once");
        }
    }
}

#[test]
fn a_position_opened_after_the_contract_was_seen_flat_is_not_closed_by_the_old_press() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    rig.reconnect(1_000, LOGIN);
    rig.snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL]);
    assert!(rig.core.kill_bridge().open_elsewhere);
}

#[test]
fn a_press_with_no_session_leaves_nothing_of_the_one_before_to_be_sent() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    rig.hear(ExecEvent::Disconnected);
    assert_eq!(blocked(&halt(&mut rig)), Some(HALT_OWED));
    rig.connect(LOGIN);
    rig.snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, SYMBOL, OTHER]);
}

#[test]
fn an_older_answer_does_not_take_back_a_newer_one() {
    for complete in [true, false] {
        // No flatten leaves, whose own row would keep the contract open.
        let mut rig = held();
        rig.after(1_000);
        let older = *asked_there(&rig).last().unwrap();
        rig.after(1_000);
        there(&mut rig, &[], position_on(OTHER, 1), complete);
        rig.answer_to(older, OTHER, &[], position_on(OTHER, 0), true);
        assert!(rig.core.kill_bridge().open_elsewhere, "{complete}");
    }
}

/// The account's snapshot does not list it any more, and nobody said that it ended.
#[test]
fn an_order_nobody_ended_is_open_still_after_another_account_and_back() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    there(
        &mut rig,
        &[ours(OrderStatus::Working)],
        position_on(OTHER, 0),
        true,
    );
    rig.reconnect(1_000, LOGIN + 1);
    rig.reconnect(1_000, LOGIN);
    rig.snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    assert!(rig.core.kill_bridge().open_elsewhere);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

#[test]
fn a_bad_answer_about_another_contract_leaves_the_position_shown_known() {
    let mut rig = Rig::open(config(), 2);
    halt(&mut rig);
    // It lists an order of the contract shown.
    let wrong = foreign("7", OrderStatus::Working);
    there(&mut rig, &[wrong], position_on(OTHER, 0), true);
    assert_eq!(rig.net(), dec(2));
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
}

// --- a contract the plugin is silent about --------------------------------

/// The switch is on, and 6 s passed in which the plugin did not say what is there.
fn silent() -> Rig {
    let mut rig = Rig::ready();
    halt(&mut rig);
    assert!(unread(&rig).is_empty());
    let steps = WAIT_MS / 1_000;
    for _ in 0..steps {
        there(&mut rig, &[], unknown_there(), true);
        rig.next_snapshot(0);
    }
    rig
}

#[test]
fn a_contract_nobody_states_is_named_and_the_trader_may_acknowledge_it() {
    let mut rig = silent();
    assert_eq!(unread(&rig), [OTHER]);
    assert!(HALT_UNREAD.contains("the broker's own terminal"));
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
    acknowledge(&mut rig);
    assert!(unread(&rig).is_empty());
    let kill = rig.core.kill_bridge();
    assert!(kill.halted && !kill.own_elsewhere_unknown && !kill.open_elsewhere);
    // The plugin stays silent, and he is not asked again.
    for _ in 0..8 {
        rig.next_snapshot(0);
    }
    assert!(unread(&rig).is_empty());
    assert!(!rig.core.kill_bridge().own_elsewhere_unknown);
}

#[test]
fn an_acknowledged_contract_that_turns_out_open_is_open_again_and_another_press_closes_it() {
    let mut rig = silent();
    acknowledge(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert!(rig.core.kill_bridge().open_elsewhere);
    assert_eq!(flattened(&rig), [SYMBOL], "he said that nothing was open");
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, SYMBOL, OTHER]);
}

#[test]
fn an_acknowledgement_is_of_one_press_and_one_account() {
    let mut rig = silent();
    acknowledge(&mut rig);
    halt(&mut rig);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);

    let mut rig = silent();
    acknowledge(&mut rig);
    rig.say(account(LOGIN + 1));
    halt(&mut rig);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
}

/// All an answer may say after a plugin restarted, and it says that every second.
#[test]
fn an_acknowledged_order_that_stays_unknown_does_not_open_the_contract_again() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    let row = ours(OrderStatus::Unknown);
    for _ in 0..7 {
        there(&mut rig, std::slice::from_ref(&row), unknown_there(), true);
        rig.next_snapshot(0);
    }
    assert_eq!(unread(&rig), [OTHER]);
    acknowledge(&mut rig);
    for _ in 0..8 {
        there(&mut rig, std::slice::from_ref(&row), unknown_there(), true);
        let kill = rig.core.kill_bridge();
        assert!(!kill.open_elsewhere && !kill.own_elsewhere_unknown);
        rig.next_snapshot(0);
    }
    assert!(unread(&rig).is_empty());
}

#[test]
fn a_late_answer_to_a_flatten_opens_an_acknowledged_contract_and_names_it_again() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    for _ in 0..7 {
        there(
            &mut rig,
            &[ours(OrderStatus::Unknown)],
            unknown_there(),
            true,
        );
        rig.next_snapshot(0);
    }
    acknowledge(&mut rig);
    let request = rig.flattens()[1].0;
    let live = ours(OrderStatus::Working);
    rig.flatten_answer(request, true, &[live], None, None);
    assert!(rig.core.kill_bridge().open_elsewhere);
    assert_eq!(unread(&rig), [OTHER]);
    acknowledge(&mut rig);
    assert!(!rig.core.kill_bridge().open_elsewhere);
}

#[test]
fn a_fill_of_an_acknowledged_order_that_is_still_unknown_opens_the_contract_once() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    for _ in 0..7 {
        there(
            &mut rig,
            &[ours(OrderStatus::Unknown)],
            unknown_there(),
            true,
        );
        rig.next_snapshot(0);
    }
    acknowledge(&mut rig);
    let mut row = ours(OrderStatus::Unknown);
    row.filled = dec(1);
    there(&mut rig, std::slice::from_ref(&row), unknown_there(), true);
    assert!(rig.core.kill_bridge().open_elsewhere);
    acknowledge(&mut rig);
    rig.next_snapshot(0);
    there(&mut rig, &[row], unknown_there(), true);
    assert!(!rig.core.kill_bridge().open_elsewhere, "nothing new");
}

#[test]
fn a_fill_heard_after_the_list_was_shown_is_not_acknowledged_with_it() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    let mut row = ours(OrderStatus::Unknown);
    for _ in 0..7 {
        there(&mut rig, std::slice::from_ref(&row), unknown_there(), true);
        rig.next_snapshot(0);
    }
    let shown = rig.core.reconcile_report().revision;
    row.filled = dec(1);
    there(&mut rig, std::slice::from_ref(&row), unknown_there(), true);
    assert!(rig.core.ack_reconcile(shown).is_err());
    let line = rig.unsent().join(" ");
    assert!(
        line.contains("a1b2-3: may still be live, 1 filled"),
        "{line}"
    );
    acknowledge(&mut rig);
    // Checked, and it fills more.
    row.filled = dec(2);
    rig.next_snapshot(0);
    there(&mut rig, &[row], unknown_there(), true);
    let line = rig.unsent().join(" ");
    assert!(line.contains("an order there may have traded"), "{line}");
}

/// Of an earlier run, and over before this one heard of it.
#[test]
fn a_fill_of_an_order_never_heard_of_is_not_acknowledged_unseen() {
    let mut rig = silent();
    let shown = rig.core.reconcile_report().revision;
    let mut row = ours(OrderStatus::Filled);
    row.filled = row.quantity;
    rig.order(row.clone());
    assert!(rig.core.ack_reconcile(shown).is_err());
    let line = rig.unsent().join(" ");
    assert!(line.contains("an order there may have traded"), "{line}");
    acknowledge(&mut rig);
    // Every snapshot of the day repeats it.
    rig.next_snapshot(0);
    there(&mut rig, &[row], unknown_there(), true);
    assert!(!rig.core.kill_bridge().open_elsewhere);
}

#[test]
fn a_flatten_that_is_owed_stays_owed_over_a_lost_link() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    rig.reconnect(1_000, LOGIN);
    rig.snapshot(0);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

/// He looked while the list said less.
#[test]
fn what_is_heard_after_the_list_was_shown_is_not_acknowledged_with_it() {
    let mut rig = silent();
    let shown = rig.core.reconcile_report().revision;
    rig.say(PluginToHostMsg::PositionReport(position_on(OTHER, 4)));
    assert!(rig.core.ack_reconcile(shown).is_err());
    assert!(rig.core.kill_bridge().open_elsewhere);
    let line = rig.unsent().join(" ");
    assert!(line.contains("last said that 4 is open"), "{line}");
    acknowledge(&mut rig);
    assert!(!rig.core.kill_bridge().open_elsewhere);
}

#[test]
fn an_acknowledgement_is_over_once_the_contract_was_stated_on_the_chart() {
    let mut rig = silent();
    acknowledge(&mut rig);
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    rig.press(|core| core.set_symbol(CHART));
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
}

/// An order of ours there blocks the switch, and only the line can clear it.
#[test]
fn a_contract_outside_the_map_is_named_though_it_is_stated() {
    let mut rig = Rig::ready();
    let mut row = ours(OrderStatus::Unknown);
    row.symbol = "DOLF27".to_owned();
    halt(&mut rig);
    rig.order(row.clone());
    for _ in 0..2 {
        rig.after(1_000);
        let request = *rig.asked_for("DOLF27").last().unwrap();
        let flat = position_on("DOLF27", 0);
        rig.answer_to(request, "DOLF27", std::slice::from_ref(&row), flat, true);
    }
    assert_eq!(unread(&rig), ["DOLF27"]);
    acknowledge(&mut rig);
    rig.after(1_000);
    assert!(!rig.core.kill_bridge().open_elsewhere);
    assert!(unread(&rig).is_empty());
}

/// The plugin refuses it, and the press would be spent.
#[test]
fn a_press_with_the_broker_away_leaves_the_flatten_there_owed() {
    let mut rig = Rig::ready();
    rig.order(ours(OrderStatus::Working));
    rig.say(broker_link(false));
    halt(&mut rig);
    assert_eq!(flattened(&rig), [SYMBOL]);
    rig.say(broker_link(true));
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 2), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

/// Without a position the plugin would cancel the stop there and close nothing.
#[test]
fn a_position_known_elsewhere_waits_for_the_snapshot_that_states_it() {
    let mut rig = Rig::ready();
    rig.say(PluginToHostMsg::PositionReport(position_on(OTHER, 2)));
    halt(&mut rig);
    there(&mut rig, &[], unknown_there(), true);
    assert_eq!(flattened(&rig), [SYMBOL]);
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 2), true);
    assert_eq!(flattened(&rig), [SYMBOL, OTHER]);
}

/// Nobody can move a chart there, so the line is the only way to clear it.
#[test]
fn a_contract_outside_the_map_is_named_and_acknowledged_and_never_flattened() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    rig.say(PluginToHostMsg::PositionReport(position_on("DOLF27", 2)));
    for _ in 0..6 {
        there(&mut rig, &[], position_on(OTHER, 0), true);
        rig.next_snapshot(0);
    }
    assert_eq!(unread(&rig), ["DOLF27"]);
    assert_eq!(flattened(&rig), [SYMBOL]);
    acknowledge(&mut rig);
    assert!(!rig.core.kill_bridge().open_elsewhere);
    assert!(!rig.core.kill_bridge().own_elsewhere_unknown);
}

/// Closed by the switch, and the plugin says nothing of it any more.
#[test]
fn a_closed_contract_nobody_states_may_be_acknowledged_once_its_flatten_was_answered() {
    let mut rig = Rig::ready();
    halt(&mut rig);
    for _ in 0..7 {
        there(&mut rig, &[], position_on(OTHER, 1), true);
        rig.next_snapshot(0);
    }
    assert!(unread(&rig).is_empty(), "stated, and open");
    halt(&mut rig);
    there(&mut rig, &[], position_on(OTHER, 1), true);
    let request = rig.flattens().pop().unwrap().0;
    for _ in 0..5 {
        there(&mut rig, &[], unknown_there(), true);
        rig.next_snapshot(0);
        assert!(unread(&rig).is_empty());
    }
    rig.flattened(request);
    there(&mut rig, &[], unknown_there(), true);
    rig.next_snapshot(0);
    assert_eq!(unread(&rig), [OTHER]);
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
    acknowledge(&mut rig);
    let kill = rig.core.kill_bridge();
    assert!(!kill.open_elsewhere && !kill.own_elsewhere_unknown);
    for (request, ..) in rig.flattens() {
        rig.flattened(request);
    }
    for _ in 0..7 {
        rig.next_snapshot(0);
    }
    assert!(!rig.core.kill_bridge().late, "13 s after the press");
}

/// Its answer says more than the trader could.
#[test]
fn a_contract_is_not_named_while_its_flatten_may_still_be_answered() {
    let row = ours(OrderStatus::Working);
    let mut rig = Rig::ready();
    halt(&mut rig);
    for _ in 0..4 {
        rig.next_snapshot(0);
    }
    there(&mut rig, &[row], unknown_there(), true);
    let request = rig.flattens().pop().unwrap().0;
    for _ in 0..3 {
        rig.next_snapshot(0);
    }
    assert!(unread(&rig).is_empty());
    rig.flattened(request);
    assert_eq!(unread(&rig), [OTHER]);
}

/// Open when it was last stated, and then no answer at all, or no whole one.
#[test]
fn an_open_contract_that_falls_silent_is_named_6_s_after_it_was_last_stated() {
    for answers in [false, true] {
        let mut rig = Rig::ready();
        halt(&mut rig);
        for _ in 0..8 {
            there(&mut rig, &[], position_on(OTHER, 1), true);
            rig.next_snapshot(0);
        }
        rig.flattened(rig.flattens()[1].0);
        there(&mut rig, &[], position_on(OTHER, 1), true);
        for _ in 0..5 {
            rig.next_snapshot(0);
            if answers {
                there(&mut rig, &[], unknown_there(), true);
            }
            assert!(unread(&rig).is_empty(), "answers {answers}");
        }
        rig.next_snapshot(0);
        assert_eq!(unread(&rig), [OTHER], "answers {answers}");
        assert!(rig.core.kill_bridge().own_elsewhere_unknown);
        acknowledge(&mut rig);
        let kill = rig.core.kill_bridge();
        assert!(!kill.open_elsewhere && !kill.own_elsewhere_unknown);
        let asked = asked_there(&rig).len();
        rig.next_snapshot(0);
        assert_eq!(asked_there(&rig).len(), asked + 1, "still asked about");
    }
}

/// He can only answer for an order that the line names.
#[test]
fn the_line_names_every_order_that_may_be_live_there() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::limit(
        quantick_engine::Side::Buy,
        dec(1),
        dec(100),
    ));
    rig.order(report(&sent, OrderStatus::Working, 0));
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.after(1_000);
    there(&mut rig, &[], position_on(OTHER, 0), true);
    halt(&mut rig);
    for _ in 0..6 {
        rig.after(1_000);
        rig.say(PluginToHostMsg::Pong { seq: 0 });
    }
    assert_eq!(flattened(&rig), [OTHER, SYMBOL], "it needs no answer first");
    let line = rig.unsent().join(" ");
    assert!(line.contains(HALT_UNREAD), "{line}");
    let live = format!("{}: the plugin last said that it is live", sent.id);
    assert!(line.contains(&live), "{line}");
    let shown = rig.core.reconcile_report().revision;
    assert_eq!(rig.core.ack_reconcile(shown), Ok(()));
    assert!(!rig.core.kill_bridge().open_elsewhere);
    // It is live after all.
    rig.order(report(&sent, OrderStatus::Working, 0));
    assert!(rig.core.kill_bridge().open_elsewhere);
}

#[test]
fn a_halt_that_stands_for_two_accounts_is_acknowledged_on_each() {
    let on = |login| HaltedAccount {
        login,
        server: "example-demo".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    };
    let mut rig = Rig::ready();
    rig.press(|core| {
        core.hold_halt(&[on(LOGIN), on(LOGIN + 1)]);
        Vec::new()
    });
    for _ in 0..=WAIT_MS / 1_000 {
        rig.next_snapshot(0);
    }
    assert_eq!(unread(&rig), [OTHER]);
    acknowledge(&mut rig);
    rig.say(account(LOGIN + 1));
    assert!(rig.core.kill_bridge().own_elsewhere_unknown);
}

#[test]
fn a_contract_stated_in_the_end_needs_no_acknowledgement() {
    let mut rig = silent();
    there(&mut rig, &[], position_on(OTHER, 0), true);
    assert!(unread(&rig).is_empty());
    assert!(!rig.core.kill_bridge().own_elsewhere_unknown);
}

#[test]
fn clearing_the_switch_takes_its_lines_away() {
    let mut rig = silent();
    let shown = rig.core.reconcile_report().revision;
    rig.core.resume();
    assert_ne!(rig.core.reconcile_report().revision, shown);
    assert!(unread(&rig).is_empty());
    rig.flattened(rig.flattens()[0].0);
    rig.next_snapshot(0);
    rig.submit(OrderIntent::market(quantick_engine::Side::Buy, dec(1)));
}

#[test]
fn a_halt_that_only_stands_holds_its_own_accounts_and_a_press_every_one() {
    let away = HaltedAccount {
        login: LOGIN + 1,
        server: "example-demo".to_owned(),
        trade_mode: quantick_trading::TradeMode::Unknown,
    };
    let mut rig = Rig::unconnected(config());
    rig.core.hold_halt(from_ref(&away));
    assert!(rig.core.halted(), "while no account is named");
    rig.connect(LOGIN);
    rig.snapshot(0);
    assert!(!rig.core.halted(), "another account");
    let buy = OrderIntent::market(quantick_engine::Side::Buy, dec(1));
    let events = rig.press(|core| core.submit(buy));
    assert!(matches!(events[..], [VenueEvent::Placed(_)]), "{events:?}");
    assert!(rig.flattens().is_empty(), "it sends nothing by itself");

    halt(&mut rig);
    assert!(rig.core.halted(), "a press of this run");
    rig.connect(LOGIN + 2);
    assert!(rig.core.halted(), "on whatever account is named after it");

    let mut rig = Rig::unconnected(config());
    rig.core.hold_halt(&[]);
    rig.connect(LOGIN);
    rig.snapshot(0);
    let events = rig.press(|core| core.submit(buy));
    assert_eq!(events, [VenueEvent::Rejected(RejectReason::KillHalted)]);
}
