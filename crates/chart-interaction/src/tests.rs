use crate::drawing_model::{DrawingBand, PaneKey};
use crate::quick_range::*;

fn context() -> RangeContext {
    RangeContext {
        owner: Owner {
            tab: 7,
            pane: 3,
            layout: Some(1),
        },
        revision: 2,
    }
}

fn anchor(bar: f32) -> Anchor {
    Anchor {
        bar,
        price: 100.0 + f64::from(bar),
        time_ms: Some(1000),
    }
}

fn press(model: &mut QuickRangeModel, context: RangeContext) {
    press_on(model, context, DrawingBand::Price);
}

fn press_on(model: &mut QuickRangeModel, context: RangeContext, band: DrawingBand) {
    model.update(
        Command::Press {
            position: [10.0, 10.0],
            anchor: anchor(1.5),
            eligibility: GestureEligibility {
                pointer_tool: true,
                unoccluded: true,
                area: GestureArea {
                    min: [0.0; 2],
                    max: [100.0; 2],
                },
            },
            band,
        },
        context,
    );
}

fn cvd() -> DrawingBand {
    DrawingBand::Indicator(PaneKey {
        kind: "native.cvd".into(),
        ordinal: 0,
    })
}

fn drag(model: &mut QuickRangeModel, context: RangeContext) {
    model.update(
        Command::Drag {
            position: [30.0, 10.0],
            anchor: anchor(4.5),
            threshold_px: 4.0,
            level: false,
        },
        context,
    );
}

fn selected(model: &mut QuickRangeModel, context: RangeContext) {
    press(model, context);
    drag(model, context);
    model.update(Command::Release, context);
}

#[test]
fn a_click_never_becomes_a_temporary_range() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    press(&mut model, ctx);
    model.update(
        Command::Drag {
            position: [14.0, 10.0],
            anchor: anchor(2.5),
            threshold_px: 4.0,
            level: false,
        },
        ctx,
    );
    assert!(
        model.view().is_none(),
        "the exact threshold is still a click"
    );
    model.update(Command::Release, ctx);
    assert!(!model.present());
}

#[test]
fn a_drag_settles_one_range_and_a_second_press_replaces_it() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    selected(&mut model, ctx);
    assert_eq!(model.view().unwrap().anchors, [anchor(1.5), anchor(4.5)]);
    assert_eq!(model.view().unwrap().phase, Phase::Ready);
    press(
        &mut model,
        RangeContext {
            owner: Owner {
                tab: 8,
                ..ctx.owner
            },
            ..ctx
        },
    );
    assert!(model.view().is_none());
}

/// Shift levels the ruler: the far anchor keeps the near anchor's price and
/// its own bar, frame by frame, from the opening drag on; letting go of the
/// modifier hands the price back to the pointer.
#[test]
fn shift_holds_the_far_anchor_at_the_near_anchors_price() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    press(&mut model, ctx);
    let drag = |model: &mut QuickRangeModel, bar: f32, level: bool| {
        model.update(
            Command::Drag {
                position: [30.0 + bar, 10.0],
                anchor: anchor(bar),
                threshold_px: 4.0,
                level,
            },
            ctx,
        );
        model.view().expect("past the threshold").anchors
    };
    for bar in [4.5, 9.5] {
        let [near, far] = drag(&mut model, bar, true);
        assert_eq!(near, anchor(1.5));
        assert_eq!((far.bar, far.price), (bar, near.price));
    }
    assert_eq!(drag(&mut model, 9.5, false)[1], anchor(9.5));
}

/// Held means a live gesture under the hand, not a settled range and not
/// a press the model refused: the paper layer stands down on this alone.
#[test]
fn only_a_pressed_or_dragging_range_is_held() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    assert!(!model.held());
    press(&mut model, ctx);
    assert!(model.held(), "pressed");
    model.update(Command::Release, ctx);
    assert!(!model.held(), "a click released");
    selected(&mut model, ctx);
    assert!(!model.held(), "a settled range");
    model.update(
        Command::Press {
            position: [10.0, 10.0],
            anchor: anchor(1.5),
            eligibility: GestureEligibility {
                pointer_tool: false,
                unoccluded: true,
                area: GestureArea {
                    min: [0.0; 2],
                    max: [100.0; 2],
                },
            },
            band: DrawingBand::Price,
        },
        ctx,
    );
    assert!(!model.held(), "a refused press");
}

#[test]
fn losing_the_owning_pane_drops_even_an_unreleased_range() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    for start in [press, selected] {
        start(&mut model, ctx);
        model.observe(Event::PaneRemoved(ctx.owner.pane + 1), ctx);
        assert!(model.present(), "another pane's removal is not this one's");
        model.observe(Event::PaneRemoved(ctx.owner.pane), ctx);
        assert!(!model.present());
    }
}

/// Every window reports its own button each frame: one that is up ends the
/// gesture on its own tab, and nothing else.
#[test]
fn a_button_up_in_the_owning_window_drops_only_a_held_range() {
    let ctx = context();
    let dragging = |model: &mut QuickRangeModel, ctx| {
        press(model, ctx);
        drag(model, ctx);
    };
    for (name, start, kept) in [
        ("pressed", press as fn(&mut _, _), false),
        ("dragging", dragging, false),
        ("settled", selected, true),
    ] {
        let mut model = QuickRangeModel::default();
        start(&mut model, ctx);
        model.observe(Event::ButtonUp(ctx.owner.tab + 1), ctx);
        assert!(model.present(), "{name}: another window's button");
        model.observe(Event::ButtonUp(ctx.owner.tab), ctx);
        assert_eq!(model.present(), kept, "{name}");
        assert!(!model.held(), "{name}");
    }
}

/// Every window reports its own tab's selection each frame, in turn.
#[test]
fn only_a_new_selection_on_the_owning_tab_releases_the_range() {
    let ctx = context();
    let (own, other) = (ctx.owner.tab, ctx.owner.tab + 1);
    let on = |pane, drawing| Some(Selection { pane, drawing });
    for start in [press, selected] {
        let mut model = QuickRangeModel::default();
        let windows = |model: &mut QuickRangeModel, mine, theirs| {
            for (tab, selected) in [(own, mine), (other, theirs)] {
                model.observe(Event::Selection { tab, selected }, ctx);
            }
        };
        windows(&mut model, on(3, 12), None);
        start(&mut model, ctx);
        for theirs in [None, on(9, 40), on(9, 41), None] {
            windows(&mut model, on(3, 12), theirs);
            assert!(model.present(), "{theirs:?} is the other window's");
        }
        windows(&mut model, None, None);
        assert!(model.present(), "clearing a selection releases nothing");
        windows(&mut model, on(3, 12), None);
        assert!(!model.present(), "selecting again on the owning tab does");
    }
}

#[test]
fn foreign_pane_input_does_not_complete_a_gesture() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    press(&mut model, ctx);
    model.update(
        Command::Drag {
            position: [50.0, 10.0],
            anchor: anchor(10.5),
            threshold_px: 4.0,
            level: false,
        },
        RangeContext {
            owner: Owner {
                pane: 99,
                ..ctx.owner
            },
            ..ctx
        },
    );
    assert!(model.view().is_none());
    assert!(model.present());
}

#[test]
fn reconciliation_precedes_conversion_and_paint_projection() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    selected(&mut model, ctx);
    let rewritten = RangeContext { revision: 3, ..ctx };
    let effect = model.update(Command::Convert(Action::Profile), rewritten);
    assert!(effect.effect.is_none());
    assert_eq!(model.view().unwrap().phase, Phase::Stale);
    assert!(!model.view().unwrap().paintable());
    assert_eq!(
        model.view().unwrap().unavailable_reason(),
        Some("range_series_changed")
    );
}

#[test]
fn changed_layout_and_persistent_selection_release_temporary_chrome() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    selected(&mut model, ctx);
    model.observe(
        Event::Reconcile,
        RangeContext {
            owner: Owner {
                layout: Some(2),
                ..ctx.owner
            },
            ..ctx
        },
    );
    assert!(!model.present());
    selected(&mut model, ctx);
    model.observe(
        Event::Selection {
            tab: ctx.owner.tab,
            selected: Some(Selection {
                pane: 99,
                drawing: 12,
            }),
        },
        ctx,
    );
    assert!(!model.present());
}

#[test]
fn all_three_actions_preserve_future_coordinates() {
    for action in Action::ALL {
        let mut model = QuickRangeModel::default();
        let ctx = context();
        press(&mut model, ctx);
        let future = Anchor {
            time_ms: None,
            ..anchor(400.5)
        };
        model.update(
            Command::Drag {
                position: [30.0, 10.0],
                anchor: future,
                threshold_px: 4.0,
                level: false,
            },
            ctx,
        );
        model.update(Command::Release, ctx);
        let Some(Effect::Place(request)) = model.update(Command::Convert(action), ctx).effect
        else {
            panic!("valid future coordinates are actionable");
        };
        assert_eq!(request.action, action);
        assert_eq!(request.anchors[1], future);
    }
}

#[test]
fn refusal_retains_range_and_late_completion_cannot_clear_its_replacement() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    selected(&mut model, ctx);
    let Some(Effect::Place(first)) = model.update(Command::Convert(Action::Profile), ctx).effect
    else {
        panic!("ready request");
    };
    let result = model.observe(Event::Refused(first.id), ctx);
    assert_eq!(result.effect, Some(Effect::ExplainRefusal));
    assert_eq!(model.view().unwrap().phase, Phase::Ready);
    let Some(Effect::Place(second)) = model
        .update(Command::Convert(Action::Projection), ctx)
        .effect
    else {
        panic!("retry request");
    };
    assert_ne!(first.id, second.id);
    selected(&mut model, ctx);
    model.observe(Event::Completed(second.id), ctx);
    assert_eq!(model.view().unwrap().phase, Phase::Ready);
}

#[test]
fn history_geometry_excludes_tape_but_accepts_empty_future_chart_space() {
    let area = GestureArea {
        min: [0.0, 0.0],
        max: [90.0, 100.0],
    };
    assert!(!area.accepts([95.0, 50.0]));
    assert!(area.accepts([85.0, 50.0]));
    assert_eq!(area.clamp([110.0, -5.0]), [90.0, 0.0]);
    let mut model = QuickRangeModel::default();
    model.update(
        Command::Press {
            position: [95.0, 50.0],
            anchor: anchor(300.5),
            eligibility: GestureEligibility {
                pointer_tool: true,
                unoccluded: true,
                area,
            },
            band: DrawingBand::Price,
        },
        context(),
    );
    assert!(!model.present());
}

#[test]
fn a_headless_executor_consumes_the_same_effect_and_completion_event() {
    #[derive(Default)]
    struct Recorder {
        placed: Vec<PlaceRequest>,
    }
    impl Recorder {
        fn execute(&mut self, effect: Effect) -> Event {
            let Effect::Place(request) = effect else {
                panic!("placement expected")
            };
            let id = request.id;
            self.placed.push(request);
            Event::Completed(id)
        }
    }
    let mut model = QuickRangeModel::default();
    let mut consumer = Recorder::default();
    let ctx = context();
    selected(&mut model, ctx);
    let effect = model
        .update(Command::Convert(Action::Retracement), ctx)
        .effect
        .unwrap();
    model.observe(consumer.execute(effect), ctx);
    assert!(!model.present());
    assert_eq!(consumer.placed.len(), 1);
}

#[test]
fn the_shape_actions_follow_the_original_three_and_the_plans_close_the_bar() {
    assert_eq!(
        Action::ALL[3..],
        [
            Action::Rectangle,
            Action::TrendLine,
            Action::Horizontal,
            Action::Channel,
            Action::LongPosition,
            Action::ShortPosition,
        ]
    );
}

#[test]
fn horizontal_levels_mark_the_top_then_the_bottom_of_the_range() {
    let low = Anchor {
        bar: 1.5,
        price: 99.0,
        time_ms: Some(1000),
    };
    let high = Anchor {
        bar: 9.5,
        price: 104.25,
        time_ms: None,
    };
    assert_eq!(horizontal_levels([low, high]).prices(), [104.25, 99.0]);
    assert_eq!(horizontal_levels([high, low]).prices(), [104.25, 99.0]);
}

#[test]
fn a_shift_levelled_range_marks_one_horizontal_level() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    press(&mut model, ctx);
    model.update(
        Command::Drag {
            position: [40.0, 30.0],
            anchor: anchor(9.5),
            threshold_px: 4.0,
            level: true,
        },
        ctx,
    );
    model.update(Command::Release, ctx);
    let Some(Effect::Place(request)) = model
        .update(Command::Convert(Action::Horizontal), ctx)
        .effect
    else {
        panic!("a levelled range is actionable");
    };
    assert_eq!(
        horizontal_levels(request.anchors).prices(),
        [anchor(1.5).price]
    );
}

#[test]
fn only_the_channel_waits_for_the_traders_third_point() {
    for action in Action::ALL {
        assert_eq!(
            action.arms_placement(),
            action == Action::Channel,
            "{action:?}"
        );
    }
}

#[test]
fn every_action_names_its_own_slot_control_and_label() {
    for (slot, action) in Action::ALL.into_iter().enumerate() {
        assert_eq!(action.index(), slot, "{action:?}");
        assert!(
            action.control_id().starts_with("quick_range."),
            "{action:?}"
        );
        assert!(!action.label().is_empty(), "{action:?}");
        for other in &Action::ALL[slot + 1..] {
            assert_ne!(action.control_id(), other.control_id());
            assert_ne!(action.label(), other.label());
        }
    }
}

#[test]
fn a_range_places_on_the_band_its_press_landed_on() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    assert_eq!(model.band(), None, "no range, no band");
    press_on(&mut model, ctx, cvd());
    assert_eq!(model.band(), Some(&cvd()), "pressed on the CVD pane");
    model.update(
        Command::Drag {
            position: [30.0, 10.0],
            anchor: anchor(4.5),
            threshold_px: 4.0,
            level: false,
        },
        ctx,
    );
    model.update(Command::Release, ctx);
    let Some(Effect::Place(request)) = model
        .update(Command::Convert(Action::TrendLine), ctx)
        .effect
    else {
        panic!("a settled CVD range is actionable");
    };
    assert_eq!(
        request.band,
        cvd(),
        "the drawing lands where it was measured"
    );
}

#[test]
fn a_new_press_takes_its_own_band_and_a_dismiss_drops_it() {
    let mut model = QuickRangeModel::default();
    let ctx = context();
    press_on(&mut model, ctx, cvd());
    model.update(Command::Release, ctx);
    assert_eq!(model.band(), None, "a released click leaves no range");
    selected(&mut model, ctx);
    assert_eq!(model.band(), Some(&DrawingBand::Price));
    let Some(Effect::Place(request)) = model
        .update(Command::Convert(Action::Rectangle), ctx)
        .effect
    else {
        panic!("a settled price range is actionable");
    };
    assert_eq!(
        request.band,
        DrawingBand::Price,
        "the price band is unchanged"
    );
    model.update(Command::Dismiss, ctx);
    assert_eq!(model.band(), None);
}

#[test]
fn a_demo_request_names_its_mode_and_optionally_an_indicator_band() {
    use crate::quick_range::DemoRequest;
    let cvd = |ordinal| {
        DrawingBand::Indicator(crate::drawing_model::PaneKey {
            kind: "native.cvd".into(),
            ordinal,
        })
    };
    let request = |ready, future, band| {
        Some(DemoRequest {
            ready,
            future,
            band,
        })
    };
    assert_eq!(
        DemoRequest::parse("active"),
        request(false, false, DrawingBand::Price)
    );
    assert_eq!(
        DemoRequest::parse("1"),
        request(true, false, DrawingBand::Price)
    );
    assert_eq!(
        DemoRequest::parse("future"),
        request(true, true, DrawingBand::Price)
    );
    assert_eq!(
        DemoRequest::parse("ready@native.cvd"),
        request(true, false, cvd(0))
    );
    assert_eq!(
        DemoRequest::parse("future@native.cvd:2"),
        request(true, true, cvd(2))
    );
    for refused in [
        "",
        "READY",
        "ready@",
        "ready@:1",
        "ready@native.cvd:",
        "ready@native.cvd:300",
        "ready@native.cvd:-1",
        "soon@native.cvd",
    ] {
        assert_eq!(DemoRequest::parse(refused), None, "{refused:?}");
    }
}
