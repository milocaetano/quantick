//! A folded chart's handle as the window paints it, by each of its painters
//! and in both themes: where the workspace puts it, lit only by a pointer that
//! may take it, its words in the scene and its tooltip; and the two gestures
//! that open it, a click and a drag, neither taken for the other.
use super::*;

use crate::canvas_layout::{CANVAS_DIVIDER_PX, LAYOUT_PRESETS};
use crate::floating_panes::{model_rect, screen_rect};
use quantick_appearance::{DARK, LIGHT, ResolvedTheme, Token};
use quantick_workspace::canvas::{CanvasRect, PaneSlot, Rail, tree_rails, tree_seams};

/// `token` as the bundled theme `source` resolves it, in the renderer's bytes.
fn ink(source: &str, token: Token) -> egui::Color32 {
    let [r, g, b, a] = ResolvedTheme::parse(source)
        .unwrap()
        .color(token)
        .to_array();
    egui::Color32::from_rgba_premultiplied(r, g, b, a)
}

fn dress(h: &mut AppHarness, source: &str) {
    let appearance = &mut h.state_mut().runtime.appearance;
    appearance.apply_candidate(source, false).unwrap();
    h.step();
}

fn near(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min - b.min).length() < 0.01 && (a.max - b.max).length() < 0.01
}

/// Every filled rectangle the frame painted inside `within`.
fn painted_in(output: &egui::FullOutput, within: egui::Rect) -> Vec<(egui::Rect, egui::Color32)> {
    (painted_rects(output).into_iter())
        .filter(|shape| within.expand(0.01).contains_rect(shape.rect))
        .map(|shape| (shape.rect, shape.fill))
        .collect()
}

/// Two frames with the pointer at `at`: what the rail's lighting settles on.
fn hover(h: &mut AppHarness, at: egui::Pos2) -> &egui::FullOutput {
    let moved = vec![egui::Event::PointerMoved(at)];
    step_with(h, [moved.clone(), moved]);
    h.output()
}

/// Every app here holds bars: without any, the word of a connection takes the
/// canvas two seconds in, on however slow a machine.
///
/// The tab on the tree painter at `preset`, in `source`.
fn tree_app(preset: &str, source: &str) -> AppHarness {
    let (app, _cmd) = app_with_history(40);
    let mut h = app_harness(app, TEST_WINDOW);
    let preset = (LAYOUT_PRESETS.iter())
        .find(|listed| listed.id == preset)
        .expect("a registered preset");
    _ = quantick_session::tab::layout::pick(h.state_mut().active_tab_mut(), preset);
    dress(&mut h, source);
    h.step();
    h
}

fn whole(app: &QuantickApp) -> CanvasRect {
    app.active_tab().canvas.last_canvas
}

fn scene_words(app: &QuantickApp, id: &str) -> Option<String> {
    let scene = crate::control::scene_snapshot(app);
    let entry = scene
        .controls
        .into_iter()
        .find(|entry| entry.control_id == id)?;
    entry.description
}

/// The app at `preset`, which the column painter draws, in `source`.
fn column_app(preset: &'static str, source: &str) -> AppHarness {
    let launch = AppLaunch {
        scenario: crate::hooks::scenario_pairs(&[("QUANTICK_LAYOUT", preset)]),
        ..AppLaunch::default()
    };
    let (app, _cmd) = app_with_history_and_launch(40, launch);
    let mut h = app_harness(app, TEST_WINDOW);
    dress(&mut h, source);
    h.step();
    h
}

/// The one fold of the window, as whichever painter draws it lays it, and the
/// area its handle stays in.
fn fold(h: &AppHarness) -> (Rail, CanvasRect) {
    let (rail, canvas) = laid(h);
    let tab = h.state().active_tab();
    let stand = crate::shell::canvas::rail_stand(tab, &h.ctx, &rail, screen_rect(canvas));
    (stand.rail, stand.area)
}

fn laid(h: &AppHarness) -> (Rail, CanvasRect) {
    let app = h.state();
    let (tab, area) = (app.active_tab(), whole(app));
    let canvas = &tab.canvas;
    if !canvas.column_painted() {
        let rails = tree_rails(&canvas.state, area, CANVAS_DIVIDER_PX);
        assert_eq!(rails.len(), 1, "one handle");
        return (rails[0].rail.clone(), area);
    }
    match canvas.folds() {
        (false, false) => {
            let stack = crate::shell::canvas::context_stack_geometry(canvas, &tab.time_panes);
            let column = model_rect(stack.expect("a stack").0);
            let rails = canvas.stack_rails(column);
            assert_eq!(rails.len(), 1, "one handle");
            (rails[0].0.clone(), column)
        }
        (_, flow) => (canvas.state.side_rail(flow, area), area),
    }
}

fn handle(h: &AppHarness, lit: bool) -> egui::Rect {
    let (rail, area) = fold(h);
    screen_rect(rail.handle(area, lit).rect)
}

/// A handle at rest: one chart's, a count, one chart's on the flow's header.
const RESTS: [Token; 3] = [Token::FoldHandle, Token::FoldCount, Token::FlowKeyUnlitInk];

/// The last frame painted one handle: the fold's, at rest or `lit`.
fn assert_handle(h: &AppHarness, source: &str, lit: bool) {
    let fills = RESTS.map(|token| ink(source, token)).to_vec();
    let fills = if lit {
        vec![ink(source, Token::FoldHandleHover)]
    } else {
        fills
    };
    let every: Vec<_> = (fills.iter().copied())
        .chain([ink(source, Token::FoldHandleHover)])
        .collect();
    let painted: Vec<_> = (painted_rects(h.output()).into_iter())
        .filter(|shape| every.contains(&shape.fill))
        .map(|shape| (shape.rect, shape.fill))
        .collect();
    let at = handle(h, lit);
    assert!(
        matches!(&painted[..], [(rect, ink)] if near(*rect, at) && fills.contains(ink)),
        "one handle at {at:?} in {fills:?}; painted {painted:?}"
    );
    let over = (painted_rects(h.output()).into_iter())
        .skip_while(|shape| !fills.contains(&shape.fill))
        .skip(1)
        .find(|shape| shape.fill.a() == 255 && shape.rect.intersects(at));
    let over = over.map(|shape| shape.rect);
    assert_eq!(over, None, "nothing painted over the handle");
}

/// Every painter's folds, by the layout and the side or stacked chart folded.
fn folded(source: &str) -> Vec<(&'static str, AppHarness, &'static str)> {
    let mut out = Vec::new();
    for (name, preset, flow, what) in [
        ("column charts", "time+flow", false, "Time · "),
        ("column flow", "time+flow", true, "Order flow · "),
        ("tree flow", "time+time+flow", true, "Order flow · "),
        ("tree grid", "grid4+flow", false, "Time · "),
        ("tree flat", "flow-over-time", true, "Order flow · "),
        ("tree flat charts", "flow-over-time", false, "Time · "),
    ] {
        let mut h = if name.starts_with("column") {
            column_app(preset, source)
        } else {
            tree_app(preset, source)
        };
        let canvas = &mut h.state_mut().active_tab_mut().canvas;
        assert!(canvas.fold(flow, true), "{name}");
        h.run_steps(2);
        out.push((name, h, what));
    }
    let mut h = column_app("stack2+flow", source);
    let canvas = &mut h.state_mut().active_tab_mut().canvas;
    canvas.on_stack(|stack| stack.fold_one(true));
    h.run_steps(2);
    out.push(("stacked chart", h, "Time · "));
    let mut h = column_app("stack2+flow", source);
    let canvas = &mut h.state_mut().active_tab_mut().canvas;
    canvas.on_stack(|stack| stack.fold_one(false));
    h.run_steps(2);
    out.push(("stacked chart, lower", h, "Time · "));
    out
}

/// Each painter's one handle, where the workspace lays it: at rest, lit while
/// the pointer is on its press area, at rest again away from it. The scene
/// bounds it and says what it holds and how to open it.
#[test]
fn every_painter_paints_one_handle_that_lights_under_the_pointer() {
    for source in [DARK, LIGHT] {
        for (name, mut h, what) in folded(source) {
            println!("{name}");
            assert_handle(&h, source, false);
            let (rail, area) = fold(&h);
            let words = scene_words(h.state(), &Rail::control_id(rail.slots[0]));
            let words = words.expect("the handle's words");
            assert!(
                words.starts_with(what) && words.ends_with(" · click or drag to open"),
                "{words}"
            );
            let count = rail.holds.panes().to_string();
            let counted = painted_text(h.output()).contains(&count);
            assert!(rail.holds.panes() == 1 || counted, "the count");
            let reach = screen_rect(rail.press(area));
            let on = reach.center() + (reach.center() - handle(&h, false).center()) * 0.5;
            hover(&mut h, on);
            assert_handle(&h, source, true);
            hover(
                &mut h,
                on + egui::vec2(60.0, 60.0) * if on.x > 700.0 { -1.0 } else { 1.0 },
            );
            assert_handle(&h, source, false);
        }
    }
}

/// A divider between two open panes is no rail: the chrome's band and a line
/// in the theme's border, on both painters.
#[test]
fn a_divider_between_open_panes_paints_its_band_and_its_line() {
    for source in [DARK, LIGHT] {
        let inks = [Token::Chrome, Token::Border].map(|token| ink(source, token));
        let fills = |h: &AppHarness, at| painted_in(h.output(), at).into_iter().map(|(_, ink)| ink);
        let h = column_app("time+flow", source);
        let divider = h.state().active_tab().ui.canvas_divider;
        let divider = divider.expect("a divider");
        assert!(fills(&h, divider).eq(inks), "column");

        let h = tree_app("time+time+flow", source);
        let app = h.state();
        let seams = tree_seams(
            &app.active_tab().canvas.state,
            whole(app),
            CANVAS_DIVIDER_PX,
        );
        for seam in seams {
            let at = screen_rect(seam.rect);
            assert!(fills(&h, at).eq(inks), "tree");
        }
    }
}

/// Frames with the pointer resting at `at`, long enough for a tooltip's
/// delay; the last frame's output.
fn rest(h: &mut AppHarness, at: egui::Pos2) -> &egui::FullOutput {
    step_with(h, [vec![egui::Event::PointerMoved(at)]]);
    h.run_steps(51);
    h.output()
}

fn says(output: &egui::FullOutput, words: &str) -> bool {
    painted_text(output).iter().any(|text| text == words)
}

/// The order flow folded against the right edge by the tree painter.
fn flow_folded() -> AppHarness {
    let mut h = tree_app("time+time+flow", DARK);
    let canvas = &mut h.state_mut().active_tab_mut().canvas;
    assert!(canvas.state.fold_flow_side(true, true));
    h.run_steps(2);
    h
}

/// A press at `from` carried to `to` and still held.
fn drag_to(h: &mut AppHarness, from: egui::Pos2, to: egui::Pos2) {
    let moved = |at| vec![egui::Event::PointerMoved(at)];
    step_with(h, [moved(from), press_at(from, true)]);
    let steps = (1..=12).map(|step| moved(from.lerp(to, step as f32 / 12.0)));
    step_with(h, steps);
    assert!(h.ctx.dragged_id().is_some(), "a drag is under way");
}

/// The handle says its words to a resting pointer; a chart's own drag passing
/// over it neither lights it nor makes it speak; its own drag keeps it lit
/// wherever the pointer wanders; a chart floating over it takes the pointer.
#[test]
fn only_a_pointer_that_may_take_the_handle_lights_it() {
    let mut h = flow_folded();
    let at = handle(&h, false).center();
    let words = scene_words(h.state(), &Rail::control_id(fold(&h).0.slots[0])).unwrap();
    assert!(says(rest(&mut h, at), &words), "lit and idle");

    drag_to(&mut h, at - egui::vec2(400.0, 0.0), at);
    assert_handle(&h, DARK, false);
    h.run_steps(50);
    assert!(!says(h.output(), &words), "no tooltip during a drag");
    step_with(&mut h, [vec![pointer_button(at, false)]]);

    let mut h = flow_folded();
    let below = egui::pos2(at.x, screen_rect(whole(h.state())).bottom() + 15.0);
    drag_to(&mut h, at, below);
    assert_handle(&h, DARK, true);
    step_with(&mut h, [vec![pointer_button(below, false)]]);

    let mut h = flow_folded();
    let area = whole(h.state());
    let state = &mut h.state_mut().active_tab_mut().canvas.state;
    let slot = state.add(quantick_workspace::canvas::PaneKind::Time, area);
    let over = CanvasRect::new(at.x - 200.0, at.y - 150.0, 300.0, 300.0);
    state.float(slot.unwrap(), over).unwrap();
    h.run_steps(6);
    assert!(
        !says(rest(&mut h, at), &words),
        "no tooltip under the float"
    );
    let lit = ink(DARK, Token::FoldHandleHover);
    assert!(
        painted_rects(h.output())
            .iter()
            .all(|shape| shape.fill != lit)
    );
}

/// A press at `at`, `jitter` points of travel, and a release.
fn click(h: &mut AppHarness, at: egui::Pos2, jitter: f32) {
    let to = at + egui::vec2(jitter, jitter);
    let moved = |at| vec![egui::Event::PointerMoved(at)];
    step_with(
        h,
        [
            moved(at),
            press_at(at, true),
            moved(to),
            vec![pointer_button(to, false)],
        ],
    );
    h.run_steps(2);
}

/// Every chart's place in the window, by its side.
fn bands(h: &AppHarness) -> Vec<(usize, egui::Rect)> {
    let drawn = h.state().active_tab().ui.drawn_bands.iter();
    let mut out: Vec<_> = drawn.map(|(side, at)| (side.index(), *at)).collect();
    out.sort_by_key(|(side, _)| *side);
    out
}

fn same(a: &[(usize, egui::Rect)], b: &[(usize, egui::Rect)]) -> bool {
    a.len() == b.len()
        && (a.iter().zip(b)).all(|(a, b)| {
            a.0 == b.0 && (a.1.min - b.1.min).length() < 1.0 && (a.1.max - b.1.max).length() < 1.0
        })
}

/// On each painter, a click on the handle of one chart, two points of jitter
/// in it too, opens it where it was.
#[test]
fn a_click_with_a_jitter_opens_the_chart_where_it_was() {
    for jitter in [0.0, 1.5] {
        for (name, preset, column) in [
            ("column", "time+flow", true),
            ("tree", "time+time+flow", false),
            ("stack", "stack2+flow", true),
        ] {
            let mut h = if column {
                column_app(preset, DARK)
            } else {
                tree_app(preset, DARK)
            };
            h.run_steps(2);
            let open = bands(&h);
            let canvas = &mut h.state_mut().active_tab_mut().canvas;
            if name == "stack" {
                canvas.on_stack(|stack| stack.fold_one(true));
            } else {
                assert!(canvas.fold(true, true));
            }
            h.run_steps(2);
            assert_eq!(bands(&h).len(), open.len() - 1, "{name}: folded");
            let at = handle(&h, false).center();
            click(&mut h, at, jitter);
            let now = bands(&h);
            assert!(same(&now, &open), "{name}: {now:?} was {open:?}");
        }
    }
}

/// A drag carried out and back to where it was pressed, then let go on the
/// handle, is no click; and every frame of a drag that opens a chart, and of
/// the click that does, has charts from edge to edge.
#[test]
fn a_drag_is_never_a_click_and_no_frame_is_left_blank() {
    let covered = |h: &AppHarness| {
        let wide = |at: &(usize, egui::Rect)| at.1.width();
        let spent: f32 = bands(h).iter().map(wide).sum();
        let gaps = (bands(h).len() - 1) as f32 * CANVAS_DIVIDER_PX;
        let whole = whole(h.state()).w;
        assert!((spent + gaps - whole).abs() < 0.5, "{spent} of {whole}");
        for (_, band) in bands(h) {
            let shapes = painted_rects(h.output()).into_iter();
            let on = shapes
                .filter(|shape| band.contains_rect(shape.rect))
                .count();
            assert!(on > 1, "a chart painted nothing in {band:?}");
        }
    };
    let mut h = flow_folded();
    let at = handle(&h, false).center();
    let moved = |at| vec![egui::Event::PointerMoved(at)];
    step_with(&mut h, [moved(at), press_at(at, true)]);
    let out = (1..=12).chain((0..12).rev());
    for step in out {
        let to = at - egui::vec2(step as f32 * 40.0, 0.0);
        step_with(&mut h, [moved(to)]);
        covered(&h);
    }
    step_with(&mut h, [vec![pointer_button(at, false)]]);
    h.run_steps(2);
    assert_eq!(bands(&h).len(), 2, "folded again, not opened by a click");

    step_with(
        &mut h,
        [
            moved(at),
            press_at(at, true),
            vec![pointer_button(at, false)],
        ],
    );
    for _ in 0..3 {
        covered(&h);
        h.step();
    }
    assert_eq!(bands(&h).len(), 3, "open");
}

/// The rows of the open list, by the control each is in the scene.
fn row(h: &AppHarness, id: &str) -> Option<egui::Rect> {
    let menus = &h.state().active_tab().ui.menus;
    let mut drawn = menus.drawn.iter();
    drawn
        .find(|control| control.id == id)
        .map(|control| control.rect)
}

/// The handle of four charts lists them: Esc and a press outside close the
/// list, a row opens its chart alone, "Open all" gives the layout back.
#[test]
fn a_handle_of_several_charts_lists_them() {
    let mut h = tree_app("grid4+flow", DARK);
    h.run_steps(2);
    let open = bands(&h);
    let canvas = &mut h.state_mut().active_tab_mut().canvas;
    assert!(canvas.fold(false, true));
    h.run_steps(2);
    let at = handle(&h, false).center();
    let slots: Vec<PaneSlot> = fold(&h).0.slots.to_vec();
    assert_eq!(slots.len(), 4);
    let one = format!("pane_menu.{}.restore", slots[2]);
    let all = format!("pane_menu.{}.open_all", slots[0]);

    click(&mut h, at, 1.0);
    let rows: Vec<_> = (slots.iter())
        .map(|slot| row(&h, &format!("pane_menu.{slot}.restore")).expect("a row each"))
        .collect();
    assert!(
        rows.windows(2)
            .all(|pair| pair[0].bottom() <= pair[1].top())
    );
    assert_eq!(bands(&h).len(), 1, "a list, nothing opened");
    step_with(&mut h, [vec![key_press(egui::Key::Escape)]]);
    h.run_steps(2);
    assert_eq!(row(&h, &one), None, "Esc closes it");

    click(&mut h, at, 0.0);
    click(&mut h, at, 1.0);
    assert_eq!(row(&h, &one), None, "a second click closes it");

    click(&mut h, at, 0.0);
    assert!(row(&h, &one).is_some());
    hover(&mut h, at + egui::vec2(500.0, 200.0));
    let lit = ink(DARK, Token::FoldHandleHover);
    let mut shapes = painted_rects(h.output()).into_iter();
    assert!(shapes.any(|shape| shape.fill == lit), "lit while listed");
    let outside = at + egui::vec2(500.0, 200.0);
    step_with(
        &mut h,
        [
            vec![egui::Event::PointerMoved(outside)],
            press_at(outside, true),
        ],
    );
    h.step();
    assert_eq!(row(&h, &one), None, "a press outside closes it");
    step_with(&mut h, [vec![pointer_button(outside, false)]]);

    click(&mut h, at, 0.0);
    let to = row(&h, &one).unwrap().center();
    click(&mut h, to, 0.0);
    assert_eq!(bands(&h).len(), 2, "one chart opened");
    assert_eq!(row(&h, &one), None, "and the list is gone");

    let canvas = &mut h.state_mut().active_tab_mut().canvas;
    assert!(canvas.fold(false, true));
    h.run_steps(2);
    let at = handle(&h, false).center();
    click(&mut h, at, 0.0);
    let to = row(&h, &all).unwrap().center();
    click(&mut h, to, 0.0);
    let now = bands(&h);
    assert!(same(&now, &open), "{now:?} was {open:?}");
}

/// The options button of the chart beside a fold keeps its click, upright and
/// stacked: the handle's press area stands clear of the headers.
#[test]
fn a_fold_leaves_the_buttons_beside_it_their_clicks() {
    let mut stack = column_app("stack2+flow", DARK);
    let canvas = &mut stack.state_mut().active_tab_mut().canvas;
    canvas.on_stack(|stack| stack.fold_one(true));
    let beside = |preset, source| {
        let mut h = tree_app(preset, source);
        assert!(h.state_mut().active_tab_mut().canvas.fold(true, true));
        h
    };
    let cases = [
        ("upright", flow_folded()),
        ("stacked", stack),
        ("beside two", beside("stack2+flow", DARK)),
        ("beside three", beside("stack3+flow", DARK)),
        ("beside a grid", beside("grid4+flow", DARK)),
    ];
    for (name, mut h) in cases {
        h.run_steps(2);
        let line = screen_rect(fold(&h).0.line).expand(28.0);
        let menus = &h.state().active_tab().ui.menus;
        let doors: Vec<_> = (menus.drawn.iter())
            .filter(|control| control.label == "Chart options" && line.intersects(control.rect))
            .map(|control| (control.id.clone(), control.rect.center()))
            .collect();
        let drawn: Vec<_> = (menus.drawn.iter())
            .map(|control| (&control.label, control.rect))
            .collect();
        assert!(
            !doors.is_empty(),
            "{name}: no button at {line:?}: {drawn:?}"
        );
        for (id, at) in doors {
            click(&mut h, at, 0.0);
            let row = row(&h, &format!("{id}.minimize"));
            assert!(row.is_some(), "{name}: {id} opened its menu");
            step_with(&mut h, [vec![key_press(egui::Key::Escape)]]);
        }
    }
}

/// Dragging a handle whose list is open puts the list away, and no other menu
/// takes its place; so does a restore from outside.
#[test]
fn an_open_list_ends_with_its_fold() {
    for by_drag in [true, false] {
        let mut h = tree_app("grid4+flow", DARK);
        let canvas = &mut h.state_mut().active_tab_mut().canvas;
        assert!(canvas.fold(false, true));
        h.run_steps(2);
        let slot = fold(&h).0.slots[0];
        let at = handle(&h, false).center();
        click(&mut h, at, 0.0);
        assert!(row(&h, &format!("pane_menu.{slot}.restore")).is_some());
        if by_drag {
            drag_to(&mut h, at, at + egui::vec2(400.0, 0.0));
        } else {
            let state = &mut h.state_mut().active_tab_mut().canvas.state;
            assert_eq!(state.restore(slot), Ok(true));
            h.run_steps(3);
        }
        let menus = &h.state().active_tab().ui.menus;
        let rows: Vec<_> = (menus.drawn.iter())
            .filter(|control| control.id.matches('.').count() == 2)
            .filter(|control| !control.id.ends_with(".rail"))
            .map(|control| &control.id)
            .collect();
        assert!(rows.is_empty(), "by drag {by_drag}: {rows:?}");
    }
}

/// A launch that folds a stacked chart draws the frame before that chart is
/// built, and its one handle after.
#[test]
fn a_stacked_chart_folded_at_launch_draws_from_the_first_frame() {
    for hook in [
        "QUANTICK_CONTEXT_UPPER_COLLAPSED",
        "QUANTICK_CONTEXT_LOWER_COLLAPSED",
    ] {
        let scenario =
            crate::hooks::scenario_pairs(&[("QUANTICK_LAYOUT", "time+time+flow"), (hook, "1")]);
        let launch = AppLaunch {
            scenario,
            ..AppLaunch::default()
        };
        let (mut app, _cmd) = app_with_history_and_launch(40, launch);
        app.active_tab_mut().time_panes.truncate(1);
        let mut h = app_harness(app, TEST_WINDOW);
        h.run_steps(4);
        assert_eq!(fold(&h).0.slots.len(), 1, "{hook}");
    }
}

/// The launch hook folds the chart under the order flow to a handle too.
#[test]
fn a_chart_folded_at_launch_under_the_flow_leaves_its_handle() {
    let scenario = crate::hooks::scenario_pairs(&[
        ("QUANTICK_LAYOUT", "flow-over-time"),
        ("QUANTICK_PANE_COLLAPSED", "1"),
    ]);
    let launch = AppLaunch {
        scenario,
        ..AppLaunch::default()
    };
    let (app, _cmd) = app_with_history_and_launch(40, launch);
    let mut h = app_harness(app, TEST_WINDOW);
    dress(&mut h, DARK);
    h.run_steps(4);
    assert_handle(&h, DARK, false);
}

/// The launch hook that opens a chart's menu opens the list of the handle it
/// is folded behind, and the list stays.
#[test]
fn the_menu_hook_opens_the_list_of_folded_charts() {
    let scenario = crate::hooks::scenario_pairs(&[
        ("QUANTICK_LAYOUT", "stack3+flow"),
        ("QUANTICK_PANE_COLLAPSED", "1"),
        ("QUANTICK_PANE_MENU", "1"),
    ]);
    let launch = AppLaunch {
        scenario,
        ..AppLaunch::default()
    };
    let (app, _cmd) = app_with_history_and_launch(40, launch);
    let mut h = app_harness(app, TEST_WINDOW);
    h.run_steps(6);
    let slots = fold(&h).0.slots;
    assert_eq!(slots.len(), 3);
    for slot in slots {
        let shown = row(&h, &format!("pane_menu.{slot}.restore"));
        assert!(shown.is_some(), "a row for {slot}");
    }
}

/// Every layout tab under a fold at the bottom keeps its click, however many.
#[test]
fn a_fold_at_the_bottom_leaves_the_layout_tabs_their_clicks() {
    for (name, mut h, _) in folded(DARK) {
        let (rail, area) = fold(&h);
        let tab = h.state().active_tab();
        let press = screen_rect(rail.press(area));
        for (side, band) in &tab.ui.drawn_bands {
            let pane = tab.pane(*side);
            if !pane.frame.docked {
                continue;
            }
            let band = crate::scene_painter::pixel_rect(*band);
            let row = quantick_ui_model::layout_dialogs::handle_row(band, pane.frame.time_strip);
            let strip = crate::scene_painter::EguiRect::egui(row);
            let end = crate::layout_strip::tabs_end(&h.ctx, pane.id).expect("tabs drawn");
            let tabs = strip.with_max_x(end);
            assert!(
                !tabs.shrink(0.5).intersects(press),
                "{name}: {press:?} on {tabs:?}"
            );
        }
        h.step();
    }
}
