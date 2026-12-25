//! Handing the window's reductions to the runs that settle them.

use std::collections::BTreeMap;

use rust_decimal::Decimal;

use super::WindowEvents;
use crate::LiquidityEvidence;
use crate::interaction::LiquidityEvent;
use quantick_orderbook::BookSide;

fn reduction(event_id: u64, timestamp_ms: i64) -> LiquidityEvent {
    LiquidityEvent {
        event_id,
        generation: 1,
        side: BookSide::Bid,
        price_bucket: Decimal::ONE_HUNDRED,
        timestamp_ms,
        before: Decimal::ONE,
        after: Decimal::ZERO,
        removed: Decimal::ONE,
        fraction: 1.0,
        full_removal: true,
        matched_quantity: Decimal::ZERO,
        matched_fraction: 0.0,
        evidence: LiquidityEvidence::DepthOnly,
    }
}

fn ids(events: &[LiquidityEvent]) -> Vec<u64> {
    events.iter().map(|event| event.event_id).collect()
}

/// A row: its name, the window's reductions at, the runs as `[from, to)`,
/// and the ids each run takes.
type Case = (
    &'static str,
    &'static [i64],
    &'static [(i64, i64)],
    &'static [&'static [u64]],
);

#[test]
fn each_run_takes_its_own_reductions_once() {
    let kept = BTreeMap::new();
    let cases: [Case; 3] = [
        (
            "runs either side of a kept bar",
            &[10, 20, 50, 60],
            &[(0, 30), (40, 70)],
            &[&[0, 1], &[2, 3]],
        ),
        (
            "the first run takes every reduction, a later run none",
            &[10, 20],
            &[(0, 30), (40, 70)],
            &[&[0, 1], &[]],
        ),
        (
            "a run before any reduction, then one over all",
            &[50, 60],
            &[(0, 30), (40, 70)],
            &[&[], &[0, 1]],
        ),
    ];
    for (name, at, runs, expected) in cases {
        let events = at
            .iter()
            .enumerate()
            .map(|(id, at)| reduction(id as u64, *at))
            .collect();
        let mut window = WindowEvents {
            events,
            taken: 0,
            kept: &kept,
        };
        for ((from, to), expected) in runs.iter().zip(expected) {
            assert_eq!(
                ids(&window.take(*from, *to)),
                *expected,
                "{name}: run [{from}, {to})"
            );
        }
    }
}
