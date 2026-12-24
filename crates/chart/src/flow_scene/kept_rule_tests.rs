//! The rule of [`KeptScreen`]: through every gesture and event a trader makes
//! on the trail, in every look its prints and its book have, on every surface,
//! with a tape beside it or none, its right edge live or held, and a worker
//! answering frames late, no bar already drawn is left blank, no bubble is
//! lost or cut at a bar's edge, none flashes brighter than it settles, and
//! each settles on the exact picture a pane that never moved draws.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use quantick_appearance::scene::testkit::FixedMeasure;
use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_engine::{Bar, Side, Trade};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, SettledAge, VisibleOrderflow};
use quantick_orderflow::frame_stages::FrameStage;
use quantick_orderflow::kept_screen::{KeptScreen, PaintAsk};
use quantick_orderflow::projection::{
    HELD_CROSSFADE_FRAMES, TapeDotFrame, TapeDotMemory, TapeFrameInputs,
};
use quantick_orderflow::{
    BubbleRenderMode, DisplayGrouping, DotRungMemory, HeatColours, HeatProfile, HeatmapConfig,
    HeatmapProjection,
};
use rust_decimal::Decimal;

use super::bubble_support::{kept_only, rect};
use super::context::TapeProjector;
use super::pane::{
    BubblePass, DepthPass, TapeMemory, bubble_layers, named_depth_layers, painted_bubbles,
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
/// Rows in a run that make a band of canvas beside heat, not a seam or an
/// empty price.
const BAND_ROWS: usize = 3;
/// Columns read across a live tape.
const TAPE_COLUMNS: usize = 8;
/// A bar showing less than this share of the ink it settles on is blank: a
/// carried book paints near half of it, a bare canvas none.
const BLANK: f32 = 0.2;
/// A bar over this share of both what it settles on and what it showed
/// before flashes.
const FLASH: f32 = 1.15;

/// Every look the candles' prints are drawn in.
#[derive(Debug, Clone, Copy)]
enum Look {
    Prints,
    FlatPrints,
    /// One pie a closed bar.
    SummaryPies,
    VolumeDots,
}

impl Look {
    const ALL: [Self; 4] = [
        Self::Prints,
        Self::FlatPrints,
        Self::SummaryPies,
        Self::VolumeDots,
    ];

    fn config(self, (averaged, heat_profile): Heat) -> HeatmapConfig {
        let mut config = HeatmapConfig {
            enabled: true,
            heat_profile,
            show_aggressions: true,
            bubble_candle_summary: matches!(self, Self::SummaryPies),
            ..HeatmapConfig::default()
        };
        config.live_lane.depth_time_averaging = averaged;
        config.volume_dots.enabled = matches!(self, Self::VolumeDots);
        if matches!(self, Self::FlatPrints) {
            config.bubbles.render_mode = BubbleRenderMode::Flat;
        }
        config
    }
}

/// A look of the book: whether the tape's depth is averaged over time, and
/// its colours.
type Heat = (bool, HeatProfile);

const HEATS: [Heat; 7] = [
    (false, HeatColours::Colourful.profile()),
    (false, HeatColours::Bluish.profile()),
    (false, HeatColours::BlackAndWhite.profile()),
    (true, HeatColours::Colourful.profile()),
    (true, HeatColours::Bluish.profile()),
    (true, HeatColours::Classic.profile()),
    (false, HeatColours::Classic.profile()),
];

/// The share of a bar's bubbles one paint may change: a crossfade moves a
/// tenth of both looks, and a third look asked for mid-fade takes over the
/// second's share at once, half at most.
const JUMP: f32 = 0.5;

struct NoRebuilds;

impl TapeProjector for NoRebuilds {
    fn project(&self, _: &RefCell<TapeDotMemory>, _: TapeFrameInputs<'_>) -> Option<TapeDotFrame> {
        None
    }
}

/// The asset, how late its worker is, the tape's width and whether it is
/// live, and the canvas.
type Case = (Asset, usize, (f32, bool), [u8; 4]);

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
    /// The opacities of the bubbles on each bar, added up.
    marks: BTreeMap<usize, f32>,
    /// Which of its pixel rows each bar shows heat on, then each column read
    /// on a live tape, named past any bar.
    heated: BTreeMap<usize, [bool; ROWS]>,
    /// The first bar the frame shown had not sealed: prints land on it live.
    forming: usize,
}

impl Seen {
    /// The same picture with `bars` more in front.
    fn moved(self, bars: usize) -> Self {
        let slots =
            |of: BTreeMap<usize, f32>| of.into_iter().map(|(at, v)| (at + bars, v)).collect();
        Self {
            ink: slots(self.ink),
            bubbles: self.bubbles.into_iter().map(|at| at + bars).collect(),
            marks: slots(self.marks),
            heated: BTreeMap::new(),
            forming: self.forming + bars,
        }
    }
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
    /// The prints drawn in another look, the tape's depth averaged or not.
    Looks(Look, bool),
    /// The book read in other colours.
    Colours(HeatColours),
    /// Colours and their ground in one frame, as a press on the settings page.
    Pick(HeatColours, [u8; 4]),
    /// The worker's frame withheld, as a tape started over does.
    FrameOwed,
    Surface([u8; 4]),
    /// Older bars, as many, loaded in front of those held.
    Prepend(usize),
    /// The same trades in bars this many times as long as recorded.
    Regroup(usize),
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
    /// Bars loaded in front of those the asset records.
    older: usize,
    /// The asset's bars in one of the pane's.
    per_bar: usize,
    /// The frame of other bars on screen until the worker reads these.
    foreign: Option<Arc<VisibleOrderflow>>,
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
    fn open((asset, late, (lane_px, tape_live), canvas): Case, look: Look, heat: Heat) -> Self {
        let config = look.config(heat);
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
            older: 0,
            per_bar: 1,
            foreign: None,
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

    fn bars(&self) -> Vec<Bar> {
        let recorded = self.asset.bars();
        let older = (0..self.older).map(|at| {
            let open_time = recorded[0].open_time - BAR_MS * (self.older - at) as i64;
            Bar {
                open_time,
                close_time: open_time + BAR_MS - 1,
                ..recorded[0].clone()
            }
        });
        let bars: Vec<_> = older.chain(recorded.iter().cloned()).collect();
        let joined = bars.chunks(self.per_bar).map(|joined| Bar {
            close_time: joined.last().expect("a bar").close_time,
            ..joined[0].clone()
        });
        joined.collect()
    }

    fn request(&self) -> ProjectionRequest {
        let (start, end) = self.visible();
        let (start, end) = overscan(start, end, self.view.total);
        let bars = self.bars();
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
                let bars = if let Step::TabAway(bars) = step {
                    bars
                } else {
                    1
                };
                let new = view.total..view.total + bars;
                feed(self.asset, &mut self.engine, new.clone());
                feed(self.asset, &mut self.settled, new.clone());
                view.total = new.end;
            }
            Step::Prepend(bars) => {
                self.older += bars;
                view.total += bars;
            }
            Step::Regroup(bars) => {
                view.total = (view.total * self.per_bar).div_ceil(bars);
                self.per_bar = bars;
                self.foreign = self.published.clone();
                self.reading = None;
            }
            Step::Grouping(multiple) => {
                self.config.display_grouping = DisplayGrouping::Multiple(multiple);
                self.configure();
            }
            Step::Looks(look, averaged) => {
                self.config = look.config((averaged, self.config.heat_profile));
                self.configure();
            }
            Step::Colours(colours) | Step::Pick(colours, _) => {
                if let Step::Pick(_, canvas) = step {
                    view.canvas = canvas;
                }
                self.config.heat_profile = colours.profile();
                self.configure();
            }
            Step::FrameOwed => self.owed = true,
            Step::Surface(canvas) => view.canvas = canvas,
            Step::Wait => {}
        }
        let view = &mut self.view;
        view.viewport.clamp_to_window(TRAIL, view.total);
    }

    fn configure(&mut self) {
        self.engine.apply_visual_config(self.config.clone());
        self.settled.apply_visual_config(self.config.clone());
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
        frame.map_or_else(Seen::default, |frame| {
            see(&self.view, &self.config, &frame, &self.kept)
        })
    }

    /// What this view settles on: a fresh pane's paint of a frame just built.
    fn settles_on(&mut self) -> Seen {
        let request = self.request();
        let frame = self
            .settled
            .project(&request, SettledAge::Due)
            .expect("a frame");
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
) -> Vec<(FrameStage, SceneLayer)> {
    let layout = layout(view, frame);
    let style = OrderflowRenderStyle::from_config(config, view.canvas);
    let mut layers = named_depth_layers(
        &DepthPass {
            frame,
            layout,
            style: &style,
            kept: kept_only(kept),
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
        outgoing: None,
    };
    let bubbles = bubble_layers(&pass, &painted_bubbles(&pass), &FixedMeasure, "+");
    layers.extend(
        bubbles
            .into_iter()
            .map(|layer| (FrameStage::Bubbles, layer)),
    );
    layers
}

fn see(view: &View, config: &HeatmapConfig, frame: &VisibleOrderflow, kept: &KeptScreen) -> Seen {
    let layout = layout(view, frame);
    let (heat, rest): (Vec<_>, Vec<_>) = layers(view, config, frame, kept)
        .into_iter()
        .partition(|(named, _)| matches!(named, FrameStage::HeatCells | FrameStage::Coverage));
    let heat: Vec<_> = heat.into_iter().map(|(_, layer)| layer).collect();
    let marks: Vec<(f32, f32)> = (rest.iter())
        .flat_map(|(_, layer)| layer.prims.iter().map(move |prim| (layer.clip, prim)))
        .filter_map(|(clip, prim)| {
            let ([x, y], half, color) = match prim {
                ScenePrim::Circle(at, radius, Ink::Rgba(fill)) => (*at, *radius, *fill),
                ScenePrim::Mesh(mesh) => {
                    let xs = mesh.vertices.iter().map(|([x, _], _)| *x);
                    let (low, high) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(0.0, f32::max));
                    let ([_, y], color) = *mesh.vertices.first()?;
                    ([(low + high) / 2.0, y], (high - low) / 2.0, color)
                }
                _ => return None,
            };
            // Cut only by the pane, never at a bar's edge.
            let shown = clip.is_none_or(|clip| {
                let whole = clip.left <= (x - half).max(0.0) && (x + half).min(TRAIL) <= clip.right;
                whole && clip.left <= x && x < clip.right && clip.top <= y && y < clip.bottom
            });
            shown.then(|| (x, f32::from(color.to_array()[3]) / 255.0))
        })
        .collect();
    let (start, end) = view.viewport.visible_range(TRAIL, view.total);
    let mut seen = Seen {
        forming: (layout.first_bar_index + layout.slot_count)
            .saturating_sub(1 + usize::from(frame.live_edge.is_some())),
        ..Seen::default()
    };
    for slot in start..end.min(view.total) {
        let (left, right) = (layout.slot_edge_x(slot), layout.slot_edge_x(slot + 1));
        let x = (left + right) / 2.0;
        if left < 0.0 || right > TRAIL {
            continue;
        }
        let rows = rows_at(&heat, view.canvas, x);
        seen.heated.insert(slot, rows.map(|ink| ink > 0.0));
        let ink = rows.iter().sum::<f32>();
        seen.ink.insert(slot, ink / ROWS as f32);
        let here = marks.iter().filter(|(at, _)| left <= *at && *at < right);
        let drawn: f32 = here.map(|(_, opacity)| opacity).sum();
        if drawn > 0.0 {
            seen.bubbles.insert(slot);
        }
        seen.marks.insert(slot, drawn);
    }
    for column in (0..TAPE_COLUMNS).filter(|_| view.tape_live && view.lane_px > 0.0) {
        let x = TRAIL + view.lane_px * (column as f32 + 0.5) / TAPE_COLUMNS as f32;
        let rows = rows_at(&heat, view.canvas, x).map(|ink| ink > 0.0);
        seen.heated.insert(usize::MAX - column, rows);
    }
    seen
}

/// How far each pixel row at `x` stands from the canvas.
pub(super) fn rows_at(heat: &[SceneLayer], canvas: [u8; 4], x: f32) -> [f32; ROWS] {
    std::array::from_fn(|row| {
        let y = (row as f32 + 0.5) * HEIGHT / ROWS as f32;
        distance(pixel(heat, canvas, [x, y]), canvas)
    })
}

/// Whether `shown` leaves a band bare that `settled` paints.
fn bare_band(shown: &[bool; ROWS], settled: &[bool; ROWS]) -> bool {
    let bare: Vec<bool> = (shown.iter().zip(settled))
        .map(|(shown, settled)| *settled && !shown)
        .collect();
    bare.windows(BAND_ROWS)
        .any(|run| run.iter().all(|bare| *bare))
}

/// The heat pixel `layers` leave at `at` over `canvas`.
fn pixel(layers: &[SceneLayer], canvas: [u8; 4], at: [f32; 2]) -> [f32; 3] {
    let mut under = [canvas[0], canvas[1], canvas[2]].map(f32::from);
    let inside =
        |[x0, y0, x1, y1]: [f32; 4]| x0 <= at[0] && at[0] < x1 && y0 <= at[1] && at[1] < y1;
    let mut blend = |over: [u8; 4]| {
        let left = 1.0 - f32::from(over[3]) / 255.0;
        for (under, over) in under.iter_mut().zip(over) {
            *under = (f32::from(over) + *under * left).min(255.0);
        }
    };
    for layer in layers {
        if (layer.clip).is_some_and(|c| !inside([c.left, c.top, c.right, c.bottom])) {
            continue;
        }
        for prim in &layer.prims {
            // Heat is quads; a grey band over a bar is a rectangle, no heat.
            let ScenePrim::Quads(quads) = prim else {
                continue;
            };
            (quads.0.iter())
                .filter(|quad| inside(quad.rect))
                .for_each(|quad| blend(quad.left.to_array()));
        }
    }
    under
}

fn distance(pixel: [f32; 3], canvas: [u8; 4]) -> f32 {
    (pixel.iter().zip(canvas))
        .map(|(a, b)| (a - f32::from(b)).abs())
        .sum::<f32>()
}

fn repeat(step: Step, times: usize) -> Vec<Step> {
    vec![step; times]
}

/// Every gesture and event, by name.
fn events() -> Vec<(&'static str, Vec<Step>)> {
    use Step::*;
    let zoom = |sizes: &[f32]| sizes.iter().map(|&px| PxPerBar(px)).collect::<Vec<_>>();
    // The axis closed on a tenth of the book, and the worker done reading it.
    let deep = |steps: Vec<Step>| {
        let settled = repeat(Wait, 2 * LATE + HELD_CROSSFADE_FRAMES as usize + 4);
        [vec![PriceZoom(0.1)], settled, steps].concat()
    };
    vec![
        ("slow pan", repeat(Pan(15.0), 20)),
        ("fast pan", repeat(Pan(90.0), 6)),
        ("fling", vec![Pan(380.0), Pan(200.0), Pan(90.0), Pan(30.0)]),
        (
            "pan and back",
            vec![Pan(300.0), Wait, Wait, Pan(-300.0), Pan(250.0)],
        ),
        ("bar zoom out", zoom(&[9.0, 8.0, 7.0, 6.0, 5.0, 4.5])),
        ("bar zoom in", zoom(&[11.0, 13.0, 16.0, 20.0, 26.0])),
        ("price zoom out", repeat(PriceZoom(1.25), 8)),
        ("price zoom in", repeat(PriceZoom(0.8), 6)),
        (
            "axis opened over a deep book",
            deep(repeat(PriceZoom(1.3), 9)),
        ),
        (
            "axis opened and closed over a deep book",
            deep([repeat(PriceZoom(1.3), 6), repeat(PriceZoom(0.7), 6)].concat()),
        ),
        (
            "axis opened at once over a deep book",
            deep(vec![PriceZoom(10.0)]),
        ),
        ("axis moved past the rows read", deep(vec![PriceShift(3.0)])),
        (
            "axis moved over a deep book",
            deep([repeat(PriceShift(0.25), 6), repeat(PriceShift(-0.5), 3)].concat()),
        ),
        (
            "auto-fit step",
            vec![PriceShift(0.3), Wait, PriceShift(-0.5)],
        ),
        ("price pan", repeat(PriceShift(0.1), 6)),
        ("new bar", vec![NewBar, Wait, Wait, NewBar, NewBar]),
        ("setting", vec![Grouping(4), Wait, Wait, Grouping(2)]),
        (
            "other bubbles",
            vec![
                Looks(Look::SummaryPies, false),
                Wait,
                Looks(Look::Prints, false),
            ],
        ),
        (
            "volume dots",
            vec![
                Looks(Look::VolumeDots, false),
                Wait,
                Wait,
                Looks(Look::Prints, true),
            ],
        ),
        (
            // Each pick answered before the next, then two at once.
            "other colours",
            ([Colours(HeatColours::BlackAndWhite)].into_iter())
                .chain(repeat(Wait, 2 * LATE + 2))
                .chain([Colours(HeatColours::Bluish), Colours(HeatColours::Classic)])
                .collect(),
        ),
        (
            "colours with their ground, and back",
            ([Pick(HeatColours::BlackAndWhite, LIGHT)].into_iter())
                .chain(repeat(Wait, 2 * LATE + 2))
                .chain([Pick(HeatColours::Bluish, DARK)])
                .collect(),
        ),
        (
            "colours mid-pan",
            vec![Pan(150.0), Colours(HeatColours::BlackAndWhite), Pan(150.0)],
        ),
        ("setting mid-pan", vec![Pan(150.0), Grouping(4), Pan(150.0)]),
        ("tape started over", repeat(FrameOwed, 6)),
        (
            "surface",
            vec![Surface(LIGHT), Pan(150.0), Surface(DARK), Surface(LIT)],
        ),
        ("tab away", vec![TabAway(8)]),
        ("older bars loaded", vec![Pan(150.0), Prepend(50), Wait]),
        (
            "other bars and back",
            ([Regroup(4)].into_iter())
                .chain(repeat(Wait, 2 * LATE + 2))
                .chain([Regroup(1)])
                .collect(),
        ),
    ]
}

/// One event on one pane: `(paints judged, broken paints, the first broken)`.
fn run(mut pane: Pane, name: &str, steps: &[Step]) -> (usize, usize, Option<String>) {
    let (mut drawn, mut went_on) = (BTreeSet::new(), BTreeSet::new());
    let (mut judged, mut broken, mut first) = (0, 0, None);
    let mut last = pane.paint();
    drawn.extend(last.bubbles.iter().copied());
    assert!(!drawn.is_empty(), "{name}: no bubble drawn to keep");
    let heat = last.ink.values().copied().fold(0.0, f32::max);
    assert!(heat > 1.0, "{name}: no heat drawn to keep");
    // Long enough for the last answer and its fade.
    let after = 2 * (pane.late + 1) + HELD_CROSSFADE_FRAMES as usize + 4;
    let paints = steps.iter().copied().chain(repeat(Step::Wait, after));
    for (paint, step) in paints.enumerate() {
        pane.step(step);
        let (seen, settles) = (pane.paint(), pane.settles_on());
        // The worker's frame drawn by itself: an axis the worker walked
        // through late may leave it on other rows than a fresh pane's.
        let own = pane.published.clone().expect("a frame");
        let mut own = see(&pane.view, &pane.config, &own, &KeptScreen::default());
        if let Step::Prepend(bars) = step {
            last = last.moved(bars);
            drawn = drawn.into_iter().map(|slot| slot + bars).collect();
        }
        if let Step::Regroup(_) = step {
            last = Seen::default();
            drawn.clear();
        }
        // The frame of other bars says nothing of these.
        match (&pane.foreign, &pane.published) {
            (Some(foreign), Some(shown)) if Arc::ptr_eq(foreign, shown) => own = Seen::default(),
            _ => pane.foreign = None,
        }
        judged += 1;
        let restyled = matches!(
            step,
            Step::Surface(_) | Step::PriceZoom(_) | Step::PriceShift(_) | Step::Pick(..)
        );
        let faults: Vec<String> = (settles.ink.iter())
            .filter_map(|(slot, &settled)| {
                let shown = seen.ink.get(slot).copied().unwrap_or(0.0);
                let before = last.ink.get(slot).copied().unwrap_or(f32::MAX);
                let theirs = own.ink.get(slot).copied().unwrap_or(0.0);
                // The worker's newest bar went on since: it stands as drawn,
                // then goes from that to what it closed on.
                if *slot == seen.forming && theirs > 0.0 && shown > 0.9 * theirs {
                    went_on.insert(*slot);
                } else if pane.kept.fading_at(*slot).is_none() {
                    went_on.remove(slot);
                }
                let band =
                    pane.foreign.is_none() && bare_band(&seen.heated[slot], &settles.heated[slot]);
                let blank = (shown < BLANK * settled || band) && !went_on.contains(slot);
                let flash = !restyled && shown > FLASH * settled.max(before).max(theirs) + 2.0;
                (blank || flash)
                    .then(|| format!("bar {slot} {shown:.0} of {settled:.0}, {before:.0} before"))
            })
            .chain((seen.marks.iter()).filter_map(|(slot, &now)| {
                // The forming bar still draws; an axis moved cuts bubbles off.
                let before = *last.marks.get(slot)?;
                let full = settles.marks.get(slot)?.max(now).max(before);
                let step = (now - before).abs();
                let jumped = !restyled
                    && *slot != last.forming
                    && *slot != seen.forming
                    && step > JUMP * full + 0.02;
                jumped.then(|| format!("bar {slot} bubbles jump {before:.2} to {now:.2}"))
            }))
            .chain((0..TAPE_COLUMNS).filter_map(|column| {
                let of = |seen: &Seen| seen.heated.get(&(usize::MAX - column)).copied();
                let bare = bare_band(&of(&seen)?, &of(&settles)?);
                bare.then(|| format!("tape column {column} has a black band"))
            }))
            .chain(
                (settles.bubbles.intersection(&drawn))
                    .filter(|slot| !seen.bubbles.contains(slot))
                    .map(|slot| format!("bar {slot} lost its bubble")),
            )
            .collect();
        drawn.extend(seen.bubbles.iter().copied());
        if !faults.is_empty() {
            broken += 1;
            first.get_or_insert(format!(
                "{name}, paint {paint}: {} faults, {}",
                faults.len(),
                faults[0]
            ));
        }
        last = seen;
    }
    let frame = pane.published.clone().expect("a frame");
    let settles = see(&pane.view, &pane.config, &frame, &KeptScreen::default());
    for (slot, settled) in &settles.ink {
        let shown = last.ink[slot];
        if (shown - settled).abs() > 0.5 {
            broken += 1;
            first.get_or_insert(format!(
                "{name}: bar {slot} settled on {shown}, not {settled}"
            ));
        }
    }
    (judged, broken, first)
}

#[test]
fn nothing_drawn_on_the_trail_is_ever_cleared() {
    let panes = [
        (btc(), LATE, (200.0, true), DARK),
        (btc(), 2, (200.0, true), LIT),
        (btc(), LATE, (200.0, false), LIGHT),
        (win(), LATE, (0.0, true), DARK),
    ];
    // Every look of the prints and every look of the book is on some pane.
    let looks = panes.iter().enumerate().flat_map(|(at, pane)| {
        [0, 1, 2, 3].map(|look| (*pane, Look::ALL[look], HEATS[(at + look) % HEATS.len()]))
    });
    // One thread a pane: thousands of paints, each built by a real engine.
    let runs = std::thread::scope(|scope| {
        let running: Vec<_> = looks
            .map(|(case, look, heat)| {
                scope.spawn(move || {
                    let (_, late, tape, _) = case;
                    let named = events().into_iter().map(|(name, steps)| {
                        let (judged, bad, first) = run(Pane::open(case, look, heat), name, &steps);
                        let first = first.map(|fault| {
                            format!("{bad} broken: {look:?}, tape {tape:?}, {late} late: {fault}")
                        });
                        (judged, bad, first)
                    });
                    named.collect::<Vec<_>>()
                })
            })
            .collect();
        let done = running.into_iter();
        done.flat_map(|pane| pane.join().expect("a pane"))
            .collect::<Vec<_>>()
    });
    let judged: usize = runs.iter().map(|(judged, ..)| judged).sum();
    let broken: usize = runs.iter().map(|(_, broken, _)| broken).sum();
    let faults: Vec<_> = runs.into_iter().filter_map(|(.., fault)| fault).collect();
    let list = faults.join("\n");
    assert!(
        faults.is_empty(),
        "{broken} of {judged} paints broken\n{list}"
    );
}

/// Each layer the screen keeps is painted on the bars a frame lacks.
#[test]
fn every_layer_the_screen_keeps_is_painted_on_bars_the_frame_lacks() {
    let mut pane = Pane::open((btc(), 0, (0.0, true), DARK), Look::Prints, HEATS[0]);
    // The feed lost its book for a bar, so there is a gap to keep too.
    let lost = quantick_orderbook::DepthEvent::Status {
        symbol: "TEST".to_owned(),
        generation: 1,
        status: quantick_orderbook::DepthStatus::Disconnected {
            error_class: "test",
        },
    };
    // A whole price level pulled that no print explains.
    let next = 11 + 2 * OPEN_BARS as u64 - 1;
    let update = |id: u64, at_ms: i64, quantity: i64| quantick_orderbook::DepthEvent::Update {
        symbol: "TEST".to_owned(),
        generation: 1,
        event_time_ms: BAR_MS * OPEN_BARS as i64 + at_ms,
        delta: quantick_orderbook::BookDelta::new(
            id,
            id,
            (11..=20)
                .map(|ticks| btc().level(-ticks, quantity))
                .collect(),
            vec![],
        ),
    };
    pane.config.min_unattributed_reduction = 0.0;
    pane.config.min_unattributed_pull_share = 0.0;
    pane.configure();
    // Wide enough for the reductions no print explains.
    pane.step(Step::PxPerBar(13.0));
    for (id, at_ms, quantity) in [(next, 700, 1), (next + 1, 900, 2)] {
        (pane.engine).handle_depth_event_at(update(id, at_ms, quantity), 0);
    }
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
    pane.reading = Some((
        Arc::clone(pane.published.as_ref().expect("a frame")),
        usize::MAX,
    ));
    pane.paint();
    let frame = pane.published.clone().expect("a frame");
    let framed = frame.first_bar_index..frame.first_bar_index + frame.slot_count;
    let seen = layers(&pane.view, &pane.config, &frame, &pane.kept);
    assert!(
        framed.end < pane.visible().1,
        "{framed:?} covers {:?}",
        pane.visible()
    );
    for stage in [
        FrameStage::Coverage,
        FrameStage::Bubbles,
        FrameStage::LiquidityEvents,
    ] {
        let painted = (seen.iter()).any(|(named, at)| *named == stage && !at.prims.is_empty());
        assert!(painted, "{stage:?}: nothing kept");
    }
    let marks = pane.kept.marks(framed.end..pane.visible().1);
    let kept = |held: fn(&HeatmapProjection) -> bool| marks.iter().any(|run| held(&run.projection));
    assert!(kept(|of| !of.gaps.is_empty()), "no gap kept");
    assert!(
        kept(|of| of.liquidity_events.iter().next().is_some()),
        "no reduction kept"
    );
}
