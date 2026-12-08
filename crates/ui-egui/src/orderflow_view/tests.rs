use super::*;
use quantick_layers::OrderflowSwitch;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};
use quantick_orderflow::{BubbleSizeReference, BubbleStyle, ConsumptionMark};

use crate::bubble_presets::{BubblePreset, PresetSource, embedded};
use crate::chart::PriceScale;
use quantick_chart::flow_geometry::ProjectedLayout;
use quantick_orderflow::config::theme::OrderflowRenderStyle;

use crate::scene_painter::EguiRect as _;

impl OrderflowView {
    pub(crate) fn published_capture_grouping_for_test(&self) -> Decimal {
        self.worker.flush();
        self.worker.published_base_grouping()
    }
}

/// Lay the dock tabs out for real, off-screen, so a broken nested layout
/// or a duplicated widget id fails here instead of on the chart. Both tabs
/// are drawn in the same frame: their widget ids must not collide.
#[test]
fn the_bubble_tab_lays_out_every_control() {
    let ctx = egui::Context::default();
    let mut view = OrderflowView::new("BTCUSDT");
    let frame = |view: &mut OrderflowView| {
        ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                view.draw_bubbles_tab(ui, true);
                view.draw_l2_tab(ui);
            });
        })
    };
    // Two frames: the second one re-uses the ids the first allocated.
    frame(&mut view);
    frame(&mut view);

    // Now the conditional branches: fixed size reference (extra field),
    // marks turned off, no trail, and a custom colour instead of the theme.
    view.config.bubbles.size_reference = BubbleSizeReference::Fixed;
    view.config.bubbles.consumption_mark = ConsumptionMark::Front;
    view.config.bubbles.show_impact_ring = false;
    view.config.bubbles.trail_length = 0.0;
    view.config.bubbles.buy_color = Some([1, 2, 3]);
    view.config.bubbles.min_quantity = 5.0;
    frame(&mut view);

    // And with bubbles switched off the controls are disabled, not gone.
    view.config.show_aggressions = false;
    let output = frame(&mut view);
    assert!(
        !output.shapes.is_empty(),
        "the tab must still paint when bubbles are hidden"
    );
}

/// Picking a history cluster window updates the live lane's "Same as
/// history" label in the same frame, not one repaint later: the lane
/// reads the window after the clustering section has drawn.
#[test]
fn the_live_lane_inherits_a_history_cluster_picked_this_frame() {
    fn texts(output: &egui::FullOutput) -> Vec<(String, egui::Pos2)> {
        fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(text) => found.push((
                    text.galley.text().to_owned(),
                    text.visual_bounding_rect().center(),
                )),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, found)),
                _ => {}
            }
        }
        let mut found = Vec::new();
        for clipped in &output.shapes {
            walk(&clipped.shape, &mut found);
        }
        found
    }
    let ctx = egui::Context::default();
    // No open animation: the lane section's body paints the frame it opens.
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut view = OrderflowView::new("BTCUSDT");
    // The bubble controls are disabled while the layer is off.
    view.config.show_aggressions = true;
    view.config.bubble_cluster_ms = 200;
    assert_eq!(view.config.live_lane.cluster_ms, None);
    let frame = |view: &mut OrderflowView, events: Vec<egui::Event>| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 4000.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                view.draw_bubbles_tab(ui, true);
            });
        })
    };
    let button = |position: egui::Pos2, pressed: bool| egui::Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let click = |view: &mut OrderflowView, at: egui::Pos2| {
        frame(view, vec![egui::Event::PointerMoved(at)]);
        frame(view, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(view, vec![egui::Event::PointerMoved(at), button(at, false)])
    };
    let find = |output: &egui::FullOutput, wanted: &str| {
        texts(output)
            .into_iter()
            .filter(|(text, _)| text == wanted)
            .map(|(_, at)| at)
            .collect::<Vec<_>>()
    };

    let output = frame(&mut view, Vec::new());
    let lane_header = find(&output, "LIVE LANE")[0];
    click(&mut view, lane_header);
    let output = frame(&mut view, Vec::new());
    assert!(
        !find(&output, "Same as history · 200 ms").is_empty(),
        "the open lane inherits history's window"
    );
    // The history cluster combo is the section's first control.
    let combo = find(&output, "200 ms")[0];
    click(&mut view, combo);
    let output = frame(&mut view, Vec::new());
    // The popup paints last, so its item is the last "2 s" on screen.
    let item = *find(&output, "2 s")
        .last()
        .expect("the cluster popup is open");
    let output = click(&mut view, item);

    assert_eq!(view.config.bubble_cluster_ms, 2_000);
    assert!(
        !find(&output, "Same as history · 2 s").is_empty(),
        "the click frame already labels the lane with the new window: {:?}",
        texts(&output)
            .into_iter()
            .map(|(text, _)| text)
            .filter(|text| text.starts_with("Same as history"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn presets_apply_only_the_bubble_section() {
    use quantick_orderflow::LiveLaneStyle;
    let mut view = OrderflowView::new("BTCUSDT");
    let before = view.config.clone();
    let mut presets = embedded();
    presets.upsert(BubblePreset {
        palette: quantick_orderflow::config::theme::PaletteChoice::Inherited,
        name: "wide".to_owned(),
        tick_bubbles: None,
        cluster_ms: 100,
        dust_merge_ms: 3_000,
        candle_summary: true,
        overlap_merge: false,
        volume_dot_full_quantity: 1_000.0,
        volume_dot_auto_full: false,
        volume_dot_ignore_opening_burst_in_scale: false,
        region_rows: 3,
        region_ms: 2_000,
        bubbles: BubbleStyle {
            max_radius: 42.0,
            side_offset: 8.0,
            ..BubbleStyle::default()
        },
        live_lane: LiveLaneStyle {
            width_share: 0.5,
            window: LaneWindow::Auto { zoom: 2.0 },
            cluster_ms: Some(50),
            radius_scale: 1.6,
            show_marks: true,
            enabled: true,
            show_depth: true,
            show_aggressions: true,
            native_tape: false,
            depth_time_averaging: false,
            forward_book_preview: false,
            bbo_lines: true,
            stable_size: false,
            tape_only: false,
            fold_market_closed: true,
            market_hold: Default::default(),
            old_tape_fold: Default::default(),
            drag_close: None,
        },
    });
    view.look = BubbleLook::open(
        (presets, PresetSource::Embedded, None),
        &mut HeatmapConfig::default(),
    );
    assert!(view.apply_preset("wide", false), "a stored name applies");
    assert_eq!(view.config.bubbles.max_radius, 42.0);
    assert_eq!(view.config.bubble_cluster_ms, 100);
    assert_eq!(view.config.bubble_dust_merge_ms, 3_000);
    assert!(view.config.bubble_candle_summary);
    assert_eq!(view.config.live_lane.width_share, 0.5);
    assert_eq!(view.config.live_lane.window, LaneWindow::Auto { zoom: 2.0 });
    assert_eq!(view.config.live_lane.cluster_ms, Some(50));
    assert_eq!(view.look.look_name(), "wide");
    assert_eq!(view.look.name_draft(), "wide");
    // Untouched: the layer switch, retention, grouping, gamma, capture bucket.
    assert_eq!(view.config.show_aggressions, before.show_aggressions);
    assert_eq!(view.config.retention_ms, before.retention_ms);
    assert_eq!(view.config.display_grouping, before.display_grouping);
    assert_eq!(view.config.gamma, before.gamma);
    assert_eq!(view.config.price_grouping, before.price_grouping);

    // An unknown name changes nothing at all, and says so.
    let after = view.config.clone();
    assert!(!view.apply_preset("nope", false));
    assert_eq!(view.config, after);
    assert_eq!(view.look.look_name(), "wide");
}

fn snapshot_event(generation: u64) -> DepthEvent {
    DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation,
        observed_at_ms: 1_100,
        effective_at_ms: 999,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(5)).unwrap()],
            vec![BookLevel::new(Decimal::from(101), Decimal::from(6)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1000,
            },
        ),
    }
}

fn bar(open_time: i64, close_time: i64) -> Bar {
    Bar {
        open_time,
        close_time,
        open: Decimal::from(100),
        high: Decimal::from(102),
        low: Decimal::from(98),
        close: Decimal::from(101),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

fn visible_timeline(bars: &[Bar]) -> VisibleBarTimeline<'_> {
    VisibleBarTimeline::new(0, 0, bars, None)
}

#[test]
fn semantic_pointer_resolves_the_same_heat_cell_the_renderer_projects() {
    let mut view = OrderflowView::new("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    view.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_050,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
    );
    view.flush_for_test();
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
    );

    let frame = view.published.frame.as_deref().expect("published frame");
    // The candles' band: the lane is zero pixels wide here, so its bands
    // (appended after the candles' by the live half) are never painted.
    let lane_x = (frame.slot_count as f64 - 1.0) / frame.slot_count as f64;
    let cell = frame
        .projection
        .cells
        .iter()
        .rev()
        .find(|cell| cell.x0 < lane_x)
        .expect("one displayed cell");
    let chart = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1_000.0, 600.0));
    let viewport = Viewport::new();
    let layout = ProjectedLayout::new(
        crate::scene_painter::flow_rect(chart),
        &viewport,
        1,
        frame.first_bar_index,
        frame.slot_count,
        0.0,
    );
    let style =
        OrderflowRenderStyle::from_config(&view.config, egui::Color32::TRANSPARENT.to_array());
    let position = layout
        .heat_cell_rect(cell, style.min_cell_height, true)
        .egui()
        .center();

    let hit = view
        .control_flow_cell_at(chart, &viewport, 1, chart.right(), false, position)
        .expect("the painted cell is semantically resolved");
    assert_eq!(hit.generation, cell.generation);
    assert_eq!(hit.side, cell.side);
    assert_eq!(hit.price_bucket, cell.price_bucket);
    assert_eq!(hit.quantity, cell.quantity);
    assert_eq!(hit.start_slot, 0);
    assert_eq!(hit.end_slot_exclusive, 1);
    assert!(!hit.live_lane);
}

#[test]
fn forward_current_book_preview_pointer_keeps_exact_quantity_and_orientation() {
    // A lane that asks for it previews the current book in the strip,
    // with depth averaging on or off.
    for (native, averaging) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut view = OrderflowView::new("BTCUSDT");
        view.edit_config(|config| {
            config.live_lane.depth_time_averaging = averaging;
            config.live_lane.forward_book_preview = true;
            config.live_lane.native_tape = native;
        });

        view.set_enabled(true, 10);
        view.handle_depth_event(snapshot_event(10));
        view.set_replay_clock_at(1_100, Some(1_100), None);
        let bars = [bar(900, 1_100)];
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
        );
        view.flush_for_test();
        view.project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
        );
        let frame = view.published.frame.as_ref().unwrap();
        let cell = frame
            .projection
            .cells
            .iter()
            .find(|cell| cell.current_book && cell.side == quantick_orderflow::RestingSide::Bid)
            .unwrap();
        let chart = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_000.0, 600.0));
        let mut viewport = Viewport::new();
        viewport.pan_pixels(-160.0, 1);
        for inverted in [false, true] {
            let layout = ProjectedLayout::new(
                crate::scene_painter::flow_rect(chart),
                &viewport,
                1,
                frame.first_bar_index,
                frame.slot_count,
                300.0,
            )
            .with_inverted(inverted);
            let position = layout
                .current_book_preview_rect(cell.y0, cell.y1)
                .egui()
                .center();
            let hit = view
                .control_flow_cell_at(chart, &viewport, 1, 700.0, inverted, position)
                .unwrap();
            assert!(hit.current_book_preview, "averaging {averaging}");
            assert!(!hit.time_averaged);
            assert!(!hit.carried, "a current book is never a carry");
            assert_eq!(hit.quantity, Decimal::from(5));
            assert_eq!(hit.generation, 10);
            assert_eq!(hit.side, cell.side);
            assert_eq!(hit.current_book_source, frame.projection.current_book);
        }
    }
}

/// The cursor reads the strip the painter drew: once the pane's clock is
/// past the current book's carry, neither the paint nor the readback
/// shows the preview, before the worker republishes anything.
#[test]
fn the_pointer_and_the_paint_agree_on_a_current_book_gone_stale() {
    for averaging in [false, true] {
        let mut view = OrderflowView::new("BTCUSDT");
        view.edit_config(|config| {
            config.live_lane.depth_time_averaging = averaging;
            config.live_lane.forward_book_preview = true;
        });
        view.set_enabled(true, 10);
        view.handle_depth_event(snapshot_event(10));
        view.set_replay_clock_at(1_100, Some(1_100), None);
        let bars = [bar(900, 1_100)];
        let project = |view: &mut OrderflowView| {
            let timeline = visible_timeline(&bars);
            view.project_visible(timeline, true, true, None, (98.0, 102.0), None)
        };
        project(&mut view);
        view.flush_for_test();
        let chart = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1_000.0, 600.0));
        let mut viewport = Viewport::new();
        viewport.pan_pixels(-160.0, 1);
        // Whether the painter previewed the book in the strip, read from
        // its caption (the fill and the caption follow the same verdict;
        // this one-level book is too thin to tint), and whether the cursor
        // over a current row's strip reads a preview.
        let strip = |view: &OrderflowView, frame: &quantick_orderflow::engine::VisibleOrderflow| {
            let cell = frame
                .projection
                .cells
                .iter()
                .find(|cell| cell.current_book)
                .expect("a current row");
            let layout = ProjectedLayout::new(
                crate::scene_painter::flow_rect(chart),
                &viewport,
                1,
                frame.first_bar_index,
                frame.slot_count,
                300.0,
            );
            let preview = layout.current_book_preview_rect(cell.y0, cell.y1).egui();
            assert!(preview.is_positive());
            let output = egui::Context::default().run(egui::RawInput::default(), |ctx| {
                let painter = ctx.layer_painter(egui::LayerId::background());
                let background = egui::Color32::BLACK;
                view.draw_background(
                    &painter, chart, &viewport, 1, frame, background, 300.0, false,
                );
            });
            let painted = format!("{:?}", output.shapes).contains("Current book preview");
            let read = view
                .control_flow_cell_at(chart, &viewport, 1, 700.0, false, preview.center())
                .is_some_and(|hit| hit.current_book_preview);
            (painted, read)
        };

        let live = project(&mut view).expect("published frame");
        assert!(live.current_book_live);
        assert_eq!(strip(&view, &live), (true, true), "averaging {averaging}");

        let stale_ms = 1_100 + quantick_orderflow::projection::BOOK_CARRY_MAX_MS + 1_000;
        view.set_replay_clock_at(stale_ms, Some(1_100), None);
        let stale = project(&mut view).expect("the same publication, drawn stale");
        assert!(!stale.current_book_live);
        assert_eq!(
            strip(&view, &stale),
            (false, false),
            "averaging {averaging}: the cursor reads the strip the painter drew"
        );
    }
}

impl OrderflowView {
    /// Open on `loaded`, as a launch does, without a process-global presets file.
    pub(crate) fn open_look_for_test(&mut self, loaded: LoadedPresets) {
        self.look = BubbleLook::open(loaded, &mut self.config);
    }
}

/// Wiring: the strip `strip_scene` lays out paints into its own rect, and a
/// published book reaches it (no "no book" caption). The look is pinned by
/// `quantick_chart::live_strip`'s own tests.
#[test]
fn the_live_strip_paints_into_its_rect() {
    let ctx = egui::Context::default();
    let mut view = OrderflowView::new("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    view.flush_for_test();
    let strip = egui::Rect::from_min_max(egui::pos2(300.0, 20.0), egui::pos2(384.0, 420.0));
    let scale = PriceScale::from_range(95.0, 105.0, strip.top(), strip.bottom());
    // A bare painter, so every shape out is one the strip painted.
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        let painter = egui::Painter::new(ctx.clone(), egui::LayerId::background(), strip);
        let background = egui::Color32::BLACK;
        view.draw_live_strip(&painter, strip, &scale, background, Some(0), None);
    });
    let shapes: Vec<_> = output.shapes.iter().map(|clipped| &clipped.shape).collect();
    assert!(!shapes.is_empty());
    for shape in shapes {
        assert!(
            !matches!(shape, egui::Shape::Text(_)),
            "a book is published"
        );
        let bounds = shape.visual_bounding_rect();
        assert!(strip.expand(1.0).contains_rect(bounds), "{bounds:?}");
    }
}

/// The canvas's key is chrome about the canvas, not a tail of the
/// bubbles: it names the depth layers too. It draws in a pass of its own,
/// so hiding the bubbles leaves it standing, and the trader can silence it
/// from the canvas's right-click menu without touching a single layer.
#[test]
fn the_legend_draws_on_its_own_pass_and_the_trader_can_silence_it() {
    let ctx = egui::Context::default();
    let viewport = Viewport::new();
    let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(800.0, 400.0));
    let mut view = OrderflowView::new("BTCUSDT");
    view.set_enabled(true, 10);
    view.handle_depth_event(snapshot_event(10));
    view.flush_for_test();
    let bars = [bar(900, 1_100)];
    view.project_visible(
        visible_timeline(&bars),
        true,
        true,
        None,
        (98.0, 102.0),
        None,
    );
    view.flush_for_test();
    let frame = view
        .project_visible(
            visible_timeline(&bars),
            true,
            true,
            None,
            (98.0, 102.0),
            None,
        )
        .expect("published frame");

    let text_of = |view: &OrderflowView, legend: bool| {
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if legend {
                    view.draw_legend(
                        ui.painter(),
                        rect,
                        &viewport,
                        1,
                        &frame,
                        egui::Color32::BLACK,
                        0.0,
                        quantick_orderflow::config::theme::LEGEND_HEADER_CLEARANCE_PX,
                        None,
                    );
                } else {
                    view.draw_aggressions(
                        ui.painter(),
                        rect,
                        &viewport,
                        1,
                        &frame,
                        egui::Color32::BLACK,
                        0.0,
                        false,
                        (90.0, 110.0),
                        true,
                    );
                }
            });
        });
        let mut text = String::new();
        for shape in output.shapes {
            if let egui::epaint::Shape::Text(galley) = shape.shape {
                text.push_str(galley.galley.text());
                text.push(' ');
            }
        }
        text
    };

    // The bubble pass writes no key…
    assert!(
        !text_of(&view, false).contains("liquidity"),
        "the bubbles must not carry the legend on their back"
    );
    // …the key's own pass does, with the bubble layer off.
    view.switch_layer(OrderflowSwitch::Bubbles, false);
    assert!(
        text_of(&view, true).contains("liquidity"),
        "the key stands with the bubbles hidden"
    );
    // And the right-click switch silences it outright.
    view.switch_layer(OrderflowSwitch::Legend, false);
    assert!(!view.legend_visible());
    assert!(
        text_of(&view, true).is_empty(),
        "a silenced key draws no text at all"
    );
}
