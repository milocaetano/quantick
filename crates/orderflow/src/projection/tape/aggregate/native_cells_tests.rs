//! Native cells read as one sequence however they are chunked, and a
//! continued pass shares the sealed chunks instead of copying them.
use rust_decimal::Decimal;

use super::NativeCells;
use crate::grouping::EffectiveGrouping;
use crate::history::{Aggression, AggressorSide};
use crate::interaction::{AggressionCluster, cluster_aggressions};

/// One cell a second, at the price `100 + index`, in window order.
pub(in crate::projection) fn cells(count: i64) -> Vec<AggressionCluster> {
    let prints: Vec<Aggression> = (0..count)
        .map(|index| Aggression {
            agg_id: index as u64,
            timestamp_ms: index * 1_000,
            price: Decimal::from(100 + index),
            quantity: Decimal::ONE,
            side: AggressorSide::Buy,
            generation: None,
        })
        .collect();
    let grouping = EffectiveGrouping {
        base_width: Decimal::ONE,
        multiple: 1,
        bucket_width: Decimal::ONE,
    };
    cluster_aggressions(&prints, &[], grouping, 0)
}

/// `all` passed through continued passes keeping `seals[i]` cells of the
/// previous publication and folding the next ones after them.
fn chunked(all: &[AggressionCluster], seals: &[usize]) -> NativeCells {
    let mut published =
        NativeCells::from(all[..seals.first().copied().unwrap_or(all.len())].to_vec());
    let mut through = 0;
    for window in seals.windows(2) {
        through = window[0];
        published =
            NativeCells::continued(&published, 0..through, all[through..window[1]].to_vec());
    }
    let last = seals.last().copied().unwrap_or(0);
    if seals.len() > 1 && last > through {
        published = NativeCells::continued(&published, 0..last, all[last..].to_vec());
    }
    published
}

#[test]
fn cells_read_alike_however_they_are_chunked() {
    let all = cells(40);
    let flat = NativeCells::from(all.clone());
    let window = |cell: &AggressionCluster| cell.first_timestamp_ms / 1_000;
    for (case, seals) in [
        ("one owned tail", vec![]),
        ("one sealed chunk", vec![10, 40]),
        ("shrinking chunks", vec![16, 24, 28, 30, 40]),
        ("growing chunks, compacted", vec![2, 4, 8, 16, 32, 40]),
        ("every cell its own pass", (1..=40).collect()),
    ] {
        let chunked = chunked(&all, &seals);
        assert_eq!(chunked, flat, "{case}: equal to the flat cells");
        assert_eq!(chunked.len(), 40, "{case}: length");
        assert!(chunked.iter().eq(&all), "{case}: iteration");
        assert!(chunked.iter().rev().eq(all.iter().rev()), "{case}: reverse");
        assert_eq!(chunked.first(), all.first(), "{case}: first");
        for split in [0, 1, 9, 10, 17, 39, 40] {
            let point = chunked.partition_point(|cell| window(cell) < split);
            assert_eq!(point, split as usize, "{case}: partition at {split}");
            let run = chunked.range(3..point);
            assert!(
                run.iter().eq(&all[3.min(point)..point]),
                "{case}: run to {split}"
            );
            assert_eq!(run, flat.range(3..point), "{case}: run equality to {split}");
        }
        let found = chunked.find(window, 17, Decimal::from(117));
        assert_eq!(found, Some(&all[17]), "{case}: find");
        assert_eq!(
            chunked.find(window, 17, Decimal::from(118)),
            None,
            "{case}: absent bucket"
        );
        let lens = chunked.chunk_lens();
        assert!(
            lens.windows(2).all(|pair| pair[0] > pair[1]),
            "{case}: compaction leaves strictly shrinking chunks, {lens:?}"
        );
    }
}

#[test]
fn a_cell_differing_anywhere_makes_the_cells_differ() {
    let all = cells(20);
    let chunked = chunked(&all, &[8, 12, 20]);
    for index in [0, 7, 8, 11, 12, 19] {
        let mut changed = all.clone();
        changed[index].quantity += Decimal::ONE;
        assert_ne!(chunked, NativeCells::from(changed), "cell {index} changed");
    }
    assert_ne!(
        chunked,
        NativeCells::from(all[..19].to_vec()),
        "one cell short"
    );
}

#[test]
fn two_consecutive_passes_share_every_sealed_chunk_below_the_older_seal() {
    let all = cells(30);
    let first = NativeCells::from(all[..20].to_vec());
    // The first continued pass seals 16 cells: cloned once, into one chunk.
    let older = NativeCells::continued(&first, 0..16, all[16..24].to_vec());
    // The next seals 4 more and shares the 16 below the older seal.
    let newer = NativeCells::continued(&older, 0..20, all[20..].to_vec());
    assert_eq!(older.chunk_lens(), vec![16]);
    assert_eq!(newer.chunk_lens(), vec![16, 4]);
    assert!(
        newer.shares_chunks_with(&older, 1),
        "the sealed chunk is shared"
    );
    assert!(
        std::ptr::eq(older.iter().next().unwrap(), newer.iter().next().unwrap()),
        "the same cell, not a copy"
    );
    assert!(newer.iter().eq(&all));
    // A front trim (eviction) moves an offset into the same allocation.
    let trimmed = NativeCells::continued(&newer, 5..20, Vec::new());
    assert!(trimmed.shares_chunks_with(&newer, 1), "trimmed, not copied");
    assert!(trimmed.iter().eq(&all[5..20]));
}
