//! Installation policy for classified history prefix changes.
use super::{PrefixChange, PrefixInstallEffect};

impl PrefixChange {
    /// Align the pane before rebuilding indicators, without allocating a plan.
    pub fn install_effects(self) -> impl Iterator<Item = PrefixInstallEffect> {
        use PrefixInstallEffect::{
            RebuildIndicators, ShiftDrawings, ShiftIndicatorRows, ShiftViewport,
        };
        let effects = match self {
            Self::Unchanged => [None, None, None, None],
            Self::LeadOnly => [None, None, None, Some(RebuildIndicators)],
            Self::Replace { delta } => [
                Some(ShiftViewport(delta)),
                Some(ShiftDrawings(delta)),
                // Rows cannot shift backwards; shrinking waits for the rebuild.
                // Zero retains the executor's existing no-op alignment.
                usize::try_from(delta).ok().map(ShiftIndicatorRows),
                Some(RebuildIndicators),
            ],
        };
        effects.into_iter().flatten()
    }
}

#[cfg(test)]
#[path = "install_effects_tests.rs"]
mod install_effects_tests;
