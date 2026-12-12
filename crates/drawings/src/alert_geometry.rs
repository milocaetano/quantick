//! Shared drawing visibility and rectangle-domain facts for alert consumers.
use crate::{
    Drawing, DrawingBand, DrawingId, DrawingTool, Drawings, RECTANGLE_TOOL_ID, RectanglePayload,
};

pub fn region_pause<T>(drawing: &Drawing<T>, all_hidden: bool) -> Option<&'static str> {
    if drawing.foreign_market {
        return Some("region on another market — paused");
    }
    if drawing.off_series {
        return Some("region off its series — paused");
    }
    if drawing.hidden || all_hidden {
        return Some("region hidden — paused");
    }
    None
}

/// Native coordinates and prices, before a consumer converts into its kernel.
#[must_use]
pub fn region_at(
    drawings: &Drawings<DrawingTool>,
    id: DrawingId,
    slot: usize,
) -> Option<(f64, f64, bool)> {
    let drawing = drawings.items().get(drawings.index_of(id)?)?;
    if region_pause(drawing, drawings.all_hidden()).is_some() {
        return None;
    }
    let [a, b] = drawing.points.as_slice() else {
        return None;
    };
    let (left, right) = drawing
        .payload
        .as_any()
        .downcast_ref::<RectanglePayload>()
        .map_or((false, false), |payload| {
            (payload.extend_left, payload.extend_right)
        });
    #[allow(clippy::cast_precision_loss)]
    let slot = slot as f32;
    Some((
        a.price,
        b.price,
        (left || slot >= a.bar.min(b.bar)) && (right || slot <= a.bar.max(b.bar)),
    ))
}

#[must_use]
pub fn region_can_fire<T>(drawing: &Drawing<T>, closed_slots: usize) -> bool {
    let extend_right = drawing
        .payload
        .as_any()
        .downcast_ref::<RectanglePayload>()
        .is_some_and(|payload| payload.extend_right);
    if extend_right {
        return true;
    }
    let [a, b] = drawing.points.as_slice() else {
        return false;
    };
    #[allow(clippy::cast_precision_loss)]
    let next_slot = closed_slots as f32;
    a.bar.max(b.bar) >= next_slot
}

/// Whether `id` can carry a strategy on a pane that has closed
/// `closed_slots` bars, in the words the trader reads when it cannot.
///
/// Re-validates everything the menu's gate promised, since programmatic
/// callers come through here too.
pub fn check_arm(
    drawings: &Drawings<DrawingTool>,
    id: DrawingId,
    closed_slots: usize,
) -> Result<(), ArmError> {
    let Some(index) = drawings.index_of(id) else {
        return Err(ArmError::Gone);
    };
    let target = &drawings.items()[index];
    if target.tool.id() != RECTANGLE_TOOL_ID
        || target.band != DrawingBand::Price
        || target.points.len() != 2
    {
        return Err(ArmError::NotPriceRectangle);
    }
    if target.foreign_market || target.off_series {
        return Err(ArmError::ForeignMarket);
    }
    if target.hidden || drawings.all_hidden() {
        return Err(ArmError::Hidden);
    }
    // A span that cannot cover a future bar can never fire; the predicate is
    // shared with re-arm and the badge.
    if !region_can_fire(target, closed_slots) {
        return Err(ArmError::NeverFires);
    }
    Ok(())
}

/// Why a drawing cannot carry a strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmError {
    /// The drawing no longer exists.
    Gone,
    /// The drawing is not a two-point rectangle on the price band.
    NotPriceRectangle,
    /// The drawing belongs to another market or lost its series.
    ForeignMarket,
    /// The drawing, or every drawing, is hidden.
    Hidden,
    /// The region ends before the next bar.
    NeverFires,
}

impl std::fmt::Display for ArmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Gone => "the drawing is gone",
            Self::NotPriceRectangle => "only price-band rectangles carry strategies",
            Self::ForeignMarket => {
                "this drawing belongs to another market or lost its series — redraw the \
                 region here first"
            }
            Self::Hidden => "unhide the drawing first — an armed region stays visible",
            Self::NeverFires => {
                "the region ends before the next bar, so nothing can ever fire — \
                 stretch it past the right edge, or turn on \"extend right\" in its \
                 Region settings"
            }
        })
    }
}

impl std::error::Error for ArmError {}

#[cfg(test)]
#[path = "alert_geometry_tests.rs"]
mod tests;
