//! The bubble pass of one pane: the tape beside the candles, the dots left on
//! the candles when no tape stands beside them, and the quiet candle dots.

use std::cell::RefCell;
use std::fmt::Write as _;

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::{ResolvedTheme, Token};
use quantick_chart::candle_scene::candle_aggression_prims;
use quantick_chart::flow_geometry::{FlowRect, ProjectedLayout};
use quantick_chart::flow_scene::pane::{BubblePass, TapeMemory, bubble_layers, painted_bubbles};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, SettledAge};
use quantick_orderflow::kept_screen::KeptScreen;
use quantick_orderflow::projection::{
    CandleDotGrid, CandleDotView, CandleGroupMemory, RunnerStopped, TapeDotMemory, TapeRebuild,
    TapeRebuildRunner, TapeRebuilds, project_candle_dots,
};
use quantick_orderflow::{
    DotRungMemory, HeatmapConfig, PaneGeometry, PriceWindow, lane_bars, reserved_span_ms,
};

use super::{HEIGHT, Market, camera, fit, log_exact, scale, total, write_prims};

const WIDTH: f32 = 1_000.0;
const LANE: f32 = 350.0;

/// No thread to hand a rebuild to: the frame that needs one does it.
struct InFrame;

impl TapeRebuildRunner for InFrame {
    fn start(&mut self, _: u64, rebuild: TapeRebuild) -> Result<(), Box<TapeRebuild>> {
        Err(Box::new(rebuild))
    }
    fn finished(&mut self) -> Result<Option<(u64, TapeDotMemory)>, RunnerStopped> {
        Ok(None)
    }
}

/// `config`'s bubble pass over `market` on each of its bars, with the tape
/// beside the candles at three zooms and without it at one.
pub fn draw(out: &mut String, name: &str, config: &HeatmapConfig, market: &Market) {
    for (index, bars) in market.bars.iter().enumerate() {
        for (lane, px_per_bar, window) in [
            (true, 20.0, 1.0),
            (true, 60.0, 0.4),
            (true, 60.0, 3.0),
            (false, 60.0, 1.0),
        ] {
            let mut config = config.clone();
            config.live_lane.enabled = lane;
            // Tick bars draw their candles' executions in FLOW, never here.
            let pass = Pass {
                config: &config,
                px_per_bar,
                price_zoom: window,
                tick: index == 0,
            };
            let case = format!(
                "tape {name:?} {} {bars} lane={lane} px_per_bar={px_per_bar} price_zoom={window}",
                market.name
            );
            pass.draw(out, &case, market, bars);
        }
    }
}

struct Pass<'a> {
    config: &'a HeatmapConfig,
    px_per_bar: f32,
    /// The axis's span times this, around its middle.
    price_zoom: f64,
    tick: bool,
}

impl Pass<'_> {
    fn draw(&self, out: &mut String, case: &str, market: &Market, bars: &str) {
        let state = market.chart(bars);
        let config = self.config;
        let lane_px = if config.live_lane.enabled { LANE } else { 0.0 };
        let (total, viewport) = (total(&state), camera(self.px_per_bar));
        let (start, end) = viewport.visible_range(WIDTH - lane_px, total);
        let (low, high) = fit(&state, start..end);
        let (middle, half) = ((low + high) / 2.0, (high - low) / 2.0 * self.price_zoom);
        let range = (middle - half, middle + half);

        let mut engine = BookEngine::new(market.name);
        engine.apply_visual_config(config.clone());
        let step = state.tape_price_step().expect("a price step");
        engine.size_from_tape(step, state.tape_reference_price());
        for trade in market.trades() {
            engine.record_trade(&trade);
        }
        let mut config = config.clone();
        config.price_grouping = step;
        let (closed, partial) = (state.bars(), state.partial());
        let reference_ms = reserved_span_ms(closed);
        let window_ms = config.lane_window_ms(reference_ms);
        let mut rungs = DotRungMemory::default();
        let geometry = PaneGeometry {
            px_per_bar: self.px_per_bar,
            lane_width_px: lane_px,
            lane_window_ms: window_ms,
            height_px: HEIGHT,
            lane_bars: lane_bars(closed, partial, window_ms),
        };
        let dot_zoom = Some(rungs.choose(geometry, &config, range, None));
        let now_ms = market.trades().last().expect("prints").timestamp_ms + 250;
        let last = end.min(closed.len());
        let request = ProjectionRequest {
            timeline_revision: state.timeline_revision(),
            first_bar_index: start,
            zoom_slots: 0,
            closed: closed[start.min(last)..last].to_vec(),
            partial: partial.filter(|_| end == total).cloned(),
            lane: lane_px > 0.0,
            on_newest_bar: end == total,
            lane_reference_ms: Some(reference_ms),
            lane_now_ms: Some(now_ms),
            lane_end_cap_ms: None,
            price_range: range,
            dot_zoom,
        };
        engine.note_price_window(range);
        let frame = (engine.project(&request, SettledAge::Due)).expect("a frame");
        let resolved = ResolvedTheme::bundled(true);
        let canvas = resolved.color(Token::Canvas).to_array();
        let style = OrderflowRenderStyle::with_appearance(&config, canvas, &resolved.orderflow);
        let (dots, rebuilds) = (
            RefCell::<TapeDotMemory>::default(),
            RefCell::new(TapeRebuilds::new(InFrame)),
        );
        let screen = KeptScreen::default();
        let tape_edge = frame.live_edge.map(|mut edge| {
            edge.now_ms = now_ms;
            edge.window_ms = window_ms;
            edge
        });
        let pass = BubblePass {
            frame: &frame,
            layout: ProjectedLayout::new(
                FlowRect {
                    left: 0.0,
                    top: 0.0,
                    right: WIDTH,
                    bottom: HEIGHT,
                },
                &viewport,
                total,
                frame.first_bar_index,
                frame.slot_count,
                lane_px,
            ),
            style,
            price_range: range,
            tick_chart: self.tick,
            flow_replaces_history: self.tick,
            dot_rungs: &rungs,
            memory: TapeMemory {
                dots: &dots,
                rebuilds: &rebuilds,
            },
            native_tape: config.native_tape(),
            tape_live: true,
            past_tape: None,
            screen: &screen,
            carried: None,
            tape_edge,
            feed_gaps: &[],
            outgoing: None,
        };
        let layers = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
        log_exact(case, &layers);
        let _ = writeln!(out, "\n{case}\nlayers {}", layers.len());
        for layer in &layers {
            let clip = (layer.clip).map(|c| [c.left, c.top, c.right, c.bottom]);
            let _ = writeln!(out, "clip {clip:.1?} axes={}", layer.axes);
            write_prims(out, &layer.prims);
        }
    }
}

/// The quiet dots on `market`'s time and renko candles, which no look moves.
pub fn draw_candle_dots(out: &mut String, market: &Market) {
    for bars in &market.bars[1..] {
        let state = market.chart(bars);
        let total = total(&state);
        for px_per_bar in [8.0, 60.0] {
            let viewport = camera(px_per_bar);
            let visible = viewport.visible_range(WIDTH, total);
            let range = fit(&state, visible.0..visible.1);
            let view = CandleDotView {
                prices: PriceWindow::from_f64_range(range).expect("a price axis"),
                candle_width_px: px_per_bar,
                visible,
                candles_per_mark: CandleGroupMemory::default().choose(px_per_bar),
            };
            let grid = state.tape_price_step().zip(state.tape_reference_price());
            let grid = grid.map(|(step, reference_price)| CandleDotGrid {
                step,
                reference_price,
            });
            let partial = (state.partial_footprint()).map(|ladder| (state.bars().len(), ladder));
            let inputs = view.trade_built(state.bar_footprints(), 0, partial);
            let projected = project_candle_dots(inputs, grid, view);
            let prims = candle_aggression_prims(
                &projected.marks,
                &scale(range),
                |slot| viewport.x_center(slot, WIDTH, total),
                ResolvedTheme::bundled(true),
                0.5,
            );
            let case = format!("candle dots {} {bars} px_per_bar={px_per_bar}", market.name);
            log_exact(&case, &prims);
            assert!(!projected.marks.is_empty(), "{case} draws dots");
            let _ = writeln!(out, "\n{case}\nmarks {}", projected.marks.len());
            for dot in &projected.marks {
                let _ = writeln!(
                    out,
                    "slots {}-{} price={:.4} buy={} sell={} r={:.2}",
                    dot.slot,
                    dot.last_slot,
                    dot.price,
                    dot.buy_quantity.normalize(),
                    dot.sell_quantity.normalize(),
                    dot.radius_px
                );
            }
            write_prims(out, &prims);
        }
    }
}
