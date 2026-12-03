use super::{PasteChord, PasteKeys};

const NONE: PasteKeys = PasteKeys {
    event: false,
    command: false,
    shift: false,
    v_pressed: false,
    v_released: false,
    insert_pressed: false,
    insert_released: false,
    focus_changed: false,
};
/// Ctrl held; with a non-text clipboard, the frame the press was swallowed.
const HELD: PasteKeys = PasteKeys {
    command: true,
    ..NONE
};
const TEXT_PRESS: PasteKeys = PasteKeys {
    event: true,
    ..HELD
};
const KEY_PRESS: PasteKeys = PasteKeys {
    v_pressed: true,
    ..HELD
};
const PLAIN_PRESS: PasteKeys = PasteKeys {
    v_pressed: true,
    ..NONE
};
const RELEASE_HELD: PasteKeys = PasteKeys {
    v_released: true,
    ..HELD
};
const RELEASE_BARE: PasteKeys = PasteKeys {
    v_released: true,
    ..NONE
};
const TAP_HELD: PasteKeys = PasteKeys {
    v_pressed: true,
    ..RELEASE_HELD
};
const TAP_BARE: PasteKeys = PasteKeys {
    v_pressed: true,
    ..RELEASE_BARE
};
const BARE_EVENT: PasteKeys = PasteKeys {
    event: true,
    ..NONE
};
const FOCUS: PasteKeys = PasteKeys {
    focus_changed: true,
    ..NONE
};
const SHIFT_HELD: PasteKeys = PasteKeys {
    shift: true,
    ..NONE
};
const INSERT_RELEASE_HELD: PasteKeys = PasteKeys {
    insert_released: true,
    ..SHIFT_HELD
};
const INSERT_RELEASE_BARE: PasteKeys = PasteKeys {
    insert_released: true,
    ..NONE
};
const INSERT_RELEASE_UNDER_CTRL: PasteKeys = PasteKeys {
    insert_released: true,
    ..HELD
};

/// Each row is one sequence of frames and the frames that paste.
#[test]
fn a_paste_gesture_pastes_once_on_its_first_signal() {
    let rows: [(&str, &[PasteKeys], &[bool]); 17] = [
        (
            "text clipboard, Ctrl released last",
            &[TEXT_PRESS, RELEASE_HELD],
            &[true, false],
        ),
        (
            "text clipboard, Ctrl released first",
            &[TEXT_PRESS, NONE, RELEASE_BARE],
            &[true, false, false],
        ),
        (
            "image clipboard, Ctrl released last",
            &[HELD, RELEASE_HELD],
            &[false, true],
        ),
        (
            "image clipboard, Ctrl released first",
            &[HELD, NONE, RELEASE_BARE],
            &[false, false, true],
        ),
        (
            "image clipboard, press and release in one frame",
            &[RELEASE_HELD],
            &[true],
        ),
        (
            "a platform that sends the pressed key",
            &[KEY_PRESS, RELEASE_HELD],
            &[true, false],
        ),
        (
            "a fast tap with the chord in one frame",
            &[TAP_HELD],
            &[true],
        ),
        (
            "key repeat while the chord is held",
            &[TEXT_PRESS, TEXT_PRESS, TEXT_PRESS, RELEASE_HELD],
            &[true, false, false, false],
        ),
        (
            "a plain keystroke is no paste",
            &[PLAIN_PRESS, RELEASE_BARE],
            &[false, false],
        ),
        (
            "a plain tap in one frame is no paste",
            &[TAP_BARE],
            &[false],
        ),
        (
            "a plain keystroke after an earlier chord is no paste",
            &[HELD, NONE, PLAIN_PRESS, RELEASE_BARE],
            &[false, false, false, false],
        ),
        (
            "a key pressed in another window, released here",
            &[FOCUS, RELEASE_BARE],
            &[false, false],
        ),
        (
            "a release lost to another window does not eat the next paste",
            &[TEXT_PRESS, FOCUS, FOCUS, TEXT_PRESS, RELEASE_HELD],
            &[true, false, false, true, false],
        ),
        (
            "a platform paste with no chord, twice",
            &[BARE_EVENT, BARE_EVENT],
            &[true, true],
        ),
        (
            "Shift+Insert, image clipboard, Shift released first",
            &[SHIFT_HELD, INSERT_RELEASE_BARE],
            &[false, true],
        ),
        (
            "Shift+Insert, image clipboard, Shift released last",
            &[SHIFT_HELD, INSERT_RELEASE_HELD],
            &[false, true],
        ),
        (
            "Insert under Ctrl alone is no chord",
            &[INSERT_RELEASE_UNDER_CTRL],
            &[false],
        ),
    ];
    for (row, frames, expected) in rows {
        let mut chord = PasteChord::default();
        let pasted: Vec<bool> = frames.iter().map(|&frame| chord.observe(frame)).collect();
        assert_eq!(pasted, expected, "{row}");
    }
}
