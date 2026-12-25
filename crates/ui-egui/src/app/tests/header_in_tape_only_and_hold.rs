use super::*;

/// Held by the market, the readback names the hold, the scene says why Tape
/// refuses, and both switches and both view keys leave the view and the hold
/// standing; a click on the rail is the hand's way through, ending the hold at
/// the default width. The refusals are `pane_header`'s
/// `a_market_hold_turns_the_tape_segment_and_refuses_both`.
#[test]
fn a_market_hold_refuses_the_header_until_the_rail_is_clicked() {
    let (mut h, _ends) = flow_harness();
    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = 0.6);
    hold_the_market(h.state_mut());
    assert!(market_held(h.state()));
    h.step();
    let read = quantick_control_handlers::orderflow::OrderflowEngine::bubbles(
        &**h.state().active_tab().tape(),
    );
    assert!(read.tape_fold_held_by_market && read.fold_market_closed);
    let open = quantick_control_wire::tape_fold::TapeFold::Open;
    assert_eq!(read.tape_fold, open, "the stored view stays beside");
    let id = format!(
        "pane.{}.header.side.tape",
        h.state().active_tab().flow_pane.id
    );
    let tape = scene_control(&observer_scene(h.state()), &id).clone();
    assert_eq!(tape["availability"]["reason"], "market_closed");
    for control in [TAPE, TRAIL] {
        click_flow(&mut h, control);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{control:?}");
        assert!(market_held(h.state()), "{control:?}");
    }
    for key in [egui::Key::T, egui::Key::R] {
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{key:?}");
        assert!(market_held(h.state()), "{key:?}");
    }
    let chart = (h.state().active_tab().flow_pane.frame.chart_rect.unwrap()).egui();
    click_at(&mut h, egui::pos2(chart.right() - 4.0, chart.center().y));
    let lane = &h.state().active_tab().tape().cached_config().live_lane;
    assert!(!lane.market_held(), "the rail click ends the hold");
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// Hiding the candles keeps their place through every door out and back: the
/// frame reads the live edge while the stored view waits, unclamped, both back
/// into history and forward into the projection margin. The control read of
/// it is `tab_pane_tests`' `a_tape_only_pane_reads_the_live_edge_while_the_stored_view_waits`.
#[test]
fn the_candles_keep_their_place_while_the_tape_shows_alone() {
    for pan in [400.0, -120.0] {
        let (mut h, _ends) = charted_harness();
        let pane = &mut h.state_mut().active_tab_mut().flow_pane;
        pane.core.model.viewport.pan_pixels(pan, pane.slots());
        h.step();
        let placed = candle_viewport(h.state());
        let total = h.state().active_tab().flow_pane.slots() as u64;
        assert!(
            !h.state()
                .active_tab()
                .flow_pane
                .model
                .viewport
                .follows_live()
        );

        chord(&mut h, egui::Key::T, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::TapeOnly);
        let flow = &h.state().active_tab().flow_pane;
        assert!(flow.shown_viewport().follows_live(), "the frame reads live");
        assert!(!flow.model.viewport.follows_live(), "the view waits");
        let end = flow.visible_slots().map(|(_, end)| end as u64);
        assert_eq!(end, Some(total), "pan {pan}: the live edge's slots");
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: hidden");
        chord(&mut h, egui::Key::T, VIEW_KEYS);
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: the key");
        click_flow(&mut h, TRAIL);
        click_flow(&mut h, TRAIL);
        assert_eq!(view_of(h.state()), LaneView::Beside);
        assert_eq!(candle_viewport(h.state()), placed, "pan {pan}: the switch");
    }
}

/// An indicator pane shares the candles' time axis, but with the candles hidden
/// a drag or a scroll there has no candles to move: they come back following
/// live, at their zoom. Beside, the same drag does move them.
#[test]
fn an_indicator_pane_gesture_in_tape_only_leaves_the_candles_following_live() {
    for tape_only in [false, true] {
        let (mut h, _ends) = charted_harness();
        add_pane_indicator(h.state_mut(), "CVD", vec![1.0; 200]);
        h.run_steps(2);
        let placed = candle_viewport(h.state());
        if tape_only {
            set_view(&mut h, LaneView::TapeOnly);
        }
        let body = pane_body(h.state(), 0);
        let start = egui::pos2(body.center().x, body.bottom() - 8.0);
        slow_drag(&mut h, start, start + egui::vec2(-120.0, 0.0));
        let follows = h
            .state()
            .active_tab()
            .flow_pane
            .model
            .viewport
            .follows_live();
        assert_eq!(follows, tape_only, "tape only {tape_only}: the drag");
        if tape_only {
            wheel(&mut h, start, 240.0);
            set_view(&mut h, LaneView::Beside);
            assert!(
                h.state()
                    .active_tab()
                    .flow_pane
                    .model
                    .viewport
                    .follows_live()
            );
            assert_eq!(candle_viewport(h.state()), placed, "back beside");
        }
    }
}

/// A chart pass can replace the reference the band observed earlier in the
/// frame; the header's window reads the one the same frame's chart left.
#[test]
fn the_window_projection_reads_the_same_frames_chart_reference() {
    let (mut h, _ends) = charted_harness();
    h.state_mut()
        .active_tab_mut()
        .flow_pane
        .frame
        .clear_hidden();
    h.step();
    let app = h.state_mut();
    let pane = &app.active_tab().flow_pane;
    let (scope, current) = (pane.id, pane.flow_header_state().expect("flow header"));
    assert!(
        current.window_reference_ms.is_some(),
        "restored after hiding"
    );
    let (model, _) = app.surfaces.pane_header.scoped(scope);
    assert_eq!(model.snapshot.as_ref().unwrap().flow, Some(current));
    let label = quantick_chart::flow_band::window_label(&current);
    assert_eq!(model.window_label, Some(label));
}
