use super::*;

/// Each pane's header drives its own pane, wherever focus sits: the row above
/// the charts names no bars and leaves one `ƒx` to each pane; a lower time
/// pane's menu changes that pane alone; a glyph switches its own pane's layer;
/// a right click on the flow pane's L2 glyph focuses the chart its settings edit.
#[test]
fn each_pane_header_drives_its_own_pane_and_leaves_focus_alone() {
    let (mut h, _ends) = flow_harness();
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::TimeTimeAndFlow);
    h.run_steps(2);
    let texts = painted_text(&frame(&mut h));
    let fx = |words| texts.iter().filter(|text| *text == words).count();
    let per_pane = (fx("ƒxIndicators"), fx("ƒx"));
    assert_eq!(
        per_pane,
        (2, 1),
        "one ƒx per pane, the flow's bare, in {texts:?}"
    );
    assert!(!texts.iter().any(|text| text == "bars"), "{texts:?}");

    let sides = [PaneSide::Time(0), PaneSide::Time(1), PaneSide::Flow];
    for (side, focus) in [
        (PaneSide::Time(1), PaneSide::Flow),
        (PaneSide::Flow, PaneSide::Time(0)),
    ] {
        h.state_mut().active_tab_mut().focus = focus;
        h.step();
        let tab = h.state().active_tab();
        let before = sides.map(|other| {
            let pane = tab.pane(other);
            (
                *pane.series.state.spec(),
                pane.spec.selected_id().to_owned(),
            )
        });
        let menu = bars_of(&h, side).center();
        click_at(&mut h, menu);
        let open = frame(&mut h);
        let tab = h.state().active_tab();
        let opened = sides.map(|other| {
            egui::Popup::is_id_open(&h.ctx, crate::pane_header::menu_id(tab.pane(other).id))
        });
        assert_eq!(
            opened,
            sides.map(|other| other == side),
            "{side:?}'s menu alone"
        );
        assert_eq!(tab.focus, focus, "{side:?}: opening keeps focus");
        let row =
            painted_text_center(&open, "volume").expect("the menu offers the registered kinds");
        click(&mut h, row);
        h.step();
        let tab = h.state().active_tab();
        for (other, (spec, selected)) in sides.into_iter().zip(&before) {
            let pane = tab.pane(other);
            if other == side {
                assert_eq!(pane.spec.selected_id(), "volume", "{side:?}");
                assert_eq!(pane.series.state.spec().id(), "volume", "{side:?} rebuilt");
            } else {
                assert_eq!(pane.series.state.spec(), spec, "{side:?} left {other:?}");
                assert_eq!(pane.spec.selected_id(), selected, "{side:?} left {other:?}");
            }
        }
        assert_eq!(tab.focus, focus, "{side:?}: focus stayed");
    }
    h.state_mut().active_tab_mut().focus = PaneSide::Flow;
    h.step();

    let style = h.state().runtime.style;
    let footprint = |app: &QuantickApp, side| {
        (app.active_tab().pane(side)).layer_switched_on(ChartLayer::Footprint, &style)
    };
    let (time, flow) = (
        footprint(h.state(), PaneSide::Time(0)),
        footprint(h.state(), PaneSide::Flow),
    );
    let glyph = control_rect(h.state(), PaneSide::Time(0), layer(LayerToggle::Footprint))
        .expect("the time pane's own footprint");
    click(&mut h, glyph.center());
    assert_ne!(footprint(h.state(), PaneSide::Time(0)), time);
    assert_eq!(footprint(h.state(), PaneSide::Flow), flow);
    let bubbles = on(h.state(), ChartLayer::Bubbles);
    click_flow(&mut h, layer(LayerToggle::Bubbles));
    assert_ne!(on(h.state(), ChartLayer::Bubbles), bubbles);
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow, "focus stayed");

    h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
    h.step();
    let at = flow_control(h.state(), layer(LayerToggle::Heatmap)).center();
    secondary_click(&mut h, at);
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow);

    // The trail's footprint glyph: a click switches the flow pane's footprint,
    // and a right click focuses the chart its settings edit.
    let shown = on(h.state(), ChartLayer::Footprint);
    click_flow(&mut h, layer(LayerToggle::Footprint));
    assert_ne!(on(h.state(), ChartLayer::Footprint), shown, "its click");
    h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
    h.step();
    let at = flow_control(h.state(), layer(LayerToggle::Footprint)).center();
    secondary_click(&mut h, at);
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow);
}

/// A press on the header is the header's: an armed drawing tool places no anchor
/// under a glyph and a right drag starts no ruler; a dragged bubbles glyph sizes
/// its own side alone and switches nothing; the wheel over the header reaches
/// nothing. The same drag and wheel on the bare chart pan and zoom it.
#[test]
fn a_press_on_the_header_stays_in_the_header() {
    let (mut h, _ends) = charted_harness();
    let bubbles = flow_control(h.state(), layer(LayerToggle::Bubbles)).center();
    let before = on(h.state(), ChartLayer::Bubbles);
    arm_drawing_from_toolbox(&mut h, "horizontal-line");
    click(&mut h, bubbles);
    assert_ne!(
        on(h.state(), ChartLayer::Bubbles),
        before,
        "the glyph answered"
    );
    assert!(
        (h.state().active_tab().flow_pane.drawings.items()).is_empty(),
        "no anchor landed under the glyph"
    );
    h.state_mut()
        .surfaces
        .toolrail
        .arm(crate::toolrail::Tool::Pointer);
    let to = bubbles + egui::vec2(-60.0, 60.0);
    let frames = [
        vec![
            egui::Event::PointerMoved(bubbles),
            secondary_button(bubbles, true),
        ],
        vec![egui::Event::PointerMoved(to)],
        vec![egui::Event::PointerMoved(to), secondary_button(to, false)],
    ];
    step_with(&mut h, frames);
    let ruler = h.state().chrome_reads().quick_range_actions();
    assert!(ruler.is_none(), "no ruler under the glyph");
    assert_eq!(h.state().active_tab().focus, PaneSide::Flow);

    h.state_mut()
        .active_tab_mut()
        .tape_mut()
        .edit_config(|config| config.show_aggressions = true);
    h.step();
    let size = |app: &QuantickApp, target: BubbleScaleTarget| {
        app.active_tab().tape().bubble_display_scale(target.into())
    };
    let placed = candle_viewport(h.state());
    let shown = on(h.state(), ChartLayer::Bubbles);
    let candle = flow_control(h.state(), layer(LayerToggle::Bubbles)).center();
    slow_drag(&mut h, candle, candle - egui::vec2(30.0, 40.0));
    assert!((size(h.state(), BubbleScaleTarget::Candle) - 2.0).abs() < 0.01);
    assert_eq!(size(h.state(), BubbleScaleTarget::Tape), 1.0);
    assert_eq!(
        on(h.state(), ChartLayer::Bubbles),
        shown,
        "a drag is no click"
    );
    // The sample beside the glyph: its own drag, and a double click back to 1x.
    // Out of the drag's click sequence, so the double click below is one.
    h.run_steps(30);
    let dot = flow_control(h.state(), HeaderControl::Sample(BubbleSample::Tape)).center();
    slow_drag(&mut h, dot, dot - egui::vec2(30.0, 40.0));
    assert!((size(h.state(), BubbleScaleTarget::Tape) - 2.0).abs() < 0.01);
    assert!((size(h.state(), BubbleScaleTarget::Candle) - 2.0).abs() < 0.01);
    h.run_steps(30);
    slow_drag(&mut h, dot, dot + egui::vec2(0.0, 39.0));
    let near_one = size(h.state(), BubbleScaleTarget::Tape);
    assert!(
        (near_one - 1.025).abs() < 0.01 && near_one != 1.0,
        "the sample's drag catches on nothing: {near_one}"
    );
    h.run_steps(30);
    click_at(&mut h, dot);
    click(&mut h, dot);
    assert_eq!(
        size(h.state(), BubbleScaleTarget::Tape),
        1.0,
        "a double click resets"
    );
    let sample = flow_control(h.state(), layer(LayerToggle::TapeBubbles)).center();
    let view = flow_control(h.state(), TAPE).center();
    wheel(&mut h, sample, 80.0);
    wheel(&mut h, view, 80.0);
    assert_eq!(size(h.state(), BubbleScaleTarget::Tape), 1.0);
    assert_eq!(
        candle_viewport(h.state()),
        placed,
        "the header moved no candle"
    );

    let chart = chart_area(h.state(), PaneSide::Flow);
    let bare = egui::pos2(chart.left() + 100.0, chart.center().y);
    wheel(&mut h, bare, 80.0);
    assert_ne!(
        candle_viewport(h.state()).0,
        placed.0,
        "the bare chart zooms"
    );
    let zoomed = candle_viewport(h.state());
    slow_drag(&mut h, bare, bare + egui::vec2(60.0, 0.0));
    assert_ne!(candle_viewport(h.state()), zoomed, "and pans");
}

/// The view keys show their side alone and then both on a focused flow pane, are
/// swallowed on a time pane, and never reach `Ctrl+T`'s tab or `Ctrl+R`'s
/// replay; a held key acts once. Tape alone, `Ctrl+B` and `Ctrl+F` are refused
/// with the candles' glyphs gone, the layers keep their state, and back beside
/// the glyphs and the keys return. The moves are `orderflow`'s `lane_view_tests`.
#[test]
fn the_view_keys_reach_the_focused_flow_pane_alone() {
    for (key, alone) in [
        (egui::Key::T, LaneView::TapeOnly),
        (egui::Key::R, LaneView::CandlesOnly),
    ] {
        let (mut h, _ends) = flow_harness();
        let tabs = h.state().runtime.tabs.len();
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), alone, "{key:?}");
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(view_of(h.state()), LaneView::Beside, "{key:?}");
        h.state_mut().active_tab_mut().focus = PaneSide::Time(0);
        h.step();
        chord(&mut h, key, VIEW_KEYS);
        assert_eq!(
            view_of(h.state()),
            LaneView::Beside,
            "a time pane has no tape"
        );
        let app = h.state();
        assert_eq!(app.runtime.tabs.len(), tabs, "{key:?} opened no tab");
        assert!(!app.surfaces.market_palette.model_state.is_open());
        assert!(!app.surfaces.replay_browser.browser_is_open());
    }

    let (mut h, _ends) = flow_harness();
    let tabs = h.state().runtime.tabs.len();
    let key = |key, pressed, repeat, modifiers| egui::Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers,
    };
    let down = [egui::Key::ControlLeft, egui::Key::ShiftLeft, egui::Key::T];
    let first = down.map(|held| key(held, true, false, VIEW_KEYS)).to_vec();
    step_with_modifiers(&mut h, [first], VIEW_KEYS);
    for _ in 0..3 {
        let repeat =
            [egui::Key::ControlLeft, egui::Key::T].map(|held| key(held, true, true, VIEW_KEYS));
        step_with_modifiers(&mut h, [repeat.to_vec()], VIEW_KEYS);
        assert_eq!(
            view_of(h.state()),
            LaneView::TapeOnly,
            "a repeat moved the view"
        );
    }
    let up = down.map(|held| key(held, false, false, egui::Modifiers::NONE));
    step_with(&mut h, [up.to_vec(), vec![]]);
    assert!(!h.state().surfaces.market_palette.model_state.is_open());
    assert_eq!(h.state().runtime.tabs.len(), tabs, "a repeat opened a tab");

    let toggles = [
        LayerToggle::Bubbles,
        LayerToggle::Heatmap,
        LayerToggle::Footprint,
    ];
    let painted = |app: &QuantickApp| {
        toggles.map(|toggle| control_rect(app, PaneSide::Flow, layer(toggle)).is_some())
    };
    let states = |app: &QuantickApp| toggles.map(|toggle| on(app, toggle.layer()));
    set_view(&mut h, LaneView::Beside);
    let kept = states(h.state());
    set_view(&mut h, LaneView::TapeOnly);
    assert_eq!(
        painted(h.state()),
        [false; 3],
        "no candles, no glyphs for them"
    );
    for key in [egui::Key::B, egui::Key::F] {
        chord(&mut h, key, egui::Modifiers::CTRL);
    }
    assert_eq!(
        states(h.state()),
        kept,
        "tape alone refuses Ctrl+B and Ctrl+F"
    );
    let caps = h.state().active_tab().capabilities(&h.state().config);
    for toggle in toggles {
        let flow = &h.state().active_tab().flow_pane;
        assert!(
            flow.layer_blocked(toggle.layer(), caps).is_some(),
            "{toggle:?}"
        );
    }
    set_view(&mut h, LaneView::Beside);
    assert_eq!(painted(h.state()), [true; 3], "the glyphs return");
    assert_eq!(states(h.state()), kept, "and the look");
    chord(&mut h, egui::Key::B, egui::Modifiers::CTRL);
    assert_ne!(
        on(h.state(), ChartLayer::Bubbles),
        kept[0],
        "and so does the key"
    );
}

/// The side switches carry the header through every view: each click lands, the
/// switch stays where it was and the header stays off the chart, the tape's
/// band going down to the rail and back. A tape closed by name brings its
/// switch back at the default width. Which view each click asks for is
/// `ui-model`'s `the_side_switches_set_the_view_and_the_last_lit_stays`.
#[test]
fn the_side_switches_carry_the_header_through_every_view() {
    let (mut h, _ends) = flow_harness();
    for (control, view) in [
        (TAPE, LaneView::CandlesOnly),
        (TAPE, LaneView::Beside),
        (TRAIL, LaneView::TapeOnly),
        (TRAIL, LaneView::Beside),
    ] {
        let button = flow_control(h.state(), control);
        click(&mut h, button.center());
        assert_eq!(view_of(h.state()), view);
        assert_eq!(flow_control(h.state(), control), button, "{view:?}");
        let frame = &h.state().active_tab().flow_pane.frame;
        let chart = frame.area.expect("flow chart").egui();
        assert!(button.bottom() <= chart.top(), "{view:?}: off the chart");
        let band = (frame.candles_right).map(|x| frame.chart_rect.unwrap().egui().right() - x);
        if view == LaneView::CandlesOnly {
            assert_eq!(band, None, "the closed tape takes no width");
        } else {
            assert!(band.is_some_and(|px| px > 100.0), "{view:?}: {band:?}");
        }
    }

    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = 0.6);
    (h.state_mut().active_tab_mut().tape_mut()).set_lane_fold(quantick_orderflow::LaneFold::Tape);
    h.step();
    assert_eq!(view_of(h.state()), LaneView::CandlesOnly);
    click_flow(&mut h, TAPE);
    assert_eq!(view_of(h.state()), LaneView::Beside);
    let lane = &h.state().active_tab().tape().cached_config().live_lane;
    assert_eq!(
        lane.width_share,
        quantick_orderflow::config::DEFAULT_LIVE_LANE_SHARE
    );
}

/// Once two panes share the canvas the focused one, flow or time, wears a focus
/// frame and no other pane does; a lone pane is focused by definition and
/// wears none.
#[test]
fn only_the_focused_pane_of_a_split_wears_the_focus_frame() {
    let (mut h, _ends) = flow_harness();
    let border = crate::theme::get(&h.ctx).widget_active_border();
    let framed = |output: &egui::FullOutput, pane: egui::Rect| {
        (painted_rects(output).into_iter())
            .filter(|shape| {
                shape.stroke.color == border
                    && shape.stroke.width >= 2.0
                    && shape.rect.contains(pane.center())
            })
            .count()
    };
    let area = |app: &QuantickApp, side: PaneSide| {
        (app.active_tab().pane(side).frame.chart_area)
            .expect("a drawn pane")
            .egui()
    };
    for focused in [PaneSide::Flow, PaneSide::Time(0)] {
        h.state_mut().active_tab_mut().focus = focused;
        let output = frame(&mut h);
        for side in [PaneSide::Flow, PaneSide::Time(0)] {
            let count = framed(&output, area(h.state(), side));
            assert_eq!(count, usize::from(side == focused), "{focused:?}: {side:?}");
        }
    }
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::Single);
    h.step();
    let output = frame(&mut h);
    assert_eq!(
        framed(&output, area(h.state(), PaneSide::Flow)),
        0,
        "a lone pane"
    );
}
