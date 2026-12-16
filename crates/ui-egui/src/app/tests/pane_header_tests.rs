//! The pane header's wiring through the whole app: real input reaching the pane
//! it names, what the header paints, and what the scene says of it. What each
//! header shows and refuses is decided and tested in `quantick-chart`'s
//! `pane_header` and `flow_band`, `quantick-ui-model`'s `pane_header`,
//! `quantick-orderflow` and `quantick-workspace`'s `orderflow_panel`;
//! `quantick-ui-model/src/pane_header/coverage.md` maps each case to its owner.
use super::candle_aggression::context_fixture;
use super::candle_aggression::context_harness;
use super::*;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use crate::state::BarSpec;
use quantick_chart::pane_header::{BubbleSample, HeaderControl, LayerToggle};
use quantick_control_handlers::orderflow_settings::{
    CLOSE_CAPABILITY_ID, OPEN_CAPABILITY_ID, SECTION_CAPABILITY_ID,
};
use quantick_control_handlers::wire::bubble_scale::BubbleScaleTarget;
use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};
use quantick_orderflow::{LaneFold, LaneSide, LaneView};
use quantick_stores::ui_state::PanelSection;
use quantick_workspace::orderflow_panel::{PANEL_MAX_WIDTH_PX, PANEL_MIN_WIDTH_PX, PanelControl};
use serde_json::json;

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
    app.control_action(capability, 1, crate::control::ActionOrigin::Human, input)
}

fn panel_open(app: &QuantickApp) -> bool {
    app.active_tab().tape().settings_panel.is_open()
}

/// What the candles show: their zoom and where their right edge is.
fn candle_viewport(app: &QuantickApp) -> (f32, f32) {
    let pane = &app.active_tab().flow_pane;
    let total = pane.series.state.bars().len() + usize::from(pane.series.state.partial().is_some());
    let viewport = &pane.model.viewport;
    (viewport.px_per_bar(), viewport.right_edge_bar(total))
}

/// Each pane's header drives its own pane, wherever focus sits: the row above
/// the charts names no bars and leaves one `ƒx` to each pane; a lower time
/// pane's menu changes that pane alone; a glyph switches its own pane's layer;
/// a right click on the flow footprint focuses the chart its settings edit.
#[test]
fn each_pane_header_drives_its_own_pane_and_leaves_focus_alone() {
    let (mut h, _ends) = flow_harness();
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    h.run_steps(2);
    let texts = painted_text(&frame(&mut h));
    let fx = texts.iter().filter(|text| *text == "ƒxIndicators").count();
    assert_eq!(fx, 3, "one ƒx per pane in {texts:?}");
    assert!(!texts.iter().any(|text| text == "bars"), "{texts:?}");

    let sides = [PaneSide::Time(0), PaneSide::Time(1), PaneSide::Flow];
    for (side, focus) in [
        (PaneSide::Time(1), PaneSide::Flow),
        (PaneSide::Flow, PaneSide::Time(0)),
    ] {
        h.state_mut().active_tab_mut().focus = focus;
        h.step();
        let tab = h.state().active_tab();
        let before = sides.map(|other| {
            let pane = tab.pane(other);
            (
                *pane.series.state.spec(),
                pane.spec.selected_id().to_owned(),
            )
        });
        let menu = bars_of(&h, side).center();
        click_at(&mut h, menu);
        let open = frame(&mut h);
        let tab = h.state().active_tab();
        let opened = sides.map(|other| {
            egui::Popup::is_id_open(&h.ctx, crate::pane_header::menu_id(tab.pane(other).id))
        });
        assert_eq!(
            opened,
            sides.map(|other| other == side),
            "{side:?}'s menu alone"
        );
        assert_eq!(tab.focus, focus, "{side:?}: opening keeps focus");
        let row =
            painted_text_center(&open, "volume").expect("the menu offers the registered kinds");
        click(&mut h, row);
        h.step();
        let tab = h.state().active_tab();
        for (other, (spec, selected)) in sides.into_iter().zip(&before) {
            let pane = tab.pane(other);
            if other == side {
                assert_eq!(pane.spec.selected_id(), "volume", "{side:?}");
                assert_eq!(pane.series.state.spec().id(), "volume", "{side:?} rebuilt");
            } else {
                assert_eq!(pane.series.state.spec(), spec, "{side:?} left {other:?}");
                assert_eq!(pane.spec.selected_id(), selected, "{side:?} left {other:?}");
            }
        }
        assert_eq!(tab.focus, focus, "{side:?}: focus stayed");
    }
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    h.step();

    let style = h.state().runtime.style;
    let footprint = |app: &QuantickApp, side| {
        (app.active_tab().pane(side)).layer_switched_on(ChartLayer::Footprint, &style)
    };
    let (time, flow) = (
        footprint(h.state(), PaneSide::Time(0)),
        footprint(h.state(), PaneSide::Flow),
    );
    let glyph = control_rect(h.state(), PaneSide::Time(0), layer(LayerToggle::Footprint))
        .expect("the time pane's own footprint");
    click(&mut h, glyph.center());
    assert_ne!(footprint(h.state(), PaneSide::Time(0)), time);
    assert_eq!(footprint(h.state(), PaneSide::Flow), flow);
    let bubbles = on(h.state(), ChartLayer::Bubbles);
    click_flow(&mut h, layer(LayerToggle::Bubbles));
    assert_ne!(on(h.state(), ChartLayer::Bubbles), bubbles);
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow, "focus stayed");

    h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
    h.step();
    let at = flow_control(h.state(), layer(LayerToggle::Footprint)).center();
    secondary_click(&mut h, at);
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow);
}

/// A press on the header is the header's: an armed drawing tool places no anchor
/// under a glyph and a right drag starts no ruler; a dragged sample sizes its own
/// target alone and a double click returns it to one; the wheel over the header
/// reaches nothing. The same drag and wheel on the bare chart pan and zoom it.
#[test]
fn a_press_on_the_header_stays_in_the_header() {
    let (mut h, _ends) = charted_harness();
    let bubbles = flow_control(h.state(), layer(LayerToggle::Bubbles)).center();
    let before = on(h.state(), ChartLayer::Bubbles);
    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click(&mut h, bubbles);
    assert_ne!(
        on(h.state(), ChartLayer::Bubbles),
        before,
        "the glyph answered"
    );
    assert!(
        (h.state().active_tab().flow_pane.drawings.items()).is_empty(),
        "no anchor landed under the glyph"
    );
    h.state_mut()
        .surfaces
        .toolrail
        .arm(crate::toolrail::Tool::Pointer);
    let right = |at, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let to = bubbles + egui::vec2(-60.0, 60.0);
    let frames = [
        vec![egui::Event::PointerMoved(bubbles), right(bubbles, true)],
        vec![egui::Event::PointerMoved(to)],
        vec![egui::Event::PointerMoved(to), right(to, false)],
    ];
    step_with(&mut h, frames);
    let ruler = h.state().chrome_reads().quick_range_actions();
    assert!(ruler.is_none(), "no ruler under the glyph");
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow);

    h.state_mut()
        .active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.show_aggressions = true);
    h.step();
    let size = |app: &QuantickApp, target: BubbleScaleTarget| {
        app.active_tab().tape().bubble_display_scale(target.into())
    };
    // Out of the glyph click's sequence, so the double click below is one.
    h.run_steps(30);
    let placed = candle_viewport(h.state());
    let candle = flow_control(h.state(), HeaderControl::Sample(BubbleSample::Candle)).center();
    slow_drag(&mut h, candle, candle - egui::vec2(30.0, 40.0));
    assert!((size(h.state(), BubbleScaleTarget::Candle) - 2.0).abs() < 0.01);
    assert_eq!(size(h.state(), BubbleScaleTarget::Tape), 1.0);
    click_at(&mut h, candle);
    click(&mut h, candle);
    assert_eq!(
        size(h.state(), BubbleScaleTarget::Candle),
        1.0,
        "a double click resets"
    );
    let sample = flow_control(h.state(), HeaderControl::Sample(BubbleSample::Tape)).center();
    let view = flow_control(h.state(), TAPE).center();
    wheel(&mut h, sample, 80.0);
    wheel(&mut h, view, 80.0);
    assert_eq!(size(h.state(), BubbleScaleTarget::Tape), 1.0);
    assert_eq!(
        candle_viewport(h.state()),
        placed,
        "the header moved no candle"
    );

    let chart = chart_area(h.state(), PaneSide::Flow);
    let bare = egui::pos2(chart.left() + 100.0, chart.center().y);
    wheel(&mut h, bare, 80.0);
    assert_ne!(
        candle_viewport(h.state()).0,
        placed.0,
        "the bare chart zooms"
    );
    let zoomed = candle_viewport(h.state());
    slow_drag(&mut h, bare, bare + egui::vec2(60.0, 0.0));
    assert_ne!(candle_viewport(h.state()), zoomed, "and pans");
}

/// The view keys show their side alone and then both on a focused flow pane, are
/// swallowed on a time pane, and never reach `Ctrl+T`'s tab or `Ctrl+R`'s
/// replay; a held key acts once. Tape alone, `Ctrl+B` and `Ctrl+F` are refused
/// with the candles' glyphs gone, the layers keep their state, and back beside
/// the glyphs and the keys return. The moves are `orderflow`'s `lane_view_tests`.
#[test]
fn the_view_keys_reach_the_focused_flow_pane_alone() {
    for (key, alone) in [
        (egui::Key::T, LaneView::TapeOnly),
        (egui::Key::R, LaneView::CandlesOnly),
    ] {
        let (mut h, _ends) = flow_harness();
        let tabs = h.state().runtime.tabs.len();
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), alone, "{key:?}");
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{key:?}");
        h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
        h.step();
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(
            view_of(h.state()),
            LaneView::Beside,
            "a time pane has no tape"
        );
        let app = h.state();
        assert_eq!(app.runtime.tabs.len(), tabs, "{key:?} opened no tab");
        assert!(!app.surfaces.market_palette.model_state.is_open());
        assert!(!app.surfaces.replay_browser.browser_is_open());
    }

    let (mut h, _ends) = flow_harness();
    let tabs = h.state().runtime.tabs.len();
    let key = |key, pressed, repeat, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers,
    };
    let down = [egui::Key::ControlLeft, egui::Key::ShiftLeft, egui::Key::T];
    let first = down.map(|held| key(held, true, false, VIEW_KEYS)).to_vec();
    step_with_modifiers(&mut h, [first], VIEW_KEYS);
    for _ in 0..3 {
        let repeat =
            [egui::Key::ControlLeft, egui::Key::T].map(|held| key(held, true, true, VIEW_KEYS));
        step_with_modifiers(&mut h, [repeat.to_vec()], VIEW_KEYS);
        assert_eq!(
            view_of(h.state()),
            LaneView::TapeOnly,
            "a repeat moved the view"
        );
    }
    let up = down.map(|held| key(held, false, false, egui::Modifiers::NONE));
    step_with(&mut h, [up.to_vec(), vec![]]);
    assert!(!h.state().surfaces.market_palette.model_state.is_open());
    assert_eq!(h.state().runtime.tabs.len(), tabs, "a repeat opened a tab");

    let toggles = [
        LayerToggle::Bubbles,
        LayerToggle::Heatmap,
        LayerToggle::Footprint,
    ];
    let painted = |app: &QuantickApp| {
        toggles.map(|toggle| control_rect(app, PaneSide::Flow, layer(toggle)).is_some())
    };
    let states = |app: &QuantickApp| toggles.map(|toggle| on(app, toggle.layer()));
    set_view(&mut h, LaneView::Beside);
    let kept = states(h.state());
    set_view(&mut h, LaneView::TapeOnly);
    assert_eq!(
        painted(h.state()),
        [false; 3],
        "no candles, no glyphs for them"
    );
    for key in [egui::Key::B, egui::Key::F] {
        chord(&mut h, key, egui::Modifiers::CTRL);
    }
    assert_eq!(
        states(h.state()),
        kept,
        "tape alone refuses Ctrl+B and Ctrl+F"
    );
    let caps = h.state().active_tab().capabilities(&h.state().config);
    for toggle in toggles {
        let flow = &h.state().active_tab().flow_pane;
        assert!(
            flow.layer_blocked(toggle.layer(), caps).is_some(),
            "{toggle:?}"
        );
    }
    set_view(&mut h, LaneView::Beside);
    assert_eq!(painted(h.state()), [true; 3], "the glyphs return");
    assert_eq!(states(h.state()), kept, "and the look");
    chord(&mut h, egui::Key::B, egui::Modifiers::CTRL);
    assert_ne!(
        on(h.state(), ChartLayer::Bubbles),
        kept[0],
        "and so does the key"
    );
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

/// Where the bars control of the pane at `side` landed last frame.
fn control_of(app: &QuantickApp, ctx: &egui::Context, side: PaneSide) -> egui::Rect {
    let id = crate::pane_header::menu_id(app.active_tab().pane(side).id);
    ctx.data(|data| data.get_temp(id)).expect("the header drew")
}

/// The flow pane's strip comes off its chart, as a time pane's does.
#[test]
fn the_flow_chart_starts_below_its_header() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = context_fixture(&ctx);
    run_frame(&mut app, &ctx);
    let tab = app.active_tab();
    let control = control_of(&app, &ctx, PaneSide::Flow);
    let chart = tab.flow_pane.frame.area.expect("flow chart").egui();
    assert!(
        control.bottom() <= chart.top(),
        "the control at {control:?} sits on the chart at {chart:?}"
    );
    assert_eq!(
        chart.top() - control.center().y,
        quantick_chart::flow_band::SIDE_HEADER_HEIGHT_PX / 2.0,
        "the control centres in its side's header"
    );
}

fn click_side(app: &mut QuantickApp, ctx: &egui::Context, control: HeaderControl) {
    let at = flow_control(app, control).center();
    click_chart(app, ctx, at);
    run_frame(app, ctx);
}

fn flow_fixture(ctx: &egui::Context) -> (QuantickApp, impl Sized + use<>) {
    let (mut app, events, commands) = context_fixture(ctx);
    set_flow_bars(&mut app, BarSpec::Tick(2000));
    app.active_tab_mut().focus = PaneSide::Flow;
    for _ in 0..2 {
        run_frame(&mut app, ctx);
    }
    (app, (events, commands))
}

fn press_key(
    app: &mut QuantickApp,
    ctx: &egui::Context,
    key: egui::Key,
    modifiers: egui::Modifiers,
) {
    let down = |pressed| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    run_frame_with_modifiers(app, ctx, vec![down(true), down(false)], modifiers);
    run_frame(app, ctx);
}

fn drag(app: &mut QuantickApp, ctx: &egui::Context, from: egui::Pos2, to: egui::Pos2) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(from)]);
    run_frame_with_events(app, ctx, vec![button(from, true)]);
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(to)]);
    run_frame_with_events(app, ctx, vec![egui::Event::PointerMoved(to)]);
    run_frame_with_events(app, ctx, vec![button(to, false)]);
    run_frame(app, ctx);
}

/// The toolbar has no LAYERS: a flow pane's band keeps its side switches, and a
/// time pane's capsule docks at its own header's right end. Each side's capsule
/// is `pane_header`'s `each_side_holds_its_own_controls`, placed by
/// `the_flow_pane_wears_its_band_frame_and_side_headers`.
#[test]
fn each_pane_paints_only_the_controls_it_accepts() {
    let ctx = egui::Context::default();
    let (app, _ends) = flow_fixture(&ctx);
    let area = app
        .active_tab()
        .flow_pane
        .frame
        .area
        .expect("flow chart")
        .egui();
    for control in [TRAIL, TAPE] {
        let rect = flow_control(&app, control);
        assert!(
            rect.bottom() <= area.top(),
            "{control:?} sits off the chart"
        );
        assert!(rect.right() < area.center().x, "{control:?} stands left");
    }
    let time = &app.active_tab().pane(PaneSide::Time(0)).frame;
    let only: Vec<_> = time
        .header_controls
        .iter()
        .map(|(control, _)| *control)
        .collect();
    assert_eq!(only, [HeaderControl::Layer(LayerToggle::Footprint)]);
    let (_, footprint) = time.header_controls[0];
    let chart = time.area.expect("time chart").egui();
    let header = chart.top() - crate::time_header::HEIGHT_PX;
    assert!(
        footprint.top() >= header && footprint.bottom() <= chart.top(),
        "the capsule docks in the header: {footprint:?} over {chart:?}"
    );
    let menu = quantick_workspace::canvas::PANE_MENU_BUTTON_PX;
    let gap = chart.right() - footprint.right();
    assert!(gap < 20.0 + menu, "at its right end, left of the ⋯");
}

/// The words stand beside the glyphs while the line has room.
#[test]
fn the_side_switches_wear_their_words_and_lose_them_on_a_narrow_line() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let texts = painted_text(&run_frame(&mut app, &ctx));
    for word in ["Trail", "Tape"] {
        assert!(texts.iter().any(|text| text == word), "{word} in {texts:?}");
    }
    let wide = flow_control(&app, TRAIL).width();
    app.active_tab_mut().set_layout(CanvasLayout::Single);
    for _ in 0..2 {
        run_frame_at(&mut app, &ctx, egui::vec2(240.0, 700.0));
    }
    let bare = flow_control(&app, TRAIL).width();
    assert!(bare < wide, "{bare} at 240, {wide} wide");
    assert_eq!(bare, quantick_chart::pane_header::segment_px(None));
}

/// Each side's plate names it in its header and leaves with its side. How far
/// its data reaches, and on the tape whether more is coming, is the plate's
/// tooltip: nothing of it is printed inside the chart.
#[test]
fn each_side_wears_its_label() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = charted_fixture(&ctx);
    app.active_tab_mut().set_layout(CanvasLayout::Single);
    let clock = |text: &String| text.starts_with("prints to ") || text.starts_with("no prints");
    let has = |app: &mut QuantickApp, head: &str| {
        painted_text(&run_frame(app, &ctx))
            .iter()
            .any(|text| text.starts_with(head))
    };
    run_frame(&mut app, &ctx);
    assert!(has(&mut app, "TRAIL"));
    assert!(has(&mut app, "TAPE"));
    assert!(!painted_text(&run_frame(&mut app, &ctx)).iter().any(clock));
    assert!(!has(&mut app, "bars to "), "the trail's clock is a tooltip");
    let plate = painted_text_rects(&run_frame(&mut app, &ctx), "TAPE")[0];
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::PointerMoved(plate.center())],
    );
    let tip = (0..90)
        .map(|_| painted_text(&run_frame(&mut app, &ctx)))
        .find(|texts| texts.iter().any(clock));
    assert!(
        tip.is_some(),
        "the TAPE plate's tooltip says how far the prints reach"
    );
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::CandlesOnly);
    assert!(has(&mut app, "TRAIL"));
    assert!(!has(&mut app, "TAPE"));
}

/// A side's capsule does not report how awake it is: the scene is the same at
/// rest and with the pointer on it.
#[test]
fn a_capsule_at_rest_answers_and_the_scene_does_not_see_its_tier() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut().focus = PaneSide::Time(0);
    run_frame(&mut app, &ctx);
    let tape = HeaderControl::Layer(LayerToggle::TapeHeatmap);
    let pane_id = app.active_tab().flow_pane.id;
    let id = format!("pane.{pane_id}.header.layer.tape_heatmap");
    let at_rest = scene_control(&observer_scene(&app), &id).clone();
    let at = flow_control(&app, tape).center();
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    run_frame(&mut app, &ctx);
    assert_eq!(scene_control(&observer_scene(&app), &id), &at_rest);
    let before = on(&app, ChartLayer::TapeHeatmap);
    click_chart(&mut app, &ctx, at);
    run_frame(&mut app, &ctx);
    assert_ne!(on(&app, ChartLayer::TapeHeatmap), before);
}

/// A right click looks: it opens what configures the layer and switches nothing.
#[test]
fn a_right_click_opens_a_layers_settings_and_switches_nothing() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let secondary = |at, pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    for (toggle, section) in [
        (LayerToggle::Bubbles, PanelSection::Bubbles),
        (LayerToggle::Heatmap, PanelSection::L2),
        (LayerToggle::LiveStrip, PanelSection::L2),
    ] {
        let symbol = app.active_tab().core.symbol.clone();
        app.runtime
            .tabs
            .with_panel_folds(0)
            .expect("the tab")
            .1
            .set(&symbol, section, false);
        let before = on(&app, toggle.layer());
        let at = control_rect(&app, PaneSide::Flow, HeaderControl::Layer(toggle))
            .unwrap_or_else(|| panic!("{toggle:?} in {:?}", app.active_tab().flow_pane.frame.area))
            .center();
        run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        run_frame_with_events(&mut app, &ctx, vec![secondary(at, true)]);
        run_frame_with_events(&mut app, &ctx, vec![secondary(at, false)]);
        run_frame(&mut app, &ctx);
        assert!(
            app.active_tab().tape().settings_panel.is_open(),
            "{toggle:?}"
        );
        let folds = app.runtime.tabs.panel_folds();
        assert!(folds.section_open(&symbol, section), "{toggle:?} expands");
        assert_eq!(on(&app, toggle.layer()), before, "looking is not enabling");
    }
}

fn set_capabilities(
    app: &mut QuantickApp,
    capabilities: quantick_sources::config::FeedCapabilities,
) {
    quantick_feed::port::test_support::set_capabilities(
        &mut app.active_tab_mut().port,
        capabilities,
    );
}

/// What the data blocks leaves the capsule and the scene; the glyph comes back
/// when the data does. Which data blocks which glyph is `pane_header`'s
/// `what_the_data_blocks_is_left_out`.
#[test]
fn a_glyph_the_data_blocks_is_not_painted_and_returns_with_the_data() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let pane_id = app.active_tab().flow_pane.id;
    let live = app.active_tab().capabilities(&app.config);
    let mut no_book = live;
    no_book.book_capture = false;
    let painted = |app: &QuantickApp, control| control_rect(app, PaneSide::Flow, control).is_some();
    let heatmap = HeaderControl::Layer(LayerToggle::Heatmap);
    let tape_heatmap = HeaderControl::Layer(LayerToggle::TapeHeatmap);

    set_capabilities(&mut app, no_book);
    run_frame(&mut app, &ctx);
    assert!(!painted(&app, heatmap), "book offline blocks L2");
    assert!(!painted(&app, tape_heatmap), "on both sides");
    assert!(painted(&app, HeaderControl::Layer(LayerToggle::Bubbles)));
    let ids = scene_control_ids(&observer_scene(&app));
    assert!(!ids.contains(&format!("pane.{pane_id}.header.layer.heatmap")));

    set_capabilities(&mut app, live);
    run_frame(&mut app, &ctx);
    for control in [heatmap, tape_heatmap] {
        assert!(painted(&app, control), "{control:?} returns with the data");
    }
}

/// A narrow tape's header also spans the price axis, so its capsule stays;
/// `flow_band`'s tests walk the fit's order down to nothing. Narrow is
/// measured rather than assumed: the tape's own lane is thinner than the
/// capsule's slots, so only the axis beside it can carry them.
#[test]
fn a_narrow_tape_keeps_its_capsule() {
    use quantick_chart::flow_band::{SECOND_SIDE_PAD_LEFT_PX, SIDE_PAD_RIGHT_PX};
    use quantick_chart::pane_header::SLOT_GAP_PX;
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    // The tape's capsule at the default share, where all of it fits.
    let frame = &app.active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("a tape beside the candles");
    let slots = frame
        .header_controls
        .iter()
        .filter(|(painted, rect)| {
            matches!(painted, HeaderControl::Layer(_) | HeaderControl::Sample(_))
                && rect.left() > divider
        })
        .fold(egui::Rect::NOTHING, |all, (_, rect)| all.union(*rect))
        .width();
    let room = SECOND_SIDE_PAD_LEFT_PX + 2.0 * SLOT_GAP_PX + slots + SIDE_PAD_RIGHT_PX;
    let gutter = frame.price_gutter.expect("a price axis").width();
    let chart = frame.chart_rect.expect("the pane drew").width();
    assert!(
        room - gutter < slots,
        "the axis must be wide enough to carry what the lane alone cannot"
    );
    // Thinner than the slots, and with the axis beside it past the room.
    let lane = (room - gutter + slots) / 2.0;
    app.active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.live_lane.width_share = lane / chart);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let frame = &app.active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("still beside");
    let axis = frame.price_gutter.expect("a price axis").left;
    assert!(
        axis - divider < slots,
        "the tape alone cannot hold its capsule"
    );
    flow_control(&app, HeaderControl::Layer(LayerToggle::TapeBubbles));
    flow_control(&app, HeaderControl::Layer(LayerToggle::Bubbles));
}

/// A sample shows only while its target is there; the candle sample's slot stays
/// reserved, so the glyphs never shift (`pane_header`'s `a_sample_follows_its_bubbles`).
#[test]
fn a_sample_hides_with_its_target_and_its_slot_stays() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let candle = HeaderControl::Sample(BubbleSample::Candle);
    let tape = HeaderControl::Sample(BubbleSample::Tape);
    let heatmap = HeaderControl::Layer(LayerToggle::Heatmap);
    app.active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.show_aggressions = true);
    run_frame(&mut app, &ctx);
    let glyph = flow_control(&app, heatmap);
    flow_control(&app, candle);
    flow_control(&app, tape);

    app.active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.show_aggressions = false);
    run_frame(&mut app, &ctx);
    assert!(control_rect(&app, PaneSide::Flow, candle).is_none());
    assert_eq!(
        flow_control(&app, heatmap),
        glyph,
        "the slot stays, outlined, so the capsule never shifts"
    );
}

/// The header is painted whichever side is on show, and the side switches are
/// what take the tape's band away and give it back. Which capsule each view
/// keeps is `flow_band`'s `the_view_decides_the_sides`.
#[test]
fn the_header_is_painted_in_all_three_views() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    for (control, view) in [
        (TAPE, LaneView::CandlesOnly),
        (TAPE, LaneView::Beside),
        (TRAIL, LaneView::TapeOnly),
        (TRAIL, LaneView::Beside),
    ] {
        let button = flow_control(&app, control);
        click_chart(&mut app, &ctx, button.center());
        run_frame(&mut app, &ctx);
        assert_eq!(view_of(&app), view);
        assert_eq!(flow_control(&app, control), button, "{view:?}");
        let flow = &app.active_tab().flow_pane;
        let chart = flow.frame.area.expect("flow chart").egui();
        assert!(button.bottom() <= chart.top(), "{view:?}: off the chart");
        let band = flow
            .frame
            .candles_right
            .map(|x| flow.frame.chart_rect.unwrap().egui().right() - x);
        let rail = (view == LaneView::CandlesOnly).then_some(quantick_orderflow::LANE_FOLD_RAIL_PX);
        if rail.is_some() {
            assert_eq!(band, rail, "{view:?}: only the rail's band is left");
        } else {
            assert!(band.is_some_and(|px| px > 100.0), "{view:?}: {band:?}");
        }
    }
}

/// A flow pane with candles to pan and zoom, laid out.
fn charted_fixture(ctx: &egui::Context) -> (QuantickApp, impl Sized) {
    let (mut app, commands) = app_with_history(200);
    app.active_tab_mut().focus = PaneSide::Flow;
    for _ in 0..2 {
        run_frame(&mut app, ctx);
    }
    (app, commands)
}

/// A chart pass can replace the reference that the earlier band observed.
#[test]
fn the_window_projection_reads_the_same_frames_chart_reference() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = charted_fixture(&ctx);
    app.active_tab_mut().flow_pane.frame.clear_hidden();
    run_frame(&mut app, &ctx);
    let pane = &app.active_tab().flow_pane;
    let scope = pane.id;
    let current = pane.flow_header_state().expect("flow header");
    assert!(
        current.window_reference_ms.is_some(),
        "chart restored its reference after hiding"
    );
    let (model, _) = app.surfaces.pane_header.scoped(scope);
    assert_eq!(model.snapshot.as_ref().unwrap().flow, Some(current));
    assert_eq!(
        model.window_label,
        Some(quantick_chart::flow_band::window_label(&current))
    );
}

/// A hovered or resized header raises no widget id clash at any display density.
#[test]
fn the_header_hovers_and_resizes_without_id_diagnostics_at_each_density() {
    fn has_diagnostic(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.job.text.contains("widget ID"),
            egui::Shape::Rect(rect) => rect.stroke.color == egui::Color32::RED,
            egui::Shape::Vec(shapes) => shapes.iter().any(has_diagnostic),
            _ => false,
        }
    }
    for density in [1.0, 1.25, 1.5, 2.0] {
        let ctx = egui::Context::default();
        ctx.options_mut(|options| options.warn_on_id_clash = true);
        ctx.set_zoom_factor(density);
        let (mut app, _ends) = flow_fixture(&ctx);
        run_frame(&mut app, &ctx);
        let controls = app.active_tab().flow_pane.frame.header_controls.clone();
        assert!(!controls.is_empty(), "density {density}");
        for (control, rect) in controls {
            for _ in 0..2 {
                let output = run_frame_with_events(
                    &mut app,
                    &ctx,
                    vec![egui::Event::PointerMoved(rect.center())],
                );
                assert!(
                    !output
                        .shapes
                        .iter()
                        .any(|shape| has_diagnostic(&shape.shape)),
                    "{control:?} at density {density}"
                );
            }
        }
    }
}

/// The scene names every painted control with the capability that does what the
/// hand does, and the same state the glyph reads. Each row is `ui-model`'s
/// `pane_header::tests::the_scene_rows_of_glyphs_samples_window_and_panel`.
#[test]
fn the_scene_names_each_header_control_and_its_call() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    run_frame(&mut app, &ctx);
    let pane_id = app.active_tab().flow_pane.id;
    let scene = observer_scene(&app);
    let id = |control: &str| format!("pane.{pane_id}.header.{control}");
    let view = scene_control(&scene, &id("side.tape"));
    assert_eq!(view["capability_id"], "orderflow.tape.view.set");
    assert_eq!(view["label"], "Tape");
    assert_eq!(view["owner"]["kind"], "tab");
    assert!(
        !scene_control_ids(&scene).contains(&id("layer.heatmap")),
        "a blocked glyph is not there to name"
    );
    assert!(
        !scene_control_ids(&scene).contains(&id("layer.live_strip")),
        "the strip's glyph goes with the trail's capsule"
    );
    let sample = scene_control(&scene, &id("sample.tape"));
    assert!(sample["bounds"]["x_pt"].is_string());
    assert!(
        !scene_control_ids(&scene)
            .iter()
            .any(|id| id.starts_with("toolbar.layers")),
        "the toolbar has no LAYERS"
    );
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::Beside);
    run_frame(&mut app, &ctx);
    let scene = observer_scene(&app);
    let strip = scene_control(&scene, &id("layer.live_strip"));
    assert_eq!(strip["availability"]["available"], true);
}

/// On a narrow pane the switches stay and nothing overlaps; a control the strip
/// clips, even by a pixel, is not listed, at every width a narrowing window walks
/// through. What gives way first is `pane_header`'s and `flow_band`'s narrowing
/// tests.
#[test]
fn a_narrow_header_never_overlaps_or_lists_a_clipped_control() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut().set_layout(CanvasLayout::Single);
    for width in (160..=460).step_by(3) {
        for _ in 0..2 {
            run_frame_at(&mut app, &ctx, egui::vec2(width as f32, 700.0));
        }
        let flow = &app.active_tab().flow_pane;
        let Some(chart) = flow.frame.area.map(|area| area.egui()) else {
            continue;
        };
        for (control, rect) in &flow.frame.header_controls {
            assert!(
                rect.right() <= chart.right(),
                "{control:?} {rect:?} runs past the strip's end {} at {width}",
                chart.right()
            );
        }
    }
    for width in [1_400.0, 420.0, 340.0, 260.0] {
        for _ in 0..2 {
            run_frame_at(&mut app, &ctx, egui::vec2(width, 700.0));
        }
        let controls = app.active_tab().flow_pane.frame.header_controls.clone();
        let indicators = glyph_of(&app, &ctx, PaneSide::Flow);
        for (index, (control, rect)) in controls.iter().enumerate() {
            assert!(
                !rect.shrink(0.5).intersects(indicators),
                "{control:?} {rect:?} overlaps the indicators button at {width}"
            );
            for (other, other_rect) in controls.iter().skip(index + 1) {
                assert!(
                    !rect.shrink(0.5).intersects(*other_rect),
                    "{control:?} {rect:?} overlaps {other:?} {other_rect:?} at {width}"
                );
            }
        }
        assert!(
            controls.iter().any(|(control, _)| *control == TRAIL),
            "the switches stay at {width}"
        );
    }
}

/// Hiding the candles keeps their place, through every door out and back: the
/// frame reads the live edge from a copy and the stored view waits, unclamped.
#[test]
fn a_panned_view_survives_tape_only_and_the_way_back() {
    let mods = egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT);
    // Back into history, and forward into the projection margin a hidden
    // pane's zero-width window would clamp away.
    for pan in [400.0, -120.0] {
        let ctx = egui::Context::default();
        let (mut app, _commands) = charted_fixture(&ctx);
        let pane = &mut app.active_tab_mut().flow_pane;
        pane.core.model.viewport.pan_pixels(pan, pane.slots());
        run_frame(&mut app, &ctx);
        let placed = candle_viewport(&app);
        assert!(!app.active_tab().flow_pane.model.viewport.follows_live());

        press_key(&mut app, &ctx, egui::Key::T, mods);
        assert_eq!(view_of(&app), LaneView::TapeOnly);
        run_frame(&mut app, &ctx);
        let flow = &app.active_tab().flow_pane;
        assert!(flow.shown_viewport().follows_live(), "the frame reads live");
        assert!(!flow.model.viewport.follows_live(), "the view waits");
        assert_eq!(candle_viewport(&app), placed, "pan {pan}: hidden");
        press_key(&mut app, &ctx, egui::Key::T, mods);
        assert_eq!(view_of(&app), LaneView::Beside);
        assert_eq!(candle_viewport(&app), placed, "pan {pan}: the key");

        for _ in 0..2 {
            click_side(&mut app, &ctx, TRAIL);
        }
        assert_eq!(view_of(&app), LaneView::Beside);
        assert_eq!(candle_viewport(&app), placed, "pan {pan}: the switch");
    }
}

/// Close a side of the lane as the divider does.
fn set_fold(app: &mut QuantickApp, fold: LaneFold) {
    app.active_tab_mut().tape_mut().set_lane_fold(fold);
}

/// The tape closed by name is the tape off: its switch unlit and the way back at
/// the default width, Trail the last lit. The candles' mirror is `lane_fold_tests`'
/// `the_last_lit_rule_sees_a_drag_closed_side` and `pane_header`'s
/// `the_last_lit_segment_stays_lit_and_refuses_the_click`.
#[test]
fn a_tape_closed_unlights_its_switch_and_the_switch_brings_it_back() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.show_aggressions = true);
    app.active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.live_lane.width_share = 0.6);
    run_frame(&mut app, &ctx);

    set_fold(&mut app, LaneFold::Tape);
    run_frame(&mut app, &ctx);
    assert_eq!(view_of(&app), LaneView::CandlesOnly);
    flow_control(&app, HeaderControl::Sample(BubbleSample::Candle));
    let tape = HeaderControl::Sample(BubbleSample::Tape);
    assert!(
        control_rect(&app, PaneSide::Flow, tape).is_none(),
        "no tape side"
    );

    click_side(&mut app, &ctx, TRAIL);
    assert_eq!(view_of(&app), LaneView::CandlesOnly, "the last lit refuses");
    click_side(&mut app, &ctx, TAPE);
    assert_eq!(view_of(&app), LaneView::Beside);
    let lane = &app.active_tab().tape().cached_config().live_lane;
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// A rewound or switched source resets the tape through the tab; what the reset
/// forgets is `quantick_ui_model`'s `a_symbol_change_forgets_the_markets_hold_and_the_hands_stand_down`.
#[test]
fn a_tab_market_reset_reaches_the_tapes_hold() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let quiet = quantick_chart::connection_state::ConnectionState {
        link: quantick_chart::connection_state::Link::Quiet,
        ..app.active_tab().core.connection.state()
    };
    app.active_tab_mut().tape_mut().observe_market(quiet);
    assert!(
        app.active_tab()
            .tape()
            .cached_config()
            .live_lane
            .market_held()
    );
    app.active_tab_mut().reset_market_state(false);
    assert!(
        !app.active_tab()
            .tape()
            .cached_config()
            .live_lane
            .market_held()
    );
}

/// A held rail is the hand's way through: a click stands the hold down and brings
/// the tape back at the default width. What a stand-down holds off is
/// `market_fold`'s `a_hand_holds_it_off_until_the_next_entry`.
#[test]
fn a_rail_click_ends_a_hold_at_the_default() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    run_frame(&mut app, &ctx);
    let quiet = quantick_chart::connection_state::ConnectionState {
        link: quantick_chart::connection_state::Link::Quiet,
        ..app.active_tab().core.connection.state()
    };
    let tape = app.active_tab_mut().tape_mut();
    tape.edit_config(|config| config.live_lane.width_share = 0.6);
    tape.observe_market(quiet);
    assert!(tape.cached_config().live_lane.market_held());
    run_frame(&mut app, &ctx);
    let chart = app.active_tab().flow_pane.frame.chart_rect.unwrap().egui();
    click_chart(
        &mut app,
        &ctx,
        egui::pos2(chart.right() - 4.0, chart.center().y),
    );
    let lane = &app.active_tab().tape().cached_config().live_lane;
    assert!(!lane.market_held());
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// An indicator pane shares the candles' time axis, but with the candles hidden
/// a drag or a scroll there has no candles to move: they come back following
/// live, at their zoom, rather than parked in the past.
#[test]
fn an_indicator_pane_gesture_in_tape_only_leaves_the_candles_following_live() {
    let add_a_pane = |app: &mut QuantickApp, ctx: &egui::Context| {
        add_pane_indicator(app, "CVD", vec![1.0; 200]);
        run_frame(app, ctx);
        run_frame(app, ctx);
    };
    // The same gesture beside the candles does move them, or this proves nothing.
    let beside = egui::Context::default();
    let (mut control, _control_ends) = charted_fixture(&beside);
    add_a_pane(&mut control, &beside);
    let body = pane_body(&control, 0);
    let start = egui::pos2(body.center().x, body.bottom() - 8.0);
    drag(
        &mut control,
        &beside,
        start,
        start + egui::vec2(-120.0, 0.0),
    );
    assert!(
        !control.active_tab().flow_pane.model.viewport.follows_live(),
        "the fixture's drag lands on the indicator pane"
    );

    let ctx = egui::Context::default();
    let (mut app, _ends) = charted_fixture(&ctx);
    add_a_pane(&mut app, &ctx);
    assert!(app.active_tab().flow_pane.model.viewport.follows_live());
    let placed = candle_viewport(&app);
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    run_frame(&mut app, &ctx);
    let body = pane_body(&app, 0);
    let start = egui::pos2(body.center().x, body.bottom() - 8.0);
    drag(&mut app, &ctx, start, start + egui::vec2(-120.0, 0.0));
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::PointerMoved(start),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 240.0),
                modifiers: egui::Modifiers::default(),
            },
        ],
    );
    assert_eq!(candle_viewport(&app), placed, "tape only moved nothing");

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::Beside);
    run_frame(&mut app, &ctx);
    assert!(app.active_tab().flow_pane.model.viewport.follows_live());
    assert_eq!(candle_viewport(&app), placed, "and back beside");
}

/// A snapshot describes the view on screen: with panned candles hidden it says
/// following live, and the slots it names are the live edge's, not the place
/// the stored view is waiting at.
#[test]
fn a_snapshot_in_tape_only_names_the_slots_on_screen() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = charted_fixture(&ctx);
    let pane = &mut app.active_tab_mut().flow_pane;
    pane.core.model.viewport.pan_pixels(400.0, pane.slots());
    run_frame(&mut app, &ctx);
    let total = app.active_tab().flow_pane.slots();
    let panned = crate::control::chart::viewport_snapshot(&app.active_tab().flow_pane);
    assert!(panned.visible_end_slot_exclusive.0 < total as u64, "panned");

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    run_frame(&mut app, &ctx);
    let flow = &app.active_tab().flow_pane;
    assert!(!flow.model.viewport.follows_live(), "the stored view waits");
    let snapshot = crate::control::chart::viewport_snapshot(flow);
    assert!(snapshot.follows_live);
    assert_eq!(snapshot.visible_end_slot_exclusive.0, total as u64);
}

fn glyph_of(app: &QuantickApp, ctx: &egui::Context, side: PaneSide) -> egui::Rect {
    let id = crate::pane_header::indicators_id(app.active_tab().pane(side).id);
    ctx.data(|data| data.get_temp(id)).expect("the header drew")
}

/// `ƒx` opens the library on its own pane, and what the library then adds lands
/// on that pane, whichever pane had focus. Panes sharing a layout mirror the
/// addition, so the count is read on the target alone.
#[test]
fn the_indicators_glyph_opens_the_library_on_its_own_pane() {
    for (side, focus) in [
        (PaneSide::Flow, PaneSide::Time(0)),
        (PaneSide::Time(0), PaneSide::Flow),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _events, _commands) = context_fixture(&ctx);
        app.active_tab_mut().focus = focus;
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);
        let before = app.active_tab().pane(side).indicators.all().len();

        let glyph = glyph_of(&app, &ctx, side);
        click_chart(&mut app, &ctx, glyph.center());
        run_frame(&mut app, &ctx);
        run_frame(&mut app, &ctx);

        let pane = app.active_tab().pane(side).id;
        assert_eq!(app.active_tab().focused_side(), side);
        assert_eq!(
            app.surfaces.indicator_picker.model_state.picker.target,
            Some((app.runtime.tabs.active_id(), pane)),
            "the library stays open on the pane that asked"
        );
        app.apply_toolbar_action(crate::toolbar::ToolbarAction::AddNative("native.ema"));
        settle_indicators(&mut app);
        assert_eq!(
            app.active_tab().pane(side).indicators.all().len(),
            before + 1
        );
    }
}

/// However narrow the pane, the glyph is on it, off the bars control, and it
/// answers a click: the trail's header, plate and all, gives the rest up first.
#[test]
fn a_narrow_pane_keeps_its_indicators_glyph_in_reach() {
    let ctx = egui::Context::default();
    let strip = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(90.0, 24.0));
    let header = quantick_chart::pane_header::PaneHeader::of(
        quantick_chart::pane_header::PaneIdentity::OrderFlow,
        BarSpec::Tick(2000).into(),
    );
    let mut selection = crate::state::SpecSelector::default();
    let mut painted = crate::pane_header::PaintedControls::new();
    let mut frame = |events: Vec<egui::Event>| {
        let mut clicked = false;
        let _ = ctx.test_pass(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show_in_root(ctx, |ui| {
                    let side = crate::pane_header::SideHeader {
                        which: quantick_chart::pane_header::CapsuleSide::Candles,
                        salt: 7,
                        pad_left: quantick_chart::flow_band::SIDE_PAD_LEFT_PX,
                        plate: true,
                        clock: &String::new,
                        bars: Some(crate::pane_header::BarsPart {
                            header: &header,
                            selection: &mut selection,
                            inputs: BarInputAvailability::PRINTS,
                            rebuilding: false,
                        }),
                        window: None,
                        capsule: None,
                    };
                    let mut intent = None;
                    clicked = crate::pane_header::draw_side_header(
                        ui,
                        strip,
                        side,
                        &mut painted,
                        &mut intent,
                        &Default::default(),
                    );
                });
            },
        );
        clicked
    };
    frame(Vec::new());
    let glyph: egui::Rect = ctx
        .data(|data| data.get_temp(crate::pane_header::indicators_id(7)))
        .expect("the header drew");
    assert!(strip.contains_rect(glyph), "{glyph:?} left {strip:?}");
    let press = |pressed| egui::Event::PointerButton {
        pos: glyph.center(),
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(vec![egui::Event::PointerMoved(glyph.center())]);
    frame(vec![press(true)]);
    assert!(frame(vec![press(false)]));
}

/// The library is modal, and a click off it must hand the app back. It used to
/// raise the scrim over the window, leaving nothing the pointer could reach.
#[test]
fn a_click_outside_the_library_hands_the_app_back() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = context_fixture(&ctx);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let glyph = glyph_of(&app, &ctx, PaneSide::Flow);
    click_chart(&mut app, &ctx, glyph.center());
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces
            .indicator_picker
            .model_state
            .picker
            .target
            .is_some()
    );

    click_chart(&mut app, &ctx, egui::pos2(30.0, 400.0));
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces
            .indicator_picker
            .model_state
            .picker
            .target
            .is_none()
    );

    let dock = app.surfaces.dock.visible();
    let shortcut = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    press_key(&mut app, &ctx, egui::Key::B, shortcut);
    assert_ne!(
        app.surfaces.dock.visible(),
        dock,
        "dismissal returns keyboard input to chrome"
    );
    press_key(&mut app, &ctx, egui::Key::B, shortcut);
    assert_eq!(app.surfaces.dock.visible(), dock);
    run_frame(&mut app, &ctx);
    let glyph = glyph_of(&app, &ctx, PaneSide::Flow);
    click_chart(&mut app, &ctx, glyph.center());
    run_frame(&mut app, &ctx);
    assert!(
        app.surfaces
            .indicator_picker
            .model_state
            .picker
            .target
            .is_some(),
        "the header answers again once the library is gone"
    );
}

/// The gear opens the panel beside the price axis and the chart pays for it, with
/// the header line untouched; a second click and the × give the width back.
#[test]
fn the_gear_opens_a_panel_the_chart_shrinks_for_and_closes_it() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let wide = app
        .active_tab()
        .flow_pane
        .frame
        .area
        .expect("flow chart")
        .egui();
    let gear = flow_control(&app, GEAR);
    assert_eq!(scene_selected(&app, GEAR), Some(false));

    click_chart(&mut app, &ctx, gear.center());
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(panel_open(&app));
    let narrow = app
        .active_tab()
        .flow_pane
        .frame
        .area
        .expect("flow chart")
        .egui();
    let width = wide.width() - narrow.width();
    assert!(
        (PANEL_MIN_WIDTH_PX..=PANEL_MAX_WIDTH_PX).contains(&width),
        "the chart gave up the panel's width, not {width}"
    );
    assert_eq!(narrow.left(), wide.left());
    assert_eq!(
        narrow.y_range(),
        wide.y_range(),
        "the panel sits below the header"
    );
    assert_eq!(flow_control(&app, GEAR), gear, "the gear stays on its line");
    assert_eq!(scene_selected(&app, GEAR), Some(true));
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        texts.iter().any(|text| text.starts_with("ORDER FLOW · ")),
        "{texts:?}"
    );

    click_chart(&mut app, &ctx, gear.center());
    run_frame(&mut app, &ctx);
    assert!(!panel_open(&app));
    assert_eq!(
        app.active_tab().flow_pane.frame.area,
        Some(crate::scene_painter::pixel_rect(wide))
    );
    assert_eq!(
        scene_selected(&app, section_control(PanelSection::L2)),
        None
    );

    click_chart(&mut app, &ctx, gear.center());
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let close = flow_control(&app, PANEL_CLOSE);
    click_chart(&mut app, &ctx, close.center());
    run_frame(&mut app, &ctx);
    assert!(!panel_open(&app), "the × closes it");
}

/// Ctrl+Shift+O is the gear's left click.
#[test]
fn the_panel_key_opens_and_closes_it() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let keys = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    press_key(&mut app, &ctx, egui::Key::O, keys);
    assert!(panel_open(&app));
    press_key(&mut app, &ctx, egui::Key::O, keys);
    assert!(!panel_open(&app));
}

/// A right click on the gear offers the two sections; its entries ask what a
/// capsule's glyph asks.
#[test]
fn the_gears_right_click_offers_the_two_sections() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let at = flow_control(&app, GEAR).center();
    let secondary = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
    run_frame_with_events(&mut app, &ctx, vec![secondary(true)]);
    run_frame_with_events(&mut app, &ctx, vec![secondary(false)]);
    let texts = painted_text(&run_frame(&mut app, &ctx));
    for section in PanelSection::ALL {
        assert!(
            texts.iter().any(|text| text == section.title()),
            "{texts:?}"
        );
    }
    assert!(!panel_open(&app), "the menu opens nothing by itself");
}

/// The panel's whole state by name, read back in the scene; a click on a header
/// folds the same state.
#[test]
fn the_panel_is_operated_by_name_and_read_back_in_the_scene() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let l2 = section_control(PanelSection::L2);
    let bubbles = section_control(PanelSection::Bubbles);
    let on_l2 = json!({ "section": "l2" });

    let open = settings_call(&mut app, OPEN_CAPABILITY_ID, on_l2.clone()).unwrap();
    assert_eq!(open["open"], true);
    assert_eq!(open["changed"], true);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(scene_selected(&app, GEAR), Some(true));
    assert_eq!(scene_selected(&app, l2), Some(true));
    let repeat = settings_call(&mut app, OPEN_CAPABILITY_ID, on_l2).unwrap();
    assert_eq!(repeat["changed"], false);

    let fold = json!({ "section": "l2", "open": false });
    let folded = settings_call(&mut app, SECTION_CAPABILITY_ID, fold).unwrap();
    assert_eq!(folded["l2_open"], false);
    run_frame(&mut app, &ctx);
    assert_eq!(scene_selected(&app, l2), Some(false));

    run_frame(&mut app, &ctx);
    assert_eq!(
        scene_selected(&app, bubbles),
        Some(true),
        "with L2 folded the next header rises into view"
    );
    let header = flow_control(&app, l2);
    click_chart(&mut app, &ctx, header.left_center() + egui::vec2(20.0, 0.0));
    run_frame(&mut app, &ctx);
    assert_eq!(
        scene_selected(&app, l2),
        Some(true),
        "the click folds the same state"
    );

    let bad = settings_call(
        &mut app,
        OPEN_CAPABILITY_ID,
        json!({ "section": "session" }),
    );
    assert!(bad.is_err(), "only l2 or bubbles");

    let shut = settings_call(&mut app, CLOSE_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(shut["open"], false);
    run_frame(&mut app, &ctx);
    assert_eq!(scene_selected(&app, GEAR), Some(false));
}

/// A fold is the asset's, on every tab showing it, and nothing the next asset
/// reads; whether the panel is open is the tab's.
#[test]
fn a_fold_follows_the_asset_and_open_follows_the_tab() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let symbol = app.active_tab().core.symbol.clone();
    settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    let fold = json!({ "section": "bubbles", "open": false });
    settings_call(&mut app, SECTION_CAPABILITY_ID, fold).unwrap();
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), symbol.clone(), None);
    assert!(!panel_open(&app), "a new tab has its own panel");
    let same = settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(same["bubbles_open"], false, "the same asset reads the same");
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    let other = settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(other["bubbles_open"], true, "another asset is untouched");
}

/// A tab not showing its flow pane has no gear, and a call says so.
#[test]
fn a_tab_without_its_flow_pane_has_no_gear_and_refuses_the_call() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut().canvas.fold(true, true);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(scene_selected(&app, GEAR), None);
    assert!(settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).is_err());
    let keys = egui::Modifiers::CTRL | egui::Modifiers::SHIFT;
    press_key(&mut app, &ctx, egui::Key::O, keys);
    assert!(!panel_open(&app), "nor does the key open what cannot show");
}

/// An old workspace that left the L2 dock tab open opens the panel on L2, on the
/// tab it was active on, and leaves the dock collapsed; saving says so the new way.
#[test]
fn an_old_l2_or_bubbles_dock_tab_restores_to_the_panel() {
    for (old, section) in [
        (ui_state::SavedDockTab::L2, PanelSection::L2),
        (ui_state::SavedDockTab::Bubbles, PanelSection::Bubbles),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _ends) = flow_fixture(&ctx);
        let (mut tabs, mut chrome) = app.workspace_state().capture_arrangement();
        chrome.dock_tab = Some(old);
        let symbol = tabs[0].symbol.clone();
        chrome.orderflow_folds.set(&symbol, section, false);
        tabs[0].orderflow_panel = Default::default();
        app.arrangement_adapter()
            .restore_workspace(ui_state::Workspace::new(true, None, 0, tabs, Some(chrome)));
        assert!(panel_open(&app), "{old:?}");
        assert_eq!(
            app.surfaces.dock.tab(),
            None,
            "{old:?} is no dock tab any more"
        );
        // The scroll to the section is animated; a header out of view is not listed.
        for _ in 0..60 {
            run_frame(&mut app, &ctx);
        }
        assert_eq!(
            scene_selected(&app, section_control(section)),
            Some(true),
            "{old:?} opens expanded on its section"
        );
        let (saved, chrome) = app.workspace_state().capture_arrangement();
        assert_eq!(chrome.dock_tab, None);
        assert!(saved[0].orderflow_panel.is_open(), "written the new way");
    }
}

/// A panel restored from an old workspace, on Bubbles.
fn restored_on_bubbles(
    ctx: &egui::Context,
) -> (QuantickApp, impl Sized, mpsc::Receiver<FeedCommand>) {
    let (mut app, events, commands) = context_fixture(ctx);
    set_flow_bars(&mut app, BarSpec::Tick(2000));
    app.active_tab_mut().focus = PaneSide::Flow;
    for _ in 0..2 {
        run_frame(&mut app, ctx);
    }
    let (mut tabs, mut chrome) = app.workspace_state().capture_arrangement();
    chrome.dock_tab = Some(ui_state::SavedDockTab::Bubbles);
    tabs[0].orderflow_panel = Default::default();
    app.arrangement_adapter()
        .restore_workspace(ui_state::Workspace::new(true, None, 0, tabs, Some(chrome)));
    (app, events, commands)
}

fn run_frame_every(app: &mut QuantickApp, ctx: &egui::Context, dt: f32) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, TEST_WINDOW)),
        predicted_dt: dt,
        ..Default::default()
    };
    let now = frame_instant(ctx);
    let _ = ctx.test_pass(input, |ctx| ctx.root_ui(|ui| app.draw_frame(ui, now)));
}

/// Where the Bubbles header rests once scrolled to the top, under the layout
/// branch's title bar and the panel's title plate.
const LANDED_Y: f32 = 180.0;

fn bubbles_header_y(app: &QuantickApp) -> f32 {
    flow_control(app, section_control(PanelSection::Bubbles)).top()
}

/// Frames are not a duration: at any rate a restored panel ends on top.
#[test]
fn a_restored_section_lands_on_top_at_any_frame_rate() {
    for dt in [1.0 / 60.0, 1.0 / 240.0, 1.0 / 1000.0] {
        let ctx = egui::Context::default();
        let (mut app, _events, _commands) = restored_on_bubbles(&ctx);
        for _ in 0..600 {
            run_frame_every(&mut app, &ctx, dt);
        }
        let y = bubbles_header_y(&app);
        assert!((y - LANDED_Y).abs() < 1.0, "{dt}: {y}");
    }
}

/// On a launch the book's first ladder comes after the landing and adds rows to the
/// L2 body above: the section stays on top.
#[test]
fn a_restored_section_stays_on_top_when_the_book_arrives_above_it() {
    use quantick_orderbook::{BookCoverage, BookLevel, BookSnapshot};
    let ctx = egui::Context::default();
    let (mut app, _events, mut commands) = restored_on_bubbles(&ctx);
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    assert!((bubbles_header_y(&app) - LANDED_Y).abs() < 1.0);
    let mut generation = None;
    while let Ok(command) = commands.try_recv() {
        if let FeedCommand::SetBookCapture {
            enabled: true,
            initial_generation,
            ..
        } = command
        {
            generation = Some(initial_generation);
        }
    }
    let symbol = app.active_tab().core.symbol.clone();
    let view = app.active_tab_mut().tape_mut();
    view.handle_depth_event(DepthEvent::Snapshot {
        symbol,
        generation: generation.expect("capture follows the feed"),
        observed_at_ms: 1_100,
        effective_at_ms: 999,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(5)).unwrap()],
            vec![BookLevel::new(Decimal::from(101), Decimal::from(6)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    });
    view.flush_for_test();
    let mut lowest = LANDED_Y;
    for _ in 0..60 {
        run_frame(&mut app, &ctx);
        lowest = lowest.max(bubbles_header_y(&app));
    }
    assert!(lowest > LANDED_Y + 10.0, "the rows pushed it: {lowest}");
    let y = bubbles_header_y(&app);
    assert!((y - LANDED_Y).abs() < 1.0, "back on top: {y}");
}

/// A hand's wheel ends the landing: it does not fight the trader for the panel.
#[test]
fn a_wheel_over_the_panel_ends_a_landing() {
    let ctx = egui::Context::default();
    let (mut app, _events, _commands) = restored_on_bubbles(&ctx);
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let over = flow_control(&app, section_control(PanelSection::Bubbles)).center();
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(over)]);
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 120.0),
            modifiers: egui::Modifiers::NONE,
        }],
    );
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let y = bubbles_header_y(&app);
    assert!(y > LANDED_Y + 50.0, "the hand's scroll stands: {y}");
}

/// The panel reads back with nothing painted: the call that closes it, and a fold
/// made while it is closed, on a tab whose flow pane is folded away.
#[test]
fn the_settings_scope_reads_the_panel_without_a_paint() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let read = |app: &QuantickApp| {
        let scope = observer_scope("orderflow.settings");
        let capture = crate::control::standard_registry()
            .unwrap()
            .capture(app, &observer_instance(), std::slice::from_ref(&scope))
            .unwrap()
            .into_serialized()
            .unwrap();
        let row = &capture.scopes[&scope].value["tabs"][0];
        (
            row["open"] == true,
            row["l2_open"] == true,
            row["bubbles_open"] == true,
        )
    };
    assert_eq!(read(&app), (false, true, true));
    settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    assert_eq!(read(&app), (true, true, true));
    settings_call(&mut app, CLOSE_CAPABILITY_ID, json!({})).unwrap();
    let fold = json!({ "section": "bubbles", "open": false });
    settings_call(&mut app, SECTION_CAPABILITY_ID, fold).unwrap();
    assert_eq!(read(&app), (false, true, false));
    app.active_tab_mut().canvas.fold(true, true);
    run_frame(&mut app, &ctx);
    assert_eq!(read(&app), (false, true, false), "nothing of it painted");
}

/// A tab whose flow pane is folded has nothing to attach an old file's L2 dock tab
/// to, and the restore asks the tab whether it shows flow. The hidden-dock rule is
/// `quantick_workspace`'s `an_old_dock_tab_that_was_not_showing_opens_no_panel`.
#[test]
fn a_folded_flow_pane_restores_no_panel_from_an_old_dock_tab() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let (mut tabs, mut chrome) = app.workspace_state().capture_arrangement();
    chrome.dock_tab = Some(ui_state::SavedDockTab::L2);
    chrome.dock_visible = true;
    tabs[0].orderflow_panel = Default::default();
    let restore =
        |app: &mut QuantickApp, tabs: &[ui_state::SavedTab], chrome: &ui_state::SavedChrome| {
            let file = ui_state::Workspace::new(true, None, 0, tabs.to_vec(), Some(chrome.clone()));
            app.arrangement_adapter().restore_workspace(file);
        };
    chrome.dock_visible = false;
    restore(&mut app, &tabs, &chrome);
    assert!(!panel_open(&app), "a hidden dock showed no tab");
    chrome.dock_visible = true;
    tabs[0].flow_collapsed = true;
    restore(&mut app, &tabs, &chrome);
    assert!(!panel_open(&app), "a folded flow pane has no panel");

    tabs[0].flow_collapsed = false;
    restore(&mut app, &tabs, &chrome);
    assert!(
        panel_open(&app),
        "on screen, on a tab showing flow, it opens"
    );
}

/// Open and folded survive a save and a restore.
#[test]
fn the_panel_survives_a_save_and_a_restore() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    let fold = |open| json!({ "section": "l2", "open": open });
    settings_call(&mut app, SECTION_CAPABILITY_ID, fold(false)).unwrap();
    let (tabs, chrome) = app.workspace_state().capture_arrangement();
    let symbol = tabs[0].symbol.clone();
    assert!(
        !chrome
            .orderflow_folds
            .section_open(&symbol, PanelSection::L2)
    );

    settings_call(&mut app, CLOSE_CAPABILITY_ID, json!({})).unwrap();
    settings_call(&mut app, SECTION_CAPABILITY_ID, fold(true)).unwrap();
    app.arrangement_adapter()
        .restore_workspace(ui_state::Workspace::new(true, None, 0, tabs, Some(chrome)));
    assert!(panel_open(&app));
    let folds = app.runtime.tabs.panel_folds();
    assert!(!folds.section_open(&symbol, PanelSection::L2));
}

/// A section's state stands at the panel's right, level with the title line's ×,
/// and clear of its own title, for both headers.
#[test]
fn a_sections_state_stands_right_and_never_over_its_title() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    let fold = json!({ "section": "l2", "open": false });
    settings_call(&mut app, SECTION_CAPABILITY_ID, fold).unwrap();
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let close = flow_control(&app, PANEL_CLOSE);
    let output = run_frame(&mut app, &ctx);
    for section in PanelSection::ALL {
        let header = flow_control(&app, section_control(section));
        let words = app.active_tab().tape().panel_section_state(section);
        let state = painted_text_rects(&output, &words)
            .into_iter()
            .find(|rect| rect.y_range().contains(header.center().y))
            .expect("its state is painted on its header's line");
        let title = painted_text_rects(&output, &section.title().to_uppercase())
            .into_iter()
            .find(|rect| header.contains_rect(*rect))
            .expect("its title is painted on its band");
        assert!(state.left() >= title.right(), "{section:?}: {state:?}");
        assert!(
            header.contains_rect(state),
            "{section:?} on its band: {state:?}"
        );
        assert!(
            (close.right() - state.right()).abs() < 20.0,
            "{section:?} stands at the content's right: {state:?}, × at {close:?}"
        );
        assert!(
            (state.center().y - header.center().y).abs() < 2.0,
            "{section:?}"
        );
    }
}

/// Tape alone, nothing is printed over its top: no Buy/Sell key, no `prints to`
/// plate. The plate's words are the TAPE plate's tooltip.
#[test]
fn the_tape_alone_prints_nothing_over_its_top() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = charted_fixture(&ctx);
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    for _ in 0..40 {
        run_frame(&mut app, &ctx);
    }
    let output = run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().flow_pane.frame.flow_legend, None);
    let texts = painted_text(&output);
    assert!(
        !texts
            .iter()
            .any(|text| text.starts_with("prints to ") || text == "Buy"),
        "{texts:?}"
    );
}

/// The panel open, the scene names both sections whether their headers are in view
/// or scrolled out; one out of view has no rectangle and says why, and its call works.
#[test]
fn the_scene_lists_both_sections_while_the_panel_is_open() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let (l2, bubbles) = (
        section_control(PanelSection::L2),
        section_control(PanelSection::Bubbles),
    );
    assert_eq!(
        scene_selected(&app, l2),
        None,
        "a closed panel lists neither"
    );
    settings_call(
        &mut app,
        OPEN_CAPABILITY_ID,
        json!({ "section": "bubbles" }),
    )
    .unwrap();
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let pane_id = app.active_tab().flow_pane.id;
    let scene = observer_scene(&app);
    let read = |control: HeaderControl| {
        scene_control(
            &scene,
            &format!("pane.{pane_id}.header.{}", control.id_in_header()),
        )
        .clone()
    };
    let (above, landed) = (read(l2), read(bubbles));
    assert_eq!(landed["bounds_availability"]["available"], true);
    assert_eq!(above["availability"]["available"], true, "its call works");
    assert_eq!(above["bounds_availability"]["available"], false);
    assert_eq!(
        above["bounds_availability"]["reason"],
        "the_control_is_off_screen_or_its_rectangle_unreportable"
    );
    assert_eq!(above["selected"], true, "open, wherever it has scrolled to");

    let size = egui::vec2(300.0, 700.0);
    for _ in 0..3 {
        run_frame_at(&mut app, &ctx, size);
    }
    for section in [l2, bubbles] {
        assert!(
            scene_selected(&app, section).is_some(),
            "{section:?}: open with no room beside the chart is still named"
        );
    }
}

/// egui's scroll target keeps one item spacing above what it brings to the top.
const LANDED_WITHIN_PX: f32 = 6.0;

/// A section asked for lands its header at the top of the scroll, the last one too,
/// on a panel opening for the first time and on one already open.
#[test]
fn a_section_asked_for_lands_at_the_top_of_the_scroll() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    settings_call(&mut app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let top = flow_control(&app, section_control(PanelSection::L2)).top();
    for section in ["bubbles", "l2", "bubbles"] {
        settings_call(&mut app, OPEN_CAPABILITY_ID, json!({ "section": section })).unwrap();
        for _ in 0..60 {
            run_frame(&mut app, &ctx);
        }
        let section = if section == "l2" {
            PanelSection::L2
        } else {
            PanelSection::Bubbles
        };
        let landed = flow_control(&app, section_control(section)).top();
        assert!(
            (landed - top).abs() < LANDED_WITHIN_PX,
            "{section:?}: {landed}, top {top}"
        );
    }

    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    settings_call(
        &mut app,
        OPEN_CAPABILITY_ID,
        json!({ "section": "bubbles" }),
    )
    .unwrap();
    for _ in 0..30 {
        run_frame(&mut app, &ctx);
    }
    let landed = flow_control(&app, section_control(PanelSection::Bubbles)).top();
    assert!(
        (landed - top).abs() < LANDED_WITHIN_PX,
        "from closed: {landed}, top {top}"
    );
}

/// Each entry of the gear's right-click menu opens the panel on its own section,
/// unfolded, and switches no layer.
#[test]
fn each_gear_menu_entry_opens_its_section() {
    for section in PanelSection::ALL {
        let ctx = egui::Context::default();
        let (mut app, _ends) = flow_fixture(&ctx);
        let fold = json!({ "section": section.id(), "open": false });
        settings_call(&mut app, SECTION_CAPABILITY_ID, fold).unwrap();
        run_frame(&mut app, &ctx);
        let layers = (on(&app, ChartLayer::Bubbles), on(&app, ChartLayer::Heatmap));
        let at = flow_control(&app, GEAR).center();
        let secondary = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::default(),
        };
        run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(at)]);
        run_frame_with_events(&mut app, &ctx, vec![secondary(true)]);
        run_frame_with_events(&mut app, &ctx, vec![secondary(false)]);
        let output = run_frame(&mut app, &ctx);
        let entry = painted_text_center(&output, section.title()).expect("the menu's entry");
        click_chart(&mut app, &ctx, entry);
        for _ in 0..30 {
            run_frame(&mut app, &ctx);
        }
        assert!(panel_open(&app), "{section:?}");
        let symbol = app.active_tab().core.symbol.clone();
        assert!(
            app.runtime
                .tabs
                .panel_folds()
                .section_open(&symbol, section),
            "{section:?} comes unfolded"
        );
        assert_eq!(
            (on(&app, ChartLayer::Bubbles), on(&app, ChartLayer::Heatmap)),
            layers,
            "looking is not enabling"
        );
    }
}

/// Held by the market, the readback names the hold, the scene says why Tape
/// refuses, and both segments and both keys do nothing: the view stands and the
/// hold stands. The rule is `pane_header`'s
/// `a_market_hold_turns_the_tape_segment_and_refuses_both`.
#[test]
fn a_market_hold_refuses_both_segments_and_both_keys() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let quiet = quantick_chart::connection_state::ConnectionState {
        link: quantick_chart::connection_state::Link::Quiet,
        ..app.active_tab().core.connection.state()
    };
    app.active_tab_mut().tape_mut().observe_market(quiet);
    let held = |app: &QuantickApp| {
        app.active_tab()
            .tape()
            .cached_config()
            .live_lane
            .market_held()
    };
    assert!(held(&app));
    run_frame(&mut app, &ctx);
    let read =
        quantick_control_handlers::orderflow::OrderflowEngine::bubbles(&**app.active_tab().tape());
    assert!(read.tape_fold_held_by_market && read.fold_market_closed);
    let open = quantick_control_handlers::wire::tape_fold::TapeFold::Open;
    assert_eq!(read.tape_fold, open, "the stored view stays beside");
    let id = format!("pane.{}.header.side.tape", app.active_tab().flow_pane.id);
    let tape = scene_control(&observer_scene(&app), &id).clone();
    assert_eq!(tape["availability"]["reason"], "market_closed");
    for control in [TAPE, TRAIL] {
        click_side(&mut app, &ctx, control);
        assert_eq!(view_of(&app), LaneView::Beside, "{control:?}");
        assert!(held(&app), "{control:?}");
    }
    let mods = egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT);
    for key in [egui::Key::T, egui::Key::R] {
        press_key(&mut app, &ctx, key, mods);
        assert_eq!(view_of(&app), LaneView::Beside, "{key:?}");
        assert!(held(&app), "{key:?}");
    }
}

/// The numbers of the approved mock, as the trader cut them: the 26 px band holds
/// the view keys 20 tall, the 28 px row under it the capsules, docked 18 tall
/// clear of the band, and the selector; the 3 px frame around the chart is
/// `flow_band`'s `the_pane_carves_band_row_and_chart_inside_the_frame`.
#[test]
fn the_flow_pane_wears_its_band_frame_and_side_headers() {
    use quantick_chart::flow_band::{
        BAND_HEIGHT_PX, DOCKED_SLOT_HEIGHT_PX, SECOND_SIDE_PAD_LEFT_PX, SIDE_HEADER_HEIGHT_PX,
    };
    let ctx = egui::Context::default();
    let (app, _ends) = flow_fixture(&ctx);
    let flow = &app.active_tab().flow_pane;
    let area = flow.frame.area.expect("flow chart").egui();
    let row_top = area.top() - SIDE_HEADER_HEIGHT_PX;
    let band_top = row_top - BAND_HEIGHT_PX;
    for control in [TRAIL, TAPE] {
        let rect = flow_control(&app, control);
        assert!(
            rect.top() >= band_top && rect.bottom() <= row_top,
            "{control:?}"
        );
        assert_eq!(
            rect.height(),
            quantick_chart::pane_header::SEGMENT_HEIGHT_PX
        );
    }
    let bubbles = flow_control(&app, HeaderControl::Layer(LayerToggle::Bubbles));
    assert_eq!(bubbles.height(), DOCKED_SLOT_HEIGHT_PX);
    assert!(
        bubbles.top() - row_top >= 4.0,
        "clear of the band: {bubbles:?}"
    );
    let split = flow.frame.lane_divider_x.expect("the split");
    let selector = flow_control(&app, HeaderControl::TapeWindow);
    assert!(
        selector.left() - split > SECOND_SIDE_PAD_LEFT_PX,
        "{selector:?}"
    );
    for (control, tape) in [
        (HeaderControl::Layer(LayerToggle::Bubbles), false),
        (HeaderControl::Sample(BubbleSample::Candle), false),
        (HeaderControl::Layer(LayerToggle::Heatmap), false),
        (HeaderControl::Layer(LayerToggle::Footprint), false),
        (HeaderControl::Layer(LayerToggle::LiveStrip), false),
        (HeaderControl::TapeWindow, true),
        (HeaderControl::Layer(LayerToggle::TapeBubbles), true),
        (HeaderControl::Sample(BubbleSample::Tape), true),
        (HeaderControl::Layer(LayerToggle::TapeHeatmap), true),
    ] {
        let rect = flow_control(&app, control);
        assert!(
            rect.top() >= row_top && rect.bottom() <= area.top(),
            "{control:?}"
        );
        assert_eq!(rect.left() >= split, tape, "{control:?} on its side");
        let end = if tape { area.right() } else { split };
        assert!(rect.right() <= end - 8.0, "{control:?} inside its end");
    }
    assert_eq!(
        flow.frame.capsules, [None; 2],
        "nothing floats on the chart"
    );
}

/// The headers split where the chart split, in the frame the divider moved.
#[test]
fn the_side_headers_follow_a_dragged_divider() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let flow = &app.active_tab().flow_pane;
    let before = flow.frame.lane_divider_x.expect("the split");
    let y = flow.frame.area.expect("flow chart").egui().center().y;
    drag(
        &mut app,
        &ctx,
        egui::pos2(before, y),
        egui::pos2(before - 40.0, y),
    );
    let moved = app.active_tab().flow_pane.frame.lane_divider_x.unwrap();
    assert!(moved < before, "{moved} from {before}");
    let selector = flow_control(&app, HeaderControl::TapeWindow);
    let footprint = flow_control(&app, HeaderControl::Layer(LayerToggle::Footprint));
    assert!(selector.left() > moved && footprint.right() < moved);
}

/// A view with one side leaves one header, whole, carrying that side's controls;
/// the tape alone is `flow_band`'s `the_headers_split_where_the_chart_does`.
#[test]
fn a_closed_side_leaves_one_header_at_full_width() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    click_side(&mut app, &ctx, TAPE);
    run_frame(&mut app, &ctx);
    assert_eq!(view_of(&app), LaneView::CandlesOnly);
    assert!(control_rect(&app, PaneSide::Flow, HeaderControl::TapeWindow).is_none());
    let footprint = flow_control(&app, HeaderControl::Layer(LayerToggle::Footprint));
    let area = app
        .active_tab()
        .flow_pane
        .frame
        .area
        .expect("flow chart")
        .egui();
    assert!(
        area.right() - footprint.right() < 50.0,
        "at the pane's far end"
    );
}

/// Where the header last drew this pane's bars control and indicators button,
/// cleared first so a rect left from an earlier frame cannot pass for this one.
fn bars_and_indicators(app: &mut QuantickApp, ctx: &egui::Context) -> [Option<egui::Rect>; 2] {
    let id = app.active_tab().flow_pane.id;
    let ids = [
        crate::pane_header::menu_id(id),
        crate::pane_header::indicators_id(id),
    ];
    ctx.data_mut(|data| ids.map(|id| data.remove::<egui::Rect>(id)));
    run_frame(app, ctx);
    ctx.data(|data| ids.map(|id| data.get_temp(id)))
}

/// The bars and the `ƒx` are the trail's: the tape alone shows neither, and keeps
/// its plate, its window selector and its capsule. Back beside, the trail has them.
#[test]
fn a_tape_alone_shows_no_bars_and_no_indicators_button() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    assert_eq!(bars_and_indicators(&mut app, &ctx), [None, None]);
    let selector = flow_control(&app, HeaderControl::TapeWindow);
    let bubbles = flow_control(&app, HeaderControl::Layer(LayerToggle::TapeBubbles));
    assert!(
        selector.right() <= bubbles.left(),
        "{selector:?} {bubbles:?}"
    );
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(texts.iter().any(|text| text == "TAPE"), "{texts:?}");

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::Beside);
    let [bars, indicators] = bars_and_indicators(&mut app, &ctx);
    let (bars, indicators) = (bars.expect("the bars"), indicators.expect("the ƒx"));
    let split = app.active_tab().flow_pane.frame.lane_divider_x.unwrap();
    assert!(bars.right() <= indicators.left() && indicators.right() < split);
}

/// The flow pane's time axis and its bottom padding stand on the frame's tone, the
/// chart's dark ending at the plot's bottom edge, square across the price gutter's
/// corner; a context pane keeps its axis on the chart's own background.
#[test]
fn the_flow_time_axis_stands_on_the_frame_tone() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let output = run_frame(&mut app, &ctx);
    fn rects(shape: &egui::Shape, found: &mut Vec<(egui::Rect, egui::Color32)>) {
        match shape {
            egui::Shape::Rect(rect) => found.push((rect.rect, rect.fill)),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| rects(shape, found)),
            _ => {}
        }
    }
    let mut painted = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|clipped| rects(&clipped.shape, &mut painted));
    let axis_of = |side| {
        let frame = &app.active_tab().pane(side).frame;
        let (area, strip) = (
            frame.area.expect("drawn").egui(),
            frame.time_strip.expect("an axis").egui(),
        );
        (area, area.with_min_y(strip.top()))
    };
    let (area, axis) = axis_of(PaneSide::Flow);
    assert!(
        axis.height() > 0.0 && axis.bottom() == area.bottom(),
        "{axis:?} in {area:?}"
    );
    let at = |rect: egui::Rect, fill| painted.iter().position(|seen| *seen == (rect, fill));
    let canvas = at(area, crate::theme::CANVAS).expect("the chart's dark goes down first");
    let tone = at(axis, crate::theme::FLOW_SURFACE).expect("then the frame's tone below the plot");
    assert!(canvas < tone, "the tone lies over the dark, not under it");
    let (_, context_axis) = axis_of(PaneSide::Time(0));
    assert_eq!(
        at(context_axis, crate::theme::FLOW_SURFACE),
        None,
        "context panes keep theirs"
    );
}

/// The docked capsules, on the flow pane's sides and on a time pane alike, stand
/// bare: no case encloses their icons, and neighbouring icons keep clear air
/// between them. The band's keys wear no body either (below).
#[test]
fn the_headers_paint_no_wrapper_behind_their_icons() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let output = run_frame(&mut app, &ctx);
    fn rects(shape: &egui::Shape, found: &mut Vec<egui::epaint::RectShape>) {
        match shape {
            egui::Shape::Rect(rect) => found.push(rect.clone()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| rects(shape, found)),
            _ => {}
        }
    }
    let mut painted = Vec::new();
    output
        .shapes
        .iter()
        .for_each(|clipped| rects(&clipped.shape, &mut painted));
    let trail = [
        LayerToggle::Bubbles,
        LayerToggle::Heatmap,
        LayerToggle::Footprint,
        LayerToggle::LiveStrip,
    ];
    let tape = [LayerToggle::TapeBubbles, LayerToggle::TapeHeatmap];
    let capsules: [(PaneSide, &[LayerToggle]); 3] = [
        (PaneSide::Flow, &trail),
        (PaneSide::Flow, &tape),
        (PaneSide::Time(0), &[LayerToggle::Footprint]),
    ];
    for (side, toggles) in capsules {
        let mut icons: Vec<_> = toggles
            .iter()
            .filter_map(|toggle| control_rect(&app, side, HeaderControl::Layer(*toggle)))
            .collect();
        assert_eq!(icons.len(), toggles.len(), "{side:?} docks {toggles:?}");
        icons.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let all = icons
            .iter()
            .fold(egui::Rect::NOTHING, |all, icon| all.union(*icon));
        // A row or band fill is taller than a docked capsule; a case is not.
        let case = painted.iter().find(|shape| {
            shape.rect.height() <= quantick_chart::flow_band::DOCKED_CAPSULE_HEIGHT_PX + 1.0
                && shape.rect.contains_rect(all)
        });
        assert!(
            case.is_none(),
            "{side:?}: a case around the icons: {case:?}"
        );
        for pair in icons.windows(2) {
            assert!(
                pair[1].left() - pair[0].right() >= 6.0,
                "{side:?}: {pair:?}"
            );
        }
    }
}

/// The band's keys wear no body: a dot lit and glowing for a shown side, grey for
/// the other, red while the market holds the tape. The gear is bare until its
/// panel opens, then sinks into a well.
#[test]
fn the_band_keys_wear_a_dot_and_no_body() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    // No pointer on the band, for a whole frame: a hovered key is brighter.
    let looks = |app: &mut QuantickApp| {
        run_frame_with_events(app, &ctx, vec![egui::Event::PointerGone]);
        let shapes = flat_shapes(&run_frame(app, &ctx));
        [TRAIL, TAPE, GEAR].map(|control| key_look(&shapes, flow_control(app, control)))
    };
    let palette = crate::theme::get(&ctx);
    let lit = KeyLook {
        dot: Some(palette.flow_key_lit_dot()),
        glow: true,
        body: None,
    };
    let unlit = KeyLook {
        dot: Some(palette.flow_key_unlit_dot()),
        glow: false,
        body: None,
    };
    let bare = KeyLook {
        dot: None,
        glow: false,
        body: None,
    };
    assert_eq!(
        looks(&mut app),
        [lit, lit, bare],
        "both sides, the panel shut"
    );
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::CandlesOnly);
    assert_eq!(looks(&mut app), [lit, unlit, bare], "the tape put away");
    let gear = flow_control(&app, GEAR).center();
    click_chart(&mut app, &ctx, gear);
    run_frame(&mut app, &ctx);
    assert!(panel_open(&app));
    let well = KeyLook {
        body: Some(palette.flow_key_down()),
        ..bare
    };
    assert_eq!(
        looks(&mut app),
        [lit, unlit, well],
        "the open panel sinks the gear"
    );

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::Beside);
    let quiet = quantick_chart::connection_state::ConnectionState {
        link: quantick_chart::connection_state::Link::Quiet,
        ..app.active_tab().core.connection.state()
    };
    app.active_tab_mut().tape_mut().observe_market(quiet);
    let [_, tape, _] = looks(&mut app);
    assert_eq!(
        tape,
        KeyLook {
            dot: Some(crate::theme::WARN),
            ..unlit
        },
        "held by the market"
    );
}

/// With no body to light or sink, a key still answers the hand: a lit key's dot
/// glows brighter under the pointer, and a held key dims its dot and word.
#[test]
fn a_bodiless_key_answers_hover_and_press() {
    use crate::pane_header::{DOT_GLOW_HOVERED, KEY_PRESSED_OPACITY};
    use quantick_chart::pane_header::{KEY_DOT_PX, key_dot_inset};
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerGone]);
    run_frame(&mut app, &ctx);
    let key = flow_control(&app, TRAIL);
    let center = key.left_center() + egui::vec2(key_dot_inset(true), 0.0);
    // The fills of the circles round the dot, widest first, and the dot's own.
    let circles = |output: &egui::FullOutput| {
        let mut found: Vec<_> = flat_shapes(output)
            .into_iter()
            .filter_map(|shape| match shape {
                egui::Shape::Circle(circle) if circle.center == center => {
                    Some((circle.radius, circle.fill))
                }
                _ => None,
            })
            .collect();
        found.sort_by(|a, b| b.0.total_cmp(&a.0));
        found
    };
    let palette = crate::theme::get(&ctx);
    let lit = palette.flow_key_lit_dot();
    let rest = circles(&run_frame(&mut app, &ctx));
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerMoved(center)]);
    let hovered = circles(&run_frame(&mut app, &ctx));
    let glow = DOT_GLOW_HOVERED
        .map(|(past, strength)| (KEY_DOT_PX / 2.0 + past, lit.gamma_multiply(strength)));
    assert_eq!(hovered[..2], glow, "a brighter glow under the pointer");
    assert_ne!(hovered[..2], rest[..2]);
    assert_eq!(hovered[2], (KEY_DOT_PX / 2.0, lit));
    run_frame_with_events(
        &mut app,
        &ctx,
        vec![
            egui::Event::PointerMoved(center),
            egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    let pressed = circles(&run_frame(&mut app, &ctx));
    let dimmed = lit.gamma_multiply(KEY_PRESSED_OPACITY);
    assert_eq!(
        pressed.last(),
        Some(&(KEY_DOT_PX / 2.0, dimmed)),
        "held down"
    );
}

/// The band reads left to right: the mark, its rule, Trail, Tape; the gear ends
/// it on the right. Dark keeps its slate band, Light turns graphite, each with its
/// own ink and closing rule.
#[test]
fn the_band_reads_mark_rule_keys_and_gear_in_both_themes() {
    let rgb = egui::Color32::from_rgb;
    for (source, band, ink, rule) in [
        (
            quantick_appearance::DARK,
            rgb(0x1E, 0x24, 0x33),
            rgb(0xE8, 0xEC, 0xF2),
            rgb(0x2E, 0x36, 0x48),
        ),
        (
            quantick_appearance::LIGHT,
            rgb(0x4A, 0x50, 0x59),
            rgb(0xF2, 0xF4, 0xF7),
            rgb(0x3A, 0x3F, 0x45),
        ),
    ] {
        let ctx = egui::Context::default();
        let (mut app, _ends) = flow_fixture(&ctx);
        app.runtime
            .appearance
            .apply_candidate(source, false)
            .unwrap();
        run_frame(&mut app, &ctx);
        let output = run_frame(&mut app, &ctx);
        let shapes = flat_shapes(&output);
        let mark = painted_text_rects(&output, "ORDER FLOW")[0];
        let [trail, tape, gear] = [TRAIL, TAPE, GEAR].map(|control| flow_control(&app, control));
        assert!(
            mark.right() < trail.left() && trail.right() < tape.left(),
            "{mark:?} {trail:?} {tape:?}"
        );
        assert!(tape.right() < gear.left(), "{tape:?} {gear:?}");
        let fill = shapes.iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(seen)
                if seen.fill == band && seen.rect.contains_rect(trail.union(gear)))
        });
        assert!(fill, "the band's fill");
        let lines = |colour: egui::Color32| {
            shapes
                .iter()
                .filter_map(move |shape| match shape {
                    egui::Shape::LineSegment { points, stroke } if stroke.color == colour => {
                        Some(*points)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let separator = lines(ink.gamma_multiply(0.35));
        assert!(
            separator
                .iter()
                .any(|[from, to]| from.x == to.x && from.x > mark.right() && from.x < trail.left()),
            "the rule between the mark and the keys: {separator:?}"
        );
        assert!(
            lines(rule)
                .iter()
                .any(|[from, to]| from.y == to.y && from.y > gear.bottom()),
            "the band's closing rule"
        );
        let mark_ink = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "ORDER FLOW" => {
                Some(text.galley.job.sections[0].format.color)
            }
            _ => None,
        });
        assert_eq!(mark_ink, Some(ink), "the mark's ink");
    }
}

/// A key's tooltip: its name and shortcut on the first line, then what its side
/// shows, then why it refuses; the same words the scene carries. Each side's
/// words are `pane_header`'s `each_side_describes_what_it_shows`.
#[test]
fn a_key_tooltip_names_the_key_and_says_what_its_side_shows() {
    use quantick_chart::pane_header::TRAIL_DESCRIPTION;
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let tip = |app: &mut QuantickApp, control: HeaderControl, description: &str| {
        let at = flow_control(app, control).center();
        run_frame_with_events(app, &ctx, vec![egui::Event::PointerMoved(at)]);
        (0..90)
            .map(|_| painted_text(&run_frame(app, &ctx)))
            .find(|texts| texts.iter().any(|text| text == description))
            .unwrap_or_else(|| panic!("{control:?} shows its tooltip"))
    };
    let shortcut = |side| ctx.format_shortcut(&crate::chart_layers::shortcuts::side_shortcut(side));
    let texts = tip(&mut app, TRAIL, TRAIL_DESCRIPTION);
    for wanted in ["Trail".to_owned(), shortcut(LaneSide::Trail)] {
        assert!(texts.contains(&wanted), "{wanted} in {texts:?}");
    }
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::CandlesOnly);
    run_frame_with_events(&mut app, &ctx, vec![egui::Event::PointerGone]);
    for _ in 0..3 {
        run_frame(&mut app, &ctx);
    }
    let texts = tip(&mut app, TRAIL, TRAIL_DESCRIPTION);
    assert!(
        texts
            .iter()
            .any(|text| text == "the last side showing stays"),
        "the refusal follows: {texts:?}"
    );
}

/// A script reaches what the click reaches: beside the tape each pane's row names
/// its bars and indicators calls; the tape alone lists neither, while a context
/// pane keeps both. The rule is `control-handlers`' `scene_tests`
/// `a_flow_pane_whose_view_carries_no_bars_lists_no_header_line`.
#[test]
fn the_scene_lists_the_bars_and_indicators_only_with_the_trail() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let listed = |app: &QuantickApp, pane: u64| {
        let ids = scene_control_ids(&observer_scene(app));
        ["bars", "indicators"].map(|what| ids.contains(&format!("pane_header.{pane}.{what}")))
    };
    let flow = app.active_tab().flow_pane.id;
    let context = app.active_tab().pane(PaneSide::Time(0)).id;
    let scene = observer_scene(&app);
    for pane in [flow, context] {
        for (what, capability) in [
            ("bars", "layout.pane.set_bar_spec"),
            ("indicators", "indicator.picker.set"),
        ] {
            let control = scene_control(&scene, &format!("pane_header.{pane}.{what}"));
            assert_eq!(control["capability_id"], capability);
        }
    }

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    run_frame(&mut app, &ctx);
    assert_eq!(listed(&app, flow), [false, false], "not listed");
    assert_eq!(
        listed(&app, context),
        [true, true],
        "a context pane keeps its own"
    );
}

/// The live strip is the trail's. Beside the tape it stands on the candles' side
/// of the divider and the candles pay for it: the tape keeps its width, the
/// headers still split at the divider, and the candles end where the strip
/// starts. The trail alone keeps it against the price gutter; the
/// tape alone has none, its switch filed for the trail's return.
#[test]
fn the_live_strip_stands_on_the_trail() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let width = crate::live_strip::LIVE_STRIP_WIDTH_PX;
    let shown = |app: &mut QuantickApp, on: bool| {
        let flow = &mut app.active_tab_mut().flow_pane;
        flow.set_layer_visible(ChartLayer::LiveStrip, on, &mut Default::default());
        run_frame(app, &ctx);
        run_frame(app, &ctx);
        let frame = &app.active_tab().flow_pane.frame;
        let chart = frame.chart_rect.expect("flow chart").egui();
        (chart, frame.lane_divider_x, frame.candles_right)
    };
    assert_eq!(view_of(&app), LaneView::Beside);
    let (chart, divider, candles) = shown(&mut app, false);
    let divider = divider.expect("a divider beside the tape");
    assert_eq!(
        candles,
        Some(divider),
        "no strip, the candles run to the tape"
    );
    let (on_chart, on_divider, on_candles) = shown(&mut app, true);
    assert_eq!(on_chart, chart, "the gutter keeps no strip beside the tape");
    assert_eq!(on_divider, Some(divider), "the tape keeps its width");
    assert_eq!(on_candles, Some(divider - width), "the candles pay for it");
    let glyph = flow_control(&app, HeaderControl::Layer(LayerToggle::LiveStrip));
    assert!(
        glyph.right() > divider - width && glyph.right() < divider,
        "the trail's header runs over the strip to the divider: {glyph:?}"
    );
    assert!(flow_control(&app, HeaderControl::TapeWindow).left() > divider);

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::CandlesOnly);
    let (chart, _, _) = shown(&mut app, true);
    let gutter = app
        .active_tab()
        .flow_pane
        .frame
        .price_gutter
        .expect("gutter")
        .egui();
    assert_eq!(chart.right(), gutter.left() - width, "against the gutter");

    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::TapeOnly);
    let (chart, _, _) = shown(&mut app, true);
    let caps = app.active_tab().capabilities(&app.config);
    assert_eq!(app.active_tab().flow_pane.live_strip_width(caps), 0.0);
    assert_eq!(chart.right(), gutter.left(), "no column on the tape alone");
    assert!(on(&app, ChartLayer::LiveStrip), "the switch is kept");
}

/// The window list open, the view drops the tape: the list closes with its
/// selector, so no popup stays open behind a control no one can see.
#[test]
fn the_window_list_closes_when_its_selector_goes() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let selector = flow_control(&app, HeaderControl::TapeWindow);
    click_chart(&mut app, &ctx, selector.center());
    run_frame(&mut app, &ctx);
    assert!(egui::Popup::is_any_open(&ctx), "the list opened");
    app.active_tab_mut()
        .tape_mut()
        .set_lane_view(LaneView::CandlesOnly);
    run_frame(&mut app, &ctx);
    assert!(!egui::Popup::is_any_open(&ctx));
}

/// The list open, the flow pane collapses, then another tab takes the canvas: the
/// selector is not drawn either way, so its list closes wherever that was decided.
#[test]
fn the_window_list_closes_when_its_pane_or_its_tab_goes() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let open = |app: &mut QuantickApp| {
        run_frame(app, &ctx);
        let selector = flow_control(app, HeaderControl::TapeWindow);
        click_chart(app, &ctx, selector.center());
        run_frame(app, &ctx);
        assert!(egui::Popup::is_any_open(&ctx), "the list opened");
    };
    open(&mut app);
    assert!(app.active_tab_mut().canvas.fold(true, true));
    run_frame(&mut app, &ctx);
    assert!(!egui::Popup::is_any_open(&ctx), "collapsed");
    app.active_tab_mut().canvas.fold(true, false);
    open(&mut app);
    let first = app.runtime.tabs.active_index();
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    app.runtime.tabs.select(app.runtime.tabs.len() - 1);
    assert_ne!(app.runtime.tabs.active_index(), first);
    run_frame(&mut app, &ctx);
    assert!(!egui::Popup::is_any_open(&ctx), "another tab");
}

/// Once two panes share the canvas the focused one, flow or time, wears a
/// focus frame and no other pane does; a lone pane is focused by definition
/// and wears none.
#[test]
fn only_the_focused_pane_of_a_split_wears_the_focus_frame() {
    let ctx = egui::Context::default();
    let (mut app, _ends) = flow_fixture(&ctx);
    let border = crate::theme::get(&ctx).widget_active_border();
    let framed = |output: &egui::FullOutput, pane: egui::Rect| {
        output
            .shapes
            .iter()
            .filter(|clipped| match &clipped.shape {
                egui::Shape::Rect(shape) => {
                    shape.stroke.color == border
                        && shape.stroke.width >= 2.0
                        && shape.rect.contains(pane.center())
                }
                _ => false,
            })
            .count()
    };
    let area = |app: &QuantickApp, side: PaneSide| {
        app.active_tab()
            .pane(side)
            .frame
            .chart_area
            .expect("a drawn pane")
            .egui()
    };
    for focused in [PaneSide::Flow, PaneSide::Time(0)] {
        app.active_tab_mut().focus = focused;
        let output = run_frame(&mut app, &ctx);
        for side in [PaneSide::Flow, PaneSide::Time(0)] {
            assert_eq!(
                framed(&output, area(&app, side)),
                usize::from(side == focused),
                "focus on {focused:?}: the frame around {side:?}"
            );
        }
    }
    app.active_tab_mut().set_layout(CanvasLayout::Single);
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    assert_eq!(
        framed(&output, area(&app, PaneSide::Flow)),
        0,
        "a lone pane wears no frame"
    );
}

#[path = "flow_lights_tests.rs"]
mod flow_lights_tests;
