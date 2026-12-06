//! Observer policy driven through a real `AlertBook`: source suspension,
//! reset and hydration silence, and the post-close bar budget.
use super::*;
use crate::{
    AlertCommand, AlertEvent, AlertSpec, AlertStatus, BoundedEvents, Expiration, Frequency,
    Notification, Operator, Predicate, TargetRef,
};

/// One price alert above 100 on the fixture market the panes below observe.
fn book(frequency: Frequency) -> AlertBook {
    let mut book = AlertBook::default();
    let spec = AlertSpec {
        version: crate::FORMAT_VERSION,
        id: crate::AlertId(0),
        name: "Observer owner".into(),
        market: MarketRef {
            source: SourceContext::Live {
                feed: "fixture".into(),
            },
            symbol: "TEST".into(),
            aggregation: "tick:1".into(),
        },
        conditions: vec![Predicate {
            operator: Operator::GreaterThan,
            target: TargetRef::Value(100.0),
        }],
        frequency,
        expiration: Expiration::Never,
        message: String::new(),
        notification: Notification {
            popup: false,
            toast: false,
            sound: None,
            sound_seconds: None,
        },
    };
    book.command(AlertCommand::Create(spec), 0).unwrap();
    book
}
fn live(availability: Result<(), Unavailable>) -> Source<'static> {
    Source {
        key: SourceKey::Live("fixture"),
        symbol: "TEST",
        generation: 0,
        availability,
    }
}
fn status(book: &AlertBook) -> AlertStatus {
    book.views().unwrap()[0].status
}
fn fired(book: &AlertBook) -> Vec<AlertEvent> {
    book.history(0, 64).unwrap()
}
/// A trade at `price` with `slot + 1` committed bars and no partial;
/// `close` makes it the observation of that bar's close.
fn print(slot: usize, price: f64, close: bool) -> Observation {
    Observation {
        kind: if close {
            ObservationKind::CommittedClose
        } else {
            ObservationKind::Trade
        },
        prefix_slots: 0,
        committed_slots: slot + 1,
        has_partial: false,
        close_slot: close.then_some(slot),
        price: Some(price),
        utc_ms: 1,
        session_ms: 1,
    }
}
fn lifecycle() -> Observation {
    Observation {
        kind: ObservationKind::Lifecycle,
        ..print(0, 99.0, false)
    }
}
fn observe(
    observer: &mut Observer<u8>,
    book: &mut AlertBook,
    hydrating: bool,
    observation: Observation,
) {
    observer.pane(
        book,
        &mut BoundedEvents::new(8),
        Pane {
            id: 1,
            spec: &1,
            drawing_revision: 0,
            hydrating,
        },
        observation,
        || "tick:1".into(),
        std::iter::empty(),
    );
}
/// A frame that installs the pane without evaluating a price, then resets it
/// the way a reconnect or seek rebuild does.
fn reset_installed_pane(observer: &mut Observer<u8>, book: &mut AlertBook) {
    observer.begin();
    observer.source(live(Ok(())));
    observe(observer, book, false, lifecycle());
    observer.reset(book, ResetReason::Hydration);
}

#[test]
fn an_inactive_source_suspends_the_alert() {
    let mut book = book(Frequency::PerBarClose);
    let mut observer = Observer::default();
    observer.begin();
    observer.source(live(Ok(())));
    observe(&mut observer, &mut book, false, lifecycle());
    observer.end(&mut book, 1, 1);
    assert_eq!(status(&book), AlertStatus::Monitoring, "a live source");
    observer.begin();
    observer.source(live(Err(Unavailable::SourceInactive)));
    observe(&mut observer, &mut book, false, print(0, 101.0, true));
    observer.end(&mut book, 1, 1);
    assert_eq!(
        status(&book),
        AlertStatus::Suspended(Unavailable::SourceInactive)
    );
    assert!(fired(&book).is_empty(), "a suspended alert never fires");
}

#[test]
fn hydration_after_a_reset_records_no_history() {
    let mut book = book(Frequency::PerBarClose);
    let mut observer = Observer::default();
    reset_installed_pane(&mut observer, &mut book);
    for slot in 0..20 {
        observe(&mut observer, &mut book, true, print(slot, 101.0, true));
        observe(&mut observer, &mut book, true, print(slot, 101.0, false));
    }
    observer.end(&mut book, 1, 1);
    assert!(
        fired(&book).is_empty(),
        "hydrating closes never replay historical notifications"
    );
    assert_eq!(
        status(&book),
        AlertStatus::Suspended(Unavailable::Hydrating)
    );
}

#[test]
fn the_first_live_close_after_a_reset_reseeds() {
    let mut book = book(Frequency::PerBarClose);
    let mut observer = Observer::default();
    reset_installed_pane(&mut observer, &mut book);
    // A lifecycle refresh between the reset and the first close cannot
    // consume the reseed.
    observer.end(&mut book, 1, 1);
    observer.begin();
    observer.source(live(Ok(())));
    observe(&mut observer, &mut book, false, print(0, 101.0, true));
    assert!(fired(&book).is_empty(), "the first close only reseeds");
    observe(&mut observer, &mut book, false, print(1, 101.0, true));
    assert_eq!(fired(&book).len(), 1, "the second close fires once");
}

#[test]
fn post_close_trades_keep_consecutive_bar_sequences() {
    for frequency in [Frequency::PerBar, Frequency::PerBarClose] {
        let mut book = book(frequency);
        let mut observer = Observer::default();
        observer.begin();
        observer.source(live(Ok(())));
        observe(&mut observer, &mut book, false, lifecycle());
        // Each print closes its own bar: the close, then the same trade after
        // the close, with no partial started.
        for slot in 0..3 {
            observe(&mut observer, &mut book, false, print(slot, 101.0, true));
            observe(&mut observer, &mut book, false, print(slot, 101.0, false));
        }
        let history = fired(&book);
        let sequences: Vec<u64> = history.iter().map(|event| event.bar_sequence).collect();
        assert_eq!(
            sequences,
            [0, 1, 2],
            "{frequency:?}: post-close trades share the committed budget"
        );
    }
}
