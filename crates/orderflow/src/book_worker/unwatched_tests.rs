//! A pane nobody looks at: its worker stores the book and builds a picture
//! only rarely, paced by what a pass costs, and the first request after
//! that gets the picture a watched pane has.

use super::*;
use quantick_backpressure::progress::test_support::TEST_QUEUE;
use quantick_backpressure::worker::test_threads::{TestThreads, monotonic};
use quantick_engine::Bar;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

/// The time the workers of this file are told, moved only by [`pass`].
static TOLD_MS: AtomicU64 = AtomicU64::new(0);

fn told() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(TestThreads::now) + Duration::from_millis(TOLD_MS.load(Ordering::SeqCst))
}

fn pass(ms: u64) {
    TOLD_MS.fetch_add(ms, Ordering::SeqCst);
}

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

/// One forming bar from `999` on, drawn at slot `first_bar_index`.
fn request(first_bar_index: usize, now_ms: i64) -> Box<SideRequests> {
    let bar = Bar {
        open_time: 999,
        close_time: now_ms,
        open: Decimal::from(100),
        high: Decimal::from(100),
        low: Decimal::from(100),
        close: Decimal::from(100),
        buy_volume: Decimal::ZERO,
        sell_volume: Decimal::ZERO,
        trade_count: 0,
    };
    Box::new(
        ProjectionRequest {
            timeline_revision: 1,
            first_bar_index,
            zoom_slots: 0,
            closed: Vec::new(),
            partial: Some(bar),
            lane: false,
            on_newest_bar: true,
            lane_reference_ms: None,
            lane_now_ms: None,
            lane_end_cap_ms: None,
            price_range: (98.0, 102.0),
            dot_zoom: None,
        }
        .into(),
    )
}

/// A worker on its own thread, told [`told`]'s time.
struct Pane {
    commands: ObservedSender<BookCommand>,
    shared: Arc<Mutex<BookPublication>>,
    thread: std::thread::JoinHandle<()>,
}

impl Pane {
    fn open() -> Self {
        let progress = monotonic();
        let (tx, rx) = sync_channel(TEST_QUEUE);
        let shared = Arc::new(Mutex::new(BookPublication::initial()));
        let (mailbox, observed) = (Arc::clone(&shared), progress.consumer());
        let commands = progress.bind(tx);
        let engine = BookEngine::new("BTCUSDT".to_owned());
        let thread = std::thread::spawn(move || run(engine, &rx, &mailbox, observed, told));
        let pane = Self {
            commands,
            shared,
            thread,
        };
        pane.send(BookCommand::SetEnabled {
            enabled: true,
            generation_floor: 10,
        });
        pane.send(BookCommand::Depth {
            event: DepthEvent::Snapshot {
                symbol: "BTCUSDT".into(),
                generation: 10,
                observed_at_ms: 1_000,
                effective_at_ms: 999,
                price_step: Some(Decimal::ONE),
                snapshot: BookSnapshot::new(
                    10,
                    vec![level(99, 5)],
                    vec![level(101, 6)],
                    BookCoverage::Limited { levels_per_side: 1 },
                ),
            },
            received_at_ms: 1_000,
        });
        pane
    }

    fn send(&self, command: BookCommand) {
        assert!(self.commands.send(command).is_ok(), "the worker is gone");
    }

    /// The first publication `done` accepts.
    fn wait(&self, done: impl Fn(&BookPublished) -> bool) -> BookPublished {
        let give_up = TestThreads::now() + Duration::from_secs(30);
        while TestThreads::now() < give_up {
            let published = recovered(&self.shared).book.clone();
            if done(&published) {
                return published;
            }
            std::thread::yield_now();
        }
        panic!("the worker never published what the test waits for");
    }

    /// The book's `n`th change, a step of the told clock after the one
    /// before, applied. `looked_at` asks for the picture with it and waits
    /// for that frame, as a painted pane has it.
    fn change(&self, n: u64, looked_at: bool) -> BookPublished {
        pass(STEP_MS);
        if looked_at {
            self.send(BookCommand::Project(request(0, at_ms(n))));
        }
        let size = if n.is_multiple_of(2) { 5 } else { 9 };
        self.send(BookCommand::Depth {
            event: DepthEvent::Update {
                symbol: "BTCUSDT".into(),
                generation: 10,
                event_time_ms: at_ms(n),
                delta: BookDelta::new(10 + n, 10 + n, vec![level(99, size)], vec![]),
            },
            received_at_ms: at_ms(n),
        });
        if looked_at {
            let (ack, flushed) = std::sync::mpsc::channel();
            self.send(BookCommand::Flush(ack));
            flushed.recv().expect("the worker answers a flush");
        }
        self.wait(|published| published.health.depth_updates == n)
    }

    /// The pane shown at another place of the chart, by a request alone: its
    /// first picture there.
    fn shown_at(&self, n: u64) -> BookPublished {
        pass(20);
        self.send(BookCommand::Project(request(7, at_ms(n))));
        self.wait(|published| {
            (published.frame.as_ref()).is_some_and(|frame| frame.first_bar_index == 7)
        })
    }

    fn close(self) {
        drop(self.commands);
        self.thread
            .join()
            .expect("the worker ended without a panic");
    }
}

fn builds(published: &BookPublished) -> u64 {
    let record = &published.rebuilds;
    record.settled.values().sum::<u64>() + record.live.values().sum::<u64>()
}

fn cells(published: &BookPublished) -> Vec<(u64, u64, Decimal, Decimal)> {
    let frame = published.frame.as_ref().expect("a picture was built");
    let mut cells: Vec<_> = (frame.projection.cells.iter())
        .map(|cell| {
            let (x0, x1) = (cell.x0.to_bits(), cell.x1.to_bits());
            (x0, x1, cell.price_bucket, cell.quantity)
        })
        .collect();
    cells.sort();
    cells
}

/// When the book's `n`th change happened.
fn at_ms(n: u64) -> i64 {
    1_000 + i64::try_from(n * STEP_MS).unwrap()
}

/// The told time between two changes of the book.
const STEP_MS: u64 = 2_000;

/// An hour of a changing book.
const HOUR: u64 = 3_600_000 / STEP_MS;

fn after(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

#[test]
fn an_unwatched_picture_waits_five_seconds_or_fifty_times_its_own_cost() {
    let start = told();
    let mut pace = RarePace::default();
    assert!(pace.due(start), "the first picture waits for nothing");

    // A cheap pass, 3 ms: the floor of five seconds decides.
    pace.built(start, after(start, 3));
    assert!(!pace.due(after(start, 5_002)));
    assert!(pace.due(after(start, 5_003)));

    // An expensive one, 130 ms: 6.5 s, a fiftieth of a core.
    pace.built(start, after(start, 130));
    assert!(!pace.due(after(start, 130 + 6_499)));
    assert!(pace.due(after(start, 130 + 6_500)));

    // A pass that grows spaces itself out with it: 2 s, then 20 s.
    pace.built(start, after(start, 2_000));
    assert!(!pace.due(after(start, 2_000 + 99_999)));
    assert!(pace.due(after(start, 2_000 + 100_000)));
    pace.built(start, after(start, 20_000));
    assert!(!pace.due(after(start, 20_000 + 999_999)));
    assert!(pace.due(after(start, 20_000 + 1_000_000)));
}

#[test]
fn a_pane_nobody_looks_at_builds_rarely_and_is_right_at_the_first_request_after() {
    // Looked at for ten changes, then hidden for an hour.
    let hidden = Pane::open();
    let mut last = hidden.change(1, true);
    for n in 2..=10 {
        last = hidden.change(n, true);
    }
    let at_hide = builds(&last);
    assert!(at_hide > 0, "a pane that is looked at builds its picture");
    for n in 11..=10 + HOUR {
        last = hidden.change(n, false);
    }
    // A pass costs nothing on this clock, so the five seconds decide: one
    // picture for every third change, each of both halves.
    let hidden_builds = builds(&last) - at_hide;
    assert!(
        hidden_builds <= 2 * 3_600 / 5,
        "a hidden pane built a picture for every change: {hidden_builds}"
    );
    assert!(hidden_builds > 0, "a hidden pane keeps a recent picture");
    // The book itself went on.
    assert_eq!(last.health.depth_updates, 10 + HOUR);
    assert_eq!(last.ladder.as_ref().unwrap().bids, vec![level(99, 5)]);
    // The hour's last change got a rare picture; the request that follows
    // 20 ms later does not wait for the next rare one.
    let shown = hidden.shown_at(10 + HOUR);
    hidden.close();

    // The same hour on a pane that was looked at all along.
    let watched = Pane::open();
    for n in 1..=10 + HOUR {
        watched.change(n, true);
    }
    let reference = watched.shown_at(10 + HOUR);
    watched.close();

    assert!(!cells(&shown).is_empty(), "the book is drawn");
    assert_eq!(cells(&shown), cells(&reference));
}
