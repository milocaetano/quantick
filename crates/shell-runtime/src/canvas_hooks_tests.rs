use quantick_workspace::canvas::{CanvasCommand, CanvasRect, CanvasState, Drawn, preset};

use super::{canvas_hooks, hold_from_hook};

#[test]
fn once_after_paint_hooks_keep_their_boundaries() {
    let mut hooked = false;
    assert_eq!(
        canvas_hooks(false, &mut hooked, || panic!("before paint")),
        (false, vec![])
    );
    assert!(!hooked);
    assert_eq!(
        canvas_hooks(true, &mut hooked, || ("1".into(), String::new())),
        (true, vec![])
    );
    assert!(hooked);
    assert_eq!(
        canvas_hooks(true, &mut hooked, || panic!("already consumed")),
        (false, vec![])
    );
}

#[test]
fn hold_waits_for_a_float_and_never_overwrites_a_pinned_pointer() {
    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let area = CanvasRect::new(10.0, 20.0, 1000.0, 600.0);
    let drawn = Drawn {
        area,
        columns: false,
    };
    assert!(hold_from_hook(&state, || "0:0.25,0.5".into(), area, false).is_none());
    state
        .execute(
            None,
            drawn,
            CanvasCommand::Float {
                slot: 0,
                rect: None,
            },
        )
        .unwrap();
    let (_, point) = hold_from_hook(&state, || "0:0.25,0.5".into(), area, false).unwrap();
    assert_eq!(point, (260.0, 320.0));
    assert!(hold_from_hook(&state, || panic!("read while pinned"), area, true).is_none());
    assert!(hold_from_hook(&state, || "bad".into(), area, false).is_none());
}
