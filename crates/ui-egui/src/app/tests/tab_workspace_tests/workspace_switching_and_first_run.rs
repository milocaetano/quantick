use super::*;

/// The panes of a time+time+flow canvas arrive one per frame; the first run
/// waits for all of them, so the seeded recipe is what the tab ends up showing.
#[test]
fn a_first_run_on_a_two_context_desk_seeds_after_every_pane_stands() {
    let layouts = crate::scratch::ScratchFile::new("workspace-two-context-seed", "layouts.toml");
    let (mut app, _evt, _cmd, _book) = test_app();
    app.runtime
        .workspace
        .set_layouts_path(layouts.to_path_buf());
    app.runtime.workspace.files.layouts_mut().set_blocked(false);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    frames(&mut app, 4);
    let tab = app.runtime.tabs.active_id();
    assert_eq!(app.active_tab().time_panes.len(), 2);
    let store = app.runtime.book();
    let state = store.book().tab_state(tab).expect("seeded");
    assert!(!state.modified, "a seeded tab reads as clean");
    let recipe = store.book().recipe(state.workspace).expect("its recipe");
    assert_eq!(recipe.context_panes().len(), 2, "both context panes");
    assert_eq!(Some(recipe), live_recipe(&app.runtime, tab).as_ref());
    let seeded = state.workspace.to_owned();
    let reopened = quantick_stores::workspaces::WorkspaceBookStore::open_beside(&layouts);
    assert!(
        reopened.book().recipe(&seeded).is_some(),
        "{seeded} was saved"
    );
}

/// The footprint style and the layers are the tab's: an edit on one tab
/// reaches another on the same workspace only by Save to. So do indicators on
/// a strip layout the other tab does not show; on one it shows they are the
/// workspace's: see `an_indicator_added_on_a_flow_pane_reaches_every_pane…`.
#[test]
fn footprint_style_and_layers_stay_on_their_tab_until_save_to() {
    let (mut app, first, second, _layouts) = scratch_desk("workspace-no-leak-all");
    app.book_mut().save_as(first, "Shared").unwrap();
    set_tab_workspace(&mut app.workspace_calls(), second, "Shared").unwrap();
    frames(&mut app, 3);
    let edited = app.runtime.tabs.active_id();
    let other = if edited == first { second } else { first };
    let session = app.runtime.workspace.files.layouts_mut().session_mut();
    let apart = session.create(Some("Apart")).expect("a free name");
    app.layout_adapter()
        .switch_pane_layout(other, PaneSide::Flow, apart)
        .expect("a known layout");
    frames(&mut app, 2);
    let before = live_recipe(&app.runtime, other).expect("an open tab");

    let window = app.runtime.footprint_config.clone();
    let style = quantick_stores::footprint_config::FootprintStyle::ALL
        .into_iter()
        .find(|style| *style != window.style)
        .expect("more than one style");
    let change = quantick_stores::footprint_config::FootprintConfig { style, ..window };
    app.layers()
        .apply_footprint_change(crate::surfaces::FootprintChange::Applied(Box::new(change)));
    app.layout_adapter()
        .indicator_layout()
        .show((edited, PaneSide::Flow), &[ema()]);
    let (layer, on) = some_layer(&app, edited, 0);
    let tab = app.runtime.tabs.by_id_mut(edited).expect("an open tab");
    quantick_layers::apply_states(
        &mut tab.flow_pane.layer_write(),
        &std::collections::BTreeMap::from([(layer, !on)]),
    );
    frames(&mut app, 3);
    observe_tab(&mut app, other);

    let store = app.runtime.book();
    assert!(store.tab_row(edited).1, "the edits mark their tab");
    assert!(!store.tab_row(other).1, "and no other");
    assert_eq!(live_recipe(&app.runtime, other).as_ref(), Some(&before));

    let saved = save_tab_to(&mut app.workspace_calls(), edited).expect("saved");
    assert_eq!(saved.tabs_changed, [other]);
    frames(&mut app, 3);
    let followed = live_recipe(&app.runtime, other).expect("an open tab");
    assert_eq!(
        followed
            .setting(0, "footprint_style")
            .and_then(|style| style.as_str()),
        Some(style.id())
    );
    assert_eq!(followed.panes[0].indicators, [ema()]);
    assert_eq!(followed.panes[0].layers.get(layer.id()), Some(&!on));
    assert!(!app.runtime.book().tab_row(other).1);
}

/// The panes of every tab on one workspace and one strip layout share one
/// copy: an indicator added on one tab's flow pane reaches both its context
/// panes, the second built a frame after the first, and both panes of the other
/// tab; a removal on a context pane reaches them all; both tabs read the one
/// held edit.
#[test]
fn an_indicator_added_on_a_flow_pane_reaches_every_pane_of_its_layout_in_both_tabs() {
    let (mut app, first, second, _layouts) = scratch_desk("workspace-mirror-in-tab");
    let a = app.runtime.tabs.active_id();
    let b = if a == first { second } else { first };
    for tab in [a, b] {
        let tab = app.runtime.tabs.by_id_mut(tab).expect("an open tab");
        tab.set_layout(CanvasLayout::TimeTimeAndFlow);
    }
    frames(&mut app, 4);
    observe_tab(&mut app, a);
    let book = app.book_mut();
    book.save_as(a, "Pair").expect("a free name");
    set_tab_workspace(&mut app.workspace_calls(), b, "Pair").expect("a known workspace");
    frames(&mut app, 5);
    assert_eq!(app.runtime.book().tab_row(b), ("Pair".to_owned(), false));
    let panes = [PaneSide::Flow, PaneSide::Time(0), PaneSide::Time(1)];
    let strip = |app: &QuantickApp, tab, side| app.runtime.layout_state().pane_layout(tab, side);
    let flow = strip(&app, a, PaneSide::Flow);
    for side in panes {
        assert_eq!(flow, strip(&app, a, side), "one strip layout");
        assert_eq!(flow, strip(&app, b, side), "on both tabs");
    }
    let counts = |app: &mut QuantickApp| {
        // A view appears only when its worker answers: wait for both tabs'
        // workers, not for frames.
        settle_indicators(app);
        for pane in app.runtime.tabs.iter_mut().flat_map(|tab| tab.panes_mut()) {
            pane.indicator_worker.flush();
            pane.apply_indicator_events();
        }
        [a, b].map(|tab| {
            let tab = app.runtime.tabs.by_id(tab).expect("an open tab");
            panes.map(|side| tab.pane(side).indicators.all().len())
        })
    };
    let before = counts(&mut app);

    app.active_tab_mut().focus = PaneSide::Flow;
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    frames(&mut app, 2);
    let added = before.map(|tab| tab.map(|count| count + 1));
    assert_eq!(counts(&mut app), added, "every pane of both tabs");
    observe_tab(&mut app, b);
    let store = app.runtime.book();
    assert!(store.tab_row(a).1, "the edit marks its tab");
    assert!(store.tab_row(b).1, "and the other, which shows it");

    let context = app.runtime.tabs.by_id(a).expect("an open tab");
    let slot = context.pane(PaneSide::Time(0)).indicators.all()[0].slot;
    app.active_tab_mut().focus = PaneSide::Time(0);
    app.apply_toolbar_action(ToolbarAction::RemoveIndicator(slot.0));
    frames(&mut app, 2);
    assert_eq!(counts(&mut app), before, "a removal reaches them all");
}

/// A new workspace reads clean once the tab's panes stand on it again: the
/// empty recipe keeps the sizes the tab reads back.
#[test]
fn a_new_workspace_reads_clean_after_real_frames() {
    let (mut app, first, _, _layouts) = desk_of("workspace-new-clean", 0);
    edit_split(&mut app, first, 0.37);
    let input = serde_json::json!({ "name": "Blank" });
    app.control_action(
        "workspace.new",
        1,
        crate::control::ActionOrigin::Human,
        input,
    )
    .expect("workspace.new");
    frames(&mut app, 4);
    let store = app.runtime.book();
    assert_eq!(store.tab_row(first), ("Blank".to_owned(), false));
    let recipe = store.book().recipe("Blank").expect("stored");
    assert!(recipe.panes[0].indicators.is_empty());
    assert!(
        recipe
            .context_panes()
            .iter()
            .all(|pane| pane.indicators.is_empty())
    );
    let before = live_recipe(&app.runtime, first).unwrap();
    let (layer, enabled) = some_layer(&app, first, 0);
    app.book_mut().save_as(first, "Styled").unwrap();
    let window = app.runtime.footprint_config.clone();
    let different = quantick_stores::footprint_config::FootprintStyle::ALL
        .into_iter()
        .find(|style| *style != window.style)
        .unwrap();
    let tab = app.runtime.tabs.by_id_mut(first).unwrap();
    for pane in tab.panes_mut() {
        pane.presentation
            .footprint
            .config
            .pin_style(different, &window);
        quantick_layers::apply_states(
            &mut pane.layer_write(),
            &std::collections::BTreeMap::from([(layer, !enabled)]),
        );
    }
    frames(&mut app, 3);
    save_tab_to(&mut app.workspace_calls(), first).unwrap();
    let styled = live_recipe(&app.runtime, first).unwrap();
    assert_ne!(
        styled.setting(0, "footprint_style"),
        before.setting(0, "footprint_style")
    );
    assert_ne!(
        styled.panes[0].layers.get(layer.id()),
        before.panes[0].layers.get(layer.id())
    );
    set_tab_workspace(&mut app.workspace_calls(), first, "Blank").unwrap();
    frames(&mut app, 3);
    let returned = live_recipe(&app.runtime, first).unwrap();
    assert_eq!(returned.panes[0].layers, before.panes[0].layers);
    assert_eq!(
        returned.setting(0, "footprint_style"),
        before.setting(0, "footprint_style")
    );
}

/// A new tab on a market opens its context chart on the interval that market
/// remembers, as it opens its flow chart on the market's bar.
#[test]
fn a_new_tab_on_a_market_opens_on_the_timeframe_it_remembers() {
    let (mut app, _commands) = split_state(50);
    let hour = quantick_engine::bar_registry::BUILTIN_BARS.parse("time:3600000");
    app.active_tab_mut()
        .set_pane_bar_spec(1, hour.expect("a time bar"))
        .expect("the time pane takes it");
    frames(&mut app, 2);
    let shown = app.active_tab().time_panes[0]
        .series
        .state
        .spec()
        .to_config_string();
    let market = (
        app.active_tab().core.feed_id.clone(),
        app.active_tab().core.symbol.clone(),
    );
    let snapshot = app.workspace_calls().listed_markets();
    let choice = snapshot.choice((&market.0, &market.1), None, None, false);
    let choice = choice.expect("the market is listed");
    assert_eq!(choice.context_bars, std::slice::from_ref(&shown));
    let _ = app.workspace_calls().market_tabs().open_tab(&choice, None);
    frames(&mut app, 2);
    // The new tab opens on its feed's canvas; its first context chart, when
    // the trader adds one, stands on the market's timeframe.
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    frames(&mut app, 3);
    let opened = app
        .active_tab()
        .time_panes
        .first()
        .expect("a context chart");
    assert_eq!(opened.series.state.spec().to_config_string(), shown);
}

/// A workspace saved before rails carried its column fold as a flag, with
/// no canvas or beside a maximized, floated or minimized flow chart: applied
/// to a tab it lands as the fold the save reads (owned by
/// `canvas::state_tests`), under a maximized flow where the save kept one,
/// and the tab reads clean and stays clean.
#[test]
fn an_old_folded_recipe_lands_and_reads_clean() {
    use quantick_workspace::canvas::{CanvasRect, CanvasState};
    use quantick_workspace::workspace_recipe::WorkspaceRecipe;
    type Shape = fn(&mut CanvasState) -> Result<bool, quantick_workspace::canvas::CanvasRefusal>;
    // Case, the save's canvas move, the landed folds, the landed maximized pane.
    let rows: [(&str, Option<Shape>, _, Option<u32>); 4] = [
        ("no canvas", None, (true, false), None),
        (
            "maximized",
            Some(|c: &mut CanvasState| c.maximize(1)),
            (true, false),
            Some(1),
        ),
        (
            "floated",
            Some(|c: &mut CanvasState| c.float(1, CanvasRect::new(100.0, 100.0, 400.0, 300.0))),
            (false, false),
            None,
        ),
        (
            "minimized",
            Some(|c: &mut CanvasState| c.minimize(1)),
            (false, false),
            None,
        ),
    ];
    for (case, shape, folds, maximized) in rows {
        let file = format!("workspace-old-fold-{}", case.replace(' ', "-"));
        let layouts = crate::scratch::ScratchFile::new(&file, "layouts.toml");
        let (mut app, first, second) = two_tabs(&layouts);
        let tab = app.runtime.tabs.by_id_mut(first).expect("an open tab");
        tab.set_layout(CanvasLayout::TimeAndFlow);
        frames(&mut app, 4);
        let mut old = live_recipe(&app.runtime, first).expect("an open tab");
        let canvas = shape.map(|shape| {
            let preset = crate::canvas_layout::preset("time+flow").expect("registered");
            // As the base saved it: the tree's shares mirror the column split.
            let mut canvas = CanvasState::from_preset_split(preset, old.split_fraction);
            assert_eq!(shape(&mut canvas), Ok(true), "{case}");
            canvas
        });
        (old.canvas, old.context_collapsed, old.flow_collapsed) = (canvas, true, false);
        // Read back as the base wrote it.
        let old: WorkspaceRecipe =
            toml::from_str(&toml::to_string(&old).expect("a recipe writes")).expect("and reads");
        let name = format!("Folded {case}");
        let book = app.book_mut();
        book.observe(first, &old).expect("held");
        book.save_as(first, &name).expect("a free name");

        set_tab_workspace(&mut app.workspace_calls(), second, &name).expect("a known workspace");
        frames(&mut app, 5);
        let tab = app.runtime.tabs.by_id(second).expect("an open tab");
        assert_eq!(tab.canvas.folds(), folds, "{case}");
        assert_eq!(tab.canvas.state.maximized(), maximized, "{case}");
        if shape.is_none() {
            assert!(
                tab.canvas.column_painted(),
                "{case}: on the column painter's own rail"
            );
        }
        let row = app.runtime.book().tab_row(second);
        assert_eq!(row, (name.clone(), false), "{case}: the tab reads clean");
        for _ in 0..2 {
            frames(&mut app, 3);
            assert!(!app.runtime.book().tab_row(second).1, "{case}: still clean");
        }
    }
}

/// #1057: a stacked chart folded on a saved workspace stays folded through a
/// switch away and back, in the model, the scene and the painted rail, and
/// the next capture still matches the save.
#[test]
fn a_folded_stacked_chart_survives_a_workspace_switch() {
    use quantick_control_handlers::layout::LayoutTab as _;
    let (mut app, first, _, _layouts) = scratch_desk("workspace-stacked-fold");
    let tab = app.runtime.tabs.by_id_mut(first).expect("an open tab");
    tab.set_layout(CanvasLayout::TimeTimeAndFlow);
    app.runtime.tabs.select(0);
    frames(&mut app, 4);
    let tab = app.runtime.tabs.by_id_mut(first).expect("an open tab");
    let pair = (tab.time_panes[0].id, tab.time_panes[1].id);
    let agent = quantick_control::wire::ActorKind::Agent;
    let folded = tab.resize_context_pair(first, pair, 1.0, agent);
    assert!(matches!(folded, Some(Ok((_, true)))), "{folded:?}");
    frames(&mut app, 2);
    let own = app.runtime.book().tab_row(first).0;
    let stacked = live_recipe(&app.runtime, first).expect("an open tab");
    assert_eq!(stacked.context_panes_collapsed, [false, true]);
    let book = app.book_mut();
    book.observe(first, &stacked).expect("held");
    book.save_as(first, "Stacked").expect("a free name");

    set_tab_workspace(&mut app.workspace_calls(), first, &own).expect("its own workspace");
    frames(&mut app, 3);
    set_tab_workspace(&mut app.workspace_calls(), first, "Stacked").expect("back");
    frames(&mut app, 3);
    let tab = app.runtime.tabs.by_id(first).expect("an open tab");
    let canvas = &tab.canvas;
    let slot =
        quantick_workspace::canvas::seat_slot(&canvas.state, &mut canvas.seats.clone(), Some(1))
            .expect("the lower chart");
    assert!(canvas.state.railed().contains(&slot), "the model");
    let rail = format!("pane_menu.{slot}.rail");
    assert!(
        tab.ui.menus.drawn.iter().any(|control| control.id == rail),
        "the scene"
    );
    let (_, bands) =
        crate::shell::canvas::context_stack_geometry(canvas, &tab.time_panes).expect("the stack");
    let painted = bands.panes[1].height();
    assert!(
        (painted - crate::canvas_layout::COLLAPSED_PANE_WIDTH_PX).abs() < 0.5,
        "{painted}"
    );
    let live = live_recipe(&app.runtime, first).expect("an open tab");
    assert_eq!(live.context_panes_collapsed, [false, true], "the capture");
    assert_eq!(
        app.runtime.book().tab_row(first),
        ("Stacked".to_owned(), false),
        "the save still holds"
    );
}

/// A switch puts the other workspace's layout on the canvas, read as the
/// model, the picker and the panes: by the capsule menu's row, by the window
/// menu's Workspace submenu and by `tab.workspace.set`, each way.
#[test]
fn a_workspace_switch_paints_the_other_workspace_s_layout() {
    use crate::control::ActionOrigin;
    use serde_json::json;
    let (mut app, first, _, _layouts) = desk_of("workspace-switch-layout", 0);
    let ctx = egui::Context::default();
    let call = |app: &mut QuantickApp, id: &str, input: serde_json::Value| {
        app.control_action(id, 1, ActionOrigin::Human, input)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
    };
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    let default = canvas_read(&mut app);
    call(
        &mut app,
        "canvas.layout.pick",
        json!({ "preset_id": "charts-4" }),
    );
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    let quad = canvas_read(&mut app);
    assert_eq!(quad.0, Some("charts-4"));
    assert_ne!(quad, default, "the pick changed the canvas");
    call(&mut app, "workspace.save_as", json!({ "name": "Quad" }));
    run_frame_at(&mut app, &ctx, FULL_HD);
    assert_eq!(
        app.runtime.book().tab_row(first),
        ("Quad".to_owned(), false)
    );

    let shown = open_cell_menu(&mut app, &ctx);
    let row = shown
        .row("workspace_menu.workspace.Default")
        .expect("Default");
    click_sized(&mut app, &ctx, FULL_HD, row.center());
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    assert_eq!(app.runtime.book().tab_row(first).0, "Default");
    assert_eq!(
        canvas_read(&mut app),
        default,
        "the menu's row paints Default's layout"
    );

    let (_, submenu, output) = open_workspace_submenu(&mut app, &ctx);
    let row = painted_text_center(&output, "Quad").expect("Quad's row");
    assert!(submenu.contains(row), "Quad in the Workspace submenu");
    click_sized(&mut app, &ctx, TEST_WINDOW, row);
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    assert_eq!(app.runtime.book().tab_row(first).0, "Quad");
    assert_eq!(
        canvas_read(&mut app),
        quad,
        "the window menu paints Quad's layout"
    );
    call(&mut app, "tab.workspace.set", json!({ "name": "Default" }));
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    assert_eq!(canvas_read(&mut app), default, "the call paints Default's");
    call(&mut app, "tab.workspace.set", json!({ "name": "Quad" }));
    for _ in 0..4 {
        run_frame_at(&mut app, &ctx, FULL_HD);
    }
    assert_eq!(canvas_read(&mut app), quad, "the call paints Quad's layout");
}

/// The trader's book, cut down. A two-chart workspace puts its lower chart
/// on a range rule with a layer of its own. Landed on a one-chart tab, whose second chart is built
/// after the canvas, and on a tab still holding a second chart off screen,
/// each tab reads as the recipe; back on a one-chart workspace, so does the
/// tab with the second chart built. No landing reads as an edit.
#[test]
fn a_switch_lands_every_chart_s_rule_and_layers_and_reads_clean() {
    let (mut app, first, second, _layouts) = scratch_desk("workspace-switch-whole");
    frames(&mut app, 4);
    let (own, other) = (
        app.runtime.book().tab_row(first).0,
        app.runtime.book().tab_row(second).0,
    );
    let tab = app.runtime.tabs.by_id_mut(first).expect("an open tab");
    tab.set_layout(CanvasLayout::TimeTimeAndFlow);
    frames(&mut app, 4);
    // Read back as a save writes it: a stacked canvas whose slots a landing
    // numbers its own way, unlike the slots the pick above gave this tab.
    let mut two = live_recipe(&app.runtime, first).expect("an open tab");
    let lower = &mut two.panes[2];
    lower.bars = Some("renko:20".to_owned());
    let footprint = lower.layers.get("footprint").copied().expect("read");
    lower.layers.insert("footprint".to_owned(), !footprint);
    let book = app.book_mut();
    book.observe(first, &two).expect("held");
    book.save_as(first, "Two").expect("a free name");
    set_tab_workspace(&mut app.workspace_calls(), first, &own).expect("its own workspace");
    frames(&mut app, 4);
    let reads = |app: &QuantickApp, tab: u64, name: &str| {
        let live = live_recipe(&app.runtime, tab).expect("an open tab");
        let book = app.book();
        let recipe = book.recipe(name).expect("a saved workspace");
        assert_eq!(recipe.masked(&live), *recipe, "{name} on tab {tab}");
        let row = app.runtime.book().tab_row(tab);
        assert_eq!(row, (name.to_owned(), false), "no edit");
    };
    reads(&app, first, &own);

    for (tab, to) in [(second, "Two"), (first, "Two"), (second, other.as_str())] {
        set_tab_workspace(&mut app.workspace_calls(), tab, to).expect("a known workspace");
        frames(&mut app, 5);
        reads(&app, tab, to);
    }
}

/// The window's tab is moved by value through the main thread's frames when a
/// tab opens, and its context charts inline once overflowed Windows' 1 MiB
/// main-thread stack. Session's own test measures its test shell; this one
/// measures the tab the window holds.
#[test]
fn the_window_tab_keeps_its_context_charts_off_the_stack() {
    const BUDGET_BYTES: usize = 32 * 1024;
    let size = std::mem::size_of::<crate::shell::Tab>();
    assert!(
        size <= BUDGET_BYTES,
        "the window tab is {size} bytes, over its {BUDGET_BYTES}-byte budget; box the field that grew"
    );
}

/// A stored file like the trader's: the flow pane and two context panes of one
/// tab on three copies of one strip layout, each with another set. Brought
/// back, all three show the fullest set, a context pane's, on one copy. That
/// the file saved from that reads back the same is `quantick_workspace`'s
/// `panes_of_one_tab_on_one_strip_layout_always_share_a_set`.
#[test]
fn a_desk_on_twin_copies_comes_back_on_the_fullest_set() {
    let (mut app, _, _, _layouts) = scratch_desk("workspace-twin-copies");
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    frames(&mut app, 4);
    let flow = app.active_tab().flow_pane.layout_id().expect("seeded");
    let mut book = app.runtime.layout_state().layouts().clone();
    let native = |id: &str| quantick_workspace::indicator_document::SavedIndicator {
        kind: quantick_workspace::indicator_document::SavedKind::native(id),
        ..ema()
    };
    let fullest = vec![ema(), native("native.cvd"), native("native.volume")];
    let sets = [
        vec![ema()],
        fullest.clone(),
        vec![ema(), native("native.cvd")],
    ];
    let copies = sets.map(|set| {
        let copy = book.make_private_copy(flow).expect("a known layout");
        book.get_mut(copy).expect("just made").indicators = set;
        copy
    });
    let mut saved = quantick_ui_model::tab_record::saved_tab_of(app.active_tab());
    saved.flow_layout = Some(copies[0].0);
    saved.context_layouts = vec![copies[1].0, copies[2].0];
    app.runtime.workspace.files.layouts_mut().set_book(book);

    restore_desk(&mut app, saved, "ETHUSDT");
    assert_eq!(one_copy(&app), copies[1], "the fullest copy");
    assert_eq!(three_counts(&mut app), [3; 3]);
    let book = app.runtime.layout_state().layouts();
    assert_eq!(book.get(copies[1]).expect("held").indicators, fullest);
    assert!(book.get(copies[0]).is_none() && book.get(copies[2]).is_none());

    let saved = quantick_ui_model::tab_record::saved_tab_of(app.active_tab());
    assert_eq!(
        saved.context_layouts, [copies[1].0; 2],
        "the desk names one copy"
    );
}

/// Golden: a workspace remembers its timeframes. A saved on 5m and Tick 2000,
/// B on 1m and Tick 500; switching back to A reopens 5m and Tick 2000.
#[test]
fn a_workspace_switch_restores_the_timeframes_it_saved() {
    let (mut app, _commands) = split_state(50);
    let tab = app.runtime.tabs.active_id();
    app.book_mut().set_autosave(false);
    let put = |app: &mut QuantickApp, flow: &str, time: &str| {
        let rules = &quantick_engine::bar_registry::BUILTIN_BARS;
        let tab = app.active_tab_mut();
        tab.set_pane_bar_spec(0, rules.parse(flow).expect("a flow rule"))
            .expect("taken");
        tab.set_pane_bar_spec(1, rules.parse(time).expect("a time rule"))
            .expect("taken");
        frames(app, 3);
    };
    let shown = |app: &QuantickApp| {
        let tab = app.active_tab();
        let rule = |pane: &crate::pane::ChartPane| pane.series.state.spec().to_config_string();
        (rule(&tab.flow_pane), rule(&tab.time_panes[0]))
    };
    put(&mut app, "tick:2000", "time:300000");
    let a = shown(&app);
    quantick_control_handlers::workspace_book::save_tab_as(
        &mut app.workspace_calls(),
        tab,
        ("A", None),
    )
    .expect("A saved to disk");
    put(&mut app, "tick:500", "time:60000");
    let state = app.book().tab_state(tab);
    assert!(
        state.expect("adopted").modified,
        "a timeframe change marks A"
    );
    let b = shown(&app);
    quantick_control_handlers::workspace_book::save_tab_as(
        &mut app.workspace_calls(),
        tab,
        ("B", None),
    )
    .expect("B saved to disk");
    assert_ne!(a, b);
    app.store_mut().reload();
    frames(&mut app, 2);
    set_tab_workspace(&mut app.workspace_calls(), tab, "A").expect("a known workspace");
    frames(&mut app, 4);
    assert_eq!(shown(&app), a, "A reopens on its own timeframes");
    let state = app.book().tab_state(tab);
    assert!(!state.expect("adopted").modified, "and reads clean");
    set_tab_workspace(&mut app.workspace_calls(), tab, "B").expect("a known workspace");
    frames(&mut app, 4);
    assert_eq!(shown(&app), b, "and B on its");
}

/// A first run on two real tabs: each seed is what its tab shows, and the
/// upkeep's save reaches the disk, so the seeds are there on a reopen.
#[test]
fn a_first_run_seeds_what_each_tab_shows_and_writes_it_to_disk() {
    let (app, first, second, layouts) = scratch_desk("workspace-first-run");
    for tab in [first, second] {
        let store = app.runtime.book();
        let state = store.book().tab_state(tab).expect("seeded");
        assert_eq!(
            store.book().recipe(state.workspace),
            live_recipe(&app.runtime, tab).as_ref(),
            "the recipe is what the tab shows"
        );
    }
    let book = app.runtime.book();
    let reopened = quantick_stores::workspaces::WorkspaceBookStore::open_beside(&layouts);
    for tab in [first, second] {
        let seeded = book.book().tab_state(tab).expect("seeded").workspace;
        assert!(
            reopened.book().recipe(seeded).is_some(),
            "{seeded} was saved"
        );
    }
}

/// A desk brought back joins the book through the real frame alone, on the
/// workspace it named, and that workspace's recipe lands on it.
#[test]
fn the_real_frame_adopts_a_restored_tab_on_its_saved_workspace() {
    let (mut app, first, _, _layouts) = scratch_desk("workspace-frame-adopts");
    edit_split(&mut app, first, 0.31);
    let book = app.book_mut();
    book.save_as(first, "Scalp").expect("a free name");
    let tab = app.runtime.tabs.by_id(first).expect("an open tab");
    let mut saved = quantick_ui_model::tab_record::saved_tab_of(tab);
    saved.symbol = "ETHUSDT".to_owned();
    saved.split_fraction = Some(0.6);
    saved.workspace = Some("Scalp".to_owned());
    saved.workspace_copy = None;
    let config = app.config.clone();
    let desk = ui_state::Workspace::new(true, None, 0, vec![saved], None);
    app.arrangement_adapter()
        .restore_workspace(ui_state::restore(
            desk,
            &config,
            crate::pane::clamp_pane_fraction,
        ));
    let restored = app.runtime.tabs.active_id();
    assert_eq!(app.active_tab().core.symbol, "ETHUSDT");
    assert!(
        app.book().tab_state(restored).is_none(),
        "nothing has adopted it yet"
    );

    frames(&mut app, 4);
    assert_eq!(
        app.runtime.book().tab_row(restored),
        ("Scalp".to_owned(), false)
    );
    let live = live_recipe(&app.runtime, restored).expect("an open tab");
    assert_eq!(
        live.split_fraction,
        Some(0.31),
        "the workspace's, not the desk's"
    );
}
