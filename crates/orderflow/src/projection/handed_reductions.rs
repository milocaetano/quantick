//! The reductions the settled half hands the live one, packed.
//!
//! Contract: a reduction comes out equal to the one put in, as long as no
//! print was matched to it yet, which is how the settled half hands them:
//! what follows from the rest of it is not stored. Kept in time order. A copy
//! shares every packed chunk, so a half that keeps what it was handed before
//! copies none of it.

use std::sync::Arc;

use quantick_orderflow_core::varint::{Reader, put, put_signed};
use rust_decimal::Decimal;

use crate::history::RestingSide;
use crate::interaction::{LiquidityEvent, LiquidityEvidence};

/// Reductions packed together.
const CHUNK: usize = 4_096;

const ASK: u8 = 1;
/// Nothing was left: no quantity follows for it.
const EMPTIED: u8 = 1 << 1;
/// The generation or a scale differs from the reduction before: all follow.
const NEW_SHAPE: u8 = 1 << 2;

/// What a reduction is packed against: the one before it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Last {
    generation: u64,
    /// Of the price, the quantity before and the quantity after.
    scales: [u32; 3],
    timestamp_ms: i64,
    price: i128,
}

/// At most [`CHUNK`] reductions.
#[derive(Debug)]
struct Packed {
    len: usize,
    bytes: Box<[u8]>,
}

impl Packed {
    fn new(events: &[LiquidityEvent]) -> Self {
        let mut bytes = Vec::with_capacity(events.len() * 28);
        let mut last = Last::default();
        for event in events {
            debug_assert!(event.matched_quantity.is_zero(), "matched before handed");
            let emptied = event.after.is_zero() && event.after.scale() == 0;
            let after_scale = if emptied {
                last.scales[2]
            } else {
                event.after.scale()
            };
            let next = Last {
                generation: event.generation,
                scales: [
                    event.price_bucket.scale(),
                    event.before.scale(),
                    after_scale,
                ],
                timestamp_ms: event.timestamp_ms,
                price: event.price_bucket.mantissa(),
            };
            let new_shape = (next.generation, next.scales) != (last.generation, last.scales);
            let flag = |set: bool, bit: u8| if set { bit } else { 0 };
            bytes.push(
                flag(event.side == RestingSide::Ask, ASK)
                    | flag(emptied, EMPTIED)
                    | flag(new_shape, NEW_SHAPE),
            );
            if new_shape {
                put(&mut bytes, next.generation.into());
                for scale in next.scales {
                    put(&mut bytes, scale.into());
                }
            }
            // Neither shrinks: one is a hash, the other a share whose
            // division would cost each read more than its bytes.
            bytes.extend(event.event_id.to_le_bytes());
            bytes.extend(event.fraction.to_le_bytes());
            let elapsed_ms = i128::from(next.timestamp_ms) - i128::from(last.timestamp_ms);
            put_signed(&mut bytes, elapsed_ms);
            put_signed(&mut bytes, next.price - last.price);
            put_signed(&mut bytes, event.before.mantissa());
            if !emptied {
                put_signed(&mut bytes, event.after.mantissa());
            }
            last = next;
        }
        Self {
            len: events.len(),
            bytes: bytes.into_boxed_slice(),
        }
    }

    fn events(&self) -> Unpack<'_> {
        Unpack {
            bytes: Reader::new(&self.bytes),
            last: Last::default(),
        }
    }
}

struct Unpack<'a> {
    bytes: Reader<'a>,
    last: Last,
}

impl Iterator for Unpack<'_> {
    type Item = LiquidityEvent;

    fn next(&mut self) -> Option<LiquidityEvent> {
        let (bytes, last) = (&mut self.bytes, &mut self.last);
        let [flags] = bytes.array()?;
        if flags & NEW_SHAPE != 0 {
            last.generation = bytes.number()? as u64;
            for scale in &mut last.scales {
                *scale = bytes.number()? as u32;
            }
        }
        let event_id = u64::from_le_bytes(bytes.array()?);
        let fraction = f32::from_le_bytes(bytes.array()?);
        last.timestamp_ms = (i128::from(last.timestamp_ms) + bytes.signed()?) as i64;
        last.price += bytes.signed()?;
        let [price_scale, before_scale, after_scale] = last.scales;
        let before = Decimal::from_i128_with_scale(bytes.signed()?, before_scale);
        let after = if flags & EMPTIED == 0 {
            Decimal::from_i128_with_scale(bytes.signed()?, after_scale)
        } else {
            Decimal::ZERO
        };
        Some(LiquidityEvent {
            event_id,
            generation: last.generation,
            side: if flags & ASK == 0 {
                RestingSide::Bid
            } else {
                RestingSide::Ask
            },
            price_bucket: Decimal::from_i128_with_scale(last.price, price_scale),
            timestamp_ms: last.timestamp_ms,
            before,
            after,
            removed: before - after,
            fraction,
            full_removal: after <= Decimal::ZERO,
            matched_quantity: Decimal::ZERO,
            matched_fraction: 0.0,
            evidence: LiquidityEvidence::DepthOnly,
        })
    }
}

/// The reductions of a chunk in `(after_ms, through_ms]`: never none.
#[derive(Debug, Clone)]
struct Part {
    chunk: Arc<Packed>,
    after_ms: i64,
    through_ms: i64,
}

impl Part {
    fn new(events: &[LiquidityEvent]) -> Option<Self> {
        Some(Self {
            after_ms: events.first()?.timestamp_ms.saturating_sub(1),
            through_ms: events.last()?.timestamp_ms,
            chunk: Arc::new(Packed::new(events)),
        })
    }

    fn events(&self) -> impl Iterator<Item = LiquidityEvent> {
        (self.chunk.events())
            .skip_while(|event| event.timestamp_ms <= self.after_ms)
            .take_while(|event| event.timestamp_ms <= self.through_ms)
    }

    /// Keep what is also in `(after_ms, through_ms]`; whether any is.
    fn narrow(&mut self, after_ms: i64, through_ms: i64) -> bool {
        if after_ms <= self.after_ms && through_ms >= self.through_ms {
            return true;
        }
        self.after_ms = self.after_ms.max(after_ms);
        self.through_ms = self.through_ms.min(through_ms);
        self.after_ms < self.through_ms && self.events().next().is_some()
    }
}

/// See the module contract.
#[derive(Debug, Clone, Default)]
pub struct HandedReductions {
    parts: Vec<Part>,
    /// The newest, fewer than [`CHUNK`], not packed yet.
    open: Arc<Vec<LiquidityEvent>>,
}

impl PartialEq for HandedReductions {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl From<Vec<LiquidityEvent>> for HandedReductions {
    fn from(events: Vec<LiquidityEvent>) -> Self {
        let mut handed = Self::default();
        handed.extend(events);
        handed
    }
}

impl HandedReductions {
    pub fn iter(&self) -> impl Iterator<Item = LiquidityEvent> {
        (self.parts.iter().flat_map(Part::events)).chain(self.open.iter().cloned())
    }

    /// Bytes held, shared chunks included.
    #[must_use]
    pub fn bytes(&self) -> usize {
        let packed = self.parts.iter().map(|part| part.chunk.bytes.len());
        packed.sum::<usize>() + size_of_val(self.open.as_slice())
    }

    /// The reductions at or after `from_ms`.
    #[must_use]
    pub(crate) fn since(&self, from_ms: i64) -> Vec<LiquidityEvent> {
        let first = (self.parts).partition_point(|part| part.through_ms < from_ms);
        let parts = &self.parts[first..];
        let most = parts.iter().map(|part| part.chunk.len).sum::<usize>() + self.open.len();
        let mut events = Vec::with_capacity(most);
        for part in parts {
            events.extend((part.events()).skip_while(|event| event.timestamp_ms < from_ms));
        }
        let skip = (self.open).partition_point(|event| event.timestamp_ms < from_ms);
        events.extend_from_slice(&self.open[skip..]);
        events
    }

    /// Add `events`, which follow every reduction held, in time order.
    pub(crate) fn extend(&mut self, events: Vec<LiquidityEvent>) {
        if events.is_empty() {
            return;
        }
        let open = Arc::make_mut(&mut self.open);
        for event in events {
            open.push(event);
            if open.len() == CHUNK {
                self.parts.extend(Part::new(open));
                open.clear();
            }
        }
    }

    /// Forget the reductions at or before `after_ms`.
    pub(crate) fn drop_through(&mut self, after_ms: i64) {
        *self = self.between(after_ms, i64::MAX);
    }

    /// Add `events`, which precede every reduction held, in time order.
    pub(crate) fn prepend(&mut self, events: Vec<LiquidityEvent>) {
        let front = events.chunks(CHUNK).filter_map(Part::new);
        self.parts.splice(0..0, front);
    }

    /// The reductions in `(after_ms, through_ms]`, sharing every chunk.
    #[must_use]
    pub(crate) fn between(&self, after_ms: i64, through_ms: i64) -> Self {
        let first = (self.parts).partition_point(|part| part.through_ms <= after_ms);
        let parts = (self.parts[first..].iter())
            .take_while(|part| part.after_ms < through_ms)
            .cloned()
            .filter_map(|mut part| part.narrow(after_ms, through_ms).then_some(part))
            .collect();
        let from = (self.open).partition_point(|event| event.timestamp_ms <= after_ms);
        let to = (self.open).partition_point(|event| event.timestamp_ms <= through_ms);
        let open = if (from, to) == (0, self.open.len()) {
            Arc::clone(&self.open)
        } else {
            Arc::new(self.open[from..to.max(from)].to_vec())
        };
        Self { parts, open }
    }
}

#[cfg(test)]
#[path = "handed_reductions_tests.rs"]
mod handed_reductions_tests;
