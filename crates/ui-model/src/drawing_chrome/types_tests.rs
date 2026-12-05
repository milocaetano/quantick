use super::{BarAsk, BarPress, Ground, InspectorActions, SavedDefault};

/// A save on the light chart says it stops short of the dark pane beside it.
#[test]
fn a_saved_default_names_the_charts_it_speaks_for() {
    let saved = SavedDefault::OneTool(Ground::Light);
    assert!(
        saved.message().contains("on light charts"),
        "{}",
        saved.message()
    );
    assert!(
        saved
            .hint("trend line")
            .contains("trend line objects on light charts")
    );
    let reset = SavedDefault::Forgotten(Ground::Dark);
    assert!(reset.message().contains("on dark charts"));
    assert!(reset.hint("fib").contains("default preset choice are kept"));
}

/// Each bar press lands on the applier's one field for it, and an edit on
/// the object raises `edited` whichever control made it.
#[test]
fn a_bar_ask_is_the_applier_s_actions() {
    let pressed = |press| {
        InspectorActions::from(&BarAsk {
            press: Some(press),
            ..BarAsk::default()
        })
    };
    for (row, press, field) in [
        (
            "hide",
            BarPress::ToggleHidden,
            pressed(BarPress::ToggleHidden).toggle_hidden,
        ),
        (
            "lock",
            BarPress::ToggleLock,
            pressed(BarPress::ToggleLock).toggle_lock,
        ),
        ("delete", BarPress::Delete, pressed(BarPress::Delete).delete),
        (
            "force",
            BarPress::ForceDelete,
            pressed(BarPress::ForceDelete).force_delete,
        ),
        (
            "cancel",
            BarPress::CancelDelete,
            pressed(BarPress::CancelDelete).cancel_delete,
        ),
        (
            "shared",
            BarPress::ToggleShared,
            pressed(BarPress::ToggleShared).edited,
        ),
        (
            "magnet",
            BarPress::ToggleMagnet,
            pressed(BarPress::ToggleMagnet).edited,
        ),
    ] {
        assert!(field, "{row}: {press:?}");
    }
    let settings = pressed(BarPress::OpenSettings);
    assert!(!(settings.edited || settings.delete || settings.toggle_lock));
    let restyled = BarAsk {
        restyled: true,
        ..BarAsk::default()
    };
    assert!(InspectorActions::from(&restyled).edited);
}
