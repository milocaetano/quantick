//! What a full two hours of the busiest crypto book measured
//! ([`BusyBook`]) costs the worker, beside half an hour of it: the frames of
//! a chart at rest, of a pan into the past and of a zoom out. Manual, in
//! release.
//!
//! ```sh
//! cargo test --release -p quantick-orderflow two_hours -- --ignored --nocapture
//! ```
use super::*;
use crate::book_worker::test_support::{native_tape_config, native_tape_request};
use crate::history::fixtures::BusyBook;
use quantick_engine::{Side, Trade};
use quantick_orderbook::DepthEvent;
use std::hint::black_box;
use std::time::Duration;

const BAR_MS: i64 = 60_000;
/// Bars a screen holds in these requests.
const SCREEN: usize = 40;

struct Busy {
    book: BusyBook,
    engine: BookEngine,
    bars: Vec<Bar>,
    now_ms: i64,
    epoch: Instant,
}

impl Busy {
    fn recorded(minutes: i64) -> Self {
        let (book, snapshot) = BusyBook::open();
        let mut engine = BookEngine::new("BTCUSDT");
        engine.set_enabled(true, 1);
        let mut config = native_tape_config(false, 60_000);
        config.show_depth = true;
        config.price_grouping = Decimal::new(5, 1);
        engine.apply_visual_config(config);
        engine.handle_depth_event(DepthEvent::Snapshot {
            symbol: "BTCUSDT".to_owned(),
            generation: 1,
            observed_at_ms: 0,
            effective_at_ms: 0,
            price_step: None,
            snapshot,
        });
        let mut busy = Self {
            book,
            engine,
            bars: Vec::new(),
            now_ms: 0,
            epoch: Instant::now(),
        };
        while busy.now_ms < minutes * 60_000 {
            busy.update();
        }
        busy
    }

    /// One depth update and two prints.
    fn update(&mut self) {
        self.now_ms += BusyBook::UPDATE_MS;
        let delta = self.book.update();
        let id = delta.final_update_id();
        self.engine.handle_depth_event(DepthEvent::Update {
            symbol: "BTCUSDT".to_owned(),
            generation: 1,
            event_time_ms: self.now_ms,
            delta,
        });
        for side in [Side::Buy, Side::Sell] {
            let trade = Trade {
                agg_id: id * 2 + u64::from(side == Side::Sell),
                timestamp_ms: self.now_ms,
                price: Decimal::from(BusyBook::TOUCH),
                quantity: Decimal::new(i64::try_from(id % 900).unwrap() + 1, 3),
                side,
            };
            self.engine.record_trade(&trade);
            match self.bars.last_mut() {
                Some(bar) if trade.timestamp_ms - bar.open_time < BAR_MS => bar.extend(&trade),
                _ => self.bars.push(Bar::opened_by(&trade)),
            }
        }
    }

    fn request(&self, from: usize, to: usize) -> ProjectionRequest {
        let mut closed = self.bars[from..to].to_vec();
        let partial = (to == self.bars.len()).then(|| closed.pop()).flatten();
        let touch = BusyBook::TOUCH as f64;
        native_tape_request(
            (from, self.bars.len() as u64),
            (closed, partial),
            (self.now_ms, BAR_MS),
            (touch - 60.0, touch + 60.0),
        )
    }

    /// Mean and worst milliseconds of one projection over `asks`, a frame
    /// each; `live` records an update before every one.
    fn frames(&mut self, name: &str, live: bool, asks: impl Iterator<Item = (usize, usize)>) {
        let mut cadence = crate::book_worker::SettledCadence::default();
        let mut laps = Vec::new();
        for (frame, (from, to)) in asks.enumerate() {
            if live {
                self.update();
            }
            let ask = self.request(from.min(self.bars.len() - 2), to.min(self.bars.len()));
            let at = u64::try_from(self.now_ms).unwrap() + 16 * frame as u64;
            let clock = self.epoch + Duration::from_millis(at);
            let started = Instant::now();
            black_box(cadence.project(&mut self.engine, &ask, clock, Instant::now));
            laps.push(started.elapsed().as_secs_f64() * 1_000.0);
        }
        laps.sort_by(f64::total_cmp);
        println!(
            "  {name}: mean {:.2} ms, median {:.2}, worst {:.2} ({} frames)",
            laps.iter().sum::<f64>() / laps.len() as f64,
            laps[laps.len() / 2],
            laps[laps.len() - 1],
            laps.len(),
        );
    }
}

#[test]
#[ignore = "manual measurement; run in release with no concurrent compilation"]
fn two_hours_projection_cost() {
    for minutes in [20, 130] {
        let started = Instant::now();
        let mut busy = Busy::recorded(minutes);
        let health = busy.engine.health();
        println!(
            "{minutes} min: {} runs, {} evicted, {:.1} MB, recorded in {:.1} s",
            health.archived_runs,
            health.runs_evicted,
            health.history_bytes as f64 / 1e6,
            started.elapsed().as_secs_f64(),
        );
        let started = Instant::now();
        for _ in 0..600 {
            busy.update();
        }
        println!(
            "  record: {:.3} ms an update",
            started.elapsed().as_secs_f64() / 0.6
        );
        let newest = busy.bars.len();
        let screen = SCREEN.min(newest - 2);
        busy.frames(
            "at rest",
            true,
            (0..300).map(|_| (newest - screen, usize::MAX)),
        );
        busy.frames(
            "pan",
            false,
            (0..newest - screen).map(|back| {
                let to = newest - 1 - back;
                (to.saturating_sub(screen), to.max(2))
            }),
        );
        busy.frames("whole history", true, (0..30).map(|_| (0, usize::MAX)));
    }
}
