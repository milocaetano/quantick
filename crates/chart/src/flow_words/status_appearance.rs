//! Semantic status ink; the renderer converts the selected appearance token.
use quantick_appearance::Token;
use quantick_orderflow::engine::CaptureStatus;

pub fn status_token(status: &CaptureStatus) -> Token {
    match status {
        CaptureStatus::Live { .. } => Token::Buy,
        CaptureStatus::Connecting | CaptureStatus::Buffering | CaptureStatus::SnapshotFetching => {
            Token::Amber
        }
        CaptureStatus::Disabled => Token::TextMuted,
        CaptureStatus::Resyncing { .. }
        | CaptureStatus::Disconnected { .. }
        | CaptureStatus::Error
        | CaptureStatus::WorkerDown => Token::Warn,
    }
}
