use super::*;
use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};

/// A real B3 mini-index book, lots per 5-point level: 74 asks ascending from
/// the touch, then 72 bids descending from the touch.
pub(crate) const WIN_ASKS: [u32; 74] = [
    79, 151, 321, 378, 434, 418, 422, 410, 455, 401, 470, 451, 517, 583, 558, 705, 664, 430, 487,
    529, 592, 527, 525, 514, 499, 478, 428, 524, 445, 456, 420, 386, 405, 367, 450, 362, 520, 460,
    557, 463, 566, 533, 509, 640, 420, 374, 645, 342, 459, 345, 520, 385, 421, 465, 358, 299, 671,
    399, 513, 344, 378, 348, 546, 258, 489, 376, 582, 333, 319, 275, 359, 291, 593, 391,
];
pub(crate) const WIN_BIDS: [u32; 72] = [
    15, 178, 339, 310, 259, 249, 345, 363, 524, 501, 604, 492, 583, 980, 588, 547, 590, 469, 578,
    466, 483, 565, 579, 651, 537, 535, 405, 434, 731, 585, 580, 434, 447, 1213, 374, 407, 483, 511,
    377, 331, 365, 407, 367, 577, 371, 317, 339, 356, 315, 313, 301, 282, 433, 607, 252, 327, 272,
    270, 289, 288, 326, 359, 289, 623, 341, 257, 290, 508, 484, 436, 263, 326,
];

/// The best bid; the best ask is one 5-point level above it.
pub(crate) const WIN_TOUCH: i64 = 99_995;

/// `bids` descending and `asks` ascending from the touch, 5 points apart.
pub(crate) fn win_snapshot(update_id: u64, bids: &[u32], asks: &[u32]) -> BookSnapshot {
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

fn win_sample() -> Vec<Decimal> {
    WIN_ASKS
        .iter()
        .chain(&WIN_BIDS)
        .map(|size| Decimal::from(*size))
        .collect()
}

#[test]
fn heat_scale_golden() {
    let mut sorted = win_sample();
    sorted.sort_unstable();
    assert_eq!(percentile(&sorted, 10), Decimal::from(288));
    assert_eq!(percentile(&sorted, 99), Decimal::from(980));
    let scale = HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99).unwrap();
    assert_eq!(
        scale,
        HeatScale {
            floor_q: 32,
            full_q: 40
        }
    );
    assert_eq!(scale.full(), 1024.0);

    // The book breathing mid-range does not move the anchors.
    let (p20, p80) = (percentile(&sorted, 20), percentile(&sorted, 80));
    for factor in [Decimal::new(11, 1), Decimal::new(9, 1)] {
        let breathed = win_sample()
            .into_iter()
            .map(|size| {
                if (p20..=p80).contains(&size) {
                    size * factor
                } else {
                    size
                }
            })
            .collect();
        assert_eq!(
            HeatScale::from_sample(breathed, &IntensityMode::VisibleP99),
            Some(scale)
        );
    }

    assert_eq!(
        HeatScale::from_sample(Vec::new(), &IntensityMode::Fixed(Decimal::from(1000))),
        Some(HeatScale {
            floor_q: 15,
            full_q: 40
        })
    );
    assert_eq!(
        HeatScale::from_sample(Vec::new(), &IntensityMode::VisibleP99),
        None
    );
}

#[test]
fn the_scale_is_measured_on_the_whole_newest_book() {
    let mut history = LiquidityHistory::new(HeatmapConfig {
        enabled: true,
        price_grouping: Decimal::from(5),
        ..HeatmapConfig::default()
    });
    assert_eq!(HeatScale::measure(&history, history.config()), None);
    history
        .install_snapshot(0, 1, win_snapshot(1, &WIN_BIDS, &WIN_ASKS))
        .unwrap();
    assert_eq!(
        HeatScale::measure(&history, history.config()),
        HeatScale::from_sample(win_sample(), &IntensityMode::VisibleP99)
    );
}
