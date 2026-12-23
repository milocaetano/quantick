use super::*;
use quantick_workspace::canvas::{PaneKind, PaneMode};

/// `ƒx` opens the library on its own pane whichever pane had focus, and what it
/// adds lands there. The library is modal, and a click off it hands the app
/// back: the keys reach the chrome again and the header answers again.
#[test]
fn the_fx_opens_the_library_on_its_pane_and_a_click_off_hands_the_app_back() {
    let picker = |app: &QuantickApp| app.surfaces.indicator_picker.model_state.picker.target;
    for (side, focus) in [
        (PaneSide::Flow, PaneSide::Time(0)),
        (PaneSide::Time(0), PaneSide::Flow),
    ] {
        let (mut h, _ends) = flow_harness();
        h.state_mut().active_tab_mut().focus = focus;
        h.run_steps(2);
        let before = h.state().active_tab().pane(side).indicators.all().len();
        let fx = fx_of(&h, side).center();
        click(&mut h, fx);
        h.step();
        let app = h.state();
        assert_eq!(app.active_tab().focused_side(), side);
        let pane = app.active_tab().pane(side).id;
        assert_eq!(picker(app), Some((app.runtime.tabs.active_id(), pane)));
        let add = crate::toolbar::ToolbarAction::AddNative("native.ema");
        h.state_mut().apply_toolbar_action(add);
        settle_indicators(h.state_mut());
        assert_eq!(
            h.state().active_tab().pane(side).indicators.all().len(),
            before + 1
        );
        if side != PaneSide::Flow {
            continue;
        }
        click(&mut h, egui::pos2(30.0, 400.0));
        assert!(picker(h.state()).is_none(), "a click off closes it");
        let dock = h.state().surfaces.dock.visible();
        chord(&mut h, egui::Key::B, VIEW_KEYS);
        assert_ne!(
            h.state().surfaces.dock.visible(),
            dock,
            "keys reach the chrome"
        );
        chord(&mut h, egui::Key::B, VIEW_KEYS);
        assert_eq!(h.state().surfaces.dock.visible(), dock, "and back");
        let fx = fx_of(&h, PaneSide::Flow).center();
        click(&mut h, fx);
        assert!(picker(h.state()).is_some(), "the header answers again");
    }
}

/// The gear opens the panel beside the price axis and the chart pays for it,
/// the header line untouched; a second click and the × give the width back, and
/// `Ctrl+Shift+O` is the same click. A right click on a glyph or on the gear
/// looks: it opens that layer's section, or offers both, and switches nothing.
/// A tab not showing its flow pane has no gear and the key opens nothing.
#[test]
fn the_gear_opens_the_panel_the_chart_shrinks_for() {
    let (mut h, _ends) = flow_harness();
    let wide = chart_area(h.state(), PaneSide::Flow);
    let gear = flow_control(h.state(), GEAR);
    assert_eq!(scene_selected(h.state(), GEAR), Some(false));
    click(&mut h, gear.center());
    h.step();
    assert!(panel_open(h.state()));
    let narrow = chart_area(h.state(), PaneSide::Flow);
    let width = wide.width() - narrow.width();
    assert!(
        (PANEL_MIN_WIDTH_PX..=PANEL_MAX_WIDTH_PX).contains(&width),
        "{width}"
    );
    assert_eq!(
        (narrow.left(), narrow.y_range()),
        (wide.left(), wide.y_range())
    );
    assert_eq!(
        flow_control(h.state(), GEAR),
        gear,
        "the gear stays on its line"
    );
    assert_eq!(scene_selected(h.state(), GEAR), Some(true));
    let texts = painted_text(&frame(&mut h));
    assert!(
        texts.iter().any(|text| text.starts_with("ORDER FLOW · ")),
        "{texts:?}"
    );
    click(&mut h, gear.center());
    assert!(!panel_open(h.state()));
    assert_eq!(chart_area(h.state(), PaneSide::Flow), wide);
    assert_eq!(
        scene_selected(h.state(), section_control(PanelSection::L2)),
        None
    );
    click(&mut h, gear.center());
    h.step();
    click_flow(&mut h, PANEL_CLOSE);
    assert!(!panel_open(h.state()), "the × closes it");
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(panel_open(h.state()), "the key opens it");
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(!panel_open(h.state()), "and closes it");

    let symbol = h.state().active_tab().core.symbol.clone();
    let layers = |app: &QuantickApp| (on(app, ChartLayer::Bubbles), on(app, ChartLayer::Heatmap));
    let unfolded = |app: &QuantickApp, section| {
        app.runtime
            .tabs
            .panel_folds()
            .section_open(&symbol, section)
    };
    let looks = [
        (LayerToggle::Bubbles, PanelSection::Bubbles),
        (LayerToggle::Heatmap, PanelSection::L2),
        (LayerToggle::LiveStrip, PanelSection::L2),
    ];
    for (toggle, section) in looks {
        let fold = json!({ "section": section.id(), "open": false });
        settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
        let before = layers(h.state());
        let glyph = flow_control(h.state(), layer(toggle)).center();
        secondary_click(&mut h, glyph);
        assert!(panel_open(h.state()), "{toggle:?}");
        assert!(
            !unfolded(h.state(), section),
            "{toggle:?} lands on the page: {section:?} stays folded under it"
        );
        assert_eq!(
            layers(h.state()),
            before,
            "{toggle:?}: looking is not enabling"
        );
        settings_call(h.state_mut(), CLOSE_CAPABILITY_ID, json!({})).unwrap();
        h.step();
    }
    // Asked while the panel is open and scrolled to a section, the page
    // comes back to the top.
    let bubbles = json!({ "section": PanelSection::Bubbles.id() });
    settings_call(h.state_mut(), OPEN_CAPABILITY_ID, bubbles).unwrap();
    h.run_steps(30);
    let page_top =
        |h: &mut AppHarness| painted_text_center(&frame(h), "Show Trail (candles)").map(|at| at.y);
    let away = page_top(&mut h);
    let glyph = flow_control(h.state(), layer(LayerToggle::Bubbles)).center();
    secondary_click(&mut h, glyph);
    h.run_steps(30);
    let back = page_top(&mut h).expect("the page is on screen again");
    assert!(away.is_none_or(|away| away < back), "{away:?} {back}");
    settings_call(h.state_mut(), CLOSE_CAPABILITY_ID, json!({})).unwrap();
    h.step();
    for section in PanelSection::ALL {
        let fold = json!({ "section": section.id(), "open": false });
        settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
        h.step();
        let before = layers(h.state());
        let gear = flow_control(h.state(), GEAR).center();
        secondary_click(&mut h, gear);
        let output = frame(&mut h);
        assert!(!panel_open(h.state()), "the menu opens nothing by itself");
        let entry = painted_text_center(&output, section.title()).expect("the menu's entry");
        click(&mut h, entry);
        h.run_steps(30);
        assert!(panel_open(h.state()), "{section:?}");
        assert!(
            !unfolded(h.state(), section),
            "{section:?} lands on the page, its section as it was left"
        );
        assert_eq!(
            layers(h.state()),
            before,
            "{section:?}: looking is not enabling"
        );
        settings_call(h.state_mut(), CLOSE_CAPABILITY_ID, json!({})).unwrap();
        h.step();
    }

    h.state_mut().active_tab_mut().canvas.fold(true, true);
    h.run_steps(2);
    assert_eq!(scene_selected(h.state(), GEAR), None);
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(
        !panel_open(h.state()),
        "nor does the key open what cannot show"
    );
}

/// The flow pane popped out to its own OS window by its menu.
fn popped_out() -> (AppHarness, impl Sized) {
    let (mut h, ends) = flow_harness();
    let panes = h.state().active_tab().canvas.state.panes();
    let slot = (panes.iter().find(|pane| pane.1 != PaneKind::Time))
        .unwrap()
        .0;
    let menu = format!("pane_menu.{slot}");
    for id in [&menu, &format!("{menu}.open_in_new_window")] {
        let at = drawn(h.state(), id).expect(id).center();
        click(&mut h, at);
        h.run_steps(3);
    }
    let mode = h.state().active_tab().canvas.state.mode(slot);
    assert_eq!(mode, Some(PaneMode::OsWindow));
    (h, ends)
}

/// In its own OS window the flow pane's gear opens and closes the panel.
#[test]
fn a_popped_out_flow_panes_gear_opens_and_closes_the_panel() {
    let (mut h, _ends) = popped_out();
    click_flow(&mut h, GEAR);
    assert!(panel_open(h.state()), "the gear opens it");
    click_flow(&mut h, GEAR);
    assert!(!panel_open(h.state()), "and closes it");
}

/// There a right click on a glyph opens the panel.
#[test]
fn a_popped_out_flow_panes_glyph_opens_the_panel() {
    let (mut h, _ends) = popped_out();
    let glyph = flow_control(h.state(), layer(LayerToggle::Bubbles)).center();
    secondary_click(&mut h, glyph);
    assert!(panel_open(h.state()));
}

/// There the chart menu's settings door opens the panel.
#[test]
fn a_popped_out_flow_panes_menu_door_opens_the_panel() {
    let (mut h, _ends) = popped_out();
    let chart = h.state().active_tab().flow_pane.frame.chart_area;
    secondary_click(&mut h, chart.unwrap().egui().center());
    let door = painted_text_center(h.output(), "configure L2\u{2026}").expect("the door");
    click(&mut h, door);
    assert!(panel_open(h.state()));
}

/// The panel's key stays silent there: no panel, and no refusal told.
#[test]
fn a_popped_out_flow_pane_leaves_the_panels_key_silent() {
    let (mut h, _ends) = popped_out();
    chord(&mut h, egui::Key::O, VIEW_KEYS);
    assert!(!panel_open(h.state()));
    let told = painted_text(h.output());
    assert!(!told.iter().any(|text| text.contains("order-flow panel")));
}

/// The open panel's sections: a click on a header folds the state the call
/// folds, each state stands at the panel's right on its header's line clear of
/// its title, a section asked for lands at the top, and the scene names both
/// sections, in view or scrolled out, one out of view without a rectangle and
/// saying why, even with no room beside the chart. The landing's frames are
/// `workspace`'s `orderflow_panel_tests`.
#[test]
fn the_panel_sections_fold_by_click_and_stand_in_the_scene() {
    let (mut h, _ends) = flow_harness();
    let (l2, bubbles) = (
        section_control(PanelSection::L2),
        section_control(PanelSection::Bubbles),
    );
    assert_eq!(
        scene_selected(h.state(), l2),
        None,
        "a closed panel lists neither"
    );
    settings_call(
        h.state_mut(),
        OPEN_CAPABILITY_ID,
        json!({ "section": "l2" }),
    )
    .unwrap();
    h.run_steps(30);
    let top = flow_control(h.state(), l2).top();
    let fold = json!({ "section": "l2", "open": false });
    settings_call(h.state_mut(), SECTION_CAPABILITY_ID, fold).unwrap();
    h.run_steps(30);
    assert_eq!(scene_selected(h.state(), l2), Some(false));

    let close = flow_control(h.state(), PANEL_CLOSE);
    let output = frame(&mut h);
    for section in PanelSection::ALL {
        let header = flow_control(h.state(), section_control(section));
        let words = h.state().active_tab().tape().panel_section_state(section);
        let state = (painted_text_rects(&output, &words).into_iter())
            .find(|rect| rect.y_range().contains(header.center().y))
            .expect("its state is painted on its header's line");
        let title = (painted_text_rects(&output, &section.title().to_uppercase()).into_iter())
            .find(|rect| header.contains_rect(*rect))
            .expect("its title is painted on its band");
        assert!(state.left() >= title.right(), "{section:?}: {state:?}");
        assert!(
            header.contains_rect(state),
            "{section:?} on its band: {state:?}"
        );
        assert!(
            (close.right() - state.right()).abs() < 20.0,
            "{section:?} at the right"
        );
        assert!(
            (state.center().y - header.center().y).abs() < 2.0,
            "{section:?}"
        );
    }
    let header = flow_control(h.state(), l2);
    click(&mut h, header.left_center() + egui::vec2(20.0, 0.0));
    assert_eq!(
        scene_selected(h.state(), l2),
        Some(true),
        "the click unfolds it"
    );

    settings_call(
        h.state_mut(),
        OPEN_CAPABILITY_ID,
        json!({ "section": "bubbles" }),
    )
    .unwrap();
    h.run_steps(60);
    let landed_at = flow_control(h.state(), bubbles).top();
    // egui's scroll target keeps one item spacing above what it brings up.
    assert!(
        (landed_at - top).abs() < 6.0,
        "bubbles lands at {landed_at}, top {top}"
    );
    let pane = h.state().active_tab().flow_pane.id;
    let scene = observer_scene(h.state());
    let read = |control: HeaderControl| {
        let id = format!("pane.{pane}.header.{}", control.id_in_header());
        scene_control(&scene, &id).clone()
    };
    let (above, landed) = (read(l2), read(bubbles));
    assert_eq!(landed["bounds_availability"]["available"], true);
    assert_eq!(above["availability"]["available"], true, "its call works");
    assert_eq!(above["bounds_availability"]["available"], false);
    let reason = "the_control_is_off_screen_or_its_rectangle_unreportable";
    assert_eq!(above["bounds_availability"]["reason"], reason);
    assert_eq!(above["selected"], true, "open, wherever it has scrolled to");
    let land = |h: &mut AppHarness, section: &str, control| {
        let ask = json!({ "section": section });
        settings_call(h.state_mut(), OPEN_CAPABILITY_ID, ask).unwrap();
        h.run_steps(60);
        let at = flow_control(h.state(), control).top();
        assert!((at - top).abs() < 6.0, "{section} lands at {at}, top {top}");
    };
    land(&mut h, "l2", l2);
    land(&mut h, "bubbles", bubbles);
    let (mut fresh, _fresh_ends) = flow_harness();
    land(&mut fresh, "bubbles", bubbles);
    let over = flow_control(h.state(), bubbles).center();
    wheel(&mut h, over, 120.0);
    h.run_steps(30);
    let scrolled = flow_control(h.state(), bubbles).top();
    assert!(
        scrolled > landed_at + 50.0,
        "a hand's wheel ends the landing: {scrolled}"
    );
    h.set_size(egui::vec2(300.0, 700.0));
    h.run_steps(3);
    for section in [l2, bubbles] {
        assert!(
            scene_selected(h.state(), section).is_some(),
            "{section:?} with no room"
        );
    }
}

/// Open and folded survive a save and a restore, and an old file's L2 dock tab
/// opens the panel only on a tab showing its flow pane: the restore asks the
/// tab. What the file keeps is `workspace`'s `arrangement_document_tests`.
#[test]
fn the_panel_survives_a_save_and_a_restore_only_where_flow_shows() {
    let (mut h, _ends) = flow_harness();
    let app = h.state_mut();
    let restore =
        |app: &mut QuantickApp, tabs: &[ui_state::SavedTab], chrome: &ui_state::SavedChrome| {
            let file = ui_state::Workspace::new(true, None, 0, tabs.to_vec(), Some(chrome.clone()));
            app.restore_workspace(file);
        };
    settings_call(app, OPEN_CAPABILITY_ID, json!({})).unwrap();
    let fold = |open| json!({ "section": "l2", "open": open });
    settings_call(app, SECTION_CAPABILITY_ID, fold(false)).unwrap();
    let (mut tabs, mut chrome) = app.workspace_state().capture_arrangement();
    let symbol = tabs[0].symbol.clone();
    settings_call(app, CLOSE_CAPABILITY_ID, json!({})).unwrap();
    settings_call(app, SECTION_CAPABILITY_ID, fold(true)).unwrap();
    restore(app, &tabs, &chrome);
    assert!(panel_open(app), "open survives");
    let folds = app.runtime.tabs.panel_folds();
    assert!(
        !folds.section_open(&symbol, PanelSection::L2),
        "and the fold"
    );

    chrome.dock_tab = Some(ui_state::SavedDockTab::L2);
    chrome.dock_visible = true;
    tabs[0].orderflow_panel = Default::default();
    for (collapsed, opens) in [(true, false), (false, true)] {
        tabs[0].flow_collapsed = collapsed;
        restore(app, &tabs, &chrome);
        assert_eq!(panel_open(app), opens, "flow collapsed: {collapsed}");
    }
}

/// The window list closes with its selector, whether the view drops the tape,
/// the flow pane collapses or another tab takes the canvas: no popup stays open
/// behind a control no one can see.
#[test]
fn the_window_list_closes_when_its_selector_goes() {
    let (mut h, _ends) = flow_harness();
    let open = |h: &mut AppHarness| {
        h.step();
        click_flow(h, HeaderControl::TapeWindow);
        assert!(egui::Popup::is_any_open(&h.ctx), "the list opened");
    };
    open(&mut h);
    set_view(&mut h, LaneView::CandlesOnly);
    assert!(!egui::Popup::is_any_open(&h.ctx), "the tape went");
    set_view(&mut h, LaneView::Beside);
    open(&mut h);
    assert!(h.state_mut().active_tab_mut().canvas.fold(true, true));
    h.step();
    assert!(!egui::Popup::is_any_open(&h.ctx), "collapsed");
    h.state_mut().active_tab_mut().canvas.fold(true, false);
    open(&mut h);
    let app = h.state_mut();
    app.open_tab("binance".to_owned(), "OTHERUSDT".to_owned(), None);
    app.runtime.tabs.select(app.runtime.tabs.len() - 1);
    h.step();
    assert!(!egui::Popup::is_any_open(&h.ctx), "another tab");
}
