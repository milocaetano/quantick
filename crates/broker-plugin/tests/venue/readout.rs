//! What is said of a symbol, and when the position counts as proven.

use quantick_broker_plugin::ExecEvent;
use quantick_engine::Side;
use quantick_plugin_protocol::{OrderStatus, PluginToHostMsg, PositionReport};
use quantick_trading::broker::{Fact, SymbolReadout};
use quantick_trading::{CloseAmount, OrderIntent};

use crate::rig::{
    CHART, LOGIN, OTHER, OTHER_CHART, PRICE, Rig, account, broker_link, config, dec, foreign,
    no_net, position, position_on, report,
};

fn open(rig: &Rig, chart: &str) -> Fact {
    rig.core.readout(chart).own_open
}

/// Ask anew and answer.
fn read(rig: &mut Rig, said: PositionReport) {
    rig.core.ask();
    rig.after(0);
    rig.answer(&[], said, true);
}

fn inferred(net: i64) -> PositionReport {
    PositionReport {
        inferred: true,
        ..position(net)
    }
}

#[test]
fn no_exit_waits_to_be_read_and_a_fill_elsewhere_is_not_known() {
    for (chart, fill) in [
        (CHART, Fact::No),
        (OTHER_CHART, Fact::Unknown),
        ("PETR4", Fact::No),
    ] {
        let SymbolReadout {
            exit_unread,
            fill_to_fetch,
            ..
        } = Rig::open(config(), 2).core.readout(chart);
        assert_eq!((exit_unread, fill_to_fetch), (Fact::No, fill), "{chart}");
    }
}

fn exits(rig: &Rig, chart: &str) -> (Fact, Fact) {
    let said = rig.core.readout(chart);
    (said.exit_unread, said.fill_to_fetch)
}

#[test]
fn an_exit_here_is_unread_until_the_position_was_read_after_it() {
    let mut rig = Rig::open(config(), 2);
    rig.press(|core| core.close(CloseAmount::All));
    let sent = rig.placed().pop().unwrap();
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::No));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::No), "filled only");
    rig.press(|core| core.flatten());
    assert!(rig.core.exit_waits());
    assert_eq!(exits(&rig, CHART).0, Fact::Yes, "one waits");
    rig.next_snapshot(0);
    rig.flattened(rig.flattens()[0].0);
    rig.next_snapshot(0);
    assert_eq!(exits(&rig, CHART), (Fact::No, Fact::No));
}

/// The desk goes to a chart only for a result it surely finds there.
#[test]
fn a_close_that_fills_on_a_chart_that_was_left_is_there_to_be_fetched() {
    let mut rig = Rig::open(config(), 2);
    rig.press(|core| core.close(CloseAmount::All));
    let sent = rig.placed().pop().unwrap();
    rig.press(|core| core.set_symbol(OTHER_CHART));
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::Unknown), "no report");
    rig.order(report(&sent, OrderStatus::Filled, 2));
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::Yes));
    assert_eq!(exits(&rig, OTHER_CHART), (Fact::No, Fact::No));
    // An exit here comes first.
    rig.press(|core| core.flatten());
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::Unknown));
    rig.press(|core| core.set_symbol(CHART));
    assert_eq!(exits(&rig, CHART), (Fact::Yes, Fact::No), "shown, not read");
    let filled = report(&sent, OrderStatus::Filled, 2);
    rig.next_snapshot_of(&[filled], 0);
    rig.next_snapshot(0);
    assert_eq!(exits(&rig, CHART), (Fact::No, Fact::No));
}

#[test]
fn an_entry_that_fills_on_a_chart_that_was_left_is_no_exit_to_fetch() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(PRICE)));
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.order(report(&sent, OrderStatus::Filled, 1));
    assert_eq!(exits(&rig, CHART), (Fact::No, Fact::Unknown));
}

#[test]
fn an_order_sent_from_here_is_open_until_it_ends() {
    let mut rig = Rig::ready();
    let (_, sent) = rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(PRICE)));
    assert_eq!(open(&rig, CHART), Fact::Yes);
    rig.core.set_symbol(OTHER_CHART);
    assert_eq!(open(&rig, CHART), Fact::Yes, "also when left");
    rig.core.set_symbol(CHART);
    rig.next_snapshot(0);
    rig.order(report(&sent, OrderStatus::Cancelled, 0));
    assert_eq!(open(&rig, CHART), Fact::No);
    rig.core.set_symbol(OTHER_CHART);
    assert_eq!(open(&rig, CHART), Fact::Unknown, "left with nothing open");
}

#[test]
fn the_symbol_shown_is_open_with_a_position_or_an_order_of_ours() {
    assert_eq!(open(&Rig::open(config(), 2), CHART), Fact::Yes);
    assert_eq!(open(&Rig::ready(), CHART), Fact::No);

    let mut rig = Rig::ready();
    let mut own = foreign("7", OrderStatus::Working);
    (own.id, own.own) = (Some("a1b2-3".to_owned()), true);
    rig.core.ask();
    rig.after(0);
    rig.answer(&[own], position(0), true);
    assert_eq!(open(&rig, CHART), Fact::Yes);
}

#[test]
fn a_symbol_never_read_or_not_mapped_is_not_known() {
    let rig = Rig::ready();
    assert_eq!(open(&rig, OTHER_CHART), Fact::Unknown);
    assert_eq!(open(&rig, "PETR4"), Fact::Unknown);
    let mut unread = Rig::unconnected(config());
    unread.connect(LOGIN);
    assert_eq!(open(&unread, CHART), Fact::Unknown);
}

#[test]
fn a_symbol_left_stays_open_as_last_read_and_is_never_known_to_be_flat() {
    for (net, wanted) in [(2, Fact::Yes), (0, Fact::Unknown)] {
        let mut rig = Rig::open(config(), net);
        rig.core.set_symbol(OTHER_CHART);
        assert_eq!(open(&rig, CHART), wanted);
        // Back, and away again before anything was read.
        rig.core.set_symbol(CHART);
        assert_eq!(open(&rig, CHART), wanted);
        rig.core.set_symbol(OTHER_CHART);
        assert_eq!(open(&rig, CHART), wanted);
    }
}

#[test]
fn a_line_that_shows_something_open_here_counts_before_the_next_snapshot() {
    let mut row = foreign("7", OrderStatus::Working);
    (row.id, row.own) = (Some("a1b2-3".to_owned()), true);
    for line in [
        PluginToHostMsg::PositionReport(position(2)),
        PluginToHostMsg::OrderReport(row.clone()),
    ] {
        let mut rig = Rig::ready();
        rig.say(line);
        assert_eq!(open(&rig, CHART), Fact::Yes);
        rig.core.set_symbol(OTHER_CHART);
        assert_eq!(open(&rig, CHART), Fact::Yes);
    }
    let mut rig = Rig::ready();
    rig.core.ask();
    rig.after(0);
    rig.answer(&[row], position(0), false);
    assert_eq!(open(&rig, CHART), Fact::Yes, "in an incomplete snapshot");
}

#[test]
fn only_a_snapshot_that_states_nothing_there_says_that_it_is_gone() {
    let mut rig = Rig::open(config(), 2);
    read(&mut rig, position(0));
    assert_eq!(open(&rig, CHART), Fact::Yes, "the first that says so");
    rig.next_snapshot(0);
    assert_eq!(open(&rig, CHART), Fact::No);

    let mut rig = Rig::open(config(), 2);
    read(&mut rig, inferred(0));
    rig.after(1_000);
    rig.answer(&[], inferred(0), true);
    assert_eq!(open(&rig, CHART), Fact::Yes, "the plugin only infers it");
}

#[test]
fn a_line_that_shows_something_open_elsewhere_is_kept() {
    let mut rig = Rig::ready();
    rig.say(PluginToHostMsg::PositionReport(position_on(OTHER, 1)));
    assert_eq!(open(&rig, OTHER_CHART), Fact::Yes);
    // An order may still rest there.
    rig.say(PluginToHostMsg::PositionReport(position_on(OTHER, 0)));
    assert_eq!(open(&rig, OTHER_CHART), Fact::Yes);

    let mut rig = Rig::ready();
    let mut row = foreign("7", OrderStatus::Working);
    (row.id, row.own) = (Some("a1b2-3".to_owned()), true);
    row.symbol = OTHER.to_owned();
    rig.say(PluginToHostMsg::OrderReport(row));
    assert_eq!(open(&rig, OTHER_CHART), Fact::Yes);
}

#[test]
fn a_position_unknown_or_inferred_never_says_that_nothing_is_open() {
    let mut rig = Rig::ready();
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    assert_eq!(open(&rig, CHART), Fact::Unknown);

    let mut rig = Rig::ready();
    read(&mut rig, inferred(0));
    assert!(rig.core.position_inferred());
    assert_eq!(open(&rig, CHART), Fact::Unknown);
}

#[test]
fn a_line_that_changes_only_whether_it_is_inferred_is_followed() {
    let mut rig = Rig::ready();
    rig.after(1_000);
    let before = rig.asked().len();
    rig.say(PluginToHostMsg::PositionReport(inferred(0)));
    assert_eq!(open(&rig, CHART), Fact::Unknown, "no longer stated");
    assert_eq!(rig.asked().len(), before + 1);
    rig.answer(&[], inferred(0), true);
    rig.after(1_000);
    let before = rig.asked().len();
    rig.say(PluginToHostMsg::PositionReport(position(0)));
    assert_eq!(rig.asked().len(), before + 1, "stated again: read it");
    rig.answer(&[], position(0), true);
    assert_eq!(open(&rig, CHART), Fact::No);
}

#[test]
fn another_account_takes_no_readout_over() {
    let mut rig = Rig::open(config(), 2);
    rig.core.set_symbol(OTHER_CHART);
    rig.say(account(LOGIN + 1));
    assert_eq!(open(&rig, CHART), Fact::Unknown);

    let mut rig = Rig::open(config(), 2);
    rig.press(|core| core.close(CloseAmount::All));
    let sent = rig.placed().pop().unwrap();
    rig.press(|core| core.set_symbol(OTHER_CHART));
    rig.order(report(&sent, OrderStatus::Filled, 2));
    rig.say(account(LOGIN + 1));
    assert_eq!(exits(&rig, CHART), (Fact::No, Fact::Unknown));
}

/// A broker may say that nothing is open while something is.
#[test]
fn a_position_said_to_be_gone_is_never_proven() {
    let mut rig = Rig::ready();
    assert!(!rig.core.position_proven());
    read(&mut rig, position(0));
    assert!(!rig.core.position_proven(), "said again");

    let mut rig = Rig::open(config(), 2);
    assert!(rig.core.position_proven());
    read(&mut rig, position(0));
    assert!(!rig.core.position_proven(), "the first that says so");
    assert_eq!(rig.net(), dec(2));
    rig.next_snapshot(0);
    assert_eq!(rig.net(), dec(0));
    read(&mut rig, position(0));
    assert!(!rig.core.position_proven(), "taken, and still not proven");
}

#[test]
fn an_open_position_nothing_explains_is_proven_once_stated_again() {
    let mut rig = Rig::open(config(), 5);
    read(&mut rig, position(2));
    rig.next_snapshot(2);
    assert_eq!(rig.net(), dec(2));
    assert!(!rig.core.position_proven());
    read(&mut rig, inferred(2));
    assert!(!rig.core.position_proven(), "the broker did not state it");
    read(&mut rig, position(2));
    assert!(rig.core.position_proven());
}

#[test]
fn a_position_not_read_now_is_not_proven() {
    let mut rig = Rig::open(config(), 2);
    rig.say(PluginToHostMsg::PositionReport(no_net()));
    assert!(!rig.core.position_proven(), "unknown");

    let mut rig = Rig::open(config(), 2);
    rig.say(broker_link(false));
    assert!(!rig.core.position_proven(), "the broker is not reached");

    let mut rig = Rig::open(config(), 2);
    rig.hear(ExecEvent::Disconnected);
    rig.connect(LOGIN);
    assert!(!rig.core.position_proven(), "a new session");
    rig.answer(&[], inferred(2), true);
    assert!(!rig.core.position_proven(), "not stated since the loss");
    read(&mut rig, position(2));
    assert!(rig.core.position_proven());
}
