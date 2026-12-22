//! Which bar rule a run uses, in the vocabulary the chart already speaks.
//!
//! The configuration is the engine's [`BarConfiguration`] — `tick:100`, `volume:5`,
//! `dollar:500000`, `time:1m`, `imbalance:volume:2500` — so the spec a trader
//! reads off a tab is the spec they hand to a backtest, and both cut bars
//! through the same registered factory. This module owns only
//! the harness boundary: missing deal-counter data is refused, never invented.

pub use quantick_engine::BarSpec;
use quantick_engine::bar_registry::{
    BUILTIN_BARS, BarConfiguration, BarConfigurationError, BarRegistry,
};
use quantick_engine::bar_selection::BarInputAvailability;

/// Why a spec cannot be run here.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RunnableConfigurationError {
    /// Not a spec at all; the vocabulary's own reason.
    #[error("{0}")]
    Invalid(BarConfigurationError),
    /// A deal-count (`trades:N`) spec. It cuts on the venue's deal counter,
    /// which no exported session or replay tape carries yet, so it is refused,
    /// never approximated by a tick count.
    #[error("{} counts the venue's deal counter, which no exported session carries yet; the chart cuts it live and from its own recording", .0.to_config_string())]
    NeedsDealCounter(BarConfiguration),
}
/// Resolve a definition this harness can run.
pub fn parse_with_registry(
    registry: &BarRegistry,
    text: &str,
) -> Result<BarConfiguration, RunnableConfigurationError> {
    let config = registry
        .parse(text)
        .map_err(RunnableConfigurationError::Invalid)?;
    if BarInputAvailability::PRINTS
        .refusal(config.requirements())
        .is_some()
    {
        return Err(RunnableConfigurationError::NeedsDealCounter(config));
    }
    Ok(config)
}

/// The CLI keeps the resolved configuration through the actual runner.
pub fn parse_configuration(text: &str) -> Result<BarConfiguration, RunnableConfigurationError> {
    parse_with_registry(&BUILTIN_BARS, text)
}

#[cfg(test)]
#[path = "bars_tests.rs"]
mod bars_tests;
