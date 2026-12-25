//! The layout label at a chart's foot and the strip it opens, wired to the
//! window. When the strip opens and closes is `quantick_ui_model::layout_dialogs`'.

use super::layout_foot as foot;
use super::*;
use crate::scene_painter::premultiplied;
use quantick_control_handlers::layout::LayoutOwner as _;

/// Two docked charts each rest their label on their own foot.
#[test]
fn each_docked_chart_shows_its_label_at_its_own_foot() {
    let (h, _commands) = split_harness(200);
    let charts = [PaneSide::Flow, PaneSide::Time(0)].map(|side| {
        let chart = h.state().active_tab().pane(side).frame.chart_rect;
        let (chart, label) = (chart.expect("a chart"), foot(&h, side).rect);
        assert_eq!(label.left_bottom(), egui::pos2(chart.left, chart.bottom));
        assert!(label.right() <= chart.right, "{side:?}: {label:?}");
        chart
    });
    assert!(charts[1].right <= charts[0].left, "{charts:?}");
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
    assert_eq!(label.rect.bottom(), before.bottom, "above the time axis");
    assert_eq!(label.rect.left(), before.left, "at the info line's start");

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
    let beside = plot.expect("a chart").egui().center().x;
    click_at(&mut h, egui::pos2(beside, label.rect.center().y));
    assert_eq!(chart(&h).0, before.0 + 1, "the chart takes the armed click");
}

/// Each label is in its own plot's ink: under the light theme the order-flow
/// plot is still dark, and the window's ink cannot be read there.
#[test]
fn the_label_reads_on_the_dark_order_flow_plot_of_the_light_theme() {
    use quantick_appearance::{Builtin::Light, contrast::contrast_ratio};
    let (mut h, _commands) = split_harness(200);
    (h.state_mut().runtime.appearance.apply_builtin(Light, false)).expect("bundled");
    h.run_steps(3);
    for side in [PaneSide::Flow, PaneSide::Time(0)] {
        let label = foot(&h, side).rect;
        let ink = (h.output().shapes.iter()).find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if label.contains(text.pos) => Some(text.fallback_color),
            _ => None,
        });
        let ground = h.state().active_tab().pane(side).palette(&h.ctx).canvas();
        let [ink, ground] = [ink.expect("the label's text"), ground].map(premultiplied);
        let ratio = contrast_ratio(ink, ground);
        assert!(ratio >= 4.5, "{side:?}: {ratio}");
    }
}
