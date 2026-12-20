//! Proof that reconciling only the buckets a delta touched equals
//! re-aggregating the whole book on every delta, the rule it replaced.
//!
//! A fixed-seed generator drives the same deltas through two copies of one
//! history: one through [`LiquidityHistory::apply_delta`], one through a mirror
//! of it that runs the full pass below. Every archived run, open run, counter
//! and side depth must agree after every delta.

use super::runs::{ViewEdge, aggregate_book, quantity_diverged};
use super::*;
use crate::{HeatmapConfig, LiquidityHistory};
use quantick_orderbook::BookLevel;

/// The full-book reconcile the incremental path replaced, kept verbatim as
/// the reference it must reproduce.
fn reconcile_full(history: &mut LiquidityHistory, timestamp_ms: i64, generation: u64) {
    let next = aggregate_book(&history.book, history.config.price_grouping);
    let existing: Vec<LevelKey> = history.active.keys().copied().collect();
    let view = ViewEdge::of(
        &history.book,
        history.side_levels,
        history.config.price_grouping,
    );
    history.side_levels = (history.book.bids().len(), history.book.asks().len());

    for key in existing {
        let changed = next
            .get(&key)
            .is_none_or(|quantity| quantity_diverged(history.active[&key].quantity, *quantity));
        if changed {
            let mut run = history.active.remove(&key).expect("key came from active");
            run.end_ms = Some(timestamp_ms);
            run.left_view = !next.contains_key(&key) && view.is_past(key);
            history.archive_run(run, timestamp_ms);
        }
    }

    for (key, quantity) in next {
        if history.active.contains_key(&key) {
            continue;
        }
        history.active.insert(
            key,
            LiquidityRun {
                generation,
                side: key.0.public(),
                price_bucket: key.1,
                quantity,
                start_ms: timestamp_ms,
                end_ms: None,
                left_view: false,
            },
        );
        history.counters.runs_created += 1;
    }
}

/// [`LiquidityHistory::apply_delta`]'s accepted path with the full reconcile.
fn apply_full(
    history: &mut LiquidityHistory,
    timestamp_ms: i64,
    delta: &BookDelta,
) -> ApplyOutcome {
    let generation = history.generation.expect("synchronized");
    let outcome = history
        .book
        .apply_delta(delta)
        .expect("generated deltas apply");
    history.latest_book_ms = Some(timestamp_ms);
    history.first_stream_ms.get_or_insert(timestamp_ms);
    match outcome {
        ApplyOutcome::Stale { .. } => history.counters.deltas_stale += 1,
        ApplyOutcome::Applied {
            changed_levels: 0, ..
        } => history.counters.deltas_applied += 1,
        ApplyOutcome::Applied { .. } => {
            reconcile_full(history, timestamp_ms, generation);
            history
                .bbo
                .observe(timestamp_ms, Some(generation), &history.book);
            history.counters.deltas_applied += 1;
        }
    }
    history.prune(timestamp_ms);
    outcome
}

/// xorshift64: deterministic, no dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

struct Scenario {
    seed: u64,
    coverage: BookCoverage,
    grouping: Decimal,
    tick: Decimal,
    /// Tick counts: bids rest in `1..=side_ticks` below `mid`, asks above it.
    side_ticks: u64,
    mid: Decimal,
    steps: usize,
}

#[derive(Default)]
struct Seen {
    archived: usize,
    left_view: usize,
    unchanged_deltas: usize,
}

fn price(scenario: &Scenario, side: SideKey, ticks: u64) -> Decimal {
    let offset = scenario.tick * Decimal::from(ticks);
    match side {
        SideKey::Bid => scenario.mid - offset,
        SideKey::Ask => scenario.mid + offset,
    }
}

/// One side's updates: removals, small churn, large moves and repeats of the
/// stored quantity, at unique prices.
fn side_updates(
    rng: &mut Rng,
    scenario: &Scenario,
    side: SideKey,
    stored: &BTreeMap<Decimal, Decimal>,
) -> Vec<BookLevel> {
    let mut updates = BTreeMap::new();
    for _ in 0..rng.below(7) {
        let at = price(scenario, side, 1 + rng.below(scenario.side_ticks));
        let quantity = match (rng.below(4), stored.get(&at)) {
            (0, _) => Decimal::ZERO,
            (1, Some(&held)) => held,
            (2, Some(&held)) => held + Decimal::new(i64::try_from(rng.below(3)).unwrap(), 1),
            _ => Decimal::new(1 + i64::try_from(rng.below(500)).unwrap(), 1),
        };
        updates.insert(at, quantity);
    }
    updates
        .into_iter()
        .map(|(at, quantity)| BookLevel::new(at, quantity).unwrap())
        .collect()
}

fn run_scenario(scenario: &Scenario) -> Seen {
    let config = HeatmapConfig {
        enabled: true,
        price_grouping: scenario.grouping,
        retention_ms: 1_000,
        max_history_runs: 400,
        ..HeatmapConfig::default()
    };
    let mut rng = Rng(scenario.seed);
    let mut snapshot_levels = |side| {
        let mut levels = BTreeMap::new();
        for ticks in 1..=scenario.side_ticks {
            if rng.below(3) != 0 {
                let quantity = Decimal::new(1 + i64::try_from(rng.below(500)).unwrap(), 1);
                levels.insert(price(scenario, side, ticks), quantity);
            }
        }
        levels
            .into_iter()
            .map(|(at, quantity)| BookLevel::new(at, quantity).unwrap())
            .collect::<Vec<_>>()
    };
    let (bids, asks) = (snapshot_levels(SideKey::Bid), snapshot_levels(SideKey::Ask));
    let mut incremental = LiquidityHistory::new(config);
    incremental
        .install_snapshot(0, 1, BookSnapshot::new(10, bids, asks, scenario.coverage))
        .unwrap();
    let mut full = incremental.clone();

    let mut seen = Seen::default();
    let mut timestamp_ms = 0;
    for step in 0..scenario.steps {
        timestamp_ms += i64::try_from(rng.below(40)).unwrap();
        let update_id = 11 + u64::try_from(step).unwrap();
        let bids = side_updates(&mut rng, scenario, SideKey::Bid, full.book.bids());
        let asks = side_updates(&mut rng, scenario, SideKey::Ask, full.book.asks());
        let delta = BookDelta::new(update_id, update_id, bids, asks);

        let closed_before = full.counters.runs_closed;
        let got = incremental.apply_delta(timestamp_ms, &delta).unwrap();
        let want = apply_full(&mut full, timestamp_ms, &delta);
        let closed = usize::try_from(full.counters.runs_closed - closed_before).unwrap();
        seen.left_view += full
            .archived
            .iter()
            .rev()
            .take(closed)
            .filter(|run| run.left_view)
            .count();
        assert_eq!(got, want, "seed {} step {step}: outcome", scenario.seed);
        seen.unchanged_deltas += usize::from(matches!(
            got,
            ApplyOutcome::Applied {
                changed_levels: 0,
                ..
            }
        ));
        assert_eq!(
            incremental.archived, full.archived,
            "seed {} step {step}: archived runs",
            scenario.seed
        );
        assert_eq!(
            incremental.active, full.active,
            "seed {} step {step}: open runs",
            scenario.seed
        );
        assert_eq!(
            incremental.counters, full.counters,
            "seed {} step {step}: counters",
            scenario.seed
        );
        assert_eq!(incremental.side_levels, full.side_levels);
    }
    seen.archived = usize::try_from(full.counters.runs_closed).unwrap();
    seen
}

#[test]
fn touched_bucket_reconcile_equals_a_full_book_pass() {
    let dec = |value: &str| value.parse::<Decimal>().unwrap();
    let scenarios = [
        // A sliding ladder, several levels a bucket: the view edge labels runs.
        Scenario {
            seed: 0x5eed_0001,
            coverage: BookCoverage::Window {
                levels_per_side: 40,
            },
            grouping: dec("0.5"),
            tick: dec("0.25"),
            side_ticks: 40,
            mid: dec("100"),
            steps: 3_000,
        },
        // A full book, one level a bucket.
        Scenario {
            seed: 0x5eed_0002,
            coverage: BookCoverage::Full,
            grouping: dec("1"),
            tick: dec("1"),
            side_ticks: 30,
            mid: dec("5000"),
            steps: 3_000,
        },
        // A grouping the tick does not divide: buckets hold uneven level counts.
        Scenario {
            seed: 0x5eed_0003,
            coverage: BookCoverage::Window {
                levels_per_side: 60,
            },
            grouping: dec("0.3"),
            tick: dec("0.1"),
            side_ticks: 60,
            mid: dec("123.4"),
            steps: 3_000,
        },
    ];
    let mut left_view = 0;
    for scenario in &scenarios {
        let seen = run_scenario(scenario);
        assert!(
            seen.archived > 500,
            "seed {}: too few runs closed",
            scenario.seed
        );
        assert!(
            seen.unchanged_deltas > 0,
            "seed {}: no no-op delta",
            scenario.seed
        );
        left_view += seen.left_view;
    }
    assert!(left_view > 0, "no run was labelled as leaving the view");
}
