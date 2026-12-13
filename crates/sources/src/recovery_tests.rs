use super::*;

#[test]
fn the_licence_follows_its_own_rolls_and_no_hand() {
    let mut roll = AutoRoll::default();
    roll.arm("WINV26");
    assert!(roll.armed_for("WINV26") && !roll.armed_for("WINZ26"));
    roll.switched_to("WINV26");
    assert!(
        roll.armed_for("WINV26"),
        "the restored contract's own spawn"
    );
    roll.rolling("WINV26", "WINZ26", true);
    roll.switched_to("WINZ26");
    assert!(roll.armed_for("WINZ26"), "its own roll carries it along");
    assert_eq!(
        roll.take_rolled(),
        Some(("WINV26".to_owned(), "WINZ26".to_owned()))
    );
    assert_eq!(roll.take_rolled(), None);
    roll.switched_to("WING27");
    assert!(!roll.is_armed(), "a hand switch takes the tab over");
    roll.switched_to("WINZ26");
    assert!(
        !roll.armed_for("WINZ26"),
        "and coming back by hand re-arms nothing"
    );

    roll.arm("WINV26");
    assert!(
        roll.armed_for("WINV26"),
        "arming again forgets what was decided"
    );
    roll.rolling("WINV26", "WINZ26", false);
    assert!(!roll.is_armed(), "a pressed roll is a hand");

    roll.arm("WINV26");
    roll.rolling("WINV26", "WINZ26", true);
    roll.rolling("WINZ26", "WINV26", true);
    assert!(
        !roll.armed_for("WINV26"),
        "a configured cycle does not loop: WINV26 was decided already"
    );
}

#[test]
fn a_refusal_is_said_once_until_it_changes() {
    let mut roll = AutoRoll::default();
    assert!(roll.refusal_is_news("paper"));
    assert!(!roll.refusal_is_news("paper"));
    assert!(roll.refusal_is_news("gesture"));
    roll.rolling("A", "B", true);
    assert!(
        roll.refusal_is_news("gesture"),
        "a roll starts the count over"
    );
}
