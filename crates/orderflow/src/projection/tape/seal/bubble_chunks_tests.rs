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

impl BubbleChunks {
    /// A store of at most `max_cells` cells.
    pub(crate) fn bounded(max_cells: usize) -> Self {
        Self {
            max_cells,
            ..Self::default()
        }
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
    let chunks = [(4, 0), (2, 30_000), (1, 60_000), (3, 90_000)].map(|(read, from_ms)| {
        let chunk = Chunk {
            cells: cells(2).into(),
            coverage: Vec::new(),
            read,
        };
        (from_ms, chunk)
    });
    let mut store = BubbleChunks {
        level: Some(Level {
            key: TapeKey::of(&history, 100),
            ticks: 1,
            chunks: chunks.into(),
            recorded: 0,
            late: BTreeSet::new(),
        }),
        reads: 4,
        ..BubbleChunks::default()
    };
    for (max_cells, kept) in [(8, &[4, 2, 1, 3][..]), (5, &[4, 3]), (0, &[4])] {
        store.max_cells = max_cells;
        store.evict();
        let chunks = &store.level.as_ref().unwrap().chunks;
        let reads: Vec<u64> = chunks.values().map(|chunk| chunk.read).collect();
        assert_eq!(reads, kept, "{max_cells}");
    }
}

/// Once the eviction passes a chunk it is neither kept nor folded, and the
/// one it cut is folded over a bounded stretch of prints.
#[test]
fn an_evicted_chunk_is_neither_kept_nor_folded() {
    let mut history = LiquidityHistory::new(crate::HeatmapConfig {
        max_aggressions: 10,
        ..Default::default()
    });
    let mut chunks = BubbleChunks::default();
    let dots = VolumeDots {
        native_tape: true,
        tape_window_ms: 100,
        tape_level_ticks: 1,
        candle_level_ticks: 1,
        bars: Vec::new(),
        forming: None,
    };
    let mut read = |history: &LiquidityHistory| {
        let folded = std::cell::RefCell::new(Vec::new());
        let source = ChunkSource {
            history,
            dots: &dots,
            coverage: &[],
        };
        chunks.read(source, (0, 150_000), 120_000, 9, |span, reach| {
            folded.borrow_mut().push((span.0, reach));
            cells(1)
        });
        (folded.into_inner(), chunks.kept_cells())
    };
    for index in 0..10_u64 {
        history.record_aggression(&trade(index + 1, index as i64 * 15_000));
    }
    let (folded, kept) = read(&history);
    assert_eq!((folded.len(), kept), (5, 4));
    for index in 10..13_u64 {
        history.record_aggression(&trade(index + 1, 135_100 + index as i64));
    }
    assert_eq!(history.evicted_through_ms(), Some(30_000));
    let (folded, kept) = read(&history);
    let reach = LATE_PRINT_REACH_MS;
    assert_eq!(
        folded,
        [
            (30_000, Some(60_000 + reach)),
            (120_000, Some(150_000 + reach))
        ]
    );
    assert_eq!(kept, 2);
}

fn trade(agg_id: u64, timestamp_ms: i64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id,
        timestamp_ms,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}
