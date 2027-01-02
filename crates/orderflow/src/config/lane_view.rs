//! The flow pane's three views, a layer over the lane's two switches.
//!
//! The screen calls the candles side the Trail. [`LaneView`] is not a third
//! switch: it is the lane's `enabled` and `tape_only` read together, and a side
//! closed by dragging the divider is this same view. Back beside the candles a
//! switch or [`LiveLaneStyle::set_view`] returns a side dragged shut at the size
//! it had; any other way but a hand's drag, and any other side, opens at the
//! default width ([`LiveLaneStyle::open_beside`]).

use super::lane::{DEFAULT_LIVE_LANE_SHARE, LiveLaneStyle};
use super::lane_fold::LaneFold;

/// What the flow pane shows: never stored, always [`LiveLaneStyle::view`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneView {
    /// Candles and tape side by side, split at the lane's share.
    Beside,
    /// The candles alone: the tape is switched off.
    CandlesOnly,
    /// The tape alone: no candle and no candle layer is drawn.
    TapeOnly,
}

/// One of the two sides of the flow pane, as its header's switches name them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneSide {
    /// The candles side.
    Trail,
    Tape,
}

impl LaneView {
    #[must_use]
    pub fn shows(self, side: LaneSide) -> bool {
        match (self, side) {
            (Self::Beside, _)
            | (Self::CandlesOnly, LaneSide::Trail)
            | (Self::TapeOnly, LaneSide::Tape) => true,
            (Self::CandlesOnly, LaneSide::Tape) | (Self::TapeOnly, LaneSide::Trail) => false,
        }
    }

    /// The view with `side` switched the other way, or `None` when it is the
    /// last side showing: the pane is never left with nothing on it.
    #[must_use]
    pub fn toggled(self, side: LaneSide) -> Option<Self> {
        match (self, side) {
            (Self::Beside, LaneSide::Trail) => Some(Self::TapeOnly),
            (Self::Beside, LaneSide::Tape) => Some(Self::CandlesOnly),
            (Self::CandlesOnly, LaneSide::Tape) | (Self::TapeOnly, LaneSide::Trail) => {
                Some(Self::Beside)
            }
            (Self::CandlesOnly, LaneSide::Trail) | (Self::TapeOnly, LaneSide::Tape) => None,
        }
    }

    /// The view the tape key leads to: tape only, and from there back beside
    /// the candles. Nothing remembers the view it left.
    #[must_use]
    pub fn tape_key(self) -> Self {
        if self == Self::TapeOnly {
            Self::Beside
        } else {
            Self::TapeOnly
        }
    }

    /// The tape key's mirror: the trail alone, and from there back beside the
    /// tape.
    #[must_use]
    pub fn trail_key(self) -> Self {
        if self == Self::CandlesOnly {
            Self::Beside
        } else {
            Self::CandlesOnly
        }
    }

    /// This view by the side it closes: the readback of `tape_fold`.
    #[must_use]
    pub fn fold(self) -> LaneFold {
        match self {
            Self::Beside => LaneFold::Open,
            Self::CandlesOnly => LaneFold::Tape,
            Self::TapeOnly => LaneFold::Candles,
        }
    }
}

impl LiveLaneStyle {
    /// What the two switches ask the pane to show. A tape switched off is
    /// candles only whatever `tape_only` says.
    #[must_use]
    pub fn view(&self) -> LaneView {
        match (self.enabled, self.tape_only) {
            (true, false) => LaneView::Beside,
            (true, true) => LaneView::TapeOnly,
            (false, _) => LaneView::CandlesOnly,
        }
    }

    /// The view a key's move leads to, or `None` while the market holds the
    /// tape: both keys obey the switches they speak for, and those refuse.
    #[must_use]
    pub fn keyed_view(&self, key: fn(LaneView) -> LaneView) -> Option<LaneView> {
        (!self.market_held()).then(|| key(self.view()))
    }

    /// The side on screen: [`Self::view`], except that a drag's close and the
    /// market's hold show one side alone over a stored view they never write.
    #[must_use]
    pub fn shown_view(&self) -> LaneView {
        if let Some(close) = self.drag_close {
            close
        } else if self.market_held() {
            LaneView::CandlesOnly
        } else {
            self.view()
        }
    }

    /// Show `view`, the one write every door but a hand's goes through; answers
    /// whether the view changed. A view already showing writes nothing; moving
    /// to candles only clears `tape_only`. A side dragged shut comes back at the
    /// size it had.
    pub fn set_view(&mut self, view: LaneView) -> bool {
        if view == LaneView::Beside && self.shut_by_drag {
            self.show_by_hand(view)
        } else if view == LaneView::Beside {
            self.open_beside()
        } else {
            self.write_view(view)
        }
    }

    /// Move beside the candles at the default width, as every way back does but a
    /// hand's and a dragged side's. A pane already beside stays where it is. Stands the
    /// market's hold down, or the hold would take straight back what was opened.
    pub fn open_beside(&mut self) -> bool {
        let released = self.market_held();
        if !self.write_view(LaneView::Beside) && !released {
            return false;
        }
        self.width_share = DEFAULT_LIVE_LANE_SHARE;
        self.market_hold.stand_down();
        true
    }

    /// The two switches for `view` and nothing else.
    pub(super) fn write_view(&mut self, view: LaneView) -> bool {
        if self.view() == view {
            return false;
        }
        self.enabled = view != LaneView::CandlesOnly;
        self.tape_only = view == LaneView::TapeOnly;
        (self.shut_by_drag, self.pane_set) = (false, true);
        true
    }
}

#[cfg(test)]
#[path = "lane_view_tests.rs"]
mod lane_view_tests;
