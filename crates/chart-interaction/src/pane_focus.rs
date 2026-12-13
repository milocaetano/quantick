//! Which pane holds focus: the one the trader asked for while it is drawn,
//! otherwise the first pane that is; which pane a primary press asks for; and
//! which pane order entry aims at in a pane pass. Panes are addressed as the
//! tab addresses them: `0` the flow pane, `1..` the context stack.

use crate::pane::PaneSide;

/// What the canvas draws this frame: the flow pane, and each context slot in
/// display order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DrawnPanes {
    flow: bool,
    /// Bit `slot` set = that context chart is drawn.
    context: u32,
}

impl DrawnPanes {
    /// `context` yields, top to bottom, whether each carved slot is drawn
    /// (`false` = collapsed or its column put away). Slots past 32 are ignored.
    #[must_use]
    pub fn new(flow: bool, context: impl IntoIterator<Item = bool>) -> Self {
        let context = context
            .into_iter()
            .take(32)
            .enumerate()
            .fold(0, |bits, (slot, drawn)| bits | (u32::from(drawn) << slot));
        Self { flow, context }
    }

    /// Whether `side` is on screen.
    #[must_use]
    pub fn shows(self, side: PaneSide) -> bool {
        match side {
            PaneSide::Flow => self.flow,
            PaneSide::Time(slot) => slot < 32 && self.context & (1 << slot) != 0,
        }
    }

    /// How many panes are on screen. Focus is only worth marking past one.
    #[must_use]
    pub fn count(self) -> usize {
        usize::from(self.flow) + self.context.count_ones() as usize
    }

    /// The top drawn context chart, else the flow pane, else nothing.
    #[must_use]
    pub fn first(self) -> Option<PaneSide> {
        (self.context != 0)
            .then(|| PaneSide::Time(self.context.trailing_zeros() as usize))
            .or(self.flow.then_some(PaneSide::Flow))
    }
}

/// The focused pane: `wanted` while it is drawn, else [`DrawnPanes::first`].
/// `None` only when nothing is drawn, for the caller's own fallback.
///
/// Every drawn pane can hold focus, whatever else is collapsed: deciding by
/// collapse flag instead of by what is drawn is how a click on the second
/// context chart did nothing once the flow pane was put away.
#[must_use]
pub fn resolve_focus(wanted: PaneSide, drawn: DrawnPanes) -> Option<PaneSide> {
    if drawn.shows(wanted) {
        Some(wanted)
    } else {
        drawn.first()
    }
}

/// What a primary press landed on, as the canvas measured it this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PressFacts {
    /// On a pane's header line or a layer capsule.
    pub on_chrome: bool,
    /// egui routed the press to another layer: a toast, the object manager,
    /// the inspector floating over the pane.
    pub other_layer: bool,
    /// The panes whose bands contain the press.
    pub under: DrawnPanes,
    /// The panes a press can focus: context slots not collapsed, the flow
    /// pane unless its side is folded.
    pub open: DrawnPanes,
}

/// The pane a primary press focuses (§11), or `None` to leave focus alone.
///
/// Read from the raw press rather than a widget response, so the press that
/// starts a pan or picks up a drawing focuses its pane on that same frame.
/// A header line or capsule governs its own pane wherever focus sits, so
/// changing a pane's bars from there never moves focus. A press on another
/// layer belongs to what floats there: taking it as a pane click made the
/// toast's Undo act on the chart the button covered rather than the one it
/// was raised for. Each context band is its own pane, the top one first, so
/// a third pane can take focus.
#[must_use]
pub fn press_focus(facts: PressFacts) -> Option<PaneSide> {
    if facts.on_chrome || facts.other_layer {
        return None;
    }
    let (under, open) = (facts.under, facts.open);
    DrawnPanes {
        flow: under.flow && open.flow,
        context: under.context & open.context,
    }
    .first()
}

/// The aim of a pass in which no pane answers.
pub const NO_PANE: usize = usize::MAX;

/// What a pane pass knows when it picks the pane order entry belongs to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AimFacts {
    /// The pane this pass draws under the pointer: the host's hit lookup.
    pub hovered: Option<usize>,
    /// Whether a paper drag is in flight as the pass starts.
    pub dragging: bool,
    /// The pane the drag in flight started on: the last [`pin_after`].
    pub pinned: Option<usize>,
    pub focused: usize,
    /// The focused pane is drawn by another pass: a floating chart's own,
    /// or the canvas's while this is a floating chart's.
    pub focus_kept: bool,
}

/// Which pane order entry belongs to this pass (§11), [`NO_PANE`] when none
/// of its panes answers.
///
/// Every visible pane is a trading surface: a price level is as true on a
/// context chart as on the flow chart, so the aim follows the **pointer**
/// rather than focus, and holding the buy modifier over any pane places there
/// without a focusing click first.
///
/// A drag in flight overrides the pointer. The grabbed line is read against
/// one pane's price scale, and letting the pointer cross into a neighbour
/// mid-drag would reprice the order to whatever *that* pane's scale says — a
/// stop that jumps because the hand strayed. So the pane that started the
/// drag keeps it until the release.
///
/// With the pointer outside every pane the focused pane answers, which is
/// also the unsplit case — but only in the pass that draws it.
#[must_use]
pub fn aim(facts: AimFacts) -> usize {
    if facts.dragging
        && let Some(pinned) = facts.pinned
    {
        return pinned;
    }
    let focused = if facts.focus_kept {
        NO_PANE
    } else {
        facts.focused
    };
    facts.hovered.unwrap_or(focused)
}

/// Which pane pass [`pin_after`] closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// The canvas's pass over its docked panes.
    Canvas,
    /// A floating chart's own pass, with the pane it drew.
    Solo(Option<usize>),
}

/// The drag pin `pinned` becomes once `pass` has run with `aim`: the aimed
/// pane while a paper drag is in flight, else none.
///
/// Read *after* the pass, not before it: the drag begins inside the pass, so
/// on the frame of the press the drag is not yet in flight before it, and a
/// pin stored then would leave the first frame that actually drags to fall
/// through to the pointer — a flick across a divider repriced the order
/// against the neighbour's scale. A floating chart's pass writes the pin only
/// when it drew the aimed pane, so it never spends the canvas's.
#[must_use]
pub fn pin_after(pinned: Option<usize>, aim: usize, dragging: bool, pass: Pass) -> Option<usize> {
    match pass {
        Pass::Solo(drawn) if drawn != Some(aim) => pinned,
        _ => dragging.then_some(aim),
    }
}

#[cfg(test)]
#[path = "pane_focus_tests.rs"]
mod pane_focus_tests;
