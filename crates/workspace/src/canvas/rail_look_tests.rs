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
        assert_eq!((handle.radius, handle.lit), (radius, lit), "{name}");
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
                let rect = rail.handle(area, lit).rect;
                let rim = HANDLE_OUTLINE_PX;
                assert!(rect.x - rim >= area.x && rect.right() + rim <= area.right());
                assert!(rect.y - rim >= area.y && rect.bottom() + rim <= area.bottom());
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
        let area = rail.stretch(CANVAS, &taken);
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
