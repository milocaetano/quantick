use super::*;

const FLOW: PaneSide = PaneSide::Flow;
const TOP: PaneSide = PaneSide::Time(0);
const BOTTOM: PaneSide = PaneSide::Time(1);

fn drawn(flow: bool, context: &[bool]) -> DrawnPanes {
    DrawnPanes::new(flow, context.iter().copied())
}

#[test]
fn every_drawn_pane_takes_focus_in_every_combination() {
    // Each layout × collapse state the canvas can draw, as what it draws.
    let states: [(&str, bool, &[bool]); 9] = [
        ("flow", true, &[]),
        ("time", false, &[true]),
        ("time+flow", true, &[true]),
        ("time+flow, context put away", true, &[false]),
        ("time+flow, flow put away", false, &[true]),
        ("time+time+flow", true, &[true, true]),
        ("time+time+flow, flow put away", false, &[true, true]),
        ("time+time+flow, top collapsed", true, &[false, true]),
        ("time+time+flow, bottom collapsed", true, &[true, false]),
    ];
    for (name, flow, context) in states {
        let panes = drawn(flow, context);
        for side in [FLOW, TOP, BOTTOM] {
            let resolved = resolve_focus(side, panes);
            if panes.shows(side) {
                assert_eq!(
                    resolved,
                    Some(side),
                    "{name}: a click on {side:?} must hold"
                );
            } else {
                let fallback = resolved.expect("a drawn pane to fall back to");
                assert!(
                    panes.shows(fallback),
                    "{name}: {side:?} fell to hidden {fallback:?}"
                );
            }
        }
    }
}

#[test]
fn the_bottom_chart_keeps_focus_with_the_flow_pane_put_away() {
    assert_eq!(
        resolve_focus(BOTTOM, drawn(false, &[true, true])),
        Some(BOTTOM)
    );
}

#[test]
fn a_hidden_pane_falls_back_to_the_top_drawn_context_chart() {
    assert_eq!(resolve_focus(FLOW, drawn(false, &[true, true])), Some(TOP));
    assert_eq!(
        resolve_focus(TOP, drawn(true, &[false, true])),
        Some(BOTTOM)
    );
    assert_eq!(resolve_focus(BOTTOM, drawn(true, &[true])), Some(TOP));
    assert_eq!(resolve_focus(TOP, drawn(true, &[false])), Some(FLOW));
}

#[test]
fn nothing_drawn_leaves_the_fallback_to_the_caller() {
    assert_eq!(resolve_focus(TOP, drawn(false, &[])), None);
}

#[test]
fn only_a_split_has_focus_to_mark() {
    assert_eq!(drawn(true, &[]).count(), 1);
    assert_eq!(drawn(false, &[true, false]).count(), 1);
    assert_eq!(drawn(false, &[true, true]).count(), 2);
    assert_eq!(drawn(true, &[true, true]).count(), 3);
}

#[test]
fn a_press_focuses_the_open_pane_it_lands_on_unless_chrome_or_a_layer_owns_it() {
    let press = |under: DrawnPanes, open: DrawnPanes| PressFacts {
        under,
        open,
        ..PressFacts::default()
    };
    let all_open = drawn(true, &[true, true, true]);
    let rows: [(&str, PressFacts, Option<PaneSide>); 9] = [
        (
            "third context pane",
            press(drawn(false, &[false, false, true]), all_open),
            Some(PaneSide::Time(2)),
        ),
        ("flow pane", press(drawn(true, &[]), all_open), Some(FLOW)),
        ("between bands", press(drawn(false, &[]), all_open), None),
        (
            "collapsed band",
            press(drawn(false, &[true]), drawn(true, &[false, true])),
            None,
        ),
        (
            "folded flow side",
            press(drawn(true, &[]), drawn(false, &[true])),
            None,
        ),
        (
            "shared edge takes the top open band",
            press(drawn(false, &[true, true]), all_open),
            Some(TOP),
        ),
        (
            "edge of a collapsed band",
            press(drawn(false, &[true, true]), drawn(true, &[false, true])),
            Some(BOTTOM),
        ),
        (
            "on a header or capsule",
            PressFacts {
                on_chrome: true,
                ..press(drawn(true, &[true]), all_open)
            },
            None,
        ),
        (
            "on another layer",
            PressFacts {
                other_layer: true,
                ..press(drawn(true, &[true]), all_open)
            },
            None,
        ),
    ];
    for (name, facts, want) in rows {
        assert_eq!(press_focus(facts), want, "{name}");
    }
}

/// Every visible pane is a trading surface: the aim follows the pointer
/// onto an unfocused pane. A paper drag keeps the pane it started in
/// until the release. With the pointer off every pane the focused pane
/// answers, but only in the pass that draws it.
#[test]
fn the_aim_follows_the_pointer_a_drag_pins_it_and_focus_answers_in_its_pass() {
    let rows: [(&str, AimFacts, usize); 7] = [
        (
            "pointer on the unfocused context pane",
            aim_at(Some(1), 0),
            1,
        ),
        ("pointer on the flow pane", aim_at(Some(0), 0), 0),
        ("pointer off the canvas", aim_at(None, 0), 0),
        (
            "a drag keeps the pane it started in",
            AimFacts {
                dragging: true,
                pinned: Some(1),
                ..aim_at(Some(0), 0)
            },
            1,
        ),
        (
            "the pin is spent at the release",
            AimFacts {
                pinned: Some(1),
                ..aim_at(Some(0), 0)
            },
            0,
        ),
        (
            "a drag with no pin yet follows the pointer",
            AimFacts {
                dragging: true,
                ..aim_at(Some(0), 1)
            },
            0,
        ),
        (
            "focus drawn by another pass answers nowhere here",
            AimFacts {
                focus_kept: true,
                ..aim_at(None, 2)
            },
            NO_PANE,
        ),
    ];
    for (name, facts, want) in rows {
        assert_eq!(aim(facts), want, "{name}");
    }
}

fn aim_at(hovered: Option<usize>, focused: usize) -> AimFacts {
    AimFacts {
        hovered,
        focused,
        ..AimFacts::default()
    }
}

/// The pin is written after the pass, from the drag as it stands then.
/// The canvas's pass always writes it; a floating chart's solo pass
/// writes it only when it drew the aimed pane, so a solo pass of another
/// chart cannot spend a pin the canvas set.
#[test]
fn the_pin_follows_the_drag_and_a_solo_pass_writes_it_only_for_its_aim() {
    let rows: [(&str, Pass, bool, Option<usize>); 7] = [
        ("canvas pass, dragging", Pass::Canvas, true, Some(1)),
        ("canvas pass, released", Pass::Canvas, false, None),
        (
            "solo pass of the aim, dragging",
            Pass::Solo(Some(1)),
            true,
            Some(1),
        ),
        (
            "solo pass of the aim, released",
            Pass::Solo(Some(1)),
            false,
            None,
        ),
        (
            "solo pass of another chart, dragging",
            Pass::Solo(Some(2)),
            true,
            Some(3),
        ),
        (
            "solo pass of another chart, released",
            Pass::Solo(Some(2)),
            false,
            Some(3),
        ),
        (
            "solo pass that drew nothing",
            Pass::Solo(None),
            false,
            Some(3),
        ),
    ];
    for (name, pass, dragging, want) in rows {
        assert_eq!(pin_after(Some(3), 1, dragging, pass), want, "{name}");
    }
}
