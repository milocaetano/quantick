use super::*;

const HERE: [f32; 2] = [400.0, 120.0];

/// Whether a click counts at the end of `frames`: the time, over, down.
fn click(guard: &mut PressGuard, at: [f32; 2], frames: &[(f64, bool, bool)]) -> bool {
    let mut admits = false;
    for (now, over, down) in frames {
        admits = guard.admits("pause", at, *now, *over, *down);
    }
    admits
}

#[test]
fn a_press_counts_only_on_buttons_that_stood_still_and_that_the_pointer_was_off() {
    let off = |now| (now, false, false);
    let press = |now| (now, true, true);
    let up = |now| (now, true, false);
    let rows = [
        (
            "in time",
            vec![off(0.0), off(0.4), off(0.8), press(1.0), up(1.1)],
            true,
        ),
        ("too soon", vec![off(0.0), press(0.4), up(0.5)], false),
        (
            "begun too soon, let go in time",
            vec![off(0.0), off(0.4), press(0.7), press(0.9), up(1.0)],
            false,
        ),
        (
            "they came up under the pointer",
            vec![up(0.0), up(0.4), up(0.8), press(0.9), up(1.0)],
            false,
        ),
        (
            "gone and back",
            vec![off(0.0), off(0.4), off(0.8), off(2.0), press(2.1), up(2.2)],
            false,
        ),
    ];
    for (row, frames, counts) in rows {
        let mut guard = PressGuard::default();
        assert_eq!(click(&mut guard, HERE, &frames), counts, "{row}");
    }
}

#[test]
fn buttons_that_moved_or_ask_something_else_start_again() {
    let settled = || {
        let mut guard = PressGuard::default();
        let still = [
            (0.0, false, false),
            (0.4, false, false),
            (0.8, false, false),
        ];
        assert!(click(&mut guard, HERE, &still));
        guard
    };
    let press = [(1.0, true, true), (1.1, true, false)];
    assert!(click(&mut settled(), HERE, &press));
    assert!(!click(&mut settled(), [400.0, 180.0], &press), "moved");
    let mut other = settled();
    assert!(!other.admits("stop", HERE, 1.0, true, true));
}
