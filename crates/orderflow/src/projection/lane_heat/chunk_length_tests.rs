//! What may change the columns a tape is merged in: the trader's hand. Each
//! test is named by what must not, over random books of the seeds it prints.

use std::collections::{BTreeMap, BTreeSet};

use quantick_orderbook::{BookDelta, BookLevel};
use rust_decimal::Decimal;

use super::CHUNK_MS;
use super::tests::{grouping, timeline_over};
use crate::config::{IntensityMode, LaneWindow};
use crate::history::fixtures::{WIN_ASKS, WIN_BIDS, WIN_TOUCH, win_snapshot};
use crate::projection::lane_heat::{LaneFold, project_lane_heat_scaled};
use crate::projection::{HeatmapCell, PriceWindow};
use crate::{EffectiveGrouping, HeatmapConfig, LiquidityHistory, RestingSide};

const SEEDS: std::ops::RangeInclusive<u64> = 1..=6;
const STEP_MS: i64 = 100;
/// The rows a side holds, one side of the prices read or the other.
const ROWS: u64 = 80;
/// The bands a chunk may place: too few for every run of a busy book, and
/// more than twice as many as the rows read.
const SHARE: usize = 360;

/// A book whose rows change at random, the asks `ask_changes` for one bid.
struct Session {
    history: LiquidityHistory,
    random: u64,
    id: u64,
    at_ms: i64,
    ask_changes: u64,
}

impl Session {
    fn new(seed: u64, shares: usize, retention_ms: i64) -> Self {
        println!("seed {seed}");
        let mut history = LiquidityHistory::new(HeatmapConfig {
            enabled: true,
            price_grouping: 5.into(),
            max_visible_cells: SHARE * shares,
            retention_ms,
            ..HeatmapConfig::default()
        });
        history
            .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
            .unwrap();
        Self {
            history,
            random: seed,
            id: 1,
            at_ms: 0,
            ask_changes: 1,
        }
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.random = (self.random)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.random >> 33) % limit
    }

    /// `changes` rows change every [`STEP_MS`] until `until_ms`, one row
    /// every ten steps for none.
    fn run(&mut self, until_ms: i64, changes: u64) {
        while self.at_ms < until_ms {
            self.at_ms += STEP_MS;
            self.id += 1;
            let changes = changes + u64::from(changes == 0 && self.id.is_multiple_of(10));
            let mut sides = [BTreeMap::new(), BTreeMap::new()];
            for _ in 0..changes {
                let ask = usize::from(self.below(1 + self.ask_changes) > 0);
                let row = i64::try_from(self.below(ROWS)).unwrap();
                let price = WIN_TOUCH + if ask == 1 { 5 + 5 * row } else { -5 * row };
                let size = 100 * (1 + self.below(20));
                sides[ask].insert(price, size);
            }
            let [bids, asks] = sides.map(|side| {
                let level = |(price, size): (i64, u64)| BookLevel::new(price.into(), size.into());
                side.into_iter().map(|row| level(row).unwrap()).collect()
            });
            let delta = BookDelta::new(self.id, self.id, bids, asks);
            self.history.apply_delta(self.at_ms, &delta).unwrap();
        }
    }
}

fn prices(shift: i64) -> PriceWindow {
    let at = |offset: i64| Decimal::from(WIN_TOUCH + offset + shift);
    PriceWindow::new(at(-200), at(200)).unwrap()
}

fn read(
    session: &Session,
    fold: &mut LaneFold,
    (end_ms, span_ms): (i64, i64),
    (prices, grouping): (PriceWindow, EffectiveGrouping),
) -> Vec<HeatmapCell> {
    let timeline = timeline_over(end_ms, span_ms);
    project_lane_heat_scaled(&session.history, &timeline, prices, grouping, fold).0
}

/// What a cell shows and where, but for its place on the price axis.
type Shown = (u64, bool, Decimal, Decimal, [u64; 2], [u32; 2]);

fn shown<'a>(cells: impl IntoIterator<Item = &'a HeatmapCell>) -> BTreeSet<Shown> {
    (cells.into_iter())
        .map(|cell| {
            (
                cell.generation,
                cell.side == RestingSide::Ask,
                cell.price_bucket,
                cell.quantity,
                [cell.x0.to_bits(), cell.x1.to_bits()],
                [cell.intensity.to_bits(), cell.alpha.to_bits()],
            )
        })
        .collect()
}

/// The rows are read again once price has gone 1.25 screens, with other
/// rows, denser or emptier: what a sealed chunk showed on those it still
/// shows is the same, there and back.
#[test]
fn a_price_move_past_the_rows_read_changes_no_sealed_chunk() {
    let (end_ms, sealed_ms) = (240_000, 210_000);
    for seed in SEEDS {
        let mut session = Session::new(seed, 16, 7_200_000);
        session.ask_changes = 4;
        session.run(sealed_ms + 5_000, 4);
        let mut fold = LaneFold::default();
        let mut on = |shift: i64| {
            let ask = (prices(shift), grouping(1));
            let cells = read(&session, &mut fold, (end_ms, end_ms), ask);
            let edge = (timeline_over(end_ms, end_ms).locate_in_lane_clamped(sealed_ms)).unwrap();
            let sealed = |cell: &HeatmapCell| cell.x1 <= edge.normalized;
            shown(cells.iter().filter(|cell| sealed(cell)))
        };
        let far = 125 + 5 * i64::try_from(seed).unwrap();
        for shift in [-far, far, -200, 200] {
            let before = on(0);
            let after = on(shift);
            let both = |cells: &BTreeSet<Shown>| -> BTreeSet<Shown> {
                let (low, high) = (
                    (WIN_TOUCH - 195).max(WIN_TOUCH - 195 + shift),
                    195 + shift.min(0),
                );
                let rows = Decimal::from(low)..=Decimal::from(WIN_TOUCH + high);
                (cells.iter().filter(|cell| rows.contains(&cell.2)))
                    .copied()
                    .collect()
            };
            assert!(!both(&before).is_empty(), "seed {seed}, moved {shift}");
            assert_eq!(both(&before), both(&after), "seed {seed}, moved {shift}");
            assert_eq!(on(0), before, "seed {seed}, back from {shift}");
        }
    }
}

/// Drawn first on rows where little happened, chunks have no room for the
/// busy rows price moves to: those are drawn coarser, none is left bare, and
/// the first ones are the same once price is back.
#[test]
fn chunks_drawn_on_quiet_rows_leave_none_bare_on_busy_ones() {
    let at = (240_000, 240_000);
    // The chunks sealed; the open one is cut for the rows it is read on.
    let timeline = timeline_over(at.0, at.1);
    let x = |time_ms: i64| timeline.locate_in_lane_clamped(time_ms).unwrap().normalized;
    let sealed = |cells: &[HeatmapCell]| shown(cells.iter().filter(|cell| cell.x1 <= x(210_000)));
    for seed in SEEDS {
        let mut session = Session::new(seed, 16, 7_200_000);
        session.run(215_000, 8);
        let mut fold = LaneFold::default();
        // The book ends 400 above and below the touch: a few rows of it.
        let quiet = read(&session, &mut fold, at, (prices(590), grouping(1)));
        assert_eq!(fold.column_ms, None, "seed {seed}: inside its share");
        let mut every = LaneFold::default();
        let centre = (prices(0), grouping(1));
        let rows = |cells: &[HeatmapCell]| -> BTreeSet<(usize, Decimal, bool)> {
            (cells.iter())
                .filter(|cell| !cell.current_book)
                .map(|cell| {
                    let chunk = (1..8).filter(|&at| x(at * CHUNK_MS) <= cell.x0).count();
                    (chunk, cell.price_bucket, cell.side == RestingSide::Ask)
                })
                .collect()
        };
        let fresh = rows(&read(&session, &mut every, at, centre));
        let half = PriceWindow::new((WIN_TOUCH + 190).into(), (WIN_TOUCH + 590).into()).unwrap();
        for prices in [half, centre.0] {
            let cells = read(&session, &mut fold, at, (prices, grouping(1)));
            assert!(fold.column_ms.is_some(), "seed {seed}: says it is merged");
            if prices == centre.0 {
                assert_eq!(rows(&cells), fresh, "seed {seed}: no row is bare");
            }
        }
        let back = read(&session, &mut fold, at, (self::prices(590), grouping(1)));
        assert!(!sealed(&quiet).is_empty(), "seed {seed}");
        assert_eq!(sealed(&back), sealed(&quiet), "seed {seed}: back");
    }
}

/// Whether `now` still shows `cell` over all it covered, as one band or as
/// part of a longer one: the floor taking the wall before a run joins them.
fn still_shows(now: &BTreeSet<Shown>, cell: &HeatmapCell) -> bool {
    shown([cell])
        .into_iter()
        .all(|(generation, ask, row, quantity, x, colour)| {
            let [from, to] = x.map(f64::from_bits);
            now.iter().any(|&(g, a, r, q, x, c)| {
                let [now_from, now_to] = x.map(f64::from_bits);
                (g, a, r, q, c) == (generation, ask, row, quantity, colour)
                    && now_from <= from
                    && to <= now_to
            })
        })
}

/// Read as its book grows, `session` changes nothing it drew in a column
/// that closed and that starts at least `kept_ms` before now, from `from_ms`
/// on; `rates` is the rows changing and until when.
fn nothing_drawn_changes(
    session: &mut Session,
    rates: [(i64, u64); 4],
    from_ms: i64,
    kept_ms: i64,
) {
    let end_ms = 240_000;
    let timeline = timeline_over(end_ms, end_ms);
    let x = |time_ms: i64| timeline.locate_in_lane_clamped(time_ms).unwrap().normalized;
    let mut fold = LaneFold::default();
    let mut before: Option<(i64, Vec<HeatmapCell>)> = None;
    let (mut longest_ms, mut compared) = (1, 0);
    for (until_ms, changes) in rates {
        while session.at_ms < until_ms {
            let now_ms = session.at_ms + 500;
            session.run(now_ms, changes);
            let on = (prices(0), grouping(1));
            let cells = read(session, &mut fold, (end_ms, end_ms), on);
            longest_ms = fold.column_ms.unwrap_or(1).max(longest_ms);
            if let Some((then_ms, drawn)) = before.as_ref().filter(|_| now_ms > from_ms) {
                let closed = x(then_ms.div_euclid(longest_ms) * longest_ms);
                let floor_ms = (now_ms - kept_ms).max(-longest_ms);
                let opens = x((floor_ms.div_euclid(longest_ms) + 1) * longest_ms);
                let drawn = drawn
                    .iter()
                    .filter(|cell| cell.x0 >= opens && cell.x1 <= closed && cell.x1 < x(*then_ms));
                let now = shown(&cells);
                for cell in drawn {
                    compared += 1;
                    assert!(still_shows(&now, cell), "{now_ms}: {cell:?} changed");
                }
            }
            before = Some((now_ms, cells));
        }
    }
    assert!(longest_ms > 1, "the tape is past its share");
    assert!(compared > 0);
}

/// Once a busy book set the length, neither a lull nor the busy book after
/// it changes anything drawn.
#[test]
fn a_lull_then_a_busy_book_then_a_lull_change_nothing_drawn() {
    for seed in SEEDS {
        let mut session = Session::new(seed, 16, 7_200_000);
        let rates = [(60_000, 8), (120_000, 0), (180_000, 5), (235_000, 0)];
        nothing_drawn_changes(&mut session, rates, 60_000, 7_200_000);
    }
}

/// The floor passing the busy chunks that set the length changes nothing
/// drawn in the quiet ones after them, nor in the one it cuts.
#[test]
fn a_chunk_at_the_retention_start_changes_nothing_drawn_after_it() {
    for seed in SEEDS {
        let mut session = Session::new(seed, 16, 90_000);
        // Not measured: a wall older than the floor is coloured on the scale
        // in force at the floor, whatever its columns.
        let mut config = session.history.config().clone();
        config.intensity_mode = IntensityMode::Fixed(2_000.into());
        session.history.update_config(config).unwrap();
        let rates = [(60_000, 8), (90_000, 1), (150_000, 0), (235_000, 1)];
        nothing_drawn_changes(&mut session, rates, 60_000, 90_000);
    }
}

const SPAN_MS: i64 = 60_000;

/// A quiet book from 60 s on, and what drew it after the busy one before:
/// `(column of the quiet window, session, fold)`.
fn quiet_after_busy(seed: u64) -> (i64, Session, LaneFold) {
    let mut session = Session::new(seed, 4, 7_200_000);
    session.run(60_000, 8);
    session.run(240_000, 0);
    let mut fold = LaneFold::default();
    let on = (prices(0), grouping(1));
    read(&session, &mut fold, (60_000, SPAN_MS), on);
    let busy_ms = fold.column_ms.expect("past its share");
    read(&session, &mut fold, (150_000, SPAN_MS), on);
    assert_eq!(
        fold.column_ms,
        Some(busy_ms),
        "seed {seed}: the lull is cut as the busy book"
    );
    (busy_ms, session, fold)
}

/// A price move, a book synchronized again and time going by keep the
/// length. Another span, grouping, cap or price zoom starts it over, and the
/// quiet book is drawn as it was.
#[test]
fn only_the_traders_hand_starts_the_length_over() {
    let column = |session: &Session, fold: &mut LaneFold, at, prices, multiple| {
        read(session, fold, at, (prices, grouping(multiple)));
        fold.column_ms
    };
    for seed in SEEDS {
        let (busy_ms, mut session, mut fold) = quiet_after_busy(seed);
        let fold = &mut fold;
        let at = (150_000, SPAN_MS);
        for shift in [150, -150, 0] {
            assert_eq!(
                column(&session, fold, at, prices(shift), 1),
                Some(busy_ms),
                "{shift}"
            );
        }
        assert_eq!(
            column(&session, fold, (210_000, SPAN_MS), prices(0), 1),
            Some(busy_ms)
        );
        session.history.mark_gap(240_500, "lost").unwrap();
        session
            .history
            .install_snapshot(241_000, 2, win_snapshot(9_000, &WIN_BIDS, &WIN_ASKS))
            .unwrap();
        assert_eq!(
            column(&session, fold, at, prices(0), 1),
            Some(busy_ms),
            "a resync"
        );

        // The trader's hand.
        assert_eq!(
            column(&session, fold, (180_000, 2 * SPAN_MS), prices(0), 1),
            None,
            "span"
        );
        let (_, session, mut fold) = quiet_after_busy(seed);
        assert_eq!(
            column(&session, &mut fold, at, prices(0), 2),
            None,
            "grouping"
        );
        let (_, session, mut fold) = quiet_after_busy(seed);
        let zoomed = PriceWindow::new((WIN_TOUCH - 90).into(), (WIN_TOUCH + 90).into()).unwrap();
        assert_eq!(
            column(&session, &mut fold, at, zoomed, 1),
            None,
            "price zoom"
        );
        let (_, mut session, mut fold) = quiet_after_busy(seed);
        let mut config = session.history.config().clone();
        config.max_visible_cells *= 2;
        session.history.update_config(config).unwrap();
        assert_eq!(column(&session, &mut fold, at, prices(0), 1), None, "cap");
    }
}

/// The one way the market still starts the length over: an automatic tape
/// time follows the bars' typical duration, and slower bars widen it into
/// another share of the cap. A fixed tape time never does.
#[test]
fn slower_bars_start_the_length_over_on_an_automatic_tape_time_only() {
    let mut config = HeatmapConfig::default();
    // With volume dots on, the automatic time is fixed too.
    config.volume_dots.enabled = false;
    config.live_lane.window = LaneWindow::Auto { zoom: 1.0 };
    let automatic = |bar_ms| config.lane_window_ms(bar_ms);
    assert_eq!(automatic(SPAN_MS), SPAN_MS);
    let on = (prices(0), grouping(1));
    let (busy_ms, session, mut fold) = quiet_after_busy(1);
    read(&session, &mut fold, (150_000, automatic(55_000)), on);
    assert_eq!(fold.column_ms, Some(busy_ms), "the same share");
    read(&session, &mut fold, (180_000, automatic(120_000)), on);
    assert_eq!(fold.column_ms, None, "bars twice as long");
    config.live_lane.window = LaneWindow::Fixed { ms: SPAN_MS };
    assert_eq!(config.lane_window_ms(120_000), SPAN_MS);
}

/// A long tape starts in its span's columns and a quiet book keeps them:
/// nothing drawn changes but the newest column.
#[test]
fn a_long_tape_of_a_quiet_book_keeps_the_length_it_started_with() {
    let mut session = Session::new(1, 64, 7_200_000);
    let mut fold = LaneFold::default();
    for now_ms in (30_000..=300_000).step_by(30_000) {
        session.run(now_ms, 1);
        let on = (prices(0), grouping(1));
        read(&session, &mut fold, (1_800_000, 1_800_000), on);
        assert_eq!(fold.column_ms, Some(CHUNK_MS / 2), "{now_ms}");
    }
}
