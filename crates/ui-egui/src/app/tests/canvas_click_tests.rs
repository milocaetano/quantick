//! The canvas's double and triple click as a hand makes them: real pointer
//! presses and releases, frame by frame, on the toolkit's own click clock
//! (`predicted_dt` a frame), through the whole app frame — the gesture, then
//! the draw that centres the price.
use super::*;
use quantick_chart_interaction::pane::CanvasHit;

const PRIMARY: egui::PointerButton = egui::PointerButton::Primary;

/// Frames of the toolkit's clock covering `delays` double-click delays.
fn frames_for(ctx: &egui::Context, delays: f64) -> usize {
    let seconds = ctx.options(|options| delays * options.input_options.max_double_click_delay);
    let dt = f64::from(ctx.input(|input| input.predicted_dt));
    (seconds / dt).ceil() as usize
}

/// Idle frames past twice the double-click delay: the toolkit counts a third
/// click inside it, so the next click starts a new run.
fn quiet(h: &mut AppHarness) {
    h.run_steps(frames_for(&h.ctx, 2.0) + 2);
}

fn hit(app: &QuantickApp, at: egui::Pos2) -> Option<CanvasHit> {
    app.active_tab().flow_pane.hit_test().canvas_hit(at)
}

/// The candles back `40` bars into history at `px_per_bar`; with
/// `far_prices`, under a manual range far above every bar, so the whole
/// canvas is open.
fn into_history(h: &mut AppHarness, px_per_bar: f32, far_prices: bool) {
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    pane.core.model.viewport.set_px_per_bar(px_per_bar);
    pane.core
        .model
        .viewport
        .pan_pixels(40.0 * px_per_bar, pane.slots());
    if far_prices {
        assert!(pane.price_view.set_manual_range(10_000.0, 20_000.0));
    }
    h.step();
    assert!(
        !h.state()
            .active_tab()
            .flow_pane
            .model
            .viewport
            .follows_live()
    );
}

/// The candles alone, in history at 20 px a bar.
fn candles_app(far_prices: bool) -> AppHarness {
    let (mut app, _commands) = app_with_history(200);
    switch_layer(&mut app, ChartLayer::TapeChart, false);
    let mut h = app_harness(app, TEST_WINDOW);
    into_history(&mut h, 20.0, far_prices);
    h
}

/// The canvas's middle, open under the far price range.
fn open_canvas(app: &QuantickApp) -> egui::Pos2 {
    let at = app
        .active_tab()
        .flow_pane
        .frame
        .chart_rect
        .unwrap()
        .center();
    assert_eq!(hit(app, at), Some(CanvasHit::Empty));
    at
}

/// A point on a candle `back` bars left of the view's right edge — clear
/// of the lane handle there.
fn a_candle(app: &QuantickApp, back: usize) -> egui::Pos2 {
    let pane = &app.active_tab().flow_pane;
    let (area, right, total, _) = pane.hit_test().last_projection().expect("drawn");
    let viewport = &pane.model.viewport;
    let x = viewport.x_center(viewport.right_edge_bar(total) as usize - back, right, total);
    (0..400)
        .map(|step| egui::pos2(x, area.top() + area.height() * step as f32 / 400.0))
        .find(|at| hit(app, *at) == Some(CanvasHit::Candle))
        .expect("a candle in view")
}

#[test]
fn a_real_double_click_on_open_canvas_centres_the_live_price_at_its_spacing() {
    let mut h = candles_app(true);
    let at = open_canvas(h.state());
    click_at(&mut h, at);
    click_at(&mut h, at);
    assert!(
        h.ctx
            .input(|input| input.pointer.button_double_clicked(PRIMARY))
    );
    let pane = &h.state().active_tab().flow_pane;
    assert!(pane.model.viewport.follows_live());
    assert_eq!(pane.model.viewport.px_per_bar(), 20.0, "spacing kept");
    assert_last_price_centred(pane);
    assert!(!h.state().surfaces.chart_settings.model_state.is_open());
}

/// The third click zooms where its double centred, even though the view
/// that double moved puts a live candle under the pointer: the triple
/// is not hit-tested again.
#[test]
fn a_real_triple_click_doubles_the_spacing_though_its_double_moved_a_candle_under_it() {
    let mut h = candles_app(true);
    let open = open_canvas(h.state());
    click_at(&mut h, open);
    click_at(&mut h, open);
    let live_candle = a_candle(h.state(), 4);
    quiet(&mut h);
    into_history(&mut h, 20.0, true);
    assert_eq!(
        hit(h.state(), live_candle),
        Some(CanvasHit::Empty),
        "open in history"
    );

    click_at(&mut h, live_candle);
    click_at(&mut h, live_candle);
    assert_eq!(
        hit(h.state(), live_candle),
        Some(CanvasHit::Candle),
        "the double's frame put a live candle under the pointer"
    );
    click_at(&mut h, live_candle);
    assert!(
        h.ctx
            .input(|input| input.pointer.button_triple_clicked(PRIMARY))
    );
    let pane = &h.state().active_tab().flow_pane;
    assert!(pane.model.viewport.follows_live());
    assert_eq!(pane.model.viewport.px_per_bar(), 40.0, "the triple doubles");
    assert_last_price_centred(pane);
    h.step();
    assert!(
        !h.state().surfaces.chart_settings.model_state.is_open(),
        "no candle settings"
    );
}

/// A candle's double click opens the Candles settings over a view left
/// where it was.
#[test]
fn a_real_double_click_on_a_candle_opens_its_settings() {
    let mut h = candles_app(false);
    let candle = a_candle(h.state(), 3);
    let before = candles_view(h.state());
    click_at(&mut h, candle);
    click_at(&mut h, candle);
    h.step();
    assert!(
        h.state().surfaces.chart_settings.model_state.is_open(),
        "the Candles settings"
    );
    assert_eq!(candles_view(h.state()), before, "the view kept");
    assert!(
        !h.state()
            .active_tab()
            .flow_pane
            .model
            .viewport
            .follows_live()
    );
}

/// Over the tape the double click returns the tape to live and leaves the
/// candles; the third click zooms the tape it returned. Once live, each
/// double click on the tape zooms it again. (egui 0.34, #7817: a click more
/// than `max_click_dist` away starts a new run, so the third lands on the tape.)
#[test]
fn a_real_double_click_on_the_tape_returns_it_to_live_and_then_zooms_the_tape_only() {
    let (app, tape, _) = split_app(&egui::Context::default());
    let mut h = app_harness(app, TEST_WINDOW);
    let manual = (90.455, 111.545);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    assert!(pane.price_view.set_manual_range(manual.0, manual.1));
    pane.core.model.viewport.pan_pixels(64.0, pane.slots());
    let tab = h.state_mut().active_tab_mut();
    tab.tape_mut()
        .set_tape_end(TapeEnd::Past { end_ms: 30_000 });
    tab.tape_mut().flush_for_test();
    h.step();
    assert!(!h.state().active_tab().tape().tape_end().is_live());
    let before = candles_view(h.state());
    let window = h.state().active_tab().tape().live_lane_window();
    click_at(&mut h, tape);
    click_at(&mut h, tape);
    assert!(
        h.state().active_tab().tape().tape_end().is_live(),
        "the tape live"
    );
    assert_eq!(
        h.state().active_tab().tape().live_lane_window(),
        window,
        "no zoom yet"
    );
    click_at(&mut h, tape);
    assert!(
        h.ctx
            .input(|input| input.pointer.button_triple_clicked(PRIMARY))
    );
    h.step();
    let zoomed = h.state().active_tab().tape().live_lane_window();
    assert_ne!(zoomed, window, "the third click zooms the tape");
    assert!(h.state().active_tab().tape().tape_end().is_live());
    quiet(&mut h);
    click_at(&mut h, tape);
    click_at(&mut h, tape);
    assert!(
        h.ctx
            .input(|input| input.pointer.button_double_clicked(PRIMARY))
    );
    h.step();
    assert_ne!(
        h.state().active_tab().tape().live_lane_window(),
        zoomed,
        "live, the double click zooms the tape again"
    );
    assert!(h.state().active_tab().tape().tape_end().is_live());
    let pane = &h.state().active_tab().flow_pane;
    assert_eq!(candles_view(h.state()), before, "the candles never moved");
    assert!(!pane.model.viewport.follows_live());
    assert_eq!(
        pane.price_view.manual_range(),
        Some(manual),
        "nor the price"
    );
    assert!(!h.state().surfaces.chart_settings.model_state.is_open());
}

/// A click, then a real double click past one double-click delay but inside
/// two: egui 0.29 counted the pair's second click as the run's third; 0.37
/// (#7915) counts it two. It is the double click: back to live, the price
/// centred, no zoom.
#[test]
fn a_single_click_then_a_quick_real_double_click_still_centres() {
    let mut h = candles_app(true);
    let at = open_canvas(h.state());
    click_at(&mut h, at);
    h.run_steps(frames_for(&h.ctx, 1.0) + 1);
    click_at(&mut h, at);
    assert!(
        !h.ctx
            .input(|input| input.pointer.button_double_clicked(PRIMARY))
    );
    assert!(
        !h.state()
            .active_tab()
            .flow_pane
            .model
            .viewport
            .follows_live()
    );
    click_at(&mut h, at);
    assert!(
        h.ctx
            .input(|input| input.pointer.button_double_clicked(PRIMARY)),
        "the toolkit counted two"
    );
    let pane = &h.state().active_tab().flow_pane;
    assert!(
        pane.model.viewport.follows_live(),
        "the double click's return"
    );
    assert_eq!(pane.model.viewport.px_per_bar(), 20.0, "no zoom");
    assert_last_price_centred(pane);
}
