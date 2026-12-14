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
