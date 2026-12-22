//! The native tape's cells, shared between publications.
//!
//! Contract: a [`NativeCells`] is one sequence of cells in window order, read
//! as one list. It is stored as shared chunks, the cells an earlier
//! publication sealed, followed by an owned tail, the cells this pass folded.
//! A continued live pass shares the previous publication's chunks instead of
//! copying them, so each sealed cell is cloned once when it is sealed, not
//! once a delta. Chunk boundaries are bookkeeping, counted in cells and never
//! in time, and nothing reads them: equality, iteration and every index are
//! over the flattened sequence. Owned by the projection's live half
//! (`tape_reuse.rs`); the seal's lineage proof (`tape_seal.rs`) compares
//! shared chunks by address before it compares cells by value.

use std::ops::Range;
use std::sync::Arc;

use crate::interaction::AggressionCluster;

/// The native tape's cells in window order; see the module contract.
#[derive(Clone, Default)]
pub struct NativeCells {
    /// Sealed cells shared with earlier publications, oldest first.
    chunks: Vec<Chunk>,
    /// Cells this pass folded, after every chunk.
    tail: Vec<AggressionCluster>,
}

/// A view of one shared allocation: `cells[start..end]`. Trimming moves an
/// offset and never reallocates.
#[derive(Clone)]
struct Chunk {
    cells: Arc<[AggressionCluster]>,
    start: usize,
    end: usize,
}

impl Chunk {
    fn shared(cells: Arc<[AggressionCluster]>) -> Self {
        let end = cells.len();
        Self {
            cells,
            start: 0,
            end,
        }
    }

    fn view(&self) -> &[AggressionCluster] {
        &self.cells[self.start..self.end]
    }

    fn len(&self) -> usize {
        self.end - self.start
    }
}

impl NativeCells {
    /// How many cells there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.chunks.iter().map(Chunk::len).sum::<usize>() + self.tail.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty() && self.tail.is_empty()
    }

    /// The oldest cell.
    #[must_use]
    pub fn first(&self) -> Option<&AggressionCluster> {
        self.slices().find_map(<[AggressionCluster]>::first)
    }

    /// Every cell, oldest first.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &AggressionCluster> + Clone {
        self.slices().flatten()
    }

    /// The cells, cloned into one list.
    #[must_use]
    pub fn to_vec(&self) -> Vec<AggressionCluster> {
        self.iter().cloned().collect()
    }

    /// The cells as contiguous runs, oldest first; how they are cut carries
    /// no meaning.
    fn slices(&self) -> impl DoubleEndedIterator<Item = &[AggressionCluster]> + Clone {
        self.chunks
            .iter()
            .map(Chunk::view)
            .chain(std::iter::once(&self.tail[..]))
    }

    /// The index of the first cell `before` is false for, `before` being
    /// true for a prefix of the cells, as [`slice::partition_point`].
    pub fn partition_point(&self, before: impl Fn(&AggressionCluster) -> bool) -> usize {
        let mut offset = 0;
        for slice in self.slices() {
            match slice.last() {
                Some(last) if before(last) => offset += slice.len(),
                _ => return offset + slice.partition_point(&before),
            }
        }
        offset
    }

    /// The cells at `range` of the flattened sequence.
    #[must_use]
    pub fn range(&self, range: Range<usize>) -> CellRun<'_> {
        let end = range.end.min(self.len());
        CellRun {
            cells: self,
            start: range.start.min(end),
            end,
        }
    }

    /// The first cell whose `window` is `start` and whose price bucket is
    /// `bucket`, the cells being in `window` order.
    pub fn find(
        &self,
        window: impl Fn(&AggressionCluster) -> i64,
        start: i64,
        bucket: rust_decimal::Decimal,
    ) -> Option<&AggressionCluster> {
        let low = self.partition_point(|cell| window(cell) < start);
        self.range(low..usize::MAX)
            .iter()
            .take_while(|cell| window(cell) == start)
            .find(|cell| cell.price_bucket == bucket)
    }

    /// The cells of `previous` at `kept`, shared, followed by `fresh`.
    ///
    /// The kept chunks are shared by reference; the kept cells of its tail
    /// are cloned once into a new chunk, which is then merged with the
    /// chunks before it while it is at least as long as the one before
    /// (so a tape holds logarithmically many chunks).
    #[must_use]
    pub(in crate::projection) fn continued(
        previous: &Self,
        kept: Range<usize>,
        fresh: Vec<AggressionCluster>,
    ) -> Self {
        let mut chunks = Vec::with_capacity(previous.chunks.len() + 1);
        let mut offset = 0;
        for chunk in &previous.chunks {
            let (low, high) = (offset, offset + chunk.len());
            offset = high;
            let (from, to) = (kept.start.max(low), kept.end.min(high));
            if from < to {
                chunks.push(Chunk {
                    cells: Arc::clone(&chunk.cells),
                    start: chunk.start + (from - low),
                    end: chunk.start + (to - low),
                });
            }
        }
        let (from, to) = (
            kept.start.max(offset) - offset,
            kept.end
                .min(offset + previous.tail.len())
                .saturating_sub(offset),
        );
        if from < to {
            chunks.push(Chunk::shared(Arc::from(&previous.tail[from..to])));
            compact(&mut chunks);
        }
        Self {
            chunks,
            tail: fresh,
        }
    }

    /// The cells of `chunks`, shared, in window order.
    pub(in crate::projection) fn of_chunks(
        chunks: impl IntoIterator<Item = Arc<[AggressionCluster]>>,
    ) -> Self {
        let chunks = chunks.into_iter().filter(|cells| !cells.is_empty());
        Self {
            chunks: chunks.map(Chunk::shared).collect(),
            tail: Vec::new(),
        }
    }

    /// The shared allocations of cells built by [`Self::of_chunks`].
    pub(in crate::projection) fn shared(&self) -> impl Iterator<Item = &Arc<[AggressionCluster]>> {
        self.chunks.iter().map(|chunk| &chunk.cells)
    }

    /// The length of each shared chunk, oldest first.
    #[cfg(test)]
    fn chunk_lens(&self) -> Vec<usize> {
        self.chunks.iter().map(Chunk::len).collect()
    }

    /// Whether each of the first `chunks` chunks of both is the same
    /// allocation.
    #[cfg(test)]
    fn shares_chunks_with(&self, other: &Self, chunks: usize) -> bool {
        self.chunks.len() >= chunks
            && other.chunks.len() >= chunks
            && self.chunks[..chunks]
                .iter()
                .zip(&other.chunks[..chunks])
                .all(|(a, b)| Arc::ptr_eq(&a.cells, &b.cells))
    }
}

/// Merge the newest chunk into the one before while it is at least as long.
fn compact(chunks: &mut Vec<Chunk>) {
    while let [.., older, newest] = &chunks[..]
        && newest.len() >= older.len()
    {
        let mut cells = Vec::with_capacity(older.len() + newest.len());
        cells.extend_from_slice(older.view());
        cells.extend_from_slice(newest.view());
        chunks.truncate(chunks.len() - 2);
        chunks.push(Chunk::shared(Arc::from(cells)));
    }
}

impl From<Vec<AggressionCluster>> for NativeCells {
    fn from(tail: Vec<AggressionCluster>) -> Self {
        Self {
            chunks: Vec::new(),
            tail,
        }
    }
}

impl FromIterator<AggressionCluster> for NativeCells {
    fn from_iter<I: IntoIterator<Item = AggressionCluster>>(cells: I) -> Self {
        Self::from(cells.into_iter().collect::<Vec<_>>())
    }
}

impl std::fmt::Debug for NativeCells {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq for NativeCells {
    fn eq(&self, other: &Self) -> bool {
        self.range(0..usize::MAX) == other.range(0..usize::MAX)
    }
}

/// A contiguous run of a [`NativeCells`], by flattened index.
#[derive(Clone, Copy)]
pub struct CellRun<'a> {
    cells: &'a NativeCells,
    start: usize,
    end: usize,
}

impl<'a> CellRun<'a> {
    #[must_use]
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// The run's cells, oldest first.
    pub fn iter(self) -> impl Iterator<Item = &'a AggressionCluster> + Clone {
        self.slices().flatten()
    }

    /// The run as contiguous slices of its cells' storage.
    fn slices(self) -> impl Iterator<Item = &'a [AggressionCluster]> + Clone {
        let (start, end) = (self.start, self.end);
        let mut offset = 0;
        self.cells.slices().filter_map(move |slice| {
            let (low, high) = (offset, offset + slice.len());
            offset = high;
            let (from, to) = (start.max(low), end.min(high));
            (from < to).then(|| &slice[from - low..to - low])
        })
    }
}

impl PartialEq for CellRun<'_> {
    /// Equal when the cells are, cell for cell. Runs sharing a chunk compare
    /// that stretch by address, and only differing storage by value.
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        let (mut mine, mut theirs) = (self.slices(), other.slices());
        let (mut a, mut b): (&[AggressionCluster], &[AggressionCluster]) = (&[], &[]);
        loop {
            if a.is_empty() {
                match mine.next() {
                    Some(next) => a = next,
                    None => return true,
                }
                continue;
            }
            if b.is_empty() {
                match theirs.next() {
                    Some(next) => b = next,
                    None => return false,
                }
                continue;
            }
            let n = a.len().min(b.len());
            let ((a_head, a_rest), (b_head, b_rest)) = (a.split_at(n), b.split_at(n));
            if !(std::ptr::eq(a_head, b_head) || a_head == b_head) {
                return false;
            }
            (a, b) = (a_rest, b_rest);
        }
    }
}

impl std::fmt::Debug for CellRun<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

#[cfg(test)]
#[path = "native_cells_tests.rs"]
pub(in crate::projection) mod tests;
