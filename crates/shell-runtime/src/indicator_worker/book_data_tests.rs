//! `data: ["book"]` on the real engine: a script reads the bar's book facts,
//! `book.sizeAt` answers `null` outside the levels kept, and a forming bar
//! reads `pending`. `data: ["events"]` lists a full bar's events within the
//! script's own heap and work budget.

use std::sync::Arc;
use std::time::{Duration, Instant};

use quantick_chart::indicator_session::{
    IndicatorCommand, IndicatorEvent, IndicatorSource, IndicatorWorker, SlotId,
};

use quantick_engine::Side;
use quantick_engine::test_support::flat_bar;
use quantick_indicators::javascript::JsIndicator;
use quantick_indicators::script_flow::{
    BarPrints, Book, BookDrop, BookEvent, BookEventKind, BookEvents, BookGap, BookLevel,
    BookSnapshot, BookState, DropEvidence, EventsMissing, Footprint, FootprintRows, GapReason,
    MAX_FOOTPRINT_ROWS, MAX_PRINTS, Prints, ScriptBook,
};
use quantick_indicators::{FootprintBar, IndicatorBar, IndicatorHost, PlotId, golden};
use quantick_orderflow::bar_book::{MAX_BAR_DROPS, MAX_BAR_LEVELS};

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
        events: Err(EventsMissing::PrintsOff),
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
pub(super) fn full_bar() -> ScriptBook {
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
        events: Ok(Arc::new(BookEvents {
            truncated: true,
            bucket: 0.5,
            precision: 0.1,
            list,
        })),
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

/// The states a script that names only `book` reads when it is reloaded over
/// 80 busy bars, beside `other`.
fn states_after_a_reload(other: Option<&str>) -> Vec<f64> {
    let load = |source| {
        Box::new(JsIndicator::load(crate::scripts::script_runtime(), source).expect("loads"))
    };
    let mut host = IndicatorHost::new();
    let id = host.add(load(SCRIPT));
    if let Some(other) = other {
        host.add(load(other));
    }
    for at in 0..80 {
        let mut bar = FootprintBar::from(flat_bar(at * 1_000, at * 1_000 + 999));
        bar.flow.book = Book::Given(Arc::new(full_bar()));
        host.push_closed_bar(&bar);
    }
    assert!(host.replace(id, load(SCRIPT)));
    assert!(host.error(id).is_none(), "{:?}", host.error(id));
    let plots = host.plots(id).expect("hosted");
    (0..80).map(|at| plots.value(PlotId::new(0), at)).collect()
}

#[test]
fn a_script_reads_its_older_books_after_a_reload_whatever_its_neighbour_names() {
    let alone = states_after_a_reload(None);
    assert_eq!(alone, [0.0; 80], "every bar observed");
    assert_eq!(states_after_a_reload(Some(EVENTS)), alone);
}

/// A bar with every kind of data at its cap.
fn bar_full_of_everything(open_ms: i64) -> FootprintBar {
    let mut bar = FootprintBar::from(flat_bar(open_ms, open_ms + 999));
    let numbers = |many: usize| (0..many).map(|n| 60_123.25 + n as f64).collect::<Vec<_>>();
    let (rows, prints) = (MAX_FOOTPRINT_ROWS, MAX_PRINTS);
    bar.flow.footprint = Footprint::Rows(Arc::new(FootprintRows {
        price: numbers(rows),
        buy: numbers(rows),
        sell: numbers(rows),
        trades: numbers(rows),
        row: 0.5,
        aggregated: true,
    }));
    bar.flow.prints = Prints::Given(Arc::new(BarPrints {
        time: numbers(prints),
        price: numbers(prints),
        size: numbers(prints),
        side: vec![Side::Sell; prints],
        total: 9_000,
    }));
    let level = |n: usize| BookLevel {
        price: 60_123.25 + n as f64,
        size: 12.375,
    };
    let side = || (0..MAX_BAR_LEVELS).map(level).collect();
    let levels = BookSnapshot {
        bids: side(),
        asks: side(),
        ..levels(&[])
    };
    let book = full_bar();
    let drop = book.drops.as_ref().expect("observed")[0].clone();
    bar.flow.book = Book::Given(Arc::new(ScriptBook {
        open: Some(levels.clone()),
        close: Some(levels),
        drops: Some(vec![drop; MAX_BAR_DROPS]),
        ..book
    }));
    bar
}

#[test]
fn a_bar_full_of_every_kind_of_data_fits_one_scripts_budget_and_heap() {
    let source = EVENTS.replace(r#"["events"]"#, r#"["footprint", "prints", "events"]"#)
        + r#"
const sum = (values) => values.reduce((total, value) => total + value, 0);
plot(sum(footprint?.trades ?? []) > 0 ? footprint.price.length : 0, "rows");
plot(sum(prints?.size ?? []) > 0 ? prints.time.length : 0, "prints");
plot((book.drops?.length ?? 0) + (book.open?.bids.length ?? 0), "drops and levels");
"#;
    let mut host = IndicatorHost::new();
    let source = JsIndicator::load(crate::scripts::script_runtime(), &source).expect("loads");
    let id = host.add(Box::new(source));
    for open_ms in [1_000, 2_000, 3_000] {
        host.push_closed_bar(&bar_full_of_everything(open_ms));
        host.set_partial(Some(&bar_full_of_everything(open_ms + 1_000)));
        assert!(host.error(id).is_none(), "{:?}", host.error(id));
        let frame = host.preview(id).expect("a forming bar is previewed");
        assert_eq!(frame.values[0], 4_096.0);
        assert_eq!(frame.values[5..], [512.0, 2_048.0, 544.0]);
    }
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
        events: Ok(Arc::new(BookEvents {
            truncated: false,
            bucket: 1.0,
            precision: 0.1,
            list: vec![
                event(1_500, 100.5, true, trade),
                event(1_500, 100.0, true, depth(true, Some(0.0))),
                event(1_600, 101.0, false, depth(false, None)),
            ],
        })),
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
            let began = Instant::now();
            run();
            began.elapsed().as_secs_f64() * 1_000.0
        })
        .collect();
    took.sort_by(f64::total_cmp);
    took[times / 2]
}

/// `events` read and left alone: what bringing the list to the script costs.
const UNWALKED: &str = r#"indicator("events unwalked", { data: ["events"] });
plot(book.events === null ? -1 : book.events.list.length, "events");
"#;

#[test]
#[ignore = "measurement; run by name with --release --nocapture"]
fn measure_a_preview_of_a_full_bar() {
    let probes = [
        ("walked", EVENTS),
        ("unwalked", UNWALKED),
        ("book alone", SCRIPT),
    ];
    for (name, source) in probes {
        let mut host = IndicatorHost::new();
        let source = JsIndicator::load(crate::scripts::script_runtime(), source).expect("loads");
        let id = host.add(Box::new(source));
        let mut bar = FootprintBar::from(flat_bar(1_000, 1_999));
        bar.flow.book = Book::Given(Arc::new(full_bar()));
        let one = median_ms(200, || host.set_partial(Some(&bar)));
        assert!(host.error(id).is_none(), "{:?}", host.error(id));
        eprintln!("{name}: one preview {one:.2} ms");
    }
}

/// A pane's worker with an EMA and, beside it, `script`, warm on 60 bars.
struct Pane {
    worker: IndicatorWorker,
    ema: SlotId,
    book: Book,
}

impl Pane {
    fn new(script: Option<&str>) -> Self {
        let (worker, ema) = (super::spawn(), SlotId(1));
        let source = IndicatorSource::Native {
            id: "native.ema".to_owned(),
            values: Vec::new(),
        };
        worker.send(IndicatorCommand::Add { slot: ema, source });
        if let Some(text) = script {
            let source = IndicatorSource::Script {
                name: "events.js".to_owned(),
                text: text.to_owned(),
            };
            let slot = SlotId(2);
            worker.send(IndicatorCommand::Add { slot, source });
        }
        let mut pane = Self {
            worker,
            ema,
            book: Book::NotGiven,
        };
        let warm = (0..60).map(|n| pane.bar(n, 0)).collect();
        pane.worker.send(IndicatorCommand::Backfilled(warm));
        pane.worker.flush();
        pane.worker.drain_events();
        pane.book = Book::Given(Arc::new(full_bar()));
        pane
    }

    /// Bar `n`, closing at 100 + `update`.
    fn bar(&self, n: i64, update: i64) -> FootprintBar {
        let mut bar = FootprintBar::from(flat_bar(n * 1_000, n * 1_000 + 999));
        bar.bar.close = rust_decimal::Decimal::from(100 + update);
        bar.flow.book = self.book.clone();
        bar.flow.gap = Some(false);
        bar
    }

    fn preview(&self, n: i64, update: i64) {
        let partial = Some(self.bar(n, update));
        (self.worker).send(IndicatorCommand::PartialUpdated { partial });
    }

    /// Each EMA preview that has come: its value.
    fn previews(&self) -> Vec<f64> {
        (self.worker.drain_events().into_iter())
            .filter_map(|event| match event {
                IndicatorEvent::Preview {
                    slot,
                    frame: Some(frame),
                } if slot == self.ema => Some(frame.values[0]),
                IndicatorEvent::Error { slot, error } => panic!("{slot:?}: {error:?}"),
                _ => None,
            })
            .collect()
    }

    /// Until an event of the EMA that `wanted` picks comes, in milliseconds.
    fn wait(&self, began: Instant, wanted: impl Fn(&IndicatorEvent) -> bool) -> f64 {
        loop {
            if self.worker.drain_events().iter().any(&wanted) {
                return began.elapsed().as_secs_f64() * 1_000.0;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    }

    /// How long each of `updates` forming bars sent `every` waited until the
    /// EMA showed it or a newer one.
    fn lag(&self, updates: i64, every: Duration) -> Vec<f64> {
        let shown = |update: i64| {
            self.preview(60, update);
            self.worker.flush();
            *self.previews().last().expect("previewed")
        };
        let (zero, step) = (shown(0), shown(1) - shown(0));
        self.previews();
        let began = Instant::now();
        let (mut sent, mut lags) = (Vec::new(), Vec::new());
        while lags.len() < updates as usize {
            if (sent.len() as i64) < updates && began.elapsed() >= every * sent.len() as u32 {
                self.preview(60, sent.len() as i64 + 1);
                sent.push(Instant::now());
            }
            for value in self.previews() {
                let update = ((value - zero) / step).round() as usize;
                while lags.len() < update {
                    lags.push(sent[lags.len()].elapsed().as_secs_f64() * 1_000.0);
                }
            }
            if sent.len() as i64 == updates || every > Duration::ZERO {
                std::thread::sleep(Duration::from_micros(100));
            }
        }
        lags
    }
}

fn spread(mut took: Vec<f64>) -> String {
    took.sort_by(f64::total_cmp);
    let (median, worst) = (took[took.len() / 2], took[took.len() - 1]);
    format!("{median:.1} ms median, {worst:.1} worst")
}

#[test]
#[ignore = "measurement; run by name with --release --nocapture"]
fn measure_how_long_an_ema_waits_beside_a_script_that_reads_events() {
    let scripts = [("alone", None), ("beside events", Some(EVENTS))];
    for (name, script) in scripts {
        let pane = Pane::new(script);
        let frames = pane.lag(300, Duration::from_micros(16_667));
        eprintln!("EMA {name}, one update a frame: {}", spread(frames));
        let bursts = (0..20).map(|_| pane.lag(64, Duration::ZERO)[63]).collect();
        eprintln!("EMA {name}, newest of a burst of 64: {}", spread(bursts));

        let (mut closes, mut firsts) = (Vec::new(), Vec::new());
        for n in 60..90 {
            let began = Instant::now();
            pane.worker
                .send(IndicatorCommand::BarClosed(pane.bar(n, 0)));
            pane.preview(n + 1, 0);
            closes.push(pane.wait(
                began,
                |event| matches!(event, IndicatorEvent::Appended { slot, .. } if *slot == pane.ema),
            ));
            pane.worker.flush();
            pane.worker.drain_events();
            let began = Instant::now();
            pane.preview(n + 1, 1);
            firsts.push(pane.wait(
                began,
                |event| matches!(event, IndicatorEvent::Preview { slot, .. } if *slot == pane.ema),
            ));
        }
        eprintln!(
            "EMA {name}, a closed full bar and the next bar's first: {}",
            spread(closes)
        );
        eprintln!("EMA {name}, the update after: {}", spread(firsts));

        for bars in [36, 122, 300] {
            let took = (0..5).map(|_| {
                let history = (0..bars).map(|n| pane.bar(n, 0)).collect();
                let began = Instant::now();
                pane.worker.send(IndicatorCommand::Rebuild(history, None));
                pane.wait(began, |event| {
                    matches!(event, IndicatorEvent::Rebuilt { slot, .. } if *slot == pane.ema)
                })
            });
            let took = spread(took.collect());
            eprintln!("EMA {name}, a rebuild of {bars} full bars: {took}");
        }
    }
}
