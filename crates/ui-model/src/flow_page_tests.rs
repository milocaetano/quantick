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
            let call = turns.act(!on).call(AT, view);
            match turns {
                Turn::Layer(_) => {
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
        Control::Looks { current, .. } => current.clone(),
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

/// One block of rows serves both sides: the same labels in the same order.
#[test]
fn both_sides_have_the_same_rows_and_a_tape_pick_needs_a_name() {
    let page = page(&facts(true, LaneView::Beside));
    let labels = |block: &Block, skip| -> Vec<_> {
        (block.rows.iter().skip(skip).map(|row| row.label)).collect()
    };
    assert_eq!(labels(&page.blocks[0], 0), labels(&page.blocks[1], 1));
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
