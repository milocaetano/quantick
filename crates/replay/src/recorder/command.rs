//! The REC control's actions, as the recorder executes them: what each one
//! does to the recording, and what it leaves the host to do — retain the
//! readings on every pane, switch the focused pane to `trades`, or reveal
//! the folder. The host owns the panes, the selector and the file browser.

use std::path::PathBuf;

use quantick_engine::DealSample;

use super::{DealRecorder, DealRecordingAction};

/// What an executed action leaves the host to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DealEffect {
    /// Readings that reach every pane: a start resumes today's file, a
    /// loaded day brings its own. Empty when the file held nothing.
    Retain(Vec<DealSample>),
    /// Cut the focused pane by `trades`, through the selector's own path.
    ShowAsTrades,
    /// Open the recording folder in the system's file browser.
    Reveal(PathBuf),
    /// The recorder settled it alone.
    Nothing,
}

impl DealRecorder {
    /// Execute what the REC control asked for at host time `now_ms`.
    pub fn execute(&mut self, action: DealRecordingAction, now_ms: i64) -> DealEffect {
        match action {
            DealRecordingAction::Start => DealEffect::Retain(self.start(now_ms)),
            DealRecordingAction::Stop => {
                self.stop();
                DealEffect::Nothing
            }
            DealRecordingAction::ShowAsTrades => DealEffect::ShowAsTrades,
            DealRecordingAction::OpenFolder => DealEffect::Reveal(self.dir.clone()),
            DealRecordingAction::LoadDay(index) => DealEffect::Retain(self.load_day(index)),
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
