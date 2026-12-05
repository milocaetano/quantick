//! The native tape's own time frame: where its right edge is — live, or a
//! past instant — and how much market time it shows. The same state the
//! tape's wheel, drag and double click change.

use quantick_control::{
    error::ControlError,
    registry::IdempotencyPolicy,
    wire::{CanonicalDecimal, WireU64},
};
use quantick_control_host::authority::{LAYOUT_PERMISSIONS, Spec, TRANSIENT};
use quantick_control_host::wire::canonical_f32;
use quantick_orderflow::LaneWindow;
use quantick_orderflow::tape_view::TapeEnd;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::wire::chart::{MODULE_ID, SCOPE_ID};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, snapshot};

pub const TAPE_VIEW_CAPABILITY_ID: &str = "chart.tape_view.set";

/// Opacity, gamma and the size scales are UI floats in a small range; six
/// places is the resolution `health.rs` publishes its own metrics at.
pub const SETTING_DECIMAL_PLACES: u32 = 6;

/// How wide the live lane's window is, said the way the setting says it. An
/// `auto` window follows the recent bars' typical duration, so publishing one
/// resolved number would report a measurement as a setting.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LaneWindowSnapshot {
    /// `auto` or `fixed`.
    pub mode: String,
    /// Present for `auto`: `1.0` fits about one bar's worth of market time.
    #[schemars(extend("x-unit" = "ratio"))]
    pub zoom: Option<CanonicalDecimal>,
    /// Present for `fixed`: the exchange milliseconds shown in the band.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub fixed_ms: Option<i64>,
}

pub fn lane_window(window: LaneWindow) -> LaneWindowSnapshot {
    match window {
        LaneWindow::Auto { zoom } => LaneWindowSnapshot {
            mode: "auto".to_owned(),
            zoom: canonical_f32(zoom, SETTING_DECIMAL_PLACES),
            fixed_ms: None,
        },
        LaneWindow::Fixed { ms } => LaneWindowSnapshot {
            mode: "fixed".to_owned(),
            zoom: None,
            fixed_ms: Some(ms),
        },
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TapeViewInput {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// Where the right edge goes; absent keeps it.
    #[serde(default)]
    pub end: Option<TapeEndInput>,
    /// How much market time the tape shows; absent keeps it.
    #[serde(default)]
    pub window: Option<TapeWindowInput>,
    /// File the window as the asset's setting, as the tape header's selector
    /// and its window menu do: a double click on the tape then returns to it.
    /// Their rule too: `auto` while the tape follows the bars and the asset
    /// files following them changes nothing, so the zoom stays; the result
    /// reports the window in force. Without it the window is navigation, as
    /// the wheel's, and is never filed. Needs a window.
    #[serde(default)]
    pub file: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TapeEndInput {
    /// Pin the right edge to now again.
    Live,
    /// Hold the right edge at this instant. Clamped to the retained tape and
    /// to now; the result reports where it landed.
    Past {
        #[schemars(extend("x-unit" = "unix_milliseconds"))]
        end_unix_ms: i64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum TapeWindowInput {
    /// Follow the recent bars' typical duration again.
    Auto,
    /// Show this many exchange milliseconds.
    Fixed {
        #[schemars(extend("x-unit" = "milliseconds"))]
        ms: i64,
    },
}

impl TapeViewInput {
    /// The requested end and window. At least one is required, a fixed
    /// window is a positive duration, and filing names the window it files.
    pub fn request(&self) -> Result<(Option<TapeEnd>, Option<LaneWindow>), ControlError> {
        if self.end.is_none() && self.window.is_none() {
            return Err(ControlError::invalid_request(
                "a tape view call names an end, a window or both",
            ));
        }
        if self.file && self.window.is_none() {
            return Err(ControlError::invalid_request(
                "filing the tape window names the window to file",
            ));
        }
        let window = match self.window {
            None => None,
            Some(TapeWindowInput::Auto) => Some(LaneWindow::default()),
            Some(TapeWindowInput::Fixed { ms }) if ms > 0 => Some(LaneWindow::Fixed { ms }),
            Some(TapeWindowInput::Fixed { .. }) => {
                return Err(ControlError::invalid_request(
                    "a fixed tape window is a positive number of milliseconds",
                ));
            }
        };
        let end = self.end.as_ref().map(|end| match end {
            TapeEndInput::Live => TapeEnd::Live,
            TapeEndInput::Past { end_unix_ms } => TapeEnd::Past {
                end_ms: *end_unix_ms,
            },
        });
        Ok((end, window))
    }
}

/// The tape's time frame as a pane reports it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TapeViewSnapshot {
    /// The right edge is now. False while the tape is held in the past.
    pub follows_live: bool,
    /// The past instant the right edge is held at; absent while it follows
    /// live, where the edge is the moving tape clock.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub end_unix_ms: Option<i64>,
    pub window: LaneWindowSnapshot,
    /// The market time the tape shows now, resolved.
    #[schemars(extend("x-unit" = "milliseconds"))]
    pub window_ms: i64,
    /// First instant the retained tape is complete from: a past end cannot
    /// hold the window further back than half of it before this.
    #[schemars(extend("x-unit" = "unix_milliseconds"))]
    pub retained_from_unix_ms: Option<i64>,
}

impl TapeViewSnapshot {
    #[must_use]
    pub fn new(
        end: TapeEnd,
        window: LaneWindow,
        window_ms: i64,
        retained_from_ms: Option<i64>,
    ) -> Self {
        Self {
            follows_live: end.is_live(),
            end_unix_ms: end.past_ms(),
            window: lane_window(window),
            window_ms,
            retained_from_unix_ms: retained_from_ms,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct TapeViewResult {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    pub tape: TapeViewSnapshot,
}

/// Transient, as the registry has no conditional persistence: the description
/// names `file` as the one input that also saves.
pub const TAPE_VIEW: Spec = Spec {
    id: TAPE_VIEW_CAPABILITY_ID,
    module: MODULE_ID,
    title: "Move the native tape through time",
    description: "Holds the native tape's right edge at a past instant or pins it to live, and sets how much market time it shows. Transient by default: the window is navigation, as the wheel's, and nothing is saved. `file: true` is the one exception that saves: the window becomes the asset's setting, as the tape header's window selector and its window menu set it, written to disk while the asset save switch is on. Never moves the candles beside it.",
    permissions: LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Stable tab and pane IDs select one tape; the same end or window again is harmless, and the result reports the end after clamping.",
    ),
    posture: TRANSIENT,
    pagination: None,
};

pub const READBACKS: &[Readback] = &[snapshot(
    TAPE_VIEW_CAPABILITY_ID,
    IdempotencyPolicy::Optional,
    SCOPE_ID,
    "panes[].viewport.tape",
    "The target pane's tape reports the requested end (or live) and window.",
    &[
        EVERY_OPTIONAL_TEST,
        "the_tape_view_call_moves_the_tape_end_and_window_and_reads_them_back",
        "the_tape_window_selector_and_the_filing_call_are_one_setting",
    ],
)
.replays_stateful()];

/// Published schemas of the tape view.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "chart-tape-view-input-v1.schema.json",
            schema::<TapeViewInput>(),
        ),
        (
            "chart-tape-view-result-v1.schema.json",
            schema::<TapeViewResult>(),
        ),
    ]
}
