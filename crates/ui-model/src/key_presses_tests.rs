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

#[test]
fn a_key_down_when_the_window_is_first_heard_is_not_new() {
    let mut presses = KeyPresses::new(&WATCHED, |key| key == 'b');
    presses.hear([Down('b', ()), Down('s', ())], &WATCHED, |_| false);
    assert_eq!(presses.fresh().collect::<Vec<_>>(), [('s', ())]);
}
