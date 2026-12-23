//! The executions a tick chart draws on its candles, as its pane paints them:
//! the projection, the camera's presentation, the spheres and their labels.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::Arc;

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::{ResolvedTheme, Token};
use quantick_chart::flow_execution::{
    FlowChartView, FlowExecutionGeometry, project_styled_flow_executions,
};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::flow_scene::execution::{
    RunBuilder, label_prims, perimeter_prims, placed_labels,
};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::projection::flow_tape::{
    FlowChunk, FlowRequest, FlowRunner, FlowSession, FlowTapeFrame, FlowWorkerCache,
};

use super::{HEIGHT, Market, camera, fit, log_exact, total, write_prims};

const WIDTH: f32 = 900.0;

/// The pane's worker, answering at once.
#[derive(Default)]
struct Inline {
    cache: RefCell<FlowWorkerCache>,
    request: RefCell<Option<FlowRequest>>,
    output: RefCell<Option<Arc<FlowTapeFrame>>>,
}

impl FlowRunner for Inline {
    fn request(&mut self, request: &FlowRequest, _: bool) -> bool {
        self.cache.borrow_mut().select_request(request);
        *self.request.borrow_mut() = Some(request.clone());
        false
    }
    fn submit(&self, chunk: FlowChunk) -> Result<(), Box<FlowChunk>> {
        let mut cache = self.cache.borrow_mut();
        cache.append(&chunk);
        *self.output.borrow_mut() = Some(cache.project(self.request.borrow().as_ref().unwrap()));
        Ok(())
    }
    fn finished(&self) -> Option<Arc<FlowTapeFrame>> {
        self.output.borrow_mut().take()
    }
}

/// `config`'s executions on `market`'s tick bars at three zooms, the middle
/// one on the light theme too.
pub fn draw(out: &mut String, name: &str, config: &HeatmapConfig, market: &Market) {
    let state = market.chart(market.bars[0]);
    for (px_per_bar, dark) in [(12.0, true), (40.0, true), (40.0, false), (120.0, true)] {
        let total = total(&state);
        let viewport = camera(px_per_bar);
        let (start, end) = viewport.visible_range(WIDTH, total);
        let range = fit(&state, start..end);
        let right = f64::from(viewport.right_edge_bar(total)) + 1.0;
        let mut session = FlowSession::<Inline>::default();
        for _ in 0..3 {
            project_styled_flow_executions(
                true,
                &state,
                &mut session,
                FlowChartView {
                    slots: start..end,
                    pixels: ((end - start) as f32 * px_per_bar, HEIGHT),
                    range,
                    clip: (right - f64::from(WIDTH / px_per_bar), right),
                    tick_bubbles: config.volume_dots.tick_bubbles,
                },
            );
        }
        let frame = session.frame_handle().expect("the executions are placed");
        let area = [[0.0, 0.0], [WIDTH, HEIGHT]];
        let geometry =
            FlowExecutionGeometry::new(viewport, total, 0, range, [0.0, 0.0, WIDTH, HEIGHT], false)
                .expect("a price axis")
                .with_display_scale(config.bubbles.display_scale.candle);
        let tick = config.tick_look();
        let (plan, displayed) = geometry.presentation(frame, tick.map(|(style, _)| style), area);
        let frame = displayed.as_deref().unwrap_or(frame);
        let resolved = ResolvedTheme::bundled(dark);
        let canvas = resolved.color(Token::Canvas).to_array();
        let run = RunBuilder::new(frame, (canvas, None), tick, resolved).run(&plan.regions);
        let placed = placed_labels((frame, &plan), tick, area, &FixedMeasure);
        let history = FlowRect {
            left: 0.0,
            top: 0.0,
            right: WIDTH,
            bottom: HEIGHT,
        };
        let labels = [
            perimeter_prims(frame, &plan, history, resolved, &FixedMeasure),
            label_prims(&placed, resolved),
        ]
        .concat();
        let theme = if dark { "dark" } else { "light" };
        let case = format!(
            "candles {name:?} {} {} px_per_bar={px_per_bar} {theme}",
            market.name, market.bars[0]
        );
        log_exact(&case, &(&run, &labels));
        assert!(!plan.regions.is_empty(), "{case} draws bubbles");
        let _ = writeln!(out, "\n{case}\nregions {}", plan.regions.len());
        for region in &plan.regions {
            let mark = &frame.dots[region.dot_index].mark;
            let [x, y] = region.disc.center;
            let _ = writeln!(
                out,
                "{:?} {x:.2},{y:.2} r={:.2} qty={} buy={} trades={}",
                region.role,
                region.disc.radius,
                mark.quantity.normalize(),
                mark.buy_quantity.normalize(),
                mark.trade_count
            );
        }
        write_prims(
            out,
            &[quantick_appearance::scene::ScenePrim::Mesh(run.sectors)],
        );
        let widths = run.rims.iter().map(|rim| rim.width).sum::<f32>();
        let inks = super::fnv(run.rims.iter().flat_map(|rim| rim.ink.to_array()));
        let _ = writeln!(
            out,
            "rims {} widths={widths:.1} inks={inks:016x}",
            run.rims.len()
        );
        write_prims(out, &labels);
    }
}
