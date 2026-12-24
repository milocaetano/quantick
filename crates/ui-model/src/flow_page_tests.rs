//! The page as a table: what each row sends, and that no press of any row
//! leaves the pane with nothing on it.

use super::*;
use quantick_layers::blocks;
use serde_json::json;

const AT: (u64, u64) = (7, 3);
const VIEWS: [LaneView; 3] = [LaneView::Beside, LaneView::CandlesOnly, LaneView::TapeOnly];

fn look(name: Option<&str>, worn: bool) -> Look {
    Look {
        name: name.map(str::to_owned),
        worn,
    }
}

fn side(looks: Vec<Look>) -> SideFacts {
    let on = Layer {
        on: true,
        blocked: None,
    };
    SideFacts {
        bubbles: on,
        l2: on,
        size: Some(1.0),
        looks,
        look_worn: "wide".to_owned(),
    }
}

fn facts(tick_chart: bool, view: LaneView) -> Facts {
    Facts {
        tick_chart,
        view,
        shown: view,
        held: false,
        tape: side(vec![look(Some("wide"), true), look(Some("dense"), false)]),
        trail: side(vec![look(None, true), look(Some("spheres"), false)]),
        heat: Heat {
            colours: Some(HeatColours::Bluish),
            smooth: true,
            lights: Some(false),
        },
        saved_for: Some("ASSET".to_owned()),
    }
}

fn rows(page: &Page) -> impl Iterator<Item = (&'static str, &Row)> {
    (page.blocks.iter()).flat_map(|block| block.rows.iter().map(|row| (block.title, row)))
}

fn find<'a>(page: &'a Page, block: &str, label: &str) -> &'a Row {
    rows(page)
        .find(|(title, row)| *title == block && row.label == label)
        .map(|(_, row)| row)
        .unwrap_or_else(|| panic!("no row {block} / {label}"))
}

#[test]
fn each_press_sends_its_one_named_call() {
    let address = json!({"tab_id": "7", "pane_id": "3"});
    let with = |extra: serde_json::Value| {
        let mut input = address.clone();
        input
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        input
    };
    for (act, id, input) in [
        (
            Act::Layer(ChartLayer::TapeHeatmap, false),
            "layers.visibility.set",
            with(json!({"layer_id": "tape_heatmap", "visible": false})),
        ),
        (
            Act::Layer(ChartLayer::Bubbles, true),
            "layers.visibility.set",
            with(json!({"layer_id": "bubbles", "visible": true})),
        ),
        (
            Act::Size(LaneSide::Tape, 1.5),
            "orderflow.bubbles.size.set",
            with(json!({"target": "tape", "scale": "1.5"})),
        ),
        (
            Act::Size(LaneSide::Trail, 0.25),
            "orderflow.bubbles.size.set",
            with(json!({"target": "candle", "scale": "0.25"})),
        ),
        (
            Act::ShowTrail(false),
            "orderflow.tape.view.set",
            with(json!({"view": "tape"})),
        ),
        (
            Act::Look(LaneSide::Tape, Some("wide".to_owned())),
            "orderflow.bubbles.preset.apply",
            with(json!({"preset": "wide"})),
        ),
        (
            Act::Look(LaneSide::Trail, Some("spheres".to_owned())),
            "orderflow.bubbles.tick.set",
            with(json!({"preset": "spheres"})),
        ),
        (
            Act::Look(LaneSide::Trail, None),
            "orderflow.bubbles.tick.set",
            with(json!({"preset": null})),
        ),
    ] {
        let call = act.clone().call(AT, LaneView::Beside).expect("a call");
        assert_eq!(call.id, id, "{act:?}");
        assert_eq!(call.input, input, "{act:?}");
    }
}

/// The Trail switch follows the header's rule: it never hides the last side.
#[test]
fn the_trail_switch_never_leaves_the_pane_empty() {
    for (view, show, sent) in [
        (LaneView::Beside, false, Some("tape")),
        (LaneView::Beside, true, None),
        (LaneView::TapeOnly, true, Some("beside")),
        (LaneView::TapeOnly, false, None),
        (LaneView::CandlesOnly, false, None),
        (LaneView::CandlesOnly, true, None),
    ] {
        let call = Act::ShowTrail(show).call(AT, view);
        let view_sent = call.as_ref().map(|call| call.input["view"].clone());
        assert_eq!(view_sent, sent.map(|view| json!(view)), "{view:?} {show}");
    }
}

/// Every switch on the page, pressed from every view on both bar types:
/// only the Trail switch moves the view, and never to nothing; a row that
/// could not act says why instead.
#[test]
fn no_switch_on_the_page_empties_the_screen() {
    for (tick_chart, view) in [false, true]
        .into_iter()
        .flat_map(|tick| VIEWS.map(|v| (tick, v)))
    {
        let page = page(&facts(tick_chart, view));
        for (block, row) in rows(&page) {
            let Control::Switch { on, turns } = row.control else {
                continue;
            };
            let at = format!("{block} / {} on {view:?}", row.label);
            let mut calls = turns.act(!on).calls(AT, view);
            let call = calls.pop();
            match turns {
                Turn::Layer(_) | Turn::Smooth => {
                    assert!(call.is_some_and(|call| call.input.get("view").is_none()))
                }
                Turn::Trail if view == LaneView::CandlesOnly => {
                    assert!(call.is_none() && row.off.is_some(), "{at}");
                }
                Turn::Trail => assert!(call.is_some() && row.off.is_none(), "{at}"),
            }
        }
    }
}

#[test]
fn the_trail_rows_say_why_they_wait_for_tick_bars() {
    for (tick_chart, view, off, note) in [
        (true, LaneView::Beside, false, false),
        (false, LaneView::Beside, true, true),
        (false, LaneView::TapeOnly, true, false),
        (true, LaneView::TapeOnly, true, false),
    ] {
        let page = page(&facts(tick_chart, view));
        let at = format!("tick {tick_chart}, {view:?}");
        for label in ["Bubble size", "Bubble style"] {
            assert_eq!(
                find(&page, "TRAIL", label).off,
                off.then_some(if view == LaneView::TapeOnly && tick_chart {
                    HIDDEN_SIDE
                } else {
                    TICK_BARS_ONLY
                }),
                "{at}: {label}"
            );
        }
        let style = find(&page, "TAPE", "Bubble style");
        assert_eq!(
            style.note.is_some(),
            note,
            "{at}: the note is there only when true"
        );
    }
}

#[test]
fn a_look_worn_outside_the_offer_is_named_and_the_scope_line_follows_saving() {
    let mut facts = facts(true, LaneView::Beside);
    let current = |facts: &Facts| match &find(&page(facts), "TAPE", "Bubble style").control {
        Control::Pictures { current, .. } => current.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(current(&facts), None);
    facts.tape.looks[0].worn = false;
    facts.tape.look_worn = "mine".to_owned();
    assert_eq!(current(&facts).as_deref(), Some("mine"));
    assert!(page(&facts).scope.contains("saved for ASSET"));
    facts.saved_for = None;
    assert!(page(&facts).scope.contains("Saving is off"));
}

/// One block of rows serves both sides: the same labels in the same order,
/// and after them the one row only the live Tape has.
#[test]
fn both_sides_have_the_same_rows_and_a_tape_pick_needs_a_name() {
    let page = page(&facts(true, LaneView::Beside));
    let labels = |block: &Block, skip| -> Vec<_> {
        (block.rows.iter().skip(skip).map(|row| row.label)).collect()
    };
    let mut tape = labels(&page.blocks[0], 0);
    assert_eq!(tape.pop(), Some("Smooth live L2"));
    assert_eq!(tape, labels(&page.blocks[1], 1));
    assert_eq!(
        Act::Look(LaneSide::Tape, None).call(AT, LaneView::Beside),
        None
    );
}

/// A size the slider only shows is never sent: off the grid or on it, the
/// page open sends nothing until a drag lands on another step.
#[test]
fn a_size_is_sent_only_when_a_drag_lands_on_another_step() {
    for from in [1.37_f32, 0.9, 1.3, 1.55, 2.85, 1.0] {
        assert_eq!(sized(LaneSide::Tape, from, from), None, "{from}");
    }
    assert_eq!(
        sized(LaneSide::Tape, 1.37, 1.36),
        Some(Act::Size(LaneSide::Tape, 1.35))
    );
    assert_eq!(
        sized(LaneSide::Trail, 1.0, 1.012),
        None,
        "the step it is on"
    );
    let Some(Act::Size(_, to)) = sized(LaneSide::Trail, 1.0, 1.56) else {
        panic!("a new step is a press");
    };
    assert_eq!(sized(LaneSide::Trail, to, to), None, "and it settles there");
}

/// While the market holds the Tape away only the Trail shows: the Tape's
/// rows and Show Trail wait, as the header's own switches do.
#[test]
fn a_market_hold_greys_the_tapes_rows_and_the_trail_switch() {
    let mut facts = facts(true, LaneView::Beside);
    (facts.shown, facts.held) = (LaneView::CandlesOnly, true);
    let page = page(&facts);
    for (title, row) in rows(&page) {
        let waits = title == "TAPE" || row.label == "Show Trail (candles)";
        let why = waits.then_some(MARKET_HOLDS_TAPE);
        assert_eq!(row.off, why, "{title} {}", row.label);
    }
}

#[test]
fn a_hidden_sides_switches_blame_the_view_and_a_shown_ones_the_feed() {
    let mut facts = facts(true, LaneView::TapeOnly);
    for own in [&mut facts.tape, &mut facts.trail] {
        (own.bubbles.blocked, own.l2.blocked) = (Some(blocks::NO_BOOK), Some(blocks::NO_BOOK));
    }
    let page = page(&facts);
    for label in ["Bubbles", "L2 (order book)"] {
        assert_eq!(find(&page, "TRAIL", label).off, Some(HIDDEN_SIDE));
        assert_eq!(find(&page, "TAPE", label).off, Some(NOT_ON_THIS_FEED));
    }
}

#[test]
fn a_blocked_layer_is_told_in_its_own_reason_never_as_the_feeds() {
    let tick_bars = LayerBlock::new("candle_aggression_requires_tick_bars", "");
    let prices = LayerBlock::new("candle_aggression_requires_native_prices", "");
    for (block, why) in [
        (blocks::NO_BOOK, NOT_ON_THIS_FEED),
        (blocks::NO_TRADED_VOLUME, NOT_ON_THIS_FEED),
        (blocks::NO_BOOK_AND_NO_VOLUME, NOT_ON_THIS_FEED),
        (tick_bars, TICK_BARS_ONLY),
        (prices, WAITING_FOR_TRADES),
        (blocks::TAPE_OFF, HIDDEN_SIDE),
        (blocks::TAPE_ONLY_CANDLES, HIDDEN_SIDE),
        (blocks::NATIVE_TAPE_NEEDS_VOLUME_DOTS, NOT_NOW),
    ] {
        let mut facts = facts(false, LaneView::Beside);
        facts.trail.bubbles.blocked = Some(block);
        let page = page(&facts);
        assert_eq!(
            find(&page, "TRAIL", "Bubbles").off,
            Some(why),
            "{}",
            block.code
        );
        let style = find(&page, "TAPE", "Bubble style");
        assert_eq!(style.note, None, "no dots on the Trail to follow it");
    }
}

const COLOURS: &str = "L2 COLOURS · Tape and Trail together";

/// The pictures of the colours on the dark ground or, `white`, the white.
fn colour_pictures(page: &Page, white: bool) -> Vec<Picture> {
    let label = if white { "On white" } else { "On dark" };
    match &find(page, COLOURS, label).control {
        Control::Pictures { pictures, .. } => pictures.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_l2_colours_are_one_block_for_both_sides_and_smoothing_is_the_tapes() {
    let page = page(&facts(true, LaneView::Beside));
    let smooth = find(&page, "TAPE", "Smooth live L2");
    let turns = Turn::Smooth;
    assert_eq!(smooth.control, Control::Switch { on: true, turns });
    assert!(rows(&page).all(|(title, row)| title == "TAPE" || row.label != "Smooth live L2"));
    assert!(rows(&page).all(|(_, row)| row.label != "White ground"));
}

/// Every look is offered on the dark ground and on the white, each picture
/// on its own ground whatever the pane wears, and one picture is marked: the
/// colours worn on the ground worn.
#[test]
fn every_look_is_offered_on_each_ground_and_the_pair_worn_is_the_one_marked() {
    for lights in [Some(false), Some(true), None] {
        let mut facts = facts(true, LaneView::Beside);
        facts.heat.lights = lights;
        let page = page(&facts);
        let mut worn = Vec::new();
        for white in [false, true] {
            let offered = colour_pictures(&page, white);
            let looks: Vec<_> = offered.iter().map(|it| it.what.clone()).collect();
            let all = HeatColours::ALL.iter();
            let every: Vec<_> = all.map(|&look| Pictured::Colours(look, white)).collect();
            assert_eq!(looks, every);
            for it in offered {
                assert_eq!((it.what.lit(false), it.what.lit(true)), (white, white));
                worn.extend(it.worn.then_some(it.what));
            }
        }
        let on_white = lights == Some(true);
        assert_eq!(worn, [Pictured::Colours(HeatColours::Bluish, on_white)]);
        assert_eq!(find(&page, COLOURS, "On dark").off, None);
        let greyed = find(&page, COLOURS, "On white").off;
        assert_eq!(greyed.is_some(), lights.is_none(), "{lights:?}");
    }
    let style = Pictured::Style(LaneSide::Tape, None);
    assert_eq!((style.lit(false), style.lit(true)), (false, true));
}

/// The lamp beside the colours; no other block has a picture beside it.
fn lamp_of(page: &Page) -> Option<Picture> {
    let mut beside = page.blocks.iter().filter_map(|block| {
        let aside = block.aside.clone()?;
        assert_eq!(block.title, COLOURS);
        Some(aside)
    });
    beside.next()
}

/// The lamp shows the ground worn and a press flips the ground alone: twice
/// is back at the start, and the colours framed stay the colours.
#[test]
fn the_lamp_flips_the_ground_and_keeps_the_colours() {
    let mut facts = facts(true, LaneView::Beside);
    for colours in HeatColours::ALL {
        facts.heat.colours = Some(*colours);
        let start = facts.heat.lights;
        for _ in 0..2 {
            let on = facts.heat.lights == Some(true);
            let page = page(&facts);
            let lamp = lamp_of(&page).expect("a lamp");
            assert_eq!((&lamp.what, lamp.worn), (&Pictured::Lamp(on), on));
            assert_eq!(lamp.label, if on { "Light on" } else { "Light off" });
            let framed: Vec<_> = [false, true]
                .into_iter()
                .flat_map(|white| colour_pictures(&page, white))
                .filter(|it| it.worn)
                .map(|it| it.what)
                .collect();
            assert_eq!(framed, [Pictured::Colours(*colours, on)]);
            let calls = lamp.act.clone().calls(AT, LaneView::Beside);
            assert_eq!(calls.len(), 1, "the ground alone");
            assert_eq!(calls[0].id, "orderflow.settings.lights.set");
            assert_eq!(calls[0].input["on"], !on);
            facts.heat.lights = Some(!on);
        }
        assert_eq!(facts.heat.lights, start, "two presses are none");
    }
    // One ground, no lamp: the On white row says why.
    facts.heat.lights = None;
    assert_eq!(lamp_of(&page(&facts)), None);
}

/// A press sends the colours and its picture's ground, and nothing else; in
/// a theme with one ground, the colours alone.
#[test]
fn a_press_sends_the_colours_and_the_ground_of_its_picture() {
    let (look, ground) = (
        "orderflow.heatmap.look.set",
        "orderflow.settings.lights.set",
    );
    for lights in [Some(false), Some(true), None] {
        let mut facts = facts(true, LaneView::Beside);
        facts.heat.lights = lights;
        let page = page(&facts);
        for white in [false, true] {
            for it in colour_pictures(&page, white) {
                let Pictured::Colours(colours, _) = it.what else {
                    panic!("{:?}", it.what);
                };
                let calls = it.act.calls(AT, LaneView::Beside);
                assert_eq!(calls[0].id, look);
                assert_eq!(calls[0].input["colours"], colours.name());
                assert_eq!(calls[0].input["model"], json!(null), "the model is kept");
                assert_eq!(calls.len(), 1 + usize::from(lights.is_some()));
                if let Some(call) = calls.get(1) {
                    assert_eq!(call.id, ground);
                    assert_eq!(call.input["on"], white);
                }
            }
        }
    }
    let calls = Act::Smooth(false).calls(AT, LaneView::Beside);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].id, look);
}

#[test]
fn colours_the_app_config_defines_are_named_when_no_picture_is_them() {
    let mut facts = facts(true, LaneView::Beside);
    facts.heat.colours = None;
    let page = page(&facts);
    // Named on the row of the ground worn, and no picture is framed.
    for (label, named) in [("On dark", Some(APP_CONFIG_COLOURS)), ("On white", None)] {
        let Control::Pictures {
            current, pictures, ..
        } = &find(&page, COLOURS, label).control
        else {
            panic!("pictures");
        };
        assert_eq!(current.as_deref(), named, "{label}");
        assert!(pictures.iter().all(|it| !it.worn), "{label}");
    }
}

#[test]
fn smoothing_waits_with_its_side_its_feed_and_its_l2() {
    let smooth = |facts: &Facts| find(&page(facts), "TAPE", "Smooth live L2").off;
    let mut shown = facts(true, LaneView::Beside);
    assert_eq!(smooth(&shown), None);
    shown.tape.l2.on = false;
    assert_eq!(smooth(&shown), Some(L2_OFF));
    shown.tape.l2.blocked = Some(blocks::NO_BOOK);
    assert_eq!(smooth(&shown), Some(NOT_ON_THIS_FEED));
    assert_eq!(
        smooth(&facts(true, LaneView::CandlesOnly)),
        Some(HIDDEN_SIDE)
    );
    let mut held = facts(true, LaneView::Beside);
    (held.shown, held.held) = (LaneView::CandlesOnly, true);
    assert_eq!(smooth(&held), Some(MARKET_HOLDS_TAPE));
}
