use super::*;
use crate::config::DisplayGrouping;
use crate::history::RestingSide;
use crate::projection::heat_cells::PriceRows;
use rust_decimal::Decimal;

/// The rows read over `read` prices from `low`, for a held span of `visible`.
fn rows(low: i64, read: i64, visible: i64, slots: usize) -> (PriceRows, CoarseRows) {
    let prices = PriceWindow::new(low.into(), (low + read).into()).unwrap();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    (
        PriceRows::new(grouping, prices),
        CoarseRows::of(prices, grouping, visible.into(), slots),
    )
}

/// The bars and the held span decide how many rows merge. A pan that reads
/// its rows again, somewhat wider after a small zoom, changes nothing.
#[test]
fn rows_merge_only_past_the_bound_and_never_on_a_pan() {
    for (name, visible, slots, merged) in [
        ("the usual zoom", 128, 256, 1),
        ("the last that keeps every row", 128, 562, 1),
        ("a bar more", 128, 563, 2),
        ("a pixel a bar", 128, 2_048, 4),
        ("half that zoom", 128, 1_025, 2),
        ("a fixed grouping finer than the screen", 10_000, 2_048, 512),
        ("more bars than the bound", 1, 1 << 20, 16),
    ] {
        for (low, read) in [(0, 4 * visible), (49_810, 5 * visible), (3, 2 * visible)] {
            let (_, coarse) = rows(low, read, visible, slots);
            assert_eq!(coarse.merged(), merged, "{name}: {read} read from {low}");
        }
    }
}

/// Every row that held a band is covered by a drawn one, each bar apart, and
/// a merged row reads its largest.
#[test]
fn a_merged_row_shows_its_largest_band_and_leaves_none_empty() {
    let (mut fine, coarse) = rows(3, 512, 128, 2_048);
    let mut drafts = Vec::new();
    for bar in [0.0, 0.5] {
        for price in 0..520_i64 {
            let Some((y0, y1)) = fine.get(price.into()) else {
                continue;
            };
            drafts.push(DraftCell {
                generation: 1,
                side: if price < 200 {
                    RestingSide::Bid
                } else {
                    RestingSide::Ask
                },
                price_bucket: price.into(),
                quantity: (price * 7 % 11 + 1).into(),
                peak: (price * 5 % 13 + 1).into(),
                x0: bar,
                x1: bar + 0.5,
                y0,
                y1,
                at_ms: 0,
                carried: false,
                time_averaged: false,
                current_book: false,
                lead_span: None,
            });
        }
    }
    let merged = coarse.merge(drafts.clone());
    assert!(merged.len() < drafts.len() / 3, "{} bands", merged.len());
    for band in &drafts {
        let over: Vec<_> = (merged.iter())
            .filter(|row| row.x0 == band.x0 && row.y0 <= band.y0 && row.y1 >= band.y1)
            .collect();
        assert_eq!(over.len(), 1, "rows over {}", band.price_bucket);
        assert!(over[0].peak >= band.peak, "{}", band.price_bucket);
    }
}
