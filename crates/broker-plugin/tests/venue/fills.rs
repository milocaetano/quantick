//! What a reported fill does to the position, and that none counts twice.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{NO_STATE, RESULT_UNREAD};
use quantick_engine::Side;
use quantick_plugin_protocol::{
    OrderPlace, OrderReport, OrderStatus, PluginToHostMsg, PositionReport,
};
use quantick_trading::{OrderIntent, VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use crate::rig::{
    CHART, LOGIN, OTHER_CHART, PRICE, Rig, account, config, dec, foreign, no_net, position, report,
};

fn filled(events: &[VenueEvent]) -> Vec<(Decimal, Decimal)> {
    let fill = |event: &VenueEvent| match event {
        VenueEvent::Filled(fill) => Some((fill.quantity, fill.price)),
        _ => None,
    };
    events.iter().filter_map(fill).collect()
}

fn at(sent: &OrderPlace, status: OrderStatus, filled: i64, average: Option<i64>) -> OrderReport {
    OrderReport {
        avg_price: average.map(dec),
        ..report(sent, status, filled)
    }
}

/// Long 2 by a filled market entry both sides agree on.
fn long() -> Rig {
    let mut rig = Rig::ready();
    let (_, entry) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    rig.order(report(&entry, OrderStatus::Filled, 2));
    rig.say(PluginToHostMsg::PositionReport(position(2)));
    assert_eq!(rig.net(), dec(2));
    rig
}

#[test]
fn a_cumulative_report_counts_only_what_is_new_at_its_own_price() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Buy, dec(3)));
    assert_eq!(rig.core.in_flight(), 1);
    let first = rig.order(at(&sent, OrderStatus::PartiallyFilled, 1, Some(100)));
    assert_eq!(filled(&first), [(dec(1), dec(100))]);
    let second = rig.order(at(&sent, OrderStatus::Filled, 3, Some(120)));
    assert_eq!(filled(&second), [(dec(2), dec(130))]);
    assert_eq!(rig.net(), dec(3));
    assert_eq!(rig.core.book().position().unwrap().avg_price, dec(120));
    assert_eq!(rig.core.in_flight(), 0);
}

#[test]
fn a_report_said_twice_counts_once() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert!(rig.order(report(&sent, OrderStatus::Filled, 2)).is_empty());
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    rig.answer(&[report(&sent, OrderStatus::Filled, 2)], position(2), true);
    assert_eq!(rig.net(), dec(2));
}

#[test]
fn a_fill_of_an_order_in_doubt_still_counts() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    let events = rig.order(report(&sent, OrderStatus::Unknown, 1));
    assert_eq!(filled(&events).len(), 1);
    assert_eq!(rig.net(), dec(1));
    assert_eq!(rig.in_doubt(), [sent.id]);
}

#[test]
fn a_reducing_fill_books_one_round_trip() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    let events = rig.order(at(&sent, OrderStatus::Filled, 2, Some(PRICE + 100)));
    let closed = events
        .iter()
        .filter(|event| matches!(event, VenueEvent::Closed { .. }));
    assert_eq!(closed.count(), 1);
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.core.book().realized_points(), dec(200));
}

#[test]
fn a_reducing_fill_without_a_price_is_reported_and_not_booked() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(1)));
    let events = rig.order(at(&sent, OrderStatus::Filled, 1, None));
    assert!(events.iter().any(|event| matches!(
        event,
        VenueEvent::Notice(VenueNotice::UnattributedClose { .. })
    )));
    assert_eq!(rig.net(), dec(1));
    assert!(rig.core.book().closed_trades().is_empty());
}

#[test]
fn a_fill_beside_an_unknown_position_does_not_make_it_known() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    let events = rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(filled(&events).len(), 1);
    assert!(rig.core.position_unknown());
    assert!(rig.core.book().position().is_none());
}

#[test]
fn a_fill_while_the_link_was_down_is_found_in_the_snapshot_and_counts_once() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::limit(Side::Buy, dec(2), dec(PRICE)));
    rig.order(report(&sent, OrderStatus::Working, 0));
    rig.hear(ExecEvent::Disconnected);
    rig.after(2_000);
    rig.connect(LOGIN);
    let row = report(&sent, OrderStatus::Filled, 2);
    let events = rig.answer(&[row], position(2), true);
    assert_eq!(filled(&events), [(dec(2), dec(PRICE))]);
    assert_eq!(rig.net(), dec(2));
}

#[test]
fn fills_an_earlier_run_saw_are_not_counted_again() {
    let mut earlier = Rig::ready();
    let (_, sent) = earlier.submit(OrderIntent::limit(Side::Buy, dec(3), dec(PRICE)));
    let mut later = config();
    later.run = "m3x9".to_owned();
    let mut rig = Rig::unconnected(later);
    rig.connect(LOGIN);
    let row = report(&sent, OrderStatus::PartiallyFilled, 1);
    let events = rig.answer(&[row], position(1), true);
    assert!(filled(&events).is_empty());
    let row = report(&sent, OrderStatus::Filled, 3);
    let events = rig.order(row.clone());
    assert_eq!(filled(&events), [(dec(2), dec(PRICE))]);
    assert_eq!(rig.net(), dec(1), "the position may include it already");
    rig.after(1_000);
    rig.answer(&[row], position(3), true);
    assert_eq!(rig.net(), dec(3));
}

/// How much closed with a result that could not be read.
fn unread(events: &[VenueEvent]) -> Vec<Decimal> {
    let volume = |event: &VenueEvent| match event {
        VenueEvent::Notice(VenueNotice::UnattributedClose {
            volume,
            reason,
            pnl_points: None,
            ..
        }) if reason == RESULT_UNREAD => Some(*volume),
        _ => None,
    };
    events.iter().filter_map(volume).collect()
}

/// How often a result was said that the day's loss counts.
fn results(events: &[VenueEvent]) -> usize {
    let counts = |event: &&VenueEvent| {
        matches!(
            event,
            VenueEvent::Closed { .. }
                | VenueEvent::Notice(VenueNotice::UnattributedClose {
                    pnl_points: Some(_),
                    ..
                })
        )
    };
    events.iter().filter(counts).count()
}

#[test]
fn a_result_counts_once_when_the_position_comes_before_its_fill() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    let mut events = rig.order(report(&sent, OrderStatus::Working, 0));
    events.extend(rig.say(PluginToHostMsg::PositionReport(position(0))));
    rig.after(1_000);
    let row = report(&sent, OrderStatus::Working, 0);
    events.extend(rig.answer(&[row], position(0), true));
    assert_eq!(rig.net(), dec(0));
    assert_eq!(results(&events), 1);
    assert_eq!(rig.core.entry_block(), None);

    // Its line comes after the position that included it.
    let row = report(&sent, OrderStatus::Filled, 2);
    let mut late = rig.order(row.clone());
    assert_eq!(filled(&late).len(), 1, "it is said");
    assert_eq!(rig.net(), dec(0), "and not booked");
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    rig.after(1_000);
    late.extend(rig.answer(&[row], position(0), true));
    assert_eq!(results(&late), 0);
    assert!(unread(&late).is_empty(), "it was counted before");
    assert_eq!(rig.net(), dec(0));
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn a_result_counts_once_when_the_position_did_not_include_its_fill() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let mut earlier = Rig::ready();
    let (_, sent) = earlier.submit(OrderIntent::limit(Side::Sell, dec(2), dec(PRICE)));
    rig.answer(&[report(&sent, OrderStatus::Working, 0)], position(2), true);

    let row = report(&sent, OrderStatus::Filled, 2);
    let mut events = rig.order(row.clone());
    assert_eq!(rig.net(), dec(2));
    rig.after(1_000);
    events.extend(rig.answer(&[row], position(0), true));
    assert_eq!(rig.net(), dec(0));
    assert_eq!(results(&events), 1);
    assert!(unread(&events).is_empty());
}

/// A venue built again the same day: what closed before it is in the day
/// already, so a snapshot listing it says no result.
#[test]
fn a_venue_built_again_counts_no_close_of_an_earlier_run() {
    let mut earlier = Rig::ready();
    let (_, sent) = earlier.submit(OrderIntent::market(Side::Sell, dec(1)));
    let row = report(&sent, OrderStatus::Filled, 1);
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let mut events = rig.answer(std::slice::from_ref(&row), position(0), true);
    events.extend(rig.order(row));
    assert_eq!(results(&events), 0);
}

/// Two orders of an earlier run at rest beside a position of `net`: a buy of 2 and
/// a sell of 2.
fn beside_two_orders(net: i64) -> (Rig, [OrderReport; 2]) {
    let mut earlier = Rig::ready();
    let sent = [Side::Buy, Side::Sell].map(|side| {
        let intent = OrderIntent::limit(side, dec(2), dec(PRICE));
        earlier.submit(intent).1
    });
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let rows = [0, 1].map(|at: usize| report(&sent[at], OrderStatus::Working, 0));
    rig.answer(&rows, position(net), true);
    (rig, sent.map(|one| report(&one, OrderStatus::Filled, 2)))
}

#[test]
fn a_round_trip_no_snapshot_shows_is_said_to_have_an_unknown_result() {
    // While the position is known, and while it is not.
    for known in [true, false] {
        let (mut rig, rows) = beside_two_orders(0);
        if !known {
            rig.say(PluginToHostMsg::PositionReport(no_net()));
        }
        let mut events = Vec::new();
        for row in &rows {
            events.extend(rig.order(row.clone()));
        }
        assert_eq!(rig.net(), dec(0), "neither is booked");
        assert!(rig.core.entry_block().is_some());
        rig.after(1_000);
        events.extend(rig.answer(&rows, position(0), true));
        assert_eq!(results(&events), 0);
        assert_eq!(unread(&events), [dec(2)], "known {known}");
        rig.core.ask();
        rig.after(0);
        let again = rig.answer(&rows, position(0), true);
        assert!(unread(&again).is_empty(), "said once");
    }
}

#[test]
fn a_fill_after_one_that_was_not_booked_waits_for_the_snapshot_too() {
    let (mut rig, [_, sold]) = beside_two_orders(2);
    let (_, sent) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    rig.order(sold.clone());
    let bought = report(&sent, OrderStatus::Filled, 2);
    let mut events = rig.order(bought.clone());
    assert_eq!(rig.net(), dec(2), "neither is booked");
    rig.after(1_000);
    events.extend(rig.answer(&[sold, bought], position(2), true));
    assert_eq!(rig.net(), dec(2));
    assert_eq!(unread(&events), [dec(2)]);
}

#[test]
fn a_close_not_read_before_the_chart_or_the_account_changes_is_said() {
    for by_account in [false, true] {
        let (mut rig, [bought, sold]) = beside_two_orders(2);
        rig.order(sold);
        let events = if by_account {
            rig.say(account(LOGIN + 1))
        } else {
            rig.core.set_symbol(OTHER_CHART)
        };
        assert_eq!(unread(&events), [dec(2)], "by account {by_account}");

        let (mut rig, _) = beside_two_orders(2);
        rig.order(bought);
        let events = rig.core.set_symbol(OTHER_CHART);
        assert!(unread(&events).is_empty(), "it closed nothing");
    }
}

#[test]
fn a_close_that_filled_while_another_account_was_shown_is_said() {
    let (mut rig, [_, sold]) = beside_two_orders(2);
    rig.say(account(LOGIN + 1));
    rig.say(account(LOGIN));
    rig.after(1_000);
    let events = rig.answer(&[sold], position(0), true);
    assert_eq!(unread(&events), [dec(2)]);

    // One that only opened closed nothing.
    let (mut rig, [bought, _]) = beside_two_orders(0);
    rig.say(account(LOGIN + 1));
    rig.say(account(LOGIN));
    rig.after(1_000);
    let events = rig.answer(&[bought], position(2), true);
    assert!(unread(&events).is_empty());
}

#[test]
fn a_close_reported_while_another_chart_is_shown_is_said_on_return() {
    let (mut rig, [_, sold]) = beside_two_orders(2);
    rig.core.set_symbol(OTHER_CHART);
    assert!(filled(&rig.order(sold.clone())).is_empty());
    rig.core.set_symbol(CHART);
    rig.after(1_000);
    let events = rig.answer(&[sold], position(0), true);
    assert_eq!(filled(&events), [(dec(2), dec(PRICE))]);
    assert_eq!(unread(&events), [dec(2)]);
}

#[test]
fn a_close_that_filled_before_the_position_was_ever_known_is_said() {
    let mut earlier = Rig::ready();
    let (_, sent) = earlier.submit(OrderIntent::limit(Side::Sell, dec(2), dec(PRICE)));
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    rig.answer(&[report(&sent, OrderStatus::Working, 0)], no_net(), true);
    let row = report(&sent, OrderStatus::Filled, 2);
    let mut events = rig.order(row.clone());
    rig.after(1_000);
    events.extend(rig.answer(&[row], position(0), true));
    assert_eq!(unread(&events), [dec(2)]);
}

#[test]
fn a_close_only_a_position_line_showed_is_said_when_the_account_changes() {
    for net in [2, -2] {
        let mut rig = Rig::open(config(), net);
        rig.say(PluginToHostMsg::PositionReport(position(0)));
        let events = rig.say(account(LOGIN + 1));
        assert_eq!(unread(&events), [dec(2)], "{net}");

        // The same when it becomes unknown, before the line or after it.
        for lines in [[position(0), no_net()], [no_net(), position(0)]] {
            let mut rig = Rig::open(config(), net);
            for line in lines {
                rig.say(PluginToHostMsg::PositionReport(line));
            }
            let events = rig.say(account(LOGIN + 1));
            assert_eq!(unread(&events), [dec(2)], "{net}");
        }

        let mut rig = Rig::open(config(), net);
        rig.say(PluginToHostMsg::PositionReport(position(0)));
        rig.say(PluginToHostMsg::PositionReport(position(net)));
        let events = rig.say(account(LOGIN + 1));
        assert!(unread(&events).is_empty(), "{net} is still open there");
    }
}

#[test]
fn a_late_fill_beside_an_unknown_position_is_said_when_the_chart_changes() {
    let (mut rig, [_, sold]) = beside_two_orders(2);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    rig.order(sold);
    assert_eq!(unread(&rig.core.set_symbol(OTHER_CHART)), [dec(2)]);
}

#[test]
fn a_late_fill_of_an_order_that_had_ended_is_not_booked() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&sent, OrderStatus::Cancelled, 0));
    rig.say(PluginToHostMsg::PositionReport(position(0)));
    rig.after(1_000);
    let mut events = rig.answer(&[], position(0), true);
    events.extend(rig.order(report(&sent, OrderStatus::Filled, 2)));
    assert_eq!(rig.net(), dec(0));
    assert_eq!(results(&events), 1);
}

#[test]
fn an_order_first_heard_of_with_a_fill_closes_the_gate_until_the_next_snapshot() {
    let mut earlier = Rig::ready();
    let (_, sent) = earlier.submit(OrderIntent::limit(Side::Buy, dec(3), dec(PRICE)));
    for (status, filled) in [(OrderStatus::PartiallyFilled, 1), (OrderStatus::Filled, 3)] {
        let mut rig = Rig::ready();
        rig.order(report(&sent, status, filled));
        assert_eq!(rig.core.entry_block(), Some(NO_STATE), "{status:?}");
        rig.next_snapshot(filled);
        assert_eq!(rig.net(), dec(filled));
    }
}

#[test]
fn a_fill_that_turns_a_position_of_unknown_price_opens_at_its_own() {
    let mut rig = Rig::ready();
    let (_, bought) = rig.submit(OrderIntent::market(Side::Buy, dec(2)));
    rig.order(at(&bought, OrderStatus::Filled, 2, None));
    let (_, sold) = rig.submit(OrderIntent::market(Side::Sell, dec(3)));
    rig.order(at(&sold, OrderStatus::Filled, 3, Some(PRICE + 70)));
    assert_eq!(rig.net(), dec(-1));
    let open = rig.core.book().position().unwrap();
    assert_eq!(open.avg_price, dec(PRICE + 70));
}

// --- what fills prove -----------------------------------------------------

/// Only the fills that closed a position show that it is closed.
#[test]
fn a_position_closed_by_its_fills_is_proven_flat() {
    let mut rig = long();
    assert!(rig.core.position_proven(), "stated by the broker");
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(rig.net(), dec(0));
    assert!(rig.core.position_proven());
    rig.say(PluginToHostMsg::PositionReport(position(0)));
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    rig.answer(&[report(&sent, OrderStatus::Filled, 2)], position(0), true);
    assert!(rig.core.position_proven(), "and stays so");
}

#[test]
fn fills_on_a_position_that_was_not_proven_prove_nothing() {
    let mut rig = Rig::ready();
    for side in [Side::Buy, Side::Sell] {
        let (_, sent) = rig.submit(OrderIntent::market(side, dec(2)));
        rig.order(report(&sent, OrderStatus::Filled, 2));
        assert!(!rig.core.position_proven(), "{side:?}");
    }
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn a_proven_flat_is_not_proven_across_a_lost_link() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert!(rig.core.position_proven());
    rig.reconnect(1_000, LOGIN);
    rig.snapshot(0);
    assert!(rig.core.is_read());
    assert!(
        !rig.core.position_proven(),
        "one may have been opened unseen"
    );
}

#[test]
fn a_position_closed_by_its_fills_over_a_lost_link_is_proven_flat() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&sent, OrderStatus::Working, 0));
    rig.reconnect(1_000, LOGIN);
    rig.answer(&[report(&sent, OrderStatus::Filled, 2)], position(0), true);
    assert_eq!(rig.net(), dec(0));
    assert!(rig.core.position_proven());
}

/// It may have opened one that the broker does not list yet.
#[test]
fn a_fill_of_an_order_of_somebody_else_leaves_nothing_proven() {
    let mut rig = long();
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert!(rig.core.position_proven());
    let mut row = foreign("1", OrderStatus::Filled);
    row.filled = row.quantity;
    rig.order(row);
    rig.next_snapshot(0);
    assert!(rig.core.is_read());
    assert!(!rig.core.position_proven());
}

/// The plugin was ahead of the fills for a moment, and nothing was lost.
#[test]
fn a_position_closed_by_its_fills_is_proven_flat_after_a_disagreement() {
    let mut rig = long();
    let inferred = PositionReport {
        inferred: true,
        ..position(1)
    };
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(2)));
    rig.say(PluginToHostMsg::PositionReport(inferred.clone()));
    let part = report(&sent, OrderStatus::PartiallyFilled, 1);
    rig.order(part.clone());
    rig.after(1_000);
    rig.answer(&[part], inferred, true);
    rig.order(report(&sent, OrderStatus::Filled, 2));
    rig.next_snapshot(0);
    assert_eq!(rig.net(), dec(0));
    assert!(rig.core.position_proven());
}

#[test]
fn an_inferred_entry_price_that_repeats_the_known_one_leaves_the_result_counted() {
    let mut rig = Rig::ready();
    for (size, price) in [(1, PRICE), (2, PRICE + 1)] {
        let (_, bought) = rig.submit(OrderIntent::market(Side::Buy, dec(size)));
        rig.order(at(&bought, OrderStatus::Filled, size, Some(price)));
    }
    let (_, sent) = rig.submit(OrderIntent::market(Side::Sell, dec(3)));
    let average = (dec(PRICE) + dec(2) / dec(3)).round_dp(8);
    let inferred = PositionReport {
        avg_price: Some(average),
        inferred: true,
        ..position(3)
    };
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], inferred, true);
    let events = rig.order(at(&sent, OrderStatus::Filled, 3, Some(PRICE - 10)));
    let closed = |event: &VenueEvent| matches!(event, VenueEvent::Closed { .. });
    assert!(events.iter().any(closed), "{events:?}");
}
