//! Where a selected drawing's context bar and its popovers go: screen
//! rectangles in, a position out. Pure geometry, so the host only converts
//! its own rectangle type at the edge and a test needs no window. Sizes are
//! [`Px`] used as a width and a height.

use crate::{Px, PxRect};

/// Gap between the object's bounding box and the bar.
pub const OBJECT_GAP_PX: f32 = 6.0;
/// Gap between the bar and a popover hanging off one of its slots.
pub const POPOVER_GAP_PX: f32 = 6.0;

/// Clamp a window of `size` at `position` into `chart`, top-left biased when
/// the window is larger than the pane.
#[must_use]
pub fn clamp_into(position: Px, size: Px, chart: PxRect) -> Px {
    let max_x = (chart.right() - size.x).max(chart.left());
    let max_y = (chart.bottom() - size.y).max(chart.top());
    Px::new(
        position.x.clamp(chart.left(), max_x),
        position.y.clamp(chart.top(), max_y),
    )
}

/// Where the bar opens for an object whose screen bounding box is `bbox`:
/// above it, left-aligned (the bar's width varies by tool, so centring would
/// move slot one). `right_limit` is where the live lane starts, if any; the
/// bar never covers it.
#[must_use]
pub fn place(chart: PxRect, right_limit: f32, bbox: PxRect, size: Px) -> Px {
    let above = bbox.top() - OBJECT_GAP_PX - size.y;
    let below = bbox.bottom() + OBJECT_GAP_PX;
    if above < chart.top() && below + size.y > chart.bottom() {
        // No room above or below (a full-height object): beside it, on
        // whichever side has room, kept to the object's top.
        let gap = OBJECT_GAP_PX;
        let y = (bbox.top()).clamp(chart.top(), (chart.bottom() - size.y).max(chart.top()));
        let right_of = bbox.right() + gap;
        let left_of = bbox.left() - gap - size.x;
        if right_of + size.x <= right_limit.min(chart.right()) {
            return Px::new(right_of, y);
        }
        if left_of >= chart.left() {
            return Px::new(left_of, y);
        }
        // No room on either side either: the top edge is the least-bad answer.
        return Px::new(
            bbox.left()
                .clamp(chart.left(), (chart.right() - size.x).max(chart.left())),
            chart.top() + gap,
        );
    }
    let y = if above >= chart.top() { above } else { below };
    // Prefer to stay clear of the live lane; if the bar is wider than the
    // history area itself, the chart's own edge wins over the preference.
    let right = right_limit.min(chart.right()).max(chart.left() + size.x);
    let max_x = (right - size.x).max(chart.left());
    let x = bbox.left().clamp(chart.left(), max_x);
    let max_y = (chart.bottom() - size.y).max(chart.top());
    Px::new(x, y.clamp(chart.top(), max_y))
}

/// Where an object's bar of `size` goes this frame: where a hand parked it
/// (`manual`), else [`place`]d against the object's `bbox`, then repaired
/// around the measured `panels` (legends, inspector).
#[must_use]
pub fn resolve(
    manual: Option<Px>,
    chart: PxRect,
    right_limit: f32,
    bbox: PxRect,
    size: Px,
    panels: [Option<PxRect>; 2],
) -> Px {
    // The live lane is off limits to the bar however it got where it is:
    // that strip is where the price the trader is reading is being formed,
    // and `place` has kept clear of it since it was written. A parked bar is
    // placed by a different rule, not held to a different one.
    let reachable = bounds(chart, right_limit, size);
    // Repair for drawing, never overwrite — the rule the properties popup
    // already follows, for the same reason. A bar parked out near the right
    // edge of a wide pane must stay reachable when the canvas is split and
    // that pane is half as wide, and the repair leaves the parked point
    // alone, so widening the pane gives it back. (A fresh drag is a fresh
    // decision and does replace it, measured from where the bar is actually
    // drawn — dragging from a point the window is not at would make it jump
    // on the first pixel.)
    //
    // The clamp is against the pane the *selection* lives on, which is what
    // makes a bar parked over one chart of a split come back inside the
    // other one rather than hovering over its neighbour.
    let position = manual.unwrap_or_else(|| place(chart, right_limit, bbox, size));
    // Both answers go through the same repair, so "clear of the live lane"
    // is a property of the bar and not of the branch that placed it. `place`
    // keeps clear of the lane on every path but its last one — the fallback
    // for an object that covers the pane end to end, which clamps against
    // the pane's own right edge — and that path is reachable with a
    // full-height profile on a narrow split. It also keeps the popover bound
    // honest, which is derived from where the bar ends up.
    // Automatic legend repair must keep the entire action footprint off the
    // drawing too; a manually parked bar keeps the trader's choice.
    let object = manual.is_none().then_some(bbox);
    avoid_panels(position, size, reachable, panels, object)
}

/// What the popovers of a bar of `size` at `position` are clamped into: the
/// pane without the bar's width floor, but never narrower than the bar.
///
/// The floor exists so a history area narrower than the bar still has
/// somewhere to put one — [`place`] makes the same call — and it is the
/// bar's reason, not the palette's: a palette can be pushed left, so nothing
/// buys it the right to sit on the forming column. But when the floor did
/// have to push the bar into the lane, a bound that stopped short of it would
/// leave the palette hanging off nothing, which is the failure the placement
/// rule spends its effort on.
#[must_use]
pub fn popover_bounds(chart: PxRect, right_limit: f32, position: Px, size: Px) -> PxRect {
    let right = right_limit.min(chart.right()).max(position.x + size.x);
    PxRect::from_min_max(chart.min, Px::new(right, chart.bottom()))
}

/// Half the side of the square a pressed cursor keeps clear around itself.
pub const CURSOR_CLEARANCE_PX: f32 = 12.0;

/// Where the armed pencil's own bar opens: by `press` (a right-click), placed
/// as for an object the size of the cursor so it never sits under it; with
/// no press (the pencil just armed), in the pane's top-left corner, by the
/// rail it was armed from. Either way repaired around the measured `panels`
/// as an object's bar is ([`resolve`]).
#[must_use]
pub fn place_at_press(
    chart: PxRect,
    right_limit: f32,
    press: Option<Px>,
    size: Px,
    panels: [Option<PxRect>; 2],
) -> Px {
    let Some(press) = press else {
        let corner = Px::new(chart.left() + OBJECT_GAP_PX, chart.top() + OBJECT_GAP_PX);
        let reachable = bounds(chart, right_limit, size);
        return avoid_panels(corner, size, reachable, panels, None);
    };
    let side = 2.0 * CURSOR_CLEARANCE_PX;
    let cursor = PxRect::from_center_size(press, Px::new(side, side));
    resolve(None, chart, right_limit, cursor, size, panels)
}

/// The rectangle the context bar may occupy, automatic or parked: the pane,
/// with the live lane taken off its right edge. Never narrower than the bar
/// itself (a lane wider than the history area falls back to the pane's edge).
#[must_use]
pub fn bounds(chart: PxRect, right_limit: f32, size: Px) -> PxRect {
    let right = right_limit
        .min(chart.right())
        .max(chart.left() + size.x)
        .min(chart.right());
    PxRect::from_min_max(chart.min, Px::new(right, chart.bottom()))
}

/// Repair automatic or parked placement around measured panels.
/// Bounded candidates keep the lane constraint; no paint shapes are scanned.
#[must_use]
pub fn avoid_panels(
    position: Px,
    size: Px,
    reachable: PxRect,
    panels: [Option<PxRect>; 2],
    object: Option<PxRect>,
) -> Px {
    let position = clamp_into(position, size, reachable);
    let gap = OBJECT_GAP_PX;
    let at = |point: Px| PxRect::from_min_size(point, size);
    if !panels
        .into_iter()
        .flatten()
        .any(|rect| at(position).intersects(rect.expand(gap)))
    {
        return position;
    }
    let around = |rect: PxRect| {
        [
            Px::new(position.x, rect.bottom()),
            Px::new(rect.right(), position.y),
            Px::new(position.x, rect.top() - size.y),
            Px::new(rect.left() - size.x, position.y),
        ]
    };
    let distance = |a: Px| (a.x - position.x).powi(2) + (a.y - position.y).powi(2);
    panels
        .into_iter()
        .flatten()
        .flat_map(|rect| around(rect.expand(gap)))
        .chain(object.into_iter().flat_map(|rect| around(rect.expand(gap))))
        .map(|candidate| clamp_into(candidate, size, reachable))
        .filter(|candidate| {
            panels
                .into_iter()
                .flatten()
                .all(|rect| !at(*candidate).intersects(rect))
        })
        .min_by(|a, b| {
            let covers_object = |point| object.is_some_and(|rect| at(point).intersects(rect));
            covers_object(*a)
                .cmp(&covers_object(*b))
                .then_with(|| distance(*a).total_cmp(&distance(*b)))
        })
        .unwrap_or(position)
}

/// Where a popover opens: hanging off the slot it belongs to (under it,
/// flipped above when there is no room, right-aligned on it rather than
/// pushed off it) and never outside `bounds`. `size` is what the host
/// measured last time it was open: zero the first time, so the flip lands one
/// frame later.
#[must_use]
pub fn popover_position(anchor: PxRect, size: Px, bounds: PxRect) -> Px {
    let below = Px::new(anchor.left(), anchor.bottom() + POPOVER_GAP_PX);
    let y = if below.y + size.y > bounds.bottom()
        && anchor.top() - POPOVER_GAP_PX - size.y >= bounds.top()
    {
        anchor.top() - POPOVER_GAP_PX - size.y
    } else if size.y <= bounds.height() {
        // Fits the pane, but on neither side of the slot: covering the bar
        // beats rows on the time axis or a neighbouring pane.
        below.y.min(bounds.bottom() - size.y)
    } else {
        below.y
    };
    // Right-align on the slot rather than clamp to an arbitrary column, so it
    // still touches its control; the clamp is for one wider than the pane.
    let x = if below.x + size.x > bounds.right() {
        anchor.right() - size.x
    } else {
        below.x
    };
    let max_x = (bounds.right() - size.x).max(bounds.left());
    Px::new(x.clamp(bounds.left(), max_x), y)
}

#[cfg(test)]
#[path = "bar_placement_tests.rs"]
mod tests;
