//! Why an indicator or script call was refused, and the gate a numeric input
//! of the open script passes before control may set it: the words every
//! indicator family refuses with, shared by the handlers and the surfaces
//! that answer for them.
use quantick_control::error::{ControlError, codes};
use quantick_control_host::admission::known_error;

/// Why an indicator or script call was refused, so a caller branches on the
/// reason instead of parsing a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IndicatorRefusal {
    /// No open tab has the id, or the tab has no pane with it.
    UnknownTabOrPane,
    /// The addressed pane is gone.
    UnknownPane,
    /// The slot belongs to no indicator owner.
    UnknownOwner,
    /// The edit names no slot.
    MissingSlot,
    /// The indicator's view closed under the edit.
    ViewClosed,
    /// The native indicator found no slot to attach to.
    NotAttachable,
    /// The guide's target is no live non-price indicator.
    NoLiveIndicator,
    /// The slot is the trader's own; operators detach only their own.
    TradersOwn,
    /// The editor holds a different script, or none.
    ScriptNotOpen,
    /// The indicator settings dialog is open over the inputs.
    SettingsOpen,
    /// The script is not attached to the focused pane.
    NotAttached,
    /// The attached script's view has not loaded yet.
    NotLoaded,
    /// The source or the attached view carries errors.
    SourceErrors,
    /// Validation or the chart reload is still running.
    NotValidated,
    /// The layout keeps no inputs for the script.
    InputsUnavailable,
    /// The library holds no script by that id.
    UnknownLibraryScript,
    /// A lower layer refused in its own words: the request schema or
    /// the script library.
    Rejected(String),
}

impl IndicatorRefusal {
    /// Why, in the words the calls refuse with.
    #[must_use]
    pub fn reason(&self) -> &str {
        match self {
            Self::UnknownTabOrPane => "unknown tab or pane",
            Self::UnknownPane => "unknown pane",
            Self::UnknownOwner => "unknown indicator owner",
            Self::MissingSlot => "missing slot",
            Self::ViewClosed => "indicator view closed",
            Self::NotAttachable => "native indicator could not be attached",
            Self::NoLiveIndicator => {
                "the target must name a live non-price indicator reported by analysis.indicators"
            }
            Self::TradersOwn => {
                "that indicator is the trader's own; this tier detaches only what an operator attached"
            }
            Self::ScriptNotOpen => "open the attached script before editing its inputs",
            Self::SettingsOpen => "close indicator settings before editing inputs through control",
            Self::NotAttached => "script is not attached to the focused pane",
            Self::NotLoaded => "wait for the attached script to load",
            Self::SourceErrors => "repair source errors before editing inputs",
            Self::NotValidated => {
                "wait for current source validation and chart reload before editing inputs"
            }
            Self::InputsUnavailable => "script input persistence is unavailable",
            Self::UnknownLibraryScript => "unknown library script",
            Self::Rejected(reason) => reason,
        }
    }
}

/// What decides whether a numeric input of the open script may be set
/// through control, read off the editor and the focused pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumericInputGate<V> {
    pub script_open: bool,
    pub settings_open: bool,
    /// The editor's source has diagnostics.
    pub diagnostics: bool,
    pub view: ScriptView<V>,
}

/// The open script's view on the focused pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptView<V> {
    NotAttached,
    NotLoaded,
    Loaded {
        view: V,
        /// A failed reload left older code running.
        stale: bool,
        /// Validation and the chart reload have both settled.
        inputs_ready: bool,
    },
}

impl<V> NumericInputGate<V> {
    /// The loaded view, or the first refusal in the order a caller fixes them.
    ///
    /// # Errors
    ///
    /// The first of [`IndicatorRefusal::ScriptNotOpen`], `SettingsOpen`,
    /// `NotAttached`, `NotLoaded`, `SourceErrors` and `NotValidated` that holds.
    pub fn admit(self) -> Result<V, IndicatorRefusal> {
        if !self.script_open {
            return Err(IndicatorRefusal::ScriptNotOpen);
        }
        if self.settings_open {
            return Err(IndicatorRefusal::SettingsOpen);
        }
        let (view, stale, inputs_ready) = match self.view {
            ScriptView::NotAttached => return Err(IndicatorRefusal::NotAttached),
            ScriptView::NotLoaded => return Err(IndicatorRefusal::NotLoaded),
            ScriptView::Loaded {
                view,
                stale,
                inputs_ready,
            } => (view, stale, inputs_ready),
        };
        if stale || self.diagnostics {
            return Err(IndicatorRefusal::SourceErrors);
        }
        if !inputs_ready {
            return Err(IndicatorRefusal::NotValidated);
        }
        Ok(view)
    }
}

impl std::fmt::Display for IndicatorRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.reason())
    }
}

impl std::error::Error for IndicatorRefusal {}

impl From<IndicatorRefusal> for ControlError {
    fn from(refusal: IndicatorRefusal) -> Self {
        match refusal {
            IndicatorRefusal::TradersOwn => {
                known_error(codes::PERMISSION_DENIED, refusal.reason(), false)
            }
            refusal => ControlError::invalid_request(refusal.reason()),
        }
    }
}

#[cfg(test)]
#[path = "indicator_host_tests.rs"]
mod tests;
