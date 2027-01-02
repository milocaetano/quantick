//! The record icon: what colour it wears, and what its popover says and does.
//! The recording itself is owned by the tab's port; this only reads its status.

use quantick_replay::recording::RecordStatus;

use super::ToolbarAction;

/// One live tab's recording, as the toolbar reads it this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub tab: u64,
    pub status: RecordStatus,
    /// The market's feed can send an order book.
    pub book_feed: bool,
    pub reconnecting: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Stopped,
    Recording,
    Problem,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Start,
    Stop,
    OpenReplay,
}

impl Button {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start recording",
            Self::Stop => "Stop",
            Self::OpenReplay => "Open Replay",
        }
    }
}

/// What the popover shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    pub text: String,
    /// A muted line under the sentence.
    pub detail: Option<String>,
    pub button: Button,
}

impl Record {
    #[must_use]
    pub fn tone(&self) -> Tone {
        if self.status.error.is_some() {
            Tone::Problem
        } else if self.status.recording {
            Tone::Recording
        } else {
            Tone::Stopped
        }
    }

    /// `saw_recording`: the popover now open has shown this tab recording, so a
    /// stopped tab was just stopped. A recording that wrote no file has nothing
    /// to open.
    #[must_use]
    pub fn face(&self, saw_recording: bool) -> Face {
        let face = |text: &str, detail, button| Face {
            text: text.to_owned(),
            detail,
            button,
        };
        let status = &self.status;
        if let Some(error) = &status.error {
            let text = format!("Recording stopped: {error}");
            return face(&text, None, Button::Start);
        }
        if status.recording {
            let text = if self.reconnecting {
                "Recording continues by itself when data returns. The missing part stays marked."
            } else {
                "You will be able to replay this and test strategies on it."
            };
            let trades = match status.trades {
                1 => "1 trade recorded".to_owned(),
                count => format!("{count} trades recorded"),
            };
            return face(text, Some(trades), Button::Stop);
        }
        if saw_recording && status.file.is_some() {
            let text = "Your recording is in Replay, ready to watch.";
            return face(text, None, Button::OpenReplay);
        }
        let text = if self.book_feed {
            "Save the market now to replay it later and test strategies on it. \
             Keeps every trade and the order book."
        } else {
            "Save the market now to replay it later and test strategies on it. \
             Keeps every trade. This market sends no order book."
        };
        face(text, None, Button::Start)
    }

    /// The action a press of `button` asks for.
    #[must_use]
    pub fn press(&self, button: Button) -> ToolbarAction {
        let tab = self.tab;
        match button {
            Button::Start => ToolbarAction::Record { tab, start: true },
            Button::Stop => ToolbarAction::Record { tab, start: false },
            Button::OpenReplay => ToolbarAction::OpenReplay,
        }
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod record_tests;
