//! The rule of [`KeptScreen`], held for every layer it keeps
//! ([`FlowLayer::kept_by`]): through every gesture and event a trader makes on
//! the trail, on every surface, with a tape beside it or none, its right edge
//! live or held, and a worker answering frames late, no bar already drawn is
//! left blank, none flashes brighter than it settles, and each settles on the
//! exact picture a pane that never moved draws.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_engine::{Side, Trade};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, SettledAge, VisibleOrderflow};
use quantick_orderflow::kept_screen::{KeptScreen, PaintAsk};
use quantick_orderflow::projection::{HELD_CROSSFADE_FRAMES, TapeDotFrame, TapeDotMemory, TapeFrameInputs};
use quantick_orderflow::{DisplayGrouping, DotRungMemory, HeatmapConfig};
use rust_decimal::Decimal;

use super::bubble_support::rect;
use super::context::TapeProjector;
use super::pane::{
    BubblePass, DepthPass, FlowLayer, KeptBy, KeptFlow, TapeMemory, bubble_layers,
    named_depth_layers, painted_bubbles,
};
use super::uncovered_tests::{Asset, BAR_MS, btc, win};
use crate::flow_geometry::{ProjectedLayout, overscan, overscan_reach};
use crate::indicator_scene::SceneLayer;
use crate::viewport::Viewport;

/// The candles' pane, whatever the tape beside it takes.
const TRAIL: f32 = 400.0;
const HEIGHT: f32 = 200.0;
/// Bars recorded before the first paint; the rest close during it.
const OPEN_BARS: usize = 100;
/// Paints a late worker takes to answer.
const LATE: usize = 12;
/// Pixel rows read across a bar.
const ROWS: usize = 40;
/// A bar showing less than this share of the ink it settles on is blank: a
/// carried book paints near half of it, a bare canvas none.
const BLANK: f32 = 0.2;
/// A bar over this share of both what it settles on and what it showed
/// before flashes.
const FLASH: f32 = 1.15;

struct NoRebuilds;

impl TapeProjector for NoRebuilds {
    fn project(&self, _: &RefCell<TapeDotMemory>, _: TapeFrameInputs<'_>) -> Option<TapeDotFrame> {
        None
    }
}

/// The view a trader moves.
#[derive(Clone)]
struct View {
    viewport: Viewport,
    axis: (f64, f64),
    total: usize,
    canvas: [u8; 4],
    lane_px: f32,
    tape_live: bool,
}

/// What each bar on screen shows, by global slot.
#[derive(Debug, Default)]
struct Seen {
    /// Mean distance of the bar's pixels from the canvas.
    ink: BTreeMap<usize, f32>,
    bubbles: BTreeSet<usize>,
}

/// What happens to the pane before one paint.
#[derive(Clone, Copy)]
enum Step {
    Pan(f32),
    PxPerBar(f32),
    /// The axis' span times this, around its middle.
    PriceZoom(f64),
    /// The axis moved by this many of its spans.
    PriceShift(f64),
    NewBar,
    Grouping(u32),
    /// The worker's frame withheld, as a tape started over does.
    FrameOwed,
    Surface([u8; 4]),
    /// Hidden while the market goes on, then shown again.
    TabAway(usize),
    Wait,
}

const DARK: [u8; 4] = [8, 10, 14, 255];
const LIGHT: [u8; 4] = [255, 255, 255, 255];
const LIT: [u8; 4] = [16, 34, 64, 255];

struct Pane {
    asset: Asset,
    engine: BookEngine,
    /// Its own engine, so what a bar settles on is read without help.
    settled: BookEngine,
    config: HeatmapConfig,
    view: View,
    kept: KeptScreen,
    late: usize,
    /// The request the worker reads now, and the paints left until it answers.
    reading: Option<(Arc<VisibleOrderflow>, usize)>,
    published: Option<Arc<VisibleOrderflow>>,
    owed: bool,
}

fn trade(asset: Asset, bar: usize) -> Trade {
    Trade {
        agg_id: bar as u64 + 1,
        timestamp_ms: BAR_MS * (bar as i64 + 1) + 100,
        price: Decimal::from(asset.price),
        quantity: Decimal::from(5),
        side: Side::Buy,
    }
}

fn feed(asset: Asset, engine: &mut BookEngine, bars: std::ops::Range<usize>) {
    for bar in bars {
        engine.record_trade(&trade(asset, bar));
        asset.feed(engine, bar..bar + 1);
    }
}

impl Pane {
    fn open(asset: Asset, late: usize, (lane_px, tape_live): (f32, bool), canvas: [u8; 4]) -> Self {
        let config = HeatmapConfig {
            show_aggressions: true,
            ..HeatmapConfig::default()
        };
        let mut engines = [asset.captured(), asset.captured()];
        for engine in &mut engines {
            engine.apply_visual_config(config.clone());
            feed(asset, engine, 0..OPEN_BARS);
        }
        let [engine, settled] = engines;
        let mut viewport = Viewport::new();
        viewport.set_px_per_bar(10.0);
        let mut pane = Self {
            asset,
            engine,
            settled,
            config,
            view: View {
                viewport,
                axis: asset.price_range(),
                total: OPEN_BARS,
                canvas,
                lane_px,
                tape_live,
            },
            kept: KeptScreen::default(),
            late: 0,
            reading: None,
            published: None,
            owed: false,
        };
        for _ in 0..HELD_CROSSFADE_FRAMES + 3 {
            pane.paint();
        }
        pane.late = late;
        pane
    }

    fn visible(&self) -> (usize, usize) {
        self.view.viewport.visible_range(TRAIL, self.view.total)
    }

    fn request(&self) -> ProjectionRequest {
        let (start, end) = self.visible();
        let (start, end) = overscan(start, end, self.view.total);
        let bars = self.asset.bars();
        let newest = end == self.view.total;
        ProjectionRequest {
            timeline_revision: self.view.total as u64,
            first_bar_index: start,
            zoom_slots: overscan_reach(TRAIL, self.view.viewport.px_per_bar()),
            closed: bars[start..end - usize::from(newest)].to_vec(),
            partial: newest.then(|| bars[end - 1].clone()),
            lane: self.view.lane_px > 0.0,
            on_newest_bar: newest,
            lane_reference_ms: Some(BAR_MS),
            lane_now_ms: None,
            lane_end_cap_ms: None,
            price_range: self.view.axis,
            dot_zoom: None,
        }
    }

    fn step(&mut self, step: Step) {
        let view = &mut self.view;
        self.owed = false;
        match step {
            Step::Pan(dx) => view.viewport.pan_pixels(dx, view.total),
            Step::PxPerBar(px) => view.viewport.set_px_per_bar(px),
            Step::PriceZoom(by) => {
                let (middle, half) = (
                    (view.axis.0 + view.axis.1) / 2.0,
                    (view.axis.1 - view.axis.0) / 2.0 * by,
                );
                view.axis = (middle - half, middle + half);
            }
            Step::PriceShift(by) => {
                let shift = (view.axis.1 - view.axis.0) * by;
                view.axis = (view.axis.0 + shift, view.axis.1 + shift);
            }
            Step::NewBar | Step::TabAway(_) => {
                let bars = if let Step::TabAway(bars) = step { bars } else { 1 };
                let new = view.total..view.total + bars;
                feed(self.asset, &mut self.engine, new.clone());
                feed(self.asset, &mut self.settled, new.clone());
                view.total = new.end;
            }
            Step::Grouping(multiple) => {
                self.config.display_grouping = DisplayGrouping::Multiple(multiple);
                self.engine.apply_visual_config(self.config.clone());
                self.settled.apply_visual_config(self.config.clone());
            }
            Step::FrameOwed => self.owed = true,
            Step::Surface(canvas) => view.canvas = canvas,
            Step::Wait => {}
        }
        let view = &mut self.view;
        view.viewport.clamp_to_window(TRAIL, view.total);
    }

    /// One paint as the pane makes it: the worker's newest answer taken, the
    /// screen opened, the request sent.
    fn paint(&mut self) -> Seen {
        if let Some((frame, left)) = &mut self.reading {
            if *left == 0 {
                self.published = Some(Arc::clone(frame));
                self.reading = None;
            } else {
                *left -= 1;
            }
        }
        let request = self.request();
        let bars = request.closed.iter().chain(&request.partial);
        let ask = PaintAsk {
            first_slot: request.first_bar_index,
            opens: bars.map(|bar| bar.open_time),
            bucket: Decimal::ONE,
            axis: self.view.axis,
        };
        let published = self.published.as_ref().filter(|_| !self.owed);
        let frame = self.kept.open_paint(ask, published);
        if self.reading.is_none() {
            let built = self.engine.project(&request, SettledAge::Due);
            self.reading = built.map(|frame| (frame, self.late));
        }
        frame.map_or_else(Seen::default, |frame| see(&self.view, &self.config, &frame, &self.kept))
    }

    /// What this view settles on: a fresh pane's paint of a frame just built.
    fn settles_on(&mut self) -> Seen {
        let request = self.request();
        let frame = self.settled.project(&request, SettledAge::Due).expect("a frame");
        see(&self.view, &self.config, &frame, &KeptScreen::default())
    }
}

fn layout<'a>(view: &'a View, frame: &VisibleOrderflow) -> ProjectedLayout<'a> {
    ProjectedLayout::new(
        rect(TRAIL + view.lane_px, HEIGHT),
        &view.viewport,
        view.total,
        frame.first_bar_index,
        frame.slot_count,
        view.lane_px,
    )
}

/// Every layer `view` paints of `frame`, over what is `kept`, named.
fn layers(
    view: &View,
    config: &HeatmapConfig,
    frame: &VisibleOrderflow,
    kept: &KeptScreen,
) -> Vec<(FlowLayer, SceneLayer)> {
    let layout = layout(view, frame);
    let style = OrderflowRenderStyle::from_config(config, view.canvas);
    let mut layers = named_depth_layers(
        &DepthPass {
            frame,
            layout,
            style: &style,
            kept: KeptFlow {
                held: None,
                screen: kept,
                depth_only_zoom: None,
            },
            tape_live: view.tape_live,
            pointer: None,
            bbo_lines: false,
            price_range: view.axis,
            bubbles: None,
            pixels_per_point: 1.0,
        },
        &mut (),
    );
    let (dots, rungs) = (RefCell::default(), DotRungMemory::default());
    let pass = BubblePass {
        frame,
        layout,
        style: style.clone(),
        price_range: view.axis,
        tick_chart: false,
        flow_replaces_history: false,
        dot_rungs: &rungs,
        memory: TapeMemory {
            dots: &dots,
            rebuilds: &NoRebuilds,
        },
        native_tape: false,
        tape_live: view.tape_live,
        past_tape: None,
        screen: kept,
        carried: None,
        tape_edge: None,
        feed_gaps: &[],
    };
    let bubbles = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
    layers.extend(bubbles.into_iter().map(|layer| (FlowLayer::CandleBubbles, layer)));
    layers
}

fn see(view: &View, config: &HeatmapConfig, frame: &VisibleOrderflow, kept: &KeptScreen) -> Seen {
    let layout = layout(view, frame);
    let (heat, rest): (Vec<_>, Vec<_>) = layers(view, config, frame, kept)
        .into_iter()
        .partition(|(named, _)| matches!(named, FlowLayer::CandleHeat | FlowLayer::KeptHeat));
    let heat: Vec<_> = heat.into_iter().map(|(_, layer)| layer).collect();
    let centers: Vec<f32> = (rest.iter().flat_map(|(_, layer)| &layer.prims))
        .filter_map(|prim| match prim {
            ScenePrim::Circle([x, _], ..) => Some(*x),
            _ => None,
        })
        .collect();
    let (start, end) = view.viewport.visible_range(TRAIL, view.total);
    let mut seen = Seen::default();
    for slot in start..end.min(view.total) {
        let (left, right) = (layout.slot_edge_x(slot), layout.slot_edge_x(slot + 1));
        let x = (left + right) / 2.0;
        if left < 0.0 || right > TRAIL {
            continue;
        }
        let ink = (0..ROWS)
            .map(|row| {
                let y = (row as f32 + 0.5) * HEIGHT / ROWS as f32;
                distance(pixel(&heat, view.canvas, [x, y]), view.canvas)
            })
            .sum::<f32>();
        seen.ink.insert(slot, ink / ROWS as f32);
        if centers.iter().any(|&at| left <= at && at < right) {
            seen.bubbles.insert(slot);
        }
    }
    seen
}

/// The pixel `layers` leave at `at` over `canvas`.
fn pixel(layers: &[SceneLayer], canvas: [u8; 4], at: [f32; 2]) -> [f32; 3] {
    let mut under = [canvas[0], canvas[1], canvas[2]].map(f32::from);
    let inside = |[x0, y0, x1, y1]: [f32; 4]| {
        x0 <= at[0] && at[0] < x1 && y0 <= at[1] && at[1] < y1
    };
    let mut blend = |over: [u8; 4]| {
        let left = 1.0 - f32::from(over[3]) / 255.0;
        for (under, over) in under.iter_mut().zip(over) {
            *under = f32::from(over) + *under * left;
        }
    };
    for layer in layers {
        if (layer.clip).is_some_and(|c| !inside([c.left, c.top, c.right, c.bottom])) {
            continue;
        }
        for prim in &layer.prims {
            match prim {
                ScenePrim::Quads(quads) => (quads.0.iter())
                    .filter(|quad| inside(quad.rect))
                    .for_each(|quad| blend(quad.left.to_array())),
                ScenePrim::Rect(rect, _, Ink::Rgba(fill)) if inside(*rect) => {
                    blend(fill.to_array());
                }
                _ => {}
            }
        }
    }
    under
}

fn distance(pixel: [f32; 3], canvas: [u8; 4]) -> f32 {
    (pixel.iter().zip(canvas)).map(|(a, b)| (a - f32::from(b)).abs()).sum::<f32>()
}

fn repeat(step: Step, times: usize) -> Vec<Step> {
    vec![step; times]
}

/// Every gesture and event, by name.
fn events() -> Vec<(&'static str, Vec<Step>)> {
    use Step::*;
    let zoom = |sizes: &[f32]| sizes.iter().map(|&px| PxPerBar(px)).collect::<Vec<_>>();
    vec![
        ("slow pan", repeat(Pan(15.0), 20)),
        ("fast pan", repeat(Pan(90.0), 6)),
        ("fling", vec![Pan(380.0), Pan(200.0), Pan(90.0), Pan(30.0)]),
        ("pan and back", vec![Pan(300.0), Wait, Wait, Pan(-300.0), Pan(250.0)]),
        ("bar zoom out", zoom(&[9.0, 8.0, 7.0, 6.0, 5.0, 4.5])),
        ("bar zoom in", zoom(&[11.0, 13.0, 16.0, 20.0, 26.0])),
        ("price zoom out", repeat(PriceZoom(1.25), 8)),
        ("price zoom in", repeat(PriceZoom(0.8), 6)),
        ("auto-fit step", vec![PriceShift(0.3), Wait, PriceShift(-0.5)]),
        ("price pan", repeat(PriceShift(0.1), 6)),
        ("new bar", vec![NewBar, Wait, Wait, NewBar, NewBar]),
        ("setting", vec![Grouping(4), Wait, Wait, Grouping(2)]),
        ("setting mid-pan", vec![Pan(150.0), Grouping(4), Pan(150.0)]),
        ("tape started over", repeat(FrameOwed, 6)),
        ("surface", vec![Surface(LIGHT), Pan(150.0), Surface(DARK), Surface(LIT)]),
        ("tab away", vec![TabAway(8)]),
    ]
}

/// One event on one pane: `(paints judged, broken paints, the first broken)`.
fn run(mut pane: Pane, name: &str, steps: &[Step]) -> (usize, usize, Option<String>) {
    let mut drawn = BTreeSet::new();
    let (mut judged, mut broken, mut first) = (0, 0, None);
    let mut last = pane.paint();
    drawn.extend(last.bubbles.iter().copied());
    // Long enough for the last answer and its fade.
    let after = 2 * (pane.late + 1) + HELD_CROSSFADE_FRAMES as usize + 4;
    let paints = steps.iter().copied().chain(repeat(Step::Wait, after));
    for (paint, step) in paints.enumerate() {
        pane.step(step);
        let (seen, settles) = (pane.paint(), pane.settles_on());
        judged += 1;
        let restyled = matches!(step, Step::Surface(_) | Step::PriceZoom(_) | Step::PriceShift(_));
        let faults: Vec<String> = (settles.ink.iter())
            .filter_map(|(slot, &settled)| {
                let shown = seen.ink.get(slot).copied().unwrap_or(0.0);
                let before = last.ink.get(slot).copied().unwrap_or(0.0);
                let blank = shown < BLANK * settled;
                let flash = !restyled && shown > FLASH * settled.max(before) + 2.0;
                (blank || flash).then(|| format!("bar {slot} {shown:.0} of {settled:.0}, {before:.0} before"))
            })
            .chain((settles.bubbles.intersection(&drawn))
                .filter(|slot| !seen.bubbles.contains(slot))
                .map(|slot| format!("bar {slot} lost its bubble")))
            .collect();
        drawn.extend(seen.bubbles.iter().copied());
        if !faults.is_empty() {
            broken += 1;
            first.get_or_insert(format!("{name}, paint {paint}: {} faults, {}", faults.len(), faults[0]));
        }
        last = seen;
    }
    let settles = pane.settles_on();
    for (slot, settled) in &settles.ink {
        let shown = last.ink[slot];
        if (shown - settled).abs() > 0.5 {
            broken += 1;
            first.get_or_insert(format!("{name}: bar {slot} settled on {shown}, not {settled}"));
        }
    }
    (judged, broken, first)
}

#[test]
fn nothing_drawn_on_the_trail_is_ever_cleared() {
    let mut faults = Vec::new();
    let (mut judged, mut broken) = (0, 0);
    let panes = [
        (btc(), LATE, (200.0, true), DARK),
        (btc(), 2, (200.0, true), LIT),
        (btc(), LATE, (200.0, false), LIGHT),
        (win(), LATE, (0.0, true), DARK),
    ];
    for (asset, late, tape, canvas) in panes {
        for (name, steps) in events() {
            let (paints, bad, first) = run(Pane::open(asset, late, tape, canvas), name, &steps);
            judged += paints;
            broken += bad;
            faults.extend(first.map(|f| format!("{bad} broken: tape {tape:?}, {late} late: {f}")));
        }
    }
    let list = faults.join("\n");
    assert!(faults.is_empty(), "{broken} of {judged} paints broken\n{list}");
}

/// Each layer the screen keeps is painted on the bars a frame lacks: a layer
/// that says [`KeptBy::Screen`] and paints none there fails here.
#[test]
fn every_layer_the_screen_keeps_is_painted_on_bars_the_frame_lacks() {
    let mut pane = Pane::open(btc(), 0, (0.0, true), DARK);
    // The feed lost its book for a bar, so there is a gap to keep too.
    let lost = quantick_orderbook::DepthEvent::Status {
        symbol: "TEST".to_owned(),
        generation: 1,
        status: quantick_orderbook::DepthStatus::Disconnected {
            error_class: "test",
        },
    };
    pane.engine.handle_depth_event_at(lost, 0);
    for _ in 0..3 {
        pane.step(Step::NewBar);
        pane.paint();
    }
    let on_newest = pane.view.viewport;
    for _ in 0..12 {
        pane.step(Step::Pan(60.0));
        pane.paint();
        pane.paint();
    }
    // The frame of the past, drawn on the newest bars.
    pane.view.viewport = on_newest;
    pane.reading = Some((Arc::clone(pane.published.as_ref().expect("a frame")), usize::MAX));
    pane.paint();
    let frame = pane.published.clone().expect("a frame");
    let seen = layers(&pane.view, &pane.config, &frame, &pane.kept);
    for layer in FlowLayer::ALL {
        let own = matches!(layer, FlowLayer::CandleHeat);
        if layer.kept_by() == KeptBy::Screen && !own {
            let painted = (seen.iter()).any(|(named, at)| *named == layer && !at.prims.is_empty());
            assert!(painted, "{layer:?} is not kept");
        }
    }
}
