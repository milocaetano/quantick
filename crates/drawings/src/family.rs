//! The vocabulary the tool registry speaks: rail families, icons,
//! shortcuts and the two gestures every tool answers.

/// What the trader is holding down while they shape an object. Shift alone is
/// free during a drag: trading hotkeys are Shift **plus a letter**
/// (`docs/ux/paper-trading.md` §9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Constrain {
    /// The pointer means exactly where it is.
    #[default]
    Free,
    /// Shift is down: hold the shape level.
    Level,
}

/// Where a tool wants its anchor to land on the bar under the pointer. Most
/// answer [`AnchorSnap::Pointer`]; a *mark*'s magnet hangs it from the bar's
/// low or high rather than the nearest OHLC price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnchorSnap {
    #[default]
    Pointer,
    BarLow,
    BarHigh,
    /// Glued to the nearest of the bar's OHLC, whatever the distance and
    /// magnet, and the bar clamps to the tape. For a tool whose anchor *means
    /// a bar* (the anchored VWAP).
    NearestOhlc,
    /// [`AnchorSnap::Pointer`] for a tool whose anchors are levels
    /// ([`BodySnap::Levels`]): the magnet's candidates are the OHLC of every
    /// candle in view, not only the one under the pointer. The bar never moves.
    VisibleLevels,
}

impl AnchorSnap {
    /// Whether the trader's magnet (rail's or the object's own) moves it at all.
    #[must_use]
    pub fn takes_magnet(self) -> bool {
        !matches!(self, Self::NearestOhlc)
    }

    /// Whether the magnet hangs this anchor from the bar's low or high.
    #[must_use]
    pub fn is_bar_extreme(self) -> bool {
        matches!(self, Self::BarLow | Self::BarHigh)
    }
}

/// How a body drag meets the magnet: by its anchors' levels, by its line's
/// value at the pointer's bar, or not at all (no value there: moves free).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodySnap {
    Free,
    Levels,
    Line,
}

/// A family of related tools sharing one rail slot, declared by each member:
/// the rail folds consecutive registry entries with equal `id` into one split
/// button. `PartialEq` only: the stroke coordinates are `f32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolFamily {
    pub id: &'static str,
    /// Header of the family flyout.
    pub title: &'static str,
    /// Slot icon before any member has been armed.
    pub icon: &'static str,
    /// Painted instead of `icon` when non-empty; as `DrawingTool::icon_strokes`.
    pub icon_strokes: IconStrokes,
    /// As `DrawingTool::icon_dots`.
    pub icon_dots: IconDots,
    /// As `DrawingTool::icon_letter`; a slot borrowing a member's picture
    /// declares that member's letter.
    pub icon_letter: Option<IconLetter>,
}

/// A vector icon: polylines in the unit square (x right, y down), scaled to
/// the glyph box at paint time. `&[]` means "use the font glyph".
pub type IconStrokes = &'static [&'static [(f32, f32)]];

/// The dots of a vector icon: points in the same unit square, painted as
/// small filled circles over the strokes (a tool's anchors).
pub type IconDots = &'static [(f32, f32)];

/// A letter set into a vector icon, for tools that draw the same picture
/// (Fib `R` retracement vs `P` projection).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconLetter {
    /// The letter itself, painted in the icon's own colour.
    pub text: &'static str,
    /// Centre of the letter in the unit square (x right, y down).
    pub at: (f32, f32),
    /// Font size as a fraction of the glyph box's height.
    pub height: f32,
}

/// A tool's arming shortcut, declared by the tool itself. `key` is the letter
/// on the key; the window maps it to its own key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolShortcut {
    pub key: char,
    pub shift: bool,
}
