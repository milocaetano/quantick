//! Stateful anchored studies over borrowed market evidence: [`RangeProfile`]
//! keeps its closed-bar fold and coverage, [`AnchoredAverage`] its indicator
//! kernel and rows. Engine and indicator kernels own the mathematics; inputs
//! borrow bars, ladders and revision identities, and the caller supplies the
//! work budget. Anchors, persistence and repaint stay with the caller.
pub mod average;
pub mod profile;
pub use average::{
    AnchoredAverage, AverageInputs, AverageOutput, AverageRequest, AvwapBand, AvwapCacheKey,
};
pub use profile::{
    FrvpCacheKey, FrvpEmpty, LevelPrices, ProfileInputs, ProfileOutput, ProfileRequest,
    RangeProfile,
};

#[cfg(test)]
mod consumer_tests;
