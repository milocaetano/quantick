//! The book against the plugin's own state.

use quantick_engine::Side;
use quantick_plugin_protocol::{OrderPlace, OrderStatus};
use quantick_trading::reconcile::{MismatchKind, UNRECONCILED};
use quantick_trading::{
    BrokerVenue, CloseAmount, OrderIntent, TradingVenue, VenueEvent, VenueNotice,
};

use crate::rig::{
    CHART, OTHER_CHART, PRICE, Rig, config, dec, fills, foreign, position, report, unattributed,
};

/// An order an earlier run left behind.
fn earlier(id: &str) -> OrderPlace {
    let mut rig = Rig::ready();
    let mut sent = rig.submit(OrderIntent::limit(Side::Buy, dec(2), dec(PRICE - 100)));
    sent.id = id.to_owned();
    sent
}

#[test]
fn the_first_snapshot_is_the_starting_point_and_books_no_fill() {
    let rows = [
        report(
            &earlier("a1b2-7"),
            OrderStatus::PartiallyFilled,
            1,
            PRICE - 100,
        ),
        foreign(None, OrderStatus::Working, 0),
    ];
    let mut rig = Rig::unconnected(config());
    rig.connect();
    let events = rig.snapshot(&rows, 3);
    let (net, orders) = (dec(3), 1);
    assert_eq!(fills(&events), 0);
    assert!(
        events.contains(&VenueEvent::Notice(VenueNotice::AdoptedAtConnect {
            net,
            orders
        }))
    );
    assert_eq!(rig.net(), 3);
    assert_eq!(rig.venue.foreign_counts(), (0, 1));
    let id = rig.venue.working_orders()[0].id;
    assert_eq!(rig.venue.working_orders()[0].quantity, dec(1));
    assert!(rig.venue.cancel(id).is_empty(), "an earlier run's is ours");
}

#[test]
fn an_id_this_run_would_draw_is_skipped_when_the_plugin_knows_it() {
    let row = report(&earlier("k7f2-41"), OrderStatus::Cancelled, 0, 0);
    let mut rig = Rig::open(config(), &[row], 0);
    let sent = rig.submit(OrderIntent::market(Side::Buy, dec(1)));
    assert_eq!(sent.id, "k7f2-42");
}

#[test]
fn a_foreign_close_is_unattributed_once_two_snapshots_show_it() {
    let mut rig = Rig::long(3);
    let working = foreign(None, OrderStatus::Filled, 2);
    let mut events = rig.order(working);
    events.extend(rig.moved_to(1));
    events.extend(rig.snapshot(&[], 1));
    assert!(unattributed(&events).is_empty(), "one may be a moment");
    let events = rig.next_snapshot(&[], 1);
    assert_eq!(unattributed(&events).len(), 1);
    assert_eq!((rig.net(), rig.venue.entry_block()), (1, None));
    assert!(rig.venue.closed_trades().is_empty(), "no round trip booked");
    rig.venue.close(CloseAmount::All);
    assert_eq!(rig.placed()[0].quantity, dec(1));
}

#[test]
fn a_position_nothing_explains_blocks_entries_until_acknowledged() {
    let mut rig = Rig::ready();
    rig.moved_to(2);
    rig.snapshot(&[], 2);
    assert_eq!(rig.venue.entry_block(), None, "one may be a moment");
    rig.next_snapshot(&[], 2);
    assert_eq!(rig.venue.entry_block(), Some(UNRECONCILED));
    let shown = rig.venue.reconcile();
    let broker = dec(2);
    assert_eq!(
        shown.mismatches[0].kind,
        MismatchKind::PositionUnbooked { broker }
    );
    assert_eq!(rig.net(), 0, "never patched into the book");
    rig.venue.ack_reconcile(shown.revision).expect("acked");
    assert_eq!((rig.net(), rig.venue.entry_block()), (2, None));
}

#[test]
fn a_fill_without_a_price_is_counted_but_books_no_round_trip() {
    let mut rig = Rig::long(1);
    rig.venue.close(CloseAmount::All);
    let sent = rig.placed().pop().unwrap();
    let mut row = report(&sent, OrderStatus::Filled, 1, PRICE);
    row.avg_price = None;
    let events = rig.order(row);
    let closed = |e: &VenueEvent| matches!(e, VenueEvent::Closed { .. });
    assert!(!events.iter().any(closed));
    assert_eq!((unattributed(&events).len(), rig.net()), (1, 0));
}

#[test]
fn another_chart_forgets_the_view_but_no_unknown_order() {
    let mut rig = Rig::long(2);
    rig.submit(OrderIntent::limit(Side::Buy, dec(1), dec(PRICE - 100)));
    rig.after(3_000);
    let events = rig.venue.set_symbol(OTHER_CHART);
    let left = VenueNotice::ResetLeftOpen {
        working: 1,
        position: true,
    };
    assert_eq!(events, [VenueEvent::Notice(left)]);
    assert_eq!((rig.net(), rig.venue.working_orders().len()), (0, 0));
    let mut elsewhere = position(0);
    elsewhere.symbol = crate::rig::OTHER.to_owned();
    rig.answer(&[], elsewhere, true);
    assert!(rig.venue.entry_block().is_some(), "still unknown");

    rig.venue.set_symbol(CHART);
    rig.snapshot(&[], 2);
    assert_eq!((rig.net(), rig.venue.working_orders().len()), (2, 1));
}

#[test]
fn a_reset_touches_nothing_at_the_broker() {
    let mut rig = Rig::long(2);
    let left = VenueNotice::ResetLeftOpen {
        working: 0,
        position: true,
    };
    assert_eq!(rig.venue.reset(), [VenueEvent::Notice(left)]);
    assert!(rig.sent().is_empty());
    assert_eq!(rig.net(), 2);
}
