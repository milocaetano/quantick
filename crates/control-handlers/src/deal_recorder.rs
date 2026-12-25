//! One tab's deal recorder, the REC control's owner, as
//! `feed.deal_recording.set` acts on it through
//! [`DealRecordingPort::deal_recorder`].
use quantick_replay::recorder::{DealRecordingAction, DealRecordingError, RecordingView};

/// The window's REC control: each tab's recorder. The record-by-default
/// setting the REC menu keeps is a Settings row, settled through
/// [`crate::settings::SettingsOwner`].
pub trait DealRecordingPort {
    /// The deal recorder of the tab at `index`, the REC control's owner;
    /// `None` when that tab is gone.
    fn deal_recorder(&mut self, index: usize) -> Option<&mut dyn DealRecorder>;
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
    /// Carry out `action`, the recorder's own command, as the button does,
    /// at `now_ms`; a refusal changes nothing and is returned rather than
    /// drawn.
    ///
    /// # Errors
    /// What the recorder refuses.
    fn act_on_recorder(
        &mut self,
        action: DealRecordingAction,
        now_ms: i64,
    ) -> Result<(), DealRecordingError>;
}
