//! What one indicator pane asks the layout for, and the floors every ask is held to;
//! the layout that shares the chart's height lives with the window.

/// Fraction of the chart's height each indicator pane takes.
pub const PANE_HEIGHT_FRAC: f32 = 0.20;

/// Shortest a pane may be drawn and still be read: title + live value row (28 px),
/// two axis labels with their gaps (32 px) and a readable curve amplitude (40 px).
/// Below it the pane collapses (the app's `PaneSlot::collapsed`) rather than draw an
/// unreadable curve. At the smallest window three panes get about 81 px each, so a
/// lower floor would never bite.
pub const MIN_PANE_HEIGHT_PX: f32 = 100.0;

/// Height of a collapsed pane: one row, enough for its name and its live value.
/// Never zero, or an indicator the user added would silently vanish.
pub const COLLAPSED_PANE_HEIGHT_PX: f32 = 20.0;

/// What decides one pane's height.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PaneSizing {
    /// The layout decides: a share of the band, floored, collapsing when the
    /// band cannot hold it.
    Auto,
    /// The user dragged this pane's divider to a height in pixels; still floored.
    Manual(f32),
    /// The user collapsed it by hand. Stays collapsed however much room
    /// appears, until they expand it again.
    Collapsed,
}

impl From<quantick_chart_interaction::pane_axis::Sizing> for PaneSizing {
    fn from(sizing: quantick_chart_interaction::pane_axis::Sizing) -> Self {
        use quantick_chart_interaction::pane_axis::Sizing;
        match sizing {
            Sizing::Auto => Self::Auto,
            Sizing::Manual(height) => Self::Manual(height),
            Sizing::Collapsed => Self::Collapsed,
        }
    }
}

impl PaneSizing {
    /// Height this sizing asks for in a band `band_height_px` tall, before the
    /// layout decides whether there is room for it.
    pub fn desired(self, band_height_px: f32) -> f32 {
        match self {
            Self::Auto => (band_height_px * PANE_HEIGHT_FRAC).max(MIN_PANE_HEIGHT_PX),
            Self::Manual(px) => px.max(MIN_PANE_HEIGHT_PX),
            Self::Collapsed => COLLAPSED_PANE_HEIGHT_PX,
        }
    }
}
