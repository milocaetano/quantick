//! What one frame's press on the selected object's context bar asks for.
//!
//! The host draws the bar and hands its [`BarAsk`] here; the fold parks or
//! frees the bar, and answers the frame's ask, the applier's actions and the
//! chrome intents to emit, in that order. A new bar button, or a change to
//! what an existing press asks for, lands here, not in the host.

use quantick_drawings::context_bar::{BarAsk, BarFacts, BarPress};
use quantick_drawings::position_edit::PositionAsk;
use quantick_drawings::{PresetContext, PresetHost, Px};

use super::bar_state::BarState;
use super::{Drawing, DrawingChromeAsk, InspectorActions, Intent, ask_position_default};

/// The bar as the host drew it this frame, and what was pressed on it.
pub struct BarPressed<'a> {
    pub ask: &'a BarAsk,
    /// The selected object, as the pane holds it.
    pub drawing: &'a Drawing,
    /// The bar's working copy as the frame left it: its style and glyph size
    /// are what an edit hands back.
    pub facts: &'a BarFacts,
    /// Where the bar was drawn, which a grip drag parks it relative to.
    pub placed_at: Px,
    pub presets: PresetContext<&'a dyn PresetHost>,
}

/// What the press asks of the host. The host merges [`Self::ask`] first, so
/// its valued asks win over the intents' (`DrawingChromeAsk::merge` keeps the
/// first), then emits [`Self::intents`] in order, then applies
/// [`Self::actions`].
pub struct BarFold {
    pub ask: DrawingChromeAsk,
    pub actions: InspectorActions,
    /// Empty on every frame without a press, so it allocates only on one.
    pub intents: Vec<Intent>,
}

impl BarState {
    /// Fold this frame's press on the bar.
    pub fn fold_press(&mut self, pressed: BarPressed<'_>) -> BarFold {
        let BarPressed {
            ask: bar_ask,
            drawing,
            facts,
            placed_at,
            presets,
        } = pressed;
        self.follow_grip(bar_ask, placed_at);
        let actions = InspectorActions::from(bar_ask);
        let mut ask = DrawingChromeAsk::default();
        let mut intents = Vec::new();
        if actions.edited {
            // The copy the trader is editing, handed back rather than written
            // through a `&mut` into the pane: the host owns every object every
            // renderer reads.
            let glyph_px = facts.glyph_size.map(|size| size.px);
            ask.edited = Some(Box::new(bar_ask.applied_to(drawing, facts.style, glyph_px)));
        }
        if bar_ask.pressed(BarPress::OpenSettings) {
            intents.push(Intent::OpenSettings);
            // Place against the object the way a fresh selection would.
            intents.push(Intent::SelectionChanged { changed: false });
        }
        if let Some(PositionAsk::Default(action)) = bar_ask.position {
            ask_position_default(&mut ask, presets, drawing, action);
        }
        ask.duplicate = bar_ask.pressed(BarPress::Duplicate);
        if bar_ask.pressed(BarPress::DrawAgain) {
            ask.draw_again = Some(drawing.tool);
            intents.push(Intent::RepeatEndsInline);
        }
        BarFold {
            ask,
            actions,
            intents,
        }
    }
}

#[cfg(test)]
#[path = "bar_press_tests.rs"]
mod tests;
