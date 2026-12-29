use serde_json::json;

use super::*;
use crate::bar::IndicatorBar;
use crate::script_flow::{BookEvent, BookEventKind};
use quantick_engine::test_support::flat_bar;

fn observed(drops: usize) -> ScriptBook {
    let levels = BookSnapshot {
        bids: vec![BookLevel {
            price: 100.0,
            size: 3.0,
        }],
        asks: vec![],
        from: 99.0,
        to: 103.0,
        bucket: 1.0,
    };
    let drop = BookDrop {
        time_ms: 1_500,
        price: 100.0,
        bid: true,
        before: 3.0,
        after: 1.0,
        evidence: DropEvidence::WithTrades,
    };
    ScriptBook {
        state: BookState::Observed,
        is_final: true,
        observed_at_ms: Some(1_500),
        held_ms: None,
        precision: Some(0.1),
        open: Some(levels.clone()),
        close: Some(levels),
        drops: Some(vec![drop; drops]),
        events: Err(EventsMissing::Book(BookState::Pending)),
        gaps: vec![BookGap {
            from_ms: 1_900,
            to_ms: None,
            reason: GapReason::PrintsOff,
        }],
        levels_truncated: false,
        drops_truncated: false,
    }
}

fn written(book: Book) -> serde_json::Value {
    let mut globals = Map::new();
    let flow = BarFlow {
        book,
        ..BarFlow::default()
    };
    write(&flow, &mut globals);
    globals.remove("book").unwrap()
}

#[test]
fn a_bar_reads_its_facts_with_unknown_values_null() {
    assert_eq!(
        written(Book::Given(Arc::new(observed(1)))),
        json!({
            "state": "observed", "final": true, "observedAt": 1500.0, "heldMs": null,
            "precision": 0.1,
            "open": { "bids": [{ "price": 100.0, "size": 3.0 }], "asks": [], "from": 99.0, "to": 103.0, "bucket": 1.0 },
            "close": { "bids": [{ "price": 100.0, "size": 3.0 }], "asks": [], "from": 99.0, "to": 103.0, "bucket": 1.0 },
            "drops": [{ "time": 1500.0, "price": 100.0, "side": "bid", "before": 3.0, "after": 1.0,
                "evidence": "with_trades" }],
            "gaps": [{ "from": 1900.0, "to": null, "reason": "prints_off" }],
            "levelsTruncated": false, "dropsTruncated": false, "events": null, "eventsMissing": "not_named",
        })
    );
}

#[test]
fn a_bar_without_facts_reads_pending_and_a_dropped_one_evicted_never_zero() {
    let pending = written(Book::NotGiven);
    assert_eq!(
        (&pending["state"], &pending["final"]),
        (&json!("pending"), &json!(false))
    );
    assert_eq!(
        (&pending["open"], &pending["drops"]),
        (&json!(null), &json!(null))
    );
    let dropped = written(Book::Dropped);
    assert_eq!(
        (&dropped["state"], &dropped["final"]),
        (&json!("evicted"), &json!(false))
    );
    let down = ScriptBook::worker_down(1_000, 2_000);
    assert_eq!(down.state, BookState::Gap);
    assert_eq!(down.gaps[0].reason.as_str(), "worker_down");
}

#[test]
fn kept_facts_stay_under_their_cap_oldest_dropped_first() {
    let book = Arc::new(observed(MAX_BAR_DROPS_FOR_TEST));
    let per_bar = book.bytes();
    let mut bars = Vec::new();
    let mut kept = KeptBooks::default();
    let count = MAX_KEPT_BOOK_BYTES / per_bar + 5;
    for at in 0..count {
        let mut bar = IndicatorBar::from(&flat_bar(at as i64, at as i64));
        bar.flow.book = Book::Given(Arc::clone(&book));
        bars.push(bar);
        kept.keep_newest(&mut bars);
    }
    let dropped = bars
        .iter()
        .take_while(|bar| bar.flow.book == Book::Dropped)
        .count();
    assert!((5..=6).contains(&dropped), "the oldest went: {dropped}");
    assert!(
        bars[dropped..]
            .iter()
            .all(|bar| matches!(bar.flow.book, Book::Given(_)))
    );
    let mut again = KeptBooks::default();
    again.keep_all(&mut bars);
    assert_eq!(
        again.bytes, kept.bytes,
        "a rebuild counts what is kept the same"
    );
}

const MAX_BAR_DROPS_FOR_TEST: usize = 512;

/// The bars a host keeps when each closes with `book`.
fn kept_of(book: &ScriptBook, bars: usize) -> Vec<Book> {
    let (mut held, mut kept) = (Vec::new(), KeptBooks::default());
    for at in 0..bars {
        let mut bar = IndicatorBar::from(&flat_bar(at as i64, at as i64));
        bar.flow.book = Book::Given(Arc::new(book.clone()));
        held.push(bar);
        kept.keep_newest(&mut held);
        assert!(kept.bytes <= MAX_KEPT_BOOK_BYTES);
    }
    let live: Vec<Book> = held.iter().map(|bar| bar.flow.book.clone()).collect();
    let counted = |book: &Book| match book {
        Book::Given(book) => book.bytes(),
        _ => 0,
    };
    assert_eq!(kept.bytes, live.iter().map(counted).sum::<usize>());
    let mut rebuilt = held.clone();
    for bar in &mut rebuilt {
        bar.flow.book = Book::Given(Arc::new(book.clone()));
    }
    KeptBooks::default().keep_all(&mut rebuilt);
    let rebuilt: Vec<Book> = rebuilt.into_iter().map(|bar| bar.flow.book).collect();
    assert_eq!(rebuilt, live, "a rebuild keeps what live bars keep");
    live
}

#[test]
fn events_go_before_any_book_does_and_the_oldest_go_first() {
    let plain = observed(MAX_BAR_DROPS_FOR_TEST);
    let event = BookEvent {
        time_ms: 1,
        price: 1.0,
        tied: false,
        kind: BookEventKind::Depth {
            bid: true,
            size: None,
        },
    };
    let with_events = ScriptBook {
        events: Ok(Arc::new(BookEvents {
            truncated: false,
            bucket: 1.0,
            precision: 0.1,
            list: vec![event; 2_000],
        })),
        ..plain.clone()
    };
    let gone = Err(EventsMissing::Book(BookState::Evicted));
    let books = MAX_KEPT_BOOK_BYTES / plain.bytes();
    for bars in [books, books + 5] {
        let alone = kept_of(&plain, bars);
        let beside = kept_of(&with_events, bars);
        let read = |book: &Book| {
            let flow = BarFlow {
                book: book.clone(),
                ..BarFlow::default()
            };
            crate::script_flow::bar_json(&[&KIND], &flow)
        };
        let json = |books: &[Book]| books.iter().map(read).collect::<Vec<_>>();
        assert_eq!(json(&beside), json(&alone), "{bars} bars");
    }

    let bars = MAX_KEPT_BOOK_BYTES / with_events.bytes() + 5;
    let kept = kept_of(&with_events, bars);
    let events: Vec<_> = (kept.iter())
        .map(|book| match book {
            Book::Given(book) => book.events.clone(),
            other => panic!("a book went before the events: {other:?}"),
        })
        .collect();
    let first = events.iter().take_while(|events| **events == gone).count();
    assert!((1..bars).contains(&first), "{first} of {bars}");
    assert!(events[first..].iter().all(|events| events.is_ok()));
}
