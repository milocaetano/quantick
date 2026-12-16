use super::bare_canvas::app_with_history;
use super::*;
use quantick_control_handlers::layout::LayoutOwner as _;

/// Marina's ask: a level drawn on
/// one chart shows on every chart of its market, at the same moment in market
/// time — one version of the truth instead of two hand-drawn ones. Kept to
/// its chart, it paints there alone.
#[test]
fn a_shared_drawing_is_painted_on_the_other_pane_of_the_tab() {
    let (mut app, _commands) = app_with_history(200);
    let ctx = egui::Context::default();
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    // One frame builds the time pane, the next lets both panes draw and
    // cache the projection a foreign mark is re-expressed through.
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert!(
        app.active_tab().has_time_pane(),
        "the split is what this proof is about"
    );

    // Anchored on a real bar, so the anchor carries a real market time.
    let slot = 100;
    let anchored = {
        let pane = &app.active_tab().flow_pane;
        let time = pane.slot_open_time(slot).expect("a closed bar has a time");
        let price = pane
            .closed_bar(slot)
            .and_then(|bar| rust_decimal::prelude::ToPrimitive::to_f64(&bar.close))
            .expect("the bar has a close");
        quantick_drawings::ChartPoint::at_time(slot as f32 + 0.5, price, Some(time))
    };
    let pane = &mut app.active_tab_mut().flow_pane;
    assert!(pane.drawings.place_with(
        drawing_tool("horizontal-line"),
        &quantick_drawings::DrawingBand::Price,
        anchored,
        |tool| {
            quantick_drawings::NewDrawing::explicit(
                quantick_drawings::DrawingStyle::default(),
                tool.default_payload(),
            )
        },
    ));
    pane.drawings.selected_mut().expect("just placed").scope = DrawingScope::ThisChart;

    let own_pane_only = drawing_strokes(&run_frame(&mut app, &ctx));
    assert!(
        own_pane_only > 0,
        "the object paints on the chart it was drawn on"
    );

    let drawing = app.active_tab().flow_pane.drawings.items();
    assert!(drawing[0].shareable(), "an anchor on a real bar has a time");
    set_scope_on(&mut app, PaneSide::Flow, DrawingScope::AllCharts);

    let both_panes = drawing_strokes(&run_frame(&mut app, &ctx));
    assert!(
        both_panes > own_pane_only,
        "sharing must add strokes on the other pane: {own_pane_only} -> {both_panes}"
    );

    let others: Vec<PaneSide> = app.active_tab().panes().map(|(_, side)| side).collect();
    for side in others.into_iter().filter(|side| *side != PaneSide::Flow) {
        app.active_tab_mut()
            .pane_mut(side)
            .drawings
            .set_all_hidden(true);
    }
    let hidden = drawing_strokes(&run_frame(&mut app, &ctx));
    assert_eq!(
        hidden, own_pane_only,
        "a pane with its marks hidden paints none lent to it"
    );
}

#[test]
fn a_shared_mark_is_dragged_from_the_other_chart() {
    let ctx = egui::Context::default();
    let (mut app, _commands, on_the_time_pane) = split_with_a_shared_line(&ctx);
    let before = app.active_tab().flow_pane.drawings.items()[0].points[0];
    let time_drawings = |app: &QuantickApp| {
        app.active_tab()
            .pane(PaneSide::Time(0))
            .drawings
            .undo_depth()
    };
    let undo_before = time_drawings(&app);
    let time_edge = |app: &QuantickApp| {
        let pane = app.active_tab().time_pane().expect("the split built it");
        pane.model.viewport.right_edge_bar(pane.slots())
    };
    let edge_before = time_edge(&app);

    // Straight up: a horizontal line has one anchor and price is the
    // coordinate both panes read the same way.
    drag_chart(
        &mut app,
        &ctx,
        on_the_time_pane,
        on_the_time_pane - egui::vec2(0.0, 60.0),
    );
    run_frame(&mut app, &ctx);

    assert_eq!(
        app.active_tab().pane(PaneSide::Time(0)).drawings.selected(),
        Some(0),
        "pressing the mark takes the chart's own copy"
    );
    assert_eq!(app.active_tab().drawing_side(), PaneSide::Time(0));
    let after = app.active_tab().flow_pane.drawings.items()[0].points[0];
    assert!(
        after.price > before.price,
        "dragging the other chart's copy up moves the object up: {} -> {}",
        before.price,
        after.price
    );
    assert_eq!(
        time_drawings(&app),
        undo_before + 1,
        "the whole drag is one undo entry on the chart it was made on"
    );
    assert_eq!(
        time_edge(&app),
        edge_before,
        "the gesture belongs to the mark, so the chart behind it holds still"
    );
}

#[test]
fn a_source_reset_keeps_the_marks_and_re_anchors_them_by_market_time() {
    let (mut app, evt_tx, _cmd_rx, _book_tx) = test_app();
    let ctx = egui::Context::default();
    app.active_tab_mut()
        .flow_pane
        .spec
        .retain(crate::state::BarSpec::Tick(1));
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    run_frame(&mut app, &ctx);
    // One bar per trade, so the anchor placed on bar 3 is the trade at
    // that instant — and the rewind below refills with half as many bars
    // per trade, moving where that instant lives.
    let trades: Vec<_> = (1..=8).map(trade).collect();
    let anchor_time = trades[3].timestamp_ms;
    evt_tx.try_send(FeedEvent::Backfilled(trades)).unwrap();
    app.drain_tabs();
    app.active_tab_mut().flow_pane.drawings.place(
        drawing_tool("horizontal-line"),
        ChartPoint::at_time(3.5, 100.0, Some(anchor_time)),
    );

    // A rewind: the source throws the timeline away and refills it.
    evt_tx.try_send(FeedEvent::Reset).unwrap();
    app.drain_tabs();
    assert_eq!(
        app.active_tab().flow_pane.drawings.items().len(),
        1,
        "a rebuilt timeline never deletes what the trader drew"
    );
    evt_tx
        .try_send(FeedEvent::Backfilled((1..=8).map(trade).collect()))
        .unwrap();
    app.drain_tabs();

    let point = app.active_tab().flow_pane.drawings.items()[0].points[0];
    assert_eq!(
        point.time_ms,
        Some(anchor_time),
        "the instant it was placed at is what survives"
    );
    assert_eq!(
        app.active_tab().flow_pane.slot_at_time(anchor_time),
        Some(slot_of(point.bar)),
        "and the bar it sits on is that instant, re-asked of the new series"
    );
    assert!(
        !app.active_tab().flow_pane.drawings.items()[0].off_series,
        "the refilled series does reach the anchor, so nothing is faded"
    );

    run_frame(&mut app, &ctx);
    let texts = painted_text(&run_frame(&mut app, &ctx));
    assert!(
        !texts.iter().any(|text| text.contains("Drawings cleared")),
        "there is no loss left to announce; painted: {texts:?}"
    );
}

/// A twin pane is never left behind for holding a selection.
///
/// Two tabs on one market show one set of drawings on the same pane
/// address. A twin the sync skips keeps a copy that is one object short,
/// and its own next edit writes that copy back over the key — taking the
/// level drawn on the other chart with it, off the screen and out of the
/// file, with nothing said. So the twin is refreshed like any other and
/// its selection is carried across by id.
#[test]
fn a_selection_on_a_twin_does_not_cost_the_other_chart_its_drawing() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame(&mut app, &ctx);
    let home = app.runtime.tabs.active_id();
    place_level(&mut app, PaneSide::Flow, 100.0);
    run_frame(&mut app, &ctx);

    let workspace = app.runtime.workspace.files.book().tab_row(home).0;
    let key = app
        .active_tab()
        .flow_pane
        .layout
        .drawings_key
        .clone()
        .unwrap();
    // A second tab on the same market, workspace and named layout: one key, two panes.
    app.arrangement_adapter()
        .open_tab("binance".to_owned(), "TESTUSDT".to_owned(), None);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    let twin = app.runtime.tabs.active_id();
    quantick_control_handlers::workspace_book::set_tab_workspace(
        &mut app.workspace_calls(),
        twin,
        &workspace,
    )
    .unwrap();
    app.layout_adapter()
        .switch_pane_layout(twin, PaneSide::Flow, key.scope.unwrap().layout)
        .unwrap();
    run_frame(&mut app, &ctx);
    assert_eq!(app.active_tab().flow_pane.layout.drawings_key, Some(key));
    assert_ne!(twin, home, "a second tab opened");
    assert_eq!(
        drawings_on(&app, PaneSide::Flow),
        vec![100.0],
        "the market's level came with the market"
    );

    // The trader selects it here.
    app.active_tab_mut().flow_pane.drawings.select(Some(0));
    let held = app.active_tab().flow_pane.drawings.items()[0].id;

    // And draws a second level on the other tab.
    app.arrangement_adapter().cycle_tab(-1);
    assert_eq!(app.runtime.tabs.active_id(), home);
    place_level(&mut app, PaneSide::Flow, 200.0);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);

    // The twin took the new level and kept pointing at the same object.
    app.arrangement_adapter().cycle_tab(1);
    assert_eq!(app.runtime.tabs.active_id(), twin);
    assert_eq!(
        drawings_on(&app, PaneSide::Flow),
        vec![100.0, 200.0],
        "the twin was refreshed rather than left one object short"
    );
    let selected = app
        .active_tab()
        .flow_pane
        .drawings
        .selected()
        .expect("the twin kept its selection across the refresh");
    assert_eq!(
        app.active_tab().flow_pane.drawings.items()[selected].id,
        held,
        "and it points at the object the trader picked, not at whatever              now sits at that index"
    );

    // The twin's own next edit must not write a stale set over the key.
    // It moves the object it holds — the second tab was opened on a
    // market whose bars it has not been served, so a new mark has nothing
    // to anchor on, and a move is what a trader does to a selection
    // anyway.
    app.active_tab_mut().flow_pane.drawings.begin_gesture();
    app.active_tab_mut()
        .flow_pane
        .drawings
        .translate_selected(0.0, 5.0);
    app.active_tab_mut().flow_pane.drawings.commit_gesture();
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    assert_eq!(
        drawings_on(&app, PaneSide::Flow).len(),
        2,
        "the twin still holds both levels after an edit of its own"
    );
    app.arrangement_adapter().cycle_tab(-1);
    assert_eq!(app.runtime.tabs.active_id(), home);
    let here = drawings_on(&app, PaneSide::Flow);
    assert!(
        here.contains(&200.0),
        "the level drawn on this chart was not written away by the twin: {here:?}"
    );
    assert_eq!(
        here.len(),
        2,
        "and both levels of the market are still on it: {here:?}"
    );
}

/// A context chart cut to other bars is another role: its level waits under
/// the bars it was drawn at and is back when the chart returns to them.
#[test]
fn a_context_chart_recut_to_other_bars_puts_its_level_away_until_it_returns() {
    let (mut h, _commands) = split_harness(200);
    place_level(h.state_mut(), PaneSide::Time(0), 100.0);
    place_level(h.state_mut(), PaneSide::Flow, 50.0);
    set_scope_on(h.state_mut(), PaneSide::Time(0), DrawingScope::ThisChart);
    set_scope_on(h.state_mut(), PaneSide::Flow, DrawingScope::ThisChart);
    h.step();
    let drawn_at = *(h.state().active_tab().pane(PaneSide::Time(0)).series)
        .state
        .spec();

    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0))).set_spec(BarSpec::Tick(77));
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();
    assert!(
        drawings_on(h.state(), PaneSide::Time(0)).is_empty(),
        "other bars, other set"
    );
    assert_eq!(
        drawings_on(h.state(), PaneSide::Flow),
        vec![50.0],
        "the flow chart is untouched"
    );

    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0))).set_spec(drawn_at);
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();
    assert_eq!(drawings_on(h.state(), PaneSide::Time(0)), vec![100.0]);
}

/// An edit on one chart does not cost another chart its history: the flow
/// chart adds a level every chart shows, and Ctrl+Z on the context chart still
/// undoes what was done there.
#[test]
fn an_edit_on_the_flow_chart_leaves_the_context_charts_undo() {
    let (mut h, _commands) = split_harness(200);
    place_level(h.state_mut(), PaneSide::Time(0), 100.0);
    set_scope_on(h.state_mut(), PaneSide::Time(0), DrawingScope::AllCharts);
    set_scope_on(h.state_mut(), PaneSide::Time(0), DrawingScope::ThisChart);
    h.step();
    place_level(h.state_mut(), PaneSide::Flow, 50.0);
    set_scope_on(h.state_mut(), PaneSide::Flow, DrawingScope::AllCharts);
    h.step();
    assert_eq!(drawings_on(h.state(), PaneSide::Time(0)), vec![50.0, 100.0]);

    h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
    let undo = key_press_with(egui::Key::Z, egui::Modifiers::COMMAND);
    frame_with_modifiers(&mut h, vec![undo], egui::Modifiers::COMMAND);
    h.step();
    let scopes: Vec<_> = ((h.state().active_tab().pane(PaneSide::Time(0)).drawings)
        .items()
        .iter())
    .map(|drawing| drawing.scope)
    .collect();
    assert_eq!(
        scopes,
        [DrawingScope::AllCharts; 2],
        "the scope change made on the context chart is undone there"
    );
    assert_eq!(drawings_on(h.state(), PaneSide::Flow), vec![50.0, 100.0]);
}

/// A strategy armed on a mark kept to its chart still names that mark after
/// another chart of the market adds a level for all timeframes.
#[test]
fn a_strategy_on_a_chart_only_mark_keeps_naming_it_when_another_chart_draws() {
    let (mut h, _commands) = split_harness(200);
    let drawing = armed_rectangle(h.state_mut(), PaneSide::Time(0));
    h.step();
    place_level(h.state_mut(), PaneSide::Flow, 50.0);
    set_scope_on(h.state_mut(), PaneSide::Flow, DrawingScope::AllCharts);
    h.step();
    h.step();

    let pane = h.state().active_tab().pane(PaneSide::Time(0));
    let index = pane
        .drawings
        .index_of(drawing)
        .expect("the region kept its id");
    assert_eq!(pane.drawings.items()[index].tool.id(), "rectangle");
    assert_eq!(pane.drawings.items().len(), 2, "and the level arrived");
    assert!(
        !(h.state()
            .active_tab()
            .anchors_on(PaneSide::Time(0))
            .expect("the pane has held a strategy"))
        .is_empty(),
        "the instance is alive"
    );
}

/// Every chart of a market holds its all-timeframes marks itself, so none
/// mirrors another's: a shared mark paints once on each.
#[test]
fn two_context_charts_on_one_bar_rule_mirror_a_shared_mark_once() {
    let (mut h, _commands) = split_harness(200);
    (h.state_mut().active_tab_mut()).set_layout(CanvasLayout::TimeTimeAndFlow);
    h.step();
    h.step();
    let bars = *(h.state().active_tab().pane(PaneSide::Time(0)).series)
        .state
        .spec();
    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(1))).set_spec(bars);
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();

    let (flow, top, bottom) = (0, 1, 2);
    let owners = |viewer| (h.state().active_tab().mirror_owners(viewer)).collect::<Vec<_>>();
    assert!(
        owners(flow).is_empty(),
        "the flow chart holds the shared set"
    );
    assert!(owners(top).is_empty(), "and so does each context chart");
    assert!(owners(bottom).is_empty());
}

/// A pane with its marks hidden shows no other pane's marks, so it takes
/// none either: paint and pick ask the same gate.
#[test]
fn a_pane_with_hidden_marks_neither_paints_nor_takes_anothers() {
    let (mut h, _commands) = split_harness(200);
    let time = PaneSide::Time(0);
    assert!(h.state().active_tab().shared_viewer(time.index()).is_some());
    (h.state_mut().active_tab_mut().pane_mut(time).drawings).set_all_hidden(true);
    assert!(h.state().active_tab().shared_viewer(time.index()).is_none());
}

fn armed_rectangle(app: &mut QuantickApp, side: PaneSide) -> quantick_drawings::DrawingId {
    let rectangle = drawing_tool("rectangle");
    let pane = app.active_tab_mut().pane_mut(side);
    pane.drawings.place(rectangle, ChartPoint::at(0.0, 100.0));
    pane.drawings.place(rectangle, ChartPoint::at(30.0, 110.0));
    let drawing = pane.drawings.items().last().unwrap().id;
    let mut form =
        quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Buy);
    form.window = 3;
    form.min_range = "0".to_owned();
    app.runtime
        .tabs
        .runtime_mut(app.runtime.tabs.active_index())
        .arm_strategy_instance(
            &mut *app.audio.alerts,
            side,
            drawing,
            &form,
            "BF".to_owned(),
        )
        .unwrap();
    drawing
}

/// A chart held on its key by a live strategy is refreshed under that key when
/// its twin edits it, never moved to the key of the bars it now shows.
#[test]
fn a_twin_edit_does_not_move_a_chart_held_by_a_strategy() {
    let (mut h, _commands) = split_harness(200);
    (h.state_mut().active_tab_mut()).set_layout(CanvasLayout::TimeTimeAndFlow);
    h.step();
    h.step();
    let bars = *(h.state().active_tab().pane(PaneSide::Time(0)).series)
        .state
        .spec();
    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(1))).set_spec(bars);
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();
    let drawing = armed_rectangle(h.state_mut(), PaneSide::Time(0));
    h.step();
    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0))).set_spec(BarSpec::Tick(77));
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();

    place_level(h.state_mut(), PaneSide::Time(1), 300.0);
    h.step();
    h.step();

    let pane = h.state().active_tab().pane(PaneSide::Time(0));
    assert!(
        pane.drawings.index_of(drawing).is_some(),
        "the region stayed"
    );
    assert_eq!(
        (h.state()
            .active_tab()
            .anchors_on(PaneSide::Time(0))
            .expect("the pane has held a strategy"))
        .watching(),
        1,
        "the instance is alive"
    );
    assert_eq!(
        pane.drawings.items().len(),
        2,
        "and the twin's level came over"
    );
}

/// Once the strategy has stopped, the chart follows its bars again.
#[test]
fn a_chart_whose_strategy_stopped_follows_its_bars() {
    let (mut h, _commands) = split_harness(200);
    let drawing = armed_rectangle(h.state_mut(), PaneSide::Time(0));
    h.step();
    let _ = ((h.state_mut().active_tab_mut())
        .strategies_on(PaneSide::Time(0))
        .anchors)
        .disarm_all(quantick_strategy::DisarmReason::TimelineReset);
    (h.state_mut().active_tab_mut().pane_mut(PaneSide::Time(0))).set_spec(BarSpec::Tick(77));
    h.state_mut().active_tab_mut().apply_spec_changes();
    h.step();
    let pane = h.state().active_tab().pane(PaneSide::Time(0));
    assert!(
        pane.drawings.index_of(drawing).is_none(),
        "put away under its bars"
    );
}

/// A layout switch leaves drawings in their original market/workspace/layout
/// scope, and returning restores that scope's complete drawing set.
#[test]
fn drawings_stay_with_their_named_layout_when_the_layout_changes() {
    let (mut h, _commands) = split_harness(200);
    place_level(h.state_mut(), PaneSide::Time(0), 100.0);
    let id = (h.state().active_tab().pane(PaneSide::Time(0)).drawings).items()[0].id;
    assert_eq!(drawings_on(h.state(), PaneSide::Time(0)), vec![100.0]);
    assert!(
        drawings_on(h.state(), PaneSide::Flow).is_empty(),
        "not on the flow pane"
    );
    h.step();

    let first = h.state().runtime.layout_state().layouts().active_id();
    let second = (h.state_mut().layout_adapter().create_layout(None)).expect("a second layout");
    assert!(drawings_on(h.state(), PaneSide::Time(0)).is_empty());
    place_level(h.state_mut(), PaneSide::Time(0), 200.0);
    h.step();

    (h.state_mut().layout_adapter().switch_layout(first)).expect("back");
    assert_eq!(
        drawings_on(h.state(), PaneSide::Time(0)),
        vec![100.0],
        "the original layout keeps only the level drawn there"
    );
    assert_eq!(
        (h.state().active_tab().pane(PaneSide::Time(0)).drawings).items()[0].id,
        id,
        "the level came back under its own id, so whatever named it still does"
    );
    (h.state_mut().layout_adapter().switch_layout(second)).expect("forth");
    assert_eq!(drawings_on(h.state(), PaneSide::Time(0)), vec![200.0]);
    let key = (h.state().active_tab().pane(PaneSide::Time(0)).layout)
        .drawings_key
        .clone()
        .expect("the pane holds a key");
    assert_eq!(
        (h.state().runtime.workspace.files.layouts().market())
            .settings()
            .drawings(&key)
            .len(),
        1,
        "the store holds each layout's level under its own scope"
    );
}

/// A drawing belongs to the market it was drawn on: when the tab moves to
/// another symbol the level is put away, and it is back — on its bar —
/// when the tab returns. The other market starts clean.
#[test]
fn drawings_follow_the_market_the_tab_shows() {
    let (mut h, _commands) = split_harness(200);
    place_level(h.state_mut(), PaneSide::Flow, 100.0);
    h.step();

    h.state_mut().active_tab_mut().core.symbol = "ETHUSDT".to_owned();
    h.step();
    assert_eq!(
        h.state().active_tab().core.active.1,
        "ETHUSDT",
        "the tab switched market"
    );
    assert!(
        drawings_on(h.state(), PaneSide::Flow).is_empty(),
        "a level on TESTUSDT is not a level on ETHUSDT"
    );
    h.step();

    h.state_mut().active_tab_mut().core.symbol = "TESTUSDT".to_owned();
    h.step();
    assert_eq!(
        drawings_on(h.state(), PaneSide::Flow),
        vec![100.0],
        "back on TESTUSDT, its own level is back"
    );
    assert!(
        !h.state().active_tab().flow_pane.drawings.items()[0].foreign_market,
        "and it is at home, not marked as another market's"
    );
}

/// Moving a context chart moves its drawings' key and its slot
/// bookkeeping with it, so the charts do not swap sets on the next
/// switch and the layout keeps addressing the right pane.
#[test]
fn moving_a_context_chart_moves_its_drawings_and_slots_with_it() {
    let ctx = egui::Context::default();
    let (mut app, _commands) = app_with_history(200);
    run_frame(&mut app, &ctx);
    app.active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    run_frame(&mut app, &ctx);
    run_frame(&mut app, &ctx);
    // Other bars, so the two charts hold two sets of drawings.
    app.active_tab_mut()
        .pane_mut(PaneSide::Time(1))
        .set_spec(BarSpec::Tick(77));
    app.active_tab_mut().apply_spec_changes();
    run_frame(&mut app, &ctx);
    app.apply_toolbar_action(ToolbarAction::AddNative("native.ema"));
    settle_indicators(&mut app);
    place_level(&mut app, PaneSide::Time(0), 100.0);
    set_scope_on(&mut app, PaneSide::Time(0), DrawingScope::ThisChart);
    run_frame(&mut app, &ctx);
    let top_id = app.active_tab().pane(PaneSide::Time(0)).id;

    let tab_id = app.runtime.tabs.active_id();
    assert!(
        app.layout_adapter().move_context_pane(tab_id, 1, 2),
        "the top chart moved down"
    );
    assert_eq!(app.active_tab().pane(PaneSide::Time(1)).id, top_id);
    assert_eq!(
        app.active_tab()
            .pane(PaneSide::Time(1))
            .layout
            .drawings_key
            .as_ref()
            .map(|key| key.role.clone()),
        Some(quantick_workspace::market_settings::PaneRole::Context {
            bars: app
                .active_tab()
                .pane(PaneSide::Time(1))
                .series
                .state
                .spec()
                .to_config_string(),
        }),
        "its drawing key names its role, wherever it stands"
    );
    assert_eq!(drawings_on(&app, PaneSide::Time(1)), vec![100.0]);
    assert!(
        app.runtime
            .indicators
            .registry
            .slot_kinds()
            .iter()
            .filter(|(owner, _)| owner.tab == tab_id && owner.side == PaneSide::Time(1))
            .count()
            == 1,
        "and its indicator registration followed it"
    );

    // A switch away and back finds the level on the same chart.
    let first = app.runtime.layout_state().layouts().active_id();
    let second = app.layout_adapter().create_layout(None).expect("second");
    assert_eq!(app.runtime.layout_state().layouts().active_id(), second);
    app.layout_adapter().switch_layout(first).expect("back");
    assert_eq!(drawings_on(&app, PaneSide::Time(1)), vec![100.0]);
    assert!(drawings_on(&app, PaneSide::Time(0)).is_empty());
}

/// Every chart of the market holds a mark shown on all timeframes itself: it is
/// selected where it is pressed, and deleted there it leaves every chart.
#[test]
fn a_shared_mark_is_selected_and_deleted_from_the_other_chart() {
    let ctx = egui::Context::default();
    let (mut app, _commands, on_the_time_pane) = split_with_a_shared_line(&ctx);

    click_chart(&mut app, &ctx, on_the_time_pane);

    let time_pane = app.active_tab().pane(PaneSide::Time(0));
    assert_eq!(
        time_pane.drawings.selected(),
        Some(0),
        "pressing the mark takes the chart's own copy"
    );
    assert_eq!(app.active_tab().drawing_side(), PaneSide::Time(0));

    run_frame_with_events(&mut app, &ctx, vec![key_press(egui::Key::Delete)]);
    run_frame(&mut app, &ctx);
    assert!(
        app.active_tab().flow_pane.drawings.items().is_empty(),
        "Delete on the chart the mark was seen on deletes the mark everywhere"
    );
}
