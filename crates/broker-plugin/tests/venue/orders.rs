//! The rule for one order: sent once whatever happens, in doubt after each of
//! four causes, and released by nothing but a report that names it or the trader.

use std::slice::from_ref;

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{
    HALT_CLOSED_NOTHING, LINK_DOWN, NO_ACCOUNT, NO_BRACKET, NO_CONDITION, NO_STOP_ENTRY, NOT_VALID,
    OTHER_ACCOUNT, WAIT_MS,
};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    EntryGate, HostToPluginMsg, MarginMode, OrderKind, OrderPlace, OrderReport, OrderRole,
    OrderStatus, PluginToHostMsg, RefusalReason, TradeMode,
};
use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    Bracket, CancelReason, OrderId, OrderIntent, RejectReason, VenueEvent, VenueNotice,
    VenueRequest,
};

use crate::rig::{
    LOGIN, OTHER, OTHER_CHART, PRICE, Rig, SYMBOL, account, account_name, account_of, broker_link,
    config, dec, foreign, gate, position, position_on, refused, report, said,
};

fn limit() -> OrderIntent {
    OrderIntent::limit(Side::Buy, dec(2), dec(PRICE - 50))
}

fn blocked(events: &[VenueEvent]) -> Option<&'static str> {
    match events {
        [VenueEvent::Rejected(RejectReason::Blocked(sentence))] => Some(sentence),
        _ => None,
    }
}

fn lost(notice: &VenueNotice) -> bool {
    matches!(
        notice,
        VenueNotice::OutcomeUnknown {
            request: VenueRequest::Submit,
            ..
        }
    )
}

/// One order sent and never answered, in doubt since.
fn doubtful() -> (Rig, OrderId, OrderPlace) {
    let mut rig = Rig::ready();
    let (id, sent) = rig.submit(limit());
    rig.after(WAIT_MS);
    assert_eq!(rig.in_doubt(), from_ref(&sent.id));
    (rig, id, sent)
}

/// One order the plugin reported as `status`.
fn reported(status: OrderStatus) -> (Rig, OrderId, OrderPlace) {
    let mut rig = Rig::ready();
    let (id, sent) = rig.submit(limit());
    rig.order(report(&sent, status, 0));
    assert!(rig.in_doubt().is_empty());
    (rig, id, sent)
}

/// Ask anew and answer with these rows, flat.
fn read(rig: &mut Rig, rows: &[OrderReport]) {
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    rig.answer(rows, position(0), true);
}

// --- sent once ------------------------------------------------------------

#[test]
fn an_order_leaves_as_it_was_asked_for_and_under_its_own_id() {
    let mut rig = Rig::ready();
    let (_, first) = rig.submit(limit());
    let (_, second) = rig.submit(OrderIntent::market(Side::Sell, dec(1)));
    assert_eq!(first.id, "k7f2-1");
    assert_eq!(second.id, "k7f2-2");
    assert_eq!(first.symbol, SYMBOL);
    assert_eq!(
        (first.kind, first.role),
        (OrderKind::Limit, OrderRole::Entry)
    );
    assert_eq!(
        (first.quantity, first.price),
        (dec(2), Some(dec(PRICE - 50)))
    );
    assert_eq!((second.kind, second.price), (OrderKind::Market, None));
}

#[test]
fn time_alone_never_sends_an_order_again() {
    let mut rig = Rig::ready();
    rig.submit(limit());
    for seq in 0..100 {
        rig.after(1_000);
        rig.say(PluginToHostMsg::Pong { seq });
    }
    assert_eq!(rig.placed().len(), 1);
}

#[test]
fn no_reconnect_sends_an_order_again() {
    for wait in [0, 1_000, 60_000] {
        let mut rig = Rig::ready();
        rig.submit(limit());
        rig.reconnect(wait, LOGIN);
        rig.snapshot(0);
        rig.after(WAIT_MS);
        assert_eq!(rig.placed().len(), 1, "after {wait} ms");
    }
}

#[test]
fn no_snapshot_sends_an_order_again() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(limit());
    read(&mut rig, &[]);
    read(&mut rig, &[report(&sent, OrderStatus::Unknown, 0)]);
    read(&mut rig, &[report(&sent, OrderStatus::Rejected, 0)]);
    read(&mut rig, &[]);
    assert_eq!(rig.placed().len(), 1);
}

#[test]
fn a_login_change_and_back_sends_nothing_again() {
    let mut rig = Rig::ready();
    rig.submit(limit());
    for login in [LOGIN + 1, LOGIN] {
        rig.say(account(login));
        rig.after(1_000);
        rig.snapshot(0);
    }
    assert_eq!(rig.placed().len(), 1);
    assert_eq!(rig.in_doubt().len(), 1, "and it still blocks at home");
}

#[test]
fn a_symbol_change_and_back_sends_nothing_again() {
    let mut rig = Rig::ready();
    rig.submit(limit());
    rig.core.set_symbol(OTHER_CHART);
    rig.after(1_000);
    rig.core.set_symbol(crate::rig::CHART);
    rig.after(1_000);
    rig.snapshot(0);
    assert_eq!(rig.placed().len(), 1);
}

#[test]
fn an_order_is_only_for_the_session_it_was_sent_in() {
    let mut rig = Rig::ready();
    rig.core.submit(limit());
    // It waits to be collected while its session ends and another one starts.
    rig.hear(ExecEvent::Disconnected);
    rig.connect(LOGIN);
    let sessions = rig.log.iter().filter_map(|(session, message)| {
        matches!(message, HostToPluginMsg::OrderPlace(_)).then_some(*session)
    });
    assert_eq!(sessions.collect::<Vec<_>>(), [1]);
    assert_eq!(rig.in_doubt().len(), 1);
}

#[test]
fn another_run_finds_its_orders_again_and_sends_none() {
    let (_, _, sent) = reported(OrderStatus::Working);
    let mut later = config();
    later.run = "m3x9".to_owned();
    let mut rig = Rig::unconnected(later);
    rig.connect(LOGIN);
    rig.answer(
        &[report(&sent, OrderStatus::PartiallyFilled, 1)],
        position(1),
        true,
    );
    assert!(rig.placed().is_empty());
    let [found] = rig.core.working_orders() else {
        panic!("{:?}", rig.core.working_orders());
    };
    assert_eq!(found.quantity, dec(1), "what is left of it");
    assert_eq!(rig.net(), dec(1), "its earlier fill is in the position");

    let id = found.id;
    assert!(rig.cancel(id).is_empty());
    let (_, cancel) = rig.log.last().unwrap();
    assert!(matches!(cancel, HostToPluginMsg::OrderCancel { id, .. } if *id == sent.id));
    let (_, next) = rig.submit(limit());
    assert!(next.id.starts_with("m3x9-"), "{}", next.id);
}

#[test]
fn an_order_another_run_left_unknown_blocks_this_one() {
    let (_, _, sent) = reported(OrderStatus::Working);
    let mut later = config();
    later.run = "m3x9".to_owned();
    let mut rig = Rig::unconnected(later);
    rig.connect(LOGIN);
    let unknown = report(&sent, OrderStatus::Unknown, 0);
    rig.answer(&[unknown], position(0), true);
    assert_eq!(rig.in_doubt(), [sent.id]);
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
}

// --- on its way -----------------------------------------------------------

#[test]
fn an_order_on_its_way_blocks_no_other_until_six_seconds() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(limit());
    rig.after(WAIT_MS - 1);
    assert_eq!(rig.core.entry_block(), None);
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    let events = rig.after(1);
    assert_eq!(said(&events, lost), 1);
    assert_eq!(rig.in_doubt(), [sent.id]);
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
}

// --- the four causes of a doubt -------------------------------------------

#[test]
fn cause_one_no_answer_in_six_seconds() {
    let (rig, ..) = doubtful();
    assert_eq!(rig.core.link_state(), quantick_trading::LinkState::Lost);
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(limit());
    for seq in 0..6 {
        rig.after(1_000);
        rig.say(PluginToHostMsg::Pong { seq });
    }
    assert_eq!(rig.in_doubt(), [sent.id], "also while the plugin talks");
}

#[test]
fn cause_two_the_session_or_the_login_ends_before_the_broker_had_it() {
    for queued in [false, true] {
        for by_login in [false, true] {
            let case = format!("queued {queued}, by login {by_login}");
            let mut rig = Rig::ready();
            let (_, sent) = rig.submit(limit());
            if queued {
                rig.order(report(&sent, OrderStatus::Queued, 0));
            }
            let events = if by_login {
                rig.say(account(LOGIN + 1))
            } else {
                rig.hear(ExecEvent::Disconnected)
            };
            assert_eq!(said(&events, lost), 1, "{case}");
            if by_login {
                assert!(rig.in_doubt().is_empty(), "{case}: not this login's");
                rig.say(account(LOGIN));
            }
            assert_eq!(rig.in_doubt(), [sent.id], "{case}");
        }
    }
}

#[test]
fn cause_three_a_later_full_snapshot_leaves_it_out() {
    for status in [OrderStatus::Queued, OrderStatus::Working] {
        let (mut rig, _, sent) = reported(status);
        read(&mut rig, &[]);
        assert_eq!(rig.in_doubt(), [sent.id], "{status:?}");
    }
}

#[test]
fn cause_four_it_is_reported_unknown() {
    for before in [None, Some(OrderStatus::Queued), Some(OrderStatus::Working)] {
        let mut rig = Rig::ready();
        let (_, sent) = rig.submit(limit());
        if let Some(status) = before {
            rig.order(report(&sent, status, 0));
        }
        let events = rig.order(report(&sent, OrderStatus::Unknown, 0));
        assert_eq!(said(&events, lost), 1, "{before:?}");
        assert_eq!(rig.in_doubt(), [sent.id], "{before:?}");
        assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    }
}

#[test]
fn a_silent_session_counts_as_ended() {
    let (mut rig, _, sent) = reported(OrderStatus::Queued);
    rig.after(WAIT_MS);
    assert_eq!(rig.in_doubt(), [sent.id]);
}

// --- what is no cause -----------------------------------------------------

#[test]
fn an_order_the_broker_holds_survives_the_end_of_the_session() {
    let (mut rig, _, sent) = reported(OrderStatus::Working);
    rig.reconnect(1_000, LOGIN);
    assert!(rig.in_doubt().is_empty());
    rig.answer(&[report(&sent, OrderStatus::Working, 0)], position(0), true);
    assert!(rig.in_doubt().is_empty());
    assert_eq!(rig.core.working_orders().len(), 1);
}

#[test]
fn a_snapshot_asked_for_before_the_order_left_says_nothing_of_it() {
    let mut rig = Rig::ready();
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    let (_, sent) = rig.submit(limit());
    rig.order(report(&sent, OrderStatus::Working, 0));
    rig.answer(&[], position(0), true);
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn an_incomplete_snapshot_leaves_nothing_out() {
    let (mut rig, ..) = reported(OrderStatus::Working);
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], position(0), false);
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn an_order_still_on_its_way_has_its_six_seconds_beside_a_snapshot() {
    let mut rig = Rig::ready();
    rig.submit(limit());
    read(&mut rig, &[]);
    assert!(rig.in_doubt().is_empty());
}

// --- what releases a doubt ------------------------------------------------

#[test]
fn neither_time_nor_sessions_nor_snapshots_release_a_doubt() {
    let (mut rig, _, sent) = doubtful();
    for _ in 0..3 {
        rig.reconnect(2_000, LOGIN);
        rig.snapshot(0);
        read(&mut rig, &[]);
        rig.after(4_000);
        assert_eq!(rig.in_doubt(), from_ref(&sent.id));
    }
    rig.say(broker_link(true));
    read(&mut rig, &[]);
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
}

#[test]
fn every_status_but_unknown_releases_a_doubt_when_it_names_the_order() {
    use OrderStatus::{Cancelled, Expired, Filled, PartiallyFilled, Queued, Rejected, Working};
    for status in [
        Queued,
        Working,
        PartiallyFilled,
        Filled,
        Cancelled,
        Rejected,
        Expired,
    ] {
        for in_snapshot in [false, true] {
            let case = format!("{status:?}, in a snapshot {in_snapshot}");
            let (mut rig, _, sent) = doubtful();
            rig.say(PluginToHostMsg::Pong { seq: 1 });
            rig.snapshot(0);
            assert_eq!(rig.in_doubt().len(), 1, "{case}");
            let row = report(&sent, status, 0);
            if in_snapshot {
                read(&mut rig, &[row]);
            } else {
                rig.order(row);
            }
            assert!(rig.in_doubt().is_empty(), "{case}");
            assert_eq!(rig.core.entry_block(), None, "{case}");
        }
    }
}

#[test]
fn unknown_said_again_does_not_release_a_doubt() {
    let (mut rig, _, sent) = doubtful();
    let events = rig.order(report(&sent, OrderStatus::Unknown, 0));
    assert_eq!(said(&events, lost), 0, "and is not said twice");
    assert_eq!(rig.in_doubt(), [sent.id]);
}

#[test]
fn a_report_on_another_order_releases_nothing() {
    let (mut rig, _, sent) = doubtful();
    let mut other_id = report(&sent, OrderStatus::Working, 0);
    other_id.id = Some("k7f2-9".to_owned());
    let mut other_symbol = report(&sent, OrderStatus::Working, 0);
    other_symbol.symbol = OTHER.to_owned();
    let mut other_side = report(&sent, OrderStatus::Working, 0);
    other_side.side = quantick_plugin_protocol::OrderSide::Sell;
    let mut not_ours = report(&sent, OrderStatus::Working, 0);
    not_ours.own = false;
    for row in [other_id, other_symbol, other_side, not_ours] {
        rig.order(row);
        assert_eq!(rig.in_doubt(), from_ref(&sent.id));
    }
}

#[test]
fn a_report_under_another_login_releases_nothing() {
    let (mut rig, _, sent) = doubtful();
    rig.say(account(LOGIN + 1));
    rig.order(report(&sent, OrderStatus::Cancelled, 0));
    rig.say(account(LOGIN));
    assert_eq!(rig.in_doubt(), from_ref(&sent.id));
    rig.after(1_000);
    rig.answer(
        &[report(&sent, OrderStatus::Cancelled, 0)],
        position(0),
        true,
    );
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn an_order_refused_for_its_account_was_never_live() {
    let refusal = |sent: &OrderPlace, reason| OrderReport {
        reason,
        ..report(sent, OrderStatus::Rejected, 0)
    };
    // Said in time, or after the account it names was left.
    for late in [false, true] {
        let mut rig = Rig::ready();
        let (_, sent) = rig.submit(limit());
        if late {
            rig.say(account(LOGIN + 1));
            rig.order(refusal(&sent, None));
            rig.order(refusal(&sent, Some(RefusalReason::Other)));
            assert_eq!(
                rig.core.doubt_on().is_some(),
                late,
                "only that reason counts"
            );
        }
        let events = rig.order(refusal(&sent, Some(RefusalReason::AccountMismatch)));
        let [VenueEvent::Rejected(said)] = events.as_slice() else {
            panic!("{events:?}");
        };
        assert!(said.to_string().contains(OTHER_ACCOUNT), "{said}");
        assert_eq!(rig.core.doubt_on(), None, "late {late}");
        rig.say(account(LOGIN));
        rig.next_snapshot(0);
        assert!(rig.in_doubt().is_empty());
    }
}

#[test]
fn a_refusal_for_the_account_counts_while_no_account_is_known() {
    let (mut rig, id, sent) = reported(OrderStatus::Queued);
    rig.hear(refused(Some("exec_account")));
    let before = rig.log.len();
    let events = rig.cancel(id);
    assert_eq!(
        events,
        [VenueEvent::Rejected(RejectReason::Blocked(NO_ACCOUNT))]
    );
    assert_eq!(
        rig.log.len(),
        before,
        "nothing that names an account leaves"
    );
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(rig.core.working_orders().len(), 1, "credited to nobody");
    rig.order(OrderReport {
        reason: Some(RefusalReason::AccountMismatch),
        ..report(&sent, OrderStatus::Rejected, 0)
    });
    assert!(rig.core.working_orders().is_empty());
}

#[test]
fn a_line_that_may_have_been_anything_holds_no_cancel() {
    let (mut rig, id, _) = reported(OrderStatus::Working);
    rig.hear(refused(None));
    assert!(rig.cancel(id).is_empty());
    let (_, cancel) = rig.log.last().unwrap();
    assert_eq!(cancel.account(), Some(&account_name(LOGIN)));
}

#[test]
fn a_late_report_moves_no_order_of_an_earlier_run_to_another_account() {
    let (_, _, sent) = reported(OrderStatus::Working);
    let mut later = config();
    later.run = "m3x9".to_owned();
    let mut rig = Rig::unconnected(later);
    rig.connect(LOGIN);
    let row = report(&sent, OrderStatus::Unknown, 0);
    rig.answer(from_ref(&row), position(0), true);
    rig.say(account(LOGIN + 1));
    rig.order(row);
    assert!(rig.in_doubt().is_empty());
    rig.say(account(LOGIN));
    rig.next_snapshot(0);
    assert_eq!(rig.in_doubt(), from_ref(&sent.id));
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
}

#[test]
fn an_order_of_an_earlier_run_blocks_on_the_account_it_is_heard_on_last() {
    let (_, _, sent) = reported(OrderStatus::Working);
    let mut later = config();
    later.run = "m3x9".to_owned();
    let mut rig = Rig::unconnected(later);
    rig.start_session();
    rig.say(broker_link(true));
    rig.say(gate(EntryGate::Allowed));
    let row = report(&sent, OrderStatus::Unknown, 0);
    for mode in [TradeMode::Unknown, TradeMode::Demo] {
        rig.say(account_of(LOGIN, "example-demo", mode, MarginMode::Netting));
        rig.after(1_000);
        rig.answer(from_ref(&row), position(0), true);
        assert_eq!(rig.in_doubt(), from_ref(&sent.id), "{mode:?}");
    }
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    rig.order(report(&sent, OrderStatus::Cancelled, 0));
    assert_eq!(rig.core.entry_block(), None);
    assert_eq!(rig.core.doubt_on(), None);
}

#[test]
fn an_order_and_its_cancel_name_the_account_the_order_was_sent_on() {
    let (mut rig, id, sent) = reported(OrderStatus::Working);
    assert_eq!(sent.account, account_name(LOGIN));
    rig.say(account(LOGIN + 1));
    rig.cancel(id);
    let (_, cancel) = rig.log.last().unwrap();
    assert!(matches!(cancel, HostToPluginMsg::OrderCancel { .. }));
    assert_eq!(cancel.account(), Some(&account_name(LOGIN)));
}

#[test]
fn a_report_before_the_account_is_named_releases_nothing() {
    let (mut rig, _, sent) = doubtful();
    rig.hear(ExecEvent::Disconnected);
    rig.start_session();
    rig.say(broker_link(true));
    rig.order(report(&sent, OrderStatus::Cancelled, 0));
    rig.say(account(LOGIN));
    assert_eq!(rig.in_doubt(), [sent.id]);
}

#[test]
fn the_trader_releases_the_list_he_was_shown_and_no_later_one() {
    let mut rig = Rig::ready();
    rig.submit(limit());
    rig.submit(limit());
    rig.after(WAIT_MS - 1);
    let early = rig.core.reconcile_report().revision;
    rig.after(1);
    assert!(rig.core.ack_doubts(early).is_err());
    assert_eq!(rig.in_doubt().len(), 2);
    rig.acknowledge();
    assert!(rig.in_doubt().is_empty());
}

#[test]
fn an_acknowledged_order_said_unknown_blocks_nothing_and_can_still_be_cancelled() {
    let (mut rig, id, sent) = doubtful();
    rig.acknowledge();
    rig.say(PluginToHostMsg::Pong { seq: 1 });
    rig.answer(&[report(&sent, OrderStatus::Unknown, 0)], position(0), true);
    assert_eq!(rig.core.entry_block(), None);
    assert!(rig.cancel(id).is_empty());
    rig.order(report(&sent, OrderStatus::Working, 0));
    assert_eq!(rig.core.working_orders().len(), 1, "it turned up after all");
}

#[test]
fn a_ticket_said_late_is_another_list() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(limit());
    let mut unnamed = report(&sent, OrderStatus::Unknown, 0);
    unnamed.venue_ref = None;
    rig.order(unnamed);
    let shown = rig.core.reconcile_report().revision;
    rig.order(report(&sent, OrderStatus::Unknown, 0));
    assert_eq!(
        rig.core.reconcile_report().mismatches[0].ticket,
        Some(998_876)
    );
    assert!(rig.core.ack_doubts(shown).is_err());
}

#[test]
fn a_list_of_another_symbol_cannot_be_acknowledged_with_this_ones_revision() {
    let (mut rig, ..) = doubtful();
    let shown = rig.core.reconcile_report().revision;
    rig.core.set_symbol(OTHER_CHART);
    assert!(rig.core.reconcile_report().revision > shown);
}

#[test]
fn a_doubt_is_named_from_elsewhere() {
    let (mut rig, ..) = doubtful();
    assert_eq!(rig.core.doubt_on().as_deref(), Some(SYMBOL));
    rig.core.set_symbol(OTHER_CHART);
    assert!(rig.in_doubt().is_empty());
    assert_eq!(rig.core.doubt_on().as_deref(), Some(SYMBOL));
}

/// A simulator may use the login and the server of the real account.
#[test]
fn a_doubt_of_the_simulator_is_not_the_real_accounts() {
    let (mut rig, _, sent) = doubtful();
    let real = |rig: &mut Rig, mode| {
        rig.say(account_of(LOGIN, "example-demo", mode, MarginMode::Netting));
        rig.after(1_000);
        rig.answer(&[], position(0), true);
    };
    real(&mut rig, TradeMode::Real);
    assert!(rig.in_doubt().is_empty());
    let elsewhere = format!("{SYMBOL} on the demo account");
    assert_eq!(rig.core.doubt_on(), Some(elsewhere));
    rig.acknowledge();
    real(&mut rig, TradeMode::Demo);
    assert_eq!(rig.in_doubt(), [sent.id], "nobody looked at this list");
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
}

#[test]
fn an_order_on_its_way_is_named_too_so_the_venue_is_not_dropped() {
    let mut rig = Rig::ready();
    assert_eq!(rig.core.doubt_on(), None);
    rig.submit(limit());
    assert_eq!(rig.core.doubt_on().as_deref(), Some(SYMBOL));
}

// --- orders that are not this run's ---------------------------------------

#[test]
fn a_foreign_order_said_unknown_blocks_nothing() {
    let mut rig = Rig::ready();
    rig.order(foreign("1", OrderStatus::Unknown));
    rig.after(1_000);
    rig.answer(&[foreign("1", OrderStatus::Unknown)], position(0), true);
    assert_eq!(rig.core.entry_block(), None);
    assert_eq!(rig.core.foreign_orders(), 1);
    let before = rig.asked().len();
    rig.after(3_000);
    assert_eq!(rig.asked().len(), before, "and is not asked after for ever");
}

#[test]
fn an_unknown_close_of_a_flatten_blocks_until_the_trader_checked_it() {
    let mut rig = Rig::ready();
    let mut close = foreign("1", OrderStatus::Unknown);
    close.id = Some("flatten-41".to_owned());
    close.role = Some(OrderRole::Close);
    rig.order(close);
    assert_eq!(rig.in_doubt(), ["flatten-41"]);
    assert_eq!(rig.core.unclear_closes(), ["flatten-41"]);
    assert_eq!(rig.core.in_flight(), 1, "whatever its kind");
    assert!(rig.core.working_orders().is_empty());
    assert_eq!(rig.core.entry_block(), Some(ORDER_IN_DOUBT));
    rig.acknowledge();
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_close_that_rests_counts_against_the_position_and_no_more_than_it() {
    let mut rig = Rig::open(config(), 2);
    let mut close = foreign("1", OrderStatus::Working);
    close.id = Some("flatten-41".to_owned());
    close.role = Some(OrderRole::Close);
    close.kind = OrderKind::Market;
    close.side = quantick_plugin_protocol::OrderSide::Sell;
    close.price = None;
    for (quantity, closing) in [(1, 1), (3, 2)] {
        (close.quantity, close.id) = (dec(quantity), Some(format!("flatten-{quantity}")));
        rig.order(close.clone());
        assert_eq!(rig.core.closing(), dec(closing));
    }
    assert_eq!(rig.core.closes_in_flight(), 2);
    assert!(rig.core.unclear_closes().is_empty());
}

// --- a cancel -------------------------------------------------------------

#[test]
fn a_cancelled_order_ends_with_its_own_report_only() {
    let (mut rig, id, sent) = reported(OrderStatus::Working);
    assert!(rig.cancel(id).is_empty());
    let Some((
        _,
        HostToPluginMsg::OrderCancel {
            request, id: tag, ..
        },
    )) = rig.log.last().cloned()
    else {
        panic!("no cancel left");
    };
    assert_eq!(tag, sent.id);
    rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: true,
        reason: None,
        text: None,
    });
    assert_eq!(rig.core.working_orders().len(), 1);
    let events = rig.order(report(&sent, OrderStatus::Cancelled, 0));
    assert!(matches!(
        events.as_slice(),
        [VenueEvent::Cancelled {
            reason: CancelReason::User,
            ..
        }]
    ));
    assert!(rig.core.working_orders().is_empty());
    let gone = rig.cancel(id);
    assert_eq!(gone, [VenueEvent::Rejected(RejectReason::UnknownOrder(id))]);
}

#[test]
fn a_refused_cancel_is_said_and_the_order_stays() {
    let (mut rig, id, _) = reported(OrderStatus::Working);
    rig.cancel(id);
    let request = match rig.log.last() {
        Some((_, HostToPluginMsg::OrderCancel { request, .. })) => *request,
        other => panic!("{other:?}"),
    };
    let events = rig.say(PluginToHostMsg::RequestResult {
        request,
        ok: false,
        reason: None,
        text: Some("Too late.".to_owned()),
    });
    assert!(matches!(
        events.as_slice(),
        [VenueEvent::Rejected(RejectReason::Venue { .. })]
    ));
    assert_eq!(rig.core.working_orders().len(), 1);
}

#[test]
fn a_cancel_without_an_answer_is_said_and_is_not_sent_again() {
    let (mut rig, id, _) = reported(OrderStatus::Working);
    rig.cancel(id);
    let unclear = |notice: &VenueNotice| {
        matches!(
            notice,
            VenueNotice::OutcomeUnknown {
                request: VenueRequest::Cancel,
                ..
            }
        )
    };
    assert_eq!(said(&rig.after(WAIT_MS), unclear), 1);
    rig.after(WAIT_MS);
    let cancels = (rig.log.iter())
        .filter(|(_, message)| matches!(message, HostToPluginMsg::OrderCancel { .. }));
    assert_eq!(cancels.count(), 1);
}

#[test]
fn a_cancel_passes_every_gate_of_an_entry() {
    let (mut rig, id, _) = reported(OrderStatus::Working);
    rig.core.halt();
    rig.say(gate(EntryGate::Blocked));
    rig.say(PluginToHostMsg::PositionReport(crate::rig::no_net()));
    assert!(rig.cancel(id).is_empty());
}

#[test]
fn a_cancel_without_a_session_is_refused_in_words() {
    let (mut rig, id, _) = reported(OrderStatus::Working);
    rig.hear(ExecEvent::Disconnected);
    assert_eq!(blocked(&rig.cancel(id)), Some(LINK_DOWN));
}

// --- refused before anything is sent --------------------------------------

#[test]
fn what_the_venue_does_not_carry_is_refused_and_nothing_leaves() {
    let bracket = OrderIntent {
        bracket: Bracket::whole(Some(dec(PRICE - 100)), None),
        ..limit()
    };
    let cancel_at = OrderIntent {
        cancel_at: Some(dec(PRICE)),
        ..limit()
    };
    let flat_only = OrderIntent {
        flat_only: true,
        ..limit()
    };
    let stop = OrderIntent::stop(Side::Buy, dec(1), dec(PRICE + 50));
    let nothing = OrderIntent::market(Side::Buy, dec(0));
    let priceless = OrderIntent::limit(Side::Buy, dec(1), dec(0));
    let mut rig = Rig::ready();
    for (intent, sentence) in [
        (bracket, NO_BRACKET),
        (cancel_at, NO_CONDITION),
        (flat_only, NO_CONDITION),
        (stop, NO_STOP_ENTRY),
        (nothing, NOT_VALID),
        (priceless, NOT_VALID),
    ] {
        assert_eq!(blocked(&rig.core.submit(intent)), Some(sentence));
    }
    rig.after(0);
    assert!(rig.placed().is_empty());
}

#[test]
fn a_closed_gate_lets_no_order_out() {
    let mut rig = Rig::ready();
    rig.say(broker_link(false));
    assert_eq!(blocked(&rig.core.submit(limit())), Some(LINK_DOWN));
    rig.after(0);
    assert!(rig.placed().is_empty());
}

#[test]
fn the_kill_switch_holds_entries_and_says_that_nothing_was_closed() {
    let mut rig = Rig::open(config(), 2);
    assert_eq!(blocked(&rig.core.halt()), Some(HALT_CLOSED_NOTHING));
    assert!(HALT_CLOSED_NOTHING.contains("NOTHING WAS CLOSED"));
    assert_eq!(
        rig.core.submit(limit()),
        [VenueEvent::Rejected(RejectReason::KillHalted)]
    );
    rig.after(0);
    assert!(rig.placed().is_empty());
    assert_eq!(rig.net(), dec(2));
    rig.core.resume();
    rig.submit(limit());
}

#[test]
fn the_kill_switch_names_its_accounts_until_it_is_cleared() {
    let mut rig = Rig::ready();
    let away = HaltedAccount {
        login: LOGIN + 1,
        server: "example-demo".to_owned(),
    };
    rig.core.hold_halt(from_ref(&away));
    let here = HaltedAccount {
        login: LOGIN,
        ..away.clone()
    };
    rig.core.halt();
    rig.core.halt();
    let kill = rig.core.kill_bridge();
    assert_eq!(kill.accounts, [away, here]);
    assert_eq!(kill.note.as_deref(), Some(HALT_CLOSED_NOTHING));
    assert!(kill.halted && !kill.held_here, "nothing sweeps here");
    assert!(!kill.open_elsewhere && kill.own_elsewhere_unknown);
    rig.core.resume();
    let kill = rig.core.kill_bridge();
    assert!(!kill.halted && kill.accounts.is_empty() && kill.note.is_none());
}

#[test]
fn the_kill_switch_says_what_is_open_on_a_contract_that_was_left() {
    let mut rig = Rig::open(config(), 2);
    assert!(!rig.core.kill_bridge().open_elsewhere);
    rig.core.set_symbol(OTHER_CHART);
    assert!(rig.core.kill_bridge().open_elsewhere);
}

// --- two places -----------------------------------------------------------

#[test]
fn orders_of_two_symbols_are_kept_apart() {
    let (mut rig, _, home) = reported(OrderStatus::Working);
    rig.core.set_symbol(OTHER_CHART);
    rig.after(1_000);
    let asked = *rig.asked().last().unwrap();
    rig.answer_to(asked, OTHER, &[], position_on(OTHER, 0), true);
    assert!(rig.core.working_orders().is_empty());
    let (_, away) = rig.submit(OrderIntent::market(Side::Buy, dec(1)));
    assert_eq!(away.symbol, OTHER);

    rig.core.set_symbol(crate::rig::CHART);
    rig.after(1_000);
    rig.answer(&[report(&home, OrderStatus::Working, 0)], position(0), true);
    assert_eq!(rig.core.working_orders().len(), 1);
    assert!(rig.in_doubt().is_empty());
}
