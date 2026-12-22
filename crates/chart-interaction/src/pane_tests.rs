use super::*;
fn drawing(id: u64) -> DrawingFact {
    DrawingFact {
        id: DrawingId(id),
        name: "region".into(),
        locked: false,
    }
}
#[test]
fn navigation_routes_tape_without_moving_candles() {
    let mut model = Model::default();
    assert_eq!(
        update(
            &mut model,
            Intent::Zoom {
                factor: 2.0,
                tape: true
            }
        ),
        [Effect::ZoomTape(2.0)]
    );
    assert_eq!(model.viewport.px_per_bar(), 8.0);
    assert!(
        update(
            &mut model,
            Intent::Zoom {
                factor: 2.0,
                tape: false
            }
        )
        .is_empty()
    );
    assert_eq!(model.viewport.px_per_bar(), 16.0);
}
fn canvas_repeat(canvas: Option<CanvasHit>, repeat: CanvasRepeat) -> Intent {
    Intent::ReturnToLive {
        tape: false,
        tape_live: false,
        overlay: None,
        canvas,
        repeat: Some(repeat),
    }
}
/// A double click on a candle asks for the chart settings and leaves
/// the view where the trader put it; on empty canvas, a divider or a
/// drawing it asks for nothing, returns to the live edge at the spacing
/// the trader had, and asks the next frame to centre the last price.
#[test]
fn a_canvas_double_click_splits_on_the_candle() {
    let mut model = Model::default();
    model.viewport.set_px_per_bar(40.0);
    model.viewport.pan_pixels(512.0, 400);
    let before = (
        model.viewport.px_per_bar(),
        model.viewport.right_edge_bar(400),
    );
    assert!(CanvasHit::Candle.opens_chart_settings());
    assert!(CanvasRepeat::Double.opens_chart_settings(Some(CanvasHit::Candle)));
    let candle = update(
        &mut model,
        canvas_repeat(Some(CanvasHit::Candle), CanvasRepeat::Double),
    );
    assert!(candle.is_empty());
    assert_eq!(
        (
            model.viewport.px_per_bar(),
            model.viewport.right_edge_bar(400)
        ),
        before,
        "the candle double click moves nothing"
    );
    assert!(!model.viewport.follows_live());
    assert!(!model.take_live_centre(), "nor centres the price");

    for canvas in [Some(CanvasHit::Empty), None] {
        model.viewport.pan_pixels(512.0, 400);
        assert!(!CanvasRepeat::Double.opens_chart_settings(canvas));
        let effects = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Double));
        assert!(effects.is_empty(), "{canvas:?}");
        assert!(model.viewport.follows_live(), "{canvas:?}: back to live");
        assert_eq!(
            model.viewport.px_per_bar(),
            40.0,
            "{canvas:?}: spacing kept"
        );
        assert!(model.take_live_centre(), "{canvas:?}: the price centres");
        assert!(!model.take_live_centre(), "once");
    }

    // The live chip keeps the plain snap: no centring, spacing kept.
    model.viewport.pan_pixels(400.0, 400);
    let _ = update(
        &mut model,
        Intent::ReturnToLive {
            tape: false,
            tape_live: false,
            overlay: None,
            canvas: None,
            repeat: None,
        },
    );
    assert!(model.viewport.follows_live());
    assert_eq!(model.viewport.px_per_bar(), 40.0);
    assert!(!model.take_live_centre());
}
/// The third click on the canvas does the double click's return, then
/// widens the candles by [`TRIPLE_CLICK_ZOOM`], up to the widest a
/// candle may be.
#[test]
fn a_canvas_triple_click_also_zooms_the_candles_in() {
    use crate::viewport::{MAX_CANDLE_WIDTH, TRIPLE_CLICK_ZOOM};
    assert_eq!(TRIPLE_CLICK_ZOOM, 2.0);
    for canvas in [Some(CanvasHit::Empty), None] {
        let mut model = Model::default();
        model.viewport.set_px_per_bar(20.0);
        model.viewport.pan_pixels(300.0, 400);
        let _ = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Double));
        assert!(model.take_live_centre());
        assert_eq!(model.viewport.px_per_bar(), 20.0, "the double keeps it");
        model.viewport.pan_pixels(300.0, 400);
        let effects = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Triple));
        assert!(effects.is_empty());
        assert!(model.viewport.follows_live(), "{canvas:?}");
        assert_eq!(model.viewport.px_per_bar(), 40.0, "{canvas:?}: twice");
        assert!(model.take_live_centre(), "{canvas:?}: centred again");
        model.viewport.set_px_per_bar(MAX_CANDLE_WIDTH - 10.0);
        let _ = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Triple));
        assert_eq!(model.viewport.px_per_bar(), MAX_CANDLE_WIDTH, "clamped");
    }
}
/// The candle and an overlay answered the double click; the third click
/// after them is no triple. Only a double click that returned to live
/// arms one, and the triple then zooms whatever its pointer lands on.
#[test]
fn a_triple_click_follows_only_a_double_click_that_centred() {
    const TRIPLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Triple),
    };
    let double = |tape, overlay, canvas| Intent::ReturnToLive {
        tape,
        tape_live: false,
        overlay,
        canvas,
        repeat: Some(CanvasRepeat::Double),
    };
    assert!(!CanvasRepeat::Triple.opens_chart_settings(Some(CanvasHit::Candle)));
    for (target, armed) in [
        (double(false, None, Some(CanvasHit::Candle)), false),
        (double(false, Some(7), None), false),
        (double(false, None, Some(CanvasHit::Empty)), true),
        (double(false, None, None), true),
    ] {
        let mut model = Model::default();
        model.viewport.set_px_per_bar(20.0);
        model.viewport.pan_pixels(300.0, 400);
        let gate = &mut model.double_click;
        assert_eq!(gate.observe(1, WindowClick::Canvas { repeat: None }), None);
        let pair = WindowClick::Canvas {
            repeat: Some(CanvasRepeat::Double),
        };
        assert_eq!(gate.observe(2, pair), Some(CanvasRepeat::Double));
        let _ = update(&mut model, target.clone());
        let triple = model.double_click.observe(3, TRIPLE);
        assert_eq!(triple.is_some(), armed, "{target:?}");
        if let Some(repeat) = triple {
            let _ = update(&mut model, canvas_repeat(None, repeat));
            assert_eq!(model.viewport.px_per_bar(), 40.0, "{target:?}");
        }
    }
    // Their double clicks are what they always were.
    let mut model = Model::default();
    assert_eq!(
        update(&mut model, double(true, None, None)),
        [Effect::TapeLive]
    );
    let _ = update(&mut model, double(false, Some(7), None));
    assert_eq!(model.take_asks(), [PaneAsk::IndicatorSettings(7)]);
}
/// Already live, the double click on open canvas is the zoom: each pair
/// widens the candles by [`TRIPLE_CLICK_ZOOM`] up to the widest a candle
/// may be, centres the price, and arms no third click — the gesture
/// zooms once however many clicks the run counts. A divider or a drawing
/// only recentres.
#[test]
fn a_live_canvas_double_click_zooms_in() {
    use crate::viewport::MAX_CANDLE_WIDTH;
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    const TRIPLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Triple),
    };
    {
        let canvas = Some(CanvasHit::Empty);
        let mut model = Model::default();
        model.viewport.set_px_per_bar(10.0);
        model.viewport.pan_pixels(300.0, 400);
        let _ = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Double));
        assert_eq!(model.viewport.px_per_bar(), 10.0, "{canvas:?}: off live");
        assert!(model.take_live_centre());
        for expected in [20.0, 40.0] {
            let effects = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Double));
            assert!(effects.is_empty(), "{canvas:?}");
            assert!(model.viewport.follows_live(), "{canvas:?}");
            assert_eq!(model.viewport.px_per_bar(), expected, "{canvas:?}");
            assert!(model.take_live_centre(), "{canvas:?}: centred");
        }
        model.viewport.set_px_per_bar(MAX_CANDLE_WIDTH - 10.0);
        let _ = update(&mut model, canvas_repeat(canvas, CanvasRepeat::Double));
        assert_eq!(model.viewport.px_per_bar(), MAX_CANDLE_WIDTH, "clamped");
    }
    let mut divider = Model::default();
    divider.viewport.set_px_per_bar(10.0);
    assert!(divider.viewport.follows_live());
    let _ = update(&mut divider, canvas_repeat(None, CanvasRepeat::Double));
    assert_eq!(divider.viewport.px_per_bar(), 10.0, "a divider: no zoom");
    assert!(divider.take_live_centre(), "but the price centres");
    // A live run of three clicks: the pair zooms, the third adds nothing.
    let mut model = Model::default();
    model.viewport.set_px_per_bar(10.0);
    assert!(model.viewport.follows_live());
    let gate = &mut model.double_click;
    assert_eq!(gate.observe(1, WindowClick::Canvas { repeat: None }), None);
    assert_eq!(gate.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    let open = Some(CanvasHit::Empty);
    let _ = update(&mut model, canvas_repeat(open, CanvasRepeat::Double));
    assert_eq!(model.viewport.px_per_bar(), 20.0);
    assert_eq!(model.double_click.observe(3, TRIPLE), None, "no triple");
    assert_eq!(model.viewport.px_per_bar(), 20.0);
}
/// The tape keeps the candles' rule on its own side: off live its double
/// click returns it and arms a third click that zooms the tape; already
/// live, each double click zooms the tape and arms nothing. Each centres
/// the last price; the candles' time view never moves.
#[test]
fn the_tape_double_click_returns_it_then_zooms_it() {
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    const TRIPLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Triple),
    };
    let zoom = crate::viewport::TRIPLE_CLICK_ZOOM;
    let tape = |tape_live| Intent::ReturnToLive {
        tape: true,
        tape_live,
        overlay: None,
        canvas: None,
        repeat: Some(CanvasRepeat::Double),
    };
    let mut model = Model::default();
    model.viewport.set_px_per_bar(20.0);
    model.viewport.pan_pixels(300.0, 400);
    let gate = &mut model.double_click;
    assert_eq!(gate.observe(1, WindowClick::Canvas { repeat: None }), None);
    assert_eq!(gate.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    assert_eq!(update(&mut model, tape(false)), [Effect::TapeLive]);
    assert!(model.take_live_centre(), "off live: the price centres");
    let triple = model.double_click.observe(3, TRIPLE);
    assert_eq!(triple, Some(CanvasRepeat::Triple), "armed");
    assert_eq!(
        update(&mut model, canvas_repeat(None, CanvasRepeat::Triple)),
        [Effect::ZoomTape(zoom)]
    );
    assert!(!model.viewport.follows_live(), "the candles never moved");
    assert_eq!(model.viewport.px_per_bar(), 20.0);
    assert!(model.take_live_centre(), "and the triple centres again");

    let mut live = Model::default();
    let gate = &mut live.double_click;
    assert_eq!(gate.observe(1, WindowClick::Canvas { repeat: None }), None);
    assert_eq!(gate.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    assert_eq!(update(&mut live, tape(true)), [Effect::ZoomTape(zoom)]);
    assert!(live.take_live_centre(), "live: the price centres");
    assert_eq!(live.double_click.observe(3, TRIPLE), None, "no triple");
    assert_eq!(update(&mut live, tape(true)), [Effect::ZoomTape(zoom)]);
    assert!(live.take_live_centre(), "each pair centres again");
}
/// The named call's two centred returns are the gestures' own.
#[test]
fn the_live_centre_is_the_gestures_return() {
    let mut model = Model::default();
    model.viewport.set_px_per_bar(12.0);
    model.viewport.pan_pixels(300.0, 400);
    assert!(model.live_centre(false));
    assert!(model.viewport.follows_live());
    assert_eq!(model.viewport.px_per_bar(), 12.0);
    assert!(model.take_live_centre());
    assert!(model.live_centre(true));
    assert_eq!(model.viewport.px_per_bar(), 24.0);
    assert!(model.take_live_centre());
}
/// A rail click followed by a placement click, or two quick anchors, is
/// not the canvas's double click; two clicks on the free canvas are.
#[test]
fn a_double_click_counts_only_when_both_clicks_were_the_canvas() {
    const SINGLE: WindowClick = WindowClick::Canvas { repeat: None };
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    assert_eq!(CanvasRepeat::of(false, false), None);
    assert_eq!(CanvasRepeat::of(true, false), Some(CanvasRepeat::Double));
    assert_eq!(CanvasRepeat::of(false, true), Some(CanvasRepeat::Triple));
    let double = Some(CanvasRepeat::Double);
    assert_eq!(WindowClick::of(false, true, double), WindowClick::None);
    assert_eq!(WindowClick::of(true, false, double), WindowClick::Elsewhere);
    assert_eq!(WindowClick::of(true, true, double), DOUBLE);
    let mut gate = DoubleClickGate::default();
    assert_eq!(gate.observe(1, WindowClick::Elsewhere), None, "the rail");
    assert_eq!(
        gate.observe(2, DOUBLE),
        None,
        "the placement click after it"
    );
    let mut anchors = DoubleClickGate::default();
    assert_eq!(anchors.observe(1, WindowClick::Elsewhere), None, "armed");
    assert_eq!(anchors.observe(2, DOUBLE), None, "the second, disarmed");
    let mut canvas = DoubleClickGate::default();
    assert_eq!(canvas.observe(1, SINGLE), None);
    assert_eq!(canvas.observe(2, WindowClick::None), None, "idle between");
    assert_eq!(canvas.observe(3, DOUBLE), double, "two canvas clicks");
}
/// The third click counts only after the canvas's own double click: a
/// toolkit triple whose double the gate refused is no triple either.
#[test]
fn a_triple_click_counts_only_after_the_canvas_double_click() {
    const SINGLE: WindowClick = WindowClick::Canvas { repeat: None };
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    const TRIPLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Triple),
    };
    let mut canvas = DoubleClickGate::default();
    assert_eq!(canvas.observe(1, SINGLE), None);
    assert_eq!(canvas.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    assert_eq!(canvas.observe(3, WindowClick::None), None);
    assert_eq!(canvas.observe(4, TRIPLE), None, "the double did not centre");
    let mut centred = DoubleClickGate::default();
    assert_eq!(centred.observe(1, SINGLE), None);
    assert_eq!(centred.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    centred.centred = true;
    assert_eq!(centred.observe(3, WindowClick::None), None);
    assert_eq!(centred.observe(4, TRIPLE), Some(CanvasRepeat::Triple));
    assert_eq!(centred.observe(5, TRIPLE), None, "one triple a run");
    let mut missed = DoubleClickGate::default();
    assert_eq!(missed.observe(1, SINGLE), None);
    assert_eq!(missed.observe(2, DOUBLE), Some(CanvasRepeat::Double));
    missed.centred = true;
    assert_eq!(missed.observe(5, TRIPLE), None, "frames went unseen");
}
/// The toolkit counts a pair that follows a recent click as the run's
/// third click: when the pair's first click counted no double, the pair
/// is the canvas's double click.
#[test]
fn a_triple_whose_pair_counted_no_double_is_the_double_click() {
    const SINGLE: WindowClick = WindowClick::Canvas { repeat: None };
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    const TRIPLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Triple),
    };
    let double = Some(CanvasRepeat::Double);
    let mut late = DoubleClickGate::default();
    assert_eq!(late.observe(1, SINGLE), None, "a click");
    assert_eq!(late.observe(2, SINGLE), None, "past the delay");
    assert_eq!(late.observe(3, TRIPLE), double, "and the pair's second");
    let mut rail = DoubleClickGate::default();
    assert_eq!(rail.observe(1, WindowClick::Elsewhere), None);
    assert_eq!(rail.observe(2, DOUBLE), None, "refused double");
    assert_eq!(rail.observe(3, TRIPLE), double, "two canvas clicks");
    let mut off = DoubleClickGate::default();
    assert_eq!(off.observe(1, SINGLE), None);
    assert_eq!(off.observe(2, WindowClick::Elsewhere), None);
    assert_eq!(off.observe(3, TRIPLE), None, "one canvas click");
}
/// A canvas click, then frames the pane never ran (a tab switch, where
/// any click went unseen): the next canvas click is no double click.
#[test]
fn a_frame_the_canvas_missed_forgets_its_last_click() {
    const DOUBLE: WindowClick = WindowClick::Canvas {
        repeat: Some(CanvasRepeat::Double),
    };
    let mut gate = DoubleClickGate::default();
    assert_eq!(gate.observe(1, WindowClick::Canvas { repeat: None }), None);
    assert_eq!(gate.observe(4, DOUBLE), None);
    // Seen again back to back, the next pair counts.
    assert_eq!(gate.observe(5, DOUBLE), Some(CanvasRepeat::Double));
}
#[test]
fn close_commits_once_and_ignores_a_replaced_drawing() {
    let mut model = Model::default();
    let _ = update(
        &mut model,
        Intent::OpenMenu(ContextPress {
            price: 20.0,
            on_tape: false,
            drawing: Some(drawing(4)),
            places: Vec::new(),
        }),
    );
    model.menu.rename = "new name".into();
    assert_eq!(
        update(
            &mut model,
            Intent::CloseMenu {
                drawing: Some(drawing(4))
            }
        ),
        [Effect::Menu(MenuIntent::RenameDrawing {
            id: DrawingId(4),
            name: "new name".into()
        })]
    );
    assert!(
        update(
            &mut model,
            Intent::CloseMenu {
                drawing: Some(drawing(4))
            }
        )
        .is_empty()
    );
    assert_eq!(model.selection.get(), Some(DrawingId(4)));
}
#[test]
fn stale_or_locked_drawing_never_deletes() {
    let mut model = Model::default();
    let choice = MenuIntent::DeleteDrawing(DrawingId(3));
    assert!(
        update(
            &mut model,
            Intent::Menu {
                choice: choice.clone(),
                drawing: Some(drawing(4))
            }
        )
        .is_empty()
    );
    let mut locked = drawing(3);
    locked.locked = true;
    assert!(
        update(
            &mut model,
            Intent::Menu {
                choice,
                drawing: Some(locked)
            }
        )
        .is_empty()
    );
}
#[test]
fn clear_requires_a_live_question_and_nonempty_store() {
    let mut model = Model::default();
    assert!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: true
            }
        )
        .is_empty()
    );
    let _ = update(&mut model, Intent::AskClear { count: 2 });
    assert_eq!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: true
            }
        ),
        [Effect::Menu(MenuIntent::ObjectsAsk(
            ObjectAction::DeleteAll
        ))]
    );
    assert!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: true
            }
        )
        .is_empty()
    );
}
/// Any lane past the divider is the tape's, whatever look fills it; tape
/// only is the tape everywhere.
#[test]
fn the_lane_past_the_divider_is_the_tape() {
    for (name, tape_only, divider, x, over) in [
        ("past the divider", false, Some(100.0), 150.0, true),
        ("on the candles", false, Some(100.0), 50.0, false),
        ("no lane", false, None, 150.0, false),
        ("tape only", true, None, 10.0, true),
    ] {
        assert_eq!(over_lane(tape_only, divider, x), over, "{name}");
    }
}
/// A drag over the lane pans the tape, not the candles; its price wobble
/// stops the live follow only once the press set off up or down.
#[test]
fn a_lane_drag_pans_the_tape_and_only_a_price_drag_stops_the_follow() {
    let pan = Intent::Pan {
        delta: [5.0, 2.0],
        total: 100,
        tape: true,
        span_px: Some(300.0),
        height: 600.0,
        auto: Some((100.0, 110.0)),
    };
    let price_pan = |price| Effect::PanPrice {
        delta_px: 2.0,
        height: 600.0,
        auto: (100.0, 110.0),
        price,
    };
    let mut model = Model::default();
    let right = model.viewport.right_edge_bar(100);
    model.tape_drag.moves_time(Some(1.0), [8.0, 1.0]);
    let tape = Effect::PanTape {
        delta_px: 5.0,
        span_px: 300.0,
    };
    assert_eq!(
        update(&mut model, pan.clone()),
        [tape.clone(), price_pan(false)]
    );
    assert_eq!(
        model.viewport.right_edge_bar(100),
        right,
        "candles untouched"
    );
    model.tape_drag.moves_time(Some(2.0), [1.0, 8.0]);
    assert_eq!(update(&mut model, pan), [tape, price_pan(true)]);
}
/// A price drag's wobble never takes a live side off live; candles already
/// held in the past pan both ways.
#[test]
fn only_a_drag_that_set_off_sideways_moves_a_live_side_in_time() {
    let (still, down, across) = ([1.0, 2.0], [3.0, 90.0], [90.0, 3.0]);
    for (name, past, tape, travel, moves) in [
        ("live candles, unjudged", false, false, still, false),
        ("live candles, down", false, false, down, false),
        ("live candles, across", false, false, across, true),
        ("past candles, down", true, false, down, true),
        ("tape, down", false, true, down, false),
        ("tape beside past candles, down", true, true, down, false),
        ("tape, across", false, true, across, true),
    ] {
        let mut model = Model::default();
        if past {
            model.viewport.pan_pixels(300.0, 400);
        }
        let moved = model.drag_moves_time(Some(1.0), travel, tape);
        assert_eq!(moved, moves, "{name}");
    }
}
