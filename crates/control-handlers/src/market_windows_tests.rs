//! Owner tests: market-window calls translated over the workspace window model.
use super::*;
use quantick_workspace::arrangement::{
    Arrangement, TabId, TabRuntime,
    tab_drag::Gesture,
    window_commands::WindowCommandError,
    windows::{TransferTarget, WindowError, WindowId},
};
use quantick_workspace::lifetime::WorkspaceId;
use std::collections::BTreeMap;

struct Fake;
impl TabRuntime for Fake {
    fn feed(&self) -> &str {
        "feed"
    }
    fn symbol(&self) -> &str {
        "SYMBOL"
    }
    fn close(&mut self) {}
}

/// `count` tabs, all in the root window.
fn tabs(count: usize) -> Arrangement<Fake> {
    let mut tabs = Arrangement::new(WorkspaceId(0), TabId(0), Fake);
    for _ in 1..count {
        let plan = tabs.plan_open();
        tabs.append(plan, Fake);
    }
    tabs
}

fn refused(code: &str) -> ControlError {
    ControlError::invalid_request(code)
}

const PLACEMENT: PhysicalPlacement = PhysicalPlacement {
    x_px: -1700,
    y_px: 180,
    width_px: 900,
    height_px: 600,
};

#[test]
fn each_window_refusal_names_its_market_window_code() {
    for (error, code) in [
        (WindowError::MissingTab.into(), "market_window.missing_tab"),
        (
            WindowError::MissingWindow.into(),
            "market_window.missing_window",
        ),
        (
            WindowError::InvalidPosition.into(),
            "market_window.invalid_position",
        ),
        (WindowError::StaleDrag.into(), "market_window.stale_drag"),
        (
            WindowError::IdentityExhausted.into(),
            "market_window.identity_exhausted",
        ),
        (
            WindowCommandError::DragPending,
            "market_window.drag_pending",
        ),
        (
            WindowCommandError::OtherDragPending,
            "market_window.other_drag_pending",
        ),
        (
            WindowCommandError::TabNotOwned,
            "market_window.tab_not_owned_by_window",
        ),
        (
            WindowCommandError::FinalWindow,
            "market_window.final_window_exit_forbidden",
        ),
        (
            WindowCommandError::MainWindow,
            "market_window.main_window_exit_forbidden",
        ),
    ] {
        assert_eq!(command_error(error), refused(code), "{error:?}");
    }
}

#[test]
fn an_omitted_window_targets_the_focused_one_and_an_unknown_one_is_refused() {
    let tabs = tabs(1);
    assert_eq!(target_window(tabs.windows(), None), Ok(WindowId::ROOT));
    assert_eq!(
        target_window(tabs.windows(), Some(WireU64::new(9))),
        Err(refused("market_window.missing_window"))
    );
}

#[test]
fn the_snapshot_counts_windows_and_tabs_past_its_bounds() {
    let mut tabs = tabs(MAX_WINDOWS + MAX_TABS_PER_WINDOW + 1);
    for index in 0..MAX_WINDOWS {
        let tab = TabId(tabs.id_at(index));
        tabs.transfer_tab(tab, TransferTarget::NewWindow, 0)
            .unwrap();
    }
    let observation = NativeObservation {
        source: "native_viewport".to_owned(),
        outer: Some(PLACEMENT),
        inner: None,
        pixels_per_point: None,
        focused: Some(true),
        minimized: None,
        maximized: None,
    };
    let observed = BTreeMap::from([(WindowId::ROOT, observation.clone())]);
    let snapshot = windows_snapshot(tabs.windows(), &Gesture::default(), &observed);
    assert_eq!(snapshot.windows.len(), MAX_WINDOWS);
    assert_eq!(snapshot.omitted_windows, WireU64::new(1));
    let root = &snapshot.windows[0];
    assert_eq!(root.ordered_tab_ids.len(), MAX_TABS_PER_WINDOW);
    assert_eq!(root.omitted_tabs, WireU64::new(1));
    assert_eq!(root.observed, Some(observation));
    assert_eq!(snapshot.windows[1].omitted_tabs, WireU64::new(0));
    assert_eq!(snapshot.windows[1].observed, None);
    // The newest detached window takes focus, though the snapshot omits it.
    assert_eq!(
        snapshot.focused_window_id,
        Some(WireU64::new(MAX_WINDOWS as u64))
    );
    assert_eq!(snapshot.drag, DragSnapshot::default());
    let targeting = if cfg!(windows) {
        "exposed_same_process_window"
    } else {
        "same_window_only"
    };
    assert_eq!(snapshot.native_drop_targeting, targeting);
}

#[test]
fn a_differing_pending_placement_is_refused_and_the_same_one_accepted() {
    let tabs = tabs(1);
    let mut pending = BTreeMap::new();
    let input = |placement| PlacementInput {
        window_id: None,
        placement,
    };
    let accepted = admit_placement(&mut pending, tabs.windows(), input(PLACEMENT)).unwrap();
    assert_eq!(accepted.window_id, WireU64::new(0));
    assert_eq!(accepted.requested, PLACEMENT);
    assert!(admit_placement(&mut pending, tabs.windows(), input(PLACEMENT)).is_ok());
    let other = PhysicalPlacement {
        x_px: 0,
        ..PLACEMENT
    };
    assert_eq!(
        admit_placement(&mut pending, tabs.windows(), input(other)).unwrap_err(),
        refused("market_window.placement_pending")
    );
    assert_eq!(pending.get(&WindowId::ROOT), Some(&PLACEMENT));
    let missing = PlacementInput {
        window_id: Some(WireU64::new(9)),
        placement: PLACEMENT,
    };
    assert_eq!(
        admit_placement(&mut pending, tabs.windows(), missing).unwrap_err(),
        refused("market_window.missing_window")
    );
}

#[test]
fn select_asks_for_its_window_to_be_presented_and_nothing_else_does() {
    let mut tabs = tabs(2);
    let mut gesture = Gesture::default();
    let second = WireU64::new(tabs.id_at(1));
    let (result, present) = operate_tabs(
        &mut tabs,
        &mut gesture,
        TabOperation::Select(SelectInput {
            tab_id: second,
            window_id: WireU64::new(0),
        }),
    )
    .unwrap();
    assert_eq!(present, Some(WindowId::ROOT));
    assert_eq!(result.tab_id, Some(second));
    let (begun, present) = operate_tabs(
        &mut tabs,
        &mut gesture,
        TabOperation::BeginDrag(TabInput { tab_id: second }),
    )
    .unwrap();
    assert_eq!(present, None);
    let staged = DragSnapshot {
        pending: true,
        cancelled: false,
        tab_id: Some(second),
        source_window_id: Some(WireU64::new(0)),
    };
    assert_eq!(begun.drag, staged);
    assert_eq!(drag_snapshot(&gesture), staged);
    assert_eq!(
        operate_tabs(
            &mut tabs,
            &mut gesture,
            TabOperation::BeginDrag(TabInput { tab_id: second })
        )
        .unwrap_err(),
        refused("market_window.drag_pending")
    );
}

#[test]
fn physical_placement_and_tab_inputs_are_strict_and_bounded() {
    let placement = PhysicalPlacement {
        x_px: -1920,
        y_px: 104,
        width_px: 900,
        height_px: 600,
    };
    assert!(placement.validate().is_ok());
    assert!(
        PhysicalPlacement {
            x_px: i32::MIN,
            ..placement
        }
        .validate()
        .is_err()
    );
    assert!(
        PhysicalPlacement {
            width_px: 0,
            ..placement
        }
        .validate()
        .is_err()
    );
    assert!(
        serde_json::from_value::<TabInput>(serde_json::json!({"tab_id":"1","extra":true})).is_err()
    );
    assert!(
        serde_json::from_value::<AttachInput>(
            serde_json::json!({"tab_id":"1","window_id":"0","position":"18446744073709551616"})
        )
        .is_err()
    );
}
