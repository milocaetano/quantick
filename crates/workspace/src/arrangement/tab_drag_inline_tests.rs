use super::*;
use crate::{arrangement::windows::TabWindows, lifetime::WorkspaceId};
fn point(x: f32, y: f32) -> Point {
    Point { x, y }
}
fn rect(x: f32) -> Rect {
    Rect {
        min: point(x, 0.0),
        max: point(x + 100.0, 40.0),
    }
}
#[test]
fn reorder_counts_insertion_after_excluding_dragged_chip_and_escape_wins_release() {
    let mut windows = TabWindows::new(WorkspaceId(1), TabId(1));
    windows.append(TabId(2));
    windows.append(TabId(3));
    let drag = windows.begin_drag(TabId(1)).unwrap();
    let strip = Strip {
        window: WindowId::ROOT,
        bounds: Rect {
            min: point(0.0, 0.0),
            max: point(400.0, 40.0),
        },
        chips: vec![
            (TabId(1), 0, rect(0.0)),
            (TabId(2), 1, rect(100.0)),
            (TabId(3), 2, rect(200.0)),
        ],
        exclusions: vec![],
        chrome: Rect {
            min: point(0.0, 0.0),
            max: point(500.0, 40.0),
        },
        order: vec![TabId(1), TabId(2), TabId(3)],
    };
    assert_eq!(
        destination(drag, point(190.0, 10.0), std::slice::from_ref(&strip)).position,
        1
    );
    assert_eq!(
        destination(drag, point(350.0, 10.0), std::slice::from_ref(&strip)).position,
        2
    );
    let before = windows.clone();
    let mut gesture = Gesture::default();
    gesture.begin(drag);
    assert!(
        gesture
            .release(point(500.0, 10.0), &[strip], true)
            .is_none()
    );
    assert!(gesture.active().is_none());
    assert_eq!(windows, before);
}
#[test]
fn physical_desktop_coordinates_support_negative_origins_and_scaled_strips() {
    let windows = TabWindows::new(WorkspaceId(1), TabId(1));
    let drag = windows.begin_drag(TabId(1)).unwrap();
    let strip = Strip {
        window: WindowId(2),
        bounds: Rect {
            min: point(-1800.0, -900.0),
            max: point(-900.0, -822.0),
        },
        chips: vec![(
            TabId(2),
            0,
            Rect {
                min: point(-1700.0, -900.0),
                max: point(-1400.0, -822.0),
            },
        )],
        exclusions: vec![],
        chrome: Rect {
            min: point(-1800.0, -900.0),
            max: point(-800.0, -822.0),
        },
        order: vec![TabId(2)],
    };
    assert_eq!(
        destination(drag, point(-1500.0, -850.0), &[strip]).target,
        TransferTarget::Window(WindowId(2))
    );
    assert_eq!(
        destination(drag, point(0.0, 80.0), &[]).target,
        TransferTarget::NewWindow
    );
}

#[test]
fn overflow_reveal_keeps_drag_origin_and_cancellation_preserves_every_strip() {
    let mut windows = TabWindows::new(WorkspaceId(1), TabId(1));
    for id in 2..=8 {
        windows.append(TabId(id));
    }
    let drag = windows.begin_drag(TabId(1)).unwrap();
    let strip = Strip {
        window: WindowId::ROOT,
        bounds: Rect {
            min: point(0.0, 0.0),
            max: point(220.0, 40.0),
        },
        chips: vec![(TabId(5), 4, rect(0.0)), (TabId(6), 5, rect(100.0))],
        exclusions: vec![Rect {
            min: point(190.0, 0.0),
            max: point(200.0, 40.0),
        }],
        chrome: Rect {
            min: point(0.0, 0.0),
            max: point(300.0, 40.0),
        },
        order: (1..=8).map(TabId).collect(),
    };
    let before = windows.clone();
    let mut gesture = Gesture::default();
    gesture.begin(drag);
    for _ in 0..12 {
        gesture.hover(point(185.0, 20.0), std::slice::from_ref(&strip));
    }
    assert_eq!(gesture.reveal(WindowId::ROOT), Some(6));
    assert_eq!(
        destination(drag, point(10.0, 20.0), std::slice::from_ref(&strip)).position,
        3,
        "hidden dragged chip is excluded from insertion positions"
    );
    assert!(
        !destination(drag, point(195.0, 20.0), std::slice::from_ref(&strip)).eligible,
        "a close target is not a reorder target"
    );
    assert!(
        gesture
            .release(point(185.0, 20.0), &[strip], true)
            .is_none()
    );
    assert_eq!(gesture.reveal(WindowId::ROOT), None);
    assert_eq!(windows, before);
}
#[test]
fn desktop_hit_testing_uses_each_monitor_scale_including_zoom() {
    let source = Point::physical(point(0.0, 0.0), point(-1160.0, 120.0), 1.5);
    let target = Point::physical(point(-1536.0, 83.2), point(144.0, 60.8), 1.25);
    assert_eq!(source.x, target.x);
    assert!((source.y - target.y).abs() < 0.001);
    assert_eq!(source, point(-1740.0, 180.0));
}
