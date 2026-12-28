use serde_json::json;

use super::*;
use crate::script_flow::{BookState, ScriptBook, bar_json, kept, kind};

fn event(time_ms: i64, tied: bool, kind: BookEventKind) -> BookEvent {
    BookEvent {
        time_ms,
        price: 100.0,
        tied,
        kind,
    }
}

fn flow(events: Result<BookEvents, EventsMissing>) -> BarFlow {
    BarFlow {
        book: Book::Given(Arc::new(ScriptBook {
            events: events.map(Arc::new),
            ..ScriptBook::state_only(BookState::Observed, true)
        })),
        ..BarFlow::default()
    }
}

fn three() -> BookEvents {
    let trade = BookEventKind::Trade {
        id: 7,
        size: 2.0,
        side: Side::Sell,
    };
    let depth = |size| BookEventKind::Depth { bid: true, size };
    BookEvents {
        truncated: false,
        bucket: 1.0,
        precision: 0.1,
        list: vec![
            event(1_500, true, trade),
            event(1_500, true, depth(Some(0.0))),
            event(1_600, false, depth(None)),
        ],
    }
}

#[test]
fn a_script_that_names_events_reads_them_in_the_bars_book() {
    let kinds = [kind("book").unwrap(), kind("events").unwrap()];
    let globals = bar_json(&kinds, &flow(Ok(three())));
    assert_eq!(
        globals["book"]["events"],
        json!({
            "truncated": false, "bucket": 1.0, "precision": 0.1,
            "rows": [
                1500.0, 1, 100.0, 2.0, 7, 1,
                1500.0, 2, 100.0, 0.0, null, 1,
                1600.0, 2, 100.0, null, null, 0,
            ],
        })
    );
    assert_eq!(globals["book"]["eventsMissing"], Value::Null);
}

#[test]
fn a_bar_with_no_events_says_why() {
    let kinds = [kind("book").unwrap(), kind("events").unwrap()];
    let given = |book| BarFlow {
        book,
        ..BarFlow::default()
    };
    let bars = [
        (flow(Err(EventsMissing::TradesLost)), "trades_lost"),
        (flow(Err(EventsMissing::TradesUnknown)), "trades_unknown"),
        (flow(Err(EventsMissing::PrintsOff)), "prints_off"),
        (flow(Err(EventsMissing::Book(BookState::Gap))), "gap"),
        (given(Book::NotGiven), "pending"),
        (given(Book::Dropped), "evicted"),
    ];
    for (flow, missing) in bars {
        let book = &bar_json(&kinds, &flow)["book"];
        assert_eq!(book["events"], Value::Null, "{missing}");
        assert_eq!(book["eventsMissing"], missing);
    }
}

#[test]
fn a_feed_that_lost_trades_or_may_have_takes_the_events_and_nothing_else() {
    let checked = |events: Result<BookEvents, EventsMissing>, gap| {
        let book = ScriptBook {
            events: events.map(Arc::new),
            ..ScriptBook::state_only(BookState::Observed, true)
        };
        let mut checked = book.clone();
        checked.check_trade_feed(gap);
        let events = (checked.events.clone()).map(Arc::unwrap_or_clone);
        let rest = ScriptBook {
            events: book.events.clone(),
            ..checked
        };
        assert_eq!(rest, book, "{gap:?}");
        events
    };
    let gone = Err(EventsMissing::Book(BookState::Evicted));
    assert_eq!(checked(Ok(three()), Some(false)), Ok(three()));
    assert_eq!(
        checked(Ok(three()), Some(true)),
        Err(EventsMissing::TradesLost)
    );
    assert_eq!(
        checked(Ok(three()), None),
        Err(EventsMissing::TradesUnknown)
    );
    assert_eq!(checked(gone.clone(), None), gone, "a known reason stands");
}

#[test]
fn a_call_earns_budget_by_its_events_alone() {
    let kinds = [kind("book").unwrap(), kind("events").unwrap()];
    let mut many = three();
    many.list = many.list.repeat(EVENTS_PER_BUDGET / 3 + 1);
    let none = bar_json(&kinds, &flow(Err(EventsMissing::PrintsOff)));
    let few = bar_json(&kinds, &flow(Ok(three())));
    let many = bar_json(&kinds, &flow(Ok(many)));
    let rows = [
        (vec![], 0),
        (vec![Value::Null, none.clone()], 0),
        (vec![none, few.clone()], 1),
        (vec![many, few], 2),
    ];
    for (bars, earned) in rows {
        assert_eq!(budget(&bars), earned, "{} bars", bars.len());
    }
}

#[test]
fn a_script_that_names_only_the_book_reads_no_events() {
    let globals = bar_json(&[kind("book").unwrap()], &flow(Ok(three())));
    assert_eq!(globals["book"]["events"], Value::Null);
    assert_eq!(globals["book"]["eventsMissing"], "not_named");
}

#[test]
fn a_forming_bar_reads_the_same_to_a_script_that_names_only_the_book() {
    let forming = |events: Result<BookEvents, EventsMissing>| BarFlow {
        book: Book::Given(Arc::new(ScriptBook {
            events: events.map(Arc::new),
            ..ScriptBook::state_only(BookState::Pending, false)
        })),
        ..BarFlow::default()
    };
    let kinds = [kind("book").unwrap()];
    let alone = bar_json(&kinds, &BarFlow::default());
    let gap = Err(EventsMissing::Book(BookState::Gap));
    for beside in [forming(Ok(three())), forming(gap)] {
        assert_eq!(bar_json(&kinds, &beside), alone);
    }
}

#[test]
fn the_host_keeps_events_only_while_a_script_reads_them_and_counts_them() {
    let held = |flow: &BarFlow| match &flow.book {
        Book::Given(book) => (book.events.is_ok(), book.bytes()),
        other => panic!("facts expected: {other:?}"),
    };
    let mut read = flow(Ok(three()));
    kept(&mut read, |_| true);
    let mut unread = read.clone();
    kept(&mut unread, |kind| kind != "events");
    let ((kept, with), (dropped, without)) = (held(&read), held(&unread));
    assert_eq!((kept, dropped), (true, false));
    assert_eq!(with - without, 3 * std::mem::size_of::<BookEvent>());
}
