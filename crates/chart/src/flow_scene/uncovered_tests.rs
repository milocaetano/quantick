//! No slot of the candles' pane is ever bare canvas: across a scripted pan,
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
use quantick_orderflow::projection::{BEFORE_CAPTURE, BOOK_NOT_CURRENT, gap_label};
use rust_decimal::Decimal;

use super::bubble_support::{kept_only, rect};
use super::pane::{DepthPass, depth_layers};
use super::uncovered::{
    KeptHeat, PENDING_DEPTH_LABEL, Uncovered, uncovered_bands, uncovered_depth, uncovered_slots,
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

/// A book that stopped being current is never carried: the forward space
/// says so instead.
#[test]
fn a_book_no_longer_current_is_labelled_not_carried() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let viewport = pushed_into_the_margin();
        let frame = VisibleOrderflow {
            current_book_live: false,
            ..frame(&mut engine, asset, visible(&viewport, BARS))
        };
        let shown = layout(&viewport, BARS, &frame);
        let not_current = Uncovered::NoBook(gap_label(BOOK_NOT_CURRENT));
        assert_eq!(kinds(shown, &frame), [not_current]);
        let layer = uncovered_depth(
            shown,
            &frame,
            &OrderflowRenderStyle::default(),
            nothing_kept(&KeptScreen::default(), asset),
        )
        .unwrap();
        assert!(texts(&layer.prims).any(|text| text == gap_label(BOOK_NOT_CURRENT)));
    }
}

/// A pane that previews its book in the forward space keeps the last known
/// one there through a lull: no gap is filled or labelled over it.
#[test]
fn a_previewed_book_is_not_labelled_over_in_a_lull() {
    for asset in [btc(), win()] {
        let mut engine = asset.engine();
        let viewport = pushed_into_the_margin();
        let mut frame = VisibleOrderflow {
            current_book_live: false,
            ..frame(&mut engine, asset, visible(&viewport, BARS))
        };
        let projection = Arc::make_mut(&mut frame.projection);
        let mut row = (projection.cells.first().cloned()).expect("the fixture's book has rows");
        row.current_book = true;
        Arc::make_mut(&mut projection.cells).push(row);
        let shown = layout(&viewport, BARS, &frame);
        let mut style = OrderflowRenderStyle::default();
        style.live_lane.forward_book_preview = true;
        let labelled = uncovered_depth(
            shown,
            &frame,
            &style,
            nothing_kept(&KeptScreen::default(), asset),
        )
        .is_some_and(|layer| texts(&layer.prims).any(|text| text == gap_label(BOOK_NOT_CURRENT)));
        assert!(!labelled);
    }
}

/// Venue bars before the first state bar never had a book: a labelled band,
/// never an empty one.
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
        let before = Uncovered::NoBook(gap_label(BEFORE_CAPTURE));
        assert_eq!(kinds(shown, &frame), [before]);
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
