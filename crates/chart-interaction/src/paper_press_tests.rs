use super::*;

#[test]
fn chrome_under_the_pointer_comes_from_any_of_its_sources() {
    let rows: [(&str, PanePointer, bool); 4] = [
        ("bare canvas", PanePointer::default(), false),
        (
            "floating panel",
            PanePointer {
                over_floating: true,
                ..PanePointer::default()
            },
            true,
        ),
        (
            "pane chrome",
            PanePointer {
                on_pane_chrome: true,
                ..PanePointer::default()
            },
            true,
        ),
        (
            "lane handle",
            PanePointer {
                on_lane_handle: true,
                ..PanePointer::default()
            },
            true,
        ),
    ];
    for (name, pointer, want) in rows {
        assert_eq!(pointer.on_chrome(), want, "{name}");
    }
}

#[test]
fn a_handle_may_claim_only_under_the_pointer_tool_with_a_modifier_off_chrome() {
    let tool = PanePointer {
        pointer_tool: true,
        ..PanePointer::default()
    };
    let rows: [(&str, PanePointer, bool); 7] = [
        (
            "shift",
            PanePointer {
                shift: true,
                ..tool
            },
            true,
        ),
        (
            "command",
            PanePointer {
                command: true,
                ..tool
            },
            true,
        ),
        ("alt", PanePointer { alt: true, ..tool }, true),
        ("no modifier", tool, false),
        (
            "another tool",
            PanePointer {
                shift: true,
                ..PanePointer::default()
            },
            false,
        ),
        (
            "floating chrome",
            PanePointer {
                shift: true,
                over_floating: true,
                ..tool
            },
            false,
        ),
        (
            "lane handle",
            PanePointer {
                alt: true,
                on_lane_handle: true,
                ..tool
            },
            false,
        ),
    ];
    for (name, pointer, want) in rows {
        assert_eq!(pointer.handle_may_claim(), want, "{name}");
    }
}

#[test]
fn the_wheel_travel_falls_back_to_x_when_a_modifier_turned_it() {
    let rows: [(&str, (f32, f32), f32); 4] = [
        ("vertical", (0.0, 3.0), 3.0),
        ("both, vertical wins", (5.0, -2.0), -2.0),
        ("turned horizontal by a modifier", (-4.0, 0.0), -4.0),
        ("still", (0.0, 0.0), 0.0),
    ];
    for (name, (x, y), want) in rows {
        assert_eq!(wheel_travel(x, y), want, "{name}");
    }
}

/// What the hand did between the press and the release, all in one frame or with
/// the press in an earlier one. A click counts by its own place and keys; a hand
/// that went away and came back is no click.
#[test]
fn a_frame_of_events_reads_as_the_hand_that_let_go() {
    use HandEvent::{Blurred, Keys, Moved};
    const AT: [f32; 2] = [100.0, 100.0];
    const FAR: [f32; 2] = [100.0, 160.0];
    let button = |down, at, keys| HandEvent::Button(at, down, keys);
    let (down, up) = (button(true, AT, 'S'), button(false, AT, 'S'));
    let earlier = Some(AT);
    // (what, press of an earlier frame, events, broken, place and keys)
    let rows = [
        (
            "a click in one frame",
            None,
            vec![Moved(AT), down, up],
            false,
            (AT, 'S'),
        ),
        (
            "then gone",
            None,
            vec![down, up, Moved(FAR), Keys('-')],
            false,
            (AT, 'S'),
        ),
        (
            "let go, then gone",
            earlier,
            vec![up, Moved(FAR), Keys('-')],
            false,
            (AT, 'S'),
        ),
        (
            "let go, then no focus",
            earlier,
            vec![up, Blurred],
            false,
            (AT, 'S'),
        ),
        (
            "a tremble",
            earlier,
            vec![Moved([103.0, 104.0]), up],
            false,
            (AT, 'S'),
        ),
        (
            "from afar",
            None,
            vec![Moved(FAR), Moved(AT), down, up],
            false,
            (AT, 'S'),
        ),
        (
            "away and back",
            earlier,
            vec![Moved(FAR), Moved(AT), up],
            true,
            (AT, 'S'),
        ),
        (
            "a whole drag",
            None,
            vec![down, button(false, FAR, 'S')],
            true,
            (FAR, 'S'),
        ),
        (
            "focus and back",
            earlier,
            vec![Blurred, up],
            true,
            (AT, 'S'),
        ),
        (
            "key up and back",
            earlier,
            vec![Keys('-'), Keys('S'), up],
            true,
            (AT, 'S'),
        ),
        (
            "key after the press",
            None,
            vec![button(true, AT, '-'), Keys('S'), up],
            true,
            (AT, 'S'),
        ),
    ];
    for (what, from, events, broken, (at, keys)) in rows {
        let hand = Hand::read(events, (Some(FAR), '-', false), from, 6.0);
        assert_eq!(hand.broken, broken, "{what}");
        assert_eq!((hand.at, hand.keys), (Some(at), keys), "{what}");
    }

    // The button is down again: the frame ends as the window says, and the old
    // drag does not spoil the new press.
    let events = [Moved(FAR), button(false, FAR, 'S'), down];
    let hand = Hand::read(events, (Some(AT), 'S', true), earlier, 6.0);
    let pressed = Hand {
        at: Some(AT),
        keys: 'S',
        pressed_at: Some(AT),
        broken: false,
    };
    assert_eq!(hand, pressed);
}
