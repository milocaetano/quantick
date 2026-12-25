//! One cache's derived epoch: what it read, beside its own finer key.
//!
//! Contract: [`CacheEpoch::of`] is equal for a history in the same epoch
//! ([`LiquidityHistory::epoch`]: no snapshot, gap or regroup since) read
//! under the same settings, so a cache keyed on it rebuilds after any of
//! them without listing which. The settings are hashed through their
//! `Debug` text with a fixed hasher (FNV-1a), never a seeded one, so equal
//! settings hash equal on every run; a collision, one in 2^64, is the
//! price of not holding a copy. Owner: the projection caches that key on it.

use std::fmt::{self, Debug, Write as _};

use crate::LiquidityHistory;

/// A cache's history epoch and the hash of the settings it reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CacheEpoch {
    pub(crate) history: u64,
    pub(crate) settings: u64,
}

impl CacheEpoch {
    /// The epoch of a cache built now from `history` under `settings`.
    pub(crate) fn of(history: &LiquidityHistory, settings: &impl Debug) -> Self {
        Self {
            history: history.epoch(),
            settings: settings_hash(settings),
        }
    }
}

/// `settings`' `Debug` text, hashed without allocating it.
pub(crate) fn settings_hash(settings: &impl Debug) -> u64 {
    let mut hash = Fnv(0xcbf2_9ce4_8422_2325);
    // Writing into a hasher cannot fail.
    let _ = write!(hash, "{settings:?}");
    hash.0
}

/// FNV-1a over 64 bits.
struct Fnv(u64);

impl fmt::Write for Fnv {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "cache_epoch_tests.rs"]
mod tests;
