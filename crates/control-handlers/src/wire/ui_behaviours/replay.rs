//! Replaying a recorded tape.
//!
//! Read [`super`] first: it says why the rows are written, how they are
//! joined, and what the drift guard does with them.

use super::{Mapping, Source, UiBehaviour};

/// Every row this family owns.
pub const ROWS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "replay.browser.open",
        title: "Open the market replay browser",
        reach: "window menu, Ctrl+R",
        keys: &[
            (Source::Hotkey, "REPLAY_SHORTCUT"),
            (Source::MenuEntry, "Market Replay…"),
        ],
        mapping: capability!("replay.browser.open"),
    },
    UiBehaviour {
        id: "replay.close",
        title: "Leave replay and go back to the live tape",
        reach: "window menu, while a tab is replaying",
        keys: &[(Source::MenuEntry, "Close Replay")],
        mapping: capability!("replay.close"),
    },
    UiBehaviour {
        id: "replay.transport.play_pause",
        title: "Play, pause or restart a replay",
        reach: "the transport bar's play, pause and back-to-start buttons; Space",
        keys: &[(
            Source::Authored,
            "transport bar buttons and the Space key the replay bar reads directly, not entries in an action enum",
        )],
        mapping: capability!("replay.transport.set"),
    },
    UiBehaviour {
        id: "replay.transport.speed",
        title: "Change how fast a replay plays",
        reach: "the transport bar's speed chips",
        keys: &[(
            Source::Authored,
            "speed chips the replay bar draws from the clock's speed list",
        )],
        mapping: capability!("replay.transport.set"),
    },
    UiBehaviour {
        id: "replay.transport.seek",
        title: "Jump to a point of the replayed session",
        reach: "dragging or clicking the transport bar's seek track",
        keys: &[(
            Source::Authored,
            "a pointer gesture on the seek track the replay bar handles directly",
        )],
        mapping: capability!("replay.transport.set"),
    },
    UiBehaviour {
        id: "replay.library.list",
        title: "See which sessions the replay folder holds",
        reach: "the replay browser's session list and its problems",
        keys: &[(
            Source::Authored,
            "rows of the replay browser's panel, not entries in an action enum",
        )],
        mapping: capability!("replay.library.list"),
    },
    UiBehaviour {
        id: "replay.format_help.open",
        title: "Read what a replay file has to look like",
        reach: "window menu, Help",
        keys: &[(Source::MenuEntry, "Replay file format…")],
        mapping: capability!("replay.format_help.open"),
    },
];
