//! Closed runs in market order, packed: about ten bytes each where a
//! [`LiquidityRun`] takes 72.
//!
//! Contract: what goes in comes out equal, whatever its fields hold; a small
//! number only takes fewer bytes than a large one. Runs are read oldest
//! first. A full block of [`BLOCK`] runs is packed once and unpacked by each
//! read that reaches it; the newest runs, and those of the oldest block while
//! it is being evicted, are held as they are.

use super::*;

/// Runs packed together: a read unpacks from a block's first run on.
const BLOCK: usize = 256;

const ASK: u8 = 1;
const LEFT_VIEW: u8 = 1 << 1;
const OPEN: u8 = 1 << 2;
/// The generation or a scale differs from the run before: all three follow.
const NEW_SHAPE: u8 = 1 << 3;

/// Seven bits a byte, the lowest first; the high bit says more follow.
fn put(bytes: &mut Vec<u8>, mut value: u128) {
    while value > 0x7f {
        bytes.push(value as u8 | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

/// A signed `value`, small either side of zero.
fn put_signed(bytes: &mut Vec<u8>, value: i128) {
    put(bytes, ((value << 1) ^ (value >> 127)) as u128);
}

/// [`BLOCK`] packed runs.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    /// The end of its last run, its latest.
    end_ms: i64,
    /// The earliest start of its runs: a window ending by then wants none.
    start_ms: i64,
    bytes: Box<[u8]>,
}

/// A run as its block holds it: its times are read before the two decimals
/// are built, so a read passes over a run it does not want cheaply.
#[derive(Clone, Copy, Default)]
struct Raw {
    flags: u8,
    generation: u64,
    price_scale: u32,
    quantity_scale: u32,
    price: i128,
    quantity: i128,
    start_ms: i64,
    /// An open run's is its start: what the next run is read against.
    end_ms: i64,
}

impl Raw {
    fn closed_at(&self) -> Option<i64> {
        (self.flags & OPEN == 0).then_some(self.end_ms)
    }

    fn run(self) -> LiquidityRun {
        LiquidityRun {
            generation: self.generation,
            side: if self.flags & ASK == 0 {
                RestingSide::Bid
            } else {
                RestingSide::Ask
            },
            price_bucket: Decimal::from_i128_with_scale(self.price, self.price_scale),
            quantity: Decimal::from_i128_with_scale(self.quantity, self.quantity_scale),
            start_ms: self.start_ms,
            end_ms: self.closed_at(),
            left_view: self.flags & LEFT_VIEW != 0,
        }
    }
}

/// Reads a block's runs in order, each from what changed since the last.
struct Unpack<'a> {
    bytes: std::slice::Iter<'a, u8>,
    last: Raw,
}

impl Unpack<'_> {
    fn number(&mut self) -> Option<u128> {
        let (mut value, mut shift) = (0, 0);
        loop {
            let byte = *self.bytes.next()?;
            value |= u128::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
    }

    fn signed(&mut self) -> Option<i128> {
        let value = self.number()?;
        Some((value >> 1) as i128 ^ -((value & 1) as i128))
    }
}

impl Iterator for Unpack<'_> {
    type Item = Raw;

    fn next(&mut self) -> Option<Raw> {
        let flags = *self.bytes.next()?;
        let mut run = self.last;
        run.flags = flags;
        if flags & NEW_SHAPE != 0 {
            run.generation = self.number()? as u64;
            run.price_scale = self.number()? as u32;
            run.quantity_scale = self.number()? as u32;
        }
        run.end_ms = (i128::from(run.end_ms) + self.signed()?) as i64;
        run.start_ms = (i128::from(run.end_ms) - self.signed()?) as i64;
        run.price += self.signed()?;
        run.quantity = self.signed()?;
        self.last = run;
        Some(run)
    }
}

impl Block {
    fn pack(runs: &[LiquidityRun]) -> Self {
        let mut bytes = Vec::with_capacity(runs.len() * 12);
        // What the first run is read against: all zero.
        let mut last = LiquidityRun {
            generation: 0,
            side: RestingSide::Bid,
            price_bucket: Decimal::ZERO,
            quantity: Decimal::ZERO,
            start_ms: 0,
            end_ms: Some(0),
            left_view: false,
        };
        let mut last_end_ms = 0;
        for run in runs {
            let shape = |run: &LiquidityRun| {
                let scales = (run.price_bucket.scale(), run.quantity.scale());
                (run.generation, scales)
            };
            let new_shape = shape(run) != shape(&last);
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            bytes.push(
                flag(run.side == RestingSide::Ask, ASK)
                    | flag(run.left_view, LEFT_VIEW)
                    | flag(run.end_ms.is_none(), OPEN)
                    | flag(new_shape, NEW_SHAPE),
            );
            if new_shape {
                put(&mut bytes, run.generation.into());
                put(&mut bytes, run.price_bucket.scale().into());
                put(&mut bytes, run.quantity.scale().into());
            }
            let end_ms = run.end_ms.unwrap_or(run.start_ms);
            put_signed(&mut bytes, i128::from(end_ms) - i128::from(last_end_ms));
            put_signed(&mut bytes, i128::from(end_ms) - i128::from(run.start_ms));
            let price = run.price_bucket.mantissa() - last.price_bucket.mantissa();
            put_signed(&mut bytes, price);
            put_signed(&mut bytes, run.quantity.mantissa());
            (last, last_end_ms) = (*run, end_ms);
        }
        Self {
            end_ms: last_end_ms,
            start_ms: runs
                .iter()
                .map(|run| run.start_ms)
                .min()
                .unwrap_or_default(),
            bytes: bytes.into_boxed_slice(),
        }
    }

    fn raw(&self) -> Unpack<'_> {
        Unpack {
            bytes: self.bytes.iter(),
            last: Raw::default(),
        }
    }

    fn runs(&self) -> impl Iterator<Item = LiquidityRun> {
        self.raw().map(Raw::run)
    }
}

/// See the module contract.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ClosedRuns {
    /// What is left of the oldest block.
    oldest: VecDeque<LiquidityRun>,
    blocks: VecDeque<Block>,
    /// Fewer than [`BLOCK`].
    newest: Vec<LiquidityRun>,
    /// Bytes `blocks` holds, their own fields included.
    packed_bytes: usize,
}

impl ClosedRuns {
    pub(crate) fn push_back(&mut self, run: LiquidityRun) {
        self.newest.push(run);
        if self.newest.len() == BLOCK {
            let block = Block::pack(&self.newest);
            self.newest.clear();
            self.packed_bytes += size_of::<Block>() + block.bytes.len();
            self.blocks.push_back(block);
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<LiquidityRun> {
        self.unpack_oldest();
        self.oldest.pop_front()
    }

    /// When the oldest run ended.
    pub(super) fn front_end_ms(&mut self) -> Option<i64> {
        self.unpack_oldest();
        self.oldest.front().and_then(|run| run.end_ms)
    }

    /// When the newest run ended.
    pub(super) fn last_end_ms(&self) -> Option<i64> {
        let packed = || self.blocks.back().map(|block| block.end_ms);
        let oldest = || self.oldest.back().and_then(|run| run.end_ms);
        let newest = self.newest.last().and_then(|run| run.end_ms);
        newest.or_else(packed).or_else(oldest)
    }

    fn unpack_oldest(&mut self) {
        if !self.oldest.is_empty() {
            return;
        }
        if let Some(block) = self.blocks.pop_front() {
            self.packed_bytes -= size_of::<Block>() + block.bytes.len();
            self.oldest.extend(block.runs());
        } else {
            self.oldest.extend(self.newest.drain(..));
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.oldest.len() + self.blocks.len() * BLOCK + self.newest.len()
    }

    /// How many of the runs ended at or before `ms`: at most one block is
    /// unpacked.
    pub(super) fn ended_by(&self, ms: i64) -> usize {
        let ended = |run: &LiquidityRun| run.end_ms.is_some_and(|end_ms| end_ms <= ms);
        let block = self.blocks.partition_point(|block| block.end_ms <= ms);
        if block == 0 {
            let oldest = self.oldest.partition_point(ended);
            if oldest < self.oldest.len() {
                return oldest;
            }
        }
        let rest = match self.blocks.get(block) {
            Some(next) => (next.raw())
                .take_while(|run| run.closed_at().is_some_and(|end_ms| end_ms <= ms))
                .count(),
            None => self.newest.partition_point(ended),
        };
        self.oldest.len() + block * BLOCK + rest
    }

    /// Bytes of the runs held, spare capacity left out.
    pub(super) fn bytes(&self) -> usize {
        self.packed_bytes + (self.oldest.len() + self.newest.len()) * size_of::<LiquidityRun>()
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The runs from the `from`th oldest on.
    pub(crate) fn since(&self, from: usize) -> impl Iterator<Item = LiquidityRun> {
        let packed = from.saturating_sub(self.oldest.len());
        let block = (packed / BLOCK).min(self.blocks.len());
        self.read(from, block, packed - block * BLOCK)
    }

    /// The runs that ended after `after_ms` and started before `before_ms`.
    /// Whole blocks ending earlier or starting later are never unpacked, and
    /// no decimal is built for a run left out.
    pub(super) fn between(
        &self,
        after_ms: i64,
        before_ms: i64,
    ) -> impl Iterator<Item = LiquidityRun> {
        let block = self
            .blocks
            .partition_point(|block| block.end_ms <= after_ms);
        let oldest = if block > 0 { self.oldest.len() } else { 0 };
        let wanted = move |start_ms: i64, end_ms: Option<i64>| {
            start_ms < before_ms && end_ms.is_none_or(|end_ms| end_ms > after_ms)
        };
        let held = move |run: &LiquidityRun| wanted(run.start_ms, run.end_ms);
        let reaching = (self.blocks.range(block..)).filter(move |block| block.start_ms < before_ms);
        let packed = (reaching.flat_map(Block::raw))
            .filter(move |run| wanted(run.start_ms, run.closed_at()))
            .map(Raw::run);
        (self.oldest.iter().skip(oldest).copied().filter(held))
            .chain(packed)
            .chain(self.newest.iter().copied().filter(held))
    }

    /// Past the first `oldest` of the oldest runs, then past `skipped` runs
    /// from block `block` on.
    fn read(
        &self,
        oldest: usize,
        block: usize,
        skipped: usize,
    ) -> impl Iterator<Item = LiquidityRun> {
        let packed = self.blocks.range(block..).flat_map(Block::runs);
        let tail = packed.chain(self.newest.iter().copied()).skip(skipped);
        self.oldest.iter().skip(oldest).copied().chain(tail)
    }
}

#[cfg(test)]
#[path = "packed_tests.rs"]
mod packed_tests;
