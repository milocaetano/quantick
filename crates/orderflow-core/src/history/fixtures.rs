//! Books the history's tests and the view's tests share: a top-of-book
//! sequence, a B3 mini-index book and two recorded depth fixtures
//! (`tests/fixtures`). Compiled for tests and the `test-support` feature only.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures only: a malformed fixture panics like `assert!`"
)]

use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use super::LiquidityHistory;
use crate::capture::CaptureSettings;

fn level(price: i64, quantity: i64) -> BookLevel {
    BookLevel::new(price.into(), quantity.into()).unwrap()
}

/// A history read from `config`: bid 950 and ask 960 at 1,000; a quantity-only change at 1,100; the best
/// ask pulled at 1,200; a better bid at 1,300; a gap at 1,400; a new
/// generation at 1,600; a confirmation that changes nothing at 1,700.
pub fn bbo_history<C: CaptureSettings>(config: C) -> LiquidityHistory<C> {
    let mut history = LiquidityHistory::new(config);
    history
        .install_snapshot(
            1_000,
            1,
            BookSnapshot::new(
                10,
                vec![level(940, 3), level(950, 5)],
                vec![level(960, 2), level(970, 4)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    let deltas = [
        (11, 1_100, vec![level(950, 6)], vec![]),
        (12, 1_200, vec![], vec![level(960, 0)]),
        (13, 1_300, vec![level(955, 1)], vec![]),
    ];
    for (id, time, bids, asks) in deltas {
        history
            .apply_delta(time, &BookDelta::new(id, id, bids, asks))
            .unwrap();
    }
    history.mark_gap(1_400, "transport_closed").unwrap();
    history
        .install_snapshot(
            1_600,
            2,
            BookSnapshot::new(
                20,
                vec![level(940, 1)],
                vec![level(950, 1)],
                BookCoverage::Full,
            ),
        )
        .unwrap();
    history
        .apply_delta(1_700, &BookDelta::new(21, 21, vec![], vec![]))
        .unwrap();
    history
}

/// A real B3 mini-index book, lots per 5-point level: 74 asks ascending from
/// the touch, then 72 bids descending from the touch.
pub const WIN_ASKS: [u32; 74] = [
    79, 151, 321, 378, 434, 418, 422, 410, 455, 401, 470, 451, 517, 583, 558, 705, 664, 430, 487,
    529, 592, 527, 525, 514, 499, 478, 428, 524, 445, 456, 420, 386, 405, 367, 450, 362, 520, 460,
    557, 463, 566, 533, 509, 640, 420, 374, 645, 342, 459, 345, 520, 385, 421, 465, 358, 299, 671,
    399, 513, 344, 378, 348, 546, 258, 489, 376, 582, 333, 319, 275, 359, 291, 593, 391,
];
pub const WIN_BIDS: [u32; 72] = [
    15, 178, 339, 310, 259, 249, 345, 363, 524, 501, 604, 492, 583, 980, 588, 547, 590, 469, 578,
    466, 483, 565, 579, 651, 537, 535, 405, 434, 731, 585, 580, 434, 447, 1213, 374, 407, 483, 511,
    377, 331, 365, 407, 367, 577, 371, 317, 339, 356, 315, 313, 301, 282, 433, 607, 252, 327, 272,
    270, 289, 288, 326, 359, 289, 623, 341, 257, 290, 508, 484, 436, 263, 326,
];

/// The best bid; the best ask is one 5-point level above it.
pub const WIN_TOUCH: i64 = 99_995;

/// `bids` descending and `asks` ascending from the touch, 5 points apart.
pub fn win_snapshot(update_id: u64, bids: &[u32], asks: &[u32]) -> BookSnapshot {
    let levels = |sizes: &[u32], from: i64, step: i64| -> Vec<BookLevel> {
        sizes
            .iter()
            .enumerate()
            .map(|(index, size)| {
                BookLevel::new(
                    Decimal::from(from + step * index as i64),
                    Decimal::from(*size),
                )
                .unwrap()
            })
            .collect()
    };
    BookSnapshot::new(
        update_id,
        levels(bids, WIN_TOUCH, -5),
        levels(asks, WIN_TOUCH + 5, 5),
        BookCoverage::Full,
    )
}

/// A real depth fixture (`tests/fixtures`): each snapshot's bids and asks,
/// touch first, counted in `unit`s of the book's size.
pub fn real_book(source: &str, unit: &str) -> Vec<[Vec<u32>; 2]> {
    let unit: Decimal = unit.parse().unwrap();
    let sides: Vec<Vec<u32>> = source
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            line.split(' ')
                .skip(2)
                .map(|size| (size.parse::<Decimal>().unwrap() / unit).to_u32().unwrap())
                .collect()
        })
        .collect();
    sides
        .chunks(2)
        .map(|pair| [pair[0].clone(), pair[1].clone()])
        .collect()
}

/// Binance BTCUSDT perpetual, 200 levels a side, counted in thousandths of
/// a coin.
pub fn btc_books() -> Vec<[Vec<u32>; 2]> {
    real_book(
        include_str!("../../tests/fixtures/btcusdt_2026_12_16_depth.txt"),
        "0.001",
    )
}

/// The MT5 DOM of WINZ26, about ten levels a side, in lots.
pub fn mt5_win_books() -> Vec<[Vec<u32>; 2]> {
    real_book(
        include_str!("../../tests/fixtures/winz26_2026_12_15_mt5_depth.txt"),
        "1",
    )
}

/// [`btc_books`] replayed as `count` depth updates one millisecond apart,
/// after its first book as a snapshot at 1,000 ms. Bid `i` rests at
/// `100_000 - i` and ask `i` at `100_001 + i`, one unit-wide bucket a level;
/// update `n` moves bid and ask `n % 200` to the next book's sizes, cycling
/// through the books.
pub fn btc_depth_updates(count: usize) -> (BookSnapshot, Vec<(i64, BookDelta)>) {
    const BID_TOUCH: i64 = 100_000;
    let level = |price: i64, size: u32| {
        BookLevel::new(Decimal::from(price), Decimal::new(i64::from(size), 3)).unwrap()
    };
    let bid = |index: usize| BID_TOUCH - index as i64;
    let ask = |index: usize| BID_TOUCH + 1 + index as i64;
    let books = btc_books();
    let [bids, asks] = &books[0];
    let snapshot = BookSnapshot::new(
        1,
        bids.iter()
            .enumerate()
            .map(|(i, size)| level(bid(i), *size))
            .collect(),
        asks.iter()
            .enumerate()
            .map(|(i, size)| level(ask(i), *size))
            .collect(),
        BookCoverage::Full,
    );
    let depth = bids.len().min(asks.len());
    let updates = (0..count)
        .map(|n| {
            let [bids, asks] = &books[(n / depth + 1) % books.len()];
            let index = n % depth;
            let id = n as u64 + 2;
            let delta = BookDelta::new(
                id,
                id,
                vec![level(bid(index), bids[index])],
                vec![level(ask(index), asks[index])],
            );
            (1_001 + n as i64, delta)
        })
        .collect();
    (snapshot, updates)
}

/// Changes a second the busiest crypto book of 2026-12-22 closed in the
/// exact log over ten minutes, and in the display runs: the app's own count.
pub const BUSY_CHANGES_PER_S: usize = 691;
pub const BUSY_RUNS_PER_S: usize = 372;

/// A crypto ladder of [`Self::LEVELS`] levels a side at that rate, ten
/// updates a second, moved mostly near the touch: prices step by a half,
/// sizes are thousandths.
pub struct BusyBook {
    seed: u64,
    /// Thousandths resting at each level, bids then asks, touch first.
    sizes: [Vec<i64>; 2],
    update_id: u64,
}

impl BusyBook {
    pub const LEVELS: usize = 8_000;
    pub const UPDATE_MS: i64 = 100;
    /// The best bid; the best ask is a half above it.
    pub const TOUCH: i64 = 87_000;

    /// The book, and the snapshot it opens on.
    pub fn open() -> (Self, BookSnapshot) {
        let mut book = Self {
            seed: 7,
            sizes: [Vec::new(), Vec::new()],
            update_id: 1,
        };
        for side in 0..2 {
            book.sizes[side] = (0..Self::LEVELS).map(|_| book.size()).collect();
        }
        let levels = |side: usize| {
            (book.sizes[side].iter().enumerate())
                .map(|(depth, size)| Self::level(side, depth, *size))
                .collect()
        };
        let snapshot = BookSnapshot::new(1, levels(0), levels(1), BookCoverage::Full);
        (book, snapshot)
    }

    fn below(&mut self, bound: u64) -> i64 {
        self.seed = (self.seed)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.seed >> 33) % bound) as i64
    }

    /// Mostly small, a few walls.
    fn size(&mut self) -> i64 {
        let most = 10_u64.pow(2 + self.below(4) as u32);
        1 + self.below(most)
    }

    fn level(side: usize, depth: usize, size: i64) -> BookLevel {
        let halves = 2 * Self::TOUCH + [-(depth as i64), 1 + depth as i64][side];
        BookLevel::new(Decimal::new(halves * 5, 1), Decimal::new(size, 3)).unwrap()
    }

    /// The next update: one change in ten empties its level, and four move it
    /// by under a tenth, which the display runs absorb.
    pub fn update(&mut self) -> BookDelta {
        let mut changed = [
            std::collections::BTreeMap::new(),
            std::collections::BTreeMap::new(),
        ];
        // Some change nothing: they open a level or empty an empty one.
        for _ in 0..76 {
            let side = self.below(2) as usize;
            let reach = [150, 1_000, Self::LEVELS as u64][self.below(3) as usize];
            let depth = self.below(reach) as usize;
            let held = self.sizes[side][depth];
            let size = match self.below(100) {
                0..10 => 0,
                10..50 if held > 40 => held + held / 25,
                _ => self.size(),
            };
            self.sizes[side][depth] = size;
            changed[side].insert(depth, size);
        }
        self.update_id += 1;
        let [bids, asks] = [0, 1].map(|side| {
            (changed[side].iter())
                .map(|(depth, size)| Self::level(side, *depth, *size))
                .collect()
        });
        BookDelta::new(self.update_id, self.update_id, bids, asks)
    }
}
