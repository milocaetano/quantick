//! The arm gate: which drawings may carry a strategy, and the sentence a
//! refusal reads as.

use super::*;
use crate::{ChartPoint, DRAWING_TOOLS};

fn tool(id: &str) -> DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .expect("the tool is registered")
}

/// A two-anchor drawing of `tool_id` over bars 0.5 … 1.5, and its id.
fn placed(tool_id: &str) -> (Drawings<DrawingTool>, DrawingId) {
    let mut drawings = Drawings::default();
    let tool = tool(tool_id);
    drawings.place(tool, ChartPoint::at_time(0.5, 40.0, Some(1_000)));
    drawings.place(tool, ChartPoint::at_time(1.5, 60.0, Some(2_000)));
    let id = drawings.items()[0].id;
    (drawings, id)
}

/// A region is active across its drawn span; past the right anchor only an
/// extended rectangle stays active, so a strategy riding it holds rather
/// than fires there (`quantick_strategy::armed` owns the hold).
#[test]
fn only_an_extended_region_stays_active_past_its_drawn_end() {
    for (extend_right, slot, active) in [
        (false, 1, true),
        (false, 3, false),
        (true, 3, true),
        (true, 300, true),
    ] {
        let mut drawings = Drawings::default();
        let rectangle = tool(RECTANGLE_TOOL_ID);
        drawings.place(rectangle, ChartPoint::at(0.0, 100.0));
        drawings.place(rectangle, ChartPoint::at(2.0, 110.0));
        let id = drawings.items()[0].id;
        let payload = drawings.items_mut()[0].payload.as_any_mut();
        let payload = payload
            .downcast_mut::<RectanglePayload>()
            .expect("rectangle");
        payload.extend_right = extend_right;
        assert_eq!(
            region_at(&drawings, id, slot),
            Some((100.0, 110.0, active)),
            "extend_right {extend_right}, slot {slot}"
        );
    }
}

#[test]
fn a_price_rectangle_that_covers_the_next_bar_arms() {
    let (drawings, id) = placed(RECTANGLE_TOOL_ID);
    assert_eq!(check_arm(&drawings, id, 1), Ok(()));
}

#[test]
fn a_missing_drawing_and_another_shape_are_refused_in_words() {
    let (drawings, id) = placed(RECTANGLE_TOOL_ID);
    let gone = DrawingId(id.0 + 1);
    assert_eq!(
        check_arm(&drawings, gone, 1)
            .err()
            .map(|error| error.to_string()),
        Some("the drawing is gone".to_owned())
    );
    assert_eq!(check_arm(&drawings, gone, 1), Err(ArmError::Gone));
    let (lines, line) = placed("trend-line");
    assert_eq!(
        check_arm(&lines, line, 1)
            .err()
            .map(|error| error.to_string()),
        Some("only price-band rectangles carry strategies".to_owned())
    );
}

#[test]
fn a_hidden_or_ended_region_is_refused_with_the_fix() {
    let (mut drawings, id) = placed(RECTANGLE_TOOL_ID);
    let ended = check_arm(&drawings, id, 5).expect_err("the span ends at bar 1.5");
    assert_eq!(ended, ArmError::NeverFires);
    assert!(
        ended
            .to_string()
            .starts_with("the region ends before the next bar")
    );
    drawings.set_hidden_at(0, true);
    assert_eq!(
        check_arm(&drawings, id, 1)
            .err()
            .map(|error| error.to_string()),
        Some("unhide the drawing first \u{2014} an armed region stays visible".to_owned())
    );
}

/// Every reason a region cannot honestly be tested is one rule, and both
/// readers of it must agree: the gate shuts on it and the badge prints
/// the word. `off_series` used to shut the gate in silence — the bot
/// paused and the badge went on reading a bare "armed" — which is how a
/// trader watches a setup go by with nothing on the chart to explain it.
#[test]
fn every_paused_region_has_a_word_for_the_badge_and_shuts_the_gate() {
    let rectangle = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == RECTANGLE_TOOL_ID)
        .expect("the rectangle tool is registered");
    let mut drawings_store = Drawings::<DrawingTool>::default();
    drawings_store.place(rectangle, ChartPoint::at(0.0, 100.0));
    drawings_store.place(rectangle, ChartPoint::at(30.0, 110.0));

    // Nothing wrong: no word, and the gate is open.
    assert_eq!(region_pause(&drawings_store.items()[0], false), None);

    // Each fault in turn, most actionable first.
    /// One way a drawing can lose its footing, and the word it is owed.
    type Fault = (fn(&mut Drawing<DrawingTool>), &'static str);
    let cases: [Fault; 3] = [
        (
            |drawing| drawing.foreign_market = true,
            "region on another market — paused",
        ),
        (
            |drawing| drawing.off_series = true,
            "region off its series — paused",
        ),
        (|drawing| drawing.hidden = true, "region hidden — paused"),
    ];
    for (break_it, word) in cases {
        let mut store = Drawings::<DrawingTool>::default();
        store.place(rectangle, ChartPoint::at(0.0, 100.0));
        store.place(rectangle, ChartPoint::at(30.0, 110.0));
        break_it(&mut store.items_mut()[0]);
        assert_eq!(
            region_pause(&store.items()[0], false),
            Some(word),
            "the badge is owed a word for this one"
        );
    }

    // "Hide all" is the same pause reached from the toolbar.
    assert_eq!(
        region_pause(&drawings_store.items()[0], true),
        Some("region hidden — paused")
    );

    // The gate half of "one rule, two readers": whenever there is a
    // word, `strategy_region` refuses — so the badge can never paint a
    // running bot over a region every bar is being refused against.
    let mut drawings = Drawings::<DrawingTool>::default();
    drawings.place(rectangle, ChartPoint::at(0.0, 100.0));
    drawings.place(rectangle, ChartPoint::at(30.0, 110.0));
    let id = drawings.items()[0].id;
    assert!(
        region_at(&drawings, id, 5).is_some(),
        "nothing wrong: the region is testable"
    );
    for break_it in [
        (|drawing: &mut Drawing<DrawingTool>| drawing.foreign_market = true) as fn(&mut _),
        |drawing: &mut Drawing<DrawingTool>| drawing.off_series = true,
        |drawing: &mut Drawing<DrawingTool>| drawing.hidden = true,
    ] {
        let index = drawings.index_of(id).expect("drawing lives");
        let mut drawing = drawings.items()[index].clone();
        break_it(&mut drawing);
        let word = region_pause(&drawing, false);
        drawings.items_mut()[index] = drawing;
        assert!(word.is_some(), "this fault owes the badge a word");
        assert!(
            region_at(&drawings, id, 5).is_none(),
            "and shuts the gate: {word:?}"
        );
        // Put it back for the next fault.
        let index = drawings.index_of(id).expect("drawing lives");
        drawings.items_mut()[index].foreign_market = false;
        drawings.items_mut()[index].off_series = false;
        drawings.items_mut()[index].hidden = false;
    }
}
