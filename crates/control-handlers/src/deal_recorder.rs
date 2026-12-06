//! One tab's deal recorder, the REC control's owner, as
//! `feed.deal_recording.set` acts on it through
//! [`DealRecordingPort::deal_recorder`].
use quantick_engine::bar_selection::SelectionError;
use quantick_replay::recorder::{DealRecordingError, RecordingView};

/// The window's REC control: each tab's recorder. The record-by-default
/// setting the REC menu keeps is a Settings row, settled through
/// [`crate::settings::SettingsOwner`].
pub trait DealRecordingPort {
    /// The deal recorder of the tab at `index`, the REC control's owner;
    /// `None` when that tab is gone.
    fn deal_recorder(&mut self, index: usize) -> Option<&mut dyn DealRecorder>;
}

/// What an act on a tab's recorder refuses; nothing changed either way, and
/// the text is the reason the caller reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DealRefusal {
    /// The recorder's own refusal.
    Recorder(DealRecordingError),
    /// The focused pane's selector refused the `trades` rule the act asked
    /// it to show.
    Selector(SelectionError),
}

impl From<DealRecordingError> for DealRefusal {
    fn from(refusal: DealRecordingError) -> Self {
        Self::Recorder(refusal)
    }
}

impl From<SelectionError> for DealRefusal {
    fn from(refusal: SelectionError) -> Self {
        Self::Selector(refusal)
    }
}

impl std::fmt::Display for DealRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Recorder(refusal) => refusal.fmt(f),
            Self::Selector(refusal) => refusal.fmt(f),
        }
    }
}

/// One tab's deal recorder, as the REC control acts on it. Its names differ
/// from the tab's own methods, so an implementation that forwards to one
/// cannot fall back on itself.
pub trait DealRecorder {
    /// The tab plays a recorded session, not the live market.
    fn replaying(&self) -> bool;
    /// The market the tab shows.
    fn recorded_symbol(&self) -> &str;
    /// The recorder's view, as every chrome surface draws it; `None` on a
    /// feed with no counter and nothing loaded.
    fn recorder_view(&self) -> Option<RecordingView>;
    /// Load the recorded day at `index` of the view's days onto the chart.
    ///
    /// # Errors
    /// What the recorder or the focused pane's selector refuses.
    fn load_recorded_day(&mut self, index: usize) -> Result<(), DealRefusal>;
    /// Start recording, as the button does.
    ///
    /// # Errors
    /// What the recorder or the focused pane's selector refuses.
    fn start_recording(&mut self) -> Result<(), DealRefusal>;
    /// Stop recording, as the button does.
    ///
    /// # Errors
    /// What the focused pane's selector refuses.
    fn stop_recording(&mut self) -> Result<(), DealRefusal>;
}
