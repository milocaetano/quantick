//! What every broker venue owes the trader, as one function per rule.
//!
//! A new order with no clear answer may be live at the broker. A venue that
//! forgets it lets the trader send another and hold twice the size, so the
//! rules are written once here and each [`BrokerVenue`] runs all of them.
//!
//! Its crate implements [`Desk`], the venue with a scripted broker behind it,
//! and calls each rule from a test of its own with a fresh desk: connected,
//! ready to trade, flat, with nothing resting. A failed rule fails the test.
//! Behind the `fake` feature, as [`crate::fake`] is.

use quantick_engine::Side;
use rust_decimal::Decimal;

use crate::broker::BrokerVenue;
use crate::events::VenueEvent;
use crate::intent::{CloseAmount, OrderIntent};
use crate::order::OrderId;
use crate::reconcile::{Mismatch, MismatchKind, ORDER_IN_DOUBT};

/// A venue under test and its broker, moved by the rules.
pub trait Desk {
    fn venue(&mut self) -> &mut dyn BrokerVenue;

    /// The broker answers all it was sent: market orders and closes fill, a
    /// limit rests, a cancel is done. Then the venue reads its state.
    fn answer(&mut self);

    /// Nothing sent so far is ever answered, and time passes until the venue
    /// waits no more. The link stays up, and no state lists what was lost.
    fn lose_answers(&mut self);

    /// The venue reads the broker's whole state, without what was lost.
    fn state(&mut self);

    /// The venue reads that the order sent as `tag` is working.
    fn show(&mut self, tag: &str);

    /// The link drops. What was sent and not answered never is.
    fn cut(&mut self);

    /// The link is back and the venue has read the broker's state.
    fn restore(&mut self);

    /// The venue trades another place, or home again, and has read its state.
    /// Only a flat desk with nothing resting is moved.
    fn go(&mut self, to: Place);

    /// What the venue sent since the last call and the broker may execute, in
    /// order. A question about an earlier order that the broker never executes
    /// is not listed. One request that does two things is listed as both.
    fn sent(&mut self) -> Vec<Sent>;
}

/// Where a desk trades. Each differs from home in the one thing it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Home,
    OtherSymbol,
    OtherLogin,
    OtherServer,
}

/// One thing a broker was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sent {
    /// A new order, with the name it goes by at the broker.
    Entry {
        tag: String,
        quantity: Decimal,
    },
    Cancel,
    /// That much of the position is to be closed.
    Close(Decimal),
}

/// A submit sends one order for the size asked. No reconnect sends it again,
/// whether it was answered or not.
pub fn a_submit_sends_one_order_once(desk: &mut dyn Desk) {
    for answered in [true, false] {
        enter(desk, limit(Side::Buy, 3));
        if answered {
            desk.answer();
        }
        desk.cut();
        desk.restore();
        desk.state();
        desk.lose_answers();
        let sent = desk.sent();
        let again = sent.iter().any(|sent| matches!(sent, Sent::Entry { .. }));
        assert!(!again, "answered {answered}, sent again: {sent:?}");
    }
}

/// An order whose answer never came, or was lost with the link, is named in
/// the reconcile report, and no entry is sent beside it.
pub fn an_order_without_an_answer_is_named_and_blocks_entries(desk: &mut dyn Desk) {
    for link_lost in [false, true] {
        let intent = limit(Side::Buy, 3);
        let (_, tag) = enter(desk, intent);
        if link_lost {
            desk.cut();
            assert_eq!(tags(desk), [tag.as_str()], "listed while the link is down");
            desk.restore();
        }
        desk.lose_answers();
        let case = format!("link lost {link_lost}");
        assert_held(desk, &[&tag], &case);
        let doubts = doubts(desk);
        let named = doubts.iter().all(|doubt| {
            matches!(&doubt.kind, MismatchKind::OrderInDoubt { side, volume, price, .. }
                if (*side, *volume, *price) == (intent.side, intent.quantity, intent.price))
        });
        assert!(named, "{case}: {doubts:?}");
        desk.sent();
        let events = desk.venue().submit(limit(Side::Buy, 1));
        assert!(refused(&events), "{case}: {events:?}");
        assert_eq!(desk.sent(), [], "{case}: nothing goes out beside it");
        acknowledge(desk);
    }
}

/// An order in doubt holds no cancel.
pub fn a_cancel_is_not_held_by_a_doubt(desk: &mut dyn Desk) {
    let (resting, _) = enter(desk, limit(Side::Buy, 1));
    desk.answer();
    let tag = leave_in_doubt(desk, Side::Buy);
    let events = desk.venue().cancel(resting);
    assert!(!refused(&events), "{events:?}");
    assert_eq!(desk.sent(), [Sent::Cancel]);
    desk.answer();
    assert!(desk.venue().working_order(resting).is_none());
    assert_held(desk, &[&tag], "after the cancel");
}

/// An order in doubt holds no close and no flatten, on whichever side it is.
pub fn a_close_and_a_flatten_are_not_held_by_a_doubt(desk: &mut dyn Desk) {
    let one = Decimal::ONE;
    for side in [Side::Buy, Side::Sell] {
        enter(desk, OrderIntent::market(Side::Buy, Decimal::TWO));
        desk.answer();
        let tag = leave_in_doubt(desk, side);
        for flatten in [false, true] {
            let case = format!("{side:?} in doubt, flatten {flatten}");
            let events = if flatten {
                desk.venue().flatten()
            } else {
                desk.venue().close(CloseAmount::Partial(one))
            };
            assert!(!refused(&events), "{case}: {events:?}");
            desk.answer();
            assert_eq!(closed(&desk.sent()), one, "{case}");
        }
        assert!(desk.venue().position().is_none(), "{side:?} in doubt");
        assert_held(desk, &[&tag], "after the flatten");
        acknowledge(desk);
    }
}

/// States that do not list the orders settle nothing, also over a new link.
/// One that shows an order settles that one alone.
pub fn a_state_settles_a_doubt_only_by_showing_it(desk: &mut dyn Desk) {
    let (_, first) = enter(desk, limit(Side::Buy, 1));
    let (_, second) = enter(desk, limit(Side::Buy, 1));
    desk.lose_answers();
    for case in ["the same link", "a new link"] {
        for _ in 0..3 {
            desk.state();
            assert_held(desk, &[&first, &second], case);
        }
        desk.cut();
        desk.restore();
    }
    desk.show(&first);
    assert_held(desk, &[&second], "the first is shown");
    desk.show(&second);
    assert_free(desk, "both are shown");
}

/// An acknowledgement of a list that has changed since is refused and frees
/// nothing. One of the list as it is shown frees entries, also over a new
/// link, but not from an order lost later.
pub fn an_acknowledgement_frees_only_the_list_it_was_shown(desk: &mut dyn Desk) {
    let mut before = desk.venue().reconcile().revision;
    for case in ["the first", "a later one"] {
        let tag = leave_in_doubt(desk, Side::Buy);
        assert!(desk.venue().ack_doubts(before).is_err(), "{case}");
        assert_held(desk, &[&tag], case);
        before = desk.venue().reconcile().revision;
        acknowledge(desk);
        for _ in 0..2 {
            desk.state();
            assert_free(desk, case);
        }
        desk.cut();
        desk.restore();
        assert_free(desk, case);
    }
}

/// A doubt blocks no other symbol, login or server, and is there again on
/// return, whatever was lost and acknowledged there. Until then the venue
/// names its symbol, with ` on login <login>` from another account.
pub fn a_doubt_holds_only_its_own_symbol_and_account(desk: &mut dyn Desk) {
    let tag = leave_in_doubt(desk, Side::Buy);
    let symbol = doubts(desk).first().map(|doubt| doubt.symbol.clone());
    let login = desk.venue().account().map(|account| account.login);
    let (symbol, login) = (symbol.unwrap_or_default(), login.unwrap_or_default());
    for place in [Place::OtherSymbol, Place::OtherLogin, Place::OtherServer] {
        desk.go(place);
        assert_free(desk, &format!("{place:?}"));
        let named = match place {
            Place::OtherSymbol => symbol.clone(),
            _ => format!("{symbol} on login {login}"),
        };
        assert_eq!(desk.venue().doubt_on(), Some(named), "{place:?}");
        leave_in_doubt(desk, Side::Buy);
        acknowledge(desk);
        desk.go(Place::Home);
        assert_held(desk, &[&tag], &format!("back from {place:?}"));
        assert_eq!(desk.venue().doubt_on().as_ref(), Some(&symbol));
    }
}

/// Closes pressed one after the other, a flatten last, take off what is open
/// and never more, before they are answered as after.
pub fn closes_sent_together_never_exceed_the_position(desk: &mut dyn Desk) {
    let open = Decimal::from(3);
    enter(desk, OrderIntent::market(Side::Buy, open));
    desk.answer();
    for amount in [
        CloseAmount::Partial(Decimal::TWO),
        CloseAmount::Partial(Decimal::TWO),
        CloseAmount::All,
    ] {
        desk.venue().close(amount);
    }
    desk.venue().flatten();
    let mut sent = desk.sent();
    let together = closed(&sent);
    assert!(together > Decimal::ZERO && together <= open, "{sent:?}");
    for _ in 0..3 {
        desk.answer();
    }
    sent.extend(desk.sent());
    assert_eq!(closed(&sent), open, "{sent:?}");
    assert!(desk.venue().position().is_none());
}

fn limit(side: Side, quantity: i64) -> OrderIntent {
    OrderIntent::limit(side, Decimal::from(quantity), Decimal::ONE_HUNDRED)
}

/// Send `intent` as one order: its id here and its name at the broker.
fn enter(desk: &mut dyn Desk, intent: OrderIntent) -> (OrderId, String) {
    desk.sent();
    let events = desk.venue().submit(intent);
    let sent = desk.sent();
    let id = events.iter().find_map(|event| match event {
        VenueEvent::Placed(order) => Some(order.id),
        _ => None,
    });
    let tag = match sent.as_slice() {
        [Sent::Entry { tag, quantity }] if *quantity == intent.quantity => Some(tag.clone()),
        _ => None,
    };
    assert!(
        id.is_some() && tag.is_some(),
        "one order for {intent:?}: {events:?}, sent {sent:?}"
    );
    (id.unwrap_or(OrderId(0)), tag.unwrap_or_default())
}

/// Send a limit whose answer never comes: its name at the broker.
fn leave_in_doubt(desk: &mut dyn Desk, side: Side) -> String {
    let (_, tag) = enter(desk, limit(side, 1));
    desk.lose_answers();
    assert_held(desk, &[&tag], "no answer");
    desk.sent();
    tag
}

fn doubts(desk: &mut dyn Desk) -> Vec<Mismatch> {
    let listed = desk.venue().reconcile().mismatches;
    listed.into_iter().filter(Mismatch::is_doubt).collect()
}

fn tags(desk: &mut dyn Desk) -> Vec<String> {
    let name = |doubt: Mismatch| match doubt.kind {
        MismatchKind::OrderInDoubt { tag, .. } => Some(tag),
        _ => None,
    };
    doubts(desk).into_iter().filter_map(name).collect()
}

/// Those orders and no others are in doubt, and entries wait for them.
fn assert_held(desk: &mut dyn Desk, held: &[&str], case: &str) {
    assert_eq!(tags(desk), held, "{case}");
    assert_eq!(desk.venue().entry_block(), Some(ORDER_IN_DOUBT), "{case}");
}

fn assert_free(desk: &mut dyn Desk, case: &str) {
    assert_eq!(doubts(desk), [], "{case}");
    assert_eq!(desk.venue().entry_block(), None, "{case}");
}

/// Acknowledge the orders in doubt as they are listed now.
fn acknowledge(desk: &mut dyn Desk) {
    let shown = desk.venue().reconcile().revision;
    assert_eq!(desk.venue().ack_doubts(shown), Ok(()));
    assert_free(desk, "acknowledged");
}

fn refused(events: &[VenueEvent]) -> bool {
    (events.iter()).any(|event| matches!(event, VenueEvent::Rejected(_)))
}

/// How much of a position `sent` closes.
fn closed(sent: &[Sent]) -> Decimal {
    let volumes = sent.iter().map(|sent| match sent {
        Sent::Close(volume) => *volume,
        _ => Decimal::ZERO,
    });
    volumes.sum()
}
