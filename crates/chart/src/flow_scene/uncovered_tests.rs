//! No slot of the candles' pane passes for an empty book: across a scripted pan,
//! a worker behind the live edge, the forward space and a book that stopped,
//! every visible stretch has cells, a carried book or a labelled band — for a
//! fine-tick (BTC-like) and a coarse-tick (WIN-like) book alike.

use std::sync::Arc;

use quantick_appearance::scene::{ScenePrim, texts};
use quantick_engine::Bar;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, SettledAge, VisibleOrderflow};
use quantick_orderflow::kept_screen::{KeptScreen, PaintAsk, Shows};
use quantick_orderflow::projection::{
    BEFORE_CAPTURE, GapPrimitive, HISTORY_EVICTED, HeatmapProjection,
};
use rust_decimal::Decimal;

use super::bubble_support::{kept_only, rect};
use super::pane::{DepthPass, depth_layers};
use super::uncovered::{
    KeptHeat, PENDING_DEPTH_LABEL, Uncovered, book_start, book_start_line, uncovered_bands,
    uncovered_depth, uncovered_slots,
};
use crate::flow_geometry::{ProjectedLayout, overscan, overscan_reach};
use crate::viewport::Viewport;

pub(super) const SYMBOL: &str = "TEST";
pub(super) const BAR_MS: i64 = 1_000;
pub(super) const BARS: usize = 120;
const WIDTH: f32 = 400.0;
const PX_PER_BAR: f32 = 10.0;

/// One instrument: its price, tick and how many levels rest each side.
#[derive(Clone, Copy)]
pub(super) struct Asset {
    pub(super) price: i64,
    tick: Decimal,
    levels: i64,
}

/// A BTC-like book: tenths of a dollar around 47,000.
pub(super) fn btc() -> Asset {
    Asset {
        price: 47_000,
        tick: Decimal::new(1, 1),
        levels: 40,
    }
}

/// A WIN-like book: five points around 165,500.
pub(super) fn win() -> Asset {
    Asset {
        price: 165_500,
        tick: Decimal::from(5),
        levels: 20,
    }
}

impl Asset {
    pub(super) fn level(self, ticks: i64, quantity: i64) -> BookLevel {
        let price = Decimal::from(self.price) + self.tick * Decimal::from(ticks);
        BookLevel::new(price, Decimal::from(quantity)).expect("a positive level")
    }

    pub(super) fn price_range(self) -> (f64, f64) {
        let span: f64 = (self.tick * Decimal::from(self.levels + 2))
            .to_string()
            .parse()
            .expect("a decimal span");
        (self.price as f64 - span, self.price as f64 + span)
    }

    pub(super) fn bars(self) -> Vec<Bar> {
        (0..BARS as i64)
            .map(|index| {
                let open_time = BAR_MS * (index + 1);
                Bar {
                    open_time,
                    close_time: open_time + BAR_MS - 1,
                    open: Decimal::from(self.price),
                    high: Decimal::from(self.price) + self.tick,
                    low: Decimal::from(self.price) - self.tick,
                    close: Decimal::from(self.price),
                    buy_volume: Decimal::ONE,
                    sell_volume: Decimal::ONE,
                    trade_count: 2,
                }
            })
            .collect()
    }

    /// A book captured at the first bar's open and moving every half bar
    /// through the last one.
    fn engine(self) -> BookEngine {
        let mut engine = self.captured();
        self.feed(&mut engine, 0..BARS);
        engine
    }

    /// An engine whose capture opens with the first bar.
    pub(super) fn captured(self) -> BookEngine {
        let mut engine = BookEngine::new(SYMBOL);
        engine.set_enabled(true, 1);
        let side = |sign: i64| -> Vec<BookLevel> {
            (1..=self.levels)
                .map(|ticks| self.level(sign * ticks, 5 + ticks % 7))
                .collect()
        };
        engine.handle_depth_event_at(
            DepthEvent::Snapshot {
                symbol: SYMBOL.to_owned(),
                generation: 1,
                observed_at_ms: BAR_MS,
                effective_at_ms: BAR_MS,
                price_step: Some(self.tick),
                snapshot: BookSnapshot::new(
                    10,
                    side(-1),
                    side(1),
                    BookCoverage::Limited {
                        levels_per_side: 1000,
                    },
                ),
            },
            BAR_MS,
        );
        engine
    }

    /// The book's moves over `bars`, two a bar.
    pub(super) fn feed(self, engine: &mut BookEngine, bars: std::ops::Range<usize>) {
        for step in (bars.start * 2).saturating_sub(1)..bars.end * 2 - 1 {
            let at_ms = BAR_MS * 3 / 2 + step as i64 * BAR_MS / 2;
            let id = 11 + step as u64;
            let quantity = 3 + (step as i64 % 5);
            let delta = BookDelta::new(id, id, vec![self.level(-1, quantity)], vec![]);
            let update = DepthEvent::Update {
                symbol: SYMBOL.to_owned(),
                generation: 1,
                event_time_ms: at_ms,
                delta,
            };
            engine.handle_depth_event_at(update, at_ms);
        }
    }
}

/// The frame the worker builds over global slots `start..end` of the bars.
fn frame(engine: &mut BookEngine, asset: Asset, window: (usize, usize)) -> VisibleOrderflow {
    frame_aged(engine, asset, window, SettledAge::Due)
}

/// [`frame`] with the settled half last built `age` ago.
fn frame_aged(
    engine: &mut BookEngine,
    asset: Asset,
    (start, end): (usize, usize),
    age: SettledAge,
) -> VisibleOrderflow {
    let bars = asset.bars();
    let request = ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: start,
        zoom_slots: overscan_reach(WIDTH, PX_PER_BAR),
        closed: bars[start..end].to_vec(),
        partial: None,
        lane: false,
        on_newest_bar: end == bars.len(),
        lane_reference_ms: None,
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range: asset.price_range(),
        dot_zoom: None,
    };
    engine
        .project(&request, age)
        .expect("a frame over a recorded book")
        .as_ref()
        .clone()
}

/// A pane that has drawn nothing yet.
fn nothing_kept(screen: &KeptScreen, asset: Asset) -> KeptHeat<'_> {
    KeptHeat {
        screen,
        axis: asset.price_range(),
    }
}

fn viewport() -> Viewport {
    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(PX_PER_BAR);
    viewport
}

/// The slots `viewport` shows of `total` bars.
fn visible(viewport: &Viewport, total: usize) -> (usize, usize) {
    viewport.visible_range(WIDTH, total)
}

fn layout<'a>(
    viewport: &'a Viewport,
    total: usize,
    frame: &VisibleOrderflow,
) -> ProjectedLayout<'a> {
    ProjectedLayout::new(
        rect(WIDTH, 200.0),
        viewport,
        total,
        frame.first_bar_index,
        frame.slot_count,
        0.0,
    )
}

/// Every pixel column of the candles' pane that neither falls in a frame slot
/// holding cells or a gap nor in an uncovered band.
fn unexplained(layout: ProjectedLayout<'_>, frame: &VisibleOrderflow) -> Vec<f32> {
    let history = layout.history_rect();
    let bands = uncovered_bands(layout, frame);
    let (first, slots) = (frame.first_bar_index, frame.slot_count);
    let projection = &frame.projection;
    let mut holes = Vec::new();
    let mut x = history.left + 0.5;
    while x < history.right {
        let banded = bands
            .iter()
            .any(|band| (band.rect.left..=band.rect.right).contains(&x));
        let span = layout.slot_edge_x(first)..=layout.slot_edge_x(first + slots);
        let covered = span.contains(&x) && {
            let slot = (0..slots)
                .find(|&slot| x < layout.slot_edge_x(first + slot + 1))
                .unwrap_or(slots - 1);
            let (x0, x1) = (slot as f64 / slots as f64, (slot + 1) as f64 / slots as f64);
            projection
                .heat_cells()
                .any(|cell| cell.x1 > x0 && cell.x0 < x1)
                || projection.gaps.iter().any(|gap| gap.x1 > x0 && gap.x0 < x1)
        };
        if !banded && !covered {
            holes.push(x);
        }
        x += 1.0;
    }
    holes
}

fn kinds(layout: ProjectedLayout<'_>, frame: &VisibleOrderflow) -> Vec<Uncovered> {
    uncovered_bands(layout, frame)
        .iter()
        .map(|band| band.kind)
        .collect()
}

fn pushed_into_the_margin() -> Viewport {
    let mut viewport = viewport();
    viewport.pan_pixels(-200.0, BARS);
    viewport.clamp_to_window(WIDTH, BARS);
    viewport
}

/// A drag across the history, each step drawn first with the last frame (the
/// worker has not rebuilt yet) and then with a fresh one: neither leaves a
/// column unexplained, and a past slice never carries its book forward.
#[test]
fn a_scripted_pan_never_exposes_an_unexplained_column() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let mut viewport = viewport();
        let mut held = frame(&mut engine, asset, visible(&viewport, BARS));
        assert!(unexplained(layout(&viewport, BARS, &held), &held).is_empty());
        let drags = [120.0, 80.0, 200.0, -60.0, -150.0, 40.0, -400.0, -90.0];
        for (step, dx) in drags.into_iter().enumerate() {
            viewport.pan_pixels(dx, BARS);
            viewport.clamp_to_window(WIDTH, BARS);
            let shown = layout(&viewport, BARS, &held);
            assert_eq!(
                unexplained(shown, &held),
                Vec::<f32>::new(),
                "held, step {step}"
            );
            if !held.on_newest_bar {
                assert!(
                    !kinds(shown, &held).contains(&Uncovered::CarriedBook),
                    "step {step}: {:?}",
                    kinds(shown, &held)
                );
            }
            held = frame(&mut engine, asset, visible(&viewport, BARS));
            let rebuilt = layout(&viewport, BARS, &held);
            assert_eq!(
                unexplained(rebuilt, &held),
                Vec::<f32>::new(),
                "rebuilt, step {step}"
            );
        }
    }
}

/// A held past slice dragged both ways reads as loading on either edge: a
/// light veil, never a caption that flashes with every rebuild.
#[test]
fn a_held_frame_reads_as_loading_on_both_edges() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let mut viewport = viewport();
        viewport.pan_pixels(300.0, BARS);
        let held = frame(&mut engine, asset, visible(&viewport, BARS));
        for (dx, kind) in [(100.0, Uncovered::Pending), (-200.0, Uncovered::Pending)] {
            viewport.pan_pixels(dx, BARS);
            let shown = layout(&viewport, BARS, &held);
            assert_eq!(kinds(shown, &held), [kind], "dx {dx}");
            let style = OrderflowRenderStyle::default();
            let layer = uncovered_depth(
                shown,
                &held,
                &style,
                nothing_kept(&KeptScreen::default(), asset),
            )
            .expect("a band");
            assert_eq!(texts(&layer.prims).count(), 0, "dx {dx}: no caption");
        }
    }
}

/// Bars still being read carry the nearest book only back to where the book
/// kept begins; the older ones keep the pane's own background, with no fill
/// and no words, as do bars an earlier frame found no book for. Bars whose
/// book was recorded and evicted since are filled.
#[test]
fn bars_older_than_the_book_show_no_book_carried() {
    let asset = btc();
    let bars = asset.bars();
    let viewport = viewport();
    let (start, end) = visible(&viewport, BARS);
    let (first, book) = (end - 2, end - 4);
    let held = VisibleOrderflow {
        book_from_ms: Some(bars[book].open_time),
        ..frame(&mut asset.engine(), asset, (first, end))
    };
    let mut found_none = frame(&mut asset.engine(), asset, (start, book - 3));
    let slots = found_none.slot_count;
    let grouping = found_none.projection.effective_grouping;
    let mut empty = HeatmapProjection::empty(true, grouping);
    empty.price_window = found_none.projection.price_window;
    found_none.projection = Arc::new(empty);
    assert!(slots > 1, "bars to go back to");
    let paint = |screen: &mut KeptScreen, published| {
        let ask = PaintAsk {
            first_slot: start,
            opens: bars[start..end].iter().map(|bar| bar.open_time),
            bucket: Decimal::ONE,
            axis: asset.price_range(),
        };
        screen
            .open_paint(ask, Some(&Arc::new(published)))
            .expect("a frame")
    };
    let gone = start + 2;
    for (show_gaps, earlier, evicted) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (true, false, true),
        (false, false, true),
    ] {
        let mut screen = KeptScreen::default();
        if earlier {
            paint(&mut screen, found_none.clone());
        }
        let recorded = bars[if evicted { gone } else { book }].open_time;
        let held = VisibleOrderflow {
            recorded_from_ms: Some(recorded),
            ..held.clone()
        };
        let shown = paint(&mut screen, held);
        assert_eq!(matches!(screen.shows(start), Shows::Drawn(_)), earlier);
        let layout = layout(&viewport, BARS, &shown);
        let left = |slot| layout.slot_edge_x(slot);
        let style = OrderflowRenderStyle {
            show_gaps,
            ..OrderflowRenderStyle::default()
        };
        let kept = nothing_kept(&screen, asset);
        let layer = uncovered_depth(layout, &shown, &style, kept).expect("bars unread");
        let ScenePrim::Quads(heat) = &layer.prims[0] else {
            panic!("the carried book is a mesh");
        };
        let from = (heat.0.iter()).map(|quad| quad.rect[0]);
        assert!((from.fold(f32::INFINITY, f32::min) - left(book)).abs() < 0.5);
        let fills: Vec<_> = (layer.prims.iter())
            .filter_map(|prim| match prim {
                ScenePrim::Rect(rect, ..) => Some((rect[0], rect[2])),
                _ => None,
            })
            .collect();
        let filled = (evicted && show_gaps).then(|| (left(gone), left(book)));
        assert_eq!(fills, Vec::from_iter(filled), "only what was recorded");
        assert_eq!(texts(&layer.prims).count(), 0, "no caption");
    }
}

/// The trader pushed the newest bar into the projection margin (the first
/// screenshot): the forward space carries the current book, row by row.
#[test]
fn the_forward_space_carries_the_current_book() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let viewport = pushed_into_the_margin();
        let frame = frame(&mut engine, asset, visible(&viewport, BARS));
        let shown = layout(&viewport, BARS, &frame);
        assert_eq!(kinds(shown, &frame), [Uncovered::CarriedBook]);
        assert!(unexplained(shown, &frame).is_empty());
        let band = uncovered_bands(shown, &frame)[0].rect;
        assert!(band.width() > 150.0, "the band spans the margin: {band:?}");
        let style = OrderflowRenderStyle::default();
        let layer = uncovered_depth(
            shown,
            &frame,
            &style,
            nothing_kept(&KeptScreen::default(), asset),
        )
        .expect("the forward space is drawn");
        let rows = match &layer.prims[0] {
            ScenePrim::Quads(quads) => quads.0.len(),
            other => panic!("the carried book is one mesh, got {other:?}"),
        };
        let newest = frame.newest_book_cells().count();
        assert!(
            rows >= 2 && rows == newest,
            "{rows} carried rows of {newest}"
        );
    }
}

/// The worker lags the live edge (the earlier black strip): the bars past the
/// frame carry its newest book under the dashed "depth catching up" edge.
#[test]
fn bars_newer_than_the_frame_carry_its_book_while_it_catches_up() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let viewport = viewport();
        let built = VisibleOrderflow {
            on_newest_bar: true,
            ..frame(&mut engine, asset, visible(&viewport, BARS - 5))
        };
        let shown = layout(&viewport, BARS, &built);
        assert_eq!(kinds(shown, &built), [Uncovered::CarriedBook]);
        assert!(unexplained(shown, &built).is_empty());
        let style = OrderflowRenderStyle::default();
        let layers = depth_layers(
            &DepthPass {
                frame: &built,
                layout: shown,
                style: &style,
                tape_live: true,
                pointer: None,
                bbo_lines: false,
                price_range: asset.price_range(),
                bubbles: None,
                pixels_per_point: 1.0,
                kept: kept_only(&KeptScreen::default()),
            },
            &mut (),
        );
        let words: Vec<_> = layers
            .iter()
            .flat_map(|layer| texts(&layer.prims))
            .collect();
        assert!(words.contains(&PENDING_DEPTH_LABEL), "{words:?}");
    }
}

/// Venue bars before the first state bar never had a book: the pane's own
/// background, and the book starts at the first bar cut from trades.
#[test]
fn venue_bars_before_capture_read_as_no_book() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let mut viewport = viewport();
        viewport.pan_pixels(300.0, BARS);
        let (start, end) = visible(&viewport, BARS);
        let prefix = start + 10;
        let frame = frame(&mut engine, asset, (prefix, end));
        let mut shown = layout(&viewport, BARS, &frame);
        shown.prefix_len = prefix;
        assert_eq!(kinds(shown, &frame), [Uncovered::BeforeBook]);
        let start = book_start(shown, &frame).expect("the book starts on screen");
        assert_eq!(start.x, shown.slot_edge_x(prefix));
        assert_eq!(Some(start.from_ms), frame.recorded_from_ms);
        assert!(unexplained(shown, &frame).is_empty());
    }
}

/// A wheel zoom out and a small pan, each drawn with the frame built for the
/// view before it — the worker has not rebuilt yet: over the overscanned
/// slice ([`overscan`]) no stretch reads pending, where a frame built over
/// the visible slice alone left the newly exposed bars a pending band.
#[test]
fn a_wheel_zoom_inside_the_overscan_shows_no_pending_band() {
    fn pending(layout: ProjectedLayout<'_>, frame: &VisibleOrderflow) -> bool {
        kinds(layout, frame).contains(&Uncovered::Pending)
    }
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let mut viewport = viewport();
        viewport.pan_pixels(300.0, BARS);
        viewport.clamp_to_window(WIDTH, BARS);
        let (start, end) = visible(&viewport, BARS);
        let exact = frame(&mut engine, asset, (start, end));
        let held = frame(&mut engine, asset, overscan(start, end, BARS));
        viewport.zoom(0.85);
        assert!(
            pending(layout(&viewport, BARS, &exact), &exact),
            "the visible slice alone leaves the zoomed-out bars pending",
        );
        for (step, dx) in [0.0, 30.0, -30.0].into_iter().enumerate() {
            viewport.pan_pixels(dx, BARS);
            let shown = layout(&viewport, BARS, &held);
            assert!(
                !pending(shown, &held),
                "step {step}: {:?}",
                kinds(shown, &held)
            );
            assert_eq!(unexplained(shown, &held), Vec::<f32>::new(), "step {step}");
        }
    }
}

/// A fast drag outruns the worker, live at the newest bar and held in the
/// past: each step is painted with the frame built for the step before, a
/// jump past the overscan. Every bar a frame already drew shows its heat,
/// moved onto its slot — never a loading band — and the drag builds no
/// sealed bar's tile again.
#[test]
fn a_fast_drag_never_blanks_a_bar_already_drawn() {
    let style = OrderflowRenderStyle::default();
    for (asset, age) in [
        (btc(), SettledAge::Due),
        (win(), SettledAge::Due),
        (btc(), SettledAge::Recent),
        (win(), SettledAge::Recent),
    ] {
        let mut engine = asset.engine();
        let mut screen = KeptScreen::default();
        let mut viewport = viewport();
        let bars = asset.bars();
        // The view's request, and the frame on screen kept, as the pane does.
        let request =
            |viewport: &Viewport, screen: &mut KeptScreen, shown: &Arc<VisibleOrderflow>| {
                let window = overscan_of(viewport);
                let bars_asked = PaintAsk {
                    first_slot: window.0,
                    opens: bars[window.0..window.1].iter().map(|bar| bar.open_time),
                    bucket: Decimal::ONE,
                    axis: asset.price_range(),
                };
                screen.open_paint(bars_asked, Some(shown));
                window
            };
        // A slow drag across the whole history first: every bar is drawn.
        let mut shown = Arc::new(frame(&mut engine, asset, overscan_of(&viewport)));
        for dx in [100.0; 9].into_iter().chain([-100.0; 9]) {
            viewport.pan_pixels(dx, BARS);
            viewport.clamp_to_window(WIDTH, BARS);
            let window = request(&viewport, &mut screen, &shown);
            shown = Arc::new(frame(&mut engine, asset, window));
        }
        let before = engine.heat_block_stats();
        let drags = [-350.0, -350.0, -300.0, 450.0, 380.0, -500.0, 260.0, 600.0];
        for (step, dx) in drags.into_iter().enumerate() {
            viewport.pan_pixels(dx, BARS);
            viewport.clamp_to_window(WIDTH, BARS);
            let window = request(&viewport, &mut screen, &shown);
            let row = format!("{:?} {age:?} step {step}", asset.tick);
            let painted = layout(&viewport, BARS, &shown);
            let bands = uncovered_bands(painted, &shown);
            assert_eq!(
                not_drawn(painted, &shown, &screen),
                [0_usize; 0],
                "{row}: {bands:?}"
            );
            let kept = KeptHeat {
                screen: &screen,
                axis: asset.price_range(),
            };
            let kept_bands: Vec<_> = bands
                .iter()
                .filter(|band| band.kind == Uncovered::Pending)
                .map(|band| band.rect)
                .collect();
            if !kept_bands.is_empty() {
                let layer = uncovered_depth(painted, &shown, &style, kept).expect("drawn");
                let quads = match &layer.prims[0] {
                    ScenePrim::Quads(quads) => &quads.0,
                    other => panic!("{row}: the kept heat is one mesh, got {other:?}"),
                };
                assert!(!quads.is_empty(), "{row}: kept heat drawn");
                let inside = |[x0, _, x1, _]: [f32; 4]| {
                    (kept_bands.iter()).any(|band| x0 >= band.left - 0.5 && x1 <= band.right + 0.5)
                };
                assert!(
                    quads.iter().all(|quad| inside(quad.rect)),
                    "{row}: on its bars"
                );
            }
            shown = Arc::new(frame_aged(&mut engine, asset, window, age));
        }
        let built = engine.heat_block_stats().since(before);
        assert_eq!(built.tiles_built, 0, "{:?} {age:?}: {built:?}", asset.tick);
    }
}

/// The bars on screen neither `frame` nor an earlier one drew.
fn not_drawn(
    layout: ProjectedLayout<'_>,
    frame: &VisibleOrderflow,
    screen: &KeptScreen,
) -> Vec<usize> {
    let slots = uncovered_slots(layout, frame).into_iter().flatten();
    slots
        .filter(|&slot| !matches!(screen.shows(slot), Shows::Drawn(_)))
        .collect()
}

/// The slots the pane requests for `viewport`'s view ([`overscan`]).
fn overscan_of(viewport: &Viewport) -> (usize, usize) {
    let (start, end) = visible(viewport, BARS);
    overscan(start, end, BARS)
}

/// The trader starts a drag at the live edge and pulls the history in from
/// the left, slow to fast, with the worker's own cadence one frame behind
/// the pointer. Every frame answers the view it was asked for, never an
/// older one, so no bar the history holds reads as loading on any frame:
/// a hold of the last frame left the exposed bars a loading band for up to
/// its interval, the black blink at the start of a drag.
#[test]
fn a_drag_from_the_live_edge_never_shows_a_bar_loading() {
    use quantick_orderflow::book_worker::SettledCadence;
    use std::time::{Duration, Instant};
    for (asset, px) in [(btc(), 15.0), (btc(), 60.0), (btc(), 120.0), (win(), 60.0)] {
        let mut engine = asset.engine();
        let mut screen = KeptScreen::default();
        let mut viewport = viewport();
        let bars = asset.bars();
        let mut cadence = SettledCadence::default();
        let start = Instant::now();
        let mut ask = |engine: &mut BookEngine, window: (usize, usize), frame: u64| {
            let request = ProjectionRequest {
                timeline_revision: 0,
                first_bar_index: window.0,
                zoom_slots: overscan_reach(WIDTH, PX_PER_BAR),
                closed: bars[window.0..window.1].to_vec(),
                partial: None,
                lane: false,
                on_newest_bar: window.1 == bars.len(),
                lane_reference_ms: None,
                lane_now_ms: None,
                lane_end_cap_ms: None,
                price_range: asset.price_range(),
                dot_zoom: None,
            };
            let now = start + Duration::from_millis(16 * frame);
            let built = cadence.project(engine, &request, now, Instant::now);
            built.expect("a frame over a recorded book")
        };
        let mut shown = ask(&mut engine, overscan_of(&viewport), 0);
        for frame in 1..=12 {
            let row = format!("{:?} {px} px a frame, frame {frame}", asset.tick);
            viewport.pan_pixels(px, BARS);
            viewport.clamp_to_window(WIDTH, BARS);
            let window = overscan_of(&viewport);
            let bars_asked = PaintAsk {
                first_slot: window.0,
                opens: bars[window.0..window.1].iter().map(|bar| bar.open_time),
                bucket: Decimal::ONE,
                axis: asset.price_range(),
            };
            screen.open_paint(bars_asked, Some(&shown));
            let painted = layout(&viewport, BARS, &shown);
            assert_eq!(not_drawn(painted, &shown, &screen), [0_usize; 0], "{row}");
            shown = ask(&mut engine, window, frame);
            assert_eq!(
                (shown.first_bar_index, shown.slot_count),
                (window.0, window.1 - window.0),
                "{row}: answered where it was asked, never with an older frame"
            );
        }
    }
}

fn gap(x0: f64, x1: f64, reason: &str) -> GapPrimitive {
    GapPrimitive {
        from_generation: None,
        to_generation: None,
        x0,
        x1,
        reason: reason.to_owned(),
        lead_span: None,
    }
}

/// A frame of `slots` slots with `gaps` and a book recorded from 7 s on.
fn gapped(gaps: Vec<GapPrimitive>, slots: usize) -> VisibleOrderflow {
    let grouping = quantick_orderflow::EffectiveGrouping::resolve(
        quantick_orderflow::DisplayGrouping::Native,
        Decimal::ONE,
        Decimal::from(100),
    );
    let mut projection = HeatmapProjection::empty(true, grouping);
    projection.gaps = Arc::new(gaps);
    VisibleOrderflow {
        book_from_ms: Some(7_000),
        recorded_from_ms: Some(7_000),
        ..VisibleOrderflow::fixture(Arc::new(projection), slots)
    }
}

/// The stretch before the first book is the pane's own background with one
/// solid line at its end; a real interruption keeps its fill and its dashes.
#[test]
fn the_stretch_before_the_book_draws_one_line_and_no_slab() {
    let viewport = viewport();
    let first = BARS - 20;
    let style = OrderflowRenderStyle::default();
    let framed = |x1, reason: &str| VisibleOrderflow {
        first_bar_index: first,
        ..gapped(vec![gap(0.0, x1, reason)], 20)
    };
    let starts = framed(0.5, BEFORE_CAPTURE);
    let on = layout(&viewport, BARS, &starts);
    let start = book_start(on, &starts).expect("on screen");
    assert_eq!(
        (start.x, start.from_ms),
        (on.slot_edge_x(first + 10), 7_000)
    );
    let line = book_start_line(on, &starts, &style).expect("a line");
    let pane = on.history_rect();
    let [ScenePrim::Segment(ends, _)] = &line.prims[..] else {
        panic!("one line: {:?}", line.prims);
    };
    assert_eq!(ends, &[[start.x, pane.top], [start.x, pane.bottom]]);
    let background = |frame: &VisibleOrderflow| {
        let context = super::context::RenderContext::new(&frame.projection, on, &style);
        super::heatmap::heatmap_background(context.heat_frame(), None)
            .map_or(0, |layer| layer.prims.len())
    };
    assert_eq!(background(&starts), 0, "no slab and no dashes");
    let context = super::context::RenderContext::new(&starts.projection, on, &style);
    let over = [start.x - 20.0, 100.0];
    let hovered = super::heatmap::heatmap_background(context.heat_frame(), Some(over));
    let prims = hovered.expect("the pointer brings out the reason").prims;
    let words: Vec<_> = texts(&prims).collect();
    assert!(words.contains(&"No book recorded yet"), "{words:?}");
    // Retention took the front of the book. Its bar still holds its heat, so
    // the start it names is the one recorded, never the cut.
    let held = VisibleOrderflow {
        book_from_ms: Some(9_000),
        ..framed(0.5, BEFORE_CAPTURE)
    };
    assert_eq!(book_start(on, &held), Some(start), "a held bar");
    let gaps = vec![
        gap(0.0, 0.5, BEFORE_CAPTURE),
        gap(0.5, 0.7, HISTORY_EVICTED),
    ];
    let gone = VisibleOrderflow {
        first_bar_index: first,
        ..gapped(gaps, 20)
    };
    assert_eq!(book_start(on, &gone), None, "an evicted front");
    // The book kept starts at 10 s, on a bar opened after the one recorded at
    // 7 s was dropped whole: the line would name an older day's book there.
    let opens: Arc<[i64]> = (0..20).map(|slot| slot * 1_000).collect();
    let later = VisibleOrderflow {
        opens: Arc::clone(&opens),
        book_from_ms: Some(10_000),
        ..framed(0.5, BEFORE_CAPTURE)
    };
    assert_eq!(book_start(on, &later), None, "a later bar");
    // Nothing dropped: a book that began just before the bar opened is named.
    let ahead = VisibleOrderflow {
        opens,
        ..framed(0.5, BEFORE_CAPTURE)
    };
    assert_eq!(book_start(on, &ahead), Some(start), "between two bars");
    for (case, frame) in [
        ("an interruption", framed(0.5, "sequence_gap")),
        ("no book on this slice yet", framed(1.0, BEFORE_CAPTURE)),
    ] {
        assert_eq!(book_start(on, &frame), None, "{case}");
    }
    assert!(background(&framed(0.5, "sequence_gap")) > 1);
}

/// Beside the tape a book that began within the newest bar starts at that
/// bar's edge on the candles, and at its own instant on the tape.
#[test]
fn a_book_begun_within_the_newest_bar_marks_both_sides() {
    let viewport = viewport();
    let first = BARS - 9;
    let at = |x1: f64| {
        // Nine bars and the tape: the last tenth is the tape's.
        let gaps = vec![gap(0.0, x1, BEFORE_CAPTURE), gap(0.9, 0.91, BEFORE_CAPTURE)];
        VisibleOrderflow {
            first_bar_index: first,
            live_edge: Some(quantick_orderflow::LiveEdge {
                now_ms: 60_000,
                window_ms: 60_000,
                reference_ms: 60_000,
                on_newest_bar: true,
            }),
            ..gapped(gaps, 10)
        }
    };
    let style = OrderflowRenderStyle::default();
    for (case, x1, marks) in [("begun", 0.95, 1), ("no book yet", 1.0, 0)] {
        let frame = at(x1);
        let area = rect(WIDTH, 200.0);
        let layout = ProjectedLayout::new(area, &viewport, BARS, first, 10, 100.0);
        let start = book_start(layout, &frame).map(|start| start.x);
        let edge = layout.slot_edge_x(BARS - 1);
        assert_eq!(start, (marks == 1).then_some(edge), "{case}");
        let context = super::context::RenderContext::new(&frame.projection, layout, &style);
        let layer = super::heatmap::heatmap_background(context.heat_frame(), None);
        let lines: Vec<_> = (layer.iter().flat_map(|layer| &layer.prims))
            .filter_map(|prim| match prim {
                ScenePrim::Segment([[x, _], _], _) => Some(*x),
                _ => None,
            })
            .collect();
        let expected = (marks == 1).then(|| layout.x(x1));
        assert_eq!(lines, Vec::from_iter(expected), "{case}");
    }
}
