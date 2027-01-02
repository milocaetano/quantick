//! The replay transport and the replay folder on the wire: what
//! `replay.transport.set` asks of a replaying tab, and what
//! `replay.library.list` finds in the folder the replay browser reads, plus
//! `replay.record.set`, which records a live tab into that folder.
//!
//! The transport is the bar under a replaying chart: play, pause, the speed
//! chips, the seek track and Space. A call sends the same command a click
//! sends to the tab's replay worker, which carries it out on its own tick, so
//! the answer says the command was queued, not where playback landed:
//! `session.replay` reads that back. The library is read, never changed; a
//! file in it is named relative to the folder, never by absolute path.
//!
//! Rate class: a human or an agent rehearsing a session. Never per trade.

use quantick_control::wire::{CanonicalDecimal, WireU64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const TRANSPORT_SET_CAPABILITY_ID: &str = "replay.transport.set";

pub const LIBRARY_LIST_CAPABILITY_ID: &str = "replay.library.list";

/// The most sessions one listing carries; the rest are counted, not sent.
pub const MAX_LISTED_SESSIONS: usize = 256;

/// The most problems one listing carries; the rest are counted, not sent.
pub const MAX_LISTED_PROBLEMS: usize = 64;

/// One command for the transport, as its bar offers it. A number is a
/// canonical decimal string, and the answer echoes it as the transport took
/// it: `"0.1"` comes back `"0.1"`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum TransportAction {
    /// Start playing; a session that already finished starts over.
    Play,
    /// Stop advancing, keeping the position.
    Pause,
    /// Play if paused, pause if playing: Space.
    Toggle,
    /// Jump back to the first print.
    Restart,
    /// Play at `x` times market speed; the position does not move.
    Speed {
        /// The multiple, within the speed range the capability's description
        /// states.
        x: CanonicalDecimal,
    },
    /// Jump to `f` of the session's own day, 0 the first print and 1 the
    /// last. The chart rebuilds every bar from the new position.
    SeekFraction {
        /// The fraction, from 0 to 1.
        f: CanonicalDecimal,
    },
}

/// Which tab, and what its transport should do. Omitted tab means the one
/// the trader is looking at.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransportSetInput {
    /// The tab's id, as `session.replay` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    /// What to do, by its `action` name.
    pub op: TransportAction,
}

/// The command was queued for the tab's replay worker.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct TransportSetResult {
    pub tab_id: WireU64,
    /// The command queued, its number as the transport took it: the decimal
    /// asked, rounded only past what the transport's precision holds.
    pub op: TransportAction,
    /// Always `true` on success: the worker takes it on its next tick, and
    /// `session.replay` reads where playback is then.
    pub queued: bool,
}

/// Nothing to choose: the folder is the one the replay browser reads.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryListInput {}

/// One playable session file.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct LibrarySession {
    /// The file, relative to the folder: `WINJ26/2026-03-16.csv`.
    pub file: String,
    /// The instrument, from the file's `# symbol=` line or its sub-folder.
    pub symbol: String,
    /// The session day, `YYYY-MM-DD`, when the file name follows the
    /// convention; absent rather than guessed when it does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub size_bytes: WireU64,
}

/// Something in the folder that cannot be played, and why.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct LibraryProblem {
    /// A stable token: `folder_missing`, `not_a_folder`, `no_sessions`,
    /// `needs_import`, `unreadable`, a header fault's own code, and so on.
    pub code: String,
    /// The file, relative to the folder; absent when the problem is the
    /// folder itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Whether it leaves the whole folder unusable rather than one file out.
    pub fatal: bool,
    /// What to change so it loads.
    pub advice: String,
}

/// What the folder holds, sessions sorted by instrument then day.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct LibraryListResult {
    pub sessions: Vec<LibrarySession>,
    /// How many sessions the scan found; more than listed when
    /// `sessions_truncated`, part of the folder when `scan_truncated`.
    pub session_count: WireU64,
    pub sessions_truncated: bool,
    pub problems: Vec<LibraryProblem>,
    pub problem_count: WireU64,
    pub problems_truncated: bool,
    /// The folder holds more entries than one scan looks at, so the counts
    /// cover part of it; a `scan_truncated` problem says so too.
    pub scan_truncated: bool,
}

pub const RECORD_SET_CAPABILITY_ID: &str = "replay.record.set";

/// What to do with a tab's recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecordOp {
    Start,
    Stop,
    Status,
}

/// Which tab, and what its recording should do. Omitted tab means the one the
/// trader is looking at.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordSetInput {
    /// The tab's id, as `session.replay` reports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab_id: Option<WireU64>,
    pub op: RecordOp,
}

/// Where the tab's recording stands; after a stop, what the ended one holds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct RecordSetResult {
    pub tab_id: WireU64,
    pub recording: bool,
    /// The tick file, once the first print or book image opened it; its book
    /// is the same name with `.book`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Live prints the feed delivered since the start.
    pub delivered: WireU64,
    /// Prints written so far; the writer trails `delivered` by a moment.
    pub trades: WireU64,
    /// Book images and changes written.
    pub book_events: WireU64,
    /// Holes marked in the tick file.
    pub holes: WireU64,
    /// Prints older than the one before them, which the file cannot hold.
    pub skipped: WireU64,
    /// A synchronized book is arriving; without one only prints are recorded.
    pub book: bool,
    /// Why writing stopped, when the disk refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

pub const DAY_FETCH_CAPABILITY_ID: &str = "replay.day.fetch";

/// The most days one answer carries, the newest kept.
pub const MAX_LISTED_DAYS: usize = 512;

/// Whose days of what, and which one to fetch.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DayFetchInput {
    /// The provider's id.
    pub provider: String,
    /// The instrument, as the provider names it.
    pub symbol: String,
    /// `YYYY-MM-DD`; absent to look the market's days up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<String>,
    /// Play `day`: at once when saved, else once it lands.
    #[serde(default)]
    pub play: bool,
    /// With `play`, open it paused.
    #[serde(default)]
    pub paused: bool,
}

/// What the page knows of one market.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct DayFetchResult {
    pub provider: String,
    /// In the source's spelling once it has answered.
    pub symbol: String,
    /// A look-up, a download or a load is running.
    pub busy: bool,
    /// `YYYY-MM-DD`, oldest first.
    pub days: Vec<String>,
    /// Those of `days` on disk.
    pub saved: Vec<String>,
    /// What the page says now, on one line.
    pub status: String,
}
