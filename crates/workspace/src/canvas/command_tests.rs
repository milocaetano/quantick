//! The canvas commands a menu row, a dialog answer, a drop, a chart window
//! and a dragged ⋯ take.

use super::*;

/// A menu row takes the capability's own command; Remove asks first only for
/// a chart the save holds; Esc restores a maximized chart while no dialog is
/// up; the dialog's answers act or do nothing.
#[test]
fn menu_rows_and_dialog_answers_take_the_capabilities_commands() {
    let saved = CanvasState::from_preset(preset("time+flow").unwrap());
    let mut live = saved.clone();
    let mut removing = None;
    let step = |picked, escape, live: &CanvasState, removing: &mut Option<u32>| {
        menu_step(picked, escape, removing, live, Some(&saved))
    };
    let minimize = Some((0, PaneMenuItem::Minimize));
    let act = step(minimize, false, &live, &mut removing);
    assert_eq!(act, Some(CanvasCommand::Minimize { slot: 0 }));
    let restore = Some((0, PaneMenuItem::Restore));
    let act = step(restore, false, &live, &mut removing);
    assert_eq!(act, Some(CanvasCommand::Restore { slot: 0 }));
    assert_eq!(
        step(None, true, &live, &mut removing),
        None,
        "nothing to restore"
    );
    live.maximize(1).unwrap();
    let act = step(None, true, &live, &mut removing);
    assert_eq!(
        act,
        Some(CanvasCommand::Restore { slot: 1 }),
        "Esc restores"
    );

    let remove = Some((0, PaneMenuItem::Remove));
    assert_eq!(step(remove, false, &live, &mut removing), None);
    assert_eq!(removing, Some(0), "a saved chart asks first");
    assert_eq!(
        step(None, true, &live, &mut removing),
        None,
        "Esc is the dialog's"
    );
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    let added = live.add(PaneKind::Time, area).unwrap();
    let quiet = Some(CanvasCommand::Remove {
        slot: added,
        confirm: true,
    });
    let remove_added = Some((added, PaneMenuItem::Remove));
    assert_eq!(step(remove_added, false, &live, &mut removing), quiet);
    assert_eq!(
        menu_step(remove_added, false, &mut None, &live, None),
        quiet
    );
    live.remove(0).unwrap();
    assert_eq!(step(None, false, &live, &mut removing), None);
    assert_eq!(removing, None, "a dialog over a gone chart drops");
    let mut asked = Some(1);
    assert_eq!(menu_step(None, false, &mut asked, &live, None), None);
    assert_eq!(asked, None, "a dialog with no save behind it drops");

    let minimized = Some(CanvasCommand::Minimize { slot: 0 });
    assert_eq!(confirmed(RemoveAnswer::MinimizeInstead, 0), minimized);
    assert_eq!(confirmed(RemoveAnswer::Cancel, 0), None);
    let removed = Some(CanvasCommand::Remove {
        slot: 0,
        confirm: true,
    });
    assert_eq!(confirmed(RemoveAnswer::Remove, 0), removed);
}

/// What a held chart's drop, its window and the hold hook ask for, as the
/// commands the capabilities take.
#[test]
fn drops_windows_and_the_hold_hook_become_canvas_commands() {
    let area = CanvasRect::new(0.0, 40.0, 1200.0, 800.0);
    let named = |_: CanvasRect| Some("DISPLAY2".to_owned());
    let target = DockTarget::Beside {
        slot: 0,
        side: Edge::Top,
    };
    let dock = drop_act(3, DropOutcome::Dock(target), (0.0, 0.0), named);
    assert_eq!(dock, CanvasCommand::Dock { slot: 3, target });
    let park = drop_act(3, DropOutcome::Park(Corner::TopRight), (0.0, 0.0), named);
    let corner = Corner::TopRight;
    assert_eq!(park, CanvasCommand::Park { slot: 3, corner });
    let past = CanvasRect::new(1300.0, 100.0, 400.0, 300.0);
    let CanvasCommand::PopOut { monitor, rect, .. } =
        drop_act(3, DropOutcome::PopOut(past), (100.0, 50.0), named)
    else {
        panic!("past the window's edge it pops out");
    };
    assert_eq!(monitor.as_deref(), Some("DISPLAY2"));
    let rect = rect.expect("its place");
    assert_eq!(
        (rect.x, rect.y),
        (1400.0, 150.0),
        "moved by the window's origin"
    );

    let closed = window_act(3, (None, true));
    assert_eq!(closed, Some(CanvasCommand::Return { slot: 3 }));
    assert_eq!(window_act(3, (None, false)), None);
    let landed = Some((past, Some("DISPLAY2".to_owned())));
    let CanvasCommand::PopOut { monitor, .. } = window_act(3, (landed, false)).unwrap() else {
        panic!("a moved window keeps the chart out");
    };
    assert_eq!(
        monitor.as_deref(),
        Some("DISPLAY2"),
        "on the monitor now holding it"
    );
    assert!(moved(past, CanvasRect::new(1300.0, 101.5, 400.0, 300.0)));
    assert!(!moved(past, CanvasRect::new(1300.4, 100.0, 400.0, 300.0)));
    // A drag saves once, when the window stands still.
    let (saved, mut seen) = (
        CanvasRect::new(0.0, 0.0, 400.0, 300.0),
        SeenWindow::new(past),
    );
    let step = CanvasRect::new(1310.0, 100.0, 400.0, 300.0);
    assert_eq!(settled(step, &mut seen, saved), None, "still moving");
    assert_eq!(settled(step, &mut seen, saved), Some(step), "settled");
    assert_eq!(
        settled(saved, &mut seen, saved),
        None,
        "back where it was saved"
    );
    // A refused save leaves `saved` behind: asked once, then once per move.
    for step in [step, past] {
        let asked = [(); 4].map(|()| settled(step, &mut seen, saved));
        assert_eq!(asked, [None, Some(step), None, None]);
    }
    // Saved, then the saved place changes under the still window: asked again.
    assert_eq!(settled(past, &mut seen, past), None);
    assert_eq!(settled(past, &mut seen, saved), Some(past));

    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let menu = CanvasCommand::PopOut {
        slot: 0,
        monitor: None,
        rect: None,
    };
    let CanvasCommand::PopOut {
        rect: Some(rect), ..
    } = placed_pop_out(menu, (&state, area), (10.0, 20.0), named)
    else {
        panic!("a pop-out from the menu opens where the chart stands");
    };
    assert_eq!((rect.x, rect.y), (10.0, 60.0));
    assert!(
        drop_targets(&state, area, None, None).is_empty(),
        "nothing floats"
    );
    let held = drop_targets(&state, area, Some(0), None);
    let ids: Vec<_> = held.iter().map(|(id, ..)| id.as_str()).collect();
    assert!(
        ids.contains(&"canvas.dock.swap.1"),
        "a held chart sees the targets: {ids:?}"
    );
    assert!(
        !ids.iter()
            .any(|id| id.ends_with(".0") || id.contains(".0.")),
        "never its own: {ids:?}"
    );
    let added = state.add(PaneKind::Time, area).unwrap();
    let targets = drop_targets(&state, area, None, None);
    assert_eq!(
        targets.len(),
        8 + 2 * 5,
        "four edges dock, four corners park, each docked chart offers four sides and a centre"
    );
    let ids: Vec<_> = targets.iter().map(|(id, ..)| id.as_str()).collect();
    for id in [
        "canvas.park.bottom_right",
        "canvas.dock.beside.1.bottom",
        "canvas.dock.swap.0",
    ] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    let swap = targets
        .iter()
        .find(|(id, ..)| id == "canvas.dock.swap.0")
        .unwrap()
        .2;
    let point = CanvasPoint::new(swap.x + swap.w / 2.0, swap.y + swap.h / 2.0);
    let visible = drop_targets(&state, area, Some(added), Some(point));
    assert!(
        visible
            .iter()
            .any(|(id, label, rect, target, selected)| *selected
                && id == "canvas.dock.swap.0"
                && label == "Swap with chart 0"
                && *rect == swap
                && *target == DropTarget::Dock(DockTarget::Swap(0)))
    );
    assert!(!visible.iter().any(|(id, ..)| id == "canvas.dock.swap.1"));
    let (held, share) = held_by_hook(&state, &format!("{added}:0.02,0.5")).unwrap();
    assert_eq!((held.slot(), share), (added, (0.02, 0.5)));
    assert!(
        held_by_hook(&state, "0:0.5,0.5").is_none(),
        "a docked chart is not held"
    );

    let depth = CanvasCommand::AddWidget {
        widget_id: "depth".to_owned(),
    };
    assert_eq!(surface_widget(&depth), Some("depth"));
    assert_eq!(PRIMARY_MONITOR, "primary");
}

/// A dragged ⋯ holds its chart once the pointer has travelled the lift
/// distance: a docked chart stays docked, held at no more than half the
/// canvas centred on the press; a floating one is held where it floats; the
/// last docked chart is not held.
#[test]
fn a_dragged_menu_button_lifts_its_chart() {
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    let mut state = CanvasState::from_preset(preset("time+flow").unwrap());
    let press = Some((300.0, 12.0));
    let still = lifted(
        &state,
        area,
        Some(1),
        press,
        Some((300.0 + LIFT_PX - 1.0, 12.0)),
    );
    assert!(still.is_none(), "a slow click never lifts");
    let held = lifted(&state, area, Some(1), press, Some((330.0, 40.0))).unwrap();
    assert_eq!(held.slot(), 1);
    assert_eq!(
        state.mode(1),
        Some(PaneMode::Docked),
        "it stays docked until the drop"
    );
    let at = held.rect(CanvasPoint::new(300.0, 12.0));
    assert_eq!((at.w, at.h), (800.0, 450.0), "half the canvas at most");
    assert_eq!((at.x + at.w / 2.0, at.y + at.h / 2.0), (300.0, 12.0));
    assert!(lifted(&state, area, None, press, press).is_none());
    let mut folded = CanvasState::from_preset(preset("time+time+flow").unwrap());
    folded.minimize(0).unwrap();
    let far = Some((300.0, 80.0));
    assert!(
        lifted(&folded, area, Some(0), press, far).is_none(),
        "a folded strip is not lifted"
    );

    let added = state.add(PaneKind::Time, area).unwrap();
    let far = Some((40.0, 40.0));
    let held = lifted(&state, area, Some(added), Some((1.0, 1.0)), far).unwrap();
    let Some(FloatHost::Canvas { rect }) = state.host(added) else {
        panic!("floating");
    };
    assert_eq!(held.rect(CanvasPoint::new(1.0, 1.0)), *rect);
    state.float(0, area).unwrap();
    assert!(
        lifted(&state, area, Some(1), Some((1.0, 1.0)), far).is_none(),
        "the last docked chart stays"
    );
}

#[test]
fn toggle_maximize_chooses_hovered_then_focused_restores_and_ignores_single_pane() {
    let area = CanvasRect::new(0.0, 0.0, 1600.0, 900.0);
    let split = CanvasState::from_preset(preset("time+flow").unwrap());
    let lone = CanvasState::from_preset(preset("flow").unwrap());
    let mut maxed = split.clone();
    maxed.maximize(0).unwrap();
    let mut floated = split.clone();
    floated.float(0, area).unwrap();

    for (name, state, hovered, focused, expected) in [
        (
            "hovered pane wins over focused",
            &split,
            Some(0),
            Some(1),
            Some(CanvasCommand::Maximize { slot: 0 }),
        ),
        (
            "focused pane used when pointer over none",
            &split,
            None,
            Some(1),
            Some(CanvasCommand::Maximize { slot: 1 }),
        ),
        ("neither hovered nor focused", &split, None, None, None),
        (
            "maximized pane restores regardless of pointer",
            &maxed,
            Some(1),
            Some(1),
            Some(CanvasCommand::Restore { slot: 0 }),
        ),
        ("single pane is a no-op", &lone, Some(0), Some(0), None),
        (
            "floating hovered pane cannot maximize",
            &floated,
            Some(0),
            Some(1),
            None,
        ),
    ] {
        assert_eq!(toggle_maximize(state, hovered, focused), expected, "{name}");
    }
}
