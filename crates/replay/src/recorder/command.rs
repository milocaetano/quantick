//! The REC control's actions, as the recorder executes them: what each one
//! does to the recording, and what it leaves the host to do — retain the
//! readings on every pane, switch the focused pane to `trades`, or reveal
//! the folder. The host owns the panes, the selector and the file browser.

use std::path::PathBuf;

use quantick_engine::DealSample;

use super::{DealRecorder, DealRecordingAction, DealRecordingError};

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
            // The button loads and starts apart; a refusal here is the
            // recorder's line, as a refused start's is.
            DealRecordingAction::LoadDayAndStart(index) => {
                match self.load_day_and_start(index, now_ms) {
                    Ok(samples) => DealEffect::Retain(samples),
                    Err(refusal) => {
                        self.error = Some(refusal.to_string());
                        DealEffect::Nothing
                    }
                }
            }
        }
    }

    /// [`Self::execute`] for a caller that reads refusals as values: a start
    /// or a day load the recorder refuses is an error, not a line on the
    /// recorder's view. Every other action is [`Self::execute`]'s.
    pub fn try_execute(
        &mut self,
        action: DealRecordingAction,
        now_ms: i64,
    ) -> Result<DealEffect, DealRecordingError> {
        match action {
            DealRecordingAction::Start => self.start_checked(now_ms).map(DealEffect::Retain),
            DealRecordingAction::LoadDay(index) => {
                self.load_day_checked(index).map(DealEffect::Retain)
            }
            DealRecordingAction::LoadDayAndStart(index) => self
                .load_day_and_start(index, now_ms)
                .map(DealEffect::Retain),
            other => Ok(self.execute(other, now_ms)),
        }
    }

    /// Why a start would be refused before it opens a file, if it would.
    pub(super) fn start_refusal(&self) -> Option<DealRecordingError> {
        if !self.configured {
            return Some(DealRecordingError::NotConfigured);
        }
        (!self.available).then_some(DealRecordingError::CounterUnavailable)
    }

    /// The day at `index` loaded and a recording started, both or neither:
    /// a start refused up front loads nothing, and one whose file cannot be
    /// opened takes the day back off the loaded list before its readings
    /// reach a pane. The readings are the day's, then the resumed file's.
    fn load_day_and_start(
        &mut self,
        index: usize,
        now_ms: i64,
    ) -> Result<Vec<DealSample>, DealRecordingError> {
        if let Some(refusal) = self.start_refusal() {
            return Err(refusal);
        }
        let loaded_before = self.loaded_days.len();
        let mut samples = self.load_day_checked(index)?;
        match self.start_checked(now_ms) {
            Ok(resumed) => {
                samples.extend(resumed);
                Ok(samples)
            }
            Err(refusal) => {
                self.loaded_days.truncate(loaded_before);
                Err(refusal)
            }
        }
    }
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
