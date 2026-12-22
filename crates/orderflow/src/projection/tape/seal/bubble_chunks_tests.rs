use super::*;
use crate::projection::native_cells::tests::cells;
use crate::projection::tiers::aggression_primitive;
use crate::projection::{AggressionPrimitive, PastTape};

impl PastTape {
    /// The marks of its cells, unplaced.
    pub(crate) fn marks(&self) -> Vec<AggressionPrimitive> {
        let facts = self.projection.tape_facts.as_ref();
        let cells = facts.into_iter().flat_map(|facts| facts.clusters.iter());
        cells
            .map(|cell| aggression_primitive(cell.clone(), 0.0, 0.0, 0.0, true))
            .collect()
    }

    /// Its facts without the cells before `from_ms`.
    pub(crate) fn facts_from(&self, from_ms: i64) -> TapeFacts {
        let mut facts = (**self.projection.tape_facts.as_ref().unwrap()).clone();
        let kept = |cells: &Arc<[AggressionCluster]>| {
            let cells = cells.iter();
            (cells
                .filter(|cell| cell.first_timestamp_ms >= from_ms)
                .cloned())
            .collect()
        };
        facts.clusters = NativeCells::of_chunks(facts.clusters.shared().map(kept));
        facts
    }
}

/// A chunk is whole native windows, so no cell straddles two, and a window
/// is held in whole chunks.
#[test]
fn chunks_hold_whole_native_windows() {
    for (dot_ms, chunk_ms) in [
        (0, 30_000),
        (100, 30_000),
        (7_000, 35_000),
        (60_000, 60_000),
    ] {
        assert_eq!(bubble_chunk_ms(dot_ms), chunk_ms, "{dot_ms}");
    }
    assert_eq!(past_block_ms(15_000, 100), 30_000);
    assert_eq!(past_block_ms(60_001, 100), 90_000);
}

/// Past the bound the chunks read longest ago go, and never one the newest
/// read used.
#[test]
fn the_store_lets_go_of_the_chunks_read_longest_ago() {
    let history = LiquidityHistory::new(crate::HeatmapConfig::default());
    let level = |window_ms, reads: [u64; 2]| Level {
        key: TapeKey::of(&history, window_ms),
        ticks: 1,
        chunks: (reads.into_iter().zip([0, 30_000]))
            .map(|(read, from_ms)| {
                let chunk = Chunk {
                    cells: cells(2).into(),
                    coverage: Vec::new(),
                    read,
                };
                (from_ms, chunk)
            })
            .collect(),
        recorded: 0,
        late: BTreeSet::new(),
    };
    let mut store = BubbleChunks {
        levels: vec![level(100, [4, 2]), level(500, [1, 3])],
        reads: 4,
        folded: 0,
    };
    let kept = |store: &BubbleChunks| {
        let levels = store.levels.iter();
        (levels.flat_map(|level| level.chunks.values().map(|chunk| chunk.read))).collect::<Vec<_>>()
    };
    store.evict(8);
    assert_eq!(kept(&store), [4, 2, 1, 3]);
    store.evict(5);
    assert_eq!(kept(&store), [4, 3]);
    store.evict(0);
    assert_eq!(kept(&store), [4]);
}
