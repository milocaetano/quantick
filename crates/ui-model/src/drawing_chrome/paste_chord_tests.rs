use super::{PasteChord, PasteSignals};

const NONE: PasteSignals = PasteSignals {
    event: false,
    chord: false,
    pressed: false,
    released: false,
};
const HELD: PasteSignals = PasteSignals {
    chord: true,
    ..NONE
};
const TEXT_PRESS: PasteSignals = PasteSignals {
    event: true,
    ..HELD
};
const KEY_PRESS: PasteSignals = PasteSignals {
    pressed: true,
    ..HELD
};
const PLAIN_PRESS: PasteSignals = PasteSignals {
    pressed: true,
    ..NONE
};
const RELEASE_HELD: PasteSignals = PasteSignals {
    released: true,
    ..HELD
};
const RELEASE_BARE: PasteSignals = PasteSignals {
    released: true,
    ..NONE
};
const BARE_EVENT: PasteSignals = PasteSignals {
    event: true,
    ..NONE
};

/// Each row is one gesture's frames and the frames that paste.
#[test]
fn a_paste_gesture_pastes_once_on_its_first_signal() {
    let rows: [(&str, &[PasteSignals], &[bool]); 9] = [
        (
            "text clipboard, Ctrl released last",
            &[TEXT_PRESS, RELEASE_HELD],
            &[true, false],
        ),
        (
            "text clipboard, Ctrl released first",
            &[TEXT_PRESS, RELEASE_BARE],
            &[true, false],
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
            "a platform that sends the pressed key",
            &[KEY_PRESS, RELEASE_HELD],
            &[true, false],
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
            "a platform paste with no chord, twice",
            &[BARE_EVENT, BARE_EVENT],
            &[true, true],
        ),
        (
            "the next gesture pastes again",
            &[TEXT_PRESS, RELEASE_BARE, TEXT_PRESS, RELEASE_HELD],
            &[true, false, true, false],
        ),
    ];
    for (row, frames, expected) in rows {
        let mut chord = PasteChord::default();
        let pasted: Vec<bool> = frames.iter().map(|&frame| chord.observe(frame)).collect();
        assert_eq!(pasted, expected, "{row}");
    }
}
