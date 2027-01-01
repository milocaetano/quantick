//! The replay transport and the replay folder on the wire: what
//! `replay.transport.set` asks of a replaying tab, and what
//! `replay.library.list` finds in the folder the replay browser reads.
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

pub const DAYS_LIST_CAPABILITY_ID: &str = "replay.days.list";

pub const DAY_FETCH_CAPABILITY_ID: &str = "replay.day.fetch";

/// The most days one answer carries, the newest kept.
pub const MAX_LISTED_DAYS: usize = 512;

/// Whose days of what.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DaysListInput {
    /// The provider's id.
    pub provider: String,
    /// The instrument, as the provider names it.
    pub symbol: String,
    /// Ask the source anew.
    #[serde(default)]
    pub again: bool,
    /// The `value` of a choice of `question`, asking anew with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

/// One day to download or play.
#[derive(Debug, Clone, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DayFetchInput {
    /// The provider's id.
    pub provider: String,
    /// The instrument, as the provider names it.
    pub symbol: String,
    /// `YYYY-MM-DD`.
    pub day: String,
    /// Play it: at once when saved, else once it lands.
    #[serde(default)]
    pub play: bool,
}

/// How far the look-up is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LookUpState {
    Asking,
    Ready,
    Failed,
}

/// One day the calendar offers.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct ListedDay {
    /// `YYYY-MM-DD`.
    pub day: String,
    /// Whether its file is in the replay folder.
    pub saved: bool,
}

/// How the last download goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    Downloading,
    Saved,
    Failed,
}

/// The last download asked for.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct DayDownload {
    pub symbol: String,
    /// Absent for several days picked on the page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day: Option<String>,
    pub state: DownloadState,
    /// How much has come, or why it failed.
    pub detail: String,
}

/// What is known of one provider's market.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ReplayDaysResult {
    pub provider: String,
    /// In the source's spelling once it has answered.
    pub symbol: String,
    pub state: LookUpState,
    /// The source's own words on a failed look-up.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// What the source asks, as JSON: `key`, `label` and `choices`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<serde_json::Value>,
    /// Oldest first.
    pub days: Vec<ListedDay>,
    /// How many days are known, listed or not.
    pub day_count: WireU64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub download: Option<DayDownload>,
    /// The recording being read off disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loading: Option<String>,
    /// What the page says under its buttons: `Saved, not played: ...`, or why
    /// a recording did not load.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}
