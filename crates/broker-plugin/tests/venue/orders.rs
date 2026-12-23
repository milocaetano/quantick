//! An order's life: sent once, reported, unknown, settled.

use quantick_broker_plugin::machine::{OUTCOME_UNKNOWN, UNANSWERED_MS};
use quantick_engine::Side;
use quantick_plugin_protocol::{HostToPluginMsg, OrderStatus};
use quantick_trading::{
    BrokerVenue, CancelReason, OrderId, OrderIntent, RejectReason, TradingVenue, VenueEvent,
    VenueNotice, VenueRequest,
};

use crate::rig::{PRICE, Rig, dec, fills, report, unknowns};

fn limit() -> OrderIntent {
    OrderIntent::limit(Side::Buy, dec(2), dec(PRICE - 100))
}

#[test]
fn each_kind_sends_the_prices_the_protocol_gives_it() {
    let trigger = dec(PRICE + 500);
    let rows = [
        (OrderIntent::market(Side::Buy, dec(1)), None, None, None),
        (limit(), Some(dec(PRICE - 100)), None, None),
        // Ten ticks of five past the trigger.
        (
            OrderIntent::stop(Side::Buy, dec(1), trigger),
            None,
            Some(trigger),
            Some(dec(PRICE + 550)),
        ),
        (
            OrderIntent::stop(Side::Sell, dec(1), trigger),
            None,
            Some(trigger),
            Some(dec(PRICE + 450)),
        ),
    ];
    let mut rig = Rig::ready();
    for (number, (intent, price, stop_price, stop_limit)) in rows.into_iter().enumerate() {
        let sent = rig.submit(intent);
        assert_eq!(sent.id, format!("k7f2-{}", number + 1));
        assert_eq!(
            (sent.price, sent.stop_price, sent.stop_limit),
            (price, stop_price, stop_limit),
            "{intent:?}"
        );
    }
}

#[test]
fn a_repeated_report_adds_no_fill_and_an_older_one_changes_nothing() {
    let mut rig = Rig::ready();
    let sent = rig.submit(limit());
    let half = report(&sent, OrderStatus::PartiallyFilled, 1, PRICE - 100);
    assert_eq!(fills(&rig.order(half.clone())), 1);
    assert!(rig.order(half).is_empty(), "the same report again");
    assert!(
        rig.order(report(&sent, OrderStatus::Working, 0, 0))
            .is_empty()
    );
    assert_eq!(rig.net(), 1);
    assert_eq!(rig.venue.working_orders()[0].quantity, dec(1));

    // The second unit's own price, out of the two averages.
    let events = rig.order(report(&sent, OrderStatus::Filled, 2, PRICE - 105));
    let VenueEvent::Filled(fill) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(
        (fill.quantity, fill.price),
        (dec(1), dec(PRICE - 110)),
        "the increment alone"
    );
    assert!(rig.venue.working_orders().is_empty());
}

#[test]
fn a_silent_order_is_unknown_blocks_entries_and_is_never_sent_again() {
    let mut rig = Rig::ready();
    let sent = rig.submit(limit());
    let id = OrderId(1);
    assert_eq!(unknowns(&rig.after(UNANSWERED_MS - 1)), 0);
    let events = rig.after(1);
    assert!(
        events.contains(&VenueEvent::Notice(VenueNotice::OutcomeUnknown {
            id: Some(id)
        }))
    );
    assert_eq!(rig.venue.entry_block(), Some(OUTCOME_UNKNOWN));
    assert_eq!(unknowns(&rig.after(1_000)), 0, "said once");

    // Absent from complete snapshots, it stays unknown.
    rig.snapshot(&[], 0);
    rig.next_snapshot(&[], 0);
    assert_eq!(rig.venue.entry_block(), Some(OUTCOME_UNKNOWN));
    assert!(rig.venue.working_order(id).is_some(), "it may be live");
    assert!(!rig.venue.is_acknowledged(id));

    // A cancel still goes.
    assert!(rig.venue.cancel(id).is_empty());
    let cancel = |m: &HostToPluginMsg| matches!(m, HostToPluginMsg::OrderCancel { id, .. } if *id == sent.id);
    assert!(rig.sent().iter().any(cancel));

    // Only the trader's word on what is shown now ends the wait.
    let shown = rig.venue.reconcile();
    assert_eq!(shown.unacked().count(), 1);
    assert!(rig.venue.ack_reconcile(shown.revision + 1).is_err());
    rig.venue.ack_reconcile(shown.revision).expect("acked");
    assert_eq!(rig.venue.entry_block(), None);
    assert!(rig.venue.is_idle());

    // It was live after all: shown again, as the broker's fill.
    let events = rig.order(report(&sent, OrderStatus::Filled, 2, PRICE));
    assert_eq!((fills(&events), rig.net()), (1, 2));
}

#[test]
fn a_dropped_session_leaves_the_order_unknown_until_a_snapshot_names_it() {
    let mut rig = Rig::ready();
    let sent = rig.submit(limit());
    let events = rig.reconnect();
    assert_eq!(unknowns(&events), 1);
    assert!(rig.placed().is_empty(), "nothing is sent again");

    // An incomplete snapshot without it proves nothing and opens nothing.
    rig.answer(&[], crate::rig::position(0), false);
    assert!(rig.venue.entry_block().is_some());

    let events = rig.next_snapshot(&[report(&sent, OrderStatus::PartiallyFilled, 1, PRICE)], 1);
    assert_eq!(fills(&events), 1, "filled while nobody listened");
    assert!(events.contains(&VenueEvent::Notice(VenueNotice::LinkRestored)));
    assert_eq!((rig.net(), rig.venue.entry_block()), (1, None));
    assert!(rig.venue.is_acknowledged(OrderId(1)));
    assert!(rig.placed().is_empty());
}

#[test]
fn a_known_order_missing_from_a_complete_snapshot_is_unknown() {
    let mut rig = Rig::ready();
    let sent = rig.submit(limit());
    rig.order(report(&sent, OrderStatus::Working, 0, 0));
    rig.reconnect();
    assert_eq!(unknowns(&rig.snapshot(&[], 0)), 1);
    assert_eq!(rig.venue.entry_block(), Some(OUTCOME_UNKNOWN));
}

#[test]
fn a_snapshot_asked_for_before_the_order_does_not_judge_it() {
    let mut rig = Rig::ready();
    // The mismatch asks for a snapshot; the order leaves after that.
    rig.moved_to(1);
    rig.submit(limit());
    assert_eq!(unknowns(&rig.snapshot(&[], 1)), 0);
}

#[test]
fn the_plugins_words_and_the_reason_of_an_end_reach_the_trader() {
    let mut rig = Rig::ready();
    let refused = rig.submit(limit());
    let mut end = report(&refused, OrderStatus::Rejected, 0, 0);
    end.text = Some("No margin.".to_owned());
    let events = rig.order(end);
    assert!(matches!(
        &events[..],
        [VenueEvent::Rejected(RejectReason::Venue { message, request: Some(VenueRequest::Submit), .. })]
            if message.as_str() == "No margin."
    ));

    for asked in [true, false] {
        let sent = rig.submit(limit());
        rig.order(report(&sent, OrderStatus::Working, 0, 0));
        let id = rig.venue.working_orders()[0].id;
        let reason = if asked {
            assert!(rig.venue.cancel(id).is_empty());
            CancelReason::User
        } else {
            CancelReason::Venue
        };
        let events = rig.order(report(&sent, OrderStatus::Cancelled, 0, 0));
        assert!(
            matches!(&events[..], [VenueEvent::Cancelled { order, reason: said }] if order.id == id && *said == reason),
            "asked {asked}: {events:?}"
        );
    }
}

#[test]
fn an_amend_moves_the_price_at_once_and_back_if_refused() {
    let mut rig = Rig::ready();
    let sent = rig.submit(limit());
    let id = OrderId(1);
    let wanted = dec(PRICE - 50);
    assert!(matches!(
        rig.venue.amend_price(id, wanted)[..],
        [VenueEvent::Rejected(_)]
    ));
    rig.order(report(&sent, OrderStatus::Working, 0, 0));
    for ok in [false, true] {
        rig.venue.amend_price(id, wanted);
        assert!(!rig.venue.is_acknowledged(id));
        assert!(
            matches!(
                rig.venue.amend_price(id, wanted)[..],
                [VenueEvent::Rejected(_)]
            ),
            "one change at a time"
        );
        let request = rig.last_request();
        rig.result(request, ok);
        let held = if ok { wanted } else { dec(PRICE - 100) };
        assert_eq!(rig.venue.working_orders()[0].price, Some(held), "ok {ok}");
        assert!(rig.venue.is_acknowledged(id));
    }
}
