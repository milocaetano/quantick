//! The pane header's wiring through the whole app: real input reaching the pane
//! it names, what the header paints, and what the scene says of it. What each
//! header shows and refuses is decided and tested in `quantick-chart`'s
//! `pane_header` and `flow_band`, `quantick-ui-model`'s `pane_header`,
//! `quantick-orderflow` and `quantick-workspace`'s `orderflow_panel`;
//! `quantick-ui-model/src/pane_header/coverage.md` maps each case to its owner.
use super::candle_aggression::context_harness;
use super::*;
use crate::state::BarSpec;
use quantick_chart::pane_header::{BubbleSample, HeaderControl, LayerToggle};
use quantick_control_wire::bubble_scale::BubbleScaleTarget;
use quantick_control_wire::orderflow_settings::{
    CLOSE_CAPABILITY_ID, OPEN_CAPABILITY_ID, SECTION_CAPABILITY_ID,
};
use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};
use quantick_orderflow::{LaneSide, LaneView};
use quantick_stores::ui_state::PanelSection;
use quantick_workspace::orderflow_panel::{PANEL_MAX_WIDTH_PX, PANEL_MIN_WIDTH_PX, PanelControl};
use serde_json::json;

mod header_buttons_and_focus;
mod header_in_tape_only_and_hold;
mod header_layout_and_paint;
mod header_panels_and_library;

const TRAIL: HeaderControl = HeaderControl::Side(LaneSide::Trail);
const TAPE: HeaderControl = HeaderControl::Side(LaneSide::Tape);
const GEAR: HeaderControl = HeaderControl::Settings(PanelControl::Gear);
const PANEL_CLOSE: HeaderControl = HeaderControl::Settings(PanelControl::Close);
const VIEW_KEYS: egui::Modifiers = egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT);

/// The split context fixture under kittest, its flow pane on 2000-tick bars
/// and focused.
fn flow_harness() -> (AppHarness, impl Sized) {
    let (mut h, events, commands) = context_harness();
    set_flow_bars(h.state_mut(), BarSpec::Tick(2000));
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    h.run_steps(2);
    (h, (events, commands))
}

fn set_flow_bars(app: &mut QuantickApp, spec: BarSpec) {
    let tab = app.active_tab_mut();
    let command = SelectionCommand::Replace(spec.into());
    (tab.flow_pane.spec)
        .update(command, BarInputAvailability::PRINTS)
        .unwrap();
    tab.apply_spec_changes();
    tab.apply_spec_changes();
}

/// A lone flow pane with 200 trades of candles to pan and zoom, focused.
fn charted_harness() -> (AppHarness, impl Sized) {
    let (app, commands) = app_with_history(200);
    let mut h = app_harness(app, TEST_WINDOW);
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    h.run_steps(2);
    (h, commands)
}

fn control_rect(app: &QuantickApp, side: PaneSide, control: HeaderControl) -> Option<egui::Rect> {
    (app.active_tab().pane(side).frame.header_controls.iter())
        .find_map(|(painted, rect)| (*painted == control).then_some(*rect))
}

fn flow_control(app: &QuantickApp, control: HeaderControl) -> egui::Rect {
    control_rect(app, PaneSide::Flow, control).expect("the header painted it")
}

fn layer(toggle: LayerToggle) -> HeaderControl {
    HeaderControl::Layer(toggle)
}

fn section_control(section: PanelSection) -> HeaderControl {
    HeaderControl::Settings(PanelControl::Section(section))
}

/// Where the header last drew `side`'s bars menu or `ƒx` button, by its id.
fn header_rect(h: &AppHarness, id: impl Fn(u64) -> egui::Id, side: PaneSide) -> Option<egui::Rect> {
    let id = id(h.state().active_tab().pane(side).id);
    h.ctx.data(|data| data.get_temp(id))
}

fn bars_of(h: &AppHarness, side: PaneSide) -> egui::Rect {
    header_rect(h, crate::pane_header::menu_id, side).expect("the header drew its bars")
}

fn fx_of(h: &AppHarness, side: PaneSide) -> egui::Rect {
    header_rect(h, crate::pane_header::indicators_id, side).expect("the header drew its ƒx")
}

fn view_of(app: &QuantickApp) -> LaneView {
    app.active_tab().tape().cached_config().live_lane.view()
}

fn on(app: &QuantickApp, layer: ChartLayer) -> bool {
    (app.active_tab().flow_pane).layer_switched_on(layer, &app.runtime.style)
}

fn set_view(h: &mut AppHarness, view: LaneView) {
    h.state_mut()
        .active_tab_mut()
        .tape_mut()
        .set_lane_view(view);
    h.run_steps(2);
}

fn chart_area(app: &QuantickApp, side: PaneSide) -> egui::Rect {
    app.active_tab()
        .pane(side)
        .frame
        .area
        .expect("the pane drew")
        .egui()
}

/// A click and a frame for what it changed.
fn click(h: &mut AppHarness, at: egui::Pos2) {
    click_at(h, at);
    h.step();
}

fn click_flow(h: &mut AppHarness, control: HeaderControl) {
    let at = flow_control(h.state(), control).center();
    click(h, at);
}

fn secondary_click(h: &mut AppHarness, at: egui::Pos2) {
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let frames = [vec![egui::Event::PointerMoved(at)], vec![button(true)]];
    step_with(h, frames.into_iter().chain([vec![button(false)], vec![]]));
}

/// A press held across frames, moved, and let go: a hand's drag.
fn slow_drag(h: &mut AppHarness, from: egui::Pos2, to: egui::Pos2) {
    let moved = |at| vec![egui::Event::PointerMoved(at)];
    let button = |at, pressed| vec![pointer_button(at, pressed)];
    let frames = [moved(from), button(from, true), moved(to), moved(to)];
    step_with(h, frames.into_iter().chain([button(to, false), vec![]]));
}

fn wheel(h: &mut AppHarness, at: egui::Pos2, dy: f32) {
    let wheel = egui::Event::MouseWheel {
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, dy),
        modifiers: egui::Modifiers::NONE,
    };
    step_with(h, [vec![egui::Event::PointerMoved(at), wheel], vec![]]);
}

/// `key` under `mods` as egui-winit delivers it: the modifiers change, the
/// held modifiers' own keys go down (a held Ctrl is a `Key::ControlLeft` in
/// egui 0.38) and stay down through the letter, then all of it comes up. The
/// letter's press and release share a frame, which `key_pressed` shortcuts read.
fn chord(h: &mut AppHarness, key: egui::Key, mods: egui::Modifiers) {
    let event = |key, pressed, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    let own = [
        (mods.ctrl, egui::Key::ControlLeft),
        (mods.shift, egui::Key::ShiftLeft),
    ];
    let own = own
        .into_iter()
        .filter_map(|(held, key)| held.then_some(key));
    let held = own.clone().map(|key| event(key, true, mods)).collect();
    let letter = vec![event(key, true, mods), event(key, false, mods)];
    step_with_modifiers(h, [held, letter], mods);
    let up = own
        .map(|key| event(key, false, egui::Modifiers::NONE))
        .collect();
    step_with(h, [up, vec![]]);
}

/// The first frame within `frames` whose painted text holds `wanted`.
fn painted_within(h: &mut AppHarness, frames: usize, wanted: impl Fn(&str) -> bool) -> Vec<String> {
    (0..frames)
        .map(|_| painted_text(&frame(h)))
        .find(|texts| texts.iter().any(|text| wanted(text)))
        .unwrap_or_default()
}

/// The rectangles of every painted text saying exactly this.
fn painted_text_rects(output: &egui::FullOutput, wanted: &str) -> Vec<egui::Rect> {
    (flat_shapes(output).into_iter())
        .filter_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == wanted => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
        .collect()
}

/// Every shape a frame painted, flattened.
fn flat_shapes(output: &egui::FullOutput) -> Vec<egui::Shape> {
    fn flat(shape: &egui::Shape, found: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| flat(shape, found)),
            shape => found.push(shape.clone()),
        }
    }
    let mut shapes = Vec::new();
    (output.shapes.iter()).for_each(|clipped| flat(&clipped.shape, &mut shapes));
    shapes
}

fn scene_selected(app: &QuantickApp, control: HeaderControl) -> Option<bool> {
    let pane = app.active_tab().flow_pane.id;
    let id = format!("pane.{pane}.header.{}", control.id_in_header());
    (crate::control::scene_snapshot(app).controls.iter())
        .find(|entry| entry.control_id == id)
        .map(|entry| entry.selected)
}

fn settings_call(
    app: &mut QuantickApp,
    capability: &str,
    fields: serde_json::Value,
) -> Result<serde_json::Value, quantick_control::error::ControlError> {
    let mut input = json!({ "tab_id": app.runtime.tabs.active_id().to_string() });
    (input.as_object_mut().unwrap()).extend(fields.as_object().unwrap().clone());
    app.control_action(
        capability,
        1,
        quantick_control_wire::local_invoke::ActionOrigin::Human,
        input,
    )
}

fn panel_open(app: &QuantickApp) -> bool {
    app.active_tab().tape().settings_panel.is_open()
}

fn hold_the_market(app: &mut QuantickApp) {
    let quiet = quantick_chart::connection_state::ConnectionState {
        link: quantick_chart::connection_state::Link::Quiet,
        ..app.active_tab().core.connection.state()
    };
    app.active_tab_mut().tape_mut().observe_market(quiet);
}

fn market_held(app: &QuantickApp) -> bool {
    app.active_tab()
        .tape()
        .cached_config()
        .live_lane
        .market_held()
}

/// What the candles show: their zoom and where their right edge is.
fn candle_viewport(app: &QuantickApp) -> (f32, f32) {
    let pane = &app.active_tab().flow_pane;
    let total = pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
    let viewport = &pane.model.viewport;
    (viewport.px_per_bar(), viewport.right_edge_bar(total))
}

/// What a key on the band wears: its dot's fill and whether it glows, and the
/// fill of any body painted under it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct KeyLook {
    dot: Option<egui::Color32>,
    glow: bool,
    body: Option<egui::Color32>,
}

/// The circles centred on `key`'s dot, widest first.
fn dot_circles(shapes: &[egui::Shape], key: egui::Rect) -> Vec<(f32, egui::Color32)> {
    let center =
        key.left_center() + egui::vec2(quantick_chart::pane_header::key_dot_inset(true), 0.0);
    let mut found: Vec<_> = (shapes.iter())
        .filter_map(|shape| match shape {
            egui::Shape::Circle(circle) if circle.center == center => {
                Some((circle.radius, circle.fill))
            }
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    found
}

fn key_look(shapes: &[egui::Shape], key: egui::Rect) -> KeyLook {
    let dot = quantick_chart::pane_header::KEY_DOT_PX / 2.0;
    let circles = dot_circles(shapes, key);
    let body = shapes.iter().find_map(|shape| match shape {
        egui::Shape::Rect(seen) if key.expand(3.0).contains_rect(seen.rect) => Some(seen.fill),
        egui::Shape::Mesh(mesh) if key.expand(3.0).contains_rect(mesh.calc_bounds()) => {
            Some(egui::Color32::TRANSPARENT)
        }
        _ => None,
    });
    KeyLook {
        dot: (circles.iter().rev()).find_map(|(radius, fill)| (*radius == dot).then_some(*fill)),
        glow: circles.iter().any(|(radius, _)| *radius > dot),
        body,
    }
}

#[path = "flow_lights_tests.rs"]
mod flow_lights_tests;

/// The time chart folded at the left edge, and the Trail closed on that same
/// edge: two handles, each opening its own.
#[test]
fn a_fold_and_a_closed_trail_on_one_edge_each_open() {
    for trail in [true, false] {
        let (mut h, _events, _commands) = context_harness();
        let tab = h.state_mut().active_tab_mut();
        tab.tape_mut()
            .set_lane_fold(quantick_orderflow::LaneFold::Candles);
        assert!(tab.canvas.fold(false, true));
        h.run_steps(3);
        let rest = crate::theme::get(&h.ctx).color(quantick_appearance::Token::FoldHandle);
        let mut handles: Vec<_> = (painted_rects(h.output()).into_iter())
            .filter(|shape| shape.fill == rest)
            .map(|shape| shape.rect)
            .collect();
        handles.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(handles.len(), 2, "{handles:?}");
        assert!(handles[0].bottom() < handles[1].top(), "{handles:?}");
        let lane = crate::pane::lane_rail::painted_rail(&h.state().active_tab().flow_pane);
        let lane = lane.expect("the Trail's handle").1;
        let find = |at: &&egui::Rect| at.intersects(lane) == trail;
        let at = handles.iter().find(find).expect("each its own").center();
        let moved = vec![egui::Event::PointerMoved(at)];
        step_with(&mut h, [moved.clone(), moved]);
        let lit = crate::theme::get(&h.ctx).color(quantick_appearance::Token::FoldHandleHover);
        let mut shapes = painted_rects(h.output()).into_iter();
        let on = shapes.any(|shape| shape.fill == lit && shape.rect.contains(at));
        assert!(on, "lit under the pointer");
        click(&mut h, at);
        h.step();
        let tab = h.state_mut().active_tab_mut();
        assert_eq!(tab.canvas.folds().0, trail, "the chart");
        let lane = &tab.tape_mut().cached_config().live_lane;
        assert_eq!(lane.fold_rail(900.0).is_none(), trail, "the Trail");
    }
}
