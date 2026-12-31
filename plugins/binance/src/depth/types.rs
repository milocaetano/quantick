//! What a depth capture reports and the book it is checked against.

use std::collections::{BTreeMap, BTreeSet};

use quantick_plugin_protocol::Decimal;

use super::wire::DepthLevel;

/// Why a book is being rebuilt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepthResyncReason {
    SnapshotTooOld {
        snapshot_update_id: u64,
        first_update_id: u64,
        final_update_id: u64,
    },
    SequenceGap {
        expected_update_id: u64,
        first_update_id: u64,
        final_update_id: u64,
    },
    SnapshotAttemptsExhausted {
        attempts: u32,
    },
}

/// Where a capture stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepthStatus {
    Connecting,
    Buffering {
        capacity: usize,
    },
    SnapshotFetching {
        attempt: u32,
        buffered_updates: usize,
    },
    Synchronized {
        last_update_id: u64,
        bid_levels: usize,
        ask_levels: usize,
    },
    Resyncing {
        reason: DepthResyncReason,
    },
    Disconnected {
        error_class: &'static str,
    },
}

/// The venue's answer of at most `levels_per_side` levels a side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSnapshot {
    pub last_update_id: u64,
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
    pub levels_per_side: usize,
}

impl BookSnapshot {
    #[must_use]
    pub fn last_update_id(&self) -> u64 {
        self.last_update_id
    }
}

/// Absolute quantities changed by the updates `first..=final`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookDelta {
    pub first_update_id: u64,
    pub final_update_id: u64,
    /// The predecessor the venue names (USD-M), checked in place of the range.
    pub previous_update_id: Option<u64>,
    pub bids: Vec<DepthLevel>,
    pub asks: Vec<DepthLevel>,
}

impl BookDelta {
    #[must_use]
    pub fn first_update_id(&self) -> u64 {
        self.first_update_id
    }

    #[must_use]
    pub fn final_update_id(&self) -> u64 {
        self.final_update_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepthEvent {
    Status {
        symbol: String,
        generation: u64,
        status: DepthStatus,
    },
    Snapshot {
        symbol: String,
        generation: u64,
        observed_at_ms: i64,
        effective_at_ms: i64,
        price_step: Option<Decimal>,
        snapshot: BookSnapshot,
    },
    Update {
        symbol: String,
        generation: u64,
        event_time_ms: i64,
        delta: BookDelta,
    },
}

/// What the book refuses. It is rebuilt after any of these, never patched.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BookError {
    #[error("a delta before any snapshot")]
    NotInitialized,
    #[error(
        "update gap: expected {expected_update_id}, got [{first_update_id}, {final_update_id}]"
    )]
    SequenceGap {
        expected_update_id: u64,
        first_update_id: u64,
        final_update_id: u64,
    },
    #[error("update follows {got}, the book is at {expected}")]
    PreviousUpdateMismatch { expected: u64, got: u64 },
    #[error("price {price} listed twice on one side")]
    DuplicatePrice { price: Decimal },
    #[error("crossed book: bid {best_bid} at or above ask {best_ask}")]
    CrossedBook {
        best_bid: Decimal,
        best_ask: Decimal,
    },
}

/// Whether the delta was new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    Stale {
        final_update_id: u64,
        current_update_id: u64,
    },
    Applied {
        first_update_id: u64,
        final_update_id: u64,
        changed_levels: usize,
    },
}

/// The local book the venue's updates are proved against.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OrderBook {
    bids: BTreeMap<Decimal, Decimal>,
    asks: BTreeMap<Decimal, Decimal>,
    last_update_id: Option<u64>,
}

fn once_each(levels: &[DepthLevel]) -> Result<(), BookError> {
    let mut seen = BTreeSet::new();
    match levels.iter().find(|level| !seen.insert(level.price)) {
        Some(level) => Err(BookError::DuplicatePrice { price: level.price }),
        None => Ok(()),
    }
}

fn apply(side: &mut BTreeMap<Decimal, Decimal>, levels: &[DepthLevel]) -> usize {
    let mut changed = 0;
    for level in levels {
        if level.quantity.is_zero() {
            changed += usize::from(side.remove(&level.price).is_some());
        } else if side.insert(level.price, level.quantity) != Some(level.quantity) {
            changed += 1;
        }
    }
    changed
}

impl OrderBook {
    fn not_crossed(&self) -> Result<(), BookError> {
        match (self.bids.last_key_value(), self.asks.first_key_value()) {
            (Some((&best_bid, _)), Some((&best_ask, _))) if best_bid >= best_ask => {
                Err(BookError::CrossedBook { best_bid, best_ask })
            }
            _ => Ok(()),
        }
    }

    /// # Errors
    /// A price listed twice on a side, or a crossed book.
    pub fn install_snapshot(&mut self, snapshot: &BookSnapshot) -> Result<(), BookError> {
        once_each(&snapshot.bids)?;
        once_each(&snapshot.asks)?;
        let mut next = Self::default();
        apply(&mut next.bids, &snapshot.bids);
        apply(&mut next.asks, &snapshot.asks);
        next.not_crossed()?;
        next.last_update_id = Some(snapshot.last_update_id);
        *self = next;
        Ok(())
    }

    /// Apply one event. A hole leaves the book as it was; a book that came out
    /// crossed is discarded by the caller.
    ///
    /// # Errors
    /// See [`BookError`].
    pub fn apply_delta(&mut self, delta: &BookDelta) -> Result<ApplyOutcome, BookError> {
        once_each(&delta.bids)?;
        once_each(&delta.asks)?;
        let current = self.last_update_id.ok_or(BookError::NotInitialized)?;
        if delta.final_update_id <= current {
            return Ok(ApplyOutcome::Stale {
                final_update_id: delta.final_update_id,
                current_update_id: current,
            });
        }
        let expected_update_id = current.saturating_add(1);
        if let Some(got) = delta.previous_update_id {
            if got != current {
                return Err(BookError::PreviousUpdateMismatch {
                    expected: current,
                    got,
                });
            }
        } else if delta.first_update_id > expected_update_id {
            return Err(BookError::SequenceGap {
                expected_update_id,
                first_update_id: delta.first_update_id,
                final_update_id: delta.final_update_id,
            });
        }
        let changed_levels =
            apply(&mut self.bids, &delta.bids) + apply(&mut self.asks, &delta.asks);
        self.not_crossed()?;
        self.last_update_id = Some(delta.final_update_id);
        Ok(ApplyOutcome::Applied {
            first_update_id: delta.first_update_id,
            final_update_id: delta.final_update_id,
            changed_levels,
        })
    }

    #[must_use]
    pub fn last_update_id(&self) -> Option<u64> {
        self.last_update_id
    }

    #[must_use]
    pub fn bid_count(&self) -> usize {
        self.bids.len()
    }

    #[must_use]
    pub fn ask_count(&self) -> usize {
        self.asks.len()
    }

    /// The highest bid and its quantity.
    #[must_use]
    pub fn best_bid(&self) -> Option<DepthLevel> {
        let (&price, &quantity) = self.bids.last_key_value()?;
        Some(DepthLevel { price, quantity })
    }
}
