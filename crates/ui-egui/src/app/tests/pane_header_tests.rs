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
use quantick_control_handlers::orderflow_settings::{
    CLOSE_CAPABILITY_ID, OPEN_CAPABILITY_ID, SECTION_CAPABILITY_ID,
};
use quantick_control_handlers::wire::bubble_scale::BubbleScaleTarget;
use quantick_engine::bar_selection::{BarInputAvailability, SelectionCommand};
use quantick_orderflow::{LaneSide, LaneView};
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
    app.control_action(capability, 1, crate::control::ActionOrigin::Human, input)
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

/// The side switches carry the header through every view: each click lands, the
/// switch stays where it was and the header stays off the chart, the tape's
/// band going down to the rail and back. A tape closed by name brings its
/// switch back at the default width. Which view each click asks for is
/// `ui-model`'s `the_side_switches_set_the_view_and_the_last_lit_stays`.
#[test]
fn the_side_switches_carry_the_header_through_every_view() {
    let (mut h, _ends) = flow_harness();
    for (control, view) in [
        (TAPE, LaneView::CandlesOnly),
        (TAPE, LaneView::Beside),
        (TRAIL, LaneView::TapeOnly),
        (TRAIL, LaneView::Beside),
    ] {
        let button = flow_control(h.state(), control);
        click(&mut h, button.center());
        assert_eq!(view_of(h.state()), view);
        assert_eq!(flow_control(h.state(), control), button, "{view:?}");
        let frame = &h.state().active_tab().flow_pane.frame;
        let chart = frame.area.expect("flow chart").egui();
        assert!(button.bottom() <= chart.top(), "{view:?}: off the chart");
        let band = (frame.candles_right).map(|x| frame.chart_rect.unwrap().egui().right() - x);
        if view == LaneView::CandlesOnly {
            assert_eq!(
                band,
                Some(quantick_orderflow::LANE_FOLD_RAIL_PX),
                "only the rail"
            );
        } else {
            assert!(band.is_some_and(|px| px > 100.0), "{view:?}: {band:?}");
        }
    }

    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = 0.6);
    (h.state_mut().active_tab_mut().tape_mut()).set_lane_fold(quantick_orderflow::LaneFold::Tape);
    h.step();
    assert_eq!(view_of(h.state()), LaneView::CandlesOnly);
    click_flow(&mut h, TAPE);
    assert_eq!(view_of(h.state()), LaneView::Beside);
    let lane = &h.state().active_tab().tape().cached_config().live_lane;
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// A narrowing window walks the flow header through every width: no control
/// runs past the strip's end, none overlaps another or the `ƒx`, the side
/// switches stay and lose their words, and the `ƒx` still opens the library.
/// What gives way first is `chart::pane_header`'s
/// `a_narrowing_strip_gives_things_up_in_order`.
#[test]
fn a_narrow_flow_header_neither_overlaps_nor_clips_and_keeps_its_fx() {
    let (mut h, _ends) = flow_harness();
    let texts = painted_text(&frame(&mut h));
    for word in ["Trail", "Tape"] {
        assert!(texts.iter().any(|text| text == word), "{word} in {texts:?}");
    }
    let wide = flow_control(h.state(), TRAIL).width();
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::Single);
    for width in (160..=460).step_by(3) {
        h.set_size(egui::vec2(width as f32, 700.0));
        h.run_steps(2);
        let frame = &h.state().active_tab().flow_pane.frame;
        let Some(chart) = frame.area.map(|area| area.egui()) else {
            continue;
        };
        for (control, rect) in &frame.header_controls {
            assert!(
                rect.right() <= chart.right(),
                "{control:?} {rect:?} at {width}"
            );
        }
    }
    for width in [1_400.0, 420.0, 340.0, 260.0] {
        h.set_size(egui::vec2(width, 700.0));
        h.run_steps(2);
        let controls = h
            .state()
            .active_tab()
            .flow_pane
            .frame
            .header_controls
            .clone();
        let fx = fx_of(&h, PaneSide::Flow);
        for (index, (control, rect)) in controls.iter().enumerate() {
            assert!(
                !rect.shrink(0.5).intersects(fx),
                "{control:?} on the ƒx at {width}"
            );
            for (other, other_rect) in controls.iter().skip(index + 1) {
                let overlap = rect.shrink(0.5).intersects(*other_rect);
                assert!(!overlap, "{control:?} on {other:?} at {width}");
            }
        }
        let switches = controls.iter().any(|(control, _)| *control == TRAIL);
        assert!(switches, "the switches stay at {width}");
    }
    h.set_size(egui::vec2(240.0, 700.0));
    h.run_steps(2);
    let bare = flow_control(h.state(), TRAIL).width();
    assert!(bare < wide, "{bare} at 240, {wide} wide");
    assert_eq!(bare, quantick_chart::pane_header::segment_px(None));
    let fx = fx_of(&h, PaneSide::Flow);
    let pane = chart_area(h.state(), PaneSide::Flow).x_range();
    let within = pane.contains(fx.left()) && pane.contains(fx.right());
    assert!(within, "the ƒx stays over its pane: {fx:?} in {pane:?}");
    click(&mut h, fx.center());
    h.step();
    let picker = &h.state().surfaces.indicator_picker.model_state.picker;
    assert!(picker.target.is_some(), "the narrow ƒx still answers");
}

/// A narrow tape's header also spans the price axis, so its glyphs stay where
/// the tape's lane alone is thinner than they are. Narrow is measured rather
/// than assumed; `flow_band`'s tests walk the fit's order down to nothing.
#[test]
fn a_narrow_tapes_header_spans_the_price_axis() {
    use quantick_chart::flow_band::{SECOND_SIDE_PAD_LEFT_PX, SIDE_PAD_RIGHT_PX};
    use quantick_chart::pane_header::SLOT_GAP_PX;
    let (mut h, _ends) = flow_harness();
    let frame = &h.state().active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("a tape beside the candles");
    let slots = (frame.header_controls.iter())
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
        "the axis carries what the lane cannot"
    );
    let lane = (room - gutter + slots) / 2.0;
    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = lane / chart);
    h.run_steps(2);
    let frame = &h.state().active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("still beside");
    let axis = frame.price_gutter.expect("a price axis").left;
    assert!(
        axis - divider < slots,
        "the tape alone cannot hold its glyphs"
    );
    flow_control(h.state(), layer(LayerToggle::TapeBubbles));
    flow_control(h.state(), layer(LayerToggle::Bubbles));
}

/// The approved grid: the 26 px band holds the view keys, the row under it the
/// glyphs docked clear of the band and the window selector on the tape's side,
/// the bars control centred in it, the chart below; a time pane's capsule docks
/// in its own header, clear of the `⋯`. The headers split where a dragged
/// divider left the chart. The frame inside is `flow_band`'s
/// `the_pane_carves_band_row_and_chart_inside_the_frame`.
#[test]
fn the_headers_sit_on_the_band_grid_and_follow_the_divider() {
    use quantick_chart::flow_band::{
        BAND_HEIGHT_PX, DOCKED_SLOT_HEIGHT_PX, SECOND_SIDE_PAD_LEFT_PX, SIDE_HEADER_HEIGHT_PX,
    };
    let (mut h, _ends) = flow_harness();
    let app = h.state();
    let flow = &app.active_tab().flow_pane;
    let area = chart_area(app, PaneSide::Flow);
    let row_top = area.top() - SIDE_HEADER_HEIGHT_PX;
    for control in [TRAIL, TAPE] {
        let rect = flow_control(app, control);
        let in_band = rect.top() >= row_top - BAND_HEIGHT_PX && rect.bottom() <= row_top;
        assert!(in_band, "{control:?}");
        assert!(rect.right() < area.center().x, "{control:?} stands left");
        assert_eq!(
            rect.height(),
            quantick_chart::pane_header::SEGMENT_HEIGHT_PX
        );
    }
    let bars = bars_of(&h, PaneSide::Flow);
    assert_eq!(area.top() - bars.center().y, SIDE_HEADER_HEIGHT_PX / 2.0);
    assert!(
        bars.bottom() <= area.top(),
        "the chart starts below the header"
    );
    let bubbles = flow_control(app, layer(LayerToggle::Bubbles));
    assert_eq!(bubbles.height(), DOCKED_SLOT_HEIGHT_PX);
    assert!(
        bubbles.top() - row_top >= 4.0,
        "clear of the band: {bubbles:?}"
    );
    let split = flow.frame.lane_divider_x.expect("the split");
    let selector = flow_control(app, HeaderControl::TapeWindow);
    assert!(
        selector.left() - split > SECOND_SIDE_PAD_LEFT_PX,
        "{selector:?}"
    );
    for (control, tape) in [
        (layer(LayerToggle::Bubbles), false),
        (HeaderControl::Sample(BubbleSample::Candle), false),
        (layer(LayerToggle::Heatmap), false),
        (layer(LayerToggle::Footprint), false),
        (layer(LayerToggle::LiveStrip), false),
        (HeaderControl::TapeWindow, true),
        (layer(LayerToggle::TapeBubbles), true),
        (HeaderControl::Sample(BubbleSample::Tape), true),
        (layer(LayerToggle::TapeHeatmap), true),
    ] {
        let rect = flow_control(app, control);
        let in_row = rect.top() >= row_top && rect.bottom() <= area.top();
        assert!(in_row, "{control:?}");
        assert_eq!(rect.left() >= split, tape, "{control:?} on its side");
        let end = if tape { area.right() } else { split };
        assert!(rect.right() <= end - 8.0, "{control:?} inside its end");
    }
    assert_eq!(
        flow.frame.capsules, [None; 2],
        "nothing floats on the chart"
    );

    let time = &app.active_tab().pane(PaneSide::Time(0)).frame;
    let only: Vec<_> = time
        .header_controls
        .iter()
        .map(|(control, _)| *control)
        .collect();
    assert_eq!(only, [layer(LayerToggle::Footprint)]);
    let (_, footprint) = time.header_controls[0];
    let chart = time.area.expect("time chart").egui();
    let header = chart.top() - crate::time_header::HEIGHT_PX;
    let docked = footprint.top() >= header && footprint.bottom() <= chart.top();
    assert!(
        docked,
        "the capsule docks in the header: {footprint:?} over {chart:?}"
    );
    let menu = quantick_workspace::canvas::PANE_MENU_BUTTON_PX;
    assert!(chart.right() - footprint.right() >= menu, "clear of the ⋯");
    assert!(
        chart.right() - footprint.right() < 20.0 + menu,
        "at its right end"
    );

    let y = area.center().y;
    slow_drag(&mut h, egui::pos2(split, y), egui::pos2(split - 40.0, y));
    let moved = h
        .state()
        .active_tab()
        .flow_pane
        .frame
        .lane_divider_x
        .unwrap();
    assert!(moved < split, "{moved} from {split}");
    let selector = flow_control(h.state(), HeaderControl::TapeWindow);
    let footprint = flow_control(h.state(), layer(LayerToggle::Footprint));
    assert!(selector.left() > moved && footprint.right() < moved);
}

/// The band reads left to right, the mark, its rule, Trail, Tape, and ends on
/// the gear; Dark keeps its slate band and Light turns graphite, each with its
/// own ink and closing rule. On every header the glyphs stand bare, no case
/// around them, and the flow pane's time axis stands on the frame's tone over
/// the chart's dark where a context pane keeps its own.
#[test]
fn the_header_band_paints_bare_glyphs_in_both_themes() {
    let (mut h, _ends) = flow_harness();
    let output = frame(&mut h);
    let rects: Vec<_> = (painted_rects(&output).into_iter())
        .map(|seen| (seen.rect, seen.fill))
        .collect();
    let axis_of = |side| {
        let frame = &h.state().active_tab().pane(side).frame;
        let area = frame.area.expect("drawn").egui();
        (
            area,
            area.with_min_y(frame.time_strip.expect("an axis").egui().top()),
        )
    };
    let at = |rect, fill| rects.iter().position(|seen| *seen == (rect, fill));
    let (area, axis) = axis_of(PaneSide::Flow);
    assert!(
        axis.height() > 0.0 && axis.bottom() == area.bottom(),
        "{axis:?}"
    );
    let canvas = at(area, crate::theme::CANVAS);
    let tone = at(axis, crate::theme::FLOW_SURFACE);
    assert!(
        canvas.zip(tone).is_some_and(|(canvas, tone)| canvas < tone),
        "the frame's tone lies over the chart's dark: {canvas:?} {tone:?}"
    );
    let (_, context_axis) = axis_of(PaneSide::Time(0));
    assert_eq!(
        at(context_axis, crate::theme::FLOW_SURFACE),
        None,
        "context keeps its own"
    );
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
        (h.state_mut().runtime.appearance)
            .apply_candidate(source, false)
            .unwrap();
        h.step();
        let output = frame(&mut h);
        let shapes = flat_shapes(&output);
        let app = h.state();
        let mark = painted_text_rects(&output, "ORDER FLOW")[0];
        let [trail, tape, gear] = [TRAIL, TAPE, GEAR].map(|control| flow_control(app, control));
        assert!(mark.right() < trail.left() && trail.right() < tape.left());
        assert!(tape.right() < gear.left(), "{tape:?} {gear:?}");
        let fill = shapes.iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(seen)
                if seen.fill == band && seen.rect.contains_rect(trail.union(gear)))
        });
        assert!(fill, "the band's fill");
        let lines = |colour: egui::Color32| {
            (shapes.iter())
                .filter_map(move |shape| match shape {
                    egui::Shape::LineSegment { points, stroke } if stroke.color == colour => {
                        Some(*points)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let separator = lines(ink.gamma_multiply(0.35))
            .into_iter()
            .any(|[from, to]| from.x == to.x && from.x > mark.right() && from.x < trail.left());
        assert!(separator, "the rule between the mark and the keys");
        let closing = lines(rule)
            .into_iter()
            .any(|[from, to]| from.y == to.y && from.y > gear.bottom());
        assert!(closing, "the band's closing rule");
        let mark_ink = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "ORDER FLOW" => {
                Some(text.galley.job.sections[0].format.color)
            }
            _ => None,
        });
        assert_eq!(mark_ink, Some(ink), "the mark's ink");

        let trail_glyphs = [
            LayerToggle::Bubbles,
            LayerToggle::Heatmap,
            LayerToggle::Footprint,
            LayerToggle::LiveStrip,
        ];
        let tape_glyphs = [LayerToggle::TapeBubbles, LayerToggle::TapeHeatmap];
        let capsules: [(PaneSide, &[LayerToggle]); 3] = [
            (PaneSide::Flow, &trail_glyphs),
            (PaneSide::Flow, &tape_glyphs),
            (PaneSide::Time(0), &[LayerToggle::Footprint]),
        ];
        for (side, toggles) in capsules {
            let mut icons: Vec<_> = (toggles.iter())
                .filter_map(|toggle| control_rect(app, side, layer(*toggle)))
                .collect();
            assert_eq!(icons.len(), toggles.len(), "{side:?} docks {toggles:?}");
            icons.sort_by(|a, b| a.left().total_cmp(&b.left()));
            let all = (icons.iter()).fold(egui::Rect::NOTHING, |all, icon| all.union(*icon));
            // A row or band fill is taller than a docked capsule; a case is not.
            let case = shapes.iter().find(|shape| {
                matches!(shape, egui::Shape::Rect(seen)
                    if seen.rect.height() <= quantick_chart::flow_band::DOCKED_CAPSULE_HEIGHT_PX + 1.0
                        && seen.rect.contains_rect(all))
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

/// The band's keys wear no body: a dot lit and glowing for a shown side, grey for
/// the other, red while the market holds the tape; the gear is bare until its
/// panel opens, then sinks into a well. Under the pointer a lit dot glows
/// brighter, and held down it dims.
#[test]
fn a_band_key_wears_a_dot_that_answers_the_hand() {
    use crate::pane_header::{DOT_GLOW_HOVERED, KEY_PRESSED_OPACITY};
    let (mut h, _ends) = flow_harness();
    let looks = |h: &mut AppHarness| {
        step_events(h, vec![egui::Event::PointerGone]);
        let shapes = flat_shapes(&frame(h));
        [TRAIL, TAPE, GEAR].map(|control| key_look(&shapes, flow_control(h.state(), control)))
    };
    let palette = crate::theme::get(&h.ctx);
    let bare = KeyLook {
        dot: None,
        glow: false,
        body: None,
    };
    let lit = KeyLook {
        dot: Some(palette.flow_key_lit_dot()),
        glow: true,
        ..bare
    };
    let unlit = KeyLook {
        dot: Some(palette.flow_key_unlit_dot()),
        ..bare
    };
    assert_eq!(
        looks(&mut h),
        [lit, lit, bare],
        "both sides, the panel shut"
    );

    let key = flow_control(h.state(), TRAIL);
    let center =
        key.left_center() + egui::vec2(quantick_chart::pane_header::key_dot_inset(true), 0.0);
    let rest = dot_circles(&flat_shapes(&frame(&mut h)), key);
    step_events(&mut h, vec![egui::Event::PointerMoved(center)]);
    let hovered = dot_circles(&flat_shapes(&frame(&mut h)), key);
    let dot = quantick_chart::pane_header::KEY_DOT_PX / 2.0;
    let lit_dot = palette.flow_key_lit_dot();
    let glow =
        DOT_GLOW_HOVERED.map(|(past, strength)| (dot + past, lit_dot.gamma_multiply(strength)));
    assert_eq!(hovered[..2], glow, "a brighter glow under the pointer");
    assert_ne!(hovered[..2], rest[..2]);
    assert_eq!(hovered[2], (dot, lit_dot), "the dot keeps its fill");
    step_events(&mut h, vec![pointer_button(center, true)]);
    let pressed = dot_circles(&flat_shapes(&frame(&mut h)), key);
    let dimmed = lit_dot.gamma_multiply(KEY_PRESSED_OPACITY);
    assert_eq!(pressed.last(), Some(&(dot, dimmed)), "held down");
    step_events(&mut h, vec![pointer_button(center, false)]);
    set_view(&mut h, LaneView::Beside);

    set_view(&mut h, LaneView::CandlesOnly);
    assert_eq!(looks(&mut h), [lit, unlit, bare], "the tape put away");
    click_flow(&mut h, GEAR);
    assert!(panel_open(h.state()));
    let well = KeyLook {
        body: Some(palette.flow_key_down()),
        ..bare
    };
    assert_eq!(
        looks(&mut h),
        [lit, unlit, well],
        "the open panel sinks the gear"
    );
    set_view(&mut h, LaneView::Beside);
    hold_the_market(h.state_mut());
    let [_, tape, _] = looks(&mut h);
    let held = KeyLook {
        dot: Some(crate::theme::WARN),
        ..unlit
    };
    assert_eq!(tape, held, "held by the market");
}

/// Each side's plate names it in its header and leaves with its side; how far the
/// prints reach is the TAPE plate's tooltip, never printed on the chart. A key's
/// tooltip names it and its shortcut, says what its side shows and then why it
/// refuses. Tape alone, nothing is printed over its top. The words are
/// `pane_header`'s `each_side_describes_what_it_shows`.
#[test]
fn the_plates_and_keys_say_their_words_in_the_tooltip() {
    use quantick_chart::pane_header::TRAIL_DESCRIPTION;
    let clock = |text: &str| text.starts_with("prints to ") || text.starts_with("no prints");
    let (mut h, _ends) = charted_harness();
    let output = frame(&mut h);
    let texts = painted_text(&output);
    for head in ["TRAIL", "TAPE"] {
        assert!(
            texts.iter().any(|text| text.starts_with(head)),
            "{head} in {texts:?}"
        );
    }
    let printed = texts
        .iter()
        .any(|text| clock(text) || text.starts_with("bars to "));
    assert!(!printed, "the clocks are tooltips: {texts:?}");
    let plate = painted_text_rects(&output, "TAPE")[0];
    step_events(&mut h, vec![egui::Event::PointerMoved(plate.center())]);
    let tip = painted_within(&mut h, 90, clock);
    assert!(
        !tip.is_empty(),
        "the TAPE plate's tooltip says how far the prints reach"
    );

    let shortcut = (h.ctx).format_shortcut(&crate::chart_layers::shortcuts::side_shortcut(
        LaneSide::Trail,
    ));
    let trail = flow_control(h.state(), TRAIL).center();
    step_events(&mut h, vec![egui::Event::PointerMoved(trail)]);
    let texts = painted_within(&mut h, 90, |text| text == TRAIL_DESCRIPTION);
    for wanted in ["Trail".to_owned(), shortcut] {
        assert!(texts.contains(&wanted), "{wanted} in {texts:?}");
    }
    set_view(&mut h, LaneView::CandlesOnly);
    step_events(&mut h, vec![egui::Event::PointerGone]);
    h.run_steps(3);
    let texts = painted_text(&frame(&mut h));
    assert!(
        !texts.iter().any(|text| text.starts_with("TAPE")),
        "the plate left"
    );
    assert!(texts.iter().any(|text| text == "TRAIL"), "{texts:?}");
    step_events(&mut h, vec![egui::Event::PointerMoved(trail)]);
    let refusal = "the last side showing stays";
    let texts = painted_within(&mut h, 90, |text| text == refusal);
    assert!(!texts.is_empty(), "the refusal follows");

    step_events(&mut h, vec![egui::Event::PointerGone]);
    set_view(&mut h, LaneView::TapeOnly);
    h.run_steps(40);
    let texts = painted_text(&frame(&mut h));
    assert_eq!(h.state().active_tab().flow_pane.frame.flow_legend, None);
    let over = texts
        .iter()
        .any(|text| text.starts_with("prints to ") || text == "Buy");
    assert!(!over, "tape alone prints nothing over its top: {texts:?}");
}

/// The scene names every painted control with the capability the hand's click
/// reaches and the state its glyph reads, the same at rest and under the
/// pointer. A glyph the data blocks is neither painted nor named, and returns
/// with the data; tape alone neither the bars nor the `ƒx` is painted or named,
/// while a context pane keeps both. Each row is `ui-model`'s
/// `the_scene_rows_of_glyphs_samples_window_and_panel`.
#[test]
fn the_scene_names_what_the_header_paints() {
    let (mut h, _ends) = flow_harness();
    let pane = h.state().active_tab().flow_pane.id;
    let context = h.state().active_tab().pane(PaneSide::Time(0)).id;
    let id = |control: &str| format!("pane.{pane}.header.{control}");
    let listed = |app: &QuantickApp, pane: u64| {
        let ids = scene_control_ids(&observer_scene(app));
        ["bars", "indicators"].map(|what| ids.contains(&format!("pane_header.{pane}.{what}")))
    };
    let scene = observer_scene(h.state());
    for pane in [pane, context] {
        for (what, capability) in [
            ("bars", "layout.pane.set_bar_spec"),
            ("indicators", "indicator.picker.set"),
        ] {
            let control = scene_control(&scene, &format!("pane_header.{pane}.{what}"));
            assert_eq!(control["capability_id"], capability);
        }
    }
    let strip = scene_control(&scene, &id("layer.live_strip"));
    assert_eq!(strip["availability"]["available"], true);
    let at_rest = scene_control(&scene, &id("layer.tape_heatmap")).clone();
    let tape_heatmap = flow_control(h.state(), layer(LayerToggle::TapeHeatmap)).center();
    step_events(&mut h, vec![egui::Event::PointerMoved(tape_heatmap)]);
    h.step();
    let hovered = observer_scene(h.state());
    assert_eq!(scene_control(&hovered, &id("layer.tape_heatmap")), &at_rest);

    let live = h.state().active_tab().capabilities(&h.state().config);
    let set_capabilities = |h: &mut AppHarness, capabilities| {
        let port = &mut h.state_mut().active_tab_mut().port;
        quantick_feed::port::test_support::set_capabilities(port, capabilities);
        h.step();
    };
    set_capabilities(
        &mut h,
        quantick_sources::config::FeedCapabilities {
            book_capture: false,
            ..live
        },
    );
    let painted =
        |app: &QuantickApp, toggle| control_rect(app, PaneSide::Flow, layer(toggle)).is_some();
    assert!(
        !painted(h.state(), LayerToggle::Heatmap),
        "book offline blocks L2"
    );
    assert!(
        !painted(h.state(), LayerToggle::TapeHeatmap),
        "on both sides"
    );
    assert!(painted(h.state(), LayerToggle::Bubbles));
    let ids = scene_control_ids(&observer_scene(h.state()));
    assert!(
        !ids.contains(&id("layer.heatmap")),
        "a blocked glyph is not named"
    );
    set_capabilities(&mut h, live);
    for toggle in [LayerToggle::Heatmap, LayerToggle::TapeHeatmap] {
        assert!(
            painted(h.state(), toggle),
            "{toggle:?} returns with the data"
        );
    }

    set_view(&mut h, LaneView::TapeOnly);
    let scene = observer_scene(h.state());
    let view = scene_control(&scene, &id("side.tape"));
    assert_eq!(view["capability_id"], "orderflow.tape.view.set");
    assert_eq!(view["label"], "Tape");
    assert_eq!(view["owner"]["kind"], "tab");
    assert!(scene_control(&scene, &id("sample.tape"))["bounds"]["x_pt"].is_string());
    let ids = scene_control_ids(&scene);
    assert!(
        !ids.contains(&id("layer.live_strip")),
        "the strip goes with the trail"
    );
    assert!(
        !ids.iter().any(|id| id.starts_with("toolbar.layers")),
        "no LAYERS"
    );
    assert_eq!(
        listed(h.state(), pane),
        [false, false],
        "tape alone names neither"
    );
    assert_eq!(
        listed(h.state(), context),
        [true, true],
        "a context pane keeps its own"
    );
    // A drawn rect outlives its frame: clear both, and the next frame draws neither.
    let flow = h.state().active_tab().flow_pane.id;
    let ids = [
        crate::pane_header::menu_id(flow),
        crate::pane_header::indicators_id(flow),
    ];
    h.ctx
        .data_mut(|data| ids.map(|id| data.remove::<egui::Rect>(id)));
    h.step();
    let drawn = ids.map(|id| h.ctx.data(|data| data.get_temp::<egui::Rect>(id)));
    assert_eq!(drawn, [None, None], "tape alone paints neither");
    let selector = flow_control(h.state(), HeaderControl::TapeWindow);
    let capsule = flow_control(h.state(), layer(LayerToggle::TapeBubbles));
    assert!(
        selector.right() <= capsule.left(),
        "{selector:?} {capsule:?}"
    );
    let texts = painted_text(&frame(&mut h));
    assert!(texts.iter().any(|text| text == "TAPE"), "{texts:?}");
    set_view(&mut h, LaneView::Beside);
    let (bars, fx) = (bars_of(&h, PaneSide::Flow), fx_of(&h, PaneSide::Flow));
    let divider = h.state().active_tab().flow_pane.frame.lane_divider_x;
    let divider = divider.expect("beside");
    assert!(
        bars.right() <= fx.left() && fx.right() < divider,
        "{bars:?} {fx:?}"
    );
}

/// Held by the market, the readback names the hold, the scene says why Tape
/// refuses, and both switches and both view keys leave the view and the hold
/// standing; a click on the rail is the hand's way through, ending the hold at
/// the default width. The refusals are `pane_header`'s
/// `a_market_hold_turns_the_tape_segment_and_refuses_both`.
#[test]
fn a_market_hold_refuses_the_header_until_the_rail_is_clicked() {
    let (mut h, _ends) = flow_harness();
    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = 0.6);
    hold_the_market(h.state_mut());
    assert!(market_held(h.state()));
    h.step();
    let read = quantick_control_handlers::orderflow::OrderflowEngine::bubbles(
        &**h.state().active_tab().tape(),
    );
    assert!(read.tape_fold_held_by_market && read.fold_market_closed);
    let open = quantick_control_handlers::wire::tape_fold::TapeFold::Open;
    assert_eq!(read.tape_fold, open, "the stored view stays beside");
    let id = format!(
        "pane.{}.header.side.tape",
        h.state().active_tab().flow_pane.id
    );
    let tape = scene_control(&observer_scene(h.state()), &id).clone();
    assert_eq!(tape["availability"]["reason"], "market_closed");
    for control in [TAPE, TRAIL] {
        click_flow(&mut h, control);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{control:?}");
        assert!(market_held(h.state()), "{control:?}");
    }
    for key in [egui::Key::T, egui::Key::R] {
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{key:?}");
        assert!(market_held(h.state()), "{key:?}");
    }
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
    click_at(&mut h, egui::pos2(chart.right() - 4.0, chart.center().y));
    let lane = &h.state().active_tab().tape().cached_config().live_lane;
    assert!(!lane.market_held(), "the rail click ends the hold");
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// Hiding the candles keeps their place through every door out and back: the
/// frame and a snapshot read the live edge while the stored view waits,
/// unclamped, both back into history and forward into the projection margin.
#[test]
fn the_candles_keep_their_place_while_the_tape_shows_alone() {
    for pan in [400.0, -120.0] {
        let (mut h, _ends) = charted_harness();
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.core.model.viewport.pan_pixels(pan, pane.slots());
        h.step();
        let placed = candle_viewport(h.state());
        let total = h.state().active_tab().flow_pane.slots() as u64;
        assert!(
            !h.state()
                .active_tab()
                .flow_pane
                .model
                .viewport
                .follows_live()
        );

        chord(&mut h, egui::Key::T, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::TapeOnly);
        let flow = &h.state().active_tab().flow_pane;
        assert!(flow.shown_viewport().follows_live(), "the frame reads live");
        assert!(!flow.model.viewport.follows_live(), "the view waits");
        let snapshot = crate::control::chart::viewport_snapshot(flow);
        assert!(snapshot.follows_live, "pan {pan}");
        assert_eq!(snapshot.visible_end_slot_exclusive.0, total, "pan {pan}");
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: hidden");
        chord(&mut h, egui::Key::T, VIEW_KEYS);
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: the key");
        click_flow(&mut h, TRAIL);
        click_flow(&mut h, TRAIL);
        assert_eq!(view_of(h.state()), LaneView::Beside);
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: the switch");
    }
}

/// An indicator pane shares the candles' time axis, but with the candles hidden
/// a drag or a scroll there has no candles to move: they come back following
/// live, at their zoom. Beside, the same drag does move them.
#[test]
fn an_indicator_pane_gesture_in_tape_only_leaves_the_candles_following_live() {
    for tape_only in [false, true] {
        let (mut h, _ends) = charted_harness();
        add_pane_indicator(h.state_mut(), "CVD", vec![1.0; 200]);
        h.run_steps(2);
        let placed = candle_viewport(h.state());
        if tape_only {
            set_view(&mut h, LaneView::TapeOnly);
        }
        let body = pane_body(h.state(), 0);
        let start = egui::pos2(body.center().x, body.bottom() - 8.0);
        slow_drag(&mut h, start, start + egui::vec2(-120.0, 0.0));
        let follows = h
            .state()
            .active_tab()
            .flow_pane
            .model
            .viewport
            .follows_live();
        assert_eq!(follows, tape_only, "tape only {tape_only}: the drag");
        if tape_only {
            wheel(&mut h, start, 240.0);
            set_view(&mut h, LaneView::Beside);
            assert!(
                h.state()
                    .active_tab()
                    .flow_pane
                    .model
                    .viewport
                    .follows_live()
            );
            assert_eq!(candle_viewport(h.state()), placed, "back beside");
        }
    }
}

/// `ƒx` opens the library on its own pane whichever pane had focus, and what it
/// adds lands there. The library is modal, and a click off it hands the app
/// back: the keys reach the chrome again and the header answers again.
#[test]
fn the_fx_opens_the_library_on_its_pane_and_a_click_off_hands_the_app_back() {
    let picker = |app: &QuantickApp| app.surfaces.indicator_picker.model_state.picker.target;
    for (side, focus) in [
        (PaneSide::Flow, PaneSide::Time(0)),
        (PaneSide::Time(0), PaneSide::Flow),
    ] {
        let (mut h, _ends) = flow_harness();
        h.state_mut().active_tab_mut().focus = focus;
        h.run_steps(2);
        let before = h.state().active_tab().pane(side).indicators.all().len();
        let fx = fx_of(&h, side).center();
        click(&mut h, fx);
        h.step();
        let app = h.state();
        assert_eq!(app.active_tab().focused_side(), side);
        let pane = app.active_tab().pane(side).id;
        assert_eq!(picker(app), Some((app.runtime.tabs.active_id(), pane)));
        let add = crate::toolbar::ToolbarAction::AddNative("native.ema");
        h.state_mut().apply_toolbar_action(add);
        settle_indicators(h.state_mut());
        assert_eq!(
            h.state().active_tab().pane(side).indicators.all().len(),
            before + 1
        );
        if side != PaneSide::Flow {
            continue;
        }
        click(&mut h, egui::pos2(30.0, 400.0));
        assert!(picker(h.state()).is_none(), "a click off closes it");
        let dock = h.state().surfaces.dock.visible();
        chord(&mut h, egui::Key::B, VIEW_KEYS);
        assert_ne!(
            h.state().surfaces.dock.visible(),
            dock,
            "keys reach the chrome"
        );
        chord(&mut h, egui::Key::B, VIEW_KEYS);
        assert_eq!(h.state().surfaces.dock.visible(), dock, "and back");
        let fx = fx_of(&h, PaneSide::Flow).center();
        click(&mut h, fx);
        assert!(picker(h.state()).is_some(), "the header answers again");
    }
}

/// The gear opens the panel beside the price axis and the chart pays for it,
/// the header line untouched; a second click and the × give the width back, and
/// `Ctrl+Shift+O` is the same click. A right click on a glyph or on the gear
/// looks: it opens that layer's section, or offers both, and switches nothing.
/// A tab not showing its flow pane has no gear and the key opens nothing.
#[test]
fn the_gear_opens_the_panel_the_chart_shrinks_for() {
    let (mut h, _ends) = flow_harness();
    let wide = chart_area(h.state(), PaneSide::Flow);
    let gear = flow_control(h.state(), GEAR);
    assert_eq!(scene_selected(h.state(), GEAR), Some(false));
    click(&mut h, gear.center());
    h.step();
    assert!(panel_open(h.state()));
    let narrow = chart_area(h.state(), PaneSide::Flow);
    let width = wide.width() - narrow.width();
    assert!(
        (PANEL_MIN_WIDTH_PX..=PANEL_MAX_WIDTH_PX).contains(&width),
        "{width}"
    );
    assert_eq!(
        (narrow.left(), narrow.y_range()),
        (wide.left(), wide.y_range())
    );
    assert_eq!(
        flow_control(h.state(), GEAR),
        gear,
        "the gear stays on its line"
    );
    assert_eq!(scene_selected(h.state(), GEAR), Some(true));
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.starts_with("ORDER FLOW · ")),
        "{texts:?}"
    );
    click(&mut h, gear.center());
    assert!(!panel_open(h.state()));
    assert_eq!(chart_area(h.state(), PaneSide::Flow), wide);
    assert_eq!(
        scene_selected(h.state(), section_control(PanelSection::L2)),
        None
    );
    click(&mut h, gear.center());
    h.step();
    click_flow(&mut h, PANEL_CLOSE);
    assert!(!panel_open(h.state()), "the × closes it");
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(panel_open(h.state()), "the key opens it");
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(!panel_open(h.state()), "and closes it");

    let symbol = h.state().active_tab().core.symbol.clone();
    let layers = |app: &QuantickApp| (on(app, ChartLayer::Bubbles), on(app, ChartLayer::Heatmap));
    let unfolded = |app: &QuantickApp, section| {
        app.runtime
            .tabs
            .panel_folds()
            .section_open(&symbol, section)
    };
    let looks = [
        (LayerToggle::Bubbles, PanelSection::Bubbles),
        (LayerToggle::Heatmap, PanelSection::L2),
        (LayerToggle::LiveStrip, PanelSection::L2),
    ];
    for (toggle, section) in looks {
        let fold = json!({ "section": section.id(), "open": false });
        settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
        let before = layers(h.state());
        let glyph = flow_control(h.state(), layer(toggle)).center();
        secondary_click(&mut h, glyph);
        assert!(panel_open(h.state()), "{toggle:?}");
        assert!(
            unfolded(h.state(), section),
            "{toggle:?} unfolds {section:?}"
        );
        assert_eq!(
            layers(h.state()),
            before,
            "{toggle:?}: looking is not enabling"
        );
        settings_call(h.state_mut(), CLOSE_CAPABILITY_ID, json!({})).unwrap();
        h.step();
    }
    for section in PanelSection::ALL {
        let fold = json!({ "section": section.id(), "open": false });
        settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
        h.step();
        let before = layers(h.state());
        let gear = flow_control(h.state(), GEAR).center();
        secondary_click(&mut h, gear);
        let output = frame(&mut h);
        assert!(!panel_open(h.state()), "the menu opens nothing by itself");
        let entry = painted_text_center(&output, section.title()).expect("the menu's entry");
        click(&mut h, entry);
        h.run_steps(30);
        assert!(panel_open(h.state()), "{section:?}");
        assert!(unfolded(h.state(), section), "{section:?} comes unfolded");
        assert_eq!(
            layers(h.state()),
            before,
            "{section:?}: looking is not enabling"
        );
        settings_call(h.state_mut(), CLOSE_CAPABILITY_ID, json!({})).unwrap();
        h.step();
    }

    h.state_mut().active_tab_mut().canvas.fold(true, true);
    h.run_steps(2);
    assert_eq!(scene_selected(h.state(), GEAR), None);
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(
        !panel_open(h.state()),
        "nor does the key open what cannot show"
    );
}

/// The open panel's sections: a click on a header folds the state the call
/// folds, each state stands at the panel's right on its header's line clear of
/// its title, a section asked for lands at the top, and the scene names both
/// sections, in view or scrolled out, one out of view without a rectangle and
/// saying why, even with no room beside the chart. The landing's frames are
/// `workspace`'s `orderflow_panel_tests`.
#[test]
fn the_panel_sections_fold_by_click_and_stand_in_the_scene() {
    let (mut h, _ends) = flow_harness();
    let (l2, bubbles) = (
        section_control(PanelSection::L2),
        section_control(PanelSection::Bubbles),
    );
    assert_eq!(
        scene_selected(h.state(), l2),
        None,
        "a closed panel lists neither"
    );
    settings_call(
        h.state_mut(),
        OPEN_CAPABILITY_ID,
        json!({ "section": "l2" }),
    )
    .unwrap();
    h.run_steps(30);
    let top = flow_control(h.state(), l2).top();
    let fold = json!({ "section": "l2", "open": false });
    settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
    h.run_steps(30);
    assert_eq!(scene_selected(h.state(), l2), Some(false));

    let close = flow_control(h.state(), PANEL_CLOSE);
    let output = frame(&mut h);
    for section in PanelSection::ALL {
        let header = flow_control(h.state(), section_control(section));
        let words = h.state().active_tab().tape().panel_section_state(section);
        let state = (painted_text_rects(&output, &words).into_iter())
            .find(|rect| rect.y_range().contains(header.center().y))
            .expect("its state is painted on its header's line");
        let title = (painted_text_rects(&output, &section.title().to_uppercase()).into_iter())
            .find(|rect| header.contains_rect(*rect))
            .expect("its title is painted on its band");
        assert!(state.left() >= title.right(), "{section:?}: {state:?}");
        assert!(
            header.contains_rect(state),
            "{section:?} on its band: {state:?}"
        );
        assert!(
            (close.right() - state.right()).abs() < 20.0,
            "{section:?} at the right"
        );
        assert!(
            (state.center().y - header.center().y).abs() < 2.0,
            "{section:?}"
        );
    }
    let header = flow_control(h.state(), l2);
    click(&mut h, header.left_center() + egui::vec2(20.0, 0.0));
    assert_eq!(
        scene_selected(h.state(), l2),
        Some(true),
        "the click unfolds it"
    );

    settings_call(
        h.state_mut(),
        OPEN_CAPABILITY_ID,
        json!({ "section": "bubbles" }),
    )
    .unwrap();
    h.run_steps(60);
    let landed_at = flow_control(h.state(), bubbles).top();
    // egui's scroll target keeps one item spacing above what it brings up.
    assert!(
        (landed_at - top).abs() < 6.0,
        "bubbles lands at {landed_at}, top {top}"
    );
    let pane = h.state().active_tab().flow_pane.id;
    let scene = observer_scene(h.state());
    let read = |control: HeaderControl| {
        let id = format!("pane.{pane}.header.{}", control.id_in_header());
        scene_control(&scene, &id).clone()
    };
    let (above, landed) = (read(l2), read(bubbles));
    assert_eq!(landed["bounds_availability"]["available"], true);
    assert_eq!(above["availability"]["available"], true, "its call works");
    assert_eq!(above["bounds_availability"]["available"], false);
    let reason = "the_control_is_off_screen_or_its_rectangle_unreportable";
    assert_eq!(above["bounds_availability"]["reason"], reason);
    assert_eq!(above["selected"], true, "open, wherever it has scrolled to");
    let land = |h: &mut AppHarness, section: &str, control| {
        let ask = json!({ "section": section });
        settings_call(h.state_mut(), OPEN_CAPABILITY_ID, ask).unwrap();
        h.run_steps(60);
        let at = flow_control(h.state(), control).top();
        assert!((at - top).abs() < 6.0, "{section} lands at {at}, top {top}");
    };
    land(&mut h, "l2", l2);
    land(&mut h, "bubbles", bubbles);
    let (mut fresh, _fresh_ends) = flow_harness();
    land(&mut fresh, "bubbles", bubbles);
    let over = flow_control(h.state(), bubbles).center();
    wheel(&mut h, over, 120.0);
    h.run_steps(30);
    let scrolled = flow_control(h.state(), bubbles).top();
    assert!(
        scrolled > landed_at + 50.0,
        "a hand's wheel ends the landing: {scrolled}"
    );
    h.set_size(egui::vec2(300.0, 700.0));
    h.run_steps(3);
    for section in [l2, bubbles] {
        assert!(
            scene_selected(h.state(), section).is_some(),
            "{section:?} with no room"
        );
    }
}

/// Open and folded survive a save and a restore, and an old file's L2 dock tab
/// opens the panel only on a tab showing its flow pane: the restore asks the
/// tab. What the file keeps is `workspace`'s `arrangement_document_tests`.
#[test]
fn the_panel_survives_a_save_and_a_restore_only_where_flow_shows() {
    let (mut h, _ends) = flow_harness();
    let app = h.state_mut();
    let restore =
        |app: &mut QuantickApp, tabs: &[ui_state::SavedTab], chrome: &ui_state::SavedChrome| {
            let file = ui_state::Workspace::new(true, None, 0, tabs.to_vec(), Some(chrome.clone()));
            app.arrangement_adapter().restore_workspace(file);
        };
    settings_call(app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    let fold = |open| json!({ "section": "l2", "open": open });
    settings_call(app, SECTION_CAPABILITY_ID, fold(false)).unwrap();
    let (mut tabs, mut chrome) = app.workspace_state().capture_arrangement();
    let symbol = tabs[0].symbol.clone();
    settings_call(app, CLOSE_CAPABILITY_ID, json!({})).unwrap();
    settings_call(app, SECTION_CAPABILITY_ID, fold(true)).unwrap();
    restore(app, &tabs, &chrome);
    assert!(panel_open(app), "open survives");
    let folds = app.runtime.tabs.panel_folds();
    assert!(
        !folds.section_open(&symbol, PanelSection::L2),
        "and the fold"
    );

    chrome.dock_tab = Some(ui_state::SavedDockTab::L2);
    chrome.dock_visible = true;
    tabs[0].orderflow_panel = Default::default();
    for (collapsed, opens) in [(true, false), (false, true)] {
        tabs[0].flow_collapsed = collapsed;
        restore(app, &tabs, &chrome);
        assert_eq!(panel_open(app), opens, "flow collapsed: {collapsed}");
    }
}

/// The window list closes with its selector, whether the view drops the tape,
/// the flow pane collapses or another tab takes the canvas: no popup stays open
/// behind a control no one can see.
#[test]
fn the_window_list_closes_when_its_selector_goes() {
    let (mut h, _ends) = flow_harness();
    let open = |h: &mut AppHarness| {
        h.step();
        click_flow(h, HeaderControl::TapeWindow);
        assert!(egui::Popup::is_any_open(&h.ctx), "the list opened");
    };
    open(&mut h);
    set_view(&mut h, LaneView::CandlesOnly);
    assert!(!egui::Popup::is_any_open(&h.ctx), "the tape went");
    set_view(&mut h, LaneView::Beside);
    open(&mut h);
    assert!(h.state_mut().active_tab_mut().canvas.fold(true, true));
    h.step();
    assert!(!egui::Popup::is_any_open(&h.ctx), "collapsed");
    h.state_mut().active_tab_mut().canvas.fold(true, false);
    open(&mut h);
    let app = h.state_mut();
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    app.runtime.tabs.select(app.runtime.tabs.len() - 1);
    h.step();
    assert!(!egui::Popup::is_any_open(&h.ctx), "another tab");
}

/// Once two panes share the canvas the focused one, flow or time, wears a focus
/// frame and no other pane does; a lone pane is focused by definition and
/// wears none.
#[test]
fn only_the_focused_pane_of_a_split_wears_the_focus_frame() {
    let (mut h, _ends) = flow_harness();
    let border = crate::theme::get(&h.ctx).widget_active_border();
    let framed = |output: &egui::FullOutput, pane: egui::Rect| {
        (painted_rects(output).into_iter())
            .filter(|shape| {
                shape.stroke.color == border
                    && shape.stroke.width >= 2.0
                    && shape.rect.contains(pane.center())
            })
            .count()
    };
    let area = |app: &QuantickApp, side: PaneSide| {
        (app.active_tab().pane(side).frame.chart_area)
            .expect("a drawn pane")
            .egui()
    };
    for focused in [PaneSide::Flow, PaneSide::Time(0)] {
        h.state_mut().active_tab_mut().focus = focused;
        let output = frame(&mut h);
        for side in [PaneSide::Flow, PaneSide::Time(0)] {
            let count = framed(&output, area(h.state(), side));
            assert_eq!(count, usize::from(side == focused), "{focused:?}: {side:?}");
        }
    }
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::Single);
    h.step();
    let output = frame(&mut h);
    assert_eq!(
        framed(&output, area(h.state(), PaneSide::Flow)),
        0,
        "a lone pane"
    );
}

/// A hovered header raises no widget id clash at any display density.
#[test]
fn the_header_hovers_without_id_diagnostics_at_each_density() {
    fn has_diagnostic(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.job.text.contains("widget ID"),
            egui::Shape::Rect(rect) => rect.stroke.color == egui::Color32::RED,
            egui::Shape::Vec(shapes) => shapes.iter().any(has_diagnostic),
            _ => false,
        }
    }
    for density in [1.0, 1.25, 1.5, 2.0] {
        let (mut h, _ends) = flow_harness();
        h.ctx.options_mut(|options| options.warn_on_id_clash = true);
        h.ctx.set_zoom_factor(density);
        h.run_steps(2);
        let controls = h
            .state()
            .active_tab()
            .flow_pane
            .frame
            .header_controls
            .clone();
        assert!(!controls.is_empty(), "density {density}");
        for (control, rect) in controls {
            for _ in 0..2 {
                let output = frame_with(&mut h, vec![egui::Event::PointerMoved(rect.center())]);
                let clash = output
                    .shapes
                    .iter()
                    .any(|shape| has_diagnostic(&shape.shape));
                assert!(!clash, "{control:?} at density {density}");
            }
        }
    }
}

/// A chart pass can replace the reference the band observed earlier in the
/// frame; the header's window reads the one the same frame's chart left.
#[test]
fn the_window_projection_reads_the_same_frames_chart_reference() {
    let (mut h, _ends) = charted_harness();
    h.state_mut()
        .active_tab_mut()
        .flow_pane
        .frame
        .clear_hidden();
    h.step();
    let app = h.state_mut();
    let pane = &app.active_tab().flow_pane;
    let (scope, current) = (pane.id, pane.flow_header_state().expect("flow header"));
    assert!(
        current.window_reference_ms.is_some(),
        "restored after hiding"
    );
    let (model, _) = app.surfaces.pane_header.scoped(scope);
    assert_eq!(model.snapshot.as_ref().unwrap().flow, Some(current));
    let label = quantick_chart::flow_band::window_label(&current);
    assert_eq!(model.window_label, Some(label));
}

#[path = "flow_lights_tests.rs"]
mod flow_lights_tests;
