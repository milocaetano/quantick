use super::*;

/// Each layout's headers speak for their own chart. A wait is named in
/// exactly one header in every layout, and the connection overlay covers the
/// pane still waiting, not one full of venue candles. The time pane's header
/// names its interval on its bars control, with no strip of chips, and that
/// menu re-cuts the time pane alone.
#[test]
fn each_layouts_headers_speak_once_and_the_time_header_recuts_only_its_pane() {
    use CanvasLayout::{Time, TimeAndFlow, TimeTimeAndFlow};
    let ctx = egui::Context::default();
    let (mut app, _feed, _commands, _notices) = test_app();
    let sentence = "history reached its end";
    app.active_tab_mut().raise_history_note(sentence);
    for layout in [Time, TimeTimeAndFlow, TimeAndFlow] {
        app.active_tab_mut().set_layout(layout);
        run_frame(&mut app, &ctx);
        let texts = painted_text(&run_frame(&mut app, &ctx));
        let spoken = texts.iter().filter(|text| text.as_str() == sentence);
        assert_eq!(spoken.count(), 1, "{layout:?}");
        if layout == Time {
            let tab = app.active_tab();
            assert!(tab.ui.canvas_divider.is_none(), "one pane, no divider");
            let menu = crate::pane_header::menu_id(tab.pane(PaneSide::Time(0)).id);
            let control: egui::Rect = ctx.data(|data| data.get_temp(menu)).expect("drew");
            assert!(control.is_positive(), "the bars control at full width");
        }
    }

    // The venue's candles reach the time pane; no trade reaches anything.
    (app.active_tab_mut().time_panes.first_mut())
        .expect("the split built one")
        .install_history_prefix(venue_history(120));
    run_frame(&mut app, &ctx);
    let tab = app.active_tab();
    let area = |side| tab.pane(side).frame.area.expect("painted").egui();
    let flow = area(PaneSide::Flow);
    assert!(!flow.intersects(area(PaneSide::Time(0))));
    assert_eq!(
        tab.empty_panes_rect()
            .map(crate::floating_panes::screen_rect),
        Some(flow),
        "the overlay covers the pane that is waiting, and only it"
    );

    let (mut h, _commands) = split_harness(200);
    let texts = painted_text(&frame(&mut h));
    assert!(
        has_price_axis(&texts),
        "the split canvas still paints a chart: {texts:?}"
    );
    assert!(
        texts.iter().any(|text| text.starts_with("Time · 1m")),
        "the time pane's header reads its bars: {texts:?}"
    );
    for (label, _) in quantick_engine::bar_registry::TIME_PRESETS {
        assert!(
            !texts.iter().any(|text| text == label),
            "no {label:?} chip stands in the header; painted: {texts:?}"
        );
    }

    let flow_spec = *h.state().active_tab().flow_pane.series.state.spec();
    let time_spec = |h: &AppHarness| {
        *h.state()
            .active_tab()
            .pane(PaneSide::Time(0))
            .series
            .state
            .spec()
    };
    assert_eq!(
        time_spec(&h),
        BarSpec::Time(time_header::DEFAULT_INTERVAL_MS),
        "the time pane opens on M1, not on the flow selector's interval"
    );
    let (label, expected_ms) = quantick_engine::bar_registry::TIME_PRESETS[2];
    let menu = crate::pane_header::menu_id(h.state().active_tab().pane(PaneSide::Time(0)).id);
    let control: egui::Rect = (h.ctx)
        .data(|data| data.get_temp(menu))
        .expect("the header drew");
    click_at(&mut h, control.center());
    let open = frame(&mut h);
    let button = format!("1m {}", egui_phosphor::regular::CARET_DOWN);
    let button = painted_text_center(&open, &button).expect("the menu names the interval");
    click_at(&mut h, button);
    let list = frame(&mut h);
    let row = painted_text_center(&list, label).expect("the list offers the preset");
    click_at(&mut h, row);
    // The spec change is deferred one frame, exactly as the toolbar's is.
    h.step();
    h.step();
    assert_eq!(
        time_spec(&h),
        BarSpec::Time(expected_ms),
        "clicking {label} must re-cut the time pane"
    );
    assert_eq!(
        h.state().active_tab().flow_pane.series.state.spec(),
        &flow_spec,
        "and must leave the chart beside it alone"
    );
}

/// `layout.pane.resize_pair` moves the addressed divider and only it,
/// refuses a reversed or unknown pair and a bad fraction with nothing moved,
/// names the visible divider in the scene, folds the lower pane at "1", and
/// refuses while the column is folded.
#[test]
fn addressed_context_pair_resize_is_discoverable_clamped_and_atomic() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let upper = app.active_tab().pane(PaneSide::Time(0)).id;
    let lower = app.active_tab().pane(PaneSide::Time(1)).id;
    let resize = |app: &mut QuantickApp, (upper, lower): (u64, u64), fraction: &str| {
        let input = serde_json::json!({
            "upper_pane_id": upper.to_string(), "lower_pane_id": lower.to_string(),
            "fraction": fraction
        });
        let human = crate::control::ActionOrigin::Human;
        app.control_action("layout.pane.resize_pair", 1, human, input)
    };
    let width = app.active_tab().canvas.split_fraction;
    let before = app.active_tab().ui.context_dividers[0];
    let result = resize(&mut app, (upper, lower), "0.35").unwrap();
    assert_eq!(result["upper_pane_id"], upper.to_string());
    assert_eq!(result["lower_pane_id"], lower.to_string());
    assert_eq!(result["changed"], true);
    run_frame(&mut app, &ctx);
    let moved = app.active_tab().ui.context_dividers[0];
    assert!(moved.center().y < before.center().y);
    assert_eq!(app.active_tab().canvas.split_fraction, width);
    for (pair, fraction) in [
        ((lower, upper), "0.8"),
        ((upper, u64::MAX), "0.8"),
        ((upper, lower), "1.1"),
        ((upper, lower), "0.1234567"),
    ] {
        let refused = resize(&mut app, pair, fraction);
        assert!(refused.is_err(), "{pair:?} at {fraction}");
    }
    run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().ui.context_dividers[0], moved);
    // The app names each divider by the panes either side of it; the control
    // it becomes is `scene_tests::a_drawn_context_divider_is_a_control_named_by_its_pair`.
    let id = format!(
        "tab.{}.context_divider.{upper}.{lower}",
        app.runtime.tabs.active_id()
    );
    assert!(
        scene_control_ids(&observer_scene(&app)).contains(&id),
        "the visible divider is discoverable"
    );
    resize(&mut app, (upper, lower), "1").unwrap();
    run_frame(&mut app, &ctx);
    let tab = app.active_tab();
    assert!(tab.canvas.pane_collapsed(PaneSide::Time(1)));
    assert!(tab.pane(PaneSide::Time(1)).frame.area.is_none());
    app.active_tab_mut().canvas.fold(false, true);
    assert!(resize(&mut app, (upper, lower), "0.5").is_err());
}

/// A context column folded at a stale width: Ctrl+0 reopens it, and a slow
/// drag widens it from the drawn floor without snapping it shut. The floor
/// itself is `column_tests::an_open_split_raises_a_stale_fraction_to_the_floor`.
///
/// A divider drag belongs to the tab it started on. egui keeps drag state
/// per interaction id, so one id shared across tabs would hand the
/// in-flight gesture to the next tab's divider the moment `Ctrl+Tab`
/// fires under a held button — the tab-level case of the rule
/// [`crate::pane`] states for panes.
#[test]
fn a_stale_column_reopens_and_widens_from_the_floor_and_a_drag_stays_on_its_tab() {
    let (mut h, _commands) = split_harness(200);
    h.state_mut().active_tab_mut().canvas.split_fraction = 0.072;
    h.state_mut().active_tab_mut().canvas.fold(false, true);
    h.step();
    assert!(h.state().active_tab().canvas.folds().0);
    frame_with_modifiers(
        &mut h,
        vec![key_press_with(egui::Key::Num0, egui::Modifiers::CTRL)],
        egui::Modifiers::CTRL,
    );
    h.step();
    let tab = h.state().active_tab();
    assert!(!tab.canvas.folds().0, "Ctrl+0 remains the reopen path");
    // The frame writes the raised floor back into the stored fraction.
    let drawn = tab.canvas.split_fraction * tab.last_canvas_width();
    assert!(
        drawn >= crate::canvas_layout::MIN_PANE_WIDTH_PX - 1.0,
        "reopen kept a {drawn} px stale width below the floor"
    );

    let divider = (h.state().active_tab().ui.canvas_divider).expect("the split has a divider");
    let before = divider.center().x;
    slow_primary_drag(&mut h, divider.center(), egui::vec2(5.0, 0.0), 8);
    h.step();
    assert!(
        !h.state().active_tab().canvas.folds().0,
        "a stale fraction must not snap an open column shut"
    );
    let after = (h.state().active_tab().ui.canvas_divider)
        .expect("the divider remains available")
        .center()
        .x;
    assert!(
        after > before + 35.0,
        "the slow drag moved {before} to only {after}"
    );

    // A second market, split as well, so both tabs register a divider.
    h.state_mut().arrangement_adapter().adopt_tab(
        "binance".to_owned(),
        "ETHUSDT".to_owned(),
        stub_feed().0,
        None,
    );
    (h.state_mut().active_tab_mut()).set_layout(CanvasLayout::TimeAndFlow);
    h.step();
    h.step();
    let untouched = h.state().runtime.tabs[1].canvas.split_fraction;
    h.state_mut().runtime.tabs.select(0);
    h.step();
    let grab = (h.state().active_tab().ui.canvas_divider)
        .expect("the first tab's divider was registered")
        .center();
    step_events(
        &mut h,
        vec![egui::Event::PointerMoved(grab), pointer_button(grab, true)],
    );
    // Ctrl+Tab mid-gesture, with the button still down.
    h.state_mut().arrangement_adapter().cycle_tab(1);
    let moved = egui::pos2(grab.x + 120.0, grab.y);
    step_events(&mut h, vec![egui::Event::PointerMoved(moved)]);
    step_events(&mut h, vec![pointer_button(moved, false)]);
    assert_eq!(
        h.state().runtime.tabs[1].canvas.split_fraction,
        untouched,
        "the second tab's divider must not inherit the first tab's drag"
    );
}

/// Pane layouts on the real panes of one split:
/// - a create and a switch reach the focused pane, its registrations go
///   with the layout it leaves, and a tab that opens is seeded on the focused
///   pane's layout;
/// - each visible pane publishes its own footer under its body, and focus
///   moves neither footer nor assignment;
/// - a footer's action is already addressed, so it lands on its pane while
///   the neighbour has focus;
/// - the rename box and the delete prompt take their keys once;
/// - a delete moves the pane on the layout's copy to the neighbour, and
///   carries none of the retired layout's selection or marks.
///
/// Order and precedence are `quantick_ui_model::layout_ops`'s tests, the
/// dialogs' rules `layout_dialogs`', and what happens to a copy is
/// `quantick_workspace`'s `deleting_a_strip_layout_moves_the_panes_on_its_copies`.
#[test]
fn pane_layouts_create_switch_and_delete_on_the_addressed_pane_with_their_own_footers() {
    use crate::layout_strip::StripAction;
    let (mut h, _commands) = split_harness(200);
    let (tab, time) = (h.state().runtime.tabs.active_id(), PaneSide::Time(0));
    let on = |h: &AppHarness, side| (h.state().runtime.layout_state()).pane_layout(tab, side);
    let slots = |h: &AppHarness, side| {
        let kinds = h.state().runtime.indicators.registry.slot_kinds();
        let held = kinds
            .iter()
            .filter(|(owner, _)| owner.tab == tab && owner.side == side);
        held.count()
    };
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(h.state_mut());
    let first = on(&h, PaneSide::Flow);

    focus_pane(&mut h, time);
    let second = (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("second");
    assert_eq!(
        on(&h, PaneSide::Flow),
        first,
        "the flow pane kept its layout"
    );
    let counts = |h: &AppHarness| {
        (
            indicator_count(h.state(), PaneSide::Flow),
            indicator_count(h.state(), time),
        )
    };
    assert_eq!(
        counts(&h),
        (1, 0),
        "the new layout is empty on the pane that took it"
    );
    assert_eq!(
        (slots(&h, PaneSide::Flow), slots(&h, time)),
        (1, 0),
        "the time pane's registration went with the layout it left"
    );

    // A tab that opens takes the focused pane's layout.
    (h.state_mut().arrangement_adapter()).open_tab(
        "binance".to_owned(),
        "ETHUSDT".to_owned(),
        None,
    );
    h.step();
    let opened = h.state().runtime.tabs.active_id();
    assert_eq!(
        (h.state().runtime.layout_state()).pane_layout(opened, PaneSide::Flow),
        second
    );
    assert_eq!(h.state().active_tab().flow_pane.layout.label, "levels");
    h.state_mut().arrangement_adapter().cycle_tab(-1);
    h.step();

    let strip = |h: &AppHarness, side| h.state().active_tab().pane(side).frame.layout_strip;
    let body = |h: &AppHarness, side| h.state().active_tab().pane(side).frame.area;
    let footers = (strip(&h, PaneSide::Flow), strip(&h, time));
    let (flow_strip, time_strip) = (footers.0.expect("flow footer"), footers.1.expect("time"));
    assert_ne!(flow_strip, time_strip, "each pane publishes its own footer");
    assert_eq!(
        body(&h, PaneSide::Flow).expect("flow body").egui().bottom()
            + quantick_chart::flow_band::FRAME_PX,
        flow_strip.egui().top(),
        "the frame closes the body above its footer"
    );
    let time_body = body(&h, time).expect("time body").egui();
    assert_eq!(time_body.bottom(), time_strip.egui().top());
    focus_pane(&mut h, PaneSide::Flow);
    h.step();
    assert_eq!(h.state().active_tab().focused_side(), PaneSide::Flow);
    assert_eq!((on(&h, PaneSide::Flow), on(&h, time)), (first, second));
    assert_eq!(
        (strip(&h, PaneSide::Flow), strip(&h, time)),
        footers,
        "focus changes neither footer's identity nor assignment"
    );

    // Switching the time pane back brings layout 1's set to it alone.
    focus_pane(&mut h, time);
    assert_eq!(
        h.state_mut().layout_adapter().switch_layout(first),
        Ok(true)
    );
    settle_indicators(h.state_mut());
    assert_eq!(counts(&h), (1, 1), "layout 1 is back on the time pane");
    let views = h.state().active_tab().pane(time).indicators.all();
    assert!(views[0].label().contains("EMA"));
    // The registry, not just the views: a leaked slot changes no view
    // count but shifts every later edit's layout index by one, so a
    // mirrored remove would take the wrong indicator on the other panes.
    assert_eq!(
        slots(&h, time),
        1,
        "the time pane holds one registration after two switches, not two"
    );

    // A footer's action needs no click first.
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    let act = |h: &mut AppHarness, action| {
        (h.state_mut().layout_adapter()).apply_strip_action_at(tab, time, action);
    };
    act(&mut h, StripAction::Switch(second));
    assert_eq!(h.state().active_tab().focused_side(), time);
    assert_eq!(
        (on(&h, time), on(&h, PaneSide::Flow)),
        (second, first),
        "the neighbouring pane is untouched"
    );
    act(&mut h, StripAction::Create);
    let third = h.state().runtime.layout_state().layouts().active_id();
    assert!(third != first && third != second);
    assert_eq!((on(&h, time), on(&h, PaneSide::Flow)), (third, first));
    act(&mut h, StripAction::BeginRename(second));
    let rename = (h.state().surfaces.layout_dialogs.model_state.rename()).expect("rename editor");
    assert_eq!(
        (rename.tab, rename.pane, rename.layout),
        (tab, time, second)
    );
    act(
        &mut h,
        StripAction::CommitRename(second, "shared".to_owned()),
    );
    let name = |h: &AppHarness, id| {
        let book = h.state().runtime.layout_state().layouts();
        book.get(id).expect("a layout").name.clone()
    };
    assert_eq!(name(&h, second), "shared");

    // The rename box: typed text reaches the draft, and Enter or Escape
    // finishes, restores the footer it was opened from and is consumed.
    let original = name(&h, third);
    let edited = format!("{original}Edited footer");
    for cancel in [true, false] {
        h.state_mut().active_tab_mut().focus = PaneSide::Flow;
        h.state_mut().layout_adapter().begin_layout_rename(third);
        h.step();
        h.step();
        step_events(&mut h, vec![egui::Event::Text("Edited footer".into())]);
        assert_eq!(
            (h.state().surfaces.layout_dialogs.model_state.rename())
                .unwrap()
                .draft,
            edited
        );
        h.state_mut().active_tab_mut().focus = time;
        let mut events = vec![key_press(egui::Key::Enter)];
        if cancel {
            events.push(key_press(egui::Key::Escape));
        }
        step_with(&mut h, [events]);
        assert!((h.state().surfaces.layout_dialogs.model_state.rename()).is_none());
        assert_eq!(
            h.state().active_tab().focused_side(),
            PaneSide::Flow,
            "finish restores the original footer address"
        );
        assert_eq!(&name(&h, third), if cancel { &original } else { &edited });
        assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Escape)));
        if !cancel {
            assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Enter)));
        }
    }

    // The delete prompt counts the pane on the layout's copy; Escape wins
    // Enter, and Enter wins a pointer Cancel.
    let copy = (h.state().active_tab().pane(time).layout_id()).expect("a layout");
    assert!(
        h.state().runtime.layout_state().layouts().is_private(copy),
        "a copy"
    );
    assert_eq!(
        quantick_ui_model::layout_ops::panes_on_count(&h.state_mut().layout_adapter(), third),
        1,
        "counted"
    );
    place_level(h.state_mut(), time, 100.0);
    set_scope_on(h.state_mut(), time, DrawingScope::AllCharts);
    h.step();
    let pending = |h: &AppHarness| {
        h.state()
            .surfaces
            .layout_dialogs
            .model_state
            .pending_delete()
    };
    (h.state_mut().layout_adapter()).apply_strip_action(StripAction::Delete(third));
    h.step();
    let output = frame(&mut h);
    assert!(painted_text_center(&output, "Delete layout").is_some());
    assert!(painted_text_center(&output, &format!("Delete \"{edited}\"?")).is_some());
    step_events(
        &mut h,
        vec![key_press(egui::Key::Enter), key_press(egui::Key::Escape)],
    );
    assert!(pending(&h).is_none());
    let exists = |h: &AppHarness| {
        h.state()
            .runtime
            .layout_state()
            .layouts()
            .get(third)
            .is_some()
    };
    assert!(exists(&h), "Escape wins Enter");
    assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Escape)));
    (h.state_mut().active_tab_mut().pane_mut(time).drawings).select(Some(0));
    (h.state_mut().layout_adapter()).apply_strip_action(StripAction::Delete(third));
    h.step();
    let output = frame(&mut h);
    let cancel = painted_text_center(&output, "Cancel").expect("actual cancel button");
    let primary = |pressed| egui::Event::PointerButton {
        pos: cancel,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    step_events(
        &mut h,
        vec![egui::Event::PointerMoved(cancel), primary(true)],
    );
    step_events(&mut h, vec![primary(false), key_press(egui::Key::Enter)]);
    assert!(!exists(&h), "Enter wins pointer Cancel");
    assert!(pending(&h).is_none());
    assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Enter)));
    assert_eq!(on(&h, time), second, "moved to the neighbour");
    h.step();
    let drawings = &h.state().active_tab().pane(time).drawings;
    assert_eq!(
        drawings.selected(),
        None,
        "the retired layout's selection went"
    );
    assert!(drawings.items().is_empty(), "and so did its marks");
}

/// Desk Save keeps each pane's named layout while configuration autosave is
/// off, and a second app reopens each pane on it, its indicators and marks.
#[test]
fn desk_save_restores_per_pane_layouts_in_manual_mode() {
    let (mut h, _commands) = split_harness(200);
    assert!(!h.state().book().autosave());
    let first = h.state().runtime.layout_state().layouts().active_id();
    focus_pane(&mut h, PaneSide::Time(0));
    let second = (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("second");
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::AddNative("native.cvd"));
    settle_indicators(h.state_mut());
    place_level(h.state_mut(), PaneSide::Time(0), 100.0);
    h.step();
    h.state_mut().layout_adapter().flush_layouts();
    let answer = (h.state_mut())
        .control_action(
            "desk.save",
            1,
            crate::control::ActionOrigin::Human,
            serde_json::json!({}),
        )
        .unwrap();
    assert_eq!(answer["written"], true);
    let tabs = ui_state::load(h.state().runtime.workspace.files.ui_state_path()).tabs;
    // The desk names the tab's own copies, so its edits come back as its own.
    let flow = quantick_workspace::layout_document::LayoutId(tabs[0].flow_layout.expect("named"));
    let context = quantick_workspace::layout_document::LayoutId(tabs[0].context_layouts[0]);
    let book = h.state().runtime.layout_state().layouts();
    assert_eq!(book.strip_layout(flow), first);
    assert_eq!(book.strip_layout(context), second);

    let path = (h.state().runtime.workspace.files.layouts().path()).to_path_buf();
    let (mut reopened, _commands2) = reopen_on(path, Some(flow), Some(context));
    let again = reopened.state_mut();
    // Wiring: the reload reaches the dialogs; that it clears both editors
    // is `quantick_ui_model`'s `layout_reload_clears_both_transient_editors`.
    let editing = again.runtime.layout_state().layouts().active_id();
    again.layout_adapter().begin_layout_rename(editing);
    again.layout_adapter().reload_layouts(&["market_settings"]);
    assert!(again.surfaces.layout_dialogs.model_state.rename().is_none());
    settle_indicators(again);
    let tab = again.runtime.tabs.active_id();
    assert_eq!(
        (again.runtime.layout_state()).pane_layout(tab, PaneSide::Time(0)),
        second
    );
    assert_eq!(
        (
            indicator_count(again, PaneSide::Flow),
            indicator_count(again, PaneSide::Time(0))
        ),
        (0, 1),
        "the restored context pane opened on layout 2 and its CVD; layout 1 is empty"
    );
    assert_eq!(
        again.active_tab().pane(PaneSide::Time(0)).layout.label,
        "levels"
    );
    assert_eq!(drawings_on(again, PaneSide::Time(0)), vec![100.0]);
}

/// With configuration autosave enabled the whole book survives a restart:
/// layouts, the active one, each layout's indicators and each market's
/// drawings. A fresh app on the same cockpit home opens on it.
#[test]
fn layouts_come_back_after_a_restart_with_configuration_autosave() {
    let (mut h, _commands) = split_harness(200);
    h.state_mut().book_mut().set_autosave(true);
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(h.state_mut());
    (h.state_mut().layout_adapter()).apply_pending_indicator_state();
    place_level(h.state_mut(), PaneSide::Time(0), 100.0);
    h.step();
    let copy =
        (h.state().active_tab().pane(PaneSide::Time(0)).layout_id()).expect("the tab's copy");
    let second = (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("second");
    (h.state_mut().layout_adapter().rename_layout(second, "open")).expect("renamed");
    h.state_mut().layout_adapter().flush_layouts();

    let path = (h.state().runtime.workspace.files.layouts().path()).to_path_buf();
    let quantick_stores::layouts::Loaded::Book(book) = quantick_stores::layouts::load(&path) else {
        panic!("the book was written");
    };
    assert_eq!(book.layouts().len(), 2);
    assert_eq!(book.active().name, "open");
    assert_eq!(book.strip_layout(copy), book.layouts()[0].id);
    assert_eq!(book.get(copy).expect("kept").indicators.len(), 1);
    assert!(!book.has_legacy_drawings(), "the layouts hold no drawing");
    assert_eq!(
        (h.state().runtime.workspace.files.layouts().market())
            .settings()
            .drawing_count(),
        1
    );

    // As a desk that names the tab's copy brings it back.
    let (mut reopened, _commands2) = reopen_on(path, None, Some(copy));
    let again = reopened.state_mut();
    again.layout_adapter().reload_layouts(&["market_settings"]);
    assert_eq!(again.runtime.layout_state().layouts().active().name, "open");
    settle_indicators(again);
    assert_eq!(
        indicator_count(again, PaneSide::Time(0)),
        1,
        "the EMA is back on the restored layout"
    );
    assert_eq!(drawings_on(again, PaneSide::Time(0)), vec![100.0]);
}

/// Known gap: the desk names only the copies a pane holds, so a tab's copy of
/// a layout none of its panes shows at quit is lost, and Layout 1 comes back
/// without the edit made on it before the switch to Layout 2.
#[test]
#[ignore = "follow-up: the desk names only held copies, so a tab's unheld copy is lost on restart"]
fn an_edit_on_layout_1_survives_a_switch_to_layout_2_and_a_restart() {
    let (mut h, _commands) = split_harness(200);
    let tab = h.state().runtime.tabs.active_id();
    let first = h.state().runtime.layout_state().layouts().active_id();
    h.state_mut()
        .apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(h.state_mut());
    let second = (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("second");
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        (h.state_mut().layout_adapter())
            .switch_pane_layout(tab, side, second)
            .expect("switched");
    }
    h.step();
    h.state_mut().layout_adapter().flush_layouts();
    let (tabs, _chrome) = h.state().workspace_state().capture_arrangement();
    let path = (h.state().runtime.workspace.files.layouts().path()).to_path_buf();

    let flow = tabs[0]
        .flow_layout
        .map(quantick_workspace::layout_document::LayoutId);
    let context = tabs[0].context_layouts.first().copied();
    let (mut reopened, _commands2) = reopen_on(
        path,
        flow,
        context.map(quantick_workspace::layout_document::LayoutId),
    );
    let again = reopened.state_mut();
    again.layout_adapter().reload_layouts(&[]);
    settle_indicators(again);
    let tab = again.runtime.tabs.active_id();
    again
        .layout_adapter()
        .switch_pane_layout(tab, PaneSide::Flow, first)
        .expect("back on Layout 1");
    settle_indicators(again);
    assert_eq!(
        indicator_count(again, PaneSide::Flow),
        1,
        "the EMA made on Layout 1"
    );
}
