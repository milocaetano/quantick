use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::theme;
use crate::toolrail::ToolRailExt as _;
mod pane_model_tests;

// The `pane.rs` unit tests, moved out of the file so a session opening
// `pane.rs` to change one gesture no longer reads 2,700 lines of tests it
// did not ask for. They stay a child module of `crate::pane` rather than
// moving to `crates/ui-egui/tests/`: a child sees its ancestor's private items,
// so the move costs no widened visibility in production code, and the one
// `use super::*` below is the same line the module had inline.

use crate::drawings::StyleColor32;
use eframe::egui;
use quantick_session::pane_stack::TabPane;
use rust_decimal::Decimal;

use quantick_chart_interaction::pane_ask::PaneAsk;
use quantick_layers::{ChartLayer, LayerActions};

use crate::bands;
use crate::chart::PriceScale;
use crate::orderflow_view::OrderflowView;
use crate::plot_area::PlotAreas;
use crate::state::BarSpec;
use crate::toolrail::Tool;
use quantick_chart::indicator_session::SlotId;
use quantick_chart::indicator_views::PaneSizing;

use super::*;
use crate::drawings;
use crate::indicators::{pane_disclosure_rect, pane_header_rect};
use crate::plot_area::split_time_strip;
use crate::scene_painter::EguiRect as _;
use quantick_drawings::{ChartPoint, DrawingBand};

mod menu_intent_tests;
mod native_split_tests;
mod tape_only_tests;

mod axis_and_price_tags;
mod double_click_settings;
mod stage_order_characterization;
mod tape_grid_and_footprint;

/// Everything one draw call put on the canvas, as text.
fn painted(draw: impl Fn(&egui::Painter)) -> String {
    let ctx = egui::Context::default();
    let output = ctx.test_pass(egui::RawInput::default(), |ctx| {
        draw(&ctx.layer_painter(egui::LayerId::background()));
    });
    format!("{:?}", output.shapes)
}

/// The fixture tape's first print.
const TAPE_START_MS: i64 = 1_700_000_000_000;

/// One print of that tape: a second apart, flat at a hundred.
fn print_at(index: u64) -> quantick_engine::Trade {
    use rust_decimal::Decimal;
    quantick_engine::Trade {
        agg_id: index,
        timestamp_ms: TAPE_START_MS + index as i64 * 1_000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: quantick_engine::Side::Buy,
    }
}

/// A pane holding `count` of those prints, `per_bar` of them to a bar.
fn pane_of_prints(count: u64, per_bar: u64) -> ChartPane {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(per_bar), "TESTUSDT".to_owned());
    let trades: Vec<_> = (0..count).map(print_at).collect();
    pane.ingest_backfill(&trades);
    pane
}

fn pane_with_indicator(kind: &str, columns: Vec<Vec<f64>>) -> ChartPane {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    add_indicator_view(&mut pane, kind, columns);
    pane
}

fn add_indicator_view(pane: &mut ChartPane, kind: &str, columns: Vec<Vec<f64>>) -> SlotId {
    let slot = pane.indicators.allocate_slot(kind);
    let descriptor = quantick_indicators::IndicatorDescriptor {
        title: kind.to_owned(),
        short_title: None,
        overlay: false,
        plots: (0..columns.len().max(1))
            .map(|i| quantick_indicators::PlotSpec {
                id: quantick_indicators::PlotId::new(i),
                title: format!("p{i}"),
                style: quantick_indicators::PlotStyle::Line,
                base_color: quantick_indicators::Rgba8::opaque(255, 255, 255),
                width: 1.0,
                offset: 0,
                marker: None,
            })
            .collect(),
        fills: Vec::new(),
        inputs: Vec::new(),
    };
    pane.indicators
        .apply(crate::indicator_event_fixture::rebuilt(
            slot, descriptor, columns,
        ));
    slot
}

fn test_areas(pane: &ChartPane, rect: egui::Rect) -> PlotAreas {
    pane.plot_areas(rect, quantick_stores::config::FeedCapabilities::none())
}

const TEST_PLOT: egui::Rect = egui::Rect {
    min: egui::Pos2 { x: 0.0, y: 0.0 },
    max: egui::Pos2 {
        x: 1_000.0,
        y: 700.0,
    },
};

/// Build a pane holding one *overlay* indicator, with the projection a
/// frame would have cached, so the pick can be asked where its line is.
fn pane_with_overlay(values: Vec<f64>) -> ChartPane {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    // Plot rows map 1:1 onto bar slots, so the fixture needs the bars the
    // columns describe — without them the x mapping has nothing to place
    // the curve on, which is exactly what a chart before its first bar is.
    pane.series.history_prefix = (0..values.len())
        .map(|_| quantick_engine::Bar {
            open_time: 0,
            close_time: 0,
            open: rust_decimal::Decimal::ONE,
            high: rust_decimal::Decimal::ONE,
            low: rust_decimal::Decimal::ONE,
            close: rust_decimal::Decimal::ONE,
            buy_volume: rust_decimal::Decimal::ZERO,
            sell_volume: rust_decimal::Decimal::ZERO,
            trade_count: 1,
        })
        .collect();
    let slot = pane.indicators.allocate_slot("native.ema");
    let descriptor = quantick_indicators::IndicatorDescriptor {
        title: "EMA(9)".to_owned(),
        short_title: None,
        overlay: true,
        plots: vec![quantick_indicators::PlotSpec {
            id: quantick_indicators::PlotId::new(0),
            title: "ema".to_owned(),
            style: quantick_indicators::PlotStyle::Line,
            base_color: quantick_indicators::Rgba8::opaque(255, 255, 255),
            width: 1.0,
            offset: 0,
            marker: None,
        }],
        fills: Vec::new(),
        inputs: Vec::new(),
    };
    pane.indicators
        .apply(crate::indicator_event_fixture::rebuilt(
            slot,
            descriptor,
            vec![values],
        ));
    pane.frame.chart_area = Some(crate::scene_painter::pixel_rect(TEST_PLOT));
    pane.frame.chart_top = TEST_PLOT.top();
    pane.frame.chart_height = TEST_PLOT.height();
    pane.frame.auto_range = Some((0.0, 100.0));
    pane
}

/// A pane holding `count` closed bars, each opening one minute after the
/// last — so a test can ask what time a slot is and get an answer that
/// could only have come from that slot.
fn pane_with_timed_bars(count: usize) -> ChartPane {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    pane.series.history_prefix = (0..count)
        .map(|index| quantick_engine::Bar {
            open_time: BAR_ZERO_MS + index as i64 * 60_000,
            close_time: BAR_ZERO_MS + index as i64 * 60_000 + 59_999,
            open: rust_decimal::Decimal::ONE,
            high: rust_decimal::Decimal::TWO,
            low: rust_decimal::Decimal::ONE,
            close: rust_decimal::Decimal::TWO,
            buy_volume: rust_decimal::Decimal::ZERO,
            sell_volume: rust_decimal::Decimal::ZERO,
            trade_count: 1,
        })
        .collect();
    pane.frame.chart_area = Some(crate::scene_painter::pixel_rect(TEST_PLOT));
    pane.frame.chart_top = TEST_PLOT.top();
    pane.frame.chart_height = TEST_PLOT.height();
    pane.frame.auto_range = Some((0.0, 100.0));
    pane
}

/// When the fixture's first bar opened. An arbitrary instant, named once
/// so a failure prints a difference rather than two magic numbers.
const BAR_ZERO_MS: i64 = 1_700_000_000_000;

/// Drive `handle_navigation` for one frame with the given pointer events,
/// Drive `handle_navigation` for one frame with the given pointer events,
/// and hand back whatever settings request the gestures raised.
///
/// The pane's input pass needs a whole `PaneChrome` — the tool rail, the
/// preset store, the style, the simulator, the layer sink — which is why
/// none of these gestures had an end-to-end test before: there was nothing
/// to build one on. Everything here is a real default, and the preset store
/// is pointed at a path that does not exist, so the fixture reads nothing
/// off the developer's disk.
fn drive_navigation(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    area: egui::Rect,
    events: Vec<egui::Event>,
) -> Option<SlotId> {
    drive_navigation_asking(pane, ctx, area, events).0
}

/// [`drive_navigation`], also answering what else the frame asked the window
/// and the layer writes it left.
fn drive_navigation_asking(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    area: egui::Rect,
    events: Vec<egui::Event>,
) -> (Option<SlotId>, Vec<PaneAsk>, LayerActions) {
    let mut toolrail = crate::toolrail::ToolRail::new_rail();
    let presets = quantick_drawings::presets::PresetStore::load_from(
        crate::scratch::thread_dir("pane-presets").join("no-such.toml"),
    );
    let mut begin_text_edit = false;
    let style = crate::style::ChartStyle::default();
    let mut paper = crate::paper_trading::PaperTrading::new();
    let footprint = quantick_stores::footprint_config::FootprintConfig::default();
    let mut layers = quantick_layers::LayerActions::default();
    let mut drawing_chrome = crate::surfaces::drawing_chrome::new_owner();
    let mut strategies = crate::strategy_anchors::TabStrategies::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            area.size() + egui::vec2(area.left(), area.top()),
        )),
        events,
        ..egui::RawInput::default()
    };
    let _ = ctx.test_pass(input, |ctx| {
        egui::CentralPanel::default().show_in_root(ctx, |ui| {
            let mut chrome = PaneChrome {
                market: &mut quantick_stores::market_settings::MarketSettingsStore::beside(
                    std::path::Path::new("fixture.toml"),
                ),
                tab: 1,
                side: PaneSide::Flow,
                toolrail: &mut toolrail,
                presets: &presets,
                drawing_chrome: &mut drawing_chrome,
                begin_text_edit: &mut begin_text_edit,
                style: &style,
                tz: quantick_engine::civil::TzOffset::default(),
                feed_gaps: &[],
                paper: &mut paper,
                strategies: &mut strategies,
                paper_takes_input: false,
                paper_hud_here: false,
                shared_pick: None,
                shared: SharedInteraction::default(),
                capabilities: quantick_stores::config::FeedCapabilities::none(),
                side_inferred: false,
                price_tag: quantick_chart::bar_progress::TagProgress {
                    on: true,
                    clock_ms: None,
                },
                footprint: &footprint,
                layers: &mut layers,
            };
            pane.handle_navigation(ui, area, &mut chrome);
        });
    });
    let asks = pane.model.take_asks();
    let settings = asks.iter().find_map(|ask| match ask {
        PaneAsk::IndicatorSettings(slot) => Some(SlotId(*slot)),
        _ => None,
    });
    (settings, asks, layers)
}

/// Build a whole `PaneChrome` with `tool` armed and hand it to `body`.
///
/// The pane's input and draw passes both want one — the tool rail, the
/// preset store, the style, the simulator, the layer sink — and every
/// field here is a real default. The preset store is pointed at a path
/// that does not exist, so the fixture reads nothing off the developer's
/// disk.
fn with_chrome<R>(tool: Tool, body: impl FnOnce(&mut PaneChrome<'_>) -> R) -> R {
    with_chrome_over(tool, &mut Default::default(), body)
}

/// [`with_chrome`] over the tab strategies `strategies`, for a test that
/// arms, reads or drives them across frames.
fn with_chrome_over<R>(
    tool: Tool,
    strategies: &mut crate::strategy_anchors::TabStrategies,
    body: impl FnOnce(&mut PaneChrome<'_>) -> R,
) -> R {
    let mut toolrail = crate::toolrail::ToolRail::new_rail();
    toolrail.arm(tool);
    let presets = quantick_drawings::presets::PresetStore::load_from(
        crate::scratch::thread_dir("pane-presets").join("no-such.toml"),
    );
    let mut begin_text_edit = false;
    let style = crate::style::ChartStyle::default();
    let mut paper = crate::paper_trading::PaperTrading::new();
    let footprint = quantick_stores::footprint_config::FootprintConfig::default();
    let mut layers = quantick_layers::LayerActions::default();
    let mut drawing_chrome = crate::surfaces::drawing_chrome::new_owner();
    body(&mut PaneChrome {
        market: &mut quantick_stores::market_settings::MarketSettingsStore::beside(
            std::path::Path::new("fixture.toml"),
        ),
        tab: 1,
        side: PaneSide::Flow,
        toolrail: &mut toolrail,
        presets: &presets,
        drawing_chrome: &mut drawing_chrome,
        begin_text_edit: &mut begin_text_edit,
        style: &style,
        tz: quantick_engine::civil::TzOffset::default(),
        feed_gaps: &[],
        paper: &mut paper,
        strategies,
        paper_takes_input: false,
        paper_hud_here: false,
        shared_pick: None,
        shared: SharedInteraction::default(),
        capabilities: quantick_stores::config::FeedCapabilities::none(),
        side_inferred: false,
        price_tag: Default::default(),
        footprint: &footprint,
        layers: &mut layers,
    })
}

/// Run `paint` with that chrome and hand back everything it put on the
/// canvas.
fn painted_with_tool(
    pane: &ChartPane,
    tool: Tool,
    paint: impl Fn(&ChartPane, &egui::Painter, &PaneChrome<'_>),
) -> String {
    with_chrome(tool, |chrome| {
        painted(|painter| paint(pane, painter, chrome))
    })
}

/// Every level the pane would write on the price axis this frame.
/// Every level the pane would write on the price axis this frame.
fn axis_levels_of(pane: &ChartPane, scale: &PriceScale) -> Vec<PriceAxisLevel> {
    let mut levels = Vec::new();
    price_axis::price_axis_levels(
        &pane.drawing_projection(),
        &pane.drawings,
        TEST_PLOT,
        TEST_PLOT.right(),
        pane.slots(),
        scale,
        &mut levels,
    );
    levels
}

fn test_scale() -> PriceScale {
    PriceScale::from_range(100.0, 200.0, TEST_PLOT.top(), TEST_PLOT.bottom())
}

/// A right-click at `pos`, driven through the pane's own input pass, and
/// A right-click at `pos`, driven through the pane's own input pass, and
/// one more frame for the menu it opened to draw itself.
fn right_click_menu(pane: &mut ChartPane, ctx: &egui::Context, pos: egui::Pos2) {
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::default(),
            },
        ];
        let _ = drive_navigation(pane, ctx, TEST_PLOT, events);
    }
    // The frame the open menu is laid out on.
    let _ = drive_navigation(pane, ctx, TEST_PLOT, Vec::new());
}

/// A double click at `pos`, as two press/release pairs in two frames —
/// A double click at `pos`, as two press/release pairs in two frames —
/// egui reports the second as `double_clicked`.
fn double_click_at(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    area: egui::Rect,
    pos: egui::Pos2,
) -> Option<SlotId> {
    double_click_asking(pane, ctx, area, pos).0
}

/// [`double_click_at`], also answering whether it asked for the chart
/// settings.
fn double_click_asking(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    area: egui::Rect,
    pos: egui::Pos2,
) -> (Option<SlotId>, bool) {
    let (mut request, mut chart_settings) = (None, false);
    for pressed in [true, false, true, false] {
        let (asked, asks, _) = drive_navigation_asking(pane, ctx, area, press_at(pos, pressed));
        request = asked.or(request);
        chart_settings |= asks.contains(&PaneAsk::ChartSettings);
    }
    (request, chart_settings)
}

/// One frame's primary press or release at `pos`.
fn press_at(pos: egui::Pos2, pressed: bool) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        },
    ]
}

/// One press and release at `pos`, far enough apart in frames that egui
/// reports a plain click rather than half of a double one.
fn single_click_at(pane: &mut ChartPane, ctx: &egui::Context, area: egui::Rect, pos: egui::Pos2) {
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::default(),
            },
        ];
        let _ = drive_navigation(pane, ctx, area, events);
    }
    // Idle frames, so the next click is not read as a double.
    for _ in 0..30 {
        let _ = drive_navigation(pane, ctx, area, Vec::new());
    }
}

/// Drag horizontally across `from`, over three frames: press, move,
/// release. egui reads a drag from the movement *between* frames, so a
/// single frame carrying both the press and the move reports no delta.
fn drag_across(
    pane: &mut ChartPane,
    ctx: &egui::Context,
    area: egui::Rect,
    from: egui::Pos2,
    dx: f32,
) {
    let to = from + egui::vec2(dx, 0.0);
    // The pointer arrives first: a widget only takes a press it can see
    // the pointer over, and the press in the same frame as the move is
    // read against last frame's position.
    let _ = drive_navigation(pane, ctx, area, vec![egui::Event::PointerMoved(from)]);
    let _ = drive_navigation(
        pane,
        ctx,
        area,
        vec![egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::default(),
        }],
    );
    let _ = drive_navigation(pane, ctx, area, vec![egui::Event::PointerMoved(to)]);
    let _ = drive_navigation(
        pane,
        ctx,
        area,
        vec![egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::default(),
        }],
    );
}

fn g6_badge_pane() -> (ChartPane, crate::strategy_anchors::StrategyAnchors) {
    let mut pane = ChartPane::flow(1, BarSpec::Tick(50), "TESTUSDT".to_owned());
    let rectangle = quantick_drawings::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == quantick_drawings::RECTANGLE_TOOL_ID)
        .unwrap();
    pane.drawings.place(rectangle, ChartPoint::at(90.0, 100.0));
    pane.drawings.place(rectangle, ChartPoint::at(95.0, 110.0));
    pane.drawings.items_mut()[0]
        .style
        .set_color32(egui::Color32::from_rgb(11, 77, 143));
    pane.drawings.select(None);
    let id = pane.drawings.items()[0].id;
    let instance = crate::strategy_anchors::AnchoredInstance {
        drawing: id,
        preset: "G6-anchored".to_owned(),
        spec: quantick_strategy::presets::StoredPreset::starting_point(quantick_engine::Side::Sell),
        armed: quantick_strategy::ArmedStrategy::new(
            quantick_strategy::StrategyParams {
                side: quantick_engine::Side::Sell,
                quantity: rust_decimal::Decimal::ONE,
                tp_mult: rust_decimal::Decimal::ONE,
                sl_mult: rust_decimal::Decimal::ONE,
                rearm: quantick_strategy::Rearm::OneShot,
                on_break: quantick_strategy::BreakPolicy::Ignore,
                execution: quantick_strategy::Execution::Paper,
                bracket: None,
            },
            Box::new(quantick_strategy::ForceTrigger::new(
                quantick_strategy::ForceParams::default_band(),
            )),
        ),
        alarm: None,
        cue: quantick_strategy::sound::Cue::default(),
        mark: crate::strategy_anchors::AlarmMark::Quiet,
    };
    let mut anchors = crate::strategy_anchors::StrategyAnchors::default();
    anchors.arm(instance);
    (pane, anchors)
}
fn g6_badge_band(top: f32) -> bands::Band {
    let rect = egui::Rect::from_min_max(egui::pos2(10.0, top), egui::pos2(400.0, top + 200.0));
    bands::Band {
        key: DrawingBand::Price,
        rect: drawings::px_rect(rect),
        scale: Some(PriceScale::from_range(
            90.0,
            120.0,
            rect.top(),
            rect.bottom(),
        )),
        label: "price".into(),
        refusal: None,
    }
}
fn g6_badge_output(
    (pane, anchors): (&ChartPane, &crate::strategy_anchors::StrategyAnchors),
    band: &bands::Band,
    pass: DrawPass,
) -> egui::FullOutput {
    egui::Context::default().test_pass(egui::RawInput::default(), |ctx| {
        crate::pane::render_registry::DrawingPass {
            painter: &ctx.layer_painter(egui::LayerId::background()),
            band,
            band_index: 0,
            drawings: &pane.drawings,
            projection: pane.drawing_projection(),
            history_right: 400.0,
            total: 100,
            pass,
            content_editing: pane.gestures.content_editing,
            hover: pane.gestures.hover,
        }
        .paint(pane.layer_renderers, anchors, pane.closed_slots());
    })
}
