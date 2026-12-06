//! The armed tool's owner: which tool is in hand and every decision that
//! follows from it (what a re-pick does, what Esc puts down, what the
//! selected object's bar offers, whether the bar stays, which cursor shows).
//!
//! Contract: the rail (`quantick_ui_model::tool_rail`) holds one [`Tool`]; a
//! hand pick goes through [`Tool::picked`] and Esc through [`Tool::put_down`],
//! and placement's own completion (`PlacementCompletion::arm_pointer`) puts a
//! finished tool down. The window reads these answers and paints them.
use crate::gesture::GestureCursor;
use crate::{DrawingTool, IconDots, IconLetter, IconStrokes};
use quantick_appearance::PremultipliedRgba;

/// The lit pencil's hover text: its click puts the pencil down.
const PUT_DOWN: &str = "Put the pencil down";

/// A chart-acting tool. Only one is armed at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    #[default]
    Pointer,
    Crosshair,
    Drawing(DrawingTool),
}

impl Tool {
    /// The stable wire name, for the places that name a tool rather than draw
    /// it. The drawing tools lend their own registered identifier, so a tool
    /// is called the same thing in the rail, in a saved workspace and in the
    /// semantic scene.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Self::Pointer => "pointer",
            Self::Crosshair => "crosshair",
            Self::Drawing(tool) => tool.id(),
        }
    }

    #[must_use]
    pub fn drawing_tool(self) -> Option<DrawingTool> {
        match self {
            Self::Drawing(tool) => Some(tool),
            Self::Pointer | Self::Crosshair => None,
        }
    }

    /// Whether this armed tool takes the context bar of a selected `selected`
    /// object off the canvas, so the bar cannot eat the click that places the
    /// next object. The armed pencil keeps a stroke's bar: the trader
    /// restyles strokes between strokes, and the bar opens clear of the stroke.
    #[must_use]
    pub fn clears_context_bar(self, selected: DrawingTool) -> bool {
        self.drawing_tool()
            .is_some_and(|armed| !(armed.freehand() && selected.freehand()))
    }

    /// The armed pencil, whose own preset the context bar edits while nothing
    /// is selected; a right-click on the chart brings that bar back instead
    /// of the chart's menu. `None` for every other tool.
    #[must_use]
    pub fn pencil_bar(self) -> Option<DrawingTool> {
        self.drawing_tool().filter(|tool| tool.freehand())
    }

    /// Whether the pointer's price is tracked on the price axis whatever the
    /// pointer-price layer says: a stroke is aimed at a price.
    #[must_use]
    pub fn shows_pointer_price(self) -> bool {
        self.pencil_bar().is_some()
    }

    /// The pencil a selected `selected` object's bar offers: a stroke's or a
    /// note's, lit while it is this armed pencil, whose click then puts it
    /// down as the rail's does ([`Tool::picked`]). The face is the rail's own,
    /// so the bar and the rail cannot name one tool two ways.
    #[must_use]
    pub fn draw_again(self, selected: DrawingTool) -> Option<DrawAgain> {
        let active = selected.freehand() && self == Self::Drawing(selected);
        (selected.freehand() || selected.holds_text()).then_some(DrawAgain {
            glyph: selected.icon(),
            hover: if active {
                PUT_DOWN
            } else {
                selected.hover_text()
            },
            active,
        })
    }

    /// The tool in hand after the trader picks `picked` by hand (rail, key or
    /// the bar's pencil): picking the armed pencil again puts it down, since
    /// a stroke never disarms it; any other pick arms `picked`.
    #[must_use]
    pub fn picked(self, picked: Self) -> Self {
        let puts_down = self == picked && picked.drawing_tool().is_some_and(DrawingTool::freehand);
        if puts_down { Self::Pointer } else { picked }
    }

    /// What Esc leaves in hand, and whether it put anything down: any tool
    /// but the pointer counts as armed.
    #[must_use]
    pub fn put_down(self) -> (Self, bool) {
        (Self::Pointer, self != Self::Pointer)
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Pointer => "Pointer",
            Self::Crosshair => "Crosshair",
            Self::Drawing(tool) => tool.name(),
        }
    }

    #[must_use]
    pub fn hover_text(self) -> &'static str {
        match self {
            Self::Pointer => "Pointer - pan, zoom, select and move (1, Esc)",
            Self::Crosshair => "Crosshair (2)",
            Self::Drawing(tool) => tool.hover_text(),
        }
    }

    /// The rail glyph; a drawing tool lends its own.
    #[must_use]
    pub fn icon(self) -> &'static str {
        match self {
            Self::Pointer => crate::icons::CURSOR,
            Self::Crosshair => crate::icons::CROSSHAIR,
            Self::Drawing(tool) => tool.icon(),
        }
    }

    #[must_use]
    pub fn icon_strokes(self) -> IconStrokes {
        self.drawing_tool().map_or(&[], DrawingTool::icon_strokes)
    }

    #[must_use]
    pub fn icon_dots(self) -> IconDots {
        self.drawing_tool().map_or(&[], DrawingTool::icon_dots)
    }

    #[must_use]
    pub fn icon_letter(self) -> Option<IconLetter> {
        self.drawing_tool().and_then(DrawingTool::icon_letter)
    }

    /// The shortcut label shown in menus, `None` when the tool has no key.
    #[must_use]
    pub fn shortcut_label(self) -> Option<String> {
        match self {
            Self::Pointer => Some("1".to_owned()),
            Self::Crosshair => Some("2".to_owned()),
            Self::Drawing(tool) => tool.shortcut().map(|shortcut| {
                let key = shortcut.key.to_string();
                if shortcut.shift {
                    format!("Shift+{key}")
                } else {
                    key.to_owned()
                }
            }),
        }
    }
}

/// The bar's offer of the selected object's own tool again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawAgain {
    pub glyph: &'static str,
    pub hover: &'static str,
    /// Lit: this pencil is armed, and a click puts it down.
    pub active: bool,
}

/// The cursor placement shows for armed `tool`: the armed pencil shows itself
/// where it would draw, in `ink`, the colour its next stroke opens with; any
/// other answer of placement's stands.
pub(crate) fn placement_cursor(
    tool: DrawingTool,
    cursor: Option<GestureCursor>,
    ink: impl FnOnce() -> PremultipliedRgba,
) -> Option<GestureCursor> {
    match cursor {
        Some(GestureCursor::Crosshair) if tool.freehand() => Some(GestureCursor::Pencil(ink())),
        other => other,
    }
}

#[cfg(test)]
#[path = "arming_tests.rs"]
mod tests;
