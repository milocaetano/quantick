use super::*;
use crate::drawing_chrome::DrawingChromeAsk;

fn ready() -> State {
    let mut quick = State::default();
    let owner = Owner {
        tab: 0,
        side: PaneSide::Time(2),
        pane: 0,
        revision: 0,
        layout: None,
    };
    update(
        &mut quick,
        Intent::Press {
            owner,
            position: [1.0, 1.0],
            value: ChartPoint::at_time(0.5, 100.0, Some(1)),
            eligibility: core::GestureEligibility {
                pointer_tool: true,
                unoccluded: true,
                area: core::GestureArea {
                    min: [0.0; 2],
                    max: [100.0; 2],
                },
            },
            band: DrawingBand::Price,
        },
    );
    update(
        &mut quick,
        Intent::Drag {
            owner,
            position: [40.0, 40.0],
            value: ChartPoint::at_time(4.5, 100.0, Some(1)),
            threshold_px: 4.0,
            level: false,
        },
    );
    update(&mut quick, Intent::Release(owner));
    quick
}

fn convert(state: &mut State, action: Action) -> Option<Box<PendingRangePlacement>> {
    update(state, Intent::Convert(action)).place_quick_range
}
fn finish(
    state: &mut State,
    conversion: PendingConversion,
    outcome: PlacementOutcome,
) -> ConversionReadback {
    update(
        state,
        Intent::FinishConversion {
            conversion,
            outcome,
        },
    )
    .take_quick_range_readback()
    .unwrap()
}

#[test]
fn merge_carries_one_continuation_with_its_original_side_and_request() {
    let mut quick = ready();
    let placement = convert(&mut quick, Action::Projection).unwrap();
    let request = placement.conversion.request().clone();
    let mut ask = DrawingChromeAsk::default();
    ask.merge(DrawingChromeAsk {
        place_quick_range: Some(placement),
        ..DrawingChromeAsk::default()
    });
    ask.merge(DrawingChromeAsk {
        show_all: true,
        ..DrawingChromeAsk::default()
    });
    assert!(ask.show_all);
    let carried = ask.place_quick_range.take().unwrap();
    assert_eq!(carried.side, PaneSide::Time(2));
    assert_eq!(*carried.conversion.request(), request);
    assert_eq!(
        finish(&mut quick, carried.conversion, PlacementOutcome::Placed).view,
        None
    );
}

#[test]
#[should_panic(expected = "one quick-range conversion producer")]
fn merge_rejects_a_second_producer_instead_of_dropping_its_continuation() {
    let mut first = ready();
    let mut second = ready();
    let mut ask = DrawingChromeAsk {
        place_quick_range: convert(&mut first, Action::Profile),
        ..DrawingChromeAsk::default()
    };
    ask.merge(DrawingChromeAsk {
        place_quick_range: convert(&mut second, Action::Retracement),
        ..DrawingChromeAsk::default()
    });
}

#[test]
fn dismiss_before_finishing_cannot_restore_a_range() {
    let mut quick = ready();
    let placement = convert(&mut quick, Action::Profile).unwrap();
    assert!(quick.present());
    update(&mut quick, Intent::Dismiss);
    assert!(!quick.present());
    assert_eq!(
        finish(
            &mut quick,
            placement.conversion,
            PlacementOutcome::ActionRefused
        ),
        ConversionReadback::default()
    );
}
#[test]
fn simultaneous_readbacks_merge_independently_and_consumption_preserves_the_other() {
    use crate::drawing_chrome::scenario::Effect;
    let mut quick = ready();
    let placement = convert(&mut quick, Action::Profile).unwrap();
    let mut ask = update(
        &mut quick,
        Intent::FinishConversion {
            conversion: placement.conversion,
            outcome: PlacementOutcome::ActionRefused,
        },
    );
    ask.merge(DrawingChromeAsk::scenario(Some(Effect::GallerySelection(
        Some(7),
    ))));
    ask.merge(DrawingChromeAsk::scenario(Some(Effect::KeepSelectedLocal)));
    let mut later = DrawingChromeAsk::default();
    later.set_quick_range_readback(ConversionReadback::default());
    ask.merge(later);
    assert_eq!(ask.take_scenario(), Some(Effect::GallerySelection(Some(7))));
    assert!(ask.take_scenario().is_none());
    assert!(ask.take_quick_range_readback().unwrap().view.is_some());
    assert!(ask.take_quick_range_readback().is_none());
    let mut ask = DrawingChromeAsk::scenario(Some(Effect::KeepSelectedLocal));
    ask.set_quick_range_readback(ConversionReadback::default());
    assert_eq!(
        ask.take_quick_range_readback(),
        Some(ConversionReadback::default())
    );
    assert_eq!(ask.take_scenario(), Some(Effect::KeepSelectedLocal));
}

/// Each bar action names the drawing tool its conversion places, the scene
/// control it is reached by, and the capability that control invokes; the
/// leg's anchors carry over unchanged whichever tool it is, so one app case
/// proves the hand-off and this table proves where each action lands.
#[test]
fn each_action_places_its_own_drawing_tool_through_its_own_capability() {
    let rows = [
        (
            Action::Profile,
            drawings::frvp::TOOL_ID,
            "quick_range.fixed_range_profile",
            ids::PROFILE_CAPABILITY_ID,
        ),
        (
            Action::Retracement,
            "fib-retracement",
            "quick_range.fib_retracement",
            ids::FIB_RETRACEMENT_CAPABILITY_ID,
        ),
        (
            Action::Projection,
            "fib-extension",
            "quick_range.fib_projection",
            ids::FIB_PROJECTION_CAPABILITY_ID,
        ),
        (
            Action::Rectangle,
            "rectangle",
            "quick_range.rectangle",
            ids::RECTANGLE_CAPABILITY_ID,
        ),
        (
            Action::TrendLine,
            "trend-line",
            "quick_range.trend_line",
            ids::TREND_LINE_CAPABILITY_ID,
        ),
        (
            Action::Horizontal,
            "horizontal-line",
            "quick_range.horizontal_levels",
            ids::HORIZONTAL_LEVELS_CAPABILITY_ID,
        ),
        (
            Action::Channel,
            "parallel-channel",
            "quick_range.parallel_channel",
            ids::PARALLEL_CHANNEL_CAPABILITY_ID,
        ),
        (
            Action::LongPosition,
            "long-position",
            "quick_range.long_position",
            ids::LONG_POSITION_CAPABILITY_ID,
        ),
        (
            Action::ShortPosition,
            "short-position",
            "quick_range.short_position",
            ids::SHORT_POSITION_CAPABILITY_ID,
        ),
    ];
    assert_eq!(
        rows.map(|row| row.0),
        Action::ALL,
        "every action has its row"
    );
    for (action, tool, control, capability) in rows {
        assert_eq!(action.tool_id(), tool, "{action:?}");
        assert!(
            drawings::DrawingTool::by_id(tool).is_some(),
            "{action:?} names a registered tool"
        );
        assert_eq!(action.control_id(), control, "{action:?}");
        assert_eq!(action.capability_id(), capability, "{action:?}");
        assert_eq!(
            action.arms_placement(),
            action == Action::Channel,
            "{action:?}: only the channel waits for the trader's click"
        );
    }
}

/// Each single-drawing action names the registry capability and version it
/// reaches; `Horizontal` places a set of lines and is tested in
/// `quantick-control-handlers`' `annotate_tests`.
#[test]
fn every_row_names_the_capability_and_version_its_action_reaches() {
    let rows = [
        (Action::Profile, ids::PROFILE_CAPABILITY_ID, 2),
        (Action::Retracement, ids::FIB_RETRACEMENT_CAPABILITY_ID, 1),
        (Action::Projection, ids::FIB_PROJECTION_CAPABILITY_ID, 1),
        (Action::Rectangle, ids::RECTANGLE_CAPABILITY_ID, 1),
        (Action::TrendLine, ids::TREND_LINE_CAPABILITY_ID, 1),
        (Action::Channel, ids::PARALLEL_CHANNEL_CAPABILITY_ID, 1),
    ];
    for (action, capability, version) in rows {
        assert_eq!(action.capability_id(), capability, "{action:?}");
        assert_eq!(action.capability_version(), version, "{action:?}");
    }
}
