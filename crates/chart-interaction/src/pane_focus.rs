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
mod pane_focus_tests {
    use super::*;

    const FLOW: PaneSide = PaneSide::Flow;
    const TOP: PaneSide = PaneSide::Time(0);
    const BOTTOM: PaneSide = PaneSide::Time(1);

    fn drawn(flow: bool, context: &[bool]) -> DrawnPanes {
        DrawnPanes::new(flow, context.iter().copied())
    }

    #[test]
    fn every_drawn_pane_takes_focus_in_every_combination() {
        // Each layout × collapse state the canvas can draw, as what it draws.
        let states: [(&str, bool, &[bool]); 9] = [
            ("flow", true, &[]),
            ("time", false, &[true]),
            ("time+flow", true, &[true]),
            ("time+flow, context put away", true, &[false]),
            ("time+flow, flow put away", false, &[true]),
            ("time+time+flow", true, &[true, true]),
            ("time+time+flow, flow put away", false, &[true, true]),
            ("time+time+flow, top collapsed", true, &[false, true]),
            ("time+time+flow, bottom collapsed", true, &[true, false]),
        ];
        for (name, flow, context) in states {
            let panes = drawn(flow, context);
            for side in [FLOW, TOP, BOTTOM] {
                let resolved = resolve_focus(side, panes);
                if panes.shows(side) {
                    assert_eq!(
                        resolved,
                        Some(side),
                        "{name}: a click on {side:?} must hold"
                    );
                } else {
                    let fallback = resolved.expect("a drawn pane to fall back to");
                    assert!(
                        panes.shows(fallback),
                        "{name}: {side:?} fell to hidden {fallback:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_bottom_chart_keeps_focus_with_the_flow_pane_put_away() {
        assert_eq!(
            resolve_focus(BOTTOM, drawn(false, &[true, true])),
            Some(BOTTOM)
        );
    }

    #[test]
    fn a_hidden_pane_falls_back_to_the_top_drawn_context_chart() {
        assert_eq!(resolve_focus(FLOW, drawn(false, &[true, true])), Some(TOP));
        assert_eq!(
            resolve_focus(TOP, drawn(true, &[false, true])),
            Some(BOTTOM)
        );
        assert_eq!(resolve_focus(BOTTOM, drawn(true, &[true])), Some(TOP));
        assert_eq!(resolve_focus(TOP, drawn(true, &[false])), Some(FLOW));
    }

    #[test]
    fn nothing_drawn_leaves_the_fallback_to_the_caller() {
        assert_eq!(resolve_focus(TOP, drawn(false, &[])), None);
    }

    #[test]
    fn only_a_split_has_focus_to_mark() {
        assert_eq!(drawn(true, &[]).count(), 1);
        assert_eq!(drawn(false, &[true, false]).count(), 1);
        assert_eq!(drawn(false, &[true, true]).count(), 2);
        assert_eq!(drawn(true, &[true, true]).count(), 3);
    }

    #[test]
    fn a_press_focuses_the_open_pane_it_lands_on_unless_chrome_or_a_layer_owns_it() {
        let press = |under: DrawnPanes, open: DrawnPanes| PressFacts {
            under,
            open,
            ..PressFacts::default()
        };
        let all_open = drawn(true, &[true, true, true]);
        let rows: [(&str, PressFacts, Option<PaneSide>); 9] = [
            (
                "third context pane",
                press(drawn(false, &[false, false, true]), all_open),
                Some(PaneSide::Time(2)),
            ),
            ("flow pane", press(drawn(true, &[]), all_open), Some(FLOW)),
            ("between bands", press(drawn(false, &[]), all_open), None),
            (
                "collapsed band",
                press(drawn(false, &[true]), drawn(true, &[false, true])),
                None,
            ),
            (
                "folded flow side",
                press(drawn(true, &[]), drawn(false, &[true])),
                None,
            ),
            (
                "shared edge takes the top open band",
                press(drawn(false, &[true, true]), all_open),
                Some(TOP),
            ),
            (
                "edge of a collapsed band",
                press(drawn(false, &[true, true]), drawn(true, &[false, true])),
                Some(BOTTOM),
            ),
            (
                "on a header or capsule",
                PressFacts {
                    on_chrome: true,
                    ..press(drawn(true, &[true]), all_open)
                },
                None,
            ),
            (
                "on another layer",
                PressFacts {
                    other_layer: true,
                    ..press(drawn(true, &[true]), all_open)
                },
                None,
            ),
        ];
        for (name, facts, want) in rows {
            assert_eq!(press_focus(facts), want, "{name}");
        }
    }

    /// Every visible pane is a trading surface: the aim follows the pointer
    /// onto an unfocused pane. A paper drag keeps the pane it started in
    /// until the release. With the pointer off every pane the focused pane
    /// answers, but only in the pass that draws it.
    #[test]
    fn the_aim_follows_the_pointer_a_drag_pins_it_and_focus_answers_in_its_pass() {
        let rows: [(&str, AimFacts, usize); 7] = [
            (
                "pointer on the unfocused context pane",
                aim_at(Some(1), 0),
                1,
            ),
            ("pointer on the flow pane", aim_at(Some(0), 0), 0),
            ("pointer off the canvas", aim_at(None, 0), 0),
            (
                "a drag keeps the pane it started in",
                AimFacts {
                    dragging: true,
                    pinned: Some(1),
                    ..aim_at(Some(0), 0)
                },
                1,
            ),
            (
                "the pin is spent at the release",
                AimFacts {
                    pinned: Some(1),
                    ..aim_at(Some(0), 0)
                },
                0,
            ),
            (
                "a drag with no pin yet follows the pointer",
                AimFacts {
                    dragging: true,
                    ..aim_at(Some(0), 1)
                },
                0,
            ),
            (
                "focus drawn by another pass answers nowhere here",
                AimFacts {
                    focus_kept: true,
                    ..aim_at(None, 2)
                },
                NO_PANE,
            ),
        ];
        for (name, facts, want) in rows {
            assert_eq!(aim(facts), want, "{name}");
        }
    }

    fn aim_at(hovered: Option<usize>, focused: usize) -> AimFacts {
        AimFacts {
            hovered,
            focused,
            ..AimFacts::default()
        }
    }

    /// The pin is written after the pass, from the drag as it stands then.
    /// The canvas's pass always writes it; a floating chart's solo pass
    /// writes it only when it drew the aimed pane, so a solo pass of another
    /// chart cannot spend a pin the canvas set.
    #[test]
    fn the_pin_follows_the_drag_and_a_solo_pass_writes_it_only_for_its_aim() {
        let rows: [(&str, Pass, bool, Option<usize>); 7] = [
            ("canvas pass, dragging", Pass::Canvas, true, Some(1)),
            ("canvas pass, released", Pass::Canvas, false, None),
            (
                "solo pass of the aim, dragging",
                Pass::Solo(Some(1)),
                true,
                Some(1),
            ),
            (
                "solo pass of the aim, released",
                Pass::Solo(Some(1)),
                false,
                None,
            ),
            (
                "solo pass of another chart, dragging",
                Pass::Solo(Some(2)),
                true,
                Some(3),
            ),
            (
                "solo pass of another chart, released",
                Pass::Solo(Some(2)),
                false,
                Some(3),
            ),
            (
                "solo pass that drew nothing",
                Pass::Solo(None),
                false,
                Some(3),
            ),
        ];
        for (name, pass, dragging, want) in rows {
            assert_eq!(pin_after(Some(3), 1, dragging, pass), want, "{name}");
        }
    }
}
