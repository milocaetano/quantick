//! Throwaway: the painted strip, from a real script to the pixels.

use quantick_control_wire::notify::AgentPopup;
use quantick_paper::plugin_api::notices::{Level, Message};
use quantick_session::paper::TradeCommand;
use quantick_ui_model::agent_popup::Intent as PopupIntent;
use quantick_ui_model::lock_strip::{BANNER_AREA, CARD_AREA};

use quantick_workspace::canvas::{PRIMARY_MONITOR, PaneKind};

use super::super::floating_pane_tests::{add_chart, grip};
use super::super::market_windows_tests::viewport_input;
use super::*;
use crate::panel_test_support::TestPass as _;

/// The strip as painted.
#[derive(Debug)]
struct Seen {
    plate: egui::Rect,
    clip: egui::Rect,
    /// Its rows, each with where its ink is.
    rows: Vec<(String, egui::Rect)>,
    /// Opaque plates painted over its middle later in the frame.
    over: Vec<egui::Rect>,
    /// Texts painted on it later in the frame.
    texts_over: Vec<String>,
}

fn flat<'a>(
    shape: &'a egui::Shape,
    clip: egui::Rect,
    out: &mut Vec<(&'a egui::Shape, egui::Rect)>,
) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| flat(shape, clip, out)),
        shape => out.push((shape, clip)),
    }
}

fn seen(output: &egui::FullOutput) -> Option<Seen> {
    let mut all = Vec::new();
    for clipped in &output.shapes {
        flat(&clipped.shape, clipped.clip_rect, &mut all);
    }
    let first = all.iter().position(|(shape, _)| {
        matches!(shape, egui::Shape::Text(text) if text.galley.text().starts_with("LOCK SCRIPT"))
    })?;
    let (egui::Shape::Rect(plate), clip) = all[first - 2] else {
        panic!("no plate two before the words");
    };
    let mut rows = Vec::new();
    let mut last = first;
    for (at, (shape, _)) in all.iter().enumerate().skip(first) {
        let egui::Shape::Text(text) = shape else {
            break;
        };
        let ink = text.visual_bounding_rect();
        let inset = ink.left() - plate.rect.left();
        if !plate.rect.contains(ink.center()) || !(14.0..20.0).contains(&inset) {
            break;
        }
        rows.push((text.galley.text().to_owned(), ink));
        last = at;
    }
    let middle = plate.rect.center();
    let over = all[last + 1..]
        .iter()
        .filter_map(|(shape, clip)| match shape {
            egui::Shape::Rect(rect)
                if rect.fill.a() == 255 && rect.rect.contains(middle) && clip.contains(middle) =>
            {
                Some(rect.rect)
            }
            _ => None,
        });
    let texts_over = all[last + 1..].iter().filter_map(|(shape, _)| match shape {
        egui::Shape::Text(text) if text.visual_bounding_rect().intersects(plate.rect) => {
            Some(text.galley.text().to_owned())
        }
        _ => None,
    });
    Some(Seen {
        texts_over: texts_over.collect(),
        plate: plate.rect,
        clip,
        rows,
        over: over.collect(),
    })
}

/// The strip as an SVG, for a person to look at.
fn svg(seen: &Seen) -> String {
    let at = seen.plate;
    let mut out = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='{}' height='{}'><rect x='0' y='0' width='100%' height='100%' fill='#1b1f27' stroke='#d04040'/>",
        at.width(),
        at.height()
    );
    for (text, ink) in &seen.rows {
        let (x, y) = (ink.left() - at.left(), ink.bottom() - at.top());
        out += &format!("<text x='{x}' y='{y}' font-size='13' fill='#ddd'>{text}</text>");
    }
    out + "</svg>"
}

fn say(app: &mut QuantickApp, text: &str) {
    let now = app.active_tab().core.now.at;
    let message = Message {
        from: "lock script",
        text: text.to_owned(),
        level: Level::Block,
    };
    app.active_tab_mut().paper.say_on_strip(message, now);
}

/// An app with prices, on a context whose clock only its frames move.
fn priced() -> (QuantickApp, egui::Context) {
    let (mut app, _commands) = app_with_history(200);
    let live = trade(201);
    let tab = app.active_tab_mut();
    tab.ingest_live_trade_at(&live, live.timestamp_ms);
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    (app, ctx)
}

/// The context's clock `ahead`.
fn later(ctx: &egui::Context, ahead: std::time::Duration) {
    let id = crate::app::tests::settled_frame::frame_clock_id();
    ctx.data_mut(|data| {
        let (at, wall) = data.get_temp::<(Instant, i64)>(id).expect("pinned");
        data.insert_temp(id, (at + ahead, wall));
    });
}

fn count(app: &mut QuantickApp, source: &str) {
    let locks = &mut app.runtime.watched_locks;
    locks.watch("a.js", source, false).expect("it loads");
    locks.count("a.js", true, false).expect("it counts");
}

fn buy(app: &mut QuantickApp, tab: usize) {
    let paper = &mut app.runtime.tabs.runtime_mut(tab).paper;
    paper.send(TradeCommand::Market {
        side: quantick_engine::Side::Buy,
    });
}

fn toast(app: &QuantickApp) -> Option<String> {
    app.surfaces.toast.model_state.message().map(str::to_owned)
}

const LONG: &str = "A situação do pregão não permite nova operação: três perdas seguidas, \
    exposição já acima do previsto e a sessão da manhã terminou; aguarde a próxima, \
    reveja as anotações e só então volte a operar.";

#[test]
fn a_real_scripts_refusal_is_on_the_strip_and_no_toast_from_press_to_eight_seconds() {
    let (mut app, ctx) = priced();
    let before = run_frame(&mut app, &ctx);
    assert!(seen(&before).is_none(), "nothing counts");
    count(
        &mut app,
        &format!("lock(\"Fôlego\", {{}}, () => ({{ refuse: \"{LONG}\" }}));"),
    );
    run_frame(&mut app, &ctx);
    assert_eq!(toast(&app), None);
    buy(&mut app, 0);
    buy(&mut app, 0);
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    let strip = seen(&output).expect("said");
    println!("{}", svg(&strip));
    assert!(strip.rows[0].0.contains("×2"), "{strip:?}");
    assert_eq!(toast(&app), None, "never twice");
    assert!(strip.over.is_empty(), "{strip:?}");
    for (text, ink) in &strip.rows {
        assert!(strip.plate.contains_rect(*ink), "{text}: {strip:?}");
    }
    assert!(strip.clip.contains_rect(strip.plate), "{strip:?}");
    later(&ctx, std::time::Duration::from_millis(7_800));
    let output = run_frame(&mut app, &ctx);
    assert!(seen(&output).is_some(), "7.8 s");
    later(&ctx, std::time::Duration::from_millis(300));
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    assert!(seen(&output).is_none(), "over");
    assert!(app.active_tab().paper.is_flat(), "nothing went");
}

#[test]
fn a_background_charts_refusal_is_its_toast_with_the_market_and_no_strip_anywhere() {
    let (mut app, ctx) = priced();
    count(
        &mut app,
        "lock(\"No\", {}, () => ({ refuse: \"not now\" }));",
    );
    run_frame(&mut app, &ctx);
    let _ends = adopt_second_tab(&mut app, "ETHUSDT");
    run_frame(&mut app, &ctx);
    assert_eq!(app.runtime.tabs.active_index(), 1);
    buy(&mut app, 0);
    let output = run_frame(&mut app, &ctx);
    let words = toast(&app).expect("a toast");
    println!("{words}");
    assert!(words.starts_with("TESTUSDT"), "{words}");
    assert_eq!(words.matches("No").count(), 1, "{words}");
    assert!(seen(&output).is_none());
    app.runtime.tabs.select(0);
    run_frame(&mut app, &ctx);
    let output = run_frame(&mut app, &ctx);
    assert!(seen(&output).is_none(), "said already");
}

#[test]
fn beside_card_legend_banner_and_popup_it_covers_none_in_any_window() {
    let dir = crate::scratch::ScratchDir::new("lock-notices-independent");
    let mut wrong = Vec::new();
    for hanging in [false, true] {
        let (mut app, ctx) = if hanging {
            broken_rules(dir.path(), App::Takes)
        } else {
            priced()
        };
        app.chrome.discipline = None;
        let _slot = add_pane_indicator(&mut app, "cvd", vec![1.0; if hanging { 4 } else { 201 }]);
        if hanging {
            _ = app
                .surfaces
                .agent_popup
                .update(PopupIntent::Show(AgentPopup {
                    title: "Assistant".to_owned(),
                    message: "Look at the volume".to_owned(),
                    author: "test".to_owned(),
                }));
        } else {
            buy(&mut app, 0);
            let live = trade(202);
            let tab = app.active_tab_mut();
            tab.ingest_live_trade_at(&live, live.timestamp_ms);
            assert!(!app.active_tab().paper.is_flat(), "a position");
        }
        for (wide, high) in [
            (1400.0, 900.0),
            (900.0, 560.0),
            (640.0, 480.0),
            (420.0, 420.0),
            (360.0, 700.0),
            (640.0, 440.0),
            (640.0, 520.0),
        ] {
            let size = egui::vec2(wide, high);
            run_frame_at(&mut app, &ctx, size);
            say(&mut app, LONG);
            run_frame_at(&mut app, &ctx, size);
            let output = run_frame_sized(&mut app, &ctx, size, vec![], egui::Modifiers::NONE);
            let Some(strip) = seen(&output) else {
                wrong.push(format!("{size}: not painted"));
                continue;
            };
            let frame = &app.active_tab().focused_pane().frame;
            let chart = frame.chart_area.expect("a chart").egui();
            let mut kept = vec![("legend", frame.indicator_legend.map(|at| at.egui()))];
            for id in [CARD_AREA, BANNER_AREA, "agent_popup"] {
                let at = ctx.memory(|memory| memory.area_rect(egui::Id::unique(id)));
                kept.push((id, at));
            }
            println!("{size}: strip {:?} chart {chart:?} {kept:?}", strip.plate);
            for (name, at) in &kept {
                let at = at.unwrap_or(egui::Rect::NOTHING);
                if at.shrink(0.5).intersects(strip.plate) {
                    wrong.push(format!("{size}: covers {name}"));
                }
            }
            if strip.plate.left() < chart.left() || strip.plate.right() > chart.right() {
                wrong.push(format!("{size}: wider than its chart"));
            }
            if !strip.texts_over.is_empty() {
                wrong.push(format!("{size}: under {:?}", strip.texts_over));
            }
            println!("{size}: {} rows", strip.rows.len());
            if !hanging && strip.rows.len() > 2 && strip.plate.bottom() > chart.bottom() {
                wrong.push(format!("{size}: ends below its chart"));
            }
            if strip
                .rows
                .iter()
                .any(|(_, ink)| !strip.plate.contains_rect(*ink))
            {
                wrong.push(format!("{size}: words outside"));
            }
        }
        let card = ctx.memory(|memory| memory.area_rect(egui::Id::unique(CARD_AREA)));
        assert_eq!(card.is_some(), !hanging, "the card was up");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn it_takes_no_click_no_drag_and_no_keyboard() {
    let (mut app, ctx) = priced();
    say(&mut app, "no");
    let focus = ctx.memory(egui::Memory::focused);
    let output = run_frame(&mut app, &ctx);
    let at = seen(&output).expect("said").plate;
    let layer = ctx.layer_id_at(at.center()).expect("a layer");
    assert_eq!(layer.order, egui::Order::Background);
    let before = right_edge(&app);
    let to = at.center() + egui::vec2(200.0, 0.0);
    drag_chart(&mut app, &ctx, at.center(), to);
    let output = run_frame(&mut app, &ctx);
    assert!(seen(&output).is_some(), "still said");
    let after = right_edge(&app);
    assert!((before - after).abs() > 1.0, "{before} {after}");
    assert_eq!(ctx.memory(egui::Memory::focused), focus);
}

#[test]
fn with_two_charts_it_is_on_the_one_in_focus_and_inside_it() {
    let (mut h, _commands) = split_harness(200);
    for side in [PaneSide::Time(0), PaneSide::Flow, PaneSide::Time(0)] {
        h.state_mut().active_tab_mut().focus = side;
        h.step();
        say(h.state_mut(), LONG);
        h.step();
        let strip = seen(h.output()).expect("said");
        let chart = h.state().active_tab().pane(side).frame.chart_area;
        let chart = chart.expect("drawn").egui();
        assert!(
            chart.contains_rect(strip.plate),
            "{side:?}: {strip:?} in {chart}"
        );
        assert!(strip.over.is_empty(), "{side:?}: {strip:?}");
    }
}

/// How many strips the frame painted.
fn strips(output: &egui::FullOutput) -> usize {
    let texts = painted_text(output).into_iter();
    texts.filter(|text| text.starts_with("LOCK SCRIPT")).count()
}

/// The strip is painted once, on the chart orders go from, with nothing over it.
fn on_the_owner(h: &AppHarness, name: &str) {
    let tab = h.state().active_tab();
    let (side, pane) = (tab.focused_side(), tab.focused_pane());
    let chart = pane.frame.chart_area.expect("drawn").egui();
    let strip = seen(h.output()).unwrap_or_else(|| panic!("{name}: not painted on {side:?}"));
    println!(
        "{name}: {side:?} docked {} {chart} {strip:?}",
        pane.frame.docked
    );
    assert_eq!(strips(h.output()), 1, "{name}");
    assert!(chart.contains_rect(strip.plate), "{name}: {strip:?}");
    assert!(strip.clip.contains_rect(strip.plate), "{name}: {strip:?}");
    assert!(strip.over.is_empty(), "{name}: {strip:?}");
}

fn flow_slot(h: &AppHarness) -> u32 {
    let panes = h.state().active_tab().canvas.state.panes();
    let flow = panes.iter().find(|pane| pane.1 == PaneKind::Flow);
    flow.expect("a flow chart").0
}

/// 200 prices, a chart added by the toolbar's +, and its slot.
fn with_a_floating_chart() -> (AppHarness, u32) {
    let (app, commands) = app_with_history(200);
    // The feed stays connected for the whole test.
    let _: &mut _ = Box::leak(Box::new(commands));
    let mut h = pinned_harness(app, TEST_WINDOW);
    h.run_steps(2);
    let live = trade(201);
    let tab = h.state_mut().active_tab_mut();
    tab.ingest_live_trade_at(&live, live.timestamp_ms);
    let slot = add_chart(&mut h);
    (h, slot)
}

/// A click on the floating chart gives it the orders.
fn click_on_it(h: &mut AppHarness, slot: u32) {
    let at = grip(h.state(), slot) + egui::vec2(0.0, 120.0);
    click_at(h, at);
    h.run_steps(2);
    let side = h.state().active_tab().focused_side();
    assert_ne!(side, PaneSide::Flow, "the click gave it the focus");
}

#[test]
fn a_real_refusal_on_a_floating_chart_in_focus_is_seen_once() {
    let (mut h, slot) = with_a_floating_chart();
    click_on_it(&mut h, slot);
    count(
        h.state_mut(),
        "lock(\"No\", {}, () => ({ refuse: \"not now\" }));",
    );
    h.step();
    buy(h.state_mut(), 0);
    h.run_steps(2);
    on_the_owner(&h, "clicked");
    assert_eq!(toast(h.state()), None);
    assert!(h.state().active_tab().paper.is_flat());
    // Back to the docked chart.
    let flow = h.state().active_tab().flow_pane.frame.chart_area;
    let flow = flow.expect("drawn").egui();
    click_at(&mut h, flow.left_bottom() + egui::vec2(60.0, -60.0));
    h.run_steps(2);
    assert_eq!(h.state().active_tab().focused_side(), PaneSide::Flow);
    let output = h.output();
    assert_eq!(strips(output), 1, "it went along");
}

#[test]
fn on_a_floating_chart_it_keeps_clear_of_the_position_card() {
    let (mut h, slot) = with_a_floating_chart();
    click_on_it(&mut h, slot);
    buy(h.state_mut(), 0);
    let live = trade(202);
    let tab = h.state_mut().active_tab_mut();
    tab.ingest_live_trade_at(&live, live.timestamp_ms);
    assert!(!h.state().active_tab().paper.is_flat());
    h.run_steps(2);
    say(h.state_mut(), LONG);
    h.run_steps(2);
    on_the_owner(&h, "with a position");
    let strip = seen(h.output()).expect("said").plate;
    let card = (h.ctx).memory(|memory| memory.area_rect(egui::Id::unique(CARD_AREA)));
    let card = card.expect("the card is up");
    assert!(!card.shrink(0.5).intersects(strip), "{card} {strip}");
}

#[test]
fn a_floating_chart_that_inherits_the_orders_shows_it() {
    // The only docked chart is minimised, or it is maximised under the floating one.
    for maximised in [false, true] {
        let (mut h, _slot) = with_a_floating_chart();
        let flow = flow_slot(&h);
        h.state_mut().active_tab_mut().focus = PaneSide::Flow;
        h.step();
        say(h.state_mut(), "too far");
        h.step();
        println!("docked before: {} strips", strips(h.output()));
        let state = &mut h.state_mut().active_tab_mut().canvas.state;
        let done = if maximised {
            state.maximize(flow)
        } else {
            state.minimize(flow)
        };
        if let Err(refused) = done {
            println!("maximised {maximised}: refused, {refused:?}");
            continue;
        }
        h.run_steps(3);
        let side = h.state().active_tab().focused_side();
        assert_eq!(side == PaneSide::Flow, maximised, "{side:?}");
        if maximised {
            // The floating chart may stand over the docked one's top.
            assert_eq!(strips(h.output()), 1, "maximised");
        } else {
            on_the_owner(&h, "minimised");
        }
    }
}

#[test]
fn a_maximised_flow_chart_beside_a_focused_time_chart_leaves_it_visible() {
    let (mut h, _commands) = split_harness(200);
    let _slot = add_chart(&mut h);
    let flow = flow_slot(&h);
    h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
    h.step();
    say(h.state_mut(), "too far");
    h.step();
    let state = &mut h.state_mut().active_tab_mut().canvas.state;
    state.maximize(flow).expect("allowed");
    h.run_steps(3);
    let side = h.state().active_tab().focused_side();
    assert_ne!(side, PaneSide::Time(0), "it is put away");
    println!("the owner: {side:?}");
    assert_eq!(strips(h.output()), 1);
    if side != PaneSide::Flow {
        on_the_owner(&h, "flow maximised");
    }
    h.state_mut()
        .active_tab_mut()
        .canvas
        .state
        .restore(flow)
        .expect("back");
    h.run_steps(3);
    assert_eq!(strips(h.output()), 1, "restored");
}

/// The chart in a window the harness embeds, then brought back.
#[test]
fn popped_out_and_returned_by_its_menu_it_is_seen_once_each_time() {
    let (mut h, slot) = with_a_floating_chart();
    click_on_it(&mut h, slot);
    let press = |h: &mut AppHarness, id: String| {
        let at = drawn(h.state(), &id).unwrap_or_else(|| panic!("{id} was not drawn"));
        click_at(h, at.center());
        h.run_steps(4);
    };
    press(&mut h, format!("pane_menu.{slot}"));
    press(&mut h, format!("pane_menu.{slot}.open_in_new_window"));
    let owner = h.state().active_tab().focused_side();
    println!("popped out: {owner:?}");
    say(h.state_mut(), "too far");
    h.run_steps(2);
    if owner != PaneSide::Flow {
        on_the_owner(&h, "popped out");
    }
    press(&mut h, format!("pane_menu.{slot}"));
    press(&mut h, format!("pane_menu.{slot}.return_to_canvas"));
    say(h.state_mut(), "too far");
    h.run_steps(2);
    if h.state().active_tab().focused_side() != PaneSide::Flow {
        on_the_owner(&h, "returned");
    }
    assert_eq!(strips(h.output()), 1);
}

/// A window of its own for real: a viewport the test paints as the system would.
#[test]
fn in_a_chart_in_its_own_window_it_is_there_and_not_in_the_main_one() {
    use std::{cell::RefCell, rc::Rc};
    let (mut h, slot) = with_a_floating_chart();
    click_on_it(&mut h, slot);
    let owner = h.state().active_tab().focus;
    let mut app = h.into_state();
    let ctx = egui::Context::default();
    pin_frame_clock(&ctx);
    ctx.set_embed_viewports(false);
    let child: Rc<RefCell<Vec<egui::FullOutput>>> = Rc::default();
    let painted = Rc::clone(&child);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let root = quantick_workspace::arrangement::windows::WindowId::ROOT;
        let mut input = viewport_input(root, 1.0, egui::Pos2::ZERO, vec![]);
        input.viewport_id = viewport.ids.this;
        let size = egui::vec2(640.0, 420.0);
        input.screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let info = input.viewports.entry(viewport.ids.this).or_default();
        info.native_pixels_per_point = Some(1.0);
        info.inner_rect = input.screen_rect;
        let output = ctx.test_pass(input, |ctx| ctx.root_ui(|ui| (viewport.viewport_ui_cb)(ui)));
        painted.borrow_mut().push(output);
    });
    let mut wrong = Vec::new();
    let state = &mut app.active_tab_mut().canvas.state;
    let at = CanvasRect::new(300.0, 200.0, 640.0, 420.0);
    state.pop_out(slot, PRIMARY_MONITOR, at).expect("out");
    for (focus, name) in [(owner, "its own"), (PaneSide::Flow, "the main window's")] {
        app.active_tab_mut().focus = focus;
        for _ in 0..3 {
            run_frame(&mut app, &ctx);
        }
        say(&mut app, LONG);
        run_frame(&mut app, &ctx);
        child.borrow_mut().clear();
        let main = run_frame(&mut app, &ctx);
        let outputs = child.borrow();
        let window = outputs.last().expect("the window was painted");
        let is_owner = app.active_tab().focused_side() == owner;
        println!(
            "{name}: owner {is_owner}, main {:?}, window {:?}",
            seen(&main),
            seen(window)
        );
        if (strips(&main), strips(window)) != (usize::from(!is_owner), usize::from(is_owner)) {
            wrong.push(format!("{name}: {} {}", strips(&main), strips(window)));
        }
        if is_owner != (focus == owner) {
            wrong.push(format!("{name}: the focus is elsewhere"));
        }
        if let Some(strip) = seen(window) {
            let chart = app.active_tab().focused_pane().frame.chart_area;
            let chart = chart.expect("drawn").egui();
            if !chart.contains_rect(strip.plate) || !strip.over.is_empty() {
                wrong.push(format!("{name}: {strip:?} in {chart}"));
            }
        }
    }
    ctx.set_embed_viewports(true);
    egui::Context::set_immediate_viewport_renderer(|_, _| {
        panic!("unexpected immediate renderer after test cleanup");
    });
    assert!(wrong.is_empty(), "{wrong:#?}");
}
