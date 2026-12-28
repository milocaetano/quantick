//! Reductions against a plain reference: every instant of every price range
//! summed from the whole history, over seeded random books.

use std::collections::{BTreeMap, BTreeSet};

use rust_decimal::prelude::ToPrimitive;

use super::*;
use crate::grouping::LiquidityTransition;
use crate::interaction::generation_at;

/// A step of the seeded sequence, below `below`.
struct Random(u64);

impl Random {
    fn below(&mut self, below: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) % below
    }

    fn of<T: Copy, const N: usize>(&mut self, from: [T; N]) -> T {
        from[self.below(N as u64) as usize]
    }
}

fn whole(price: u64, quantity: u64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(quantity)).unwrap()
}

fn random_snapshot(random: &mut Random) -> BookSnapshot {
    let mut side = |from: u64| {
        (from..from + 8)
            .map(|price| whole(price, 400 + random.below(800)))
            .collect::<Vec<_>>()
    };
    let (bids, asks) = (side(92), side(100));
    let ladder = BookCoverage::Window { levels_per_side: 8 };
    let coverage = random.of([BookCoverage::Full, ladder]);
    BookSnapshot::new(10, bids, asks, coverage)
}

/// Updates that often share an instant, gaps, and prints up to 60 ms late;
/// some histories evict by time, some by count.
fn random_history(random: &mut Random) -> LiquidityHistory {
    let mut history = LiquidityHistory::new(CaptureConfig {
        price_grouping: Decimal::ONE,
        liquidity_correlation_ms: random.of([0, 10, 250]),
        retention_ms: random.of([2_000, 60_000_000]),
        max_history_runs: random.of([200, 500_000]),
        ..CaptureConfig::default()
    });
    let (mut at_ms, mut id, mut generation) = (0_i64, 10, 1);
    history
        .install_snapshot(at_ms, generation, random_snapshot(random))
        .unwrap();
    for step in 0..400 {
        at_ms += random.of([0, 0, 1, 7, 40]);
        if random.below(130) == 0 {
            history.mark_gap(at_ms, "lost").unwrap();
            at_ms += random.of([0, 30]);
            (generation, id) = (generation + 1, 10);
            history
                .install_snapshot(at_ms, generation, random_snapshot(random))
                .unwrap();
        }
        for _ in 0..random.below(3) {
            history.record_aggression(&Trade {
                agg_id: step,
                timestamp_ms: (at_ms - random.below(60) as i64).max(0),
                price: Decimal::from(92 + random.below(16)),
                quantity: Decimal::from(1 + random.below(500)),
                side: random.of([Side::Buy, Side::Sell]),
            });
        }
        let (mut bids, mut asks) = (BTreeMap::new(), BTreeMap::new());
        for _ in 0..random.below(6) {
            let price = 92 + random.below(16);
            let side = if price < 100 { &mut bids } else { &mut asks };
            side.insert(price, whole(price, random.below(4) * 400));
        }
        id += 1;
        let (bids, asks) = (bids.into_values().collect(), asks.into_values().collect());
        history
            .apply_delta(at_ms, &BookDelta::new(id, id, bids, asks))
            .unwrap();
    }
    history
}

/// Every reduction the kept runs show, in page order: at each instant, what a
/// price range held before it against what it held after it.
fn every_reduction(history: &LiquidityHistory, multiple: u32) -> Vec<LiquidityEvent> {
    let grouping = EffectiveGrouping::resolve(
        DisplayGrouping::Multiple(multiple),
        Decimal::ONE,
        Decimal::ZERO,
    );
    let coverage: Vec<_> = history.coverage_segments().cloned().collect();
    let mut ranges: BTreeMap<_, Vec<&LiquidityRun>> = BTreeMap::new();
    for run in history.runs() {
        let range = bucket_for_price(run.price_bucket, grouping);
        let key = (run.generation, side_key(run.side), range);
        ranges.entry(key).or_default().push(run);
    }
    let mut transitions = Vec::new();
    for ((generation, _, price_bucket), runs) in ranges {
        let sum = |held: &dyn Fn(&LiquidityRun) -> bool| -> Decimal {
            (runs.iter().filter(|run| held(run)))
                .map(|run| run.quantity)
                .sum()
        };
        let instants: BTreeSet<_> = (runs.iter())
            .flat_map(|run| [Some(run.start_ms), run.end_ms])
            .flatten()
            .collect();
        for at in instants {
            // The first and last instant of a generation observe no change.
            let inside = coverage.iter().any(|segment| {
                segment.generation == generation
                    && at > segment.start_ms
                    && segment.end_ms.is_none_or(|end| at < end)
            });
            // A level the view slid past was not seen to fall.
            let left = |run: &LiquidityRun| run.left_view && run.end_ms == Some(at);
            if inside {
                transitions.push(LiquidityTransition {
                    generation,
                    side: runs[0].side,
                    price_bucket,
                    timestamp_ms: at,
                    before: sum(&|run| {
                        run.start_ms < at && run.end_ms.is_none_or(|end| end >= at) && !left(run)
                    }),
                    after: sum(&|run| run.start_ms <= at && run.end_ms.is_none_or(|end| end > at)),
                });
            }
        }
    }
    let mut events = interaction::liquidity_events(&transitions);
    for event in &mut events {
        let reach = history.capture().liquidity_correlation_ms;
        let near: Decimal = history
            .aggressions()
            .filter(|print| {
                let hit = match print.side {
                    Side::Buy => BookSide::Ask,
                    Side::Sell => BookSide::Bid,
                };
                (print.timestamp_ms - event.timestamp_ms).abs() <= reach
                    && hit == event.side
                    && bucket_for_price(print.price, grouping) == event.price_bucket
                    && generation_at(print.timestamp_ms, &coverage) == Some(event.generation)
            })
            .map(|print| print.quantity)
            .sum();
        event.matched_quantity = near.min(event.removed);
        event.matched_fraction = (event.matched_quantity / event.removed).to_f32().unwrap();
        if near > Decimal::ZERO {
            event.evidence = LiquidityEvidence::AggressionAligned;
        }
    }
    events.sort_by_key(|event| (event.timestamp_ms, event.event_id));
    events
}

/// The page of `all` that `window` asks for, and how it ends.
fn expected_page(
    all: &[LiquidityEvent],
    window: FlowWindow,
    floor: Option<i64>,
) -> (Vec<LiquidityEvent>, FlowReadEnd) {
    let clipped = floor.filter(|floor| *floor > window.from_ms);
    let from_ms = clipped.unwrap_or(window.from_ms);
    let skip = if clipped.is_some() { 0 } else { window.skip };
    let inside: Vec<_> = (all.iter())
        .filter(|event| (from_ms..window.until_ms).contains(&event.timestamp_ms))
        .collect();
    let page: Vec<_> = (inside.iter().skip(skip).take(window.max_items))
        .map(|event| (*event).clone())
        .collect();
    let end = match (inside.get(skip + window.max_items), page.last()) {
        (Some(next), Some(last)) if next.timestamp_ms == last.timestamp_ms => {
            let at_last = inside[..skip + window.max_items]
                .iter()
                .filter(|event| event.timestamp_ms == last.timestamp_ms);
            FlowReadEnd::Truncated {
                resume_from_ms: last.timestamp_ms,
                skip: at_last.count(),
            }
        }
        (Some(_), Some(last)) => FlowReadEnd::Truncated {
            resume_from_ms: last.timestamp_ms + 1,
            skip: 0,
        },
        _ => clipped.map_or(FlowReadEnd::Complete, |retained_from_ms| {
            FlowReadEnd::ClippedByRetention { retained_from_ms }
        }),
    };
    (page, end)
}

#[test]
fn random_books_read_as_every_instant_summed() {
    let mut met: BTreeMap<&str, usize> = BTreeMap::new();
    for seed in 1..=24 {
        let mut random = Random(seed);
        let history = random_history(&mut random);
        let latest = history.latest_book_ms().unwrap();
        let floor = history.meta().reductions_from_ms;
        for multiple in [1, 3] {
            let all = every_reduction(&history, multiple);
            for _ in 0..40 {
                let from_ms = random.below(latest as u64 + 50) as i64 - 20;
                let longest = random.of([5, 300, 9_000]);
                let window = FlowWindow {
                    from_ms,
                    until_ms: from_ms + random.below(longest) as i64,
                    max_items: random.of([1, 7, MAX_FLOW_ITEMS]),
                    skip: random.of([0, 0, 1, 3]),
                };
                let (seen, end) = read(|visit| history.reductions(window, multiple, visit));
                let (expected, expected_end) = expected_page(&all, window, floor);
                assert_eq!(
                    seen, expected,
                    "seed {seed}, {multiple} buckets, {window:?}"
                );
                assert_eq!(
                    end, expected_end,
                    "seed {seed}, {multiple} buckets, {window:?}"
                );

                let mut meet = |what, times| *met.entry(what).or_default() += times;
                let labelled = |event: &&LiquidityEvent| {
                    event.evidence == LiquidityEvidence::AggressionAligned
                };
                meet("labelled", seen.iter().filter(labelled).count());
                let shared =
                    |pair: &&[LiquidityEvent]| pair[0].timestamp_ms == pair[1].timestamp_ms;
                meet("one instant", seen.windows(2).filter(shared).count());
                let cut = matches!(end, FlowReadEnd::Truncated { .. });
                meet("cut page", usize::from(cut));
                let clipped = matches!(end, FlowReadEnd::ClippedByRetention { .. });
                meet("clipped", usize::from(clipped));
                let across = history.runs().any(|run| {
                    run.start_ms < from_ms && run.end_ms.is_some_and(|end| end > from_ms)
                });
                meet(
                    "run across the edge",
                    usize::from(across && !seen.is_empty()),
                );
                let gap = history
                    .coverage_gaps()
                    .any(|gap| (from_ms..window.until_ms).contains(&gap.start_ms));
                meet("gap inside", usize::from(gap && !seen.is_empty()));
                let left = history.runs().any(|run| {
                    let inside = |end| (from_ms..window.until_ms).contains(&end);
                    run.left_view && run.end_ms.is_some_and(inside)
                });
                meet("left view", usize::from(left && !seen.is_empty()));
            }
        }
    }
    assert!(
        met.values().all(|times| *times >= 50),
        "too few of a case: {met:?}"
    );
}
