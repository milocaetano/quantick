//! Which window may take a drop when title strips overlap, moved here from
//! the app's native window adapter.

use super::*;
use crate::{arrangement::windows::TabWindows, lifetime::WorkspaceId};

#[test]
fn only_the_exposed_same_process_window_can_receive_a_drop_even_when_strips_overlap() {
    let model = TabWindows::new(WorkspaceId(1), TabId(1));
    let child = WindowId(17);
    let bounds = Rect {
        min: Point { x: 0.0, y: 0.0 },
        max: Point { x: 200.0, y: 52.0 },
    };
    // The app's strips, in its window-id order: the root, then the child.
    let all: Vec<Strip> = [(WindowId::ROOT, TabId(1)), (child, TabId(2))]
        .into_iter()
        .map(|(window, tab)| Strip {
            window,
            bounds,
            chrome: bounds,
            chips: vec![(tab, 0, bounds)],
            exclusions: vec![],
            order: vec![tab],
        })
        .collect();
    // The app asks with no drag of its own in hand, and the native
    // adapter names the exposed window.
    let point = Point { x: 100.0, y: 10.0 };
    let exposed = |window| eligible_strips(None, point, &all, Exposure::Native(window));
    let candidates = exposed(Some(child)).unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].window, child,
        "window order and pointer capture cannot choose an occluded sibling"
    );
    let drop = destination(model.begin_drag(TabId(1)).unwrap(), point, &candidates);
    assert_eq!(drop.target, TransferTarget::Window(child));
    assert!(
        eligible_strips(
            model.begin_drag(TabId(1)).ok(),
            point,
            &all,
            Exposure::Unavailable
        )
        .is_none(),
        "an unsupported native target cannot silently detach or choose an overlapping sibling"
    );
    let only_source = &all[..1];
    let fallback = eligible_strips(
        model.begin_drag(TabId(1)).ok(),
        point,
        only_source,
        Exposure::Unavailable,
    )
    .unwrap();
    assert_eq!(
        fallback.len(),
        1,
        "same-window reorder remains available without an OS z-order API"
    );
    assert_eq!(
        destination(model.begin_drag(TabId(1)).unwrap(), point, &fallback).target,
        TransferTarget::Window(WindowId::ROOT)
    );
    assert!(
        exposed(None).unwrap().is_empty(),
        "foreign windows and desktop are never attach targets"
    );
}
