use super::*;

fn press(edit: impl FnOnce(&mut DrawingKeyPress)) -> DrawingKeyPress {
    let mut keys = DrawingKeyPress::default();
    edit(&mut keys);
    keys
}

fn acts(keys: DrawingKeyPress) -> Vec<KeyAct> {
    plan(&keys, false, false).into_vec()
}

#[test]
fn each_chord_maps_to_its_one_act() {
    let rows: [(&str, DrawingKeyPress, &[KeyAct]); 18] = [
        ("nothing", press(|_| {}), &[]),
        ("Esc", press(|k| k.escape = true), &[KeyAct::CancelLayer]),
        ("Del", press(|k| k.delete = true), &[KeyAct::DeleteSelected]),
        (
            "Backspace",
            press(|k| k.backspace = true),
            &[KeyAct::DeleteSelected],
        ),
        (
            "Ctrl+Z",
            press(|k| (k.command, k.z) = (true, true)),
            &[KeyAct::Undo],
        ),
        ("plain Z", press(|k| k.z = true), &[]),
        (
            "Ctrl+Y",
            press(|k| (k.command, k.y) = (true, true)),
            &[KeyAct::Redo],
        ),
        (
            "Ctrl+Shift+Z",
            press(|k| (k.command, k.shift, k.z) = (true, true, true)),
            &[KeyAct::Redo],
        ),
        (
            "Alt+L",
            press(|k| (k.alt, k.l) = (true, true)),
            &[KeyAct::ToggleLock],
        ),
        ("plain L", press(|k| k.l = true), &[]),
        (
            "Alt+H",
            press(|k| (k.alt, k.h) = (true, true)),
            &[KeyAct::ToggleHide],
        ),
        (
            "Ctrl+D",
            press(|k| (k.command, k.d) = (true, true)),
            &[KeyAct::Duplicate],
        ),
        (
            "Ctrl+C",
            press(|k| (k.command, k.c) = (true, true)),
            &[KeyAct::Copy],
        ),
        (
            "copy event",
            press(|k| k.copy_event = true),
            &[KeyAct::Copy],
        ),
        ("plain C", press(|k| k.c = true), &[]),
        ("paste gesture", press(|k| k.paste = true), &[KeyAct::Paste]),
        (
            "Right+Up",
            press(|k| (k.right, k.up) = (true, true)),
            &[KeyAct::Nudge { bars: 1.0, px: 1.0 }],
        ),
        (
            "Shift+Left+Down",
            press(|k| (k.shift, k.left, k.down) = (true, true, true)),
            &[KeyAct::Nudge {
                bars: -10.0,
                px: -10.0,
            }],
        ),
    ];
    for (name, keys, expected) in rows {
        assert_eq!(acts(keys), expected, "{name}");
    }
}

#[test]
fn opposite_arrows_cancel_into_no_nudge() {
    assert_eq!(
        acts(press(
            |k| (k.left, k.right, k.up, k.down) = (true, true, true, true)
        )),
        []
    );
}

#[test]
fn placement_owns_backspace_and_swallows_delete() {
    let backspace = press(|k| k.backspace = true);
    assert_eq!(
        plan(&backspace, true, false).as_slice(),
        [KeyAct::StepBackDraft]
    );
    assert_eq!(
        plan(&press(|k| k.delete = true), true, false).as_slice(),
        []
    );
}

#[test]
fn delete_keys_over_the_dock_are_the_docks() {
    let both = press(|k| (k.delete, k.backspace) = (true, true));
    assert_eq!(plan(&both, false, true).as_slice(), []);
    assert_eq!(plan(&both, true, true).as_slice(), []);
    let escape = press(|k| k.escape = true);
    assert_eq!(plan(&escape, false, true).as_slice(), [KeyAct::CancelLayer]);
}

#[test]
fn escape_runs_before_edits_and_clipboard_before_the_nudge() {
    let keys = press(|k| {
        (k.escape, k.delete, k.command, k.z, k.d, k.c, k.right) =
            (true, true, true, true, true, true, true);
    });
    assert_eq!(
        acts(keys),
        [
            KeyAct::CancelLayer,
            KeyAct::DeleteSelected,
            KeyAct::Undo,
            KeyAct::Duplicate,
            KeyAct::Copy,
            KeyAct::Nudge { bars: 1.0, px: 0.0 },
        ]
    );
}
