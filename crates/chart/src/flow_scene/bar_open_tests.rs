//! The candles' newest bar through its opening. A bar opens on a print, ahead
//! of the next book update, so for a moment no recorded book reaches it; it
//! shows the last known book then, never bare canvas, and a lost book clears it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use quantick_engine::{Bar, Side, Trade};
use quantick_orderbook::{BookDelta, DepthEvent, DepthStatus};
use quantick_orderflow::HeatmapConfig;
use quantick_orderflow::book_worker::SettledCadence;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, VisibleOrderflow};
use quantick_orderflow::frame_stages::FrameStage;
use quantick_orderflow::kept_screen::{KeptScreen, PaintAsk};
use quantick_orderflow::projection::DotZoom;
use rust_decimal::Decimal;

use super::bubble_support::{kept_only, rect};
use super::kept_rule_tests::rows_at;
use super::pane::{DepthPass, named_depth_layers};
use super::uncovered_tests::{Asset, BAR_MS, SYMBOL, btc, win};
use crate::flow_geometry::{ProjectedLayout, overscan_reach};
use crate::viewport::Viewport;

const TRAIL: f32 = 400.0;
const LANE: f32 = 200.0;
const HEIGHT: f32 = 200.0;
const CANVAS: [u8; 4] = [8, 10, 14, 255];
const PAINT_MS: i64 = 16;
/// The book confirms this often, and reaches the pane this late.
const BOOK_MS: i64 = 100;
const BOOK_LATE_MS: i64 = 30;
const WINDOW_MS: i64 = 2_000;
/// The first paint: the tape and the book have run for a while.
const FIRST_MS: i64 = 4 * BAR_MS;
const LAST_MS: i64 = 12 * BAR_MS;

/// How a bar opens.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Opens {
    /// On the clock, at its first print.
    Every(i64),
    /// After so many prints: some such bars live and die between two books.
    Prints(usize),
}

impl Opens {
    fn bars(self, trades: &[Trade]) -> Vec<Bar> {
        let runs: Vec<&[Trade]> = match self {
            Self::Every(ms) => trades
                .chunk_by(|a, b| a.timestamp_ms / ms == b.timestamp_ms / ms)
                .collect(),
            Self::Prints(count) => trades.chunks(count).collect(),
        };
        (runs.into_iter())
            .map(|run| {
                let mut bar = Bar::opened_by(&run[0]);
                bar.close_time = run[run.len() - 1].timestamp_ms;
                bar.trade_count = run.len() as u64;
                bar
            })
            .collect()
    }
}

/// Prints at uneven steps, from the book's capture on.
fn trades(asset: Asset) -> Vec<Trade> {
    let mut at_ms = BAR_MS;
    (1..)
        .map(|id: u64| {
            at_ms += 9 + (id as i64 * 37) % 71;
            Trade {
                agg_id: id,
                timestamp_ms: at_ms,
                price: Decimal::from(asset.price),
                quantity: Decimal::ONE,
                side: Side::Buy,
            }
        })
        .take_while(|trade| trade.timestamp_ms <= LAST_MS)
        .collect()
}

/// One paint: the time, how many bars there are, and each newest bar's pixel
/// rows, the newest last, as far as they stand from the canvas.
struct Paint {
    now_ms: i64,
    bars: usize,
    newest: Vec<Vec<f32>>,
}

impl Paint {
    /// Whether any of the newest bars is canvas over half its height.
    fn bare(&self) -> bool {
        (self.newest.iter())
            .any(|rows| 2 * rows.iter().filter(|ink| **ink > 0.0).count() < rows.len())
    }
}

/// Every paint of a pane with a live tape. The book is lost at `lost_ms`, and
/// its best bid changes size at each update while it `moves`.
fn paints(
    (asset, opens, native): (Asset, Opens, bool),
    moves: bool,
    lost_ms: Option<i64>,
) -> Vec<Paint> {
    let mut config = HeatmapConfig {
        enabled: true,
        show_aggressions: true,
        ..HeatmapConfig::default()
    };
    config.live_lane.enabled = true;
    config.live_lane.forward_book_preview = true;
    config.live_lane.native_tape = native;
    config.live_lane.window = quantick_orderflow::LaneWindow::Fixed { ms: WINDOW_MS };
    config.volume_dots.enabled = native;
    let mut engine: BookEngine = asset.captured();
    engine.apply_visual_config(config.clone());

    let mut viewport = Viewport::new();
    viewport.set_px_per_bar(12.0);
    let style = OrderflowRenderStyle::from_config(&config, CANVAS);
    let (started, mut cadence) = (Instant::now(), SettledCadence::default());
    let (mut kept, mut published) = (KeptScreen::default(), None::<Arc<VisibleOrderflow>>);
    let (trades, mut printed, mut book_ms) = (trades(asset), 0, BAR_MS);
    let mut paints = vec![];
    let mut now_ms = BAR_MS + PAINT_MS;
    while now_ms <= LAST_MS {
        while book_ms + BOOK_MS + BOOK_LATE_MS <= now_ms
            && lost_ms.is_none_or(|lost| book_ms + BOOK_MS < lost)
        {
            book_ms += BOOK_MS;
            let id = 10 + ((book_ms - BAR_MS) / BOOK_MS) as u64;
            let bids = moves.then(|| asset.level(-1, 3 + id as i64 % 5));
            let update = DepthEvent::Update {
                symbol: SYMBOL.to_owned(),
                generation: 1,
                event_time_ms: book_ms,
                delta: BookDelta::new(id, id, bids.into_iter().collect(), vec![]),
            };
            engine.handle_depth_event_at(update, book_ms);
        }
        if lost_ms.is_some_and(|lost| lost <= now_ms && now_ms < lost + PAINT_MS) {
            let lost = DepthEvent::Status {
                symbol: SYMBOL.to_owned(),
                generation: 1,
                status: DepthStatus::Disconnected {
                    error_class: "test",
                },
            };
            engine.handle_depth_event_at(lost, now_ms);
        }
        while let Some(trade) = trades.get(printed).filter(|t| t.timestamp_ms <= now_ms) {
            engine.record_trade(trade);
            printed += 1;
        }
        let mut bars = opens.bars(&trades[..printed]);
        let total = bars.len();
        let Some(partial) = bars.pop() else {
            now_ms += PAINT_MS;
            continue;
        };
        let start = viewport.visible_range(TRAIL, total).0;
        let request = ProjectionRequest {
            timeline_revision: printed as u64,
            first_bar_index: start,
            zoom_slots: overscan_reach(TRAIL, viewport.px_per_bar()),
            closed: bars[start..].to_vec(),
            partial: Some(partial),
            lane: true,
            on_newest_bar: true,
            lane_reference_ms: Some(BAR_MS),
            lane_now_ms: native.then_some(now_ms),
            lane_end_cap_ms: None,
            price_range: asset.price_range(),
            dot_zoom: native.then(|| DotZoom {
                native_tape: true,
                tape_window_ms: BOOK_MS,
                tape_level_ticks: 1,
                candle_level_ticks: 1,
                lane_bars: vec![],
                tape_lead_share: 0.0,
            }),
        };
        let ask = PaintAsk {
            first_slot: start,
            opens: (request.closed.iter().chain(&request.partial)).map(|bar| bar.open_time),
            bucket: Decimal::ONE,
            axis: request.price_range,
        };
        // The worker answers one paint late.
        let frame = kept.open_paint(ask, published.as_ref());
        let at = started + Duration::from_millis(now_ms as u64);
        published = cadence.project(&mut engine, &request, at, || at);
        if let Some(frame) = frame.filter(|_| now_ms >= FIRST_MS) {
            let layout = ProjectedLayout::new(
                rect(TRAIL + LANE, HEIGHT),
                &viewport,
                total,
                frame.first_bar_index,
                frame.slot_count,
                LANE,
            );
            let pass = DepthPass {
                frame: &frame,
                layout,
                style: &style,
                kept: kept_only(&kept),
                tape_live: true,
                pointer: None,
                bbo_lines: false,
                price_range: request.price_range,
                bubbles: None,
                pixels_per_point: 1.0,
            };
            let heat: Vec<_> = (named_depth_layers(&pass, &mut ()).into_iter())
                .filter(|(of, _)| matches!(of, FrameStage::HeatCells | FrameStage::Coverage))
                .map(|(_, layer)| layer)
                .collect();
            let middle = |slot| (layout.slot_edge_x(slot) + layout.slot_edge_x(slot + 1)) / 2.0;
            let newest = (total.saturating_sub(4).max(start)..total).map(middle);
            paints.push(Paint {
                now_ms,
                bars: total,
                newest: (newest.filter(|x| *x < TRAIL))
                    .map(|x| rows_at(&heat, CANVAS, x).to_vec())
                    .collect(),
            });
        }
        now_ms += PAINT_MS;
    }
    paints
}

/// Bars on the clock and bars by count, in a fine and a coarse tick, beside a
/// tape on the pane's clock and one on its own events.
fn cases() -> impl Iterator<Item = (Asset, Opens, bool)> {
    let opens = [Opens::Every(BAR_MS), Opens::Prints(12), Opens::Prints(2)];
    (opens.into_iter())
        .flat_map(|opens| [btc(), win()].map(|asset| (asset, opens)))
        .flat_map(|(asset, opens)| [false, true].map(|native| (asset, opens, native)))
}

#[test]
fn a_bar_that_opens_ahead_of_the_book_shows_the_last_known_one() {
    let mut failures = vec![];
    for case in cases() {
        let paints = paints(case, true, None);
        let opened = paints[paints.len() - 1].bars - paints[0].bars;
        assert!(opened >= 6, "{:?}: only {opened} bars opened", case.1);
        let bare: Vec<i64> = (paints.iter().filter(|paint| paint.bare()))
            .map(|paint| paint.now_ms)
            .collect();
        if !bare.is_empty() {
            failures.push(format!(
                "{:?}, native tape {}, price {}: {} of {} paints bare over {opened} openings, first at {} ms",
                case.1, case.2, case.0.price, bare.len(), paints.len(), bare[0]
            ));
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The book standing still, what the opening bar shows is what it settles on,
/// but for the seam between two levels, which the strip ahead does not draw.
#[test]
fn the_book_a_bar_opened_on_keeps_its_colour_once_the_next_update_lands() {
    for case in cases() {
        let paints = paints(case, false, None);
        for pair in paints
            .windows(2)
            .filter(|pair| pair[0].bars == pair[1].bars)
        {
            let inks = |paint: &Paint| paint.newest.concat();
            let recoloured = (inks(&pair[0]).into_iter().zip(inks(&pair[1])))
                .any(|(was, now)| was > 0.0 && now > 0.0 && (was - now).abs() > 1.0);
            assert!(
                !recoloured && !pair[1].bare(),
                "{:?}, native tape {}: another picture at {} ms",
                case.1,
                case.2,
                pair[1].now_ms
            );
        }
    }
}

#[test]
fn a_bar_that_opens_after_the_book_was_lost_shows_none() {
    const LOST_MS: i64 = 8 * BAR_MS + 200;
    for case in cases() {
        let paints = paints(case, true, Some(LOST_MS));
        let since = |paint: &&Paint| paint.now_ms >= LOST_MS + BAR_MS + 500;
        let after: Vec<_> = paints.iter().filter(since).collect();
        assert!(!after.is_empty());
        for paint in after {
            let newest = paint.newest.last().expect("the newest bar");
            assert!(
                newest.iter().all(|ink| *ink == 0.0),
                "{:?}, native tape {}: a lost book drawn at {} ms",
                case.1,
                case.2,
                paint.now_ms
            );
        }
    }
}
