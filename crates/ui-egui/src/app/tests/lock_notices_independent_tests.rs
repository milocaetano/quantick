//! Throwaway: the painted strip, from a real script to the pixels.

use quantick_control_wire::notify::AgentPopup;
use quantick_paper::plugin_api::notices::{Level, Message};
use quantick_session::paper::TradeCommand;
use quantick_ui_model::agent_popup::Intent as PopupIntent;
use quantick_ui_model::lock_strip::{BANNER_AREA, CARD_AREA};

use super::*;

/// The strip as painted.
#[derive(Debug)]
struct Seen {
    plate: egui::Rect,
    clip: egui::Rect,
    /// Its rows, each with where its ink is.
    rows: Vec<(String, egui::Rect)>,
    /// Opaque plates painted over its middle later in the frame.
    over: Vec<egui::Rect>,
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
        if !plate.rect.contains(ink.center()) {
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
    Some(Seen {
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
            if !hanging && strip.plate.bottom() > chart.bottom() {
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

/// A chart added with the toolbar's + floats over the canvas; a click makes it the
/// one orders go from.
#[test]
fn on_a_floating_chart_in_focus_it_can_be_seen() {
    let (app, _commands) = app_with_history(200);
    let mut h = pinned_harness(app, TEST_WINDOW);
    h.run_steps(2);
    let slot = super::super::floating_pane_tests::add_chart(&mut h);
    let grip = super::super::floating_pane_tests::grip(h.state(), slot);
    click_at(&mut h, grip + egui::vec2(0.0, 120.0));
    h.run_steps(2);
    let tab = h.state().active_tab();
    let side = tab.focused_side();
    assert_ne!(side, PaneSide::Flow, "the click gave it the focus");
    let chart = tab.focused_pane().frame.chart_area.expect("drawn").egui();
    say(h.state_mut(), "too far");
    h.step();
    let strip = seen(h.output()).expect("painted somewhere");
    println!("{side:?} chart {chart}: {strip:?}");
    assert!(chart.contains_rect(strip.plate), "on it: {strip:?}");
    assert!(
        strip.over.is_empty(),
        "hidden under {:?}, the strip at {:?}",
        strip.over,
        strip.plate
    );
}
