//! The aim, seen from the panes it was not made in.
//!
//! One desk serves every pane of a split. The pane the aim was made in paints
//! the whole aim (line, label, chip, bracket); every other pane paints an echo:
//! a side-coloured dashed line at the aimed price on its *own* axis and that
//! price on its gutter. The echo is a picture only: no label, no click.

use quantick_engine::Side;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;

use super::Desk;
use super::cmd::CmdPreview;
use super::geometry::{Bounds, PriceAxis};

/// What one pane paints of this frame's aim.
#[derive(Debug, Clone, Copy, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one value a frame, on the stack; a box would allocate each frame"
)]
pub enum AimPaint {
    /// The pane the aim was made in: line, label, chip and bracket, on the
    /// aimed price's row of the axis being painted.
    Full(CmdPreview),
    /// Any other pane: a dashed line at `y`, the aimed price mapped
    /// through that pane's own axis, and `price`, the snapped price the
    /// press would rest at, on that pane's gutter chip.
    Echo { side: Side, y: f32, price: Decimal },
}

impl Desk {
    /// What a pane paints of the aim this frame, or `None` for nothing.
    ///
    /// `band` is the pane's interactive plot, `aimed_here` whether this pane
    /// ran this frame's paper input and `axis` the pane's own price axis.
    ///
    /// The host runs the input pane before painting, so the aim is this frame's.
    /// That pane is asked by identity, never by pointer position: an overlay can
    /// hide the pointer without making it another pane's aim. It paints the whole
    /// aim, or nothing when the aim's pointer lies outside `band`, never an echo.
    #[must_use]
    pub fn aim_paint(
        &self,
        band: Bounds,
        aimed_here: bool,
        axis: &dyn PriceAxis,
    ) -> Option<AimPaint> {
        let mut preview = self.gesture.cmd_preview?;
        let y = axis.y(preview.price.to_f64().unwrap_or_default());
        if aimed_here {
            // A tick taller than the pane's edge leaves the row just outside it:
            // the click is live there, so the aim still paints.
            preview.pointer.y = y.max(band.top()).min(band.bottom());
            return band
                .contains(preview.pointer)
                .then_some(AimPaint::Full(preview));
        }
        (band.top() <= y && y <= band.bottom()).then_some(AimPaint::Echo {
            side: preview.side,
            y,
            price: preview.price,
        })
    }
}

#[cfg(test)]
#[path = "aim_echo_tests.rs"]
mod aim_echo_tests;
