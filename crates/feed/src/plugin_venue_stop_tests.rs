//! A position without a stop, through the reference plugin and its broker.

use quantick_broker_plugin::machine::{CLOSE_UNSETTLED, NO_STOP_NO_LINK, NO_STOP_ORDER};

use super::*;

fn said(bench: &mut Bench) -> String {
    bench.venue().stop_trouble_in_full().unwrap_or_default()
}

fn received(bench: &mut Bench) -> usize {
    bench.broker.requests_received().len()
}

fn with_a_stop() -> OrderIntent {
    buy().with_bracket(Bracket::whole(Some(Decimal::from(167_000)), None))
}

/// An entry with its stop that reached the broker, which has not filled it.
fn entered() -> Bench {
    let mut bench = Bench::trading(json!({}));
    bench.broker.say_tick("WINZ26", Decimal::from(5));
    // Refused, with nothing sent, until the price step has arrived.
    bench.until("an entry taken", |bench| {
        let events = bench.venue().submit(with_a_stop());
        matches!(events[..], [VenueEvent::Placed(_)])
    });
    bench.until("the entry", |bench| bench.placed() == 1);
    bench
}

#[test]
fn a_position_without_a_stop_is_said_after_a_restart() {
    let mut bench = Bench::trading(json!({}));
    bought(&mut bench, 1);
    let before = received(&mut bench);
    // The app starts again over the same broker and data folder.
    bench.venue = None;
    bench.connector.let_go();
    let deadline = Instant::now() + PATIENCE;
    while !bench.connect() {
        assert!(Instant::now() < deadline, "{:?}", bench.connector.trouble());
        std::thread::sleep(Duration::from_millis(5));
    }
    bench.until("the position", |bench| said(bench) == NO_STOP_ORDER);
    assert_eq!(bench.venue().entry_block(), None);
    assert!(!bench.venue().has_stop_to_set_again());
    assert_eq!(received(&mut bench), before, "nothing was sent");
}

#[test]
fn a_link_dropped_after_the_fill_says_no_stop_and_not_that_it_is_coming() {
    let mut bench = entered();
    bench.broker.hold(Hold::Orders, true);
    fill_last(&mut bench, Decimal::ONE);
    bench.until("the stop sent", |bench| received(bench) == 2);
    bench.broker.link(false);
    bench.until("the lost link", |bench| {
        said(bench).starts_with(NO_STOP_NO_LINK)
    });
    assert_eq!(received(&mut bench), 2);
}

/// What the app does to hold a close is a read: nothing leaves, the session runs on,
/// and the stop it owes still goes out.
#[test]
fn a_close_that_is_held_sends_nothing_and_the_owed_stop_still_goes() {
    let mut bench = entered();
    let said = bench.venue().close_warning().expect("the close is held");
    assert!(said.ends_with(CLOSE_UNSETTLED), "{said}");
    assert_eq!(received(&mut bench), 1, "nothing was sent");
    assert!(bench.runs() && bench.ending().is_none());
    fill_last(&mut bench, Decimal::ONE);
    bench.until("the stop sent", |bench| received(bench) == 2);
}
