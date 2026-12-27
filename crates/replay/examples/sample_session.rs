//! Writes the computer-generated sample session in `examples/replay`:
//!
//! ```text
//! cargo run -p quantick-replay --example sample_session
//! ```
//!
//! A fixed seed and integer arithmetic: every run writes the same bytes, which
//! `tests/sample_session.rs` compares with the committed file.

use std::path::Path;

use quantick_engine::{Side, Trade};
use quantick_replay::format::{self, UtcOffset, WriteHeader};
use rust_decimal::Decimal;

pub const FOLDER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/replay");
pub const FILE: &str = "SYNTHETIC/20000101.csv";
pub const SYMBOL: &str = "SYNTHETIC";
pub const PRINTS: u64 = 6_000;

const SEED: u64 = 20_000_101;
/// 2000-01-01 12:00:00 UTC.
const START_MS: i64 = 946_728_000_000;
/// Prints between changes of pace and of the buyers' share.
const PHASE_PRINTS: u64 = 150;

/// Xorshift64.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % limit
    }
}

/// The whole file: about an hour of prints on a price grid of 1.
pub fn sample_session() -> String {
    let mut out = format::write_header(&WriteHeader {
        symbol: SYMBOL.to_string(),
        timezone: UtcOffset::UTC,
        side_source: "synthetic".to_string(),
        source: Some("generated, not market data".to_string()),
    });
    let mut random = Random(SEED);
    let mut timestamp_ms = START_MS;
    let mut bid: i64 = 1_000;
    let mut buy_percent = 50;
    let mut mean_gap_ms = 600;
    for index in 0..PRINTS {
        if index % PHASE_PRINTS == 0 {
            buy_percent = 35 + 15 * random.below(3);
            mean_gap_ms = 300 + 300 * random.below(3);
        }
        timestamp_ms += 1 + random.below(2 * mean_gap_ms) as i64;
        let buy = random.below(100) < buy_percent;
        if random.below(3) == 0 {
            bid += if buy { 1 } else { -1 };
        }
        let mut quantity = 1 + random.below(9);
        if random.below(40) == 0 {
            quantity += 50 + random.below(150);
        }
        let trade = Trade {
            agg_id: index + 1,
            timestamp_ms,
            price: Decimal::from(if buy { bid + 1 } else { bid }),
            quantity: Decimal::from(quantity),
            side: if buy { Side::Buy } else { Side::Sell },
        };
        format::write_trade(&mut out, &trade, None, UtcOffset::UTC);
    }
    out
}

fn main() -> std::io::Result<()> {
    std::fs::write(Path::new(FOLDER).join(FILE), sample_session())
}
