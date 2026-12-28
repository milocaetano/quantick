use super::KeyHeard::{Down, FocusGained, FocusLost, Up};
use super::*;

const WATCHED: [char; 2] = ['b', 's'];

/// Each row is a window's passes, the keys the system says are held when asked,
/// and how many presses are new in each pass.
#[test]
fn only_a_key_that_went_down_in_this_window_is_a_new_press() {
    let (press, up) = (Down('b', ()), Up('b'));
    type Row<'a> = (
        &'a str,
        &'a [char],
        &'a [&'a [KeyHeard<char, ()>]],
        &'a [usize],
    );
    let rows: [Row<'_>; 9] = [
        (
            "held",
            &[],
            &[&[press], &[press], &[], &[press, press]],
            &[1, 0, 0, 0],
        ),
        (
            "pressed again",
            &[],
            &[&[press], &[up], &[press]],
            &[1, 0, 1],
        ),
        ("twice in a pass", &[], &[&[press, up, press]], &[2]),
        (
            "another key",
            &[],
            &[&[press], &[Down('s', ())], &[press]],
            &[1, 1, 0],
        ),
        (
            "held as the focus arrives",
            &['b'],
            &[&[FocusGained], &[press], &[press], &[up], &[press]],
            &[0, 0, 0, 0, 1],
        ),
        (
            "heard with the focus, before the system is asked",
            &[],
            &[&[FocusGained, press], &[press], &[up, press]],
            &[0, 0, 1],
        ),
        (
            "released and pressed again as the focus arrives",
            &['b'],
            &[&[FocusGained, press, up, press], &[press]],
            &[1, 0],
        ),
        (
            "nothing held as the focus arrives",
            &[],
            &[&[FocusGained], &[press], &[press]],
            &[0, 1, 0],
        ),
        (
            "released in another window",
            &[],
            &[&[press], &[FocusLost], &[FocusGained], &[press]],
            &[1, 0, 0, 1],
        ),
    ];
    for (name, held, passes, expected) in rows {
        let held = |key| held.contains(&key);
        let mut presses = KeyPresses::new(&WATCHED, |_| false);
        let counts = passes.iter().map(|pass| {
            presses.hear(pass.iter().copied(), &WATCHED, held);
            presses.fresh().count()
        });
        assert_eq!(counts.collect::<Vec<_>>(), expected, "{name}");
    }
}

/// A key set aside, held in this window or another, acts neither by its repeats
/// nor by those heard after the focus moved, until it is pressed again.
#[test]
fn a_key_set_aside_acts_only_once_pressed_again() {
    let press = Down('b', ());
    for passes in [
        [vec![press], vec![Up('b')]],
        [vec![FocusLost, FocusGained], vec![press, Up('b')]],
        // The release a window hears as it loses the focus.
        [vec![Up('b'), FocusLost], vec![FocusGained, press, Up('b')]],
    ] {
        let mut presses = KeyPresses::new(&WATCHED, |_| false);
        presses.hear([press], &WATCHED, |_| true);
        presses.hear([press], &WATCHED, |_| true);
        let counts =
            |presses: &KeyPresses<_, _>| (presses.fresh().count(), presses.acting().count());
        assert_eq!(counts(&presses), (0, 1), "a repeat");
        assert_eq!(presses.down(), ['b']);
        presses.set_aside(&['b']);
        assert_eq!(counts(&presses), (0, 0));
        for pass in passes {
            presses.hear(pass, &WATCHED, |_| true);
            assert_eq!(counts(&presses), (0, 0));
        }
        presses.hear([press, press], &WATCHED, |_| true);
        assert_eq!(counts(&presses), (1, 2), "pressed again");
    }
}

/// The passes of a key held as the focus arrives, or set aside, and whether its
/// press in the last one is new. A key no pass told of counts as new.
#[test]
fn a_press_is_new_only_for_a_key_not_held_before_it() {
    let (press, up) = (Down('b', ()), Up('b'));
    type Row<'a> = (&'a str, &'a [&'a [KeyHeard<char, ()>]], bool);
    let rows: [Row<'_>; 5] = [
        ("never heard", &[], true),
        ("pressed", &[&[press]], true),
        ("its repeat", &[&[press], &[press]], false),
        ("held over the focus", &[&[FocusGained], &[press]], false),
        ("its last repeat", &[&[FocusGained], &[press, up]], false),
    ];
    for (name, passes, new) in rows {
        let mut presses = KeyPresses::new(&WATCHED, |_| false);
        for pass in passes {
            presses.hear(pass.iter().copied(), &WATCHED, |_| true);
        }
        assert_eq!(presses.is_new('b'), new, "{name}");
        presses.set_aside(&['b']);
        assert!(!presses.is_new('b'), "{name}: set aside");
        presses.hear([up, press], &WATCHED, |_| true);
        assert!(presses.is_new('b'), "{name}: pressed again");
    }
}

#[test]
fn a_key_down_when_the_window_is_first_heard_is_not_new() {
    let mut presses = KeyPresses::new(&WATCHED, |key| key == 'b');
    presses.hear([Down('b', ()), Down('s', ())], &WATCHED, |_| false);
    assert_eq!(presses.fresh().collect::<Vec<_>>(), [('s', ())]);
}
