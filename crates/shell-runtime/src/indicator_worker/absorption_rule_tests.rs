//! The built-in `absorption.js` on the real chain: depth and prints through a
//! running book worker, the closed bar through the indicator worker's book
//! join, the drawing list the chart paints, and the badge past the limit.

use std::sync::mpsc::channel;
use std::time::Duration;

use quantick_appearance::FontRole;
use quantick_appearance::scene::{ScenePrim, TextMeasure};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::indicator_scene::{ObjectFrame, PlotX, objects_scene};
use quantick_chart::indicator_session::{
    BookJoin, IndicatorCommand, IndicatorSource, IndicatorWorker,
};
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart_interaction::viewport::Viewport;
use quantick_engine::{
    BarBuilder, DEFAULT_LEVEL_CAP, FootprintBuilder, Side, TickBarBuilder, Trade,
};
use quantick_feed::worker_threads::OsThreads;
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::{
    FootprintBar, Indicator, IndicatorBar, InputValue, MAX_DRAWINGS_PER_KIND, ObjectSnapshot,
    Shape, golden,
};
use quantick_orderbook::{
    BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent, DepthStatus,
};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::{BookCommand, BookWorker};
use quantick_stores::script_library::EMBEDDED_SCRIPTS;
use rust_decimal::Decimal;

use super::spawn;

const SYMBOL: &str = "BTCUSDT";
const GOLDEN: &str = include_str!("../../tests/fixtures/absorption/golden.txt");

/// Plots the bar's book state as an index into the list it names.
const PROBE: &str = r#"indicator("book probe", { data: ["book"] });
plot(["observed", "held", "gap", "evicted", "unrecorded", "none", "pending"].indexOf(book.state), "state");
"#;
const OBSERVED: f64 = 0.0;
const HELD: f64 = 1.0;
const GAP: f64 = 2.0;
const NONE: f64 = 5.0;

fn absorption() -> &'static str {
    (EMBEDDED_SCRIPTS.iter())
        .find(|(name, _)| *name == "absorption.js")
        .expect("absorption.js is embedded")
        .1
}

fn trade(agg_id: u64, timestamp_ms: i64, price: i64, quantity: i64, side: Side) -> Trade {
    Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(price),
        quantity: Decimal::from(quantity),
        side,
    }
}

/// One bar from 1,000 to 1,900: sellers hit bid 100 for 14 against a median
/// row of 2, and price never trades below 99.
fn bar_prints() -> Vec<Trade> {
    vec![
        trade(1, 1_000, 100, 3, Side::Sell),
        trade(2, 1_100, 101, 1, Side::Buy),
        trade(3, 1_200, 100, 4, Side::Sell),
        trade(4, 1_300, 99, 1, Side::Sell),
        trade(5, 1_400, 100, 5, Side::Sell),
        trade(6, 1_500, 102, 1, Side::Buy),
        trade(7, 1_600, 101, 1, Side::Buy),
        trade(8, 1_900, 100, 2, Side::Sell),
    ]
}

/// The bar of `prints`, with its one-point ladder.
fn footprint_bar(prints: &[Trade]) -> FootprintBar {
    footprint_bar_on(Decimal::ONE, prints)
}

/// The bar of `prints`, with a ladder of `row`-wide rows.
fn footprint_bar_on(row: Decimal, prints: &[Trade]) -> FootprintBar {
    let mut bars = TickBarBuilder::new(prints.len() as u64);
    let mut ladders = FootprintBuilder::new(row, DEFAULT_LEVEL_CAP);
    let mut closed = None;
    for print in prints {
        ladders.push(print);
        closed = closed.or(bars.push(print));
    }
    let bar = closed.expect("the last print closes the bar");
    FootprintBar::new(bar, ladders.close().as_ref())
}

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).expect("a valid level")
}

/// The book at `at_ms`, with bid 100 resting `bid_100` or absent.
fn snapshot(generation: u64, at_ms: i64, bid_100: Option<i64>) -> BookCommand {
    BookCommand::Depth {
        event: DepthEvent::Snapshot {
            symbol: SYMBOL.into(),
            generation,
            observed_at_ms: at_ms,
            effective_at_ms: at_ms,
            price_step: Some(Decimal::ONE),
            snapshot: BookSnapshot::new(
                generation * 10,
                std::iter::once(level(99, 6))
                    .chain(bid_100.map(|size| level(100, size)))
                    .collect(),
                vec![level(101, 8), level(102, 6)],
                BookCoverage::Full,
            ),
        },
        received_at_ms: at_ms,
    }
}

fn update(
    generation: u64,
    id: u64,
    at_ms: i64,
    bids: Vec<BookLevel>,
    asks: Vec<BookLevel>,
) -> BookCommand {
    BookCommand::Depth {
        event: DepthEvent::Update {
            symbol: SYMBOL.into(),
            generation,
            event_time_ms: at_ms,
            delta: BookDelta::new(id, id, bids, asks),
        },
        received_at_ms: at_ms,
    }
}

/// The depth stream after the snapshot: bid 100 dips under each hit and
/// refills, 10 at the open and `close_bid` at the close, or never changes
/// without one; then two changes far from the bar carry the book's clock
/// past it. Both streams end past the close plus the 250 ms correlation
/// window and before the 1 s cap, so no stream that runs ahead can release
/// the bar before its facts are final.
fn depth(close_bid: Option<i64>) -> Vec<BookCommand> {
    let bid = |id, at_ms, size| update(1, id, at_ms, vec![level(100, size)], vec![]);
    let far = |id, at_ms, size| update(1, id, at_ms, vec![], vec![level(110, size)]);
    let mut events = match close_bid {
        Some(close_bid) => vec![
            bid(11, 1_010, 7),
            bid(12, 1_050, 10),
            bid(13, 1_210, 6),
            bid(14, 1_250, 10),
            bid(15, 1_410, 5),
            bid(16, 1_450, close_bid),
        ],
        None => Vec::new(),
    };
    let id = 11 + events.len() as u64;
    events.extend([far(id, 2_300, 1), far(id + 1, 2_600, 2)]);
    events
}

/// The bar's prints, then two far from it that carry the tape's clock.
fn prints() -> Vec<BookCommand> {
    let mut prints = bar_prints();
    prints.push(trade(9, 2_300, 110, 1, Side::Buy));
    prints.push(trade(10, 2_600, 110, 1, Side::Buy));
    prints.into_iter().map(BookCommand::Trade).collect()
}

/// Both streams, each in its own order, merged by `pattern`: true takes the
/// next depth change, false the next print, the rest after.
fn interleave(pattern: &[bool]) -> Vec<BookCommand> {
    let (mut depth, mut prints) = (depth(Some(9)).into_iter(), prints().into_iter());
    let mut events: Vec<BookCommand> = (pattern.iter())
        .filter_map(|take_depth| {
            if *take_depth {
                depth.next()
            } else {
                prints.next()
            }
        })
        .collect();
    events.extend(depth);
    events.extend(prints);
    events
}

/// A running book worker recording prints for a script, synced at 999 with
/// bid 100 resting 10.
fn book_worker() -> BookWorker {
    book_worker_with(Some(10))
}

fn book_worker_with(bid_100: Option<i64>) -> BookWorker {
    let worker = BookWorker::start_live::<OsThreads>(SYMBOL);
    worker.send(BookCommand::SetEnabled {
        enabled: true,
        generation_floor: 1,
    });
    worker.send(BookCommand::ApplyVisualConfig(Box::new(HeatmapConfig {
        script_demand: true,
        ..HeatmapConfig::default()
    })));
    worker.send(snapshot(1, 999, bid_100));
    worker
}

fn flush_book(book: &BookWorker) {
    let (ack, acked) = channel();
    book.send(BookCommand::Flush(ack));
    acked
        .recv_timeout(Duration::from_secs(30))
        .expect("the book worker applied every command");
}

/// A pane's indicator worker running `scripts` under `join`, and the views
/// the chart paints from.
struct Chart {
    worker: IndicatorWorker,
    views: IndicatorViews,
}

impl Chart {
    fn open(join: BookJoin, scripts: &[(&str, &str)]) -> Self {
        let worker = spawn();
        worker.set_book_join(join);
        let mut views = IndicatorViews::new();
        for (name, text) in scripts {
            let slot = views.allocate_slot(format!("script.{name}"));
            worker.send(IndicatorCommand::Add {
                slot,
                source: IndicatorSource::Script {
                    name: (*name).to_owned(),
                    text: (*text).to_owned(),
                },
            });
        }
        Self { worker, views }
    }

    /// Hand the worker's asks to `book`, wait for both workers, and apply
    /// what the indicator worker published.
    fn settle(&mut self, book: Option<&BookWorker>) {
        if let Some(book) = book {
            for ask in self.worker.take_book_asks() {
                book.send(BookCommand::BarBook(ask));
            }
            flush_book(book);
        }
        for _ in 0..2 {
            for event in self.worker.drain_events() {
                self.views.apply(event);
            }
            self.worker.flush();
        }
        for event in self.worker.drain_events() {
            self.views.apply(event);
        }
        assert_eq!(self.worker.held_for_books(), 0, "every bar was answered");
        for view in self.views.all() {
            assert!(view.error.is_none(), "{:?}", view.error);
        }
    }

    fn objects(&self) -> &ObjectSnapshot {
        self.views.all()[0].render_objects()
    }

    /// The probe's book state per bar, from the second slot.
    fn states(&self) -> Vec<f64> {
        self.views.all()[1].columns[0].clone()
    }
}

/// One line per drawing, and the counts.
fn describe(objects: &ObjectSnapshot) -> String {
    let mut lines: Vec<String> = (objects.drawings())
        .map(|drawing| {
            let key = &drawing.key;
            match &drawing.shape {
                Shape::Circle {
                    at,
                    radius,
                    color,
                    filled,
                } => format!(
                    "circle {key} {:?} bar {} time {} price {} radius {radius} {color:?} filled {filled}",
                    drawing.area, at.bar, at.time, at.price
                ),
                Shape::Text {
                    at,
                    text,
                    size,
                    anchor,
                    ..
                } => format!(
                    "text {key} {:?} bar {} time {} price {} {text:?} {size:?} {anchor:?}",
                    drawing.area, at.bar, at.time, at.price
                ),
                other => panic!("absorption draws circles and texts only: {other:?}"),
            }
        })
        .collect();
    let status = &objects.status;
    lines.push(format!(
        "kept {} refused {} replaced {}",
        status.kept, status.refused, status.replaced
    ));
    lines.join("\n")
}

fn golden() -> String {
    GOLDEN.replace("\r\n", "\n").trim_end().to_owned()
}

/// The circles' fills and the texts' words.
fn marks(objects: &ObjectSnapshot) -> Vec<(bool, String)> {
    let mut fills = Vec::new();
    let mut words = Vec::new();
    for drawing in objects.drawings() {
        match &drawing.shape {
            Shape::Circle { filled, .. } => fills.push(*filled),
            Shape::Text { text, .. } => words.push(text.clone()),
            _ => {}
        }
    }
    assert_eq!(fills.len(), words.len(), "one text per circle");
    fills.into_iter().zip(words).collect()
}

#[test]
fn an_absorbed_bid_draws_its_golden_under_every_arrival_order() {
    let orders: [&[bool]; 6] = [
        &[true; 8],
        &[false; 10],
        &[true, false, true, false, true, false, true, false],
        &[false, true, false, true, false, true, false, true],
        &[false, false, false, true, true, false, true, false],
        &[true, true, true, false, false, false, false, true],
    ];
    for order in orders {
        for ask_first in [false, true] {
            let book = book_worker();
            let mut chart = Chart::open(BookJoin::Ask, &[("absorption.js", absorption())]);
            let close = IndicatorCommand::BarClosed(footprint_bar(&bar_prints()));
            if ask_first {
                chart.worker.send(close);
                for ask in chart.worker.take_book_asks() {
                    book.send(BookCommand::BarBook(ask));
                }
                interleave(order)
                    .into_iter()
                    .for_each(|event| book.send(event));
            } else {
                interleave(order)
                    .into_iter()
                    .for_each(|event| book.send(event));
                chart.worker.send(close);
            }
            chart.settle(Some(&book));
            assert_eq!(
                describe(chart.objects()),
                golden(),
                "{order:?}, ask first: {ask_first}"
            );
        }
    }
}

#[test]
fn the_same_trades_on_a_feed_with_no_book_draw_only_hollow_marks() {
    let mut chart = Chart::open(
        BookJoin::NoBook,
        &[("absorption.js", absorption()), ("probe.js", PROBE)],
    );
    chart
        .worker
        .send(IndicatorCommand::BarClosed(footprint_bar(&bar_prints())));
    chart.settle(None);
    assert_eq!(chart.states(), [NONE]);
    assert_eq!(
        marks(chart.objects()),
        [(false, "book not recorded".to_owned())],
        "the same mark as the golden, never full and never dropped"
    );
}

#[test]
fn a_gap_inside_the_bar_reads_gap_and_draws_no_full_mark() {
    let book = book_worker();
    let mut chart = Chart::open(
        BookJoin::Ask,
        &[("absorption.js", absorption()), ("probe.js", PROBE)],
    );
    let mut events: Vec<BookCommand> = depth(Some(9)).into_iter().take(4).collect();
    events.push(BookCommand::Depth {
        event: DepthEvent::Status {
            symbol: SYMBOL.into(),
            generation: 1,
            status: DepthStatus::Disconnected {
                error_class: "test_disconnect",
            },
        },
        received_at_ms: 1_300,
    });
    events.push(snapshot(2, 1_600, Some(9)));
    events.push(update(2, 21, 2_300, vec![], vec![level(110, 1)]));
    events.push(update(2, 22, 2_600, vec![], vec![level(110, 2)]));
    events.extend(prints());
    events.into_iter().for_each(|event| book.send(event));
    chart
        .worker
        .send(IndicatorCommand::BarClosed(footprint_bar(&bar_prints())));
    chart.settle(Some(&book));
    assert_eq!(chart.states(), [GAP]);
    assert_eq!(
        marks(chart.objects()),
        [(false, "book not recorded".to_owned())]
    );
}

#[test]
fn the_recorded_book_decides_each_mark() {
    let half = Decimal::new(5, 1);
    // (case, bid 100 at the open, at the close, ladder row, state, marks)
    let cases = [
        (
            "the depth gave way: 4 of 10",
            Some(10),
            Some(4),
            Decimal::ONE,
            OBSERVED,
            vec![],
        ),
        (
            "no depth at the open",
            None,
            None,
            Decimal::ONE,
            HELD,
            vec![],
        ),
        (
            "a half-point row splits the book's one-point bucket",
            Some(10),
            Some(9),
            half,
            OBSERVED,
            vec![(false, "depth unknown at this level".to_owned())],
        ),
    ];
    for (name, open, close, row, state, expected) in cases {
        let book = book_worker_with(open);
        let mut chart = Chart::open(
            BookJoin::Ask,
            &[("absorption.js", absorption()), ("probe.js", PROBE)],
        );
        depth(close).into_iter().for_each(|event| book.send(event));
        prints().into_iter().for_each(|event| book.send(event));
        chart
            .worker
            .send(IndicatorCommand::BarClosed(footprint_bar_on(
                row,
                &bar_prints(),
            )));
        chart.settle(Some(&book));
        assert_eq!(chart.states(), [state], "{name}");
        assert_eq!(marks(chart.objects()), expected, "{name}");
    }
}

/// Buyers lift ask 101 or sellers hit bid 100 for 14 at 1,000, while price
/// reaches `extreme` on the far side of the level.
fn one_sided(side: Side, extreme: i64) -> Vec<Trade> {
    let (level, other) = match side {
        Side::Sell => (100, 101),
        Side::Buy => (101, 100),
    };
    vec![
        trade(1, 1_000, level, 14, side),
        trade(2, 1_100, extreme, 1, side),
        trade(3, 1_200, other, 1, side.opposite()),
    ]
}

#[test]
fn a_level_holds_only_with_at_most_two_rows_of_progress_past_it() {
    let cases = [
        (
            "bid, low two rows under",
            Side::Sell,
            98,
            Some("abs:1000:bid:100"),
        ),
        ("bid, low three rows under", Side::Sell, 97, None),
        (
            "ask, high two rows over",
            Side::Buy,
            103,
            Some("abs:1000:ask:101"),
        ),
        ("ask, high three rows over", Side::Buy, 104, None),
    ];
    for (name, side, extreme, expected) in cases {
        let mut chart = Chart::open(BookJoin::NoBook, &[("absorption.js", absorption())]);
        chart
            .worker
            .send(IndicatorCommand::BarClosed(footprint_bar(&one_sided(
                side, extreme,
            ))));
        chart.settle(None);
        let circles: Vec<&str> = (chart.objects().drawings())
            .filter(|drawing| matches!(drawing.shape, Shape::Circle { .. }))
            .map(|drawing| drawing.key.as_str())
            .collect();
        assert_eq!(circles, Vec::from_iter(expected), "{name}");
    }
}

#[test]
fn a_saved_input_out_of_its_range_reads_as_the_nearest_bound() {
    let bar = IndicatorBar::from(&footprint_bar(&bar_prints()));
    let mut indicator = JsIndicator::load(crate::scripts::script_runtime(), absorption())
        .expect("absorption.js loads")
        .with_inputs(vec![
            InputValue::Float(-5.0),
            InputValue::Int(2),
            InputValue::Float(0.5),
        ]);
    golden::run_indicator(&mut indicator, &[bar]).expect("the script runs");
    let objects = indicator
        .objects()
        .expect("a script keeps drawings")
        .snapshot();
    let circles: Vec<&str> = (objects.drawings())
        .filter(|drawing| matches!(drawing.shape, Shape::Circle { .. }))
        .map(|drawing| drawing.key.as_str())
        .collect();
    // A factor of 1, not -5: only the rows with at least the median row of 2.
    assert_eq!(circles, ["abs:1000:bid:100", "abs:1000:ask:101"]);
}

/// Measures every text 6 points a character, 10 high.
struct FixedWidth;

impl TextMeasure for FixedWidth {
    fn measure(&self, text: &str, _font: FontRole, _size: f32) -> [f32; 2] {
        [text.chars().count() as f32 * 6.0, 10.0]
    }
}

#[test]
fn past_the_drawing_limit_refusals_are_counted_and_the_chart_wears_the_badge() {
    let extra = 20;
    let bars: Vec<FootprintBar> = (0..(MAX_DRAWINGS_PER_KIND + extra) as i64)
        .map(|n| {
            let at = 10_000 + n * 1_000;
            let id = n as u64 * 3;
            footprint_bar(&[
                trade(id, at, 100, 9, Side::Sell),
                trade(id + 1, at + 100, 101, 1, Side::Buy),
                trade(id + 2, at + 200, 102, 1, Side::Buy),
            ])
        })
        .collect();
    let rows = bars.len();
    let mut chart = Chart::open(BookJoin::NoBook, &[("absorption.js", absorption())]);
    chart.worker.send(IndicatorCommand::Backfilled(bars));
    chart.settle(None);
    let status = &chart.objects().status;
    let refused = 2 * extra as u64;
    assert_eq!(
        (status.kept, status.refused),
        (2 * MAX_DRAWINGS_PER_KIND, refused),
        "a circle and a text refused for each bar past the limit"
    );
    let viewport = Viewport::default();
    let x = PlotX {
        viewport: &viewport,
        right: 400.0,
        total: rows + 1,
    };
    let y_of = |price: f64| 200.0 - price as f32;
    let frame = ObjectFrame {
        x: &x,
        y_of: &y_of,
        rows: (0, rows),
        area: FlowRect {
            left: 0.0,
            top: 0.0,
            right: 400.0,
            bottom: 200.0,
        },
        measure: &FixedWidth,
    };
    let badges: Vec<String> = objects_scene(chart.views.all(), &frame)
        .into_iter()
        .filter_map(|prim| match prim {
            ScenePrim::Text(run) if run.text.contains("refused") => Some(run.text),
            _ => None,
        })
        .collect();
    assert_eq!(badges, [format!("Absorption: {refused} drawings refused")]);
}
