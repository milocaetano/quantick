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

fn flow(events: Option<BookEvents>) -> BarFlow {
    BarFlow {
        book: Book::Given(Arc::new(ScriptBook {
            events,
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
    let globals = bar_json(&kinds, &flow(Some(three())));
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
    for (name, flow) in [("unknown", flow(None)), ("no facts", BarFlow::default())] {
        assert_eq!(
            bar_json(&kinds, &flow)["book"]["events"],
            Value::Null,
            "{name}"
        );
    }
}

#[test]
fn a_call_earns_budget_by_its_events_alone() {
    let kinds = [kind("book").unwrap(), kind("events").unwrap()];
    let mut many = three();
    many.list = many.list.repeat(EVENTS_PER_BUDGET / 3 + 1);
    let none = bar_json(&kinds, &flow(None));
    let few = bar_json(&kinds, &flow(Some(three())));
    let many = bar_json(&kinds, &flow(Some(many)));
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
    let globals = bar_json(&[kind("book").unwrap()], &flow(Some(three())));
    assert_eq!(globals["book"]["events"], Value::Null);
}

#[test]
fn the_host_keeps_events_only_while_a_script_reads_them_and_counts_them() {
    let held = |flow: &BarFlow| match &flow.book {
        Book::Given(book) => (book.events.is_some(), book.bytes()),
        other => panic!("facts expected: {other:?}"),
    };
    let mut read = flow(Some(three()));
    kept(&mut read, |_| true);
    let mut unread = read.clone();
    kept(&mut unread, |kind| kind != "events");
    let ((kept, with), (dropped, without)) = (held(&read), held(&unread));
    assert_eq!((kept, dropped), (true, false));
    assert_eq!(with - without, 3 * std::mem::size_of::<BookEvent>());
}
