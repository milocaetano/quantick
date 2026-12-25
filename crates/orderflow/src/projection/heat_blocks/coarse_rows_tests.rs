use super::*;
use crate::config::DisplayGrouping;
use crate::history::RestingSide;
use crate::projection::heat_cells::PriceRows;
use rust_decimal::Decimal;

fn rows(low: i64, span: i64, slots: usize) -> (PriceRows, CoarseRows) {
    let prices = PriceWindow::new(low.into(), (low + span).into()).unwrap();
    let grouping = EffectiveGrouping::resolve(DisplayGrouping::Native, Decimal::ONE, Decimal::ONE);
    (
        PriceRows::new(grouping, prices),
        CoarseRows::of(prices, grouping, slots),
    )
}

/// The zoom alone decides how many rows merge, and the bars together hold
/// no more than the bound however many there are.
#[test]
fn rows_merge_only_past_the_bound_and_by_the_zoom_alone() {
    for (name, span, slots, merged) in [
        ("the usual zoom", 512, 256, 1),
        ("the last that keeps every row", 512, 512, 1),
        ("a bar more", 512, 513, 2),
        ("a pixel a bar", 512, 2_048, 4),
        ("a fixed grouping finer than the screen", 40_000, 2_048, 512),
        ("more bars than the bound", 4, 1 << 20, 4),
    ] {
        for low in [0, 3, 49_810] {
            let (_, coarse) = rows(low, span, slots);
            assert_eq!(coarse.merged(), merged, "{name} from {low}");
        }
    }
}

/// Every row that held a band is covered by a drawn one, each bar apart, and
/// a merged row reads its largest.
#[test]
fn a_merged_row_shows_its_largest_band_and_leaves_none_empty() {
    let (mut fine, coarse) = rows(3, 512, 2_048);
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
                peak: Decimal::ONE,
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
        assert!(over[0].quantity >= band.quantity, "{}", band.price_bucket);
    }
}
