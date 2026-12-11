//! quantick-replay — recorded sessions, played back like a live feed.
//!
//! - [`format`](mod@format) — the tick file: `Date,Time,Price,Bid,Ask,Volume,Side` rows with
//!   a `#` metadata block, and precise reasons when a file is rejected.
//! - [`library`] — scanning a folder for playable sessions, reporting everything
//!   that is not one instead of silently skipping it.
//! - [`clock`] — the deterministic playhead: given elapsed time, which trades fall due.
//! - [`context`] — the sibling file of broker candles shown left of a recording.
//! - [`session`] — one loaded recording: a day's tape, its run-up, and optionally
//!   the session day before joined in front of its prints.
//! - [`download_selection`] — the days picked on the Get data calendar, the
//!   oldest-first download queue past days already on disk, and its progress.
//!
//! Like [`quantick_engine`], this crate is headless and deterministic: no UI, no
//! network, no async, and no wall-clock read. The playhead is *told* how much time
//! passed, so chart, backtest and bot share one code path.
//!
//! Layout on disk, one CSV per instrument-day:
//!
//! ```text
//! <replay folder>/
//!     WINJ26/
//!         20260316.csv
//!         20260317.csv
//! ```
//!
//! Columns are read by name; unknown ones are carried as notes rather than
//! rejected, so recorders may add columns without breaking older readers. Depth
//! (L2) is absent from version 1: it belongs in a sibling file per session.

// Panic hygiene, ahead of the workspace: crates/guards/panic-hygiene-baseline.txt.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

pub mod clock;
pub mod context;
pub mod deals;
pub mod download_selection;
pub mod format;
pub mod home;
pub mod library;
pub mod recorder;
#[cfg(test)]
mod scratch {
    quantick_test_support::scratch!();
}
pub mod session;

pub use clock::{Batch, PlaybackConfig, Playhead, SPEEDS};
pub use context::{ContextHeader, ContextSeries, context_path, parse_context, write_context};
pub use format::{
    FORMAT_HELP, FORMAT_NAME, FORMAT_VERSION, FormatError, FormatErrorKind, ParseOptions, Quote,
    UtcOffset,
};
pub use library::{Library, Problem, ProblemKind, SessionEntry, scan};
pub use session::{
    DayBeforeProblem, JoinedDay, MAX_DAY_BEFORE_GAP_DAYS, Session, SessionDate, SessionError,
    day_before_path,
};
