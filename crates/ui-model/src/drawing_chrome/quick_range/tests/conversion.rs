use super::*;
use crate::drawing_chrome::DrawingChromeAsk;

/// A press at `price`, a drag to 100 and the release.
fn gesture(price: f64) -> [Intent; 3] {
    let owner = Owner {
        tab: 0,
        side: PaneSide::Time(2),
        pane: 0,
        revision: 0,
        layout: None,
    };
    [
        Intent::Press {
            owner,
            position: [1.0, 1.0],
            value: ChartPoint::at_time(0.5, price, Some(1)),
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
        Intent::Drag {
            owner,
            position: [40.0, 40.0],
            value: ChartPoint::at_time(4.5, 100.0, Some(1)),
            threshold_px: 4.0,
            level: false,
        },
        Intent::Release(owner),
    ]
}

fn ready() -> State {
    let mut quick = State::default();
    for intent in gesture(100.0) {
        update(&mut quick, intent);
    }
    quick
}

/// Only a hand's hold ends with the button; a staged one stays for its capture.
#[test]
fn a_button_up_ends_a_hold_by_hand_and_never_a_staged_one() {
    let mut quick = State::default();
    let request = core::DemoRequest::parse("active");
    update(&mut quick, Intent::QueueLaunch(request));
    update(&mut quick, Intent::ApplyLaunch);
    let [press, drag, _] = gesture(100.0);
    let Intent::Press { owner, value, .. } = press else {
        unreachable!("a gesture opens with its press")
    };
    let tool = drawings::DrawingTool::by_id("measure").unwrap();
    let staging = Staging::Ready {
        owner,
        anchors: [value, ChartPoint::at_time(2.5, 101.0, Some(2))],
        look: NewDrawing::explicit(tool.default_style(), tool.default_payload()),
    };
    update(&mut quick, Intent::StageDemo(staging));
    update(&mut quick, Intent::ButtonUp(owner.tab));
    assert!(quick.held(), "staged");
    for step in [press, drag] {
        update(&mut quick, step);
        assert!(quick.held(), "by hand");
    }
    update(&mut quick, Intent::ButtonUp(owner.tab));
    assert!(!quick.present(), "by hand, over the staged one");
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

/// The desk grants every call, so a range still ready was never sent as one.
#[test]
fn coordinates_that_cannot_be_encoded_keep_the_range_and_raise_no_toast() {
    let mut desk = crate::testkit::Desk::new(std::time::Instant::now());
    let steps = gesture(f64::MAX).into_iter();
    for intent in steps.chain([Intent::Convert(Action::Profile)]) {
        desk.chrome(crate::drawing_chrome::Intent::QuickRange(intent));
    }
    assert!(desk.range().view().is_some_and(|view| view.actionable()));
    assert!(desk.marks().items().is_empty());
    assert!(desk.toasts().is_empty());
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

/// Each bar action names the drawing tool its conversion places and the scene
/// control it is reached by (its call is `annotate`'s to name); the
/// leg's anchors carry over unchanged whichever tool it is, so one app case
/// proves the hand-off and this table proves where each action lands.
#[test]
fn each_action_places_its_own_drawing_tool_from_its_own_control() {
    let rows = [
        (
            Action::Profile,
            drawings::frvp::TOOL_ID,
            "quick_range.fixed_range_profile",
        ),
        (
            Action::Retracement,
            "fib-retracement",
            "quick_range.fib_retracement",
        ),
        (
            Action::Projection,
            "fib-extension",
            "quick_range.fib_projection",
        ),
        (Action::Rectangle, "rectangle", "quick_range.rectangle"),
        (Action::TrendLine, "trend-line", "quick_range.trend_line"),
        (
            Action::Horizontal,
            "horizontal-line",
            "quick_range.horizontal_levels",
        ),
        (
            Action::Channel,
            "parallel-channel",
            "quick_range.parallel_channel",
        ),
        (
            Action::LongPosition,
            "long-position",
            "quick_range.long_position",
        ),
        (
            Action::ShortPosition,
            "short-position",
            "quick_range.short_position",
        ),
    ];
    assert_eq!(
        rows.map(|row| row.0),
        Action::ALL,
        "every action has its row"
    );
    for (action, tool, control) in rows {
        assert_eq!(action.tool_id(), tool, "{action:?}");
        assert!(
            drawings::DrawingTool::by_id(tool).is_some(),
            "{action:?} names a registered tool"
        );
        assert_eq!(action.control_id(), control, "{action:?}");
        assert_eq!(
            action.arms_placement(),
            action == Action::Channel,
            "{action:?}: only the channel waits for the trader's click"
        );
    }
}
