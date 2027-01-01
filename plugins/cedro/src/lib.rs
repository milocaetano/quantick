//! Standalone Quantick market data provider plugin for Cedro Socket Crystal PRO (B3).

pub mod backfill_frames;
pub mod book;
pub mod book_clock;
pub mod book_hold;
pub mod cedro_client;
pub mod coalesce;
pub mod plugin_wire;
pub mod protocol;
pub mod quote;
pub mod replay;
pub mod take_over;
pub mod tape_journal;
pub mod time;
