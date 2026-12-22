use super::*;
use crate::RestingSide;
use quantick_engine::Side;

const DOT_MS: i64 = 100;

impl TapeDotMemory {
    /// Let go of the sealed groups outside three windows around `view`, down
    /// to `max_cells`.
    pub(crate) fn trim_to(&mut self, view: TapeDotView, max_cells: usize) {
        self.sealed.trim(around(view), max_cells);
    }

    /// The chunks whose cells it remembers grouping.
    pub(crate) fn looked_up_chunks(&self) -> usize {
        self.sealed.read.len()
    }
}

fn fact(id: u64, at_ms: i64) -> Group {
    let price = Decimal::from(100);
    let mark = AggressionPrimitive {
        agg_id: id,
        agg_ids: vec![id],
        generation: None,
        side: Side::Buy,
        consumed_side: RestingSide::Ask,
        quantity: Decimal::ONE,
        buy_share: 1.0,
        live: true,
        price_bucket: price,
        price_span: Decimal::ONE,
        price,
        trade_count: 1,
        first_timestamp_ms: at_ms,
        last_timestamp_ms: at_ms,
        timestamp_quantity: Decimal::from(at_ms),
        matched_quantity: Decimal::ZERO,
        buy_quantity: Decimal::ONE,
        matched_fraction: 0.0,
        liquidity_event_ids: Vec::new(),
        x: 0.0,
        y: 0.0,
        size: 0.0,
        folded_marks: 0,
    };
    let key = NativeKey(window_start(at_ms, DOT_MS), price);
    Group::of(BTreeMap::from([(key, mark)]))
}

fn ids(groups: &SealedGroups, from_ms: i64, until_ms: i64) -> Vec<u64> {
    let groups = groups.between(from_ms, until_ms);
    groups
        .flat_map(|group| group.mark.agg_ids.clone())
        .collect()
}

/// A group across a chunk's edge is kept whole under its first window, and
/// a window that starts in the next chunk still finds it.
#[test]
fn a_group_across_an_edge_is_kept_whole_in_one_chunk() {
    let mut sealed = SealedGroups::default();
    let group = Group::merge(vec![fact(1, 29_900), fact(2, 30_000)]);
    sealed.insert(group, DOT_MS);
    assert_eq!(sealed.chunks.len(), 1);
    assert_eq!(ids(&sealed, 30_000, 60_000), [1, 2]);
    assert_eq!(ids(&sealed, 0, 29_999), [1, 2]);
    assert!(ids(&sealed, 30_100, 60_000).is_empty());
    sealed.insert(fact(3, 45_000), DOT_MS);
    sealed.read = [0, 30_000, 60_000].map(|at| (at, Arc::from([]))).into();
    let mut trimmed = sealed.clone();
    assert!(trimmed.trim((200_000, 230_000), 1));
    assert_eq!(ids(&trimmed, 0, 60_000), [3]);
    let read: Vec<i64> = trimmed.read.into_keys().collect();
    assert_eq!(read, [60_000], "the next chunk's cells are looked up again");
    sealed.evict_through(29_900, DOT_MS);
    assert_eq!(
        ids(&sealed, 0, 60_000),
        [3, 2],
        "eviction takes its prints only"
    );
}

/// Past the bound the chunks farthest from the window go first, on either
/// side, and those it reaches never do, whatever they hold.
#[test]
fn the_farthest_chunks_go_first_and_the_window_s_never() {
    let mut sealed = SealedGroups::default();
    for chunk in 0..10 {
        sealed.insert(fact(chunk, chunk as i64 * 30_000), DOT_MS);
        sealed.read.insert(chunk as i64 * 30_000, Arc::from([]));
    }
    let window = (120_000, 150_000);
    assert!(!sealed.trim(window, 10));
    assert!(sealed.trim(window, 5));
    assert_eq!(ids(&sealed, 0, 300_000), [2, 3, 4, 5, 6]);
    assert_eq!(sealed.read.len(), 5, "their cells are grouped again");
    assert!(sealed.trim(window, 0));
    assert_eq!(ids(&sealed, 0, 300_000), [4, 5]);
}
