//! The handle that stands for folded charts, as the trader picked it (option 2
//! of the mock): its sizes, where it stands and is pressed, the folds it
//! gathers, what it costs the canvas, its light and its words.

use super::*;

const CANVAS: CanvasRect = CanvasRect::new(44.0, 80.0, 1320.0, 722.0);

/// One chart folded on the line at `at`: `reach` says which sides stand.
fn rail(charts: usize, flat: bool, at: f32, reach: [bool; 2]) -> Rail {
    let half = CANVAS_DIVIDER_PX / 2.0;
    let line = if flat {
        CanvasRect::new(CANVAS.x, at - half, CANVAS.w, CANVAS_DIVIDER_PX)
    } else {
        CanvasRect::new(at - half, CANVAS.y, CANVAS_DIVIDER_PX, CANVAS.h)
    };
    Rail {
        slots: (0..charts as PaneSlot).collect(),
        holds: RailHolds::of(vec![PaneKind::Time; charts]),
        line,
        flat,
        reach,
    }
}

/// Every fold of a row of `open + folded + open` charts, or of those folded
/// against its left edge (`edge`).
fn row(folds: usize, edge: bool) -> CanvasState {
    let mut state = CanvasState::from_preset(preset("charts-2").unwrap());
    for _ in 0..folds + usize::from(!edge) - 1 {
        let slot = state.add(PaneKind::Time, CANVAS).unwrap();
        assert!(state.dock(slot, DockTarget::Canvas(Edge::Right)).unwrap());
    }
    let slots: Vec<_> = state.tree().panes().iter().map(|(slot, _)| *slot).collect();
    let first = usize::from(!edge);
    assert!(state.set_railed(&slots[first..first + folds], true));
    state
}

#[test]
fn the_handle_wears_the_mocks_sizes_centred_on_its_line() {
    let both = [true, true];
    for (name, charts, flat, lit, size, radius) in [
        ("rest", 1, false, false, (4.0, 36.0), 2.0),
        ("hovered", 1, false, true, (6.0, 52.0), 3.0),
        ("counted", 3, false, false, (14.0, 36.0), 4.0),
        ("counted, hovered", 3, false, true, (14.0, 36.0), 4.0),
        ("flat", 1, true, false, (36.0, 4.0), 2.0),
        ("flat, counted", 2, true, false, (36.0, 14.0), 4.0),
    ] {
        let rail = rail(charts, flat, 400.0, both);
        let handle = rail.handle(CANVAS, lit);
        assert_eq!((handle.rect.w, handle.rect.h), size, "{name}");
        assert_eq!((handle.corners, handle.lit), ([radius; 4], lit), "{name}");
        assert_eq!(handle.count, (charts > 1).then_some(charts), "{name}");
        let (at, line) = (handle.rect, rail.line);
        assert_eq!(at.x + at.w / 2.0, line.x + line.w / 2.0, "{name}");
        assert_eq!(at.y + at.h / 2.0, line.y + line.h / 2.0, "{name}");
    }
}

/// At each edge, on a canvas shorter or narrower than it, the handle and its
/// outline stay inside.
#[test]
fn the_handle_never_leaves_the_canvas() {
    let tiny = CanvasRect::new(44.0, 80.0, 10.0, 20.0);
    for area in [CANVAS, tiny] {
        for (flat, at, reach) in [
            (false, area.x, [false, true]),
            (false, area.right(), [true, false]),
            (true, area.y, [false, true]),
            (true, area.bottom(), [true, false]),
        ] {
            for (charts, lit) in [(1, false), (1, true), (3, false)] {
                let mut rail = rail(charts, flat, at, reach);
                (rail.line.w, rail.line.h) = (rail.line.w.min(area.w), rail.line.h.min(area.h));
                let RailHandle { rect, outline, .. } = rail.handle(area, lit);
                let [left, top, right, bottom] = outline;
                assert!(rect.x - left >= area.x && rect.right() + right <= area.right());
                assert!(rect.y - top >= area.y && rect.bottom() + bottom <= area.bottom());
            }
        }
    }
}

/// The press is 24 px across the line whatever stands beside it, all along an
/// upright handle's stretch and the handle's own length on a flat one.
#[test]
fn a_press_is_24_px_across() {
    for flat in [false, true] {
        let (low, high) = if flat {
            (CANVAS.y, CANVAS.bottom())
        } else {
            (CANVAS.x, CANVAS.right())
        };
        for (reach, line, from) in [
            ([true, true], 400.0, 400.0 - COLLAPSED_HIT_PX / 2.0),
            ([false, true], low, low),
            ([true, false], high, high - COLLAPSED_HIT_PX),
        ] {
            let press = rail(1, flat, line, reach).press(CANVAS);
            let (at, across, along) = if flat {
                (press.y, press.h, press.w)
            } else {
                (press.x, press.w, press.h)
            };
            assert_eq!((at, across), (from, COLLAPSED_HIT_PX), "{reach:?} {flat}");
            assert_eq!(along, if flat { HANDLE_LIT_PX.1 } else { CANVAS.h });
        }
    }
}

/// An upright handle stands clear of what is drawn beside its line, as near
/// the middle as that leaves it, and lights without moving; what is out of
/// its reach moves nothing.
#[test]
fn a_handle_stands_clear_of_the_chrome_beside_its_line() {
    let right = CANVAS.right();
    let rail = rail(1, false, right, [true, false]);
    let middle = CANVAS.y + CANVAS.h / 2.0;
    let band = |y: f32, h: f32| CanvasRect::new(CANVAS.x, y, CANVAS.w, h);
    let (head, foot) = (band(CANVAS.y, 28.0), band(CANVAS.bottom() - 28.0, 28.0));
    for (name, inner, centred) in [
        ("one chart", vec![], true),
        ("two stacked", vec![band(middle - 28.0, 56.0)], false),
        ("off the middle", vec![band(middle + 90.0, 56.0)], true),
        (
            "far from the line",
            vec![CanvasRect::new(CANVAS.x, middle - 28.0, 200.0, 56.0)],
            true,
        ),
    ] {
        let taken: Vec<_> = [head, foot].into_iter().chain(inner).collect();
        let beside = Beside {
            taken: taken.clone(),
            ..Beside::default()
        };
        let RailStand { rail, area, .. } = rail.stand(CANVAS, &beside);
        let press = rail.press(area);
        let clear = |at: &CanvasRect| {
            at.right() <= press.x || at.bottom() <= press.y || at.y >= press.bottom()
        };
        assert!(taken.iter().all(clear), "{name}: {press:?}");
        let [rest, lit] = [false, true].map(|lit| rail.handle(area, lit).rect);
        let centre = |at: CanvasRect| at.y + at.h / 2.0;
        assert!((centre(rest) - centre(lit)).abs() < 1e-3, "{name}");
        assert_eq!((rest.h, lit.h), (36.0, 52.0), "{name}: whole");
        assert!(lit.y >= press.y && lit.bottom() <= press.bottom(), "{name}");
        let off = (centre(rest) - middle).abs();
        assert_eq!(off < 1e-3, centred, "{name}: {off} off the middle");
        assert!(off < 60.0, "{name}: {off} off the middle");
    }
}

/// One, two and three charts folded side by side: one line, one handle that
/// names them all, 1 px between the open neighbours, and nothing at all when
/// they folded against the canvas's edge.
#[test]
fn adjacent_folds_share_one_handle_and_one_divider() {
    for folds in 1..=3 {
        for edge in [false, true] {
            let state = row(folds, edge);
            let name = format!("{folds} folded, edge {edge}");
            let rails = tree_rails(&state, CANVAS, CANVAS_DIVIDER_PX);
            assert_eq!(rails.len(), 1, "{name}");
            let rail = &rails[0].rail;
            assert_eq!(rail.holds.panes(), folds, "{name}");
            assert_eq!(rail.slots.len(), folds, "{name}");
            assert_eq!(rail.divides(), !edge, "{name}");
            let mut seats = Seats::default();
            let bands = tree_bands(&state, &mut seats, CANVAS, CANVAS_DIVIDER_PX);
            let open: Vec<_> = bands.iter().filter(|band| !band.railed).collect();
            let spent: f32 = open.iter().map(|band| band.rect.w).sum();
            let cost = if edge { 0.0 } else { CANVAS_DIVIDER_PX };
            assert!((spent + cost - CANVAS.w).abs() < 1e-3, "{name}: {spent}");
        }
    }
}

/// Folds apart keep a handle each; one between two open charts is dragged by
/// the seam after it, whichever a hand already holds on that line first.
#[test]
fn folds_apart_keep_their_own_handle_and_a_held_seam_keeps_its_drag() {
    let mut state = row(1, false);
    let slot = state.add(PaneKind::Time, CANVAS).unwrap();
    state.dock(slot, DockTarget::Canvas(Edge::Right)).unwrap();
    state.set_railed(&[slot], true);
    let rails = tree_rails(&state, CANVAS, CANVAS_DIVIDER_PX);
    assert_eq!(rails.len(), 2);
    let at = |index| SeamAddress {
        path: Vec::new(),
        index,
    };
    assert_eq!(rails[0].address(None), Some(at(1)));
    assert_eq!(rails[0].address(Some(&at(0))), Some(at(0)));
    assert_eq!(
        rails[0].address(Some(&at(2))),
        Some(at(1)),
        "another line's"
    );
    assert_eq!(rails[1].address(None), Some(at(2)), "at the edge");
}

/// The rail lights under the pointer and while its own drag is held, never
/// while a drag that began anywhere else passes over it.
#[test]
fn a_rail_lights_on_hover_and_its_own_drag_never_on_another() {
    assert!(rail_lit(true, false, false), "hovered");
    assert!(!rail_lit(false, false, false), "away");
    assert!(rail_lit(true, true, true), "its own drag, on it");
    assert!(rail_lit(false, true, true), "its own drag, wandered off");
    assert!(!rail_lit(true, false, true), "another drag passing over it");
    assert!(!rail_lit(false, false, true), "another drag elsewhere");
}

/// The words a handle says on hover and in the scene: its panes by name while
/// all are known, otherwise by count, then how to open them.
#[test]
fn a_rail_says_what_it_holds_and_how_to_open_it() {
    let (time, flow) = (PaneKind::Time, PaneKind::Flow);
    let name = |name: &str| name.to_owned();
    for (kinds, names, what) in [
        (vec![time], vec![name("Time · 1m")], "Time · 1m"),
        (vec![time], vec![], "1 chart"),
        (vec![flow], vec![], "Order flow"),
        (vec![time; 2], vec![name("1m"), name("5m")], "1m, 5m"),
        (vec![time; 4], vec![name("1m")], "4 charts"),
        (vec![time, flow], vec![], "2 panes"),
    ] {
        let words = RailHolds::of(kinds).words(&names);
        assert_eq!(words, format!("{what} · click or drag to open"));
    }
}

/// The charts beside the flow pane in its split are what its context handle
/// holds: a chart docked beyond that split is not behind it.
#[test]
fn the_context_rail_holds_only_the_charts_in_the_flow_panes_split() {
    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let beyond = state.add(PaneKind::Time, CANVAS).unwrap();
    let target = DockTarget::Canvas(Edge::Bottom);
    assert!(state.dock(beyond, target).unwrap());
    let chart = RailHolds::of([PaneKind::Time]);
    for fold in [false, true] {
        assert!(!fold || state.fold_flow_side(false, true));
        let rail = state.side_rail(false, CANVAS);
        assert_eq!((rail.holds, rail.reach), (chart, [false, true]));
        assert!(!rail.slots.contains(&beyond));
    }
    let flow = state.side_rail(true, CANVAS);
    assert_eq!(flow.holds, RailHolds::of([PaneKind::Flow]));
    assert_eq!(flow.reach, [true, false]);
}

/// On each edge the line is the canvas's outermost pixels, the handle flush
/// against it with only its inner corners rounded and no outline on the line's
/// side, at rest, lit and counted; the press reaches the edge.
#[test]
fn on_an_edge_the_handle_is_flush_with_a_line_along_it() {
    let (left, top, right, bottom) = (CANVAS.x, CANVAS.y, CANVAS.right(), CANVAS.bottom());
    let upright = |x| CanvasRect::new(x, top, 1.0, CANVAS.h);
    let level = |y| CanvasRect::new(left, y, CANVAS.w, 1.0);
    for (flat, at, reach, line, round, bare) in [
        (false, left, [false, true], upright(left), [0, 1, 0, 1], 0),
        (
            false,
            right,
            [true, false],
            upright(right - 1.0),
            [1, 0, 1, 0],
            2,
        ),
        (true, top, [false, true], level(top), [0, 0, 1, 1], 1),
        (
            true,
            bottom,
            [true, false],
            level(bottom - 1.0),
            [1, 1, 0, 0],
            3,
        ),
    ] {
        for (charts, lit) in [(1, false), (1, true), (3, false)] {
            let stand = rail(charts, flat, at, reach).stand(CANVAS, &Beside::default());
            assert_eq!(stand.line, Some(line));
            let handle = stand.rail.handle(stand.area, lit);
            let rect = handle.rect;
            let touches = [
                rect.x == line.right(),
                rect.y == line.bottom(),
                rect.right() == line.x,
                rect.bottom() == line.y,
            ];
            assert!(touches[bare], "{rect:?} on {line:?}");
            assert_eq!(handle.outline[bare], 0.0);
            assert_eq!(handle.outline.iter().filter(|rim| **rim == 1.0).count(), 3);
            assert_eq!(handle.corners.map(|r| i32::from(r > 0.0)), round);
            let press = stand.rail.press(stand.area);
            let deep = if flat { press.h } else { press.w };
            assert_eq!(deep, COLLAPSED_HIT_PX);
            let reached = [press.x, press.y, press.right(), press.bottom()][bare];
            assert_eq!(reached, [left, top, right, bottom][bare]);
        }
    }
    let focus = Some((CANVAS, 2.0));
    let beside = Beside {
        focus,
        ..Beside::default()
    };
    let stand = rail(1, false, left, [false, true]).stand(CANVAS, &beside);
    assert_eq!(stand.line, None, "the focus outline is the line there");
    assert!(!stand.on_flow);
    for (flat, at, reach, on) in [
        (true, top, [false, true], true),
        (true, bottom, [true, false], false),
        (false, left, [false, true], false),
    ] {
        let beside = Beside {
            flow: Some(CANVAS),
            ..Beside::default()
        };
        let stand = rail(1, flat, at, reach).stand(CANVAS, &beside);
        assert_eq!(stand.on_flow, on, "only the top lies on its header");
    }
}

/// On the right edge one chart's handle keeps off the price labels, 9 px in
/// from it; a count stands in the corner under the axis, off every price.
#[test]
fn a_handle_on_the_right_covers_no_price() {
    let right = CANVAS.right();
    let axis = CanvasRect::new(right - 70.0, CANVAS.y, 70.0, CANVAS.h - 54.0);
    let strip = CanvasRect::new(CANVAS.x, CANVAS.bottom() - 28.0, CANVAS.w, 28.0);
    let beside = Beside {
        prices: vec![axis],
        strips: vec![(strip, strip.x + 100.0)],
        ..Beside::default()
    };
    let rail = |charts| rail(charts, false, right, [true, false]).stand(CANVAS, &beside);
    let one = rail(1);
    let lit = one.rail.handle(one.area, true);
    assert!(right - (lit.rect.x - lit.outline[0]) <= 9.0);
    let many = rail(3);
    let RailHandle { rect, outline, .. } = many.rail.handle(many.area, false);
    assert_eq!((rect.w, rect.h), HANDLE_SHORT_PX);
    assert!(rect.y - outline[1] >= axis.bottom());
    assert!(rect.bottom() + outline[3] <= strip.y);
    let press = many.rail.press(many.area);
    assert!(press.y >= axis.bottom() && press.bottom() <= strip.y);
}

/// Beside a closed price axis the press is only as long as the handle, which
/// stays where it was: the rest of the strip answers for the axis.
#[test]
fn a_fold_leaves_a_closed_price_axis_its_strip() {
    let right = CANVAS.right();
    let ends_at = |x: f32| CanvasRect::new(x - 5.0, CANVAS.y + 28.0, 5.0, CANVAS.h - 82.0);
    let between = rail(1, false, 400.0, [true, true]);
    let edge = rail(1, false, right, [true, false]);
    let counted = rail(3, false, 400.0, [true, true]);
    for (name, rail, strip, cut) in [
        ("between", &between, ends_at(400.0), true),
        ("counted", &counted, ends_at(400.0), true),
        ("at the edge", &edge, ends_at(right), true),
        ("another line's", &between, ends_at(right), false),
    ] {
        let open = rail.stand(CANVAS, &Beside::default());
        let beside = Beside {
            closed: vec![strip],
            ..Beside::default()
        };
        let stand = rail.stand(CANVAS, &beside);
        for lit in [false, true] {
            let [was, is] = [&open, &stand].map(|at| at.rail.handle(at.area, lit));
            assert_eq!((was.rect.x, was.rect.w), (is.rect.x, is.rect.w), "{name}");
            assert!((was.rect.y - is.rect.y).abs() < 1e-3, "{name}: {is:?}");
            assert!((was.rect.h - is.rect.h).abs() < 1e-3, "{name}: {is:?}");
        }
        let press = stand.rail.press(stand.area);
        assert_eq!(press.w, COLLAPSED_HIT_PX, "{name}");
        assert_eq!(press.h < 60.0, cut, "{name}: {press:?}");
        let handle = stand.rail.handle(stand.area, true).rect;
        let holds = press.y <= handle.y && press.bottom() >= handle.bottom();
        assert!(holds, "{name}: {press:?}");
    }
}

/// At the bottom the handle is centred on the top of the row of layout tabs,
/// beside them; with tabs all along, it stands above the row.
#[test]
fn a_handle_at_the_bottom_stands_on_the_tabs_row_and_never_on_a_tab() {
    let strip = CanvasRect::new(CANVAS.x, CANVAS.bottom() - 28.0, CANVAS.w, 28.0);
    let middle = CANVAS.x + CANVAS.w / 2.0;
    for (name, end) in [
        ("one tab", CANVAS.x + 120.0),
        ("tabs past the middle", middle + 200.0),
        ("tabs all along", CANVAS.right() - 20.0),
    ] {
        for charts in [1, 3] {
            let beside = Beside {
                strips: vec![(strip, end)],
                ..Beside::default()
            };
            let rail = rail(charts, true, CANVAS.bottom(), [true, false]);
            let stand = rail.stand(CANVAS, &beside);
            let rect = stand.rail.handle(stand.area, false).rect;
            let press = stand.rail.press(stand.area);
            assert_eq!(stand.line, None, "{name}: the row draws its own");
            for at in [rect, press] {
                assert!(at.x >= end || at.bottom() <= strip.y, "{name}: {at:?}");
            }
            if name != "tabs all along" {
                assert_eq!(rect.y + rect.h / 2.0, strip.y, "{name}");
            }
            if name == "one tab" {
                assert_eq!(rect.x + rect.w / 2.0, middle, "{name}");
            }
        }
    }
}

/// Beside the focused pane the handle is centred on its outline and the
/// divider together and covers both, and cuts the line at each end.
#[test]
fn between_panes_the_handle_covers_the_focus_outline_too() {
    let line = rail(1, false, 400.0, [true, true]).line;
    let before = CanvasRect::new(CANVAS.x, CANVAS.y, line.x - CANVAS.x, CANVAS.h);
    let after = CanvasRect::new(line.right(), CANVAS.y, 300.0, CANVAS.h);
    for (focus, from, to) in [
        (None, line.x, line.right()),
        (Some(before), line.x - 2.0, line.right()),
        (Some(after), line.x, line.right() + 2.0),
    ] {
        let beside = Beside {
            focus: focus.map(|band| (band, 2.0)),
            ..Beside::default()
        };
        let stand = rail(1, false, 400.0, [true, true]).stand(CANVAS, &beside);
        let RailHandle { rect, outline, .. } = stand.rail.handle(stand.area, false);
        assert_eq!(rect.x + rect.w / 2.0, (from + to) / 2.0, "{focus:?}");
        assert!(rect.x <= from && rect.right() >= to, "{focus:?}");
        assert_eq!((rect.w, rect.h), HANDLE_PX);
        assert_eq!(outline, [1.0, 2.0, 1.0, 2.0]);
        assert_eq!(stand.line, None);
    }
}

/// Charts of one name are told apart by their place, or by number where no
/// place says it; a name of its own stays as it is.
#[test]
fn folded_charts_of_one_name_say_where_each_stands() {
    let tell = |state: &CanvasState, slots: &[PaneSlot], names: &[&str]| {
        let names = names.iter().map(|name| (*name).to_owned()).collect();
        state.told_apart(slots, names).join(", ")
    };
    let slots = |state: &CanvasState| -> Vec<_> {
        let panes = state.tree().panes().into_iter();
        let charts = panes.filter(|(_, kind)| *kind == PaneKind::Time);
        charts.map(|(slot, _)| slot).collect()
    };
    let stack = CanvasState::from_preset(preset("stack3+flow").unwrap());
    let charts = slots(&stack);
    let said = tell(&stack, &charts, &["1m", "1m", "1m"]);
    assert_eq!(said, "1m · upper, 1m · middle, 1m · lower");
    assert_eq!(
        tell(&stack, &charts, &["1m", "5m", "1m"]),
        "1m · upper, 5m, 1m · lower"
    );
    let row = row(2, true);
    let charts = slots(&row);
    assert_eq!(
        tell(&row, &charts[..2], &["1m", "1m"]),
        "1m · left, 1m · right"
    );
    let grid = CanvasState::from_preset(preset("grid4+flow").unwrap());
    let charts = slots(&grid);
    let said = tell(&grid, &charts, &["1m"; 4]);
    assert_eq!(said, "1m · 1, 1m · 2, 1m · 3, 1m · 4");
}
