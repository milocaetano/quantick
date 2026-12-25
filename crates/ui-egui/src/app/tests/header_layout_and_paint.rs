use super::*;

/// A narrowing window walks the flow header through every width: no control
/// runs past the strip's end, none overlaps another or the `ƒx`, the side
/// switches stay and lose their words, and the `ƒx` still opens the library.
/// What gives way first is `chart::pane_header`'s
/// `a_narrowing_strip_gives_things_up_in_order`.
#[test]
fn a_narrow_flow_header_neither_overlaps_nor_clips_and_keeps_its_fx() {
    let (mut h, _ends) = flow_harness();
    let texts = painted_text(&frame(&mut h));
    for word in ["Trail", "Tape"] {
        assert!(texts.iter().any(|text| text == word), "{word} in {texts:?}");
    }
    let wide = flow_control(h.state(), TRAIL).width();
    h.state_mut()
        .active_tab_mut()
        .set_layout(CanvasLayout::Single);
    for width in (160..=460).step_by(3) {
        h.set_size(egui::vec2(width as f32, 700.0));
        h.run_steps(2);
        let frame = &h.state().active_tab().flow_pane.frame;
        let Some(chart) = frame.area.map(|area| area.egui()) else {
            continue;
        };
        for (control, rect) in &frame.header_controls {
            assert!(
                rect.right() <= chart.right(),
                "{control:?} {rect:?} at {width}"
            );
        }
    }
    for width in [1_400.0, 420.0, 340.0, 260.0] {
        h.set_size(egui::vec2(width, 700.0));
        h.run_steps(2);
        let controls = h
            .state()
            .active_tab()
            .flow_pane
            .frame
            .header_controls
            .clone();
        let fx = fx_of(&h, PaneSide::Flow);
        for (index, (control, rect)) in controls.iter().enumerate() {
            assert!(
                !rect.shrink(0.5).intersects(fx),
                "{control:?} on the ƒx at {width}"
            );
            for (other, other_rect) in controls.iter().skip(index + 1) {
                let overlap = rect.shrink(0.5).intersects(*other_rect);
                assert!(!overlap, "{control:?} on {other:?} at {width}");
            }
        }
        let switches = controls.iter().any(|(control, _)| *control == TRAIL);
        assert!(switches, "the switches stay at {width}");
    }
    h.set_size(egui::vec2(240.0, 700.0));
    h.run_steps(2);
    let bare = flow_control(h.state(), TRAIL).width();
    assert!(bare < wide, "{bare} at 240, {wide} wide");
    assert_eq!(bare, quantick_chart::pane_header::segment_px(None));
    let fx = fx_of(&h, PaneSide::Flow);
    let pane = chart_area(h.state(), PaneSide::Flow).x_range();
    let within = pane.contains(fx.left()) && pane.contains(fx.right());
    assert!(within, "the ƒx stays over its pane: {fx:?} in {pane:?}");
    click(&mut h, fx.center());
    h.step();
    let picker = &h.state().surfaces.indicator_picker.model_state.picker;
    assert!(picker.target.is_some(), "the narrow ƒx still answers");
}

/// A narrow tape's header also spans the price axis, so its glyphs stay where
/// the tape's lane alone is thinner than they are. Narrow is measured rather
/// than assumed; `flow_band`'s tests walk the fit's order down to nothing.
#[test]
fn a_narrow_tapes_header_spans_the_price_axis() {
    use quantick_chart::flow_band::{SECOND_SIDE_PAD_LEFT_PX, SIDE_PAD_RIGHT_PX};
    use quantick_chart::pane_header::SLOT_GAP_PX;
    let (mut h, _ends) = flow_harness();
    let frame = &h.state().active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("a tape beside the candles");
    let slots = (frame.header_controls.iter())
        .filter(|(painted, rect)| {
            matches!(painted, HeaderControl::Layer(_) | HeaderControl::Sample(_))
                && rect.left() > divider
        })
        .fold(egui::Rect::NOTHING, |all, (_, rect)| all.union(*rect))
        .width();
    let room = SECOND_SIDE_PAD_LEFT_PX + 2.0 * SLOT_GAP_PX + slots + SIDE_PAD_RIGHT_PX;
    let gutter = frame.price_gutter.expect("a price axis").width();
    let chart = frame.chart_rect.expect("the pane drew").width();
    assert!(
        room - gutter < slots,
        "the axis carries what the lane cannot"
    );
    let lane = (room - gutter + slots) / 2.0;
    (h.state_mut().active_tab_mut().tape_mut())
        .edit_config(|config| config.live_lane.width_share = lane / chart);
    h.run_steps(2);
    let frame = &h.state().active_tab().flow_pane.frame;
    let divider = frame.lane_divider_x.expect("still beside");
    let axis = frame.price_gutter.expect("a price axis").left;
    assert!(
        axis - divider < slots,
        "the tape alone cannot hold its glyphs"
    );
    flow_control(h.state(), layer(LayerToggle::TapeBubbles));
    flow_control(h.state(), layer(LayerToggle::Bubbles));
}

/// The approved grid: the 26 px band holds the view keys, the row under it the
/// glyphs docked clear of the band and the window selector on the tape's side,
/// the bars control centred in it, the chart below; a time pane's capsule docks
/// in its own header, clear of the `⋯`. The headers split where a dragged
/// divider left the chart. The frame inside is `flow_band`'s
/// `the_pane_carves_band_row_and_chart_inside_the_frame`.
#[test]
fn the_headers_sit_on_the_band_grid_and_follow_the_divider() {
    use quantick_chart::flow_band::{
        BAND_HEIGHT_PX, DOCKED_SLOT_HEIGHT_PX, SECOND_SIDE_PAD_LEFT_PX, SIDE_HEADER_HEIGHT_PX,
    };
    let (mut h, _ends) = flow_harness();
    let app = h.state();
    let flow = &app.active_tab().flow_pane;
    let area = chart_area(app, PaneSide::Flow);
    let row_top = area.top() - SIDE_HEADER_HEIGHT_PX;
    for control in [TRAIL, TAPE] {
        let rect = flow_control(app, control);
        let in_band = rect.top() >= row_top - BAND_HEIGHT_PX && rect.bottom() <= row_top;
        assert!(in_band, "{control:?}");
        assert!(rect.right() < area.center().x, "{control:?} stands left");
        assert_eq!(
            rect.height(),
            quantick_chart::pane_header::SEGMENT_HEIGHT_PX
        );
    }
    let bars = bars_of(&h, PaneSide::Flow);
    assert_eq!(area.top() - bars.center().y, SIDE_HEADER_HEIGHT_PX / 2.0);
    assert!(
        bars.bottom() <= area.top(),
        "the chart starts below the header"
    );
    let bubbles = flow_control(app, layer(LayerToggle::Bubbles));
    assert_eq!(bubbles.height(), DOCKED_SLOT_HEIGHT_PX);
    assert!(
        bubbles.top() - row_top >= 4.0,
        "clear of the band: {bubbles:?}"
    );
    let split = flow.frame.lane_divider_x.expect("the split");
    let selector = flow_control(app, HeaderControl::TapeWindow);
    assert!(
        selector.left() - split > SECOND_SIDE_PAD_LEFT_PX,
        "{selector:?}"
    );
    for (control, tape) in [
        (layer(LayerToggle::Bubbles), false),
        (HeaderControl::Sample(BubbleSample::Candle), false),
        (layer(LayerToggle::Heatmap), false),
        (layer(LayerToggle::Footprint), false),
        (layer(LayerToggle::LiveStrip), false),
        (HeaderControl::TapeWindow, true),
        (layer(LayerToggle::TapeBubbles), true),
        (HeaderControl::Sample(BubbleSample::Tape), true),
        (layer(LayerToggle::TapeHeatmap), true),
    ] {
        let rect = flow_control(app, control);
        let in_row = rect.top() >= row_top && rect.bottom() <= area.top();
        assert!(in_row, "{control:?}");
        assert_eq!(rect.left() >= split, tape, "{control:?} on its side");
        let end = if tape { area.right() } else { split };
        assert!(rect.right() <= end - 8.0, "{control:?} inside its end");
    }
    assert_eq!(
        flow.frame.capsules, [None; 2],
        "nothing floats on the chart"
    );

    let time = &app.active_tab().pane(PaneSide::Time(0)).frame;
    let only: Vec<_> = time
        .header_controls
        .iter()
        .map(|(control, _)| *control)
        .collect();
    assert_eq!(only, [layer(LayerToggle::Footprint)]);
    let (_, footprint) = time.header_controls[0];
    let chart = time.area.expect("time chart").egui();
    let header = chart.top() - crate::time_header::HEIGHT_PX;
    let docked = footprint.top() >= header && footprint.bottom() <= chart.top();
    assert!(
        docked,
        "the capsule docks in the header: {footprint:?} over {chart:?}"
    );
    let menu = quantick_workspace::canvas::PANE_MENU_BUTTON_PX;
    assert!(chart.right() - footprint.right() >= menu, "clear of the ⋯");
    assert!(
        chart.right() - footprint.right() < 20.0 + menu,
        "at its right end"
    );

    let y = area.center().y;
    slow_drag(&mut h, egui::pos2(split, y), egui::pos2(split - 40.0, y));
    let moved = h
        .state()
        .active_tab()
        .flow_pane
        .frame
        .lane_divider_x
        .unwrap();
    assert!(moved < split, "{moved} from {split}");
    let selector = flow_control(h.state(), HeaderControl::TapeWindow);
    let l2 = flow_control(h.state(), layer(LayerToggle::Heatmap));
    assert!(selector.left() > moved && l2.right() < moved);
}

/// The band reads left to right, the mark, its rule, Trail, Tape, and ends on
/// the gear; Dark keeps its slate band and Light turns graphite, each with its
/// own ink and closing rule. On every header the glyphs stand bare, no case
/// around them, and the flow pane's time axis stands on the frame's tone over
/// the chart's dark where a context pane keeps its own.
#[test]
fn the_header_band_paints_bare_glyphs_in_both_themes() {
    let (mut h, _ends) = flow_harness();
    let output = frame(&mut h);
    let rects: Vec<_> = (painted_rects(&output).into_iter())
        .map(|seen| (seen.rect, seen.fill))
        .collect();
    let axis_of = |side| {
        let frame = &h.state().active_tab().pane(side).frame;
        let area = frame.area.expect("drawn").egui();
        (
            area,
            area.with_min_y(frame.time_strip.expect("an axis").egui().top()),
        )
    };
    let at = |rect, fill| rects.iter().position(|seen| *seen == (rect, fill));
    let (area, axis) = axis_of(PaneSide::Flow);
    assert!(
        axis.height() > 0.0 && axis.bottom() == area.bottom(),
        "{axis:?}"
    );
    let canvas = at(area, crate::theme::CANVAS);
    let tone = at(axis, crate::theme::FLOW_SURFACE);
    assert!(
        canvas.zip(tone).is_some_and(|(canvas, tone)| canvas < tone),
        "the frame's tone lies over the chart's dark: {canvas:?} {tone:?}"
    );
    let (_, context_axis) = axis_of(PaneSide::Time(0));
    assert_eq!(
        at(context_axis, crate::theme::FLOW_SURFACE),
        None,
        "context keeps its own"
    );
    let rgb = egui::Color32::from_rgb;
    for (source, band, ink, rule) in [
        (
            quantick_appearance::DARK,
            rgb(0x1E, 0x24, 0x33),
            rgb(0xE8, 0xEC, 0xF2),
            rgb(0x2E, 0x36, 0x48),
        ),
        (
            quantick_appearance::LIGHT,
            rgb(0x4A, 0x50, 0x59),
            rgb(0xF2, 0xF4, 0xF7),
            rgb(0x3A, 0x3F, 0x45),
        ),
    ] {
        (h.state_mut().runtime.appearance)
            .apply_candidate(source, false)
            .unwrap();
        h.step();
        let output = frame(&mut h);
        let shapes = flat_shapes(&output);
        let app = h.state();
        let mark = painted_text_rects(&output, "ORDER FLOW")[0];
        let [trail, tape, gear] = [TRAIL, TAPE, GEAR].map(|control| flow_control(app, control));
        assert!(mark.right() < trail.left() && trail.right() < tape.left());
        assert!(tape.right() < gear.left(), "{tape:?} {gear:?}");
        let fill = shapes.iter().any(|shape| {
            matches!(shape, egui::Shape::Rect(seen)
                if seen.fill == band && seen.rect.contains_rect(trail.union(gear)))
        });
        assert!(fill, "the band's fill");
        let lines = |colour: egui::Color32| {
            (shapes.iter())
                .filter_map(move |shape| match shape {
                    egui::Shape::LineSegment { points, stroke } if stroke.color == colour => {
                        Some(*points)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let separator = lines(ink.gamma_multiply(0.35))
            .into_iter()
            .any(|[from, to]| from.x == to.x && from.x > mark.right() && from.x < trail.left());
        assert!(separator, "the rule between the mark and the keys");
        let closing = lines(rule)
            .into_iter()
            .any(|[from, to]| from.y == to.y && from.y > gear.bottom());
        assert!(closing, "the band's closing rule");
        let mark_ink = shapes.iter().find_map(|shape| match shape {
            egui::Shape::Text(text) if text.galley.text() == "ORDER FLOW" => {
                Some(text.galley.job.sections[0].format.color)
            }
            _ => None,
        });
        assert_eq!(mark_ink, Some(ink), "the mark's ink");

        let trail_glyphs = [
            LayerToggle::Bubbles,
            LayerToggle::Heatmap,
            LayerToggle::Footprint,
            LayerToggle::LiveStrip,
        ];
        let tape_glyphs = [LayerToggle::TapeBubbles, LayerToggle::TapeHeatmap];
        let capsules: [(PaneSide, &[LayerToggle]); 3] = [
            (PaneSide::Flow, &trail_glyphs),
            (PaneSide::Flow, &tape_glyphs),
            (PaneSide::Time(0), &[LayerToggle::Footprint]),
        ];
        for (side, toggles) in capsules {
            let mut icons: Vec<_> = (toggles.iter())
                .filter_map(|toggle| control_rect(app, side, layer(*toggle)))
                .collect();
            assert_eq!(icons.len(), toggles.len(), "{side:?} docks {toggles:?}");
            icons.sort_by(|a, b| a.left().total_cmp(&b.left()));
            let all = (icons.iter()).fold(egui::Rect::NOTHING, |all, icon| all.union(*icon));
            // A row or band fill is taller than a docked capsule; a case is not.
            let case = shapes.iter().find(|shape| {
                matches!(shape, egui::Shape::Rect(seen)
                    if seen.rect.height() <= quantick_chart::flow_band::DOCKED_CAPSULE_HEIGHT_PX + 1.0
                        && seen.rect.contains_rect(all))
            });
            assert!(
                case.is_none(),
                "{side:?}: a case around the icons: {case:?}"
            );
            for pair in icons.windows(2) {
                assert!(
                    pair[1].left() - pair[0].right() >= 6.0,
                    "{side:?}: {pair:?}"
                );
            }
        }
    }
}

/// The band's keys wear no body: a dot lit and glowing for a shown side, grey for
/// the other, red while the market holds the tape; the gear is bare until its
/// panel opens, then sinks into a well. Under the pointer a lit dot glows
/// brighter, and held down it dims.
#[test]
fn a_band_key_wears_a_dot_that_answers_the_hand() {
    use crate::pane_header::{DOT_GLOW_HOVERED, KEY_PRESSED_OPACITY};
    let (mut h, _ends) = flow_harness();
    let looks = |h: &mut AppHarness| {
        step_events(h, vec![egui::Event::PointerGone]);
        let shapes = flat_shapes(&frame(h));
        [TRAIL, TAPE, GEAR].map(|control| key_look(&shapes, flow_control(h.state(), control)))
    };
    let palette = crate::theme::get(&h.ctx);
    let bare = KeyLook {
        dot: None,
        glow: false,
        body: None,
    };
    let lit = KeyLook {
        dot: Some(palette.flow_key_lit_dot()),
        glow: true,
        ..bare
    };
    let unlit = KeyLook {
        dot: Some(palette.flow_key_unlit_dot()),
        ..bare
    };
    assert_eq!(
        looks(&mut h),
        [lit, lit, bare],
        "both sides, the panel shut"
    );

    let key = flow_control(h.state(), TRAIL);
    let center =
        key.left_center() + egui::vec2(quantick_chart::pane_header::key_dot_inset(true), 0.0);
    let rest = dot_circles(&flat_shapes(&frame(&mut h)), key);
    step_events(&mut h, vec![egui::Event::PointerMoved(center)]);
    let hovered = dot_circles(&flat_shapes(&frame(&mut h)), key);
    let dot = quantick_chart::pane_header::KEY_DOT_PX / 2.0;
    let lit_dot = palette.flow_key_lit_dot();
    let glow =
        DOT_GLOW_HOVERED.map(|(past, strength)| (dot + past, lit_dot.gamma_multiply(strength)));
    assert_eq!(hovered[..2], glow, "a brighter glow under the pointer");
    assert_ne!(hovered[..2], rest[..2]);
    assert_eq!(hovered[2], (dot, lit_dot), "the dot keeps its fill");
    step_events(&mut h, vec![pointer_button(center, true)]);
    let pressed = dot_circles(&flat_shapes(&frame(&mut h)), key);
    let dimmed = lit_dot.gamma_multiply(KEY_PRESSED_OPACITY);
    assert_eq!(pressed.last(), Some(&(dot, dimmed)), "held down");
    step_events(&mut h, vec![pointer_button(center, false)]);
    set_view(&mut h, LaneView::Beside);

    set_view(&mut h, LaneView::CandlesOnly);
    assert_eq!(looks(&mut h), [lit, unlit, bare], "the tape put away");
    click_flow(&mut h, GEAR);
    assert!(panel_open(h.state()));
    let well = KeyLook {
        body: Some(palette.flow_key_down()),
        ..bare
    };
    assert_eq!(
        looks(&mut h),
        [lit, unlit, well],
        "the open panel sinks the gear"
    );
    set_view(&mut h, LaneView::Beside);
    hold_the_market(h.state_mut());
    let [_, tape, _] = looks(&mut h);
    let held = KeyLook {
        dot: Some(crate::theme::WARN),
        ..unlit
    };
    assert_eq!(tape, held, "held by the market");
}

/// Each side's plate names it in its header and leaves with its side; how far the
/// prints reach is the TAPE plate's tooltip, never printed on the chart. A key's
/// tooltip names it and its shortcut, says what its side shows and then why it
/// refuses. Tape alone, nothing is printed over its top. The words are
/// `pane_header`'s `each_side_describes_what_it_shows`.
#[test]
fn the_plates_and_keys_say_their_words_in_the_tooltip() {
    use quantick_chart::pane_header::TRAIL_DESCRIPTION;
    let clock = |text: &str| text.starts_with("prints to ") || text.starts_with("no prints");
    let (mut h, _ends) = charted_harness();
    let output = frame(&mut h);
    let texts = painted_text(&output);
    for head in ["TRAIL", "TAPE"] {
        assert!(
            texts.iter().any(|text| text.starts_with(head)),
            "{head} in {texts:?}"
        );
    }
    let printed = texts
        .iter()
        .any(|text| clock(text) || text.starts_with("bars to "));
    assert!(!printed, "the clocks are tooltips: {texts:?}");
    let plate = painted_text_rects(&output, "TAPE")[0];
    step_events(&mut h, vec![egui::Event::PointerMoved(plate.center())]);
    let tip = painted_within(&mut h, 90, clock);
    assert!(
        !tip.is_empty(),
        "the TAPE plate's tooltip says how far the prints reach"
    );

    let shortcut = (h.ctx).format_shortcut(&crate::chart_layers::shortcuts::side_shortcut(
        LaneSide::Trail,
    ));
    let trail = flow_control(h.state(), TRAIL).center();
    step_events(&mut h, vec![egui::Event::PointerMoved(trail)]);
    let texts = painted_within(&mut h, 90, |text| text == TRAIL_DESCRIPTION);
    for wanted in ["Trail".to_owned(), shortcut] {
        assert!(texts.contains(&wanted), "{wanted} in {texts:?}");
    }
    set_view(&mut h, LaneView::CandlesOnly);
    step_events(&mut h, vec![egui::Event::PointerGone]);
    h.run_steps(3);
    let texts = painted_text(&frame(&mut h));
    assert!(
        !texts.iter().any(|text| text.starts_with("TAPE")),
        "the plate left"
    );
    assert!(texts.iter().any(|text| text == "TRAIL"), "{texts:?}");
    step_events(&mut h, vec![egui::Event::PointerMoved(trail)]);
    let refusal = "the last side showing stays";
    let texts = painted_within(&mut h, 90, |text| text == refusal);
    assert!(!texts.is_empty(), "the refusal follows");

    step_events(&mut h, vec![egui::Event::PointerGone]);
    set_view(&mut h, LaneView::TapeOnly);
    h.run_steps(40);
    let texts = painted_text(&frame(&mut h));
    assert_eq!(h.state().active_tab().flow_pane.frame.flow_legend, None);
    let over = texts
        .iter()
        .any(|text| text.starts_with("prints to ") || text == "Buy");
    assert!(!over, "tape alone prints nothing over its top: {texts:?}");
}

/// The scene names every painted control with the capability the hand's click
/// reaches and the state its glyph reads, the same at rest and under the
/// pointer. A glyph the data blocks is neither painted nor named, and returns
/// with the data; tape alone neither the bars nor the `ƒx` is painted or named,
/// while a context pane keeps both. Each row is `ui-model`'s
/// `the_scene_rows_of_glyphs_samples_window_and_panel`.
#[test]
fn the_scene_names_what_the_header_paints() {
    let (mut h, _ends) = flow_harness();
    let pane = h.state().active_tab().flow_pane.id;
    let context = h.state().active_tab().pane(PaneSide::Time(0)).id;
    let id = |control: &str| format!("pane.{pane}.header.{control}");
    let listed = |app: &QuantickApp, pane: u64| {
        let ids = scene_control_ids(&observer_scene(app));
        ["bars", "indicators"].map(|what| ids.contains(&format!("pane_header.{pane}.{what}")))
    };
    let scene = observer_scene(h.state());
    for pane in [pane, context] {
        for (what, capability) in [
            ("bars", "layout.pane.set_bar_spec"),
            ("indicators", "indicator.picker.set"),
        ] {
            let control = scene_control(&scene, &format!("pane_header.{pane}.{what}"));
            assert_eq!(control["capability_id"], capability);
        }
    }
    let l2 = scene_control(&scene, &id("layer.heatmap"));
    assert_eq!(l2["availability"]["available"], true);
    let strip = scene_control(&scene, &id("layer.live_strip"));
    assert_eq!(strip["availability"]["available"], true);
    let at_rest = scene_control(&scene, &id("layer.tape_heatmap")).clone();
    let tape_heatmap = flow_control(h.state(), layer(LayerToggle::TapeHeatmap)).center();
    step_events(&mut h, vec![egui::Event::PointerMoved(tape_heatmap)]);
    h.step();
    let hovered = observer_scene(h.state());
    assert_eq!(scene_control(&hovered, &id("layer.tape_heatmap")), &at_rest);

    let live = h.state().active_tab().capabilities(&h.state().config);
    let set_capabilities = |h: &mut AppHarness, capabilities| {
        let port = &mut h.state_mut().active_tab_mut().port;
        quantick_feed::port::test_support::set_capabilities(port, capabilities);
        h.step();
    };
    set_capabilities(
        &mut h,
        quantick_sources::config::FeedCapabilities {
            book_capture: false,
            ..live
        },
    );
    let painted =
        |app: &QuantickApp, toggle| control_rect(app, PaneSide::Flow, layer(toggle)).is_some();
    assert!(
        !painted(h.state(), LayerToggle::Heatmap),
        "book offline blocks L2"
    );
    assert!(
        !painted(h.state(), LayerToggle::TapeHeatmap),
        "on both sides"
    );
    assert!(painted(h.state(), LayerToggle::Bubbles));
    let ids = scene_control_ids(&observer_scene(h.state()));
    assert!(
        !ids.contains(&id("layer.heatmap")),
        "a blocked glyph is not named"
    );
    set_capabilities(&mut h, live);
    for toggle in [LayerToggle::Heatmap, LayerToggle::TapeHeatmap] {
        assert!(
            painted(h.state(), toggle),
            "{toggle:?} returns with the data"
        );
    }

    set_view(&mut h, LaneView::TapeOnly);
    let scene = observer_scene(h.state());
    let view = scene_control(&scene, &id("side.tape"));
    assert_eq!(view["capability_id"], "orderflow.tape.view.set");
    assert_eq!(view["label"], "Tape");
    assert_eq!(view["owner"]["kind"], "tab");
    assert!(scene_control(&scene, &id("layer.tape_bubbles"))["bounds"]["x_pt"].is_string());
    let ids = scene_control_ids(&scene);
    assert!(
        !ids.contains(&id("layer.heatmap")) && !ids.contains(&id("layer.live_strip")),
        "the trail's glyphs go with the trail"
    );
    assert!(
        !ids.iter().any(|id| id.starts_with("toolbar.layers")),
        "no LAYERS"
    );
    assert_eq!(
        listed(h.state(), pane),
        [false, false],
        "tape alone names neither"
    );
    assert_eq!(
        listed(h.state(), context),
        [true, true],
        "a context pane keeps its own"
    );
    // A drawn rect outlives its frame: clear both, and the next frame draws neither.
    let flow = h.state().active_tab().flow_pane.id;
    let ids = [
        crate::pane_header::menu_id(flow),
        crate::pane_header::indicators_id(flow),
    ];
    h.ctx
        .data_mut(|data| ids.map(|id| data.remove::<egui::Rect>(id)));
    h.step();
    let drawn = ids.map(|id| h.ctx.data(|data| data.get_temp::<egui::Rect>(id)));
    assert_eq!(drawn, [None, None], "tape alone paints neither");
    let selector = flow_control(h.state(), HeaderControl::TapeWindow);
    let capsule = flow_control(h.state(), layer(LayerToggle::TapeBubbles));
    assert!(
        selector.right() <= capsule.left(),
        "{selector:?} {capsule:?}"
    );
    let texts = painted_text(&frame(&mut h));
    assert!(texts.iter().any(|text| text == "TAPE"), "{texts:?}");
    set_view(&mut h, LaneView::Beside);
    let (bars, fx) = (bars_of(&h, PaneSide::Flow), fx_of(&h, PaneSide::Flow));
    let divider = h.state().active_tab().flow_pane.frame.lane_divider_x;
    let divider = divider.expect("beside");
    assert!(
        bars.right() <= fx.left() && fx.right() < divider,
        "{bars:?} {fx:?}"
    );
}

/// A hovered header raises no widget id clash at any display density.
#[test]
fn the_header_hovers_without_id_diagnostics_at_each_density() {
    fn has_diagnostic(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.job.text.contains("widget ID"),
            egui::Shape::Rect(rect) => rect.stroke.color == egui::Color32::RED,
            egui::Shape::Vec(shapes) => shapes.iter().any(has_diagnostic),
            _ => false,
        }
    }
    for density in [1.0, 1.25, 1.5, 2.0] {
        let (mut h, _ends) = flow_harness();
        h.ctx.options_mut(|options| options.warn_on_id_clash = true);
        h.ctx.set_zoom_factor(density);
        h.run_steps(2);
        let controls = h
            .state()
            .active_tab()
            .flow_pane
            .frame
            .header_controls
            .clone();
        assert!(!controls.is_empty(), "density {density}");
        for (control, rect) in controls {
            for _ in 0..2 {
                let output = frame_with(&mut h, vec![egui::Event::PointerMoved(rect.center())]);
                let clash = output
                    .shapes
                    .iter()
                    .any(|shape| has_diagnostic(&shape.shape));
                assert!(!clash, "{control:?} at density {density}");
            }
        }
    }
}
