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

use quantick_control::registry::IdempotencyPolicy;
use quantick_control::wire::{CanonicalDecimal, WireU64};
use quantick_control_host::authority::{
    LAYOUT_PERMISSIONS, OBSERVE_PERMISSION_ID, READ, REPLAY_MODULE_ID, Spec, TRANSIENT,
};
use quantick_replay::clock::{MAX_SPEED, MIN_SPEED};
use quantick_replay::library::{MAX_DEPTH, MAX_FOLDER_NAMES, MAX_SCANNED_ENTRIES};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::spec_text::spec_text;
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, snapshot};
use crate::wire::session::REPLAY_SCOPE_ID;

pub const TRANSPORT_SET_CAPABILITY_ID: &str = "replay.transport.set";

pub const LIBRARY_LIST_CAPABILITY_ID: &str = "replay.library.list";

/// The most sessions one listing carries; the rest are counted, not sent.
pub const MAX_LISTED_SESSIONS: usize = 256;

/// The most problems one listing carries; the rest are counted, not sent.
pub const MAX_LISTED_PROBLEMS: usize = 64;

/// The tests that prove the transport call over a fake tab.
pub const TRANSPORT_TEST: &str = "every_transport_action_reaches_the_replaying_tab";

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

pub const TRANSPORT_SET: Spec = Spec {
    id: TRANSPORT_SET_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "Play, pause, speed up or seek a replay",
    description: spec_text!(
        Text(
            "Sends one command to a replaying tab's transport, as its bar's buttons, speed chips, seek track and Space do. `op.action` is `play`, `pause`, `toggle`, `restart`, `speed` with `x` from "
        ),
        Decimal(MIN_SPEED),
        Text(" to "),
        Decimal(MAX_SPEED),
        Text(
            ", or `seek_fraction` with `f` from 0 to 1; `x` and `f` are canonical decimal strings such as `\"2\"` or `\"0.5\"` (no trailing zeros), echoed as the transport took them. The worker takes it on its next tick, so the answer says it was queued; `session.replay` reads `playing`, `speed` and `progress` afterwards. A live tab is refused with details code `replay.not_active`, a speed or fraction out of range with `out_of_range`, and a full command queue with `replay.transport_busy`, which is retryable. Nothing changes on a refusal."
        ),
    ),
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Play, pause, speed and seek name the state they want, so a stale repeat lands where the first did; toggle flips whatever it finds. A seek rebuilds every bar of the chart from the new position, so a caller acting on a stale reading of the chart should read session.replay first.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

pub const LIBRARY_LIST: Spec = Spec {
    id: LIBRARY_LIST_CAPABILITY_ID,
    module: REPLAY_MODULE_ID,
    title: "List the replay folder",
    description: spec_text!(
        Text(
            "Scans the folder the replay browser reads, as its Scan does, and lists every playable session (file relative to the folder, symbol, day, size) and everything that cannot be played, each with a stable code and advice. The scan looks into sub-folders up to "
        ),
        Count(MAX_DEPTH),
        Text(" deep and at no more than "),
        Count(MAX_SCANNED_ENTRIES),
        Text(" entries, each folder's names in reverse order (no more than "),
        Count(MAX_FOLDER_NAMES),
        Text(
            " per folder); a folder holding more sets `scan_truncated` and adds a `scan_truncated` problem. At most "
        ),
        Count(MAX_LISTED_SESSIONS),
        Text(" sessions and "),
        Count(MAX_LISTED_PROBLEMS),
        Text(
            " problems are listed; the counts and truncation flags say how many there are. Changes nothing."
        ),
    ),
    permissions: &[OBSERVE_PERMISSION_ID, "observe.replay"],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// How a client reconciles an interrupted transport command: the replay
/// scope reads the playback it moved. On a live tab the call is refused and
/// the scope reads the tab as not replaying.
pub const READBACKS: &[Readback] = &[snapshot(
    TRANSPORT_SET_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    REPLAY_SCOPE_ID,
    "tabs[].session.playing, tabs[].session.speed, tabs[].session.progress",
    "the named tab's session reads the state asked for once the worker ticked: playing for play, paused for pause, the speed asked, progress near the fraction asked",
    &[TRANSPORT_TEST, EVERY_OPTIONAL_TEST],
)
.replays(
    1,
    Expect::Stays,
    r#"{"tab_id": {tab_id}, "op": {"action": "pause"}}"#,
)];
