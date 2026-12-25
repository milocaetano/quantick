//! `data: ["book"]` on the real engine: a script reads the bar's book facts,
//! `book.sizeAt` answers `null` outside the levels kept, and a forming bar
//! reads `pending`.

use std::sync::Arc;

use quantick_engine::test_support::flat_bar;
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::script_flow::{
    Book, BookDrop, BookGap, BookLevel, BookSnapshot, BookState, DropEvidence, GapReason,
    ScriptBook,
};
use quantick_indicators::{FootprintBar, IndicatorBar, IndicatorHost, golden};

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
