use super::*;

fn capture(pairs: &[(&str, &str)]) -> HookValues {
    HookValues::capture(&CapturedInputs::from_pairs(&[("harness.rs", HOOKS)], pairs))
}

#[test]
fn every_strategy_demo_token_names_its_scene_and_a_typo_stages_nothing() {
    for (token, scene) in [
        ("1", Some(StrategyDemoMode::Armed)),
        ("armed", Some(StrategyDemoMode::Armed)),
        (" popup ", Some(StrategyDemoMode::Popup)),
        ("alarm", Some(StrategyDemoMode::AlarmPopup)),
        ("alarm-sounds", Some(StrategyDemoMode::AlarmSounds)),
        ("alarm-badge", Some(StrategyDemoMode::AlarmBadge)),
        ("ended-badge", Some(StrategyDemoMode::EndedBadge)),
        ("paused-badge", Some(StrategyDemoMode::PausedBadge)),
        ("Popup", None),
        ("0", None),
        ("", None),
    ] {
        let values = capture(&[("QUANTICK_STRATEGY_DEMO", token)]);
        assert_eq!(values.strategy_demo(), scene, "{token:?}");
    }
}

/// The panes open different menus, so the scripted right-click names one —
/// and refuses anything it does not recognise, since opening the wrong
/// pane's menu photographs a defect that is not there.
#[test]
fn every_context_menu_token_names_its_pane_or_opens_nothing() {
    use ContextMenuPane::{Axis, Chart, Columns, Indicator, Tape, Time};
    for (token, pane, layers) in [
        ("chart", Some(Chart), false),
        ("candles", Some(Chart), false),
        ("chart-layers", Some(Chart), true),
        ("CHART-LAYERS", Some(Chart), true),
        ("tape", Some(Tape), false),
        (" LANE ", Some(Tape), false),
        ("axis", Some(Axis), false),
        ("scale", Some(Axis), false),
        ("time", Some(Time), false),
        ("clock", Some(Time), false),
        ("indicator", Some(Indicator), false),
        ("study", Some(Indicator), false),
        ("columns", Some(Columns), false),
        ("tiem", None, false),
        ("legend", None, false),
        ("", None, false),
        ("1", None, false),
        ("both", None, false),
    ] {
        let values = capture(&[("QUANTICK_CONTEXT_MENU", token)]);
        assert_eq!(values.context_menu(), pane, "{token:?}");
        assert_eq!(values.context_menu_layers_owed(), layers, "{token:?}");
    }
}

#[test]
fn every_venue_history_token_names_its_frame() {
    for (token, frame) in [
        ("1", Some(VenueHistoryDemo::Complete)),
        ("partial", Some(VenueHistoryDemo::Partial)),
        ("complete", None),
        ("", None),
    ] {
        let values = capture(&[("QUANTICK_VENUE_HISTORY_DEMO", token)]);
        assert_eq!(values.venue_history_demo(), frame, "{token:?}");
    }
}

/// Fractions of the candles' pane, so `0.5,0.5` frames the same place
/// whatever the window size; a typo photographs nothing rather than the
/// wrong place.
#[test]
fn a_pointer_fraction_outside_the_canvas_is_refused() {
    for (value, parked) in [
        ("0.25, 0.75", Some([0.25, 0.75])),
        ("0,1", Some([0.0, 1.0])),
        ("0.5", None),
        ("2,0.5", None),
        ("-0.1,0.5", None),
        ("half,half", None),
        ("", None),
    ] {
        let values = capture(&[("QUANTICK_POINTER", value)]);
        assert_eq!(values.pointer(), parked, "{value:?}");
    }
}

/// A count hook asks for a whole number above zero; zero asks for nothing.
#[test]
fn the_count_hooks_refuse_zero_and_arm_their_budgets() {
    for (value, owed) in [
        ("3", Some(3)),
        (" 2 ", Some(2)),
        ("0", None),
        ("-1", None),
        ("x", None),
    ] {
        let values = capture(&[
            ("QUANTICK_LOAD_OLDER", value),
            ("QUANTICK_LOAD_OLDER_CANDLES", value),
            ("QUANTICK_REPLAY_RESTART_AFTER", value),
        ]);
        assert_eq!(values.load_older_pages(), owed, "{value:?}");
        assert_eq!(values.load_older_candle_spans(), owed, "{value:?}");
        assert_eq!(values.replay_restart_after(), owed, "{value:?}");
        assert_eq!(
            values.load_older_remaining().map(|(_, frames)| frames),
            owed.map(|_| LOAD_OLDER_HOOK_FRAMES),
            "{value:?}"
        );
    }
}

/// An ending is named by its own log token; an unknown one raises no note.
#[test]
fn the_history_note_names_an_ending_or_raises_nothing() {
    for end in CampaignEnd::ALL {
        let values = capture(&[("QUANTICK_HISTORY_NOTE", end.action())]);
        assert_eq!(values.history_note_ending(), Some(end), "{}", end.action());
    }
    let values = capture(&[("QUANTICK_HISTORY_NOTE", "no_such_ending")]);
    assert_eq!(values.history_note_ending(), None);
}

#[test]
fn a_budgeted_hook_gives_up_on_the_frame_after_its_last() {
    let mut values = HookValues::default();
    values.arm_load_older(2, 1);
    assert!(!values.spend_load_older_frame().gave_up, "the last frame");
    assert!(
        values.spend_load_older_frame().gave_up,
        "the budget is finite"
    );
    assert_eq!(values.load_older_pages(), None, "and it disarmed");
    values.arm_history_note(CampaignEnd::ALL[0], 0);
    assert!(values.spend_history_note_frame().gave_up);
    assert_eq!(values.history_note_ending(), None);
}

#[test]
fn a_page_that_went_out_costs_a_page_and_no_budget() {
    let mut values = HookValues::default();
    values.arm_load_older(2, 10);
    values.load_older_page_sent();
    assert_eq!(
        values.load_older_remaining(),
        Some((1, 10)),
        "one still owed, on the same budget"
    );
    values.load_older_page_sent();
    assert_eq!(values.load_older_remaining(), None, "both pages asked for");
    let mut values = capture(&[("QUANTICK_LOAD_OLDER_CANDLES", "2")]);
    values.load_older_candles_span_sent();
    assert_eq!(values.load_older_candle_spans(), Some(1));
    values.load_older_candles_span_sent();
    assert_eq!(values.load_older_candle_spans(), None);
}

/// One-shot hooks fire once; `QUANTICK_LAYOUT_PICKER=0` is off, as `1` is
/// on, and a staging word stages.
#[test]
fn one_shot_hooks_are_taken_once() {
    let mut values = capture(&[
        ("QUANTICK_LAYOUT_PICKER", "pick=charts-2"),
        ("QUANTICK_WINDOW_MENU", "toolbar"),
        ("QUANTICK_BARS_MENU", "1"),
        ("QUANTICK_DISCIPLINE", "card"),
        ("QUANTICK_DEAL_RECORDING", "menu"),
    ]);
    assert_eq!(
        values.take_layout_picker().as_deref(),
        Some("pick=charts-2")
    );
    assert!(values.take_window_menu_toolbar());
    assert!(values.take_bars_menu());
    assert!(values.take_discipline_card());
    assert!(values.take_deal_recording_menu());
    assert_eq!(values.take_layout_picker(), None);
    assert!(!values.take_window_menu_toolbar());
    assert!(!values.take_bars_menu());
    assert!(!values.take_discipline_card());
    assert!(!values.take_deal_recording_menu());
    for refused in ["0", ""] {
        let mut values = capture(&[("QUANTICK_LAYOUT_PICKER", refused)]);
        assert_eq!(values.take_layout_picker(), None, "{refused:?}");
    }
    let values = capture(&[("QUANTICK_DEAL_RECORDING", "on")]);
    assert_eq!(values.deal_recording_default(), Some(true));
}

/// The chart click lands high and left of the candles' segment, the tape's
/// in the middle of its own, and a canvas with no lane has no tape to open.
#[test]
fn the_scripted_click_lands_inside_the_segment_it_names() {
    let (min, size) = ([0.0, 0.0], [1200.0, 400.0]);
    for (pane, divider, expected) in [
        (ContextMenuPane::Tape, Some(600.0), Some([900.0, 200.0])),
        (ContextMenuPane::Tape, None, None),
        (ContextMenuPane::Chart, Some(600.0), Some([100.0, 80.0])),
        (ContextMenuPane::Chart, None, Some([200.0, 80.0])),
        (
            ContextMenuPane::Indicator,
            Some(600.0),
            Some([100.0, 200.0]),
        ),
    ] {
        assert_eq!(
            context_menu_canvas_position(pane, min, size, divider),
            expected,
            "{pane:?} {divider:?}"
        );
    }
}

/// The axis and time hooks land on the centre of the strip the draw
/// published, and on nothing before it published one.
#[test]
fn the_axis_and_time_hooks_land_on_their_published_strips() {
    let (axis, time) = (ContextMenuPane::Axis, ContextMenuPane::Time);
    let none = MenuTargets::default();
    for pane in [axis, time] {
        assert_eq!(
            context_menu_point(pane, none),
            None,
            "{pane:?}: no draw yet"
        );
    }
    let strip = |left: f32, top: f32| PixelRect {
        left,
        right: left + 60.0,
        top,
        bottom: top + 20.0,
    };
    let drawn = MenuTargets {
        price_gutter: Some(strip(1000.0, 0.0)),
        time_strip: Some(strip(0.0, 400.0)),
        ..none
    };
    assert_eq!(context_menu_point(axis, drawn), Some([1030.0, 10.0]));
    assert_eq!(context_menu_point(time, drawn), Some([30.0, 410.0]));
}
