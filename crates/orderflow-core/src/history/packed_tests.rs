use super::*;

/// A run as read back: `Decimal`'s own equality ignores the scale.
fn fields(run: LiquidityRun) -> (LiquidityRun, u32, u32) {
    (run, run.price_bucket.scale(), run.quantity.scale())
}

/// Each field at both ends of what it can hold.
fn limits() -> Vec<LiquidityRun> {
    let plain = LiquidityRun {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::new(9_000_000, 2),
        quantity: Decimal::new(1_234, 3),
        start_ms: 1_700_000_000_000,
        end_ms: Some(1_700_000_000_250),
        left_view: false,
    };
    let mut runs = vec![plain];
    runs.extend([0, u64::MAX].map(|generation| LiquidityRun {
        generation,
        ..plain
    }));
    let decimals = [
        Decimal::ZERO,
        Decimal::MAX,
        Decimal::MIN,
        Decimal::from_i128_with_scale(Decimal::MAX.mantissa(), 28),
        Decimal::new(1_000, 3),
    ];
    for value in decimals {
        runs.push(LiquidityRun {
            price_bucket: value,
            side: RestingSide::Ask,
            ..plain
        });
        runs.push(LiquidityRun {
            quantity: value,
            left_view: true,
            ..plain
        });
    }
    for start_ms in [i64::MIN, 0, i64::MAX] {
        for end_ms in [Some(i64::MIN), Some(0), Some(i64::MAX), None] {
            runs.push(LiquidityRun {
                start_ms,
                end_ms,
                ..plain
            });
        }
    }
    runs
}

fn below(seed: &mut u64, bound: u64) -> u64 {
    *seed = seed
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    (*seed >> 33) % bound
}

/// Any run at all: a limit one time in ten.
fn random_run(seed: &mut u64, limits: &[LiquidityRun], end_ms: i64) -> LiquidityRun {
    if !limits.is_empty() && below(seed, 10) == 0 {
        return limits[below(seed, limits.len() as u64) as usize];
    }
    let mut decimal = || Decimal::new(below(seed, 1 << 31) as i64, below(seed, 29) as u32);
    let (price_bucket, quantity) = (decimal(), decimal());
    LiquidityRun {
        generation: below(seed, 3),
        side: [RestingSide::Bid, RestingSide::Ask][below(seed, 2) as usize],
        price_bucket,
        quantity,
        start_ms: end_ms - below(seed, 1 << 31) as i64,
        end_ms: Some(end_ms),
        left_view: below(seed, 2) == 0,
    }
}

#[test]
fn a_block_of_any_runs_comes_out_equal() {
    let (limits, mut seed) = (limits(), 7);
    for round in 0..200 {
        let runs: Vec<_> = (0..BLOCK as i64)
            .map(|step| random_run(&mut seed, &limits, step))
            .collect();
        let block = Block::pack(&runs);
        let read = block.runs().map(fields);
        assert!(read.eq(runs.iter().copied().map(fields)), "round {round}");
    }
}

/// Runs pushed and evicted at random read as a plain queue of them reads,
/// from every place a read can start.
#[test]
fn the_packed_queue_reads_as_a_plain_one() {
    let (mut packed, mut plain, mut seed) = (ClosedRuns::default(), VecDeque::new(), 11);
    for step in 0..12_000_i64 {
        // Several runs end in one update, across block edges too.
        let run = random_run(&mut seed, &[], step / 40);
        packed.push_back(run);
        plain.push_back(run);
        for _ in 0..below(&mut seed, 3) * u64::from(step % 1_000 > 500) {
            assert_eq!(
                packed.front_end_ms(),
                plain.front().and_then(|run| run.end_ms)
            );
            assert_eq!(packed.pop_front(), plain.pop_front());
        }
        assert_eq!(packed.len(), plain.len());
        assert_eq!(
            packed.last_end_ms(),
            plain.back().and_then(|run| run.end_ms)
        );
        if step % 97 == 0 {
            let from = below(&mut seed, plain.len() as u64 + 1) as usize;
            assert!(
                packed.since(from).eq(plain.range(from..).copied()),
                "{from}"
            );
            let ms = step / 40 - below(&mut seed, 60) as i64;
            let before = ms + below(&mut seed, 40) as i64;
            let inside = (plain.iter().copied())
                .filter(|run| run.end_ms > Some(ms) && run.start_ms < before);
            assert!(packed.between(ms, before).eq(inside), "{ms}..{before}");
            let ended = plain.iter().filter(|run| run.end_ms <= Some(ms)).count();
            assert_eq!(packed.ended_by(ms), ended, "ended by {ms}");
        }
    }
    assert!(
        packed.blocks.len() > 3 && !packed.oldest.is_empty(),
        "{packed:?}"
    );
    while let Some(run) = packed.pop_front() {
        assert_eq!(Some(run), plain.pop_front());
    }
    assert_eq!((packed.bytes(), plain.len()), (0, 0));
}

/// A block that started after a window is passed over; one holding a single
/// long-lived run from before the window's end is still read.
#[test]
fn a_past_window_reads_a_long_run_closed_blocks_later() {
    let short = limits()[0];
    let (mut packed, mut plain) = (ClosedRuns::default(), Vec::new());
    for step in 0..5 * BLOCK as i64 {
        // The one long run closes in the fourth block.
        let start_ms = if step == 3 * BLOCK as i64 + 7 {
            5
        } else {
            step
        };
        let run = LiquidityRun {
            start_ms,
            end_ms: Some(step + 1),
            ..short
        };
        packed.push_back(run);
        plain.push(run);
    }
    let block = BLOCK as i64;
    let windows = [
        (0, 10),
        // Ending just past where the second block starts.
        (0, block + 1),
        (block, 2 * block),
        (4 * block, 6 * block),
    ];
    for (after_ms, before_ms) in windows {
        let wanted = (plain.iter().copied())
            .filter(|run| run.end_ms > Some(after_ms) && run.start_ms < before_ms);
        assert!(
            packed.between(after_ms, before_ms).eq(wanted),
            "{after_ms}..{before_ms}"
        );
    }
}
