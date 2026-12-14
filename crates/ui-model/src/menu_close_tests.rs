use super::*;

#[test]
fn only_a_press_outside_that_clicks_or_drags_closes_the_menu() {
    use Gesture::{Click, Drag, Held};
    let rows = [
        (
            "press outside, released as a click",
            true,
            Some(true),
            Click,
            true,
        ),
        (
            "press outside that turns into a drag",
            true,
            Some(true),
            Drag,
            true,
        ),
        ("press outside still held", true, Some(true), Held, false),
        ("tick inside the menu", true, Some(false), Click, false),
        ("drag inside the menu", true, Some(false), Drag, false),
        (
            "the click that opened the menu",
            false,
            Some(true),
            Click,
            false,
        ),
        ("no press since the menu opened", true, None, Click, false),
    ];
    for (row, was_open, pressed, gesture, closes) in rows {
        let mut press = MenuPress::default();
        assert_eq!(
            press.pass(was_open, pressed, false, gesture),
            closes,
            "{row}"
        );
    }
}

#[test]
fn a_click_outranks_the_drag_flag_of_its_release() {
    let rows = [
        ("click", true, false, Gesture::Click),
        ("click after a long hold", true, true, Gesture::Click),
        ("drag", false, true, Gesture::Drag),
        ("neither", false, false, Gesture::Held),
    ];
    for (row, clicked, dragging, gesture) in rows {
        assert_eq!(Gesture::of(clicked, dragging), gesture, "{row}");
    }
}

#[test]
fn a_press_outside_that_turns_into_a_drag_closes_the_menu() {
    let mut press = MenuPress::default();
    assert!(
        !press.pass(true, Some(true), true, Gesture::Held),
        "the press"
    );
    assert!(
        !press.pass(true, None, true, Gesture::Held),
        "within click range"
    );
    assert!(
        press.pass(true, None, true, Gesture::Drag),
        "the drag closes it"
    );
    assert_eq!(
        press,
        MenuPress::default(),
        "the closing press is forgotten"
    );
}

#[test]
fn a_drag_begun_on_a_submenu_keeps_its_site_after_the_submenu_closes() {
    let mut press = MenuPress::default();
    assert!(!press.pass(true, Some(false), true, Gesture::Held));
    assert!(!press.pass(true, None, true, Gesture::Drag));
    assert!(!press.pass(true, None, false, Gesture::Held), "the release");
}

#[test]
fn a_press_left_from_an_earlier_opening_is_dropped_when_the_menu_reopens() {
    let mut press = MenuPress::default();
    assert!(!press.pass(true, Some(true), true, Gesture::Held));
    // Closed by Escape mid-press, the menu shows no pass until it reopens.
    assert!(
        !press.pass(false, None, false, Gesture::Click),
        "the reopening click"
    );
    assert_eq!(press, MenuPress::default());
}
