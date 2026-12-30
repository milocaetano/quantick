use super::*;
use End::{Escape, Lost, Release};
use quantick_appearance::AxisMetrics;
use quantick_appearance::scene::testkit::FixedMeasure;

const WALL: f32 = 1000.0;

fn gutter(left: f32) -> FlowRect {
    FlowRect {
        left,
        top: 0.0,
        right: WALL,
        bottom: 400.0,
    }
}

/// How a drag ends.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Release,
    /// Esc with the button down, then the release.
    Escape,
    /// The button came up where nobody saw it.
    Lost,
}

/// The row's name, the gutter and the pane's right edge, where the press is and
/// whether an order tag took it, the travels, the end, and what [`drive`] tells.
type Row<'a> = (
    &'a str,
    (FlowRect, f32),
    (f32, bool),
    &'a [[f32; 2]],
    End,
    (bool, bool, Option<bool>),
);

/// Press at `press`, visit each travel of `path`, end: whether any move was
/// the price scale's, whether the last one was armed, and what was set.
fn drive(
    view: &mut PriceView,
    (gutter, wall): (FlowRect, f32),
    (press, taken): (f32, bool),
    path: &[[f32; 2]],
    end: End,
) -> (bool, bool, Option<bool>) {
    let from = [press, 200.0];
    let hand = AxisHand {
        at: Some(from),
        down: true,
        ..AxisHand::default()
    };
    let pressed = AxisHand {
        press: Some(from),
        taken,
        ..hand
    };
    let open = view.is_axis_open();
    assert_eq!(view.drag_axis(pressed, gutter, wall).set_open, None);
    let (mut scaled, mut armed, mut at) = (false, false, from);
    for [dx, dy] in path {
        at = [from[0] + dx, from[1] + dy];
        let step = view.drag_axis(
            AxisHand {
                at: Some(at),
                ..hand
            },
            gutter,
            wall,
        );
        assert_eq!(step.set_open, None, "nothing is set before the release");
        scaled |= step.scales;
        armed = step.armed_at.is_some();
    }
    let up = AxisHand {
        at: Some(at),
        released: end != End::Lost,
        ..AxisHand::default()
    };
    if end == End::Escape {
        let escape = AxisHand {
            escape: true,
            at: Some(at),
            ..hand
        };
        assert_eq!(
            view.drag_axis(escape, gutter, wall),
            AxisDragStep::default()
        );
        assert!(!view.is_axis_held(), "the next Esc is an armed order's");
        let on = AxisHand {
            at: Some([at[0], at[1] + 60.0]),
            ..hand
        };
        let step = view.drag_axis(on, gutter, wall);
        assert_eq!(
            step,
            AxisDragStep::default(),
            "a spent press scales nothing"
        );
    }
    let set = view.drag_axis(up, gutter, wall).set_open;
    assert!(!view.is_axis_held());
    assert_eq!(view.is_axis_open(), open, "the setting is the caller's");
    (scaled, armed, set)
}

/// The drag over whole paths, from an open gutter 44 px wide and from a strip.
#[test]
fn a_sideways_drag_past_the_threshold_moves_the_axis_on_release_alone() {
    let (open, strip) = (gutter(956.0), gutter(WALL - CLOSED_GUTTER_PX));
    let (scales, still) = (true, false);
    let (armed, idle) = (true, false);
    let rows: &[Row<'_>] = &[
        (
            "short of the threshold",
            (open, WALL),
            (958.0, false),
            &[[12.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "past it",
            (open, WALL),
            (958.0, false),
            &[[2.0, 0.0], [12.0, 0.0], [30.0, 2.0]],
            Release,
            (still, armed, Some(false)),
        ),
        (
            "past it and back",
            (open, WALL),
            (958.0, false),
            &[[30.0, 0.0], [10.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "Esc",
            (open, WALL),
            (958.0, false),
            &[[30.0, 0.0]],
            Escape,
            (still, armed, None),
        ),
        (
            "the button lost",
            (open, WALL),
            (958.0, false),
            &[[30.0, 0.0]],
            Lost,
            (still, armed, None),
        ),
        (
            "up first, then sideways",
            (open, WALL),
            (958.0, false),
            &[[1.0, -10.0], [40.0, -10.0]],
            Release,
            (scales, idle, None),
        ),
        (
            "sideways first, then up",
            (open, WALL),
            (958.0, false),
            &[[10.0, -1.0], [30.0, -90.0]],
            Release,
            (still, armed, Some(false)),
        ),
        (
            "into the plot",
            (open, WALL),
            (958.0, false),
            &[[-90.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "a gutter with another outside it",
            (open, 1044.0),
            (958.0, false),
            &[[30.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "on the plot, past the arrow's half",
            (open, WALL),
            (951.0, false),
            &[[30.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "off the arrow, on the numbers",
            (open, WALL),
            (970.0, false),
            &[[30.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "an order tag under the press",
            (open, WALL),
            (958.0, true),
            &[[30.0, 0.0]],
            Release,
            (scales, idle, None),
        ),
        (
            "a gutter narrower than twice the threshold",
            (gutter(970.0), WALL),
            (972.0, false),
            &[[16.0, 0.0]],
            Release,
            (still, armed, Some(false)),
        ),
        (
            "a strip pulled off the wall",
            (strip, WALL),
            (998.0, false),
            &[[-10.0, 0.0], [-30.0, 1.0]],
            Release,
            (still, armed, Some(true)),
        ),
        (
            "a strip pulled short",
            (strip, WALL),
            (998.0, false),
            &[[-12.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "a strip pushed at the wall",
            (strip, WALL),
            (998.0, false),
            &[[40.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "a click on the arrow",
            (strip, WALL),
            (998.0, false),
            &[[-2.0, 1.0]],
            Release,
            (still, idle, Some(true)),
        ),
        (
            "out past the threshold and back is no click",
            (strip, WALL),
            (998.0, false),
            &[[-30.0, 0.0], [0.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "not twice as far sideways as down is still the arrow's",
            (strip, WALL),
            (998.0, false),
            &[[-8.0, 5.0], [-40.0, 5.0]],
            Release,
            (still, armed, Some(true)),
        ),
        (
            "a click on the open axis's arrow",
            (open, WALL),
            (954.0, false),
            &[],
            Release,
            (still, idle, None),
        ),
        (
            "the column beside the strip's arrow",
            (strip, WALL),
            (994.0, false),
            &[[-40.0, 0.0]],
            Release,
            (still, idle, None),
        ),
        (
            "a strip dragged down",
            (strip, WALL),
            (998.0, false),
            &[[0.0, 20.0], [-40.0, 20.0]],
            Release,
            (scales, idle, None),
        ),
    ];
    for (name, at, press, path, end, expected) in rows {
        let mut view = PriceView::new();
        view.set_axis_open(at.0 != strip);
        let told = drive(&mut view, *at, *press, path, *end);
        assert_eq!(told, *expected, "{name}");
    }
}

/// Both arrows against the angle of the pull, in degrees from level: judged
/// once at 6 px, and only past twice as far up or down as sideways it scales.
#[test]
fn an_arrow_scales_only_when_pulled_clearly_up_or_down() {
    let (open, strip) = (gutter(956.0), gutter(WALL - CLOSED_GUTTER_PX));
    let arrows = [(open, 958.0, 1.0_f32, false), (strip, 998.0, -1.0, true)];
    for (at, press, toward, opens) in arrows {
        for (degrees, vertical) in [
            (30.0_f32, false),
            (45.0, false),
            (60.0, false),
            (75.0, true),
        ] {
            for down in [1.0, -1.0] {
                let (sin, cos) = degrees.to_radians().sin_cos();
                let to = |far: f32| [toward * far * cos, down * far * sin];
                let mut view = PriceView::new();
                view.set_axis_open(at != strip);
                let path = [to(4.0), to(8.0), to(60.0)];
                let told = drive(&mut view, (at, WALL), (press, false), &path, Release);
                let expected = (vertical, !vertical, (!vertical).then_some(opens));
                assert_eq!(
                    told, expected,
                    "{degrees} degrees, toward {toward}, y {down}"
                );
            }
        }
    }
}

/// Beside a split a closed strip's arrow stands just left of the split's grab.
#[test]
fn a_splits_grab_pushes_the_closed_arrow_left_of_it() {
    let strip = gutter(WALL - CLOSED_GUTTER_PX);
    for (x, opens) in [(988.0, false), (989.0, true), (993.0, true), (994.0, false)] {
        let mut view = PriceView::new();
        view.set_axis_open(false);
        let mut hand = AxisHand {
            press: Some([x, 200.0]),
            at: Some([x, 200.0]),
            down: true,
            split: 6.5,
            ..AxisHand::default()
        };
        view.drag_axis(hand, strip, WALL);
        (hand.press, hand.down, hand.released) = (None, false, true);
        let up = view.drag_axis(hand, strip, WALL);
        assert_eq!(up.set_open, opens.then_some(true), "{x}");
    }
}

/// A press on the chart beside a closed strip: up or down it scales at 3 px,
/// clearly sideways it pans at 6 px by the whole travel since the press, and what
/// it became it stays. It never moves the axis, and Esc is not its own.
#[test]
fn a_drag_on_the_chart_beside_a_strip_scales_or_pans_and_never_opens_it() {
    let strip = gutter(WALL - CLOSED_GUTTER_PX);
    let (still, scales) = ((false, [0.0; 2]), (true, [0.0; 2]));
    for (name, taken, wall, path, expected) in [
        ("a click", false, WALL, &[[2.0, 1.0]][..], still),
        ("up", false, WALL, &[[0.0, -3.0]], scales),
        ("as far up as sideways", false, WALL, &[[3.0, 3.0]], scales),
        ("twice as far sideways", false, WALL, &[[8.0, 4.0]], scales),
        ("sideways, short", false, WALL, &[[-5.5, 0.5]], still),
        ("left", false, WALL, &[[-6.0, 2.0]], (false, [-6.0, 2.0])),
        (
            "left, on past the opening pull, then up",
            false,
            WALL,
            &[[-5.0, 0.0], [-9.0, 1.0], [-80.0, 3.0], [-80.0, -60.0]],
            (false, [-80.0, -60.0]),
        ),
        ("right", false, WALL, &[[30.0, 0.0]], (false, [30.0, 0.0])),
        (
            "down, then sideways",
            false,
            WALL,
            &[[0.0, 4.0], [-80.0, 4.0]],
            scales,
        ),
        (
            "a gutter with another outside it",
            false,
            1044.0,
            &[[-30.0, 0.0]],
            (false, [-30.0, 0.0]),
        ),
        ("an order tag's press", true, WALL, &[[-30.0, 0.0]], scales),
    ] {
        let mut view = PriceView::new();
        view.set_axis_open(false);
        let from = [strip.left - 1.0, 200.0];
        let mut hand = AxisHand {
            press: Some(from),
            taken,
            at: Some(from),
            down: true,
            ..AxisHand::default()
        };
        view.drag_axis(hand, strip, wall);
        hand.press = None;
        let mut told = still;
        for [dx, dy] in path {
            hand.at = Some([from[0] + dx, from[1] + dy]);
            let step = view.drag_axis(hand, strip, wall);
            assert!(!view.is_axis_held(), "{name}: Esc is an armed order's");
            assert_eq!((step.armed_at, step.set_open), (None, None), "{name}");
            told.0 |= step.scales;
            if let Some((press, [x, y])) = step.pan {
                assert_eq!(press, from, "{name}");
                told.1 = [told.1[0] + x, told.1[1] + y];
            }
        }
        assert_eq!(told, expected, "{name}");
        hand.released = true;
        let up = view.drag_axis(hand, strip, wall);
        assert_eq!((up.pan, up.set_open), (None, None), "{name}: let go");
    }
}

/// Sideways, a press anywhere on a column pans, and on an arrow so does a pull
/// against it: nothing scales, opens or closes. Up or down it scales.
#[test]
fn a_sideways_drag_off_an_arrows_way_pans_and_never_moves_the_axis() {
    let (open, strip) = (gutter(956.0), gutter(WALL - CLOSED_GUTTER_PX));
    for (name, at, press, travel, scales) in [
        ("the open column, left", open, 980.0, [-30.0, 2.0], false),
        ("the open column, right", open, 980.0, [30.0, 0.0], false),
        ("against the open arrow", open, 956.0, [-30.0, 0.0], false),
        ("against the closed arrow", strip, 998.0, [30.0, 0.0], false),
        ("the open column, up", open, 980.0, [0.0, -30.0], true),
    ] {
        let mut view = PriceView::new();
        view.set_axis_open(at != strip);
        let from = [press, 200.0];
        let mut hand = AxisHand {
            press: Some(from),
            at: Some(from),
            down: true,
            ..AxisHand::default()
        };
        view.drag_axis(hand, at, WALL);
        hand.press = None;
        hand.at = Some([from[0] + travel[0], from[1] + travel[1]]);
        let step = view.drag_axis(hand, at, WALL);
        let panned = (!scales).then_some((from, travel));
        assert_eq!((step.scales, step.pan), (scales, panned), "{name}");
        (hand.down, hand.released) = (false, true);
        assert_eq!(view.drag_axis(hand, at, WALL).set_open, None, "{name}");
    }
}

/// A click moves nothing; a second one opens a strip, wherever it stands, and
/// leaves an open axis to the price scale's own double click.
#[test]
fn a_double_click_opens_a_strip_and_is_the_scales_on_an_open_axis() {
    for (open, left, wall) in [
        (true, 956.0, WALL),
        (false, WALL - CLOSED_GUTTER_PX, WALL),
        (false, WALL - CLOSED_GUTTER_PX, 1044.0),
    ] {
        let mut view = PriceView::new();
        view.set_axis_open(open);
        let at = (gutter(left), wall);
        let click = drive(&mut view, at, (left + 1.0, false), &[], End::Release);
        assert_eq!(click.2, None, "{open}: one click");
        let twice = AxisHand {
            at: Some([left + 1.0, 200.0]),
            released: true,
            double_clicked: true,
            ..AxisHand::default()
        };
        let step = view.drag_axis(twice, at.0, at.1);
        let expected = (open, (!open).then_some(true));
        assert_eq!((step.scales, step.set_open), expected, "{open}");
        // On the arrow, whose first click opened it.
        let again = AxisHand {
            at: Some([WALL - 1.0, 200.0]),
            ..twice
        };
        assert!(
            !view.drag_axis(again, at.0, at.1).scales,
            "{open}: no refit"
        );
    }
}

/// A drag whose pane stopped drawing does not come back to life under the next
/// press, when an order tag takes that one.
#[test]
fn a_press_an_order_tag_takes_drops_a_drag_left_in_the_hand() {
    let (mut view, open) = (PriceView::new(), gutter(956.0));
    let press = AxisHand {
        press: Some([958.0, 200.0]),
        at: Some([958.0, 200.0]),
        down: true,
        ..AxisHand::default()
    };
    view.drag_axis(press, open, WALL);
    assert!(view.is_axis_held());
    let taken = AxisHand {
        taken: true,
        ..press
    };
    assert!(view.drag_axis(taken, open, WALL).scales);
    assert!(!view.is_axis_held());
}

/// The preview stands at the width the release leaves, its words in the plot.
#[test]
fn the_preview_stands_where_the_release_leaves_the_axis() {
    let mut view = PriceView::new();
    let metrics = AxisMetrics {
        fixed_gutter: Some(60.0),
        ..AxisMetrics::default()
    };
    view.measure_inside_tags(&metrics);
    let strip = WALL - CLOSED_GUTTER_PX;
    for (open, left, edge, says) in [
        (true, 940.0, strip, "Release to close"),
        (false, strip, 940.0, "Release to open"),
    ] {
        view.set_axis_open(open);
        for y in [2.0, 200.0] {
            let step = AxisDragStep {
                armed_at: Some(y),
                ..AxisDragStep::default()
            };
            let prims = view.axis_drag_preview(step, gutter(left), &FixedMeasure);
            let [
                ScenePrim::Rect(ground, ..),
                ScenePrim::Rect(line, ..),
                ScenePrim::Plate(plate, ..),
                ScenePrim::Text(words),
            ] = prims.as_slice()
            else {
                panic!("the ground, the edge and the words: {prims:?}")
            };
            assert_eq!((ground[0], ground[2]), (940.0, WALL), "{says}");
            assert_eq!((line[0], words.text.as_str()), (edge, says));
            assert!(plate[2] < 940.0 && plate[1] >= 0.0, "{says}: {plate:?}");
        }
    }
}
