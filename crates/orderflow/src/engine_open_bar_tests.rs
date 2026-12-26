//! The forming bar's heat added up across builds
//! (`projection::heat_blocks::growing`): what it draws equals one read of
//! the whole bar, whatever happened between builds, and a build costs what
//! arrived, not what the bar holds.
use super::settled_blocks_tests::{settled_against, settled_against_cold};
use super::settled_tiles_tests::rounded;
use super::*;
use crate::projection::{HISTORY_EVICTED, HeatBlockStats, HeatBlocks, LiveMarks, project_live};
use crate::{DisplayGrouping, SettledProjection, VolumeDots};
use quantick_orderbook::{DepthResyncReason, DepthStatus};
use std::collections::BTreeMap;

const LEVELS: i64 = 60;
const HOUR_MS: i64 = 60 * 60_000;

/// A small book beside bars of `bar_ms`.
pub(super) struct Book {
    pub(super) session: Session,
    pub(super) bar_ms: i64,
    generation: u64,
    random: Lcg,
}

impl Book {
    pub(super) fn new(bar_ms: i64, seed: u64, config: HeatmapConfig) -> Self {
        let mut session = session_with(0, config);
        session.bars.clear();
        let mut book = Self {
            session,
            bar_ms,
            generation: GENERATION,
            random: Lcg(seed),
        };
        book.reconnect();
        book
    }

    /// A gap at the newest book, then a new book 700 ms later.
    pub(super) fn reconnect(&mut self) {
        let symbol = "WINZ26".to_owned();
        self.session.engine.handle_depth_event(DepthEvent::Status {
            symbol: symbol.clone(),
            generation: self.generation,
            status: DepthStatus::Resyncing {
                reason: DepthResyncReason::SequenceGap {
                    expected_update_id: 1,
                    first_update_id: 2,
                    final_update_id: 3,
                },
            },
        });
        self.generation += 1;
        self.session.latest_ms += 700;
        let random = &mut self.random;
        let mut side = |from: i64, step: i64| -> Vec<BookLevel> {
            (0..LEVELS)
                .map(|at| level(from + at * step, 1 + random.below(200)))
                .collect()
        };
        let (bids, asks) = (side(MID, -TICK), side(MID + TICK, TICK));
        self.session
            .engine
            .handle_depth_event(DepthEvent::Snapshot {
                symbol,
                generation: self.generation,
                observed_at_ms: self.session.latest_ms,
                effective_at_ms: self.session.latest_ms,
                price_step: None,
                snapshot: BookSnapshot::new(self.session.update_id, bids, asks, BookCoverage::Full),
            });
        self.session.update_id += 1;
        self.print();
    }

    /// `after_ms` on, one to four levels change, one in four of them pulled.
    fn change(&mut self, after_ms: i64) {
        self.session.latest_ms += after_ms;
        let (mut bids, mut asks) = (BTreeMap::new(), BTreeMap::new());
        for _ in 0..=self.random.below(4) {
            let at = self.random.below(LEVELS);
            let quantity = match self.random.below(4) {
                0 => 0,
                _ => 1 + self.random.below(300),
            };
            if self.random.below(2) == 0 {
                bids.insert(MID - at * TICK, quantity);
            } else {
                asks.insert(MID + TICK + at * TICK, quantity);
            }
        }
        let levels = |side: BTreeMap<i64, i64>| -> Vec<BookLevel> {
            (side.into_iter())
                .map(|(price, quantity)| level(price, quantity))
                .collect()
        };
        self.update(0, levels(bids), levels(asks));
    }

    /// `after_ms` on, these levels change.
    pub(super) fn update(&mut self, after_ms: i64, bids: Vec<BookLevel>, asks: Vec<BookLevel>) {
        self.session.latest_ms += after_ms;
        let id = self.session.update_id;
        self.session.engine.handle_depth_event(DepthEvent::Update {
            symbol: "WINZ26".to_owned(),
            generation: self.generation,
            event_time_ms: self.session.latest_ms,
            delta: BookDelta::new(id, id, bids, asks),
        });
        self.session.update_id += 1;
    }

    fn print(&mut self) {
        self.print_at(MID, 0);
    }

    /// A print `ahead_ms` past the newest book.
    pub(super) fn print_at(&mut self, price: i64, ahead_ms: i64) {
        let trade = Trade {
            agg_id: self.session.agg_id,
            timestamp_ms: self.session.latest_ms + ahead_ms,
            price: Decimal::from(price),
            quantity: Decimal::from(1 + self.random.below(20)),
            side: Side::Buy,
        };
        self.session.agg_id += 1;
        self.session.engine.record_trade(&trade);
        match self.session.bars.last_mut() {
            Some(bar) if trade.timestamp_ms - bar.open_time < self.bar_ms => bar.extend(&trade),
            _ => self.session.bars.push(Bar::opened_by(&trade)),
        }
    }

    /// `span_ms` more of book and tape, a change every `every_ms`.
    pub(super) fn advance(&mut self, span_ms: i64, every_ms: i64) {
        let end_ms = self.session.latest_ms + span_ms;
        while self.session.latest_ms < end_ms {
            self.change(every_ms);
            self.print();
        }
        assert!(
            matches!(
                self.session.engine.history.status(),
                HistoryStatus::Synced { .. }
            ),
            "the fixture keeps the book synchronized"
        );
    }

    /// Bars `from..to`, under the tape, on rows `half_span` around `centre`.
    pub(super) fn ask(
        &self,
        (from, to): (usize, usize),
        centre: i64,
        half_span: i64,
    ) -> ProjectionRequest {
        let mut ask = request(&self.session, from, to, self.session.update_id);
        ask.lane = true;
        ask.price_range = ((centre - half_span) as f64, (centre + half_span) as f64);
        ask
    }

    fn newest(&self) -> ProjectionRequest {
        let bars = self.session.bars.len();
        self.ask((bars.saturating_sub(3), bars), MID, 100)
    }

    pub(super) fn build(&mut self, ask: &ProjectionRequest) -> SettledProjection {
        (self.session.engine.project(ask, SettledAge::Due)).expect("a frame");
        let half = self.session.engine.settled_cache.half.as_ref();
        SettledProjection::clone(&half.expect("a settled half").settled)
    }

    fn stats(&self) -> HeatBlockStats {
        self.session.engine.settled_cache.blocks.stats()
    }

    fn work(&mut self, ask: &ProjectionRequest) -> HeatBlockStats {
        let before = self.stats();
        self.build(ask);
        self.stats().since(before)
    }
}

/// The bands in the last of `bars` slots but for their colour: side, row,
/// size and place.
fn last_bar(settled: &SettledProjection, bars: usize) -> impl PartialEq + std::fmt::Debug + use<> {
    let left = (bars - 1) as f64 / bars as f64;
    let nano = |x: f64| (x * 1e9).round() as i64;
    let mut bands: Vec<_> = (settled.bands().into_iter())
        .map(|cell| (nano(cell.x0.max(left)), nano(cell.x1), cell))
        .filter(|(x0, x1, _)| x1 > x0)
        .map(|(x0, x1, cell)| (cell.price_bucket, x0, x1, cell.quantity, cell.side))
        .collect();
    bands.sort();
    bands
}

/// Levels of one row trade sizes: its total and its largest size stand, and
/// it is dated anew, the same wherever a read of it began.
#[test]
fn levels_trading_sizes_date_a_row_alike_in_every_read() {
    for (tape, cells) in [(false, None), (false, Some(10)), (true, None)] {
        let mut visual = config(false, 15_000);
        visual.display_grouping = DisplayGrouping::Multiple(5);
        visual.max_visible_cells = cells.unwrap_or(visual.max_visible_cells);
        let mut book = Book::new(40_000, 47, visual);
        let mut steps = Lcg(48);
        let mut turned = [false; 11];
        for step in 0..250 {
            let row = steps.below(11);
            let turn = &mut turned[usize::try_from(row).expect("a row")];
            *turn = !*turn;
            let (near, far) = if *turn { (500, 300) } else { (300, 500) };
            // The second and third levels above a row's edge.
            let price = MID + (row * 5 + 1) * TICK;
            let asks = vec![level(price, near), level(price + TICK, far)];
            book.update(1 + steps.below(900), Vec::new(), asks);
            book.print();
            let mut ask = book.newest();
            ask.lane = tape;
            let whole = &mut HeatBlocks::whole_open_bar();
            let (added, whole) = settled_against(&mut book.session, &ask, whole);
            assert_eq!(rounded(&added), rounded(&whole), "tape {tape}, step {step}");
        }
    }
}

/// Whether the settled half marks evicted book.
fn marks_eviction(settled: &SettledProjection) -> bool {
    (settled.gaps.iter()).any(|gap| gap.reason == HISTORY_EVICTED)
}

#[test]
fn an_open_bar_added_up_equals_one_read_of_it() {
    // The last seed opens a bar into a gap beside sealed ones.
    for seed in (1..=8_u64).chain([27]) {
        added_up_equals_one_read(seed, true, None);
    }
}

/// Without a tape a bar draws its runs: every one of them, and the strongest
/// of more than the window may draw.
#[test]
fn an_open_bar_without_a_tape_equals_one_read_of_it() {
    for seed in 1..=8 {
        added_up_equals_one_read(seed, false, None);
        added_up_equals_one_read(seed, false, Some(40));
    }
}

fn added_up_equals_one_read(seed: u64, tape: bool, max_visible_cells: Option<usize>) {
    {
        let mut config = config(false, 15_000);
        config.max_visible_cells = max_visible_cells.unwrap_or(config.max_visible_cells);
        config.show_depth = seed.is_multiple_of(2);
        if seed % 4 < 2 {
            config.display_grouping = DisplayGrouping::Native;
        }
        let mut book = Book::new(40_000, seed, config.clone());
        book.advance(100_000, 250);
        let mut steps = Lcg(seed + 100);
        let (mut centre, mut half_span, mut back) = (MID, 100, 0);
        let (mut carried, mut ahead_ms) = (0, 0);
        for step in 0..130 {
            // The book reaches the prints that ran ahead of it.
            book.change(std::mem::take(&mut ahead_ms));
            let name = match steps.below(14) {
                0..=3 => {
                    let span_ms = 100 + steps.below(4_000);
                    book.advance(span_ms, 40);
                    "new book"
                }
                4 => {
                    book.change(0);
                    "a change stamped with the instant already read"
                }
                5 => {
                    for _ in 0..30 {
                        book.change(1 + steps.below(300));
                    }
                    "a quiet tape"
                }
                6 => {
                    centre = MID + (steps.below(41) - 20) * TICK;
                    "a price move"
                }
                7 => {
                    half_span = if half_span == 100 { 250 } else { 100 };
                    "a zoom"
                }
                8 => {
                    back = if back == 0 { 2 } else { 0 };
                    "a drag"
                }
                9 => {
                    book.reconnect();
                    "a gap and a reconnect"
                }
                10 => {
                    config.display_grouping = match config.display_grouping {
                        DisplayGrouping::Native => DisplayGrouping::Multiple(5),
                        _ => DisplayGrouping::Native,
                    };
                    book.session.engine.apply_visual_config(config.clone());
                    "another grouping"
                }
                11 => {
                    book.advance(5_000 + steps.below(20_000), 200);
                    "a long pause between builds"
                }
                12 => {
                    ahead_ms = 1 + steps.below(6_000);
                    book.print_at(MID, ahead_ms);
                    "a print ahead of the book"
                }
                _ => {
                    book.advance(40_000, 400);
                    "a bar closing"
                }
            };
            let to = book.session.bars.len() - back;
            let mut ask = book.ask((to.saturating_sub(3), to), centre, half_span);
            ask.lane = tape;
            let before = book.stats();
            let (added, whole) =
                settled_against(&mut book.session, &ask, &mut HeatBlocks::whole_open_bar());
            if tape || back == 0 {
                assert_eq!(added, whole, "seed {seed}, step {step}: {name}");
            } else if max_visible_cells.is_none() {
                // A slice's last bar is a tile here, and there swept anew.
                let (added, whole) = (rounded(&added), rounded(&whole));
                assert_eq!(added, whole, "seed {seed}, step {step}: {name}");
            }
            // A bar that opened into a gap draws nothing beside sealed ones.
            assert!(
                !added.cells.is_empty() || !added.tiles.is_empty(),
                "seed {seed}, step {step}: heat"
            );
            carried += usize::from(book.stats().since(before).open_bar_reads == 0);
            let open_ms = book.session.bars.last().expect("bars").open_time;
            assert!(
                (book.session.engine.settled_cache.blocks.block(open_ms)).is_none(),
                "seed {seed}, step {step}: the part read is no block of the open bar"
            );
        }
        assert!(carried > 40, "seed {seed}: {carried} builds added up");
    }
}

/// Every standing level is drawn up to the newest book at each build,
/// however long none changed.
#[test]
fn an_open_run_ends_at_the_newest_book_of_each_build() {
    let mut book = Book::new(HOUR_MS, 19, config(false, 15_000));
    book.advance(10_000, 200);
    for pause_ms in [30, 5_000, 60_000, 700] {
        // A confirmation: the clock moves and no level does.
        book.session.latest_ms += pause_ms;
        let id = book.session.update_id;
        book.session.engine.handle_depth_event(DepthEvent::Update {
            symbol: "WINZ26".to_owned(),
            generation: book.generation,
            event_time_ms: book.session.latest_ms,
            delta: BookDelta::new(id, id, Vec::new(), Vec::new()),
        });
        book.session.update_id += 1;
        book.print();
        let ask = book.newest();
        let (added, whole) =
            settled_against(&mut book.session, &ask, &mut HeatBlocks::whole_open_bar());
        assert_eq!(added, whole, "{pause_ms} ms with no change");
    }
}

/// The runs a build reads for one more second of book, the open bar 10, 60
/// and 240 minutes old, and the runs stored in the end.
fn costs_by_age(blocks: HeatBlocks, tape: bool) -> (Vec<u64>, u64) {
    let mut book = Book::new(24 * HOUR_MS, 3, config(false, 15_000));
    book.session.engine.settled_cache.blocks = blocks;
    let mut costs = Vec::new();
    for minutes in [10, 60, 240] {
        let age_ms = book.session.latest_ms - START_MS;
        book.advance(minutes * 60_000 - age_ms, 1_000);
        let mut ask = book.newest();
        ask.lane = tape;
        book.build(&ask);
        book.advance(1_000, 100);
        let mut ask = book.newest();
        ask.lane = tape;
        let work = book.work(&ask);
        assert_eq!(work.open_bar_reads, 0, "{minutes} min: {work:?}");
        costs.push(work.runs_swept);
    }
    let stored = book.session.engine.history.archived_run_count() as u64;
    (costs, stored)
}

#[test]
fn a_build_costs_the_same_however_old_the_open_bar_is() {
    for tape in [true, false] {
        let (costs, stored) = costs_by_age(HeatBlocks::default(), tape);
        assert!(
            costs[0] > 0 && costs[2] <= costs[0] * 2 && costs[2] * 10 < stored,
            "tape {tape}, runs read at 10, 60 and 240 minutes: {costs:?} of {stored}"
        );
        let (whole, stored) = costs_by_age(HeatBlocks::whole_open_bar(), tape);
        assert!(
            whole[2] * 2 > stored && whole[2] > costs[2] * 10,
            "a bar read whole each time reads what it holds: {whole:?} of {stored}"
        );
    }
}

#[test]
fn a_return_to_the_open_bar_reads_only_what_arrived() {
    let mut book = Book::new(HOUR_MS, 5, config(false, 15_000));
    book.advance(HOUR_MS + 30 * 60_000, 1_000);
    let ask = book.newest();
    book.build(&ask);
    let away = book.ask((0, 1), MID, 100);
    book.build(&away);
    book.advance(5_000, 500);
    let ask = book.newest();
    let work = book.work(&ask);
    assert_eq!(work.open_bar_reads, 0, "{work:?}");
}

#[test]
fn what_cannot_be_added_up_is_read_whole_and_named() {
    let mut visual = config(false, 15_000);
    let mut book = Book::new(HOUR_MS, 7, visual.clone());
    book.advance(60_000, 200);
    let ask = book.newest();
    assert_eq!(book.work(&ask).open_bar_cause, Some("new_bar"));
    let bars = book.session.bars.len();
    let far = book.ask((0, bars), MID + 100_000, 100);
    assert_eq!(book.work(&far).open_bar_cause, Some("prices"));
    let ask = book.newest();
    assert_eq!(book.work(&ask).open_bar_cause, Some("prices"));
    visual.display_grouping = DisplayGrouping::Multiple(7);
    book.session.engine.apply_visual_config(visual.clone());
    let ask = book.newest();
    assert_eq!(book.work(&ask).open_bar_cause, Some("grouping"));
    book.reconnect();
    book.advance(3_000, 200);
    let ask = book.newest();
    assert_eq!(book.work(&ask).open_bar_cause, Some("history"));
    visual.show_aligned_depletion = false;
    visual.show_unattributed_reductions = false;
    book.session.engine.apply_visual_config(visual);
    let ask = book.newest();
    assert_eq!(book.work(&ask).open_bar_cause, Some("reductions"));
    let mut ask = book.newest();
    ask.lane = false;
    assert_eq!(book.work(&ask).open_bar_cause, Some("tape"));
}

/// Prints stop and the book goes on: the sums follow the book, not the tape.
#[test]
fn a_quiet_tape_costs_a_build_no_more_as_it_lasts() {
    for printed_ms in [0, 60_000] {
        let mut book = Book::new(24 * HOUR_MS, 23, config(false, 15_000));
        book.advance(printed_ms, 500);
        let mut costs = Vec::new();
        for minutes in [10, 60] {
            let to_ms = START_MS + printed_ms + minutes * 60_000;
            while book.session.latest_ms < to_ms {
                book.change(1_000);
            }
            let ask = book.newest();
            book.build(&ask);
            for _ in 0..10 {
                book.change(100);
            }
            let ask = book.newest();
            let work = book.work(&ask);
            assert_eq!(work.open_bar_reads, 0, "{minutes} min: {work:?}");
            costs.push(work.runs_swept);
        }
        assert!(
            costs[0] > 0 && costs[1] <= costs[0] * 2,
            "runs read after 10 and 60 quiet minutes: {costs:?}"
        );
    }
}

/// Two newest bars at one open are read as one, whole, at every build.
#[test]
fn a_newest_bar_sharing_its_open_is_read_whole_and_named() {
    let mut book = Book::new(HOUR_MS, 29, config(false, 15_000));
    book.advance(30_000, 200);
    let ask = book.newest();
    book.build(&ask);
    let twin = book.session.bars[0].clone();
    book.session.bars.push(twin);
    for step in 0..3 {
        book.change(200);
        let ask = book.newest();
        let before = book.stats();
        let (added, whole) =
            settled_against(&mut book.session, &ask, &mut HeatBlocks::whole_open_bar());
        assert_eq!(added, whole, "step {step}");
        let work = book.stats().since(before);
        assert_eq!(work.open_bar_cause, Some("shared_open"), "step {step}");
    }
}

/// The same book under a cap of `max_history_runs` and without one.
fn capped_and_free(bar_ms: i64, seed: u64, max_history_runs: usize) -> (Book, Book) {
    let free = config(false, 15_000);
    let capped = HeatmapConfig {
        max_history_runs,
        ..free.clone()
    };
    (
        Book::new(bar_ms, seed, capped),
        Book::new(bar_ms, seed, free),
    )
}

fn retained_from_ms(book: &Book) -> i64 {
    (book.session.engine.history.book_eviction())
        .map_or(i64::MIN, |eviction| eviction.retained_from_ms)
}

/// The live half `settled` gives `ask`.
fn live_half(book: &Book, ask: &ProjectionRequest, settled: &SettledProjection) -> LiveMarks {
    let engine = &book.session.engine;
    let timeline = engine.timeline(ask, engine.live_edge(ask));
    let dots = (ask.dot_zoom.as_ref())
        .map(|zoom| VolumeDots::resolve(zoom, &ask.closed, ask.partial.as_ref()));
    let rows = engine.settled_cache.rows.expect("price rows");
    let prices = rows.window().expect("price rows");
    project_live(&engine.history, &timeline, prices, settled, dots.as_ref())
}

/// New price rows read the open bar once: its reductions are not swept apart.
#[test]
fn a_price_move_without_a_tape_reads_the_open_bar_once() {
    let mut book = Book::new(HOUR_MS, 53, config(false, 15_000));
    book.advance(120_000, 100);
    let ask = |book: &Book, centre| ProjectionRequest {
        lane: false,
        ..book.ask((0, 1), centre, 100)
    };
    let near = ask(&book, MID);
    let opened = book.work(&near).runs_swept;
    let far = ask(&book, MID + 400);
    let moved = book.work(&far).runs_swept;
    let (open_ms, now_ms) = (book.session.bars[0].open_time, book.session.latest_ms);
    let history = &book.session.engine.history;
    let once = history.runs_intersecting(open_ms, now_ms).count() as u64;
    for read in [opened, moved] {
        assert!(
            (once / 2..once * 5 / 4).contains(&read),
            "{read} for {once}"
        );
    }
    let (settled, whole) = settled_against_cold(&mut book.session, &far);
    assert_eq!(settled.live_events, whole.live_events);
}

/// Without a tape, a view that goes back to closed bars takes the last
/// one's reductions from its block: no book between is swept, near or far.
#[test]
fn a_view_back_in_the_past_sweeps_no_book_again() {
    let mut book = Book::new(20_000, 83, config(false, 15_000));
    book.advance(400_000, 100);
    let ask = |book: &Book, to: usize| ProjectionRequest {
        lane: false,
        ..book.ask((to - 3, to), MID, 100)
    };
    let bars = book.session.bars.len();
    // Every bar is read once.
    for to in 3..=bars {
        let ask = ask(&book, to);
        book.build(&ask);
    }
    for to in [bars - 1, bars - 2, 4, bars - 6, bars, 5] {
        let ask = ask(&book, to);
        let swept = book.work(&ask).runs_swept;
        let (settled, cold) = settled_against_cold(&mut book.session, &ask);
        assert_eq!(settled.live_events, cold.live_events, "bars to {to}");
        assert_eq!(settled.live_unmatched, cold.live_unmatched, "bars to {to}");
        let few = settled.live_events.iter().count() < 50;
        assert!(to == bars || !few, "bars to {to}");
        assert!(swept < 200, "bars to {to}: {swept} runs");
    }
}

/// Beside a tape too, a drag back over bars already read sweeps none again,
/// only the two seconds after the last, which its marks read: the last bar
/// of a view ends where the next one opens, as its block does.
#[test]
fn a_drag_back_beside_a_tape_sweeps_no_bar_again() {
    let mut book = Book::new(20_000, 89, config(false, 15_000));
    book.advance(400_000, 100);
    let ask = |book: &Book, to: usize| {
        let mut ask = book.ask((to - 3, to), MID, 100);
        ask.closed[2].close_time = book.session.bars[to].open_time;
        ask
    };
    let bars = book.session.bars.len();
    let newest = book.newest();
    book.build(&newest);
    let once = book.work(&ask(&book, bars - 8)).runs_swept;
    for to in 4..bars - 1 {
        let ask = ask(&book, to);
        book.build(&ask);
    }
    for to in [bars - 2, bars - 3, 4, bars - 6, 5, 6] {
        let ask = ask(&book, to);
        let swept = book.work(&ask).runs_swept;
        let (settled, cold) = settled_against_cold(&mut book.session, &ask);
        assert_eq!(rounded(&settled), rounded(&cold), "bars to {to}");
        assert_eq!(settled.live_events, cold.live_events, "bars to {to}");
        assert!(swept < once / 5, "bars to {to}: {swept} runs of {once}");
    }
}

/// A first jump far back reads the bars it shows, and no book between them
/// and the newest.
#[test]
fn a_jump_to_bars_never_seen_reads_only_those() {
    for (tape, native) in [(false, true), (true, false), (true, true)] {
        let mut visual = config(false, 15_000);
        visual.live_lane.native_tape = native;
        let mut book = Book::new(20_000, 83, visual);
        book.advance(1_210_000, 100);
        let ask = |book: &Book, to: usize| ProjectionRequest {
            lane: tape,
            ..book.ask((to - 3, to), MID, 100)
        };
        let newest = ask(&book, book.session.bars.len());
        book.build(&newest);
        let far = ask(&book, 6);
        let swept = book.work(&far).runs_swept;
        let (settled, cold) = settled_against_cold(&mut book.session, &far);
        let name = format!("tape {tape}, native {native}");
        assert_eq!(settled.live_events, cold.live_events, "{name}");
        // Beside older bars, a tape that is not native reads up to now, once.
        let history = &book.session.engine.history;
        let bars = &book.session.bars;
        let shown = history.runs_intersecting(bars[3].open_time, bars[6].open_time);
        let once = match (tape, native) {
            (true, false) => history
                .runs_intersecting(bars[3].open_time, i64::MAX)
                .count(),
            _ => shown.count(),
        };
        assert!(
            swept < once as u64 * 7 / 4,
            "{name}: {swept} runs for {once}"
        );
    }
}

/// The open bar left on far rows hands an older slice beside the tape none
/// of its reductions: it never read theirs.
#[test]
fn an_open_bar_off_screen_hands_no_rows_it_never_read() {
    let mut book = Book::new(120_000, 5, config(false, 15_000));
    book.advance(180_000, 100);
    book.build(&book.ask((1, 2), MID + 1_000, 60));
    let older = book.ask((0, 1), MID, 100);
    let (settled, cold) = settled_against_cold(&mut book.session, &older);
    assert!(cold.live_events.iter().count() > 100);
    assert_eq!(settled.live_events, cold.live_events);
}

/// A heat profile left and taken again measures the past anew, and nothing
/// kept on the old scales is drawn.
#[test]
fn a_heat_profile_taken_again_colours_the_past_anew() {
    let visual = config(false, 15_000);
    let mut book = Book::new(20_000, 59, visual.clone());
    book.advance(90_000, 100);
    // Far larger orders move the scale.
    let grown = (0..LEVELS).map(|at| level(MID + (at + 1) * TICK, 5_000 + at));
    book.update(100, Vec::new(), grown.collect());
    book.print();
    book.advance(30_000, 100);
    let mut ask = book.newest();
    ask.lane = false;
    book.build(&ask);
    let mut other = visual.clone();
    other.heat_profile.rank_rows = !other.heat_profile.rank_rows;
    book.session.engine.apply_visual_config(other);
    book.session.engine.apply_visual_config(visual);
    let (settled, cold) = settled_against_cold(&mut book.session, &ask);
    assert_eq!(rounded(&settled), rounded(&cold));
    assert_eq!(settled.live_unmatched, cold.live_unmatched);
    assert_eq!(settled.liquidity_events, cold.liquidity_events);
}

/// Without a print to match, the live half reads only the reductions drawn
/// without one, and draws what reading every one of them does. Where a print
/// can never match, it is handed no other; where one can, only those the bar
/// has not matched yet.
#[test]
fn a_live_half_without_prints_reads_only_what_it_draws() {
    for native_tape in [true, false] {
        let mut visual = config(false, 15_000);
        visual.live_lane.native_tape = native_tape;
        let mut book = Book::new(10 * 60_000, 43, visual);
        let mut hidden = 0;
        for step in 0..60 {
            book.advance(2_000, 100);
            let mut ask = book.newest();
            ask.lane = false;
            if let Some(zoom) = &mut ask.dot_zoom {
                zoom.native_tape = native_tape;
            }
            let settled = book.build(&ask);
            let mut whole = settled.clone();
            whole.live_unmatched = whole.live_events.clone();
            assert_eq!(
                live_half(&book, &ask, &settled),
                live_half(&book, &ask, &whole),
                "native {native_tape}, step {step}"
            );
            hidden = settled.live_events.iter().count() - settled.live_unmatched.iter().count();
        }
        let name = format!("native {native_tape}: {hidden} left out");
        assert!(
            if native_tape {
                hidden == 0
            } else {
                hidden < 100
            },
            "{name}"
        );
    }
}

/// A cap that evicts inside the open bar takes nothing off what it already
/// drew: the bar equals the one of a book without the cap. Read again, it
/// holds what is left and marks the rest as evicted.
#[test]
fn an_eviction_inside_the_open_bar_keeps_its_heat() {
    for tape in [true, false] {
        let (mut capped, mut free) = capped_and_free(10 * 60_000, 11, 400);
        let mut evicted = 0;
        for step in 0..110 {
            for book in [&mut free, &mut capped] {
                book.advance(5_000, 500);
            }
            let mut ask = capped.ask((0, 1), MID, 100);
            ask.lane = tape;
            let (whole, kept) = (free.build(&ask), capped.build(&ask));
            assert_eq!(last_bar(&kept, 1), last_bar(&whole, 1), "step {step}");
            assert!(!marks_eviction(&kept), "step {step}: the bar is whole");
            let recorded = [&free, &capped].map(|book| {
                let frame = book.session.engine.last_frame.as_ref();
                frame.expect("a frame").recorded_from_ms
            });
            assert!(recorded[0].is_some());
            assert_eq!(
                recorded[0], recorded[1],
                "step {step}: a cut moves no start"
            );
            let open_ms = capped.session.bars[0].open_time;
            evicted += usize::from(retained_from_ms(&capped) > open_ms);
        }
        assert!(evicted > 20, "the cap evicted inside the bar: {evicted}");

        let mut far = capped.ask((0, 1), MID + 100_000, 100);
        far.lane = tape;
        capped.build(&far);
        let mut ask = capped.ask((0, 1), MID, 100);
        ask.lane = tape;
        let kept = capped.build(&ask);
        assert_eq!(capped.stats().open_bar_cause, Some("prices"));
        assert_ne!(
            last_bar(&kept, 1),
            last_bar(&free.build(&ask), 1),
            "read again"
        );
        assert!(marks_eviction(&kept), "the bar says its start is gone");
    }
}

/// A reduction leaves with its evicted book: the prints it was matched to are
/// gone, so one kept would turn unattributed.
#[test]
fn an_eviction_inside_the_open_bar_takes_its_reductions() {
    for (tape, native_tape) in [(true, false), (true, true), (false, false)] {
        let mut visual = config(false, 15_000);
        visual.live_lane.native_tape = native_tape;
        visual.max_history_runs = 300;
        visual.min_unattributed_reduction = 0.0;
        visual.min_unattributed_pull_share = 0.0;
        let mut book = Book::new(20_000, 41, visual);
        let (mut evicted, mut drawn) = (0, 0);
        for step in 0..150 {
            for _ in 0..8 {
                book.change(120);
                let row = book.random.below(20);
                book.print_at(MID + TICK + row * TICK, 0);
            }
            let mut ask = book.newest();
            ask.lane = tape;
            let (added, whole) =
                settled_against(&mut book.session, &ask, &mut HeatBlocks::whole_open_bar());
            assert_eq!(
                (&added.liquidity_events, &added.live_events),
                (&whole.liquidity_events, &whole.live_events),
                "tape {tape}, native {native_tape}, step {step}"
            );
            drawn += whole.liquidity_events.len();
            let first_ms = ask.closed.first().map_or(i64::MAX, |bar| bar.open_time);
            evicted += usize::from(retained_from_ms(&book) > first_ms);
        }
        assert!(
            evicted > 20 && drawn > 0,
            "{evicted} evicted, {drawn} drawn"
        );
    }
}

/// Book evicted while no build read it is a hole: the bar is read again and
/// marked, never drawn as if it were whole.
#[test]
fn book_evicted_between_builds_is_marked() {
    let (mut capped, _) = capped_and_free(HOUR_MS, 31, 60);
    capped.advance(4_000, 250);
    let ask = capped.newest();
    capped.build(&ask);
    let read_ms = capped.session.latest_ms;
    for _ in 0..120 {
        capped.change(250);
    }
    assert!(retained_from_ms(&capped) > read_ms, "the cap passed it");
    let ask = capped.newest();
    let before = capped.stats();
    let kept = capped.build(&ask);
    let work = capped.stats().since(before);
    assert_eq!(work.open_bar_cause, Some("evicted"));
    assert!(marks_eviction(&kept), "the bar says its start is gone");
}

/// Retention starting inside the bar takes nothing off it either, also when
/// the view left it and came back.
#[test]
fn a_retention_inside_the_open_bar_keeps_its_heat() {
    for tape in [true, false] {
        let retained = HeatmapConfig {
            retention_ms: 60_000,
            ..config(false, 15_000)
        };
        let mut kept = Book::new(5 * 60_000, 37, retained);
        let mut free = Book::new(5 * 60_000, 37, config(false, 15_000));
        for step in 0..130 {
            for book in [&mut free, &mut kept] {
                book.advance(5_000, 500);
            }
            let bars = kept.session.bars.len();
            if bars > 1 && step % 10 == 0 {
                let mut away = kept.ask((0, 1), MID, 100);
                away.lane = tape;
                kept.build(&away);
            }
            let mut ask = kept.ask((bars - 1, bars), MID, 100);
            ask.lane = tape;
            let (whole, drawn) = (free.build(&ask), kept.build(&ask));
            assert_eq!(last_bar(&drawn, 1), last_bar(&whole, 1), "step {step}");
        }
        assert!(kept.session.bars.len() > 2, "through bar closes");
    }
}

#[test]
fn a_bar_that_lost_its_first_book_closes_with_what_it_drew() {
    for tape in [true, false] {
        let (mut capped, mut free) = capped_and_free(60_000, 13, 60);
        let bands = |settled: &SettledProjection| -> Vec<_> {
            (settled.tiles[0].cells.iter())
                .map(|cell| (cell.side, cell.price_bucket, cell.quantity))
                .collect()
        };
        let mut closed = 0;
        for step in 0..80 {
            for book in [&mut free, &mut capped] {
                book.advance(1_000, 250);
            }
            let mut ask = capped.newest();
            ask.lane = tape;
            let (whole, kept) = (free.build(&ask), capped.build(&ask));
            assert_eq!(
                last_bar(&kept, capped.session.bars.len().min(3)),
                last_bar(&whole, capped.session.bars.len().min(3)),
                "step {step}: open bar"
            );
            let floor = retained_from_ms(&capped);
            let [first, second] = &capped.session.bars[..] else {
                continue;
            };
            if floor > first.open_time && floor < second.open_time && !kept.tiles.is_empty() {
                closed += 1;
                assert_eq!(bands(&kept), bands(&whole), "step {step}: closed bar");
            }
        }
        assert!(closed > 0, "a closed bar outlived its first book");
    }
}

/// A reduction stamped with the instant the bar opened at is handed whether
/// the view starts on that bar or before it.
#[test]
fn a_view_starting_on_the_open_bar_keeps_what_left_as_it_opened() {
    let mut visual = config(false, 15_000);
    visual.live_lane.enabled = true;
    visual.live_lane.native_tape = true;
    let mut book = Book::new(200_000, 51, visual);
    book.advance(60_000, 250);
    while book.session.bars.len() < 3 {
        // Each print falls on its change's instant, the bar's first too.
        book.update(250, vec![level(MID, 500)], Vec::new());
        book.update(250, vec![level(MID, 5)], Vec::new());
        book.print();
    }
    book.advance(100_000, 250);
    let bars = book.session.bars.len();
    let handed = [bars - 1, bars - 2].map(|from| {
        let settled = book.build(&book.ask((from, bars), MID, 100));
        assert_eq!(
            settled.live_from_ms,
            Some(book.session.bars[bars - 1].open_time)
        );
        settled.live_events.iter().cloned().collect::<Vec<_>>()
    });
    let open_ms = book.session.bars[bars - 1].open_time;
    assert!(handed[1].iter().any(|event| event.timestamp_ms == open_ms));
    assert_eq!(handed[0], handed[1]);
}

/// So is one drawn by a view of a single closed bar, beside a tape that keeps
/// no prints of its own and without a tape.
#[test]
fn a_view_of_one_closed_bar_keeps_what_left_as_it_opened() {
    for lane in [true, false] {
        let mut visual = config(false, 15_000);
        visual.show_depth = true;
        visual.live_lane.enabled = lane;
        visual.live_lane.native_tape = false;
        let mut book = Book::new(40_000, 53, visual);
        book.advance(60_000, 250);
        while book.session.bars.len() < 4 {
            // A buy takes from the ask as each bar opens.
            book.update(250, Vec::new(), vec![level(MID + TICK, 500)]);
            book.update(250, Vec::new(), vec![level(MID + TICK, 5)]);
            book.print_at(MID + TICK, 0);
        }
        book.advance(60_000, 250);
        let open_ms = book.session.bars[3].open_time;
        let left = [3, 2].map(|from| {
            let mut ask = book.ask((from, 4), MID, 100);
            ask.lane = lane;
            ask.dot_zoom.as_mut().expect("dots").native_tape = false;
            let frame = (book.session.engine.project(&ask, SettledAge::Due)).expect("a frame");
            let events = &frame.projection.liquidity_events;
            let left = events.iter().filter(|event| event.timestamp_ms == open_ms);
            left.map(|event| event.event_id).collect::<Vec<_>>()
        });
        assert!(!left[1].is_empty(), "tape {lane}");
        assert_eq!(left[0], left[1], "tape {lane}");
    }
}
