use super::*;

const BAR: PxRect = PxRect::from_min_max(Px::new(100.0, 100.0), Px::new(300.0, 132.0));
const ON_BAR: Px = Px::new(150.0, 110.0);
const ON_OBJECT: Px = Px::new(400.0, 400.0);
const ON_CANVAS: Px = Px::new(700.0, 500.0);

fn screen() -> PxRect {
    PxRect::from_min_max(Px::new(0.0, 0.0), Px::new(1000.0, 700.0))
}

/// A focused, idle frame with no press.
fn frame(now_ms: u64) -> BarFrame {
    BarFrame {
        now_ms,
        dragging: false,
        press: None,
        press_layer: PressLayer::Other,
        zoomed: false,
        screen: screen(),
        focused: true,
        secondary_click: None,
    }
}

fn pressed(now_ms: u64, at: Px, started: f64, layer: PressLayer) -> BarFrame {
    BarFrame {
        press: Some((at, started)),
        press_layer: layer,
        ..frame(now_ms)
    }
}

/// A trend line selected on an idle chart.
fn scene() -> BarScene {
    BarScene {
        selection: Some(BarSelection {
            index: 0,
            tool: DrawingTool::by_id("trend-line").unwrap(),
            target: BarTarget {
                tab_id: 1,
                pane_id: 10,
                drawing_id: 100,
            },
        }),
        press_pick: None,
        chart_area: Some(screen()),
        selected_bounds: Some(PxRect::from_min_max(
            Px::new(350.0, 350.0),
            Px::new(450.0, 450.0),
        )),
        armed: Tool::Pointer,
        covered: false,
    }
}

/// A bar shown once for [`scene`], drawn at [`BAR`].
fn shown() -> BarState {
    let mut bar = BarState::default();
    assert_eq!(bar.step_frame(&frame(0), &scene()).hidden, None);
    bar.set_rect(BAR);
    bar
}

#[test]
fn a_frame_hides_the_bar_by_the_first_rule_in_the_cascade() {
    let line = scene();
    let drawing = |scene: BarScene| BarScene {
        armed: Tool::Drawing(DrawingTool::by_id("horizontal-line").unwrap()),
        ..scene
    };
    let drag = |at, layer| BarFrame {
        dragging: true,
        ..pressed(10, at, 1.0, layer)
    };
    let rows: [(&str, BarFrame, BarScene, Option<BarHidden>); 11] = [
        ("idle", frame(10), line, None),
        (
            "no selection",
            drag(ON_CANVAS, PressLayer::Background),
            BarScene {
                selection: None,
                ..line
            },
            Some(BarHidden::NoSelection),
        ),
        (
            "a press on the canvas dismisses",
            pressed(10, ON_CANVAS, 1.0, PressLayer::Background),
            line,
            Some(BarHidden::Dismissed),
        ),
        (
            "a lost focus dismisses",
            BarFrame {
                focused: false,
                ..frame(10)
            },
            line,
            Some(BarHidden::Dismissed),
        ),
        (
            "a press on the selected object keeps the bar",
            pressed(10, ON_OBJECT, 1.0, PressLayer::Background),
            line,
            None,
        ),
        (
            "dismissal outranks an armed tool and a drag",
            drag(ON_CANVAS, PressLayer::Background),
            drawing(line),
            Some(BarHidden::Dismissed),
        ),
        (
            "an armed tool clears the bar",
            frame(10),
            drawing(line),
            Some(BarHidden::ArmedTool),
        ),
        (
            "an armed tool outranks a cover",
            frame(10),
            BarScene {
                covered: true,
                ..drawing(line)
            },
            Some(BarHidden::ArmedTool),
        ),
        (
            "the manager covers the bar",
            BarFrame {
                zoomed: true,
                ..frame(10)
            },
            BarScene {
                covered: true,
                ..line
            },
            Some(BarHidden::Covered),
        ),
        (
            "a zoom suppresses",
            BarFrame {
                zoomed: true,
                ..frame(10)
            },
            line,
            Some(BarHidden::Suppressed),
        ),
        (
            "a drag that began on the bar does not suppress it",
            drag(ON_BAR, PressLayer::Other),
            line,
            None,
        ),
    ];
    for (name, frame, scene, hidden) in rows {
        let mut bar = shown();
        assert_eq!(bar.step_frame(&frame, &scene).hidden, hidden, "{name}");
    }
}

#[test]
fn a_drag_on_the_canvas_suppresses_until_it_is_released() {
    // Moving the object itself: a press on it keeps the bar, the drag
    // holds it down until the release.
    let mut bar = shown();
    let drag = BarFrame {
        dragging: true,
        ..pressed(10, ON_OBJECT, 1.0, PressLayer::Background)
    };
    assert_eq!(
        bar.step_frame(&drag, &scene()).hidden,
        Some(BarHidden::Suppressed)
    );
    assert_eq!(bar.step_frame(&frame(20), &scene()).hidden, None);
}

#[test]
fn suppression_is_stepped_even_while_the_bar_stands_dismissed() {
    let mut bar = shown();
    let zoom_elsewhere = BarFrame {
        zoomed: true,
        ..pressed(10, ON_CANVAS, 1.0, PressLayer::Background)
    };
    assert_eq!(
        bar.step_frame(&zoom_elsewhere, &scene()).hidden,
        Some(BarHidden::Dismissed)
    );
    let back = pressed(20, ON_OBJECT, 2.0, PressLayer::Background);
    assert_eq!(
        bar.step_frame(&back, &scene()).hidden,
        Some(BarHidden::Suppressed),
        "the reopened bar sees the zoom it slept through"
    );
}

#[test]
fn without_a_selection_suppression_is_not_stepped() {
    let mut bar = BarState::default();
    let none = BarScene {
        selection: None,
        ..scene()
    };
    let zoom = BarFrame {
        zoomed: true,
        ..frame(10)
    };
    bar.step_frame(&zoom, &none);
    assert!(!bar.suppressed(10));
}

#[test]
fn a_press_on_the_bar_is_owned_before_a_lost_focus_drops_its_rect() {
    // Classified once per press: the frame that dismisses drops the rect,
    // and the held press must still not read as a canvas drag.
    let mut bar = shown();
    let unfocused = BarFrame {
        focused: false,
        ..pressed(10, ON_BAR, 1.0, PressLayer::Other)
    };
    assert_eq!(
        bar.step_frame(&unfocused, &scene()).hidden,
        Some(BarHidden::Dismissed)
    );
    assert_eq!(bar.last_rect(), None);
    let held = BarFrame {
        dragging: true,
        ..pressed(20, ON_BAR, 1.0, PressLayer::Other)
    };
    bar.step_frame(&held, &scene());
    assert!(!bar.suppressed(20), "the grip drag still owns its press");
}

#[test]
fn only_an_open_popover_owns_a_press_on_its_layer() {
    let drag_on_popover = |started| BarFrame {
        dragging: true,
        ..pressed(10, ON_CANVAS, started, PressLayer::Popover)
    };
    let mut bar = shown();
    bar.step_frame(&drag_on_popover(1.0), &scene());
    assert!(bar.suppressed(10), "a closed popover owns nothing");

    let mut bar = shown();
    bar.toggle_popover(Popover::Color, BAR);
    let show = bar.step_frame(&drag_on_popover(2.0), &scene());
    assert_eq!(show.hidden, None);
    assert_eq!(bar.popover(), Popover::Color);
}

#[test]
fn the_frame_reports_a_changed_selection_once() {
    let mut bar = BarState::default();
    assert!(bar.step_frame(&frame(0), &scene()).selection_changed);
    assert!(!bar.step_frame(&frame(10), &scene()).selection_changed);
}

fn brush() -> Tool {
    Tool::Drawing(DrawingTool::by_id("brush").unwrap())
}

/// The pencil armed on an empty chart: the bar's target is its preset.
fn pencil() -> BarScene {
    BarScene {
        selection: None,
        armed: brush(),
        selected_bounds: None,
        ..scene()
    }
}

/// The pencil armed over its finished stroke, selected.
fn stroke() -> BarScene {
    BarScene {
        selection: scene().selection.map(|selection| BarSelection {
            tool: DrawingTool::by_id("brush").unwrap(),
            ..selection
        }),
        armed: brush(),
        ..scene()
    }
}

/// A press on the chart's canvas at `started`, and its release a frame later.
fn click(bar: &mut BarState, scene: &BarScene, now_ms: u64, started: f64) -> Option<BarHidden> {
    let press = pressed(now_ms, ON_CANVAS, started, PressLayer::Background);
    bar.step_frame(&press, scene);
    bar.step_frame(&frame(now_ms + 5), scene).hidden
}

/// A bar armed with the pencil and drawn once at [`BAR`].
fn pencil_shown() -> BarState {
    let mut bar = BarState::default();
    assert_eq!(
        bar.step_frame(&frame(0), &pencil()).hidden,
        None,
        "arming opens it"
    );
    bar.set_rect(BAR);
    bar
}

#[test]
fn every_arm_of_the_pencil_opens_its_bar_and_a_chart_click_hides_it() {
    let mut bar = pencil_shown();
    assert_eq!(
        click(&mut bar, &pencil(), 10, 1.0),
        Some(BarHidden::NoSelection)
    );
    let pointer = BarScene {
        armed: Tool::Pointer,
        ..pencil()
    };
    assert_eq!(
        bar.step_frame(&frame(20), &pointer).hidden,
        Some(BarHidden::NoSelection),
        "put down, it closes"
    );
    assert_eq!(
        bar.step_frame(&frame(30), &pencil()).hidden,
        None,
        "armed again, it opens again"
    );
}

#[test]
fn only_the_pencil_owns_a_bar_with_nothing_selected() {
    for (row, armed) in [
        ("pointer", Tool::Pointer),
        ("crosshair", Tool::Crosshair),
        (
            "another drawing tool",
            Tool::Drawing(DrawingTool::by_id("rectangle").unwrap()),
        ),
    ] {
        let mut bar = BarState::default();
        let scene = BarScene { armed, ..pencil() };
        assert_eq!(
            bar.step_frame(&frame(0), &scene).hidden,
            Some(BarHidden::NoSelection),
            "{row}"
        );
    }
}

#[test]
fn a_press_on_the_pencil_bar_its_popover_or_off_the_chart_is_no_click() {
    let mut off_chart = pencil();
    off_chart.chart_area = Some(PxRect::from_min_max(
        Px::new(0.0, 0.0),
        Px::new(600.0, 400.0),
    ));
    for (row, at, layer, popover, scene) in [
        ("the bar", ON_BAR, PressLayer::Other, false, pencil()),
        (
            "its open popover",
            ON_CANVAS,
            PressLayer::Popover,
            true,
            pencil(),
        ),
        (
            "a panel over the chart",
            ON_CANVAS,
            PressLayer::Other,
            false,
            pencil(),
        ),
        (
            "past the chart's edge",
            ON_CANVAS,
            PressLayer::Background,
            false,
            off_chart,
        ),
    ] {
        let mut bar = pencil_shown();
        if popover {
            bar.toggle_popover(Popover::Color, BAR);
        }
        bar.step_frame(&pressed(10, at, 1.0, layer), &scene);
        assert_eq!(bar.step_frame(&frame(20), &scene).hidden, None, "{row}");
    }
}

#[test]
fn a_drag_on_the_chart_hides_the_pencil_bar_and_the_stroke_takes_its_own() {
    let mut bar = pencil_shown();
    let drag = BarFrame {
        dragging: true,
        ..pressed(10, ON_CANVAS, 1.0, PressLayer::Background)
    };
    assert_eq!(
        bar.step_frame(&drag, &pencil()).hidden,
        Some(BarHidden::NoSelection),
        "hidden mid-stroke"
    );
    assert_eq!(
        bar.step_frame(&frame(20), &stroke()).hidden,
        None,
        "the finished stroke is selected with its bar"
    );
}

#[test]
fn the_click_that_deselects_a_stroke_keeps_the_bar_and_the_next_hides_it() {
    // The pencil's press takes the selection away in the frame it lands.
    for (row, gap_ms) in [("fast double click", 5), ("two separate clicks", 2_000)] {
        let mut bar = BarState::default();
        bar.step_frame(&frame(0), &stroke());
        bar.set_rect(BAR);
        assert_eq!(click(&mut bar, &pencil(), 10, 1.0), None, "{row}: first");
        let second = 20 + gap_ms;
        assert_eq!(
            click(&mut bar, &pencil(), second, second as f64 / 1000.0),
            Some(BarHidden::NoSelection),
            "{row}: second"
        );
    }
}

#[test]
fn a_deselecting_press_that_draws_hides_the_bar_mid_stroke() {
    let mut bar = BarState::default();
    bar.step_frame(&frame(0), &stroke());
    let drag = BarFrame {
        dragging: true,
        ..pressed(10, ON_CANVAS, 1.0, PressLayer::Background)
    };
    assert_eq!(
        bar.step_frame(&drag, &pencil()).hidden,
        Some(BarHidden::Suppressed)
    );
}

#[test]
fn a_right_click_on_the_chart_brings_the_pencil_bar_back_at_the_press() {
    let mut bar = pencil_shown();
    click(&mut bar, &pencil(), 10, 1.0);
    let outside = BarFrame {
        secondary_click: Some(Px::new(2_000.0, 100.0)),
        ..frame(20)
    };
    assert_eq!(
        bar.step_frame(&outside, &pencil()).hidden,
        Some(BarHidden::NoSelection),
        "off the chart, nothing"
    );
    let right = BarFrame {
        secondary_click: Some(ON_CANVAS),
        ..frame(30)
    };
    assert_eq!(bar.step_frame(&right, &pencil()).hidden, None);
    assert_eq!(bar.pencil_anchor(), Some(ON_CANVAS));
    let size = Px::new(120.0, 40.0);
    assert_eq!(
        bar.pencil_position(screen(), 900.0, size),
        quantick_drawings::bar_placement::place_at_press(screen(), 900.0, Some(ON_CANVAS), size),
        "at the press, which outranks a parked bar"
    );
    let parked = Px::new(10.0, 10.0);
    bar.set_manual(parked);
    assert_eq!(bar.pencil_anchor(), None, "a grip drag parks it instead");
    assert_eq!(bar.pencil_position(screen(), 900.0, size), parked);
    let unarmed = BarScene {
        armed: Tool::Pointer,
        ..pencil()
    };
    assert_eq!(
        bar.step_frame(&right, &unarmed).hidden,
        Some(BarHidden::NoSelection),
        "without the pencil a right-click is the menu's"
    );
}

#[test]
fn over_a_selected_stroke_the_pencils_right_click_brings_its_bar_back() {
    let mut bar = BarState::default();
    bar.step_frame(&frame(0), &stroke());
    bar.set_rect(BAR);
    let right_press = pressed(10, ON_CANVAS, 1.0, PressLayer::Background);
    assert_eq!(
        bar.step_frame(&right_press, &stroke()).hidden,
        Some(BarHidden::Dismissed)
    );
    let right = BarFrame {
        secondary_click: Some(ON_CANVAS),
        ..frame(20)
    };
    assert_eq!(bar.step_frame(&right, &stroke()).hidden, None);
}

#[test]
fn a_cover_or_a_zoom_hides_the_open_pencil_bar() {
    let covered = BarScene {
        covered: true,
        ..pencil()
    };
    let zoom = BarFrame {
        zoomed: true,
        ..frame(10)
    };
    for (row, frame, scene, hidden) in [
        ("covered", frame(10), covered, BarHidden::Covered),
        ("zoomed", zoom, pencil(), BarHidden::Suppressed),
    ] {
        let mut bar = pencil_shown();
        assert_eq!(bar.step_frame(&frame, &scene).hidden, Some(hidden), "{row}");
    }
}
