//! What is shown as the position, and when nobody knows it.

use quantick_broker_plugin::ExecEvent;
use quantick_broker_plugin::machine::{NO_STATE, POSITION_UNKNOWN, SNAPSHOT_EVERY_MS};
use quantick_plugin_protocol::{OrderStatus, PluginToHostMsg, PositionReport};
use quantick_trading::fake::print_at;
use quantick_trading::{VenueEvent, VenueNotice};
use rust_decimal::Decimal;

use crate::rig::{
    LOGIN, OTHER, PRICE, Rig, SYMBOL, account, config, dec, foreign, no_net, position, position_on,
    quote, refused, said,
};

fn adopted(notice: &VenueNotice) -> bool {
    matches!(notice, VenueNotice::AdoptedAtConnect { .. })
}

fn unattributed(notice: &VenueNotice) -> bool {
    matches!(notice, VenueNotice::UnattributedClose { .. })
}

/// Long 2, and then the plugin loses track of it.
fn unknown() -> Rig {
    let mut rig = Rig::open(config(), 2);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    rig
}

#[test]
fn the_first_snapshot_is_taken_and_said() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    assert_eq!(said(&rig.snapshot(-2), adopted), 1);
    assert_eq!(rig.net(), dec(-2));
    assert_eq!(rig.core.book().position().unwrap().avg_price, dec(PRICE));
    assert_eq!(rig.core.state_reads(), 1);
}

#[test]
fn a_position_without_a_net_is_neither_the_old_one_nor_zero() {
    let rig = unknown();
    assert!(rig.core.position_unknown());
    assert!(rig.core.book().position().is_none());
    assert_eq!(rig.core.last_known_position().unwrap().quantity, dec(2));
}

#[test]
fn a_snapshot_without_a_net_makes_the_position_unknown_and_the_link_stays_up() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    rig.answer(&[], no_net(), true);
    assert!(rig.core.position_unknown());
    assert!(rig.core.is_read());
    assert_eq!(rig.core.link_state(), quantick_trading::LinkState::Up);
    assert_eq!(rig.core.entry_block(), Some(POSITION_UNKNOWN));
    assert_eq!(rig.core.state_reads(), 0);
}

#[test]
fn a_position_line_alone_does_not_make_it_known_again() {
    let mut rig = unknown();
    rig.say(PluginToHostMsg::PositionReport(position(2)));
    assert!(rig.core.position_unknown());
}

#[test]
fn an_incomplete_snapshot_does_not_make_it_known_again() {
    let mut rig = unknown();
    rig.after(1_000);
    rig.answer(&[], position(2), false);
    assert!(rig.core.position_unknown());
}

#[test]
fn neither_time_nor_a_new_session_makes_it_known_again() {
    let mut rig = unknown();
    rig.after(5_000);
    rig.hear(ExecEvent::Disconnected);
    rig.connect(LOGIN);
    assert!(rig.core.position_unknown());
}

#[test]
fn a_complete_snapshot_makes_it_known_at_once_whatever_it_was() {
    for net in [2, 5, 0, -1] {
        let mut rig = unknown();
        rig.next_snapshot(net);
        assert!(!rig.core.position_unknown(), "{net}");
        assert_eq!(rig.net(), dec(net));
        assert!(rig.core.last_known_position().is_none());
        assert_eq!(rig.core.entry_block(), None);
    }
}

#[test]
fn a_refused_line_makes_it_unknown_and_asks_at_once() {
    let mut rig = Rig::open(config(), 2);
    rig.after(SNAPSHOT_EVERY_MS);
    let before = rig.asked().len();
    rig.hear(refused(Some("order_report")));
    assert!(rig.core.position_unknown());
    assert_eq!(rig.asked().len(), before + 1);
    rig.snapshot(2);
    assert!(!rig.core.position_unknown());
}

#[test]
fn a_refused_price_leaves_the_position_known() {
    let mut rig = Rig::open(config(), 2);
    rig.hear(refused(Some("quote_reference")));
    assert!(!rig.core.position_unknown());
    assert_eq!(rig.net(), dec(2));
}

#[test]
fn a_fill_holds_entries_until_the_next_snapshot() {
    let mut rig = Rig::ready();
    let mut row = foreign("1", OrderStatus::Filled);
    row.filled = row.quantity;
    row.avg_price = row.price;
    rig.say(PluginToHostMsg::OrderReport(row));
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    assert_eq!(rig.net(), dec(0));
    rig.next_snapshot(-2);
    assert_eq!(rig.net(), dec(-2));
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn an_incomplete_snapshot_that_disagrees_holds_entries() {
    let mut rig = Rig::ready();
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], position(3), false);
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    assert_eq!(rig.net(), dec(0));
    rig.next_snapshot(3);
    assert_eq!(rig.net(), dec(3));
}

#[test]
fn the_entry_price_of_a_smaller_position_is_the_one_stated() {
    let mut rig = Rig::open(config(), 3);
    rig.hear(ExecEvent::Disconnected);
    rig.connect(LOGIN);
    let smaller = PositionReport {
        avg_price: Some(dec(PRICE + 2_000)),
        ..position(1)
    };
    rig.answer(&[], smaller, true);
    let open = rig.core.book().position().unwrap();
    assert_eq!(
        (open.quantity, open.avg_price),
        (dec(1), dec(PRICE + 2_000))
    );
}

#[test]
fn a_plugin_whose_every_line_is_refused_is_asked_once_a_second() {
    let mut rig = Rig::ready();
    rig.after(SNAPSHOT_EVERY_MS);
    let before = rig.asked().len();
    for _ in 0..50 {
        rig.hear(refused(Some("order_report")));
    }
    assert_eq!(rig.asked().len(), before + 1);
    rig.after(SNAPSHOT_EVERY_MS - 1);
    assert_eq!(rig.asked().len(), before + 1);
    rig.after(1);
    assert_eq!(rig.asked().len(), before + 2);
}

#[test]
fn a_position_line_with_an_unreadable_symbol_makes_it_unknown() {
    for symbol in ["", " WINZ26", "WDOF27 "] {
        let mut rig = Rig::open(config(), 2);
        rig.say(PluginToHostMsg::PositionReport(position_on(symbol, 2)));
        assert!(rig.core.position_unknown(), "{symbol:?}");
    }
}

#[test]
fn a_snapshot_whose_position_names_another_symbol_is_refused() {
    let mut rig = Rig::open(config(), 2);
    rig.after(1_000);
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], position_on(OTHER, 2), true);
    assert!(rig.core.position_unknown());
}

#[test]
fn a_snapshot_with_an_order_of_another_symbol_is_refused() {
    let mut rig = Rig::open(config(), 2);
    rig.core.ask();
    rig.after(0);
    let mut row = foreign("1", OrderStatus::Working);
    row.symbol = OTHER.to_owned();
    rig.answer(&[row], position(2), true);
    assert!(rig.core.position_unknown());
}

#[test]
fn an_order_line_that_breaks_the_rules_makes_it_unknown() {
    let mut rig = Rig::open(config(), 2);
    let mut row = foreign("1", OrderStatus::Working);
    row.own = true;
    rig.say(PluginToHostMsg::OrderReport(row));
    assert!(rig.core.position_unknown());
}

#[test]
fn a_position_on_another_symbol_changes_nothing() {
    let mut rig = Rig::open(config(), 2);
    let before = rig.asked().len();
    rig.after(1_000);
    rig.say(PluginToHostMsg::PositionReport(position_on(OTHER, 7)));
    assert_eq!(rig.net(), dec(2));
    assert_eq!(rig.asked().len(), before);
}

#[test]
fn a_position_line_that_disagrees_only_asks() {
    let mut rig = Rig::open(config(), 2);
    rig.after(1_000);
    let before = rig.asked().len();
    rig.say(PluginToHostMsg::PositionReport(position(2)));
    assert_eq!(rig.asked().len(), before);
    rig.say(PluginToHostMsg::PositionReport(position(1)));
    assert_eq!(rig.asked().len(), before + 1);
    assert_eq!(rig.net(), dec(2));
}

/// Ask anew and answer.
fn read(rig: &mut Rig, net: i64) -> Vec<VenueEvent> {
    rig.core.ask();
    rig.after(0);
    rig.snapshot(net)
}

#[test]
fn a_difference_one_snapshot_shows_holds_entries_and_is_taken_from_the_next() {
    for then in [0, 3, -1] {
        let mut rig = Rig::open(config(), 2);
        assert!(read(&mut rig, 0).is_empty());
        assert_eq!(rig.net(), dec(2), "its fill may be a line behind");
        assert_eq!(rig.core.entry_block(), Some(NO_STATE));
        rig.next_snapshot(then);
        assert_eq!(rig.net(), dec(then), "whatever it says now");
        assert_eq!(rig.core.entry_block(), None);
        assert!(rig.core.book().closed_trades().is_empty(), "no round trip");
    }
}

#[test]
fn a_position_line_is_the_first_of_the_two_witnesses() {
    let mut rig = Rig::open(config(), 2);
    rig.say(PluginToHostMsg::PositionReport(position(0)));
    assert_eq!(rig.core.entry_block(), Some(NO_STATE));
    let events = rig.next_snapshot(0);
    assert_eq!(said(&events, unattributed), 1);
    assert_eq!(rig.net(), dec(0));
}

#[test]
fn a_snapshot_that_agrees_after_all_opens_the_gate_again() {
    let mut rig = Rig::open(config(), 2);
    read(&mut rig, 0);
    assert!(rig.next_snapshot(2).is_empty());
    assert_eq!(rig.core.entry_block(), None);
}

#[test]
fn one_answer_said_twice_is_one_witness() {
    let mut rig = Rig::open(config(), 2);
    read(&mut rig, 0);
    rig.snapshot(0);
    assert_eq!(rig.net(), dec(2));
}

#[test]
fn an_answer_that_never_comes_is_asked_for_again() {
    let mut rig = unknown();
    for seq in 0..10 {
        let before = rig.asked().len();
        rig.after(SNAPSHOT_EVERY_MS);
        assert_eq!(rig.asked().len(), before + 1);
        rig.say(PluginToHostMsg::Pong { seq });
    }
}

#[test]
fn the_notice_of_a_position_taken_over_counts_the_orders_a_core_sent() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let mut own = foreign("7", OrderStatus::Working);
    (own.id, own.own) = (Some("a1b2-3".to_owned()), true);
    let rows = [own, foreign("8", OrderStatus::Working)];
    let events = rig.answer(&rows, position(2), true);
    let one =
        |notice: &VenueNotice| matches!(notice, VenueNotice::AdoptedAtConnect { orders: 1, .. });
    assert_eq!(said(&events, one), 1);
}

#[test]
fn an_entry_price_the_broker_states_anew_is_taken() {
    let mut rig = Rig::open(config(), 2);
    let moved = PositionReport {
        avg_price: Some(dec(PRICE + 1_000)),
        ..position(2)
    };
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], moved, true);
    let shown = rig.core.book().position().unwrap().avg_price;
    assert_eq!(shown, dec(PRICE + 1_000));
}

#[test]
fn what_changed_while_the_link_was_down_is_taken_at_the_first_snapshot() {
    let mut rig = Rig::open(config(), 2);
    rig.hear(ExecEvent::Disconnected);
    rig.after(2_000);
    rig.connect(LOGIN);
    let events = rig.snapshot(-2);
    assert_eq!(said(&events, unattributed), 1, "what was open has closed");
    assert_eq!(said(&events, adopted), 1);
    assert_eq!(rig.net(), dec(-2));
}

#[test]
fn an_unexplained_close_says_its_size_and_estimated_result() {
    let mut rig = Rig::open(config(), 3);
    rig.core.seed(&print_at(2, dec(PRICE + 100), 900));
    rig.hear(ExecEvent::Disconnected);
    rig.after(2_000);
    rig.connect(LOGIN);
    let events = rig.snapshot(1);
    let close = events.iter().find_map(|event| match event {
        VenueEvent::Notice(VenueNotice::UnattributedClose {
            volume, pnl_points, ..
        }) => Some((*volume, *pnl_points)),
        _ => None,
    });
    assert_eq!(close, Some((dec(2), Some(dec(200)))));
}

#[test]
fn an_entry_price_the_plugin_did_not_give_is_replaced_when_it_does() {
    let mut rig = Rig::unconnected(config());
    rig.core.seed(&print_at(2, dec(PRICE + 500), 900));
    rig.connect(LOGIN);
    let unpriced = PositionReport {
        avg_price: None,
        ..position(2)
    };
    rig.answer(&[], unpriced, true);
    let shown = rig.core.book().position().unwrap().avg_price;
    assert_eq!(shown, dec(PRICE + 500), "the chart's price until then");
    rig.core.ask();
    rig.after(0);
    rig.snapshot(2);
    assert_eq!(rig.core.book().position().unwrap().avg_price, dec(PRICE));
}

#[test]
fn an_unknown_position_of_one_login_is_not_the_next_ones() {
    let mut rig = unknown();
    rig.say(account(LOGIN + 1));
    assert!(!rig.core.position_unknown());
    assert!(rig.core.last_known_position().is_none());
    assert!(!rig.core.is_read(), "and it is not read yet either");
}

#[test]
fn foreign_orders_are_counted_from_the_snapshot_and_block_nothing() {
    let mut rig = Rig::ready();
    rig.say(PluginToHostMsg::OrderReport(foreign(
        "1",
        OrderStatus::Working,
    )));
    rig.after(1_000);
    let rows = [
        foreign("1", OrderStatus::Working),
        foreign("2", OrderStatus::Unknown),
        foreign("3", OrderStatus::Filled),
    ];
    rig.answer(&rows, position(0), true);
    assert_eq!(rig.core.foreign_orders(), 2);
    assert_eq!(rig.core.entry_block(), None);
    assert_eq!(rig.core.symbol(), Some(SYMBOL));
}

/// The results said for unexplained closes, in points.
fn points(events: &[VenueEvent]) -> Vec<Option<Decimal>> {
    let of = |event: &VenueEvent| match event {
        VenueEvent::Notice(VenueNotice::UnattributedClose { pnl_points, .. }) => Some(*pnl_points),
        _ => None,
    };
    events.iter().filter_map(of).collect()
}

#[test]
fn a_position_the_plugin_infers_gives_no_result_to_count() {
    let inferred = |net| PositionReport {
        inferred: true,
        ..position(net)
    };
    let mut rig = Rig::open(config(), 2);
    let mut events = rig.say(PluginToHostMsg::PositionReport(inferred(0)));
    rig.after(1_000);
    events.extend(rig.answer(&[], inferred(0), true));
    assert_eq!(rig.net(), dec(0));
    assert_eq!(points(&events), [None], "the broker may lag");

    // Taken by inference, and gone when the broker catches up.
    rig.say(PluginToHostMsg::PositionReport(inferred(2)));
    rig.after(1_000);
    rig.answer(&[], inferred(2), true);
    assert_eq!(rig.net(), dec(2));
    let mut events = rig.say(PluginToHostMsg::PositionReport(position(0)));
    rig.after(1_000);
    events.extend(rig.answer(&[], position(0), true));
    assert_eq!(points(&events), [None]);
}

#[test]
fn an_inferred_entry_price_gives_no_result_to_count() {
    let mut rig = Rig::open(config(), 2);
    let inferred = PositionReport {
        avg_price: Some(dec(PRICE - 1_000)),
        inferred: true,
        ..position(2)
    };
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], inferred, true);
    let mut events = read(&mut rig, 0);
    events.extend(read(&mut rig, 0));
    assert_eq!(points(&events), [None]);
}

#[test]
fn a_position_line_that_agrees_replaces_an_estimated_entry_price() {
    let mut rig = Rig::unconnected(config());
    rig.connect(LOGIN);
    let without = PositionReport {
        avg_price: None,
        ..position(2)
    };
    rig.answer(&[], without, true);
    rig.say(PluginToHostMsg::PositionReport(position(2)));
    let mut events = read(&mut rig, 0);
    events.extend(read(&mut rig, 0));
    assert_eq!(points(&events), [Some(dec(0))]);
}

#[test]
fn an_old_price_prices_no_close() {
    let mut rig = Rig::open(config(), 2);
    rig.hear(ExecEvent::Disconnected);
    rig.after(1_800_000);
    rig.connect(LOGIN);
    assert_eq!(points(&rig.snapshot(0)), [None], "the chart's is old");

    let mut rig = Rig::open(config(), 2);
    rig.say(quote(SYMBOL, PRICE));
    rig.hear(ExecEvent::Disconnected);
    rig.after(1_800_000);
    rig.core.seed(&print_at(2, dec(PRICE - 3_000), 1_800_000));
    rig.connect(LOGIN);
    let events = rig.snapshot(0);
    assert_eq!(points(&events), [Some(dec(-6_000))]);
}
