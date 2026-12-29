//! Where the context bar and its popovers land, moved here with the
//! placement rules from the app's egui wrappers.

use super::*;
use crate::{pos2, vec2};

/// The bar for an ordinary stroke tool: colour, width, the magnet and the
/// gear.
fn plain_bar() -> Px {
    crate::context_bar::bar_size(&crate::context_bar::slots(
        crate::context_bar::Capabilities {
            stroke_width: true,
            authored: false,
            glyph_size: false,
            settings: true,
            magnet: true,
            position: false,
            draw_again: false,
            preset: false,
            alarm: false,
        },
    ))
}

fn chart() -> PxRect {
    PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0))
}

/// Whether two rects share an area, not just an edge — what egui's
/// `intersect(..).is_positive()` answered.
fn overlap(a: PxRect, b: PxRect) -> bool {
    a.left().max(b.left()) < a.right().min(b.right())
        && a.top().max(b.top()) < a.bottom().min(b.bottom())
}

/// The bug the user hit: a volume profile spans the price axis, so there
/// is no room above it and none below, and the bar used to hug the top
/// edge — which for a full-height object *is* the object. The bar sat on
/// the figure it edits.
///
/// It goes beside it now, on whichever side has room.
#[test]
fn a_full_height_object_gets_the_bar_beside_it_not_on_it() {
    let chart = chart();
    let size = vec2(220.0, 32.0);
    // A profile down the left of the pane, floor to ceiling.
    let bbox = PxRect::from_min_max(
        pos2(chart.left() + 40.0, chart.top()),
        pos2(chart.left() + 240.0, chart.bottom()),
    );

    let position = place(chart, chart.right(), bbox, size);
    let rect = PxRect::from_min_size(position, size);
    assert!(
        !overlap(rect, bbox),
        "the bar must not sit on the object it edits: {rect:?} vs {bbox:?}"
    );
    assert!(
        chart.contains_rect(rect),
        "and it stays inside the pane: {rect:?}"
    );

    // Mirrored: an object hugging the right sends the bar to its left.
    let right_side = PxRect::from_min_max(
        pos2(chart.right() - 240.0, chart.top()),
        pos2(chart.right(), chart.bottom()),
    );
    let rect = PxRect::from_min_size(place(chart, chart.right(), right_side, size), size);
    assert!(
        !overlap(rect, right_side),
        "and beside it on the other side when that is where the room is: {rect:?}"
    );
    assert!(chart.contains_rect(rect), "{rect:?}");
}

/// An object that leaves room above still gets the bar above it: the
/// sideways placement is the fallback, not the rule.
#[test]
fn an_object_with_room_above_still_gets_the_bar_above_it() {
    let chart = chart();
    let size = vec2(220.0, 32.0);
    let bbox = PxRect::from_min_max(
        pos2(chart.left() + 300.0, chart.top() + 200.0),
        pos2(chart.left() + 400.0, chart.top() + 260.0),
    );
    let position = place(chart, chart.right(), bbox, size);
    assert_eq!(position.x, bbox.left(), "left-aligned, as before");
    assert_eq!(
        position.y,
        bbox.top() - OBJECT_GAP_PX - size.y,
        "and above it, as before"
    );
}

#[test]
fn the_bar_opens_above_the_object_aligned_to_its_left_edge() {
    let size = plain_bar();
    let bbox = PxRect::from_min_max(pos2(300.0, 200.0), pos2(400.0, 260.0));
    let position = place(chart(), chart().right(), bbox, size);
    assert_eq!(position.x, bbox.left(), "left-aligned, never centred");
    assert_eq!(position.y, bbox.top() - OBJECT_GAP_PX - size.y);
}

#[test]
fn an_object_against_the_top_flips_the_bar_below_it() {
    let size = plain_bar();
    let bbox = PxRect::from_min_max(pos2(300.0, 2.0), pos2(400.0, 60.0));
    let position = place(chart(), chart().right(), bbox, size);
    assert_eq!(position.y, bbox.bottom() + OBJECT_GAP_PX);
}

/// An object taller than the pane used to send the bar to the top edge,
/// which for a full-height object *is* the object. It goes beside it now;
/// the top edge is reserved for the one object that leaves no side either.
#[test]
fn an_object_taller_than_the_pane_gets_the_bar_beside_it() {
    let size = plain_bar();
    let bbox = PxRect::from_min_max(pos2(300.0, 0.0), pos2(320.0, 600.0));
    let rect = PxRect::from_min_size(place(chart(), chart().right(), bbox, size), size);
    assert!(
        !overlap(rect, bbox),
        "beside the object, not on it: {rect:?}"
    );
    assert!(chart().contains_rect(rect), "{rect:?}");

    // Wall to wall: no side to go to, and the top edge is the honest
    // least-bad answer rather than a pretence.
    let wall = PxRect::from_min_max(chart().left_top(), chart().right_bottom());
    let position = place(chart(), chart().right(), wall, size);
    assert_eq!(position.y, chart().top() + OBJECT_GAP_PX);
}

#[test]
fn the_bar_never_covers_the_live_lane() {
    // The trader's first veto: if clicking a drawing costs sight of the
    // price forming, they stop clicking drawings.
    let size = plain_bar();
    let lane_divider = 800.0;
    let bbox = PxRect::from_min_max(pos2(780.0, 200.0), pos2(860.0, 260.0));
    let position = place(chart(), lane_divider, bbox, size);
    assert!(
        position.x + size.x <= lane_divider,
        "the bar stops at the live lane: {} + {} > {lane_divider}",
        position.x,
        size.x
    );
}

#[test]
fn the_bar_stays_inside_the_pane_on_every_edge() {
    let size = plain_bar();
    for bbox in [
        PxRect::from_min_max(pos2(-50.0, 300.0), pos2(10.0, 340.0)),
        PxRect::from_min_max(pos2(980.0, 300.0), pos2(1200.0, 340.0)),
        PxRect::from_min_max(pos2(400.0, 560.0), pos2(500.0, 640.0)),
    ] {
        let position = place(chart(), chart().right(), bbox, size);
        let rect = PxRect::from_min_size(position, size);
        assert!(
            chart().contains_rect(rect),
            "bar escaped the pane for {bbox:?}: {rect:?}"
        );
    }
}

#[test]
fn a_popover_flips_above_the_bar_rather_than_off_the_pane() {
    // A bar parked low is the ordinary case, not the corner one: parking
    // it low is how a trader uncovers the price action above it. The
    // palette is several times the bar's own height, so downward-only
    // would put every colour swatch on the time axis for the session.
    let bounds = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
    let slot = PxRect::from_min_max(pos2(100.0, 552.0), pos2(132.0, 584.0));

    assert_eq!(
        popover_position(slot, Px::default(), bounds).y,
        slot.bottom() + POPOVER_GAP_PX,
        "with nothing measured yet the answer is the usual downward one"
    );

    let tall = vec2(160.0, 120.0);
    assert_eq!(
        popover_position(slot, tall, bounds).y,
        slot.top() - POPOVER_GAP_PX - tall.y,
        "no room below the pane, so it opens upward from the slot"
    );

    let short = vec2(160.0, 10.0);
    assert_eq!(
        popover_position(slot, short, bounds).y,
        slot.bottom() + POPOVER_GAP_PX,
        "and one that does fit stays where the eye expects it"
    );
}

#[test]
fn a_popover_with_no_room_either_way_still_opens_downward() {
    // Above is the fallback, not a second rule: if it does not fit there
    // either, the popover keeps the position the eye is already on.
    let bounds = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 200.0));
    let slot = PxRect::from_min_max(pos2(100.0, 150.0), pos2(132.0, 182.0));
    let tall = vec2(160.0, 400.0);
    assert_eq!(
        popover_position(slot, tall, bounds).y,
        slot.bottom() + POPOVER_GAP_PX
    );
}

#[test]
fn a_popover_that_fits_the_pane_but_neither_side_covers_the_bar() {
    let bounds = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 400.0));
    let slot = PxRect::from_min_max(pos2(100.0, 180.0), pos2(132.0, 212.0));
    let at = popover_position(slot, vec2(160.0, 300.0), bounds);
    assert_eq!(at.y, 100.0, "bottom edge on the pane's bottom edge");
}

#[test]
fn a_popover_never_runs_off_the_right_of_the_pane() {
    let bounds = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
    let slot = PxRect::from_min_max(pos2(960.0, 100.0), pos2(992.0, 132.0));
    let wide = vec2(200.0, 60.0);
    let at = popover_position(slot, wide, bounds);
    assert!(
        at.x + wide.x <= bounds.right(),
        "the palette stays inside the pane: {} + {} > {}",
        at.x,
        wide.x,
        bounds.right()
    );
    assert_eq!(
        at.x + wide.x,
        slot.right(),
        "and it right-aligns on the slot, so it still hangs off the control"
    );
}

#[test]
fn a_popover_that_fits_hangs_from_the_slot_it_belongs_to() {
    let bounds = PxRect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 600.0));
    let slot = PxRect::from_min_max(pos2(120.0, 100.0), pos2(152.0, 132.0));
    let at = popover_position(slot, vec2(200.0, 60.0), bounds);
    assert_eq!(
        at.x,
        slot.left(),
        "left edge to left edge is the resting rule"
    );
}

#[test]
fn full_action_footprint_keeps_the_inspector_title_reachable() {
    let size = vec2(364.0, 61.0);
    let wanted = pos2(47.0, 268.0);
    for bottom in [400.0, 800.0] {
        let chart = PxRect::from_min_max(pos2(47.0, 88.0), pos2(900.0, bottom));
        let legend = PxRect::from_min_max(chart.min, pos2(600.0, 150.0));
        let inspector = PxRect::from_min_max(pos2(288.0, 294.0), pos2(620.0, bottom.min(535.0)));
        let object = PxRect::from_min_max(pos2(47.0, 250.0), pos2(900.0, 251.0));
        let placed = PxRect::from_min_size(
            avoid_panels(
                wanted,
                size,
                chart,
                [Some(legend), Some(inspector)],
                Some(object),
            ),
            size,
        );
        assert!(chart.contains_rect(placed));
        assert!(!placed.intersects(legend));
        assert!(!placed.intersects(inspector));
        assert!(!placed.intersects(object));
    }
}

#[test]
fn crowded_panel_fallback_keeps_the_action_footprint_in_the_viewport() {
    let chart = PxRect::from_min_size(pos2(47.0, 88.0), vec2(400.0, 100.0));
    let size = vec2(364.0, 61.0);
    let parked = pos2(900.0, 900.0);
    let placed = avoid_panels(parked, size, chart, [Some(chart), None], None);
    assert!(chart.contains_rect(PxRect::from_min_size(placed, size)));
    assert_eq!(placed, clamp_into(parked, size, chart));
}

#[test]
fn automatic_and_parked_bars_avoid_the_measured_legend_and_lane() {
    for width in [650.0, 1000.0, 1500.0] {
        let chart = PxRect::from_min_size(pos2(60.0, 88.0), vec2(width, 700.0));
        let size = vec2(460.0, 40.0);
        let lane = chart.right() - 100.0;
        let reachable = bounds(chart, lane, size);
        let legend = PxRect::from_min_size(chart.min + vec2(6.0, 42.0), vec2(500.0, 65.0));
        let bbox = chart.shrink(10.0);
        for wanted in [
            place(chart, lane, bbox, size),
            legend.min,
            pos2(4000.0, legend.top()),
        ] {
            let placed = PxRect::from_min_size(
                avoid_panels(wanted, size, reachable, [Some(legend), None], None),
                size,
            );
            assert!(!placed.intersects(legend), "{placed:?} / {legend:?}");
            assert!(reachable.contains_rect(placed));
            assert!(placed.right() <= lane);
        }
    }
}

/// The live lane is off limits to the bar however it got where it is.
///
/// `context_bar::place` has kept clear of that strip since it was written
/// — it is where the price the trader is reading is being formed, and
/// losing sight of it is the trader's first veto. A parked bar is placed
/// by a different rule, so the bound both rules clamp into is what keeps
/// them honest: without it the repair would happily pin a parked bar at
/// the pane's own right edge, on top of the forming column, for every
/// object of the session.
#[test]
fn the_context_bar_bound_takes_the_live_lane_off_the_pane() {
    let chart = PxRect::from_min_max(pos2(60.0, 88.0), pos2(1284.0, 832.0));
    let size = vec2(292.0, 40.0);
    let divider = 900.0;

    let reachable = bounds(chart, divider, size);
    assert_eq!(
        reachable.right(),
        divider,
        "the lane is not the bar's to use"
    );
    assert_eq!(
        clamp_into(pos2(3000.0, 400.0), size, reachable).x,
        divider - size.x,
        "a bar parked out past the lane is repaired to its inner edge"
    );

    // No lane on this pane: the chart's own edge is the answer, exactly as
    // the automatic rule takes `chart.right()` when the divider is None.
    assert_eq!(bounds(chart, chart.right(), size).right(), chart.right());

    // A lane wider than the history area leaves nothing to place in. The
    // pane's edge beats an empty rectangle — the same call `place` makes.
    let all_lane = bounds(chart, chart.left() + 10.0, size);
    assert!(
        all_lane.width() >= size.x.min(chart.width()),
        "a bar still has somewhere to go: {all_lane:?}"
    );
    assert!(chart.contains_rect(all_lane), "and it is inside the pane");
}

/// The armed pencil's bar opens where a right-click asked for it, clear of
/// the cursor and inside the pane at every edge; with no press (the pencil
/// just armed) it opens in the pane's top-left corner, by the rail. A legend
/// measured where it would land pushes it off, as it does an object's bar.
#[test]
fn the_pencil_bar_opens_at_the_press_clear_of_the_cursor_and_the_legend() {
    let size = plain_bar();
    let (chart, lane) = (chart(), 900.0);
    let legend = PxRect::from_min_size(chart.min + vec2(6.0, 6.0), vec2(300.0, 60.0));
    let clear = [None, None];
    assert_eq!(
        place_at_press(chart, lane, None, size, clear),
        pos2(OBJECT_GAP_PX, OBJECT_GAP_PX)
    );
    for (row, press, panels) in [
        ("mid-pane", Some(pos2(400.0, 300.0)), clear),
        ("top edge", Some(pos2(400.0, 2.0)), clear),
        ("bottom-right corner", Some(pos2(995.0, 595.0)), clear),
        ("left edge", Some(pos2(1.0, 300.0)), clear),
        ("corner under a legend", None, [Some(legend), None]),
        (
            "press by a legend",
            Some(pos2(100.0, 100.0)),
            [Some(legend), None],
        ),
    ] {
        let at = place_at_press(chart, lane, press, size, panels);
        let bar = PxRect::from_min_size(at, vec2(size.x, size.y));
        let side = 2.0 * CURSOR_CLEARANCE_PX;
        let cursor = press.map(|press| PxRect::from_center_size(press, vec2(side, side)));
        assert!(
            cursor.is_none_or(|cursor| !overlap(bar, cursor)),
            "{row}: {bar:?} covers the cursor"
        );
        assert!(
            panels[0].is_none_or(|legend| !overlap(bar, legend)),
            "{row}: {bar:?} covers the legend"
        );
        assert!(chart.contains_rect(bar), "{row}: {bar:?} leaves the pane");
    }
}
