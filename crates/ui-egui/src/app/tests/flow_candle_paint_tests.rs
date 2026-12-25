//! Actual FLOW frame layering respects generic barcolor and configured candle paint.
use super::*;
use quantick_chart::indicator_session::IndicatorEvent;
use quantick_indicators::{IndicatorDescriptor, PreviewFrame, Rgba8};
use quantick_layers::OrderflowSwitch;

fn painted_bodies(output: &egui::FullOutput, colour: egui::Color32) -> Vec<(usize, egui::Rect)> {
    output
        .shapes
        .iter()
        .enumerate()
        .filter_map(|(index, clipped)| {
            let egui::Shape::Rect(rect) = &clipped.shape else {
                return None;
            };
            (rect.fill == colour && rect.stroke == egui::Stroke::NONE && rect.rect.is_positive())
                .then_some((index, rect.rect))
        })
        .collect()
}

/// [`settled_frame`] until FLOW has finished its source.
fn flow_frame(h: &mut AppHarness) -> egui::FullOutput {
    until_flow(|| (settled_frame(h), flow_done(h.state())))
}

#[test]
fn flow_keeps_configured_fills_indicator_alpha_and_one_candle_pass_beneath_bubbles() {
    let (mut app, events, _commands, _book) = test_app();
    app.active_tab_mut().flow_pane.set_layer_visible(
        ChartLayer::LiveStrip,
        false,
        &mut Default::default(),
    );
    app.active_tab_mut()
        .flow_pane
        .spec
        .retain(crate::state::BarSpec::Tick(5));
    app.active_tab_mut().apply_spec_changes();
    let trades = (1..=23)
        .map(|id| {
            let mut execution = trade(id);
            execution.timestamp_ms = 1_000 + id as i64 * 1_000;
            if id == 6 {
                execution.quantity = 100.into();
            }
            if id == 7 {
                execution.price = trade(6).price;
            }
            execution
        })
        .collect();
    events.try_send(FeedEvent::Backfilled(trades)).unwrap();
    let tab_id = app.runtime.tabs.active_id();
    app.active_tab_mut().drain_feed(tab_id);
    native_split(&mut app);
    app.active_tab_mut().flow_pane.set_layer_visible(
        ChartLayer::Footprint,
        false,
        &mut Default::default(),
    );
    app.runtime.style.candles.body_mode = crate::style::CandleBodyMode::Filled;
    app.runtime.style.candles.fill_opacity = 0.6;
    app.runtime.style.ownership.fill_opacity = quantick_appearance::Inheritance::Explicit;
    app.runtime.style.candles.forming_opacity = 0.5;
    let mut h = app_harness(app, TEST_WINDOW);
    settled_frame(&mut h);
    let pane = &mut h.state_mut().active_tab_mut().flow_pane;
    pane.model.viewport.set_px_per_bar(45.0);
    assert!(pane.price_view.set_manual_range(99.0, 103.0));
    assert_eq!(pane.series.state.bars().len(), 4);
    assert!(pane.series.state.partial().is_some());
    let slot = pane.indicators.allocate_slot("paint.fixture");
    pane.indicators.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: IndicatorDescriptor {
            title: "Paint fixture".into(),
            short_title: None,
            overlay: true,
            plots: Vec::new(),
            inputs: Vec::new(),
            fills: Vec::new(),
        },
        columns: Vec::new(),
        bar_paint: vec![
            Some(Rgba8::opaque(231, 41, 177)),
            None,
            Some(Rgba8 {
                r: 19,
                g: 73,
                b: 223,
                a: 128,
            }),
            None,
        ],
        inputs: Vec::new(),
        rows: 4,
        stale: None,
    });
    let mut preview = PreviewFrame::new(Vec::new());
    preview.paint = Some(Rgba8 {
        r: 231,
        g: 147,
        b: 31,
        a: 128,
    });
    pane.indicators.apply(IndicatorEvent::Preview {
        slot,
        frame: Some(preview),
    });
    let output = flow_frame(&mut h);
    let app = h.state_mut();
    let circles = regional_circles(app, &output);
    assert!(
        !circles.is_empty(),
        "the fixture must paint regional volume"
    );
    let context_colours = regional_colours(app, true);
    let peak_colours = regional_colours(app, false);
    for expected in [context_colours, peak_colours] {
        assert!(
            circles
                .iter()
                .any(|mesh| mesh.vertices.iter().any(|v| expected.contains(&v.color))),
            "fixture must paint both context and full-colour regions"
        );
    }
    assert!(
        circles
            .iter()
            .flat_map(|mesh| &mesh.vertices)
            .all(|vertex| {
                if context_colours.contains(&vertex.color) {
                    vertex.color.a() == 255
                } else {
                    peak_colours.contains(&vertex.color) && vertex.color.a() == 255
                }
            })
    );
    let facts = app
        .active_tab()
        .tape()
        .flow_execution_frame()
        .unwrap()
        .dots
        .clone();
    assert_eq!(
        facts
            .iter()
            .map(|dot| dot.mark.quantity)
            .sum::<rust_decimal::Decimal>(),
        122.into()
    );
    let first_circle = output
        .shapes
        .iter()
        .position(|shape| {
            matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if circles.contains(mesh))
        })
        .unwrap();
    let rim_colours = [
        egui::Color32::from_rgb(112, 185, 244),
        egui::Color32::from_rgb(232, 175, 99),
    ];
    assert!(
        !output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty()
            && mesh.vertices.iter().all(|vertex| rim_colours.contains(&vertex.color)))),
        "ordinary FLOW regions have no opaque foreground rims"
    );
    let colours = [
        crate::theme::unmultiplied(231, 41, 177, 153),
        crate::theme::unmultiplied(19, 73, 223, 76),
        crate::theme::unmultiplied(231, 147, 31, 38),
    ];
    let mut overlaps_bubble = false;
    for colour in colours {
        let bodies = painted_bodies(&output, colour);
        assert_eq!(
            bodies.len(),
            1,
            "one filled body at configured/script/forming alpha: {colour:?}"
        );
        assert!(
            bodies[0].0 < first_circle,
            "regional circles cover the normal filled candle"
        );
        let rect = bodies[0].1;
        overlaps_bubble |= circles
            .iter()
            .any(|mesh| mesh.calc_bounds().intersects(rect));
        let outlines: Vec<_> = output
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(index, shape)| {
                matches!(&shape.shape,
            egui::Shape::Rect(outline) if outline.rect==rect && outline.stroke.width>0.0)
                .then_some(index)
            })
            .collect();
        assert_eq!(
            outlines.len(),
            1,
            "a second silhouette must not compound candle alpha"
        );
        assert!(
            outlines[0] < first_circle,
            "bubbles also cover candle outlines"
        );
    }
    assert!(
        overlaps_bubble,
        "the fixture must include a candle covered by bubbles"
    );
    assert!(
        regional_labels(&output).is_empty(),
        "exact quantities stay on passive hover"
    );
    // None/hidden paint keeps the ordinary direction fill, without altering regions.
    app.active_tab_mut()
        .flow_pane
        .indicators
        .view_mut(slot)
        .unwrap()
        .hidden = true;
    let hidden = flow_frame(&mut h);
    let app = h.state_mut();
    for colour in colours {
        assert!(painted_bodies(&hidden, colour).is_empty());
    }
    assert_eq!(regional_circles(app, &hidden), circles);
    assert_eq!(
        app.active_tab().tape().flow_execution_frame().unwrap().dots,
        facts
    );
    let pane = &app.active_tab().flow_pane;
    let plain = pane
        .series
        .state
        .bars()
        .iter()
        .filter(|bar| bar.close >= bar.open)
        .count();
    let normal = app
        .runtime
        .style
        .candles
        .resolved(true, false)
        .fill
        .unwrap();
    let normal = crate::theme::unmultiplied(normal[0], normal[1], normal[2], normal[3]);
    let history = pane
        .frame
        .chart_rect
        .unwrap()
        .egui()
        .with_max_x(pane.frame.lane_divider_x.unwrap());
    assert_eq!(
        painted_bodies(&hidden, normal)
            .iter()
            .filter(|(_, rect)| history.contains(rect.center()))
            .count(),
        plain
    );
    // OutlineOnly is an intentional preference; barcolor must never invent a fill.
    app.active_tab_mut()
        .flow_pane
        .indicators
        .view_mut(slot)
        .unwrap()
        .hidden = false;
    app.runtime.style.candles.body_mode = crate::style::CandleBodyMode::OutlineOnly;
    let outline = flow_frame(&mut h);
    let app = h.state_mut();
    for colour in colours {
        assert!(painted_bodies(&outline, colour).is_empty());
    }
    assert_eq!(regional_circles(app, &outline), circles);
    app.active_tab_mut().flow_pane.indicators.remove(slot);
    let removed = flow_frame(&mut h);
    let app = h.state_mut();
    assert_eq!(regional_circles(app, &removed), circles);

    assert_footprint_layering(&mut h, circles, facts, history, plain);
}

fn assert_footprint_layering(
    h: &mut AppHarness,
    circles: Vec<egui::Mesh>,
    facts: Vec<quantick_orderflow::projection::flow_tape::FlowTapeDot>,
    history: egui::Rect,
    plain: usize,
) {
    // Context is beneath footprint; highlighted sectors follow it. Exactly one
    // normal candle pass stays beneath both, with every source fact and radius retained.
    let app = h.state_mut();
    let original_colours = [regional_colours(app, true), regional_colours(app, false)];
    app.runtime.style.candles.body_mode = crate::style::CandleBodyMode::Filled;
    app.runtime.style.canvas.background = [13, 17, 23];
    app.runtime.style.ownership.background = quantick_appearance::Inheritance::Explicit;
    let pane = &mut app.active_tab_mut().flow_pane;
    pane.presentation.footprint.config.set_own(Some(
        quantick_stores::footprint_config::FootprintConfig {
            style: quantick_stores::footprint_config::FootprintStyle::Split,
            ..Default::default()
        },
    ));
    pane.set_layer_visible(ChartLayer::Footprint, true, &mut Default::default());
    let footprint = flow_frame(h);
    let app = h.state();
    let isolated = regional_circles(app, &footprint);
    assert_eq!(
        isolated.len(),
        circles.len(),
        "footprint changes dressing, not regional passes"
    );
    // Independent gamma source-over expectations on this fixture's (13,17,23).
    let isolated_colours = [
        [
            egui::Color32::from_rgb(24, 37, 49),
            egui::Color32::from_rgb(39, 36, 32),
        ],
        [
            egui::Color32::from_rgb(78, 126, 167),
            egui::Color32::from_rgb(156, 120, 72),
        ],
    ];
    for (original, opaque) in circles.iter().zip(&isolated) {
        assert_eq!(opaque.indices, original.indices);
        assert_eq!(opaque.vertices.len(), original.vertices.len());
        for (before, after) in original.vertices.iter().zip(&opaque.vertices) {
            assert_eq!(before.pos, after.pos);
            assert_eq!(before.uv, after.uv);
            let (role, side) = original_colours
                .iter()
                .enumerate()
                .find_map(|(role, colors)| {
                    colors
                        .iter()
                        .position(|color| *color == before.color)
                        .map(|side| (role, side))
                })
                .unwrap();
            assert_eq!(after.color, isolated_colours[role][side]);
        }
    }
    assert_eq!(
        app.active_tab().tape().flow_execution_frame().unwrap().dots,
        facts
    );
    let region_indices: Vec<_> = footprint
        .shapes
        .iter()
        .enumerate()
        .filter_map(|(i, shape)| {
            matches!(&shape.shape, egui::Shape::Mesh(mesh) if isolated.contains(mesh)).then_some(i)
        })
        .collect();
    let first_region = *region_indices.first().unwrap();
    let profiles: Vec<_> = footprint.shapes.iter().enumerate().filter_map(|(i, shape)| {
        matches!(&shape.shape, egui::Shape::Rect(rect) if history.contains(rect.rect.center()) &&
            [0.60, 0.95].iter().any(|alpha| rect.fill == egui::Color32::from_gray(0xD8).gamma_multiply(*alpha))
        ).then_some(i)
    }).collect();
    assert!(
        !profiles.is_empty(),
        "the fixture must actually paint footprint profiles"
    );
    for (role, colors) in isolated_colours.iter().enumerate() {
        let indices: Vec<_> = footprint
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(i, shape)| {
                matches!(&shape.shape, egui::Shape::Mesh(mesh) if !mesh.vertices.is_empty()
                && mesh.vertices.iter().all(|vertex| colors.contains(&vertex.color)))
                .then_some(i)
            })
            .collect();
        assert!(
            !indices.is_empty(),
            "both emphasis passes must survive footprint"
        );
        for index in indices {
            assert!(
                profiles.iter().all(|profile| if role == 0 {
                    index < *profile
                } else {
                    index > *profile
                }),
                "context precedes footprint and full-colour regions follow it"
            );
        }
    }
    let (_, dressed) = quantick_stores::footprint_presentation::candle_dressing(
        true,
        quantick_stores::footprint_config::CandleTreatment::Fade,
        app.active_tab().flow_pane.model.viewport.candle_width(),
        quantick_chart::footprint_lod::DETAILED_FROM_PX,
        app.runtime.style.candles,
    );
    let dressed = dressed.unwrap_or(app.runtime.style.candles);
    assert!(
        dressed.fill_opacity > 0.0 && dressed.fill_opacity < app.runtime.style.candles.fill_opacity
    );
    let [r, g, b, a] = dressed.resolved(true, false).fill.unwrap();
    let bodies: Vec<_> = painted_bodies(&footprint, crate::theme::unmultiplied(r, g, b, a))
        .into_iter()
        .filter(|(_, rect)| history.contains(rect.center()))
        .collect();
    assert_eq!(
        bodies.len(),
        plain,
        "the inherited dressed body fill paints once"
    );
    assert!(bodies.iter().all(|(index, _)| *index < first_region));
    let outline_colors = [true, false].map(|up| {
        let [r, g, b, a] = dressed.resolved(up, false).outline;
        crate::theme::unmultiplied(r, g, b, a)
    });
    let outlines: Vec<_> = footprint.shapes.iter().enumerate().filter_map(|(index, shape)| {
        matches!(&shape.shape, egui::Shape::Rect(rect) if
                history.contains(rect.rect.center()) && outline_colors.contains(&rect.stroke.color) && rect.stroke.width > 0.0
        ).then_some(index)
    }).collect();
    assert_eq!(outlines.len(), 4, "each closed candle outline paints once");
    assert!(outlines.iter().all(|index| *index < first_region));
}

#[test]
fn flow_legend_puts_no_key_on_the_tape_and_preserves_depth_and_hide_switches() {
    let (mut app, _commands) = app_with_history(200);
    native_split(&mut app);
    let mut h = app_harness(app, TEST_WINDOW);
    let keys = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|shape| {
                let egui::Shape::Text(text) = &shape.shape else {
                    return None;
                };
                let label = text.galley.job.text.clone();
                ([
                    "Buy",
                    "Sell",
                    "buy aggression",
                    "sell aggression",
                    "liquidity",
                ]
                .contains(&label.as_str()))
                .then_some((label, text.pos))
            })
            .collect::<Vec<_>>()
    };
    let frame = flow_frame(&mut h);
    let app = h.state_mut();
    let divider = app.active_tab().flow_pane.frame.lane_divider_x.unwrap();
    // The tape wears no Buy/Sell key: its bubbles' colours are the key.
    let shown: Vec<_> = keys(&frame)
        .into_iter()
        .filter(|(label, _)| label != "liquidity")
        .collect();
    assert!(shown.is_empty(), "no aggression key on the pane: {shown:?}");
    app.active_tab_mut().tape_mut().set_enabled(true, 10);
    let depth = flow_frame(&mut h);
    assert!(
        keys(&depth)
            .iter()
            .any(|(label, pos)| label == "liquidity" && pos.x < divider)
    );
    let legend = |h: &mut AppHarness, on| {
        let tape = h.state_mut().active_tab_mut().tape_mut();
        tape.switch_layer(OrderflowSwitch::Legend, on);
    };
    legend(&mut h, false);
    assert!(keys(&flow_frame(&mut h)).is_empty());
    legend(&mut h, true);
    h.state_mut().active_tab_mut().flow_pane.set_layer_visible(
        ChartLayer::TapeChart,
        false,
        &mut Default::default(),
    );
    assert!(
        keys(&flow_frame(&mut h))
            .iter()
            .all(|(label, _)| label != "Buy" && label != "Sell")
    );
}

#[test]
fn theme_switches_keep_bookmap_candles_translucent_beneath_bubbles_and_time_candles_solid() {
    let (mut app, _commands) = app_with_history(1400);
    app.active_tab_mut().set_layout(CanvasLayout::TimeAndFlow);
    native_split(&mut app);
    // The price wrap inside tick(25) bars supplies real upper/lower wicks.
    app.active_tab_mut()
        .flow_pane
        .spec
        .retain(crate::state::BarSpec::Tick(25));
    app.active_tab_mut().apply_spec_changes();
    app.active_tab_mut().apply_spec_changes();
    let mut h = app_harness(app, TEST_WINDOW);
    let mut dark_circles = None;
    let mut bubble_geometry = None;
    let mut geometry = None;
    for source in [
        quantick_appearance::DARK,
        quantick_appearance::LIGHT,
        quantick_appearance::DARK,
    ] {
        let appearance = &mut h.state_mut().runtime.appearance;
        appearance.apply_candidate(source, false).unwrap();
        h.step();
        let output = flow_frame(&mut h);
        let app = h.state();
        let pane = &app.active_tab().flow_pane;
        let area = pane.frame.area.unwrap().egui();
        let current_geometry = (
            area,
            pane.frame.chart_rect,
            pane.frame.lane_divider_x,
            pane.frame.candles_right,
            app.active_tab().time_pane().unwrap().frame.area,
        );
        // The panes keep their places in every theme. Inside them Light sizes
        // its axes as TradingView does, so only a return to Dark must give
        // back Dark's exact chart geometry.
        let (first_area, first_time_area) = (current_geometry.0, current_geometry.4);
        let kept = geometry.get_or_insert((source, current_geometry));
        assert_eq!(
            (kept.1.0, kept.1.4),
            (first_area, first_time_area),
            "theme switching must preserve both pane layouts"
        );
        if kept.0 == source {
            assert_eq!(
                kept.1, current_geometry,
                "a theme gives back its own layout"
            );
        }
        let dark = crate::style::ChartStyle::default();
        let circles = regional_circles(app, &output);
        assert!(!circles.is_empty(), "the fixture must paint bubbles");
        let current_bubble_geometry: Vec<_> = circles
            .iter()
            .map(|mesh| {
                (
                    mesh.indices.clone(),
                    mesh.vertices
                        .iter()
                        .map(|vertex| (vertex.pos, vertex.uv))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        // Light's axes reserve their own room, so the plot (and the bubbles
        // in it) may sit differently; a theme always gives back its own.
        let kept = bubble_geometry.get_or_insert_with(|| (source, current_bubble_geometry.clone()));
        if kept.0 == source {
            assert_eq!(
                kept.1, current_bubble_geometry,
                "the slate canvas changes composited colors, never bubble geometry"
            );
        }
        if source == quantick_appearance::DARK {
            assert_eq!(
                dark_circles.get_or_insert_with(|| circles.clone()),
                &circles,
                "returning to Dark restores exact bubble meshes and colors"
            );
        }
        let first_region = output
            .shapes
            .iter()
            .position(
                |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if circles.contains(mesh)),
            )
            .expect("theme switching must preserve the Bookmap bubbles");
        let history = pane
            .frame
            .chart_rect
            .unwrap()
            .egui()
            .with_max_x(pane.frame.candles_right.unwrap());
        assert_candle_parts_beneath_regions(&output, history, dark.candles, first_region);
        let rgba = dark.candles.resolved(true, false).fill.unwrap();
        let color = crate::theme::unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
        assert!(
            painted_bodies(&output, color)
                .iter()
                .any(|(_, body)| area.contains(body.center())),
            "the real canvas must resolve Bookmap style and palette together"
        );
        let theme = app.runtime.appearance.resolved();
        let [r, g, b, _] = theme
            .bookmap()
            .color(quantick_appearance::Token::Canvas)
            .to_array();
        let background = egui::Color32::from_rgb(r, g, b);
        let plot = if theme.dark {
            area
        } else {
            area.with_max_x(pane.frame.price_gutter.unwrap().egui().left())
                .with_max_y(pane.frame.time_strip.unwrap().egui().top())
        };
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.rect == plot && rect.fill == background)));
        let time = app
            .active_tab()
            .time_pane()
            .unwrap()
            .frame
            .area
            .unwrap()
            .egui();
        let rgba = app
            .runtime
            .style
            .candles
            .resolved(true, false)
            .fill
            .unwrap();
        let color = crate::theme::unmultiplied(rgba[0], rgba[1], rgba[2], rgba[3]);
        assert!(
            painted_bodies(&output, color)
                .iter()
                .any(|(_, body)| time.contains(body.center()))
        );
        assert_eq!(
            crate::theme::get(&h.ctx).resolved,
            *theme,
            "Bookmap scope must end before other UI paints"
        );
    }
}

fn assert_candle_parts_beneath_regions(
    output: &egui::FullOutput,
    history: egui::Rect,
    style: crate::style::CandleStyle,
    first_region: usize,
) {
    let colors: Vec<_> = [true, false]
        .into_iter()
        .flat_map(|up| [true, false].map(|forming| style.resolved(up, forming)))
        .collect();
    let color = |[r, g, b, a]: [u8; 4]| crate::theme::unmultiplied(r, g, b, a);
    let mut counts = [0; 3];
    for (index, shape) in output.shapes.iter().enumerate() {
        let part = match &shape.shape {
            egui::Shape::Rect(rect) if history.contains(rect.rect.center()) => {
                if rect.stroke.width > 0.0
                    && colors
                        .iter()
                        .any(|paint| color(paint.outline) == rect.stroke.color)
                {
                    Some(1)
                } else if colors
                    .iter()
                    .any(|paint| paint.fill.map(color) == Some(rect.fill))
                {
                    Some(0)
                } else {
                    None
                }
            }
            egui::Shape::LineSegment { points, stroke }
                if points[0].x == points[1].x
                    && history.contains(points[0])
                    && history.contains(points[1])
                    && colors
                        .iter()
                        .any(|paint| paint.wick.map(color) == Some(stroke.color)) =>
            {
                Some(2)
            }
            _ => None,
        };
        if let Some(part) = part {
            counts[part] += 1;
            assert!(
                index < first_region,
                "every candle part must paint beneath bubbles"
            );
        }
    }
    assert!(
        counts.iter().all(|count| *count > 0),
        "fixture must paint candle fills, outlines and wicks: {counts:?}"
    );
}
