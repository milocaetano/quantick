//! The toolbar's + and the charts it adds: floating over the canvas, docked
//! by a drop on an edge, parked in a corner, popped out to a window of their
//! own and brought back, and restored with the workspace.
use super::*;

use crate::canvas_layout::preset;
use quantick_workspace::canvas::{
    CanvasRect, Corner, FloatHost, PARK_MARGIN_PX, PaneKind, PaneMode, WIDGETS, park_rect,
};

/// Where the toolbar or the tab published the control `id`.
fn drawn(app: &QuantickApp, id: &str) -> Option<egui::Rect> {
    let toolbar = app.chrome.toolbar_controls.iter();
    (toolbar.chain(&app.active_tab().ui.menus.drawn))
        .find(|control| control.id == id)
        .map(|control| control.rect)
}

/// Press what was painted as `id`, and let what it opens settle.
fn press(h: &mut AppHarness, id: &str) {
    let rect = drawn(h.state(), id).unwrap_or_else(|| panic!("{id} was not drawn"));
    click_at(h, rect.center());
    h.run_steps(3);
}

/// A tab on `id`, its charts built, saved with auto save off.
fn saved_tab(id: &str) -> AppHarness {
    let (app, _evt, _cmd, _book) = test_app();
    // On a real clock a slow host reaches the empty chart's overlay, which
    // stands in place of every pane.
    let mut h = pinned_harness(app, TEST_WINDOW);
    let app = h.state_mut();
    app.runtime
        .workspace
        .files
        .book_mut()
        .book_mut()
        .set_autosave(false);
    _ = quantick_session::tab::layout::pick(h.state_mut().active_tab_mut(), preset(id).unwrap());
    h.run_steps(6);
    save(&mut h);
    h
}

fn save(h: &mut AppHarness) {
    let (key, ctrl) = (egui::Key::S, egui::Modifiers::CTRL);
    let tap = [key_press_with(key, ctrl), key_release_with(key, ctrl)];
    step_with(h, [tap.to_vec()]);
    h.run_steps(2);
}

/// Put the tab back on its workspace as saved, as opening it does.
fn reload(h: &mut AppHarness) {
    let app = h.state_mut();
    let id = app.runtime.tabs.active_id();
    let book = app.runtime.workspace.files.book();
    let saved = book.book().recipe(&book.tab_row(id).0).cloned();
    let recipe = saved.expect("the tab's workspace is saved");
    quantick_workspace::book_upkeep::show_recipe(&mut app.owners(), id, &recipe);
    h.run_steps(6);
}

/// Add a timeframe chart from the + menu, as a trader does; its slot.
pub(super) fn add_chart(h: &mut AppHarness) -> u32 {
    let before = h.state().active_tab().canvas.state.panes();
    press(h, "toolbar.add_widget");
    press(h, "add_widget.timeframe-chart");
    h.run_steps(6);
    let after = h.state().active_tab().canvas.state.panes();
    let added = after.iter().find(|pane| !before.contains(pane));
    added.expect("the + menu added a chart").0
}

fn host(app: &QuantickApp, slot: u32) -> Option<FloatHost> {
    app.active_tab().canvas.state.host(slot).cloned()
}

pub(super) fn grip(app: &QuantickApp, slot: u32) -> egui::Pos2 {
    let Some(FloatHost::Canvas { rect }) = host(app, slot) else {
        panic!("chart {slot} floats over the canvas");
    };
    egui::pos2(rect.x + rect.w / 2.0, rect.y + 17.0)
}

#[test]
fn a_manually_sized_indicator_stays_visible_after_adding_a_horizontal_chart() {
    let (mut app, _commands) = app_with_history(200);
    let indicator = add_pane_indicator(&mut app, "cvd", (0..200).map(f64::from).collect());
    let mut h = app_harness(app, TEST_WINDOW);
    let edge = pane_slots(h.state())[0].rect.center_top();
    drag_on(&mut h, edge, edge - egui::vec2(0.0, 150.0));
    h.run_steps(2);
    let requested = h
        .state()
        .active_tab()
        .flow_pane
        .indicators
        .all()
        .iter()
        .find(|view| view.slot == indicator)
        .unwrap()
        .sizing;
    assert!(matches!(
        requested,
        quantick_chart::indicator_views::PaneSizing::Manual(_)
    ));

    let added = add_chart(&mut h);
    let canvas = crate::floating_panes::screen_rect(h.state().active_tab().canvas.last_canvas);
    let from = grip(h.state(), added);
    let bottom = egui::pos2(canvas.center().x, canvas.bottom() - 8.0);
    drag_on(&mut h, from, bottom);
    h.run_steps(4);
    assert_eq!(
        h.state().active_tab().canvas.state.mode(added),
        Some(PaneMode::Docked)
    );
    assert_eq!(
        h.state()
            .active_tab()
            .flow_pane
            .indicators
            .all()
            .iter()
            .find(|view| view.slot == indicator)
            .unwrap()
            .sizing,
        requested
    );
    assert!(
        !pane_slots(h.state())[0].collapsed,
        "the existing indicator keeps its curve after the + and dock gestures"
    );
}

/// C16: the + menu lists the registry; picking "Timeframe chart" opens a
/// floating chart centred over the canvas, drawn on its own layer.
#[test]
fn add_widget_opens_a_centred_floating_chart() {
    let mut h = saved_tab("time+flow");
    press(&mut h, "toolbar.add_widget");
    let scope = h.state().runtime.tabs.windows().presented().0;
    assert!(
        h.state_mut()
            .surfaces
            .canvas_popovers
            .scoped(scope)
            .0
            .projection()
            .add_open,
        "the + opens ADD TO CANVAS"
    );
    let rows: Vec<_> = (h.state().chrome.add_menu.drawn.iter())
        .map(|control| control.id.trim_start_matches("add_widget.").to_owned())
        .collect();
    let registry: Vec<_> = WIDGETS.iter().map(|widget| widget.id.to_owned()).collect();
    assert_eq!(rows, registry, "one row per WIDGETS entry");
    press(&mut h, "add_widget.timeframe-chart");
    assert!(
        !h.state_mut()
            .surfaces
            .canvas_popovers
            .scoped(scope)
            .0
            .projection()
            .add_open,
        "a pick closes the menu"
    );
    h.run_steps(6);
    let tab = h.state().active_tab();
    let floating = tab.canvas.state.floating();
    assert_eq!(floating.len(), 1);
    assert_eq!(floating[0].kind, PaneKind::Time);
    let FloatHost::Canvas { rect } = floating[0].host else {
        panic!("over the canvas");
    };
    let canvas = crate::floating_panes::screen_rect(tab.canvas.last_canvas);
    assert!(
        (rect.x + rect.w / 2.0 - canvas.center().x).abs() < 1.0,
        "centred across"
    );
    assert!(
        (rect.y + rect.h / 2.0 - canvas.center().y).abs() < 1.0,
        "centred down"
    );
    let bands = &tab.ui.drawn_bands;
    let band = bands
        .iter()
        .find(|(_, band)| band.min.x > rect.x - 1.0 && band.max.x < rect.x + rect.w + 1.0);
    assert!(band.is_some(), "the floating chart is drawn: {bands:?}");
    let slot = floating[0].slot;
    assert!(
        drawn(h.state(), &format!("pane_menu.{slot}")).is_some(),
        "it wears its ⋯"
    );
}

/// C17: on 1 TF + Flow, a floating chart dropped on the left edge docks and
/// the layout becomes 2 TF + Flow, which the miniature rings; a corner drop
/// parks one with the 12 px margin; save and reload put the floating charts
/// back in place.
#[test]
fn left_edge_docks_corner_parks_reload_restores() {
    let mut h = saved_tab("time+flow");
    let docked = add_chart(&mut h);
    let canvas = crate::floating_panes::screen_rect(h.state().active_tab().canvas.last_canvas);
    let left = egui::pos2(canvas.left() + 8.0, canvas.center().y);
    let from = grip(h.state(), docked);
    drag_on(&mut h, from, left);
    h.run_steps(4);
    let state = &h.state().active_tab().canvas.state;
    assert_eq!(state.mode(docked), Some(PaneMode::Docked));
    assert_eq!(
        state.preset().map(|preset| preset.id),
        Some("time+time+flow")
    );
    let ring = (h.state().chrome.toolbar_controls.iter())
        .find(|control| control.id == "toolbar.capsule.layout");
    assert_eq!(
        ring.map(|control| control.label.as_str()),
        Some("2 TF + Flow")
    );

    let parked = add_chart(&mut h);
    let Some(FloatHost::Canvas { rect: before }) = host(h.state(), parked) else {
        panic!("floating");
    };
    let corner = egui::pos2(canvas.right() - 6.0, canvas.bottom() - 6.0);
    let from = grip(h.state(), parked);
    drag_on(&mut h, from, corner);
    h.run_steps(4);
    let area = crate::floating_panes::model_rect(canvas);
    let expected = park_rect(area, Corner::BottomRight, (before.w, before.h), &[]);
    assert_eq!(
        host(h.state(), parked),
        Some(FloatHost::Canvas { rect: expected })
    );
    assert_eq!(area.right() - expected.right(), PARK_MARGIN_PX);

    let floating = add_chart(&mut h);
    let placed = host(h.state(), floating);
    save(&mut h);
    let moved = CanvasRect::new(100.0, 140.0, 400.0, 300.0);
    let tab = h.state_mut().active_tab_mut();
    tab.canvas.state.float(floating, moved).unwrap();
    tab.canvas.state.float(parked, moved).unwrap();
    reload(&mut h);
    assert_eq!(host(h.state(), floating), placed, "restored in place");
    assert_eq!(
        host(h.state(), parked),
        Some(FloatHost::Canvas { rect: expected })
    );
    assert_eq!(
        h.state().active_tab().canvas.state.mode(docked),
        Some(PaneMode::Docked)
    );
}

/// C18: ⋯ → "Open in new window" puts a chart in its own window, whose ⋯
/// offers "Return to canvas", which brings it back; a save and reload keeps
/// a window on a monitor that is there and brings one on a monitor that is
/// gone back over the canvas.
#[test]
fn pop_out_and_return_round_trip() {
    let mut h = saved_tab("time+flow");
    let slot = add_chart(&mut h);
    press(&mut h, &format!("pane_menu.{slot}"));
    press(&mut h, &format!("pane_menu.{slot}.open_in_new_window"));
    let state = &h.state().active_tab().canvas.state;
    assert_eq!(state.mode(slot), Some(PaneMode::OsWindow));
    h.run_steps(4);
    press(&mut h, &format!("pane_menu.{slot}"));
    let rows: Vec<_> = (h.state().active_tab().ui.menus.drawn.iter())
        .filter(|control| control.id.starts_with(&format!("pane_menu.{slot}.")))
        .map(|control| control.label.clone())
        .collect();
    assert_eq!(rows, ["Return to canvas", "Remove chart"]);
    press(&mut h, &format!("pane_menu.{slot}.return_to_canvas"));
    assert_eq!(
        h.state().active_tab().canvas.state.mode(slot),
        Some(PaneMode::Floating)
    );

    let gone = add_chart(&mut h);
    let out = CanvasRect::new(3000.0, 200.0, 640.0, 420.0);
    let tab = h.state_mut().active_tab_mut();
    let primary = quantick_workspace::canvas::PRIMARY_MONITOR;
    tab.canvas.state.pop_out(slot, primary, out).unwrap();
    tab.canvas
        .state
        .pop_out(gone, "a monitor long unplugged", out)
        .unwrap();
    h.run_steps(2);
    save(&mut h);
    let moved = CanvasRect::new(40.0, 60.0, 500.0, 300.0);
    let tab = h.state_mut().active_tab_mut();
    tab.canvas.state.pop_out(slot, primary, moved).unwrap();
    reload(&mut h);
    let state = &h.state().active_tab().canvas.state;
    let (monitor, rect) = (primary.to_owned(), out);
    let saved = FloatHost::OsWindow { monitor, rect };
    assert_eq!(state.host(slot), Some(&saved), "its monitor is there");
    assert_eq!(
        state.mode(gone),
        Some(PaneMode::Floating),
        "back on the canvas"
    );
    let Some(FloatHost::Canvas { rect }) = state.host(gone) else {
        panic!("over the canvas");
    };
    assert_eq!((rect.w, rect.h), (out.w, out.h), "its size kept");
}

/// The capture hooks: the acts run through their capabilities once the
/// canvas drew, the + menu opens, and a floating chart is held for the dock
/// preview without being dropped.
#[test]
fn canvas_hooks_add_hold_and_open_the_menu() {
    let hooks = [
        ("QUANTICK_CANVAS_ACTS", "add:timeframe-chart"),
        ("QUANTICK_ADD_MENU", "1"),
        ("QUANTICK_CANVAS_HOLD", "2:0.03,0.5"),
    ];
    quantick_feed::hooks::captured::set_on_this_thread(Some(&hooks));
    let (mut app, _evt, _cmd, _book) = test_app();
    _ = quantick_session::tab::layout::pick(app.active_tab_mut(), preset("time+flow").unwrap());
    let mut h = app_harness(app, TEST_WINDOW);
    h.run_steps(4);
    quantick_feed::hooks::captured::set_on_this_thread(None);
    let tab = h.state().active_tab();
    let floating = tab.canvas.state.floating();
    assert_eq!(floating.len(), 1, "{:?}", tab.canvas.state.panes());
    assert_eq!(floating[0].slot, 2, "the slot the hook holds");
    assert!(tab.ui.floats.held.is_some(), "the chart is held");
    let scope = h.state().runtime.tabs.windows().presented().0;
    assert!(
        h.state_mut()
            .surfaces
            .canvas_popovers
            .scoped(scope)
            .0
            .projection()
            .add_open,
        "the + menu is up"
    );
    assert!(
        drawn(h.state(), "canvas.dock.left").is_some(),
        "the drop targets"
    );
}

/// Where the canvas model lays every docked pane of the active tab now.
fn model_rects(app: &QuantickApp) -> Vec<(u32, CanvasRect)> {
    let tab = &app.active_tab().canvas;
    let area = tab.last_canvas;
    tab.state.rects(area)
}

/// Each pane with the built chart its slot shows.
fn seats(app: &mut QuantickApp) -> Vec<(u32, Option<Option<usize>>)> {
    let canvas = &mut app.active_tab_mut().canvas;
    let slots: Vec<u32> = canvas.state.panes().iter().map(|pane| pane.0).collect();
    let mut seat = |slot| {
        quantick_workspace::canvas::slot_seat(&canvas.model.state, &mut canvas.model.seats, slot)
    };
    slots.into_iter().map(|slot| (slot, seat(slot))).collect()
}

/// C15: on 2 TF + Flow a chart is added, docked below chart 1 by a drop on
/// that chart's bottom zone, minimized, restored, and a seam dragged: every
/// pane keeps its seat, the restore puts every pane back where it stood, and
/// the seam moves only the panes beside it.
#[test]
fn canvas_dock_minimize_restore_resize_round_trip() {
    let mut h = saved_tab("time+time+flow");
    let added = add_chart(&mut h);
    let first = model_rects(h.state());
    let below = drawn(h.state(), "canvas.dock.beside.1.bottom")
        .expect("bottom guide")
        .center();
    let from = grip(h.state(), added);
    drag_on(&mut h, from, below);
    h.run_steps(4);
    let docked = model_rects(h.state());
    let at =
        |rects: &[(u32, CanvasRect)], held| rects.iter().find(|(slot, _)| *slot == held).unwrap().1;
    let (top, under) = (at(&docked, 1), at(&docked, added));
    assert_eq!(
        h.state().active_tab().canvas.state.mode(added),
        Some(PaneMode::Docked)
    );
    assert_eq!((under.x, under.w), (top.x, top.w), "below chart 1");
    assert_eq!(top.bottom(), under.y, "chart 1 split top over bottom");
    assert_eq!(at(&docked, 0), at(&first, 0), "chart 0 is unchanged");
    let seated = seats(h.state_mut());

    press(&mut h, &format!("pane_menu.{added}"));
    press(&mut h, &format!("pane_menu.{added}.minimize"));
    assert_eq!(
        h.state().active_tab().canvas.state.mode(added),
        Some(PaneMode::Minimized)
    );
    press(&mut h, &format!("pane_menu.{added}.strip"));
    assert_eq!(
        h.state().active_tab().canvas.state.mode(added),
        Some(PaneMode::Docked)
    );
    assert_eq!(
        model_rects(h.state()),
        docked,
        "the restore puts every pane back"
    );
    assert_eq!(seats(h.state_mut()), seated, "every pane keeps its seat");

    let area = h.state().active_tab().canvas.last_canvas;
    let state = &h.state().active_tab().canvas.state;
    let seams = quantick_workspace::canvas::tree_seams(state, area, CANVAS_DIVIDER_PX);
    let seam = (seams.iter())
        .find(|seam| seam.axis == quantick_workspace::canvas::SplitAxis::Row && seam.resizable)
        .expect("a seam between the charts");
    let grab = egui::pos2(
        seam.rect.x + seam.rect.w / 2.0,
        seam.rect.y + seam.rect.h / 2.0,
    );
    drag_on(&mut h, grab, grab + egui::vec2(30.0, 0.0));
    h.run_steps(2);
    let moved = model_rects(h.state());
    assert_ne!(moved, docked, "the seam moved");
    assert_eq!(seats(h.state_mut()), seated, "a seam drag keeps every seat");
    let flow = seated
        .iter()
        .find(|(_, seat)| *seat == Some(None))
        .unwrap()
        .0;
    let (now, was) = (at(&moved, flow), at(&docked, flow));
    let drift = [now.x - was.x, now.y - was.y, now.w - was.w, now.h - was.h];
    assert!(
        drift.iter().all(|d| d.abs() < 1e-3),
        "the flow beyond the seam stays: {was:?} -> {now:?}"
    );
    let (top, under) = (at(&moved, 1), at(&moved, added));
    assert_eq!((under.x, under.w), (top.x, top.w), "still below chart 1");
    assert!((top.h - at(&docked, 1).h).abs() < 0.5, "its split kept");
}

/// A docked chart's ⋯ is its grip: dragged past the lift distance the chart
/// is held while it stays in place, and dropped on the flow's centre the two
/// trade places, both docked; a click still opens the menu.
#[test]
fn a_dragged_menu_button_lifts_and_swaps_a_docked_chart() {
    let mut h = saved_tab("time+time+flow");
    let panes = h.state().active_tab().canvas.state.panes();
    let kind = |want| panes.iter().find(|pane| pane.1 == want).unwrap().0;
    let (chart, flow) = (kind(PaneKind::Time), kind(PaneKind::Flow));
    let before = model_rects(h.state());
    let at = |held| before.iter().find(|(slot, _)| *slot == held).unwrap().1;
    let button = drawn(h.state(), &format!("pane_menu.{chart}")).expect("the chart wears its ⋯");
    let press = button.center();
    step_with(&mut h, [press_at(press, true)]);
    step_with(
        &mut h,
        [vec![egui::Event::PointerMoved(
            press + egui::vec2(0.0, 60.0),
        )]],
    );
    let held = h
        .state()
        .active_tab()
        .ui
        .floats
        .held
        .map(|held| held.slot());
    assert_eq!(held, Some(chart), "held");
    let place = at(flow);
    let centre = egui::pos2(place.x + place.w / 2.0, place.y + place.h / 2.0);
    step_with(&mut h, [vec![egui::Event::PointerMoved(centre)]]);
    step_with(&mut h, [press_at(centre, false)]);
    h.run_steps(3);
    let state = &h.state().active_tab().canvas.state;
    assert_eq!(
        state.mode(chart),
        Some(PaneMode::Docked),
        "{:?}",
        state.panes()
    );
    assert_eq!(state.mode(flow), Some(PaneMode::Docked));
    let after = model_rects(h.state());
    let now = |held| after.iter().find(|(slot, _)| *slot == held).unwrap().1;
    assert_eq!(
        (now(chart), now(flow)),
        (place, at(chart)),
        "they traded places"
    );
    let id = h.state().runtime.tabs.active_id();
    assert!(
        h.state_mut()
            .surfaces
            .remove_chart
            .scoped(id)
            .0
            .menu_open()
            .is_none(),
        "a drag opens no menu"
    );
    press_menu_opens(&mut h, chart);
}

/// A click on the ⋯ still opens the chart's menu.
fn press_menu_opens(h: &mut AppHarness, slot: u32) {
    press(h, &format!("pane_menu.{slot}"));
    let app = h.state_mut();
    let id = app.runtime.tabs.active_id();
    assert_eq!(
        app.surfaces.remove_chart.scoped(id).0.menu_open(),
        Some(slot)
    );
}

#[test]
fn docked_title_space_lifts_the_addressed_pane_and_publishes_the_hovered_guides() {
    for (layout, moving_kind) in [("charts-2", PaneKind::Time), ("time+flow", PaneKind::Flow)] {
        let mut h = saved_tab(layout);
        let panes = model_rects(h.state());
        let source = h
            .state()
            .active_tab()
            .canvas
            .state
            .panes()
            .into_iter()
            .find(|(_, kind, _)| *kind == moving_kind)
            .expect("source pane")
            .0;
        let (destination, target) = panes
            .into_iter()
            .find(|(slot, _)| *slot != source)
            .expect("destination pane");
        let header = drawn(h.state(), &format!("pane_title.{source}")).expect("title drag region");
        let start = header.center();
        step_with(&mut h, [press_at(start, true)]);
        step_with(
            &mut h,
            [vec![egui::Event::PointerMoved(
                start + egui::vec2(0.0, 50.0),
            )]],
        );
        assert_eq!(
            h.state()
                .active_tab()
                .ui
                .floats
                .held
                .map(|held| held.slot()),
            Some(source)
        );
        let center = egui::pos2(target.x + target.w / 2.0, target.y + target.h / 2.0);
        step_with(&mut h, [vec![egui::Event::PointerMoved(center)]]);
        let controls = &h.state().active_tab().ui.menus.drawn;
        let swap = controls
            .iter()
            .find(|control| control.id == format!("canvas.dock.swap.{destination}"))
            .expect("hovered pane's Swap");
        assert!(swap.selected);
        assert!(
            !controls
                .iter()
                .any(|control| control.id == format!("canvas.dock.swap.{source}"))
        );
        step_with(&mut h, [vec![pointer_button(center, false)]]);
        assert!(
            h.state().active_tab().ui.floats.held.is_none(),
            "release settles the gesture"
        );
    }
}

/// The drop badges' arrows, which the headless overlay names by code point,
/// are the icon font's.
#[test]
fn drop_badges_draw_the_icon_fonts_arrows() {
    use egui_phosphor::regular as icons;
    use quantick_ui_model::canvas_guides::GuideMark;
    use quantick_workspace::canvas::Edge;
    let arrows = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
    assert_eq!(
        arrows.map(|edge| GuideMark::Split(edge).glyph().0),
        [
            icons::ARROW_LEFT,
            icons::ARROW_RIGHT,
            icons::ARROW_UP,
            icons::ARROW_DOWN
        ]
    );
}
