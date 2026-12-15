//! A rectangle drawn on a pane with a strategy armed on it, walked by the
//! tape from trigger to take profit, and disarmed by a timeline reset.

use super::test_support::{Silent, TestTab, tab};
use quantick_chart_interaction::pane::PaneSide;
use quantick_drawings::{ChartPoint, DrawingId, DrawingTool, RECTANGLE_TOOL_ID};
use quantick_strategy::presets::StoredPreset;
use quantick_strategy::{ArmedState, DisarmReason};
use rust_decimal::Decimal;

/// One live buy print at `price` on the tab, numbered by `id`.
fn print(tab: &mut TestTab, id: &mut u64, price: &str) {
    *id += 1;
    let trade = quantick_engine::Trade {
        agg_id: *id,
        timestamp_ms: 1_700_000_000_000 + *id as i64 * 100,
        price: Decimal::from_str_exact(price).unwrap(),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    };
    tab.ingest_live_trade_at(&trade, trade.timestamp_ms);
}

/// One Tick(50) bar: 49 prints at `open`, the fiftieth at `close`.
fn bar(tab: &mut TestTab, id: &mut u64, open: &str, close: &str) {
    for _ in 0..49 {
        print(tab, id, open);
    }
    print(tab, id, close);
}

/// A rectangle from `lo` to `hi` on `side`'s pane, across bars 0 to 30,
/// with `form` armed on it through the same call the dialog makes.
fn armed_region(
    tab: &mut TestTab,
    side: PaneSide,
    lo: f64,
    hi: f64,
    form: &StoredPreset,
) -> DrawingId {
    let rectangle = DrawingTool::by_id(RECTANGLE_TOOL_ID).expect("registered tool");
    let set = &mut tab.pane_mut(side).drawings;
    set.place(rectangle, ChartPoint::at_time(0.0, lo, None));
    set.place(rectangle, ChartPoint::at_time(30.0, hi, None));
    let drawing = set.items().last().expect("the rectangle was placed").id;
    tab.arm_strategy_instance(&mut Silent, side, drawing, form, "test".to_owned())
        .expect("the form compiles and the drawing exists");
    drawing
}

/// The whole semi-automatic loop in one place: a rectangle drawn on the
/// chart, a force-bar strategy armed on it through the same call the
/// dialog makes, and the tape walking the operation from trigger to
/// take profit. The human drew the fence; the machine pulled the
/// trigger; the simulator answered with fills the tape proves.
#[test]
fn an_armed_rectangle_fires_on_the_force_bar_inside_it() {
    let mut tab = tab();
    let mut form = StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    // The fixture's bodies are 4 points; the elephant floor is off so
    // the test exercises the band, not the floor (which has its own).
    form.min_range = "0".to_owned();
    let drawing = armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);

    let mut id = 0u64;
    // Three body-1 warmup bars inside the region: quiet, nothing fires.
    bar(&mut tab, &mut id, "100", "101");
    bar(&mut tab, &mut id, "101", "102");
    bar(&mut tab, &mut id, "102", "103");
    assert!(tab.paper.is_flat(), "warmup bars must not fire");

    // The force bar: body 4 against an average of (1+1+4)/3 = 2, closing
    // at 107 inside the region. The command queues on the close — the
    // account is no longer clean (the queued entry counts, which is
    // exactly what stops a second instance stacking on the same bar) —
    // but nothing has filled yet.
    bar(&mut tab, &mut id, "103", "107");
    assert!(
        !tab.paper.is_flat(),
        "the queued entry occupies the account before it fills"
    );
    assert!(
        matches!(
            tab.anchors_on(PaneSide::Flow)
                .expect("the pane has held a strategy")
                .for_drawing(drawing)
                .expect("instance")
                .armed
                .state(),
            ArmedState::Fired { .. }
        ),
        "a market order fills on the *next* print, exactly like a hand"
    );
    // …and the next print fills it.
    print(&mut tab, &mut id, "107.5");
    assert_eq!(
        tab.anchors_on(PaneSide::Flow)
            .expect("the pane has held a strategy")
            .for_drawing(drawing)
            .expect("instance")
            .armed
            .state(),
        &ArmedState::InPosition,
        "the entry met the tape at the print after the trigger"
    );

    // Take profit = close 107 + 1× range 4 = 111: a print at the level
    // closes the operation.
    print(&mut tab, &mut id, "111");
    assert!(
        tab.paper.is_flat(),
        "the projected take profit closed the operation"
    );

    // The completion bar: the one-shot instance walks to done and holds
    // fire forever after.
    for _ in 0..48 {
        print(&mut tab, &mut id, "108");
    }
    let instance = tab
        .anchors_on(PaneSide::Flow)
        .expect("the pane has held a strategy")
        .for_drawing(drawing)
        .expect("the instance still rides the drawing");
    assert_eq!(
        instance.armed.state(),
        &ArmedState::Done,
        "one shot per arming: after the round trip the instance is done"
    );
}

/// The safety sweeps are wired, not just written: a rebuilt timeline
/// disarms every instance with the reset's own reason on the badge.
#[test]
fn a_timeline_reset_disarms_the_armed_instances_by_name() {
    let mut tab = tab();
    let form = StoredPreset::starting_point(quantick_engine::Side::Sell);
    let drawing = armed_region(&mut tab, PaneSide::Flow, 100.0, 110.0, &form);

    tab.reset_market_state(true);

    let instance = tab
        .anchors_on(PaneSide::Flow)
        .expect("the pane has held a strategy")
        .for_drawing(drawing)
        .expect("still attached");
    assert_eq!(
        instance.armed.state(),
        &ArmedState::Disarmed {
            reason: DisarmReason::TimelineReset
        },
        "a judgement armed on the old timeline must not carry into the new one"
    );
}
