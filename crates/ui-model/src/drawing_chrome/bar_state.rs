//! What the drawing context bar remembers between frames, apart from how it
//! is drawn: whether a gesture holds it down, whether a press dismissed it,
//! where a hand parked it, the rect it was last drawn at, who owns the press
//! in flight and which popover hangs open from which slot. Every transition
//! here that takes the bar away closes that popover itself; the host keeps
//! only the popover's toolkit layer.

use super::bar_dismissal::{BarDismissal, BarTarget, Press};
use super::bar_pencil::{HeldEdit, PencilBar, PencilStep};
use quantick_drawings::bar_placement as placement;
use quantick_drawings::context_bar::BarAsk;
use quantick_drawings::position_edit::PositionLeg;
use quantick_drawings::{DrawingStyle, DrawingTool, Px, PxRect};

/// How long a gesture with no release event — wheel zoom, window resize —
/// keeps the bar suppressed after its last event.
pub const TRANSIENT_SUPPRESS_MS: u64 = 200;

/// Why the bar is currently not on screen.
///
/// Suppression exists to protect the bar from *gestures*, not from the
/// market moving. A drawing that drifts with the auto-scroll simply carries
/// the bar along, smoothly; suppressing that would make the bar blink all
/// session on a live tape. What must never happen is the bar measuring a
/// world the same gesture is still moving.
#[derive(Debug, Default)]
struct Suppression {
    /// A gesture with a release event — dragging the object, a handle, the
    /// canvas, a pane divider — is holding the bar down.
    gesture: bool,
    /// A gesture with no release — wheel zoom, window resize — expires.
    until_ms: Option<u64>,
}

/// Which popover the bar has open, so a transition can close it as one of
/// its own steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Popover {
    #[default]
    None,
    Color,
    Width,
    GlyphSize,
    Leg(PositionLeg),
    RiskReward,
}

/// The bar's state: everything that must outlive a frame.
#[derive(Debug, Default)]
pub struct BarState {
    /// Where the trader dragged the bar. Absolute screen position, and it
    /// outlives the selection it was chosen under.
    ///
    /// Nobody drags this bar to a corner *for one object*: they drag it off
    /// the price action they are reading, and the next object is on the same
    /// chart with the same thing behind it.
    ///
    /// So the hand outranks the placement here exactly as it does for the
    /// properties popup, and by the same argument: a trader who chose where
    /// this goes has already answered the question the rule exists to guess.
    /// The way back is the grip's double-click, named in its own tooltip and
    /// aimed at the bar and nothing else — see [`Self::clear_manual`].
    ///
    /// The host clamps it into the chart before drawing — see
    /// `QuantickApp::draw_drawing_context_bar` — so a position parked under a
    /// wide layout can never leave the view under a narrow one.
    ///
    /// Session-only, and deliberately: the properties popup records its parked
    /// point in the workspace (`SavedChrome::inspector_position`) because it is
    /// a window of settings, while a *context* bar reappearing in a corner at
    /// the next launch, far from any object and with nothing to explain it,
    /// is a different decision and not one this change makes. The argument
    /// below is about which of hand and rule wins within a session.
    manual: Option<Px>,
    suppression: Suppression,
    dismissal: BarDismissal,
    last_selection: Option<usize>,
    /// Last window size seen, so a resize can suppress like a zoom does.
    last_screen: Option<PxRect>,
    /// Last resolved rect, for the wake radius and for tests.
    rect: Option<PxRect>,
    /// What [`Self::owns_press`] decided, keyed by the press's start time.
    press_owned: Option<(f64, bool)>,
    popover: Popover,
    /// Screen rect of the slot the popover hangs from.
    anchor: Option<PxRect>,
    /// The colour popover shows the full picker inline: egui's own picker
    /// popup is a second Area, and a press inside it closed this popover.
    custom_open: bool,
    /// The armed pencil's own bar, the target while nothing is selected.
    pencil: PencilBar,
}

impl BarState {
    /// A gesture that has a release event starts here; a popover cannot
    /// outlive its bar.
    pub fn suppress_gesture(&mut self) {
        self.suppression.gesture = true;
        self.close_popover();
    }

    /// …and ends here. The bar comes back on the next frame, measuring the
    /// world *after* the gesture settled.
    pub fn release_gesture(&mut self) {
        self.suppression.gesture = false;
    }

    /// Watch the window for a resize, which is a gesture with no release of
    /// its own — the pointer is on a border the OS owns. Answers whether
    /// this was one; a resize closes the popover.
    pub fn note_screen(&mut self, screen: PxRect, now_ms: u64) -> bool {
        let resized = self.last_screen.is_some_and(|last| last != screen);
        if resized {
            self.suppress_transient(now_ms);
        }
        self.last_screen = Some(screen);
        resized
    }

    /// A gesture with no release — wheel zoom, resize — renews a deadline,
    /// closing the popover.
    pub fn suppress_transient(&mut self, now_ms: u64) {
        self.suppression.until_ms = Some(now_ms + TRANSIENT_SUPPRESS_MS);
        self.close_popover();
    }

    #[must_use]
    pub fn suppressed(&self, now_ms: u64) -> bool {
        self.suppression.gesture
            || (self.suppression.until_ms).is_some_and(|deadline| now_ms < deadline)
    }

    /// Called every frame with the current selection. Answers whether the
    /// selection changed.
    ///
    /// What a new object drops is what belongs to the *old* one: an open
    /// popover (a colour palette hanging off a bar that is about to move is
    /// pointing at nothing) and the last rect
    /// (the wake radius must not measure against geometry from the previous
    /// object). A hand-placed position is not one of those — see
    /// [`Self::manual`].
    pub fn note_selection(&mut self, selection: Option<usize>) -> bool {
        if self.last_selection == selection {
            return false;
        }
        self.last_selection = selection;
        self.rect = None;
        self.close_popover();
        true
    }

    /// Step [`BarDismissal`] with this frame, answering whether this step
    /// dismissed the bar. Dismissing drops the rect and closes the popover,
    /// so a later press where the bar was is not read as one on it.
    pub fn step_dismissal(
        &mut self,
        target: Option<BarTarget>,
        focused: bool,
        press: Option<Press>,
    ) -> bool {
        let dismissed = self.dismissal.step(target, focused, press);
        if dismissed {
            self.rect = None;
            self.close_popover();
        }
        dismissed
    }

    #[must_use]
    pub fn dismissed(&self) -> bool {
        self.dismissal.dismissed()
    }

    #[must_use]
    pub fn manual(&self) -> Option<Px> {
        self.manual
    }

    /// The trader dragged the bar by the grip: it stops following the object
    /// and stays where they put it, across the selections that come after —
    /// see [`Self::manual`].
    ///
    /// It still hides through a pan, zoom or canvas drag like a following bar:
    /// suppression is what lets a drag reach the canvas underneath it.
    pub fn set_manual(&mut self, position: Px) {
        self.manual = Some(position);
        self.pencil.anchor = None;
    }

    /// Follow the grip of a bar drawn at `position` this frame: a
    /// double-click gives the placement back ([`Self::clear_manual`]), a drag
    /// parks the bar where it was dropped ([`Self::set_manual`]).
    pub fn follow_grip(&mut self, ask: &BarAsk, position: Px) {
        if ask.reset_position {
            self.clear_manual();
        } else if ask.drag_delta != Px::default() {
            self.set_manual(position + ask.drag_delta);
        }
    }

    /// Step the armed pencil's own bar, answering whether it is open. Closed
    /// with no selection bar showing, it drops its rect and popover as a
    /// dismissal does, so a later press where it was is not read as one on it.
    pub(super) fn step_pencil(&mut self, step: PencilStep) -> bool {
        let open = self.pencil.step(step);
        if step.right_click.is_some() && step.armed.pencil_bar().is_some() {
            // Over a selected stroke the pencil's right-click brings back the
            // stroke's own bar, whose restyle the next stroke takes too.
            self.dismissal.restore();
        }
        if !open && !step.selection_bar {
            self.rect = None;
            self.close_popover();
        }
        open
    }

    /// The look the pencil's bar shows over its `preset`: an edit still held
    /// ([`Self::settle_pencil_style`]), else the preset itself.
    #[must_use]
    pub fn pencil_style(&self, preset: DrawingStyle) -> DrawingStyle {
        self.pencil.edit.map_or(preset, |edit| edit.look)
    }

    /// The pencil's bar left the look `after` this frame over the `preset` of
    /// `tool`: held while the gesture making it runs, and answered once when
    /// it has `settled` (no button down, no field focused) — the look to
    /// remember.
    pub fn settle_pencil_style(
        &mut self,
        tool: DrawingTool,
        preset: DrawingStyle,
        after: DrawingStyle,
        settled: bool,
    ) -> Option<DrawingStyle> {
        if after != self.pencil_style(preset) {
            self.pencil.edit = Some(HeldEdit {
                tool,
                over: preset,
                look: after,
            });
        }
        settled
            .then(|| self.pencil.edit.take())
            .flatten()
            .map(|edit| edit.look)
    }

    /// The edit the pencil's bar was holding when it closed or the pencil
    /// went down, taken once.
    pub(super) fn take_closed_pencil_edit(&mut self) -> Option<HeldEdit> {
        self.pencil.closed_on.take()
    }

    /// Where a right-click asked for the pencil's bar; `None` opens it in the
    /// pane's corner, or where a hand parked it ([`Self::manual`]).
    #[must_use]
    pub fn pencil_anchor(&self) -> Option<Px> {
        self.pencil.anchor
    }

    /// Where the pencil's bar of `size` goes on `chart`: at a right-click's
    /// press, else where a hand parked it, else the pane's corner; clear of
    /// the live lane at `right_limit` and of the measured `panels` (legends,
    /// inspector) either way, as an object's bar is.
    #[must_use]
    pub fn pencil_position(
        &self,
        chart: PxRect,
        right_limit: f32,
        size: Px,
        panels: [Option<PxRect>; 2],
    ) -> Px {
        match (self.pencil.anchor, self.manual) {
            (None, Some(parked)) => {
                placement::resolve(Some(parked), chart, right_limit, chart, size, panels)
            }
            (press, _) => placement::place_at_press(chart, right_limit, press, size, panels),
        }
    }

    /// Give the placement back to the rule, reporting whether there was
    /// anything to give.
    ///
    /// The named door out of the parked state, for a hand and for an operator
    /// without one: the grip's double-click *calls* this rather than clearing
    /// the field itself, so there is one way back and not two.
    ///
    /// Not Escape: a key a trader presses many times an hour would quietly
    /// undo where they put the bar — see the escape stack in
    /// `QuantickApp::drawing_keys`.
    pub fn clear_manual(&mut self) -> bool {
        self.manual.take().is_some()
    }

    #[must_use]
    pub fn last_rect(&self) -> Option<PxRect> {
        self.rect
    }

    /// The rect the bar was drawn at this frame.
    pub fn set_rect(&mut self, rect: PxRect) {
        self.rect = Some(rect);
    }

    /// Whether the press (origin, start time) began on the bar at `current`
    /// or, `on_popover`, on its open popover's layer — a drag there is not a
    /// chart drag. Decided once per press and held to the release: a grip
    /// drag moves the bar, and egui calls the release a drag. Keyed by start
    /// time, so a release this never saw cannot hand its answer to the next
    /// press.
    pub fn owns_press(&mut self, press: Option<(Px, f64)>, on_popover: bool) -> bool {
        let Some((origin, started)) = press else {
            return self.press_owned.take().is_some_and(|(_, owned)| owned);
        };
        if let Some((at, owned)) = self.press_owned
            && at == started
        {
            return owned;
        }
        let owned = on_popover || self.rect.is_some_and(|rect| rect.contains(origin));
        self.press_owned = Some((started, owned));
        owned
    }

    #[must_use]
    pub fn popover(&self) -> Popover {
        self.popover
    }

    /// The open popover and the slot rect it hangs from.
    #[must_use]
    pub fn open_popover(&self) -> Option<(Popover, PxRect)> {
        (self.popover != Popover::None)
            .then_some(self.popover)
            .zip(self.anchor)
    }

    /// A slot was clicked: open its popover hanging from `anchor`, or close
    /// it when it is the one already open. Either way the inline picker
    /// folds.
    pub fn toggle_popover(&mut self, popover: Popover, anchor: PxRect) {
        self.popover = if self.popover == popover {
            Popover::None
        } else {
            popover
        };
        self.custom_open = false;
        self.anchor = Some(anchor);
    }

    /// Close the popover, folding its inline picker with it: a click
    /// elsewhere, or a transition that takes the bar away.
    pub fn close_popover(&mut self) {
        self.popover = Popover::None;
        self.custom_open = false;
    }

    #[must_use]
    pub fn custom_open(&self) -> bool {
        self.custom_open
    }

    /// The colour popover's "Custom" row unfolded or folded the picker.
    pub fn set_custom_open(&mut self, open: bool) {
        self.custom_open = open;
    }
}

#[cfg(test)]
#[path = "bar_state_tests.rs"]
mod tests;
