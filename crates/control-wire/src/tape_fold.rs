//! The flow pane's view by the side it closes: the view a divider dragged to that
//! edge leaves, without the handle a drag leaves behind. An alias over
//! [`crate::tape_view_set`], with no state of its own.

use quantick_control::wire::WireU64;
use quantick_control_host::authority::{DURABLE, LAYOUT_PERMISSIONS};
use quantick_orderflow::LaneFold;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which side of the pane is closed to a rail.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TapeFold {
    /// Candles and tape side by side: the view `beside`.
    #[default]
    Open,
    /// The candles closed to a rail on the left: the view `tape`, tape only.
    Candles,
    /// The tape closed to a rail on the right: the view `candles`, the tape off.
    Tape,
}

impl From<TapeFold> for LaneFold {
    fn from(fold: TapeFold) -> Self {
        match fold {
            TapeFold::Open => Self::Open,
            TapeFold::Candles => Self::Candles,
            TapeFold::Tape => Self::Tape,
        }
    }
}

impl From<LaneFold> for TapeFold {
    fn from(fold: LaneFold) -> Self {
        match fold {
            LaneFold::Open => Self::Open,
            LaneFold::Candles => Self::Candles,
            LaneFold::Tape => Self::Tape,
        }
    }
}

crate::define_capability! {
    pub const TAPE_FOLD_CAPABILITY_ID: &str = "orderflow.tape.fold.set";
    input: struct TapeFoldInput {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        /// `open` shows both sides at the default width share, from any view.
        pub fold: TapeFold,
    },
    result: struct TapeFoldResult {
        pub tab_id: WireU64,
        pub pane_id: WireU64,
        pub fold: TapeFold,
        pub changed: bool,
    },
    spec: TAPE_FOLD = {
        module: quantick_control_host::authority::ORDERFLOW_MODULE_ID,
        title: "Close the tape or the candles",
        description: "Sets a flow pane's view by the side it closes, as dragging the divider to that edge does, an alias over orderflow.tape.view.set: candles closes the candles, which is tape only, tape closes the tape, which is the candles alone, open shows both at the default width share. Allowed from any view. A side this call closes keeps no handle at its edge, unlike one dragged shut; orderflow.tape.view.set beside reopens a dragged side at the size it had. Open also stands down the market-closed hold, as a click on a handle does. Presentation only: executions are untouched.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Stable tab and pane IDs select the pane; repeating a word has no further effect, and the result and orderflow.bubbles report the side closed.",
        ),
        posture: DURABLE,
    },
    documents: [],
}

impl TapeFoldInput {
    #[must_use]
    pub fn result(self, changed: bool) -> TapeFoldResult {
        TapeFoldResult {
            tab_id: self.tab_id,
            pane_id: self.pane_id,
            fold: self.fold,
            changed,
        }
    }
}

#[cfg(test)]
#[path = "tape_fold_tests.rs"]
mod tape_fold_tests;
