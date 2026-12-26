//! What a pane asks its window to open or apply, raised while the pane draws.
//!
//! Contract: a pane never opens a window surface itself. Its update, header
//! and axis gestures record a [`PaneAsk`] on the pane model (`Model::ask`);
//! the window takes them once a frame (`Model::take_asks`), right after the
//! pane drew, and carries each out on its owner. Indicator asks name the
//! slot; the window knows which pane asked.
use quantick_layers::ChartLayer;

/// One thing a pane asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneAsk {
    /// Open this indicator slot's settings dialog.
    IndicatorSettings(u64),
    /// Show or hide this indicator slot through the legend's path, so the
    /// layout mirrors it.
    HideIndicator(u64),
    /// Open the indicator library on the asking pane.
    IndicatorPicker,
    /// Switch this slot's mouse-following vertical line.
    IndicatorGuide { slot: u64, enabled: bool },
    /// Save the asking pane's drawings as they change (`true`), or hold them.
    DrawingAutosave(bool),
    /// The chart settings window on its Footprint tab.
    FootprintSettings,
    /// The flow pane's settings panel on the section that configures this layer.
    LayerTab(ChartLayer),
    /// The chart settings window on its Candles tab, for the asking pane.
    ChartSettings,
    /// Open or close the flow pane's settings panel.
    ToggleFlowSettings,
    /// The trading lock's Discipline window.
    Discipline,
}

#[cfg(test)]
#[path = "pane_ask_tests.rs"]
mod tests;
