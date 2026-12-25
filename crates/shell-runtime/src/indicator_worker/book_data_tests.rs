//! `data: ["book"]` on the real engine: a script reads the bar's book facts,
//! `book.sizeAt` answers `null` outside the levels kept, and a forming bar
//! reads `pending`. `data: ["events"]` lists a full bar's events within the
//! script's own heap and work budget.

use std::sync::Arc;

use quantick_engine::Side;
use quantick_engine::test_support::flat_bar;
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::script_flow::{
    Book, BookDrop, BookEvent, BookEventKind, BookEvents, BookGap, BookLevel, BookSnapshot,
    BookState, DropEvidence, GapReason, ScriptBook,
};
use quantick_indicators::{FootprintBar, IndicatorBar, IndicatorHost, PlotId, golden};

/// Plots what it reads of the book; `null` is -1.
const SCRIPT: &str = r#"indicator("book probe", { data: ["book"] });
const states = ["observed", "held", "gap", "evicted", "unrecorded", "none", "pending"];
const or = (value) => (value === null ? -1 : value);
plot(states.indexOf(book.state), "state");
plot(book.final ? 1 : 0, "final");
plot(or(book.sizeAt("open", 100, 1, "bid")), "bid 100 at open");
plot(or(book.sizeAt("close", 100, 2, "bid")), "bids 100-101 at close");
plot(or(book.sizeAt("close", 98, 1, "bid")), "below the kept range");
plot(or(book.sizeAt("open", 100.5, 1, "bid")), "splits a bucket");
plot(book.drops === null ? -1 : book.drops.filter((d) => d.evidence === "with_trades").length, "drops with trades");
plot(book.gaps.length === 0 ? -1 : ["prints_off", "worker_down"].indexOf(book.gaps[0].reason), "gap");
"#;

fn script() -> JsIndicator {
    JsIndicator::load(crate::scripts::script_runtime(), SCRIPT).expect("the probe loads")
}

fn levels(bids: &[(f64, f64)]) -> BookSnapshot {
    BookSnapshot {
        bids: (bids.iter())
            .map(|&(price, size)| BookLevel { price, size })
            .collect(),
        asks: Vec::new(),
        from: 99.0,
        to: 103.0,
        bucket: 1.0,
    }
}

fn observed() -> ScriptBook {
    ScriptBook {
        state: BookState::Observed,
        is_final: true,
        observed_at_ms: Some(1_500),
        held_ms: None,
        precision: Some(0.1),
        open: Some(levels(&[(101.0, 2.0), (100.0, 3.0)])),
        close: Some(levels(&[(101.0, 2.0), (100.0, 1.0)])),
        drops: Some(vec![BookDrop {
            time_ms: 1_500,
            price: 100.0,
            bid: true,
            before: 3.0,
            after: 1.0,
            evidence: DropEvidence::WithTrades,
        }]),
        events: None,
        gaps: vec![BookGap {
            from_ms: 1_900,
            to_ms: Some(2_000),
            reason: GapReason::PrintsOff,
        }],
        levels_truncated: false,
        drops_truncated: false,
    }
}

fn bar(open_ms: i64, book: Book) -> IndicatorBar {
    let mut bar = FootprintBar::from(flat_bar(open_ms, open_ms + 999));
    bar.flow.book = book;
    IndicatorBar::from(&bar)
}

#[test]
fn a_script_reads_the_bars_book_and_null_where_it_is_not_known() {
    let bars = [
        bar(1_000, Book::Given(Arc::new(observed()))),
        bar(
            2_000,
            Book::Given(Arc::new(ScriptBook::worker_down(2_000, 3_000))),
        ),
        bar(
            3_000,
            Book::Given(Arc::new(ScriptBook::state_only(BookState::None, true))),
        ),
    ];
    let mut probe = script();
    golden::run_indicator(&mut probe, &bars).expect("the probe never fails");
    let csv = golden::plot_csv(&probe);
    let rows: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(
        rows,
        [
            "0,0.0,1.0,3.0,3.0,-1.0,-1.0,1.0,0.0",
            // Values the state cannot give are null, never 0.
            "1,2.0,0.0,-1.0,-1.0,-1.0,-1.0,-1.0,1.0",
            "2,5.0,1.0,-1.0,-1.0,-1.0,-1.0,-1.0,-1.0",
        ]
    );
}

#[test]
fn the_forming_bar_reads_pending() {
    let mut host = IndicatorHost::new();
    let id = host.add(Box::new(script()));
    let forming = FootprintBar::from(flat_bar(1_000, 1_200));
    host.set_partial(Some(&forming));
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let frame = host.preview(id).expect("a forming bar is previewed");
    assert_eq!(
        frame.values,
        vec![6.0, 0.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0]
    );
}

/// Walks the whole list as a script would; `null` is -1.
const EVENTS: &str = r#"indicator("events probe", { data: ["events"] });
const events = book.events;
let [bought, tied, gone] = [0, 0, 0];
for (const event of events === null ? [] : events.list) {
  if (event.stream === "trade" && event.side === "buy") bought += event.size;
  if (event.tied) tied += 1;
  if (event.leftView) gone += 1;
}
plot(events === null ? -1 : events.list.length, "events");
plot(bought, "bought");
plot(tied, "tied");
plot(gone, "left view");
plot(events !== null && Object.isFrozen(events) ? 1 : 0, "read-only");
"#;

/// A bar with as many events as the store gives one: a buy of 2 tied with a
/// bucket that left the view, over and over.
fn full_bar() -> ScriptBook {
    let list = (0..quantick_orderflow::bar_book::MAX_BAR_EVENTS)
        .map(|n| BookEvent {
            time_ms: 1_700_000_000_000 + (n / 2) as i64,
            price: 60_123.25 + n as f64,
            tied: true,
            kind: if n % 2 == 0 {
                BookEventKind::Trade {
                    id: 5_000_000_000 + n as u64,
                    size: 2.0,
                    side: Side::Buy,
                }
            } else {
                BookEventKind::Depth {
                    bid: false,
                    size: None,
                }
            },
        })
        .collect();
    ScriptBook {
        events: Some(BookEvents {
            truncated: true,
            bucket: 0.5,
            precision: 0.1,
            list,
        }),
        ..observed()
    }
}

#[test]
fn a_full_bar_of_events_fits_the_scripts_budget_closed_and_forming() {
    let full = Book::Given(Arc::new(full_bar()));
    let mut host = IndicatorHost::new();
    let source = JsIndicator::load(crate::scripts::script_runtime(), EVENTS).expect("loads");
    let id = host.add(Box::new(source));
    assert_eq!(
        host.reads(id),
        ["book", "events"],
        "events implies the book"
    );
    let expected = [4_096.0, 4_096.0, 4_096.0, 2_048.0, 1.0];
    let given = |open_ms: i64| {
        let mut bar = FootprintBar::from(flat_bar(open_ms, open_ms + 999));
        bar.flow.book = full.clone();
        bar
    };
    for open_ms in [1_000, 2_000, 3_000] {
        host.push_closed_bar(&given(open_ms));
        host.set_partial(Some(&given(open_ms + 1_000)));
        assert!(host.error(id).is_none(), "{:?}", host.error(id));
        let frame = host.preview(id).expect("a forming bar is previewed");
        assert_eq!(frame.values, expected);
    }
    let mut unknown = given(4_000);
    unknown.flow.book = Book::Given(Arc::new(observed()));
    host.push_closed_bar(&unknown);
    let plots = host.plots(id).expect("the probe is hosted");
    let row = |at: usize| -> Vec<f64> {
        (0..5)
            .map(|plot| plots.value(PlotId::new(plot), at))
            .collect()
    };
    assert_eq!(row(2), expected);
    assert_eq!(row(3), [-1.0, 0.0, 0.0, 0.0, 0.0], "unknown, never empty");
}

/// 1 where the list reads as the contract names it.
const SHAPE: &str = r#"indicator("events shape", { data: ["events"] });
const { list, ...rest } = book.events ?? { list: [] };
plot(JSON.stringify(rest) === '{"order":"by_time","truncated":false,"bucket":1,"precision":0.1}' ? 1 : 0, "whole");
const expected = [
  '{"time":1500,"stream":"trade","id":7,"price":100.5,"size":2,"side":"sell","tied":true}',
  '{"time":1500,"stream":"depth_change","price":100,"size":0,"side":"bid","leftView":false,"tied":true}',
  '{"time":1600,"stream":"depth_change","price":101,"size":null,"side":"ask","leftView":true,"tied":false}',
];
for (let at = 0; at < 3; at++) plot(JSON.stringify(list[at]) === expected[at] ? 1 : 0, "entry " + at);
"#;

#[test]
fn a_script_reads_each_event_as_the_contract_names_it() {
    let event = |time_ms, price, tied, kind| BookEvent {
        time_ms,
        price,
        tied,
        kind,
    };
    let depth = |bid, size| BookEventKind::Depth { bid, size };
    let trade = BookEventKind::Trade {
        id: 7,
        size: 2.0,
        side: Side::Sell,
    };
    let book = ScriptBook {
        events: Some(BookEvents {
            truncated: false,
            bucket: 1.0,
            precision: 0.1,
            list: vec![
                event(1_500, 100.5, true, trade),
                event(1_500, 100.0, true, depth(true, Some(0.0))),
                event(1_600, 101.0, false, depth(false, None)),
            ],
        }),
        ..observed()
    };
    let mut probe = JsIndicator::load(crate::scripts::script_runtime(), SHAPE).expect("loads");
    let bars = [bar(1_000, Book::Given(Arc::new(book)))];
    golden::run_indicator(&mut probe, &bars).expect("the probe never fails");
    let csv = golden::plot_csv(&probe);
    assert_eq!(csv.lines().nth(1), Some("0,1.0,1.0,1.0,1.0"));
}

/// Milliseconds of `run`, the median of `times` runs.
fn median_ms(times: usize, mut run: impl FnMut()) -> f64 {
    let mut took: Vec<f64> = (0..times)
        .map(|_| {
            let began = std::time::Instant::now();
            run();
            began.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[times / 2]
}

#[test]
#[ignore = "measurement; run by name with --release --nocapture"]
fn measure_a_preview_of_a_full_bar() {
    let bars = [("events", EVENTS), ("book alone", SCRIPT)];
    for (name, source) in bars {
        let mut host = IndicatorHost::new();
        let source = JsIndicator::load(crate::scripts::script_runtime(), source).expect("loads");
        let id = host.add(Box::new(source));
        let mut bar = FootprintBar::from(flat_bar(1_000, 1_999));
        bar.flow.book = Book::Given(Arc::new(full_bar()));
        let one = median_ms(64, || host.set_partial(Some(&bar)));
        assert!(host.error(id).is_none(), "{:?}", host.error(id));
        eprintln!(
            "{name}: one preview {one:.2} ms, 64 previews {:.0} ms",
            one * 64.0
        );
    }
}
