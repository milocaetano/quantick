//! The layout button in a chart's time row and the strip it opens, wired to the
//! window. When the strip opens and closes is `quantick_ui_model::layout_dialogs`'.

use super::layout_foot as foot;
use super::*;
use quantick_control_handlers::layout::LayoutOwner as _;

/// Two docked charts each show their button in their own time row, off their plot, and
/// the row's words start after it.
#[test]
fn each_docked_chart_shows_its_button_in_its_own_time_row() {
    let (h, _commands) = split_harness(200);
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        let frame = &h.state().active_tab().pane(side).frame;
        let area = frame.area.expect("drawn").egui();
        let row = frame.time_strip.expect("a time row").egui();
        let button = foot(&h, side).rect;
        let row = row.with_max_y(area.bottom());
        assert!(row.contains_rect(button), "{side:?}: {button:?} in {row:?}");
        // On whole device pixels, so half a point off at most.
        let inset = button.left() - area.left();
        assert!((inset - 5.0).abs() <= 0.5, "{side:?}: {inset}");
        assert_eq!(area.left() + frame.button_px, button.right() + 4.0);
        let words = h
            .output()
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.visual_bounding_rect()),
                _ => None,
            });
        let crossed = words.filter(|at| row.intersects(*at) && button.intersects(*at));
        assert!(
            crossed.clone().all(|at| button.contains_rect(at)),
            "{side:?}"
        );
        assert_eq!(crossed.count(), 2, "its icon and its name, {side:?}");
    }
}

/// The mark stands beside the button only while the footprint leaves data out, and the
/// read says the same words; the routine line is read and never painted.
#[test]
fn the_warning_mark_follows_what_the_footprint_leaves_out() {
    let (mut h, _commands) = split_harness(200);
    let mark = |h: &AppHarness| {
        let icon = egui_phosphor::regular::WARNING;
        let shapes = h.output().shapes.iter();
        let mut words = shapes.filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == icon => Some(text.pos),
            _ => None,
        });
        words.next()
    };
    (h.state_mut()
        .active_tab_mut()
        .flow_pane
        .presentation
        .footprint)
        .visible = true;
    h.run_steps(2);
    let words = |h: &AppHarness| {
        let footprint = &h.state().active_tab().flow_pane.presentation.footprint;
        footprint.lod.words.clone().expect("the layer drew")
    };
    assert!(words(&h).legend.starts_with("footprint · "));
    assert_eq!((words(&h).warning, mark(&h)), (None, None));

    // The cluster at a width that cannot write its three columns draws another style.
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    let config = quantick_stores::footprint_config::FootprintConfig {
        style: quantick_stores::footprint_config::FootprintStyle::Cluster,
        ..Default::default()
    };
    pane.presentation.footprint.config.set_own(Some(config));
    pane.model.viewport.set_px_per_bar(40.0);
    h.run_steps(3);
    let warning = words(&h).warning.expect("a swapped style");
    assert!(warning.contains("cluster → bidask"), "{warning}");
    let (at, button) = (mark(&h).expect("lit"), foot(&h, PaneSide::Flow).rect);
    assert!(at.x > button.right() && button.y_range().contains(at.y));

    (h.state_mut()
        .active_tab_mut()
        .flow_pane
        .presentation
        .footprint)
        .visible = false;
    h.run_steps(2);
    assert_eq!(mark(&h), None, "off with its layer");
}

/// The strip opens over the chart, whose rectangle never changes, from the
/// label and from its shortcut, and Escape closes it.
#[test]
fn the_strip_opens_over_the_chart_and_escape_closes_it() {
    let (mut h, _commands) = split_harness(200);
    let side = h.state().active_tab().focused_side();
    let chart = |h: &AppHarness| h.state().active_tab().pane(side).frame.chart_rect;
    let label = foot(&h, side);
    let before = chart(&h).expect("a chart");
    assert!(!label.selected);
    assert!(label.rect.top() > before.bottom, "under the plot");

    for by_key in [false, true] {
        if by_key {
            let keys = vec![key_press_with(egui::Key::Num0, egui::Modifiers::ALT)];
            step_with_modifiers(&mut h, [keys], egui::Modifiers::ALT);
        } else {
            click_at(&mut h, label.rect.center());
        }
        h.run_steps(2);
        let open = foot(&h, side);
        assert!(open.selected, "by key {by_key}");
        assert!(open.rect.width() > label.rect.width(), "by key {by_key}");
        assert_eq!(chart(&h), Some(before), "by key {by_key}");
        step_with(&mut h, [vec![key_press(egui::Key::Escape)], vec![]]);
        assert!(!foot(&h, side).selected, "by key {by_key}");
        assert_eq!(foot(&h, side).rect, label.rect, "by key {by_key}");
    }
    for selected in [true, false] {
        click_at(&mut h, label.rect.center());
        h.run_steps(30);
        assert_eq!(
            foot(&h, side).selected,
            selected,
            "a second click closes it"
        );
    }
}

/// A pick on the open strip switches the pane, renames its label and closes the
/// strip. No click on the label or the strip reaches the chart under it, though
/// a ticket is armed and the hand quick; one beside the label rests its order.
#[test]
fn a_pick_switches_the_pane_and_leaves_the_chart_no_click() {
    let (mut h, _commands) = split_harness(200);
    let side = h.state().active_tab().focused_side();
    let first = foot(&h, side).label;
    (h.state_mut().layout_adapter().create_layout(Some("levels"))).expect("a second layout");
    // It marks the paper venue and teaches it a cent tick: a buy at the foot can rest.
    let mut live = trade(201);
    live.price = Decimal::new(10005, 2);
    (h.state_mut().active_tab_mut()).ingest_live_trade_at(&live, live.timestamp_ms);
    h.run_steps(2);
    let label = foot(&h, side);
    assert_eq!(label.label, "levels", "the label follows the switch");
    let limit = quantick_trading::EntryKind::Limit;
    (h.state_mut().active_tab_mut().paper).arm_for_tests(quantick_engine::Side::Buy, limit);
    let chart = |h: &AppHarness| {
        let tab = h.state().active_tab();
        let (pane, orders) = (tab.pane(side), tab.paper.working_orders().len());
        let view = pane.model.viewport.gesture_fingerprint();
        (orders, view, pane.price_view.is_auto())
    };
    let before = chart(&h);

    click_at(&mut h, label.rect.center());
    h.run_steps(30);
    let strip = foot(&h, side);
    assert!(strip.selected, "open under the pointer");
    let tab = strip.rect.left_center() + egui::vec2(16.0, 0.0);
    for click in ["the pick", "the next", "one more"] {
        click_at(&mut h, tab);
        assert!(foot(&h, side).selected, "{click}");
        assert_eq!(chart(&h), before, "{click}");
        h.run_steps(18);
    }
    h.run_steps(30);
    let after = foot(&h, side);
    assert_eq!((after.label, after.selected), (first, false));

    let plot = h.state().active_tab().pane(side).frame.chart_rect;
    let above = plot.expect("a chart").egui().bottom() - 10.0;
    click_at(&mut h, egui::pos2(label.rect.center().x, above));
    assert_eq!(chart(&h).0, before.0 + 1, "the chart takes the armed click");
}

/// A drag begun on the button zooms no time axis, one begun beside it does.
#[test]
fn a_drag_on_the_button_leaves_the_time_axis_alone() {
    let (mut h, _commands) = split_harness(200);
    let side = h.state().active_tab().focused_side();
    let view = |h: &AppHarness| {
        let pane = h.state().active_tab().pane(side);
        pane.model.viewport.gesture_fingerprint()
    };
    let button = foot(&h, side).rect.center();
    let before = view(&h);
    drag_on(&mut h, button, button + egui::vec2(60.0, 0.0));
    assert_eq!(view(&h), before);
    let beside = button + egui::vec2(120.0, 0.0);
    drag_on(&mut h, beside, beside + egui::vec2(60.0, 0.0));
    assert_ne!(view(&h), before);
}
