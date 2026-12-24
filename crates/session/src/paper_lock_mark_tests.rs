//! The lock's marks on a tab: how a scene draws them, the axis menu's
//! section, and a menu pick reaching the shared settings. Where the marks
//! stand is `quantick_paper::trading_lock`'s tests; these read the prices
//! back only to find the shapes.
//!
//! The approved mock's day: -340 so far against a 1200 limit, long 2 at
//! 172400, locking at 171970 and back to zero at 172570.

use std::path::PathBuf;

use quantick_chart::geometry::PriceScale;
use quantick_chart_interaction::pane::{LockMarkPick, MenuIntent};
use quantick_chart_interaction::pane_menu::{Event, Kind};
use quantick_drawings::{FontSpec, MarkScene, MarkShape, Px, PxRect, TextMetrics};
use quantick_engine::civil::CivilDate;
use quantick_engine::{Side, Trade};
use quantick_paper::PaperAccount;
use quantick_paper::trading_lock::{LockDay, LockHandle, MarkDisplay, TradingLock};
use rust_decimal::Decimal;
use serde_json::json;

use crate::paper::{MarkFrame, TabPaper, share_pending};
use crate::scratch::ScratchFile;

const ENTRY: i64 = 172_400;
/// The candles' plot and the price axis beside it.
const CHART: PxRect = PxRect::from_min_max(Px::new(0.0, 0.0), Px::new(600.0, 400.0));
const GUTTER: PxRect = PxRect::from_min_max(Px::new(600.0, 0.0), Px::new(680.0, 400.0));

/// Seven pixels a character, twelve a line.
struct Fixed;

impl TextMetrics for Fixed {
    fn size(&self, text: &str, _font: FontSpec) -> Px {
        Px::new(text.chars().count() as f32 * 7.0, 12.0)
    }
}

fn print(agg_id: u64, price: i64) -> Trade {
    Trade {
        agg_id,
        timestamp_ms: 0,
        price: Decimal::from(price),
        quantity: Decimal::ONE,
        side: Side::Buy,
    }
}

/// A tab on SIM at 172400 whose lock's day is -340 under a 1200 net limit,
/// holding a long of `lots` when `lots` is above zero, the ticket set to 2.
fn tab(lots: u32) -> TabPaper {
    let day: LockDay = serde_json::from_value(json!({
        "session_date": "2026-12-03",
        "rules": { "daily_loss": { "enabled": true, "limit_points": "1200" } },
        "routes": { "sim": { "net_points": "-340" } },
    }))
    .expect("a day the store could have written");
    let lock = LockHandle::new(TradingLock::new(day.rules.clone(), Some(day)));
    lock.tell(
        0,
        CivilDate::from_ymd(2026, 12, 3),
        quantick_paper::trading_lock::ClockTime::hm(9, 0),
    );
    let mut account = PaperAccount::with_trades_dir(PathBuf::new());
    account.set_trading_lock(lock);
    let mut paper = TabPaper::new(account);
    paper.seed(&print(0, ENTRY));
    if lots > 0 {
        paper.desk.ticket.qty_text = lots.to_string();
        paper.market(Side::Buy);
        paper.on_trade(&print(1, ENTRY));
    }
    paper.desk.ticket.qty_text = "2".to_owned();
    paper
}

/// Prices `lo..hi` over the plot's height.
fn window(lo: f64, hi: f64) -> PriceScale {
    PriceScale::from_range(lo, hi, CHART.min.y, CHART.max.y)
}

fn scene(paper: &TabPaper, scale: &PriceScale, pointer: Option<Px>) -> MarkScene {
    let frame = MarkFrame {
        chart: CHART,
        gutter: GUTTER,
        scale,
        pointer,
        dark: false,
    };
    paper.lock_mark_scene(&frame, &Fixed)
}

fn texts(scene: &MarkScene) -> Vec<&str> {
    (scene.shapes.iter())
        .filter_map(|shape| match shape {
            MarkShape::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// The tick rects: `(left, right, centre y, alpha)`.
fn ticks(scene: &MarkScene) -> Vec<(f32, f32, f32, u8)> {
    (scene.shapes.iter())
        .filter_map(|shape| match shape {
            MarkShape::Rect { rect, fill, .. } if rect.bottom - rect.top < 4.0 => Some((
                rect.left,
                rect.right,
                f32::midpoint(rect.top, rect.bottom),
                fill.to_array()[3],
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn a_held_position_ticks_the_axis_edge_and_hovering_it_opens_the_plate() {
    let paper = tab(2);
    let near = window(171_900.0, 172_800.0);
    let y = near.y(171_970.0);
    let resting = scene(&paper, &near, None);
    assert_eq!(
        ticks(&resting),
        [(GUTTER.max.x - 16.0, GUTTER.max.x - 2.0, y, 255)],
        "one tick, at the axis's outer edge, at the lock price"
    );
    assert!(texts(&resting).is_empty(), "the tick alone covers no price");

    let over_the_tick = Px::new(GUTTER.max.x - 8.0, y + 3.0);
    let hovered = scene(&paper, &near, Some(over_the_tick));
    assert_eq!(texts(&hovered), ["day lock \u{b7} -1200", "171970"]);
    let elsewhere = scene(&paper, &near, Some(Px::new(GUTTER.max.x - 8.0, y + 20.0)));
    assert!(
        texts(&elsewhere).is_empty(),
        "the plate is the hover's alone"
    );

    // The same lock 15 px under the floor of a window starting at 172000.
    let quiet = scene(&paper, &window(172_000.0, 172_800.0), None);
    let pinned = ticks(&quiet);
    assert_eq!(pinned.len(), 1);
    assert_eq!(
        pinned[0].2,
        CHART.max.y - 6.0,
        "pinned inside the bottom edge"
    );
    let arrow = (quiet.shapes.iter()).find_map(|shape| match shape {
        MarkShape::Path { points, .. } => Some(points.clone()),
        _ => None,
    });
    let arrow = arrow.expect("an arrow toward the mark");
    let tip = arrow.iter().map(|point| point.y).fold(f32::MIN, f32::max);
    assert!(
        tip > CHART.max.y - 6.0,
        "the arrow points down, toward the price"
    );
    assert!(
        arrow.iter().all(|point| point.x < GUTTER.max.x - 16.0),
        "beside the tick"
    );
}

/// Beside a closed axis the price plate ends at the strip, outlined, and the
/// words stand left of it.
#[test]
fn beside_a_closed_axis_the_plate_ends_at_the_strip_outlined() {
    let paper = tab(2);
    let mut view = quantick_chart::price_view::PriceView::new();
    assert!(view.set_axis_open(false));
    let near = view.scale((171_900.0, 172_800.0), CHART.min.y, CHART.max.y);
    let y = near.y(171_970.0);
    let drawn = scene(&paper, &near, Some(Px::new(GUTTER.min.x - 8.0, y)));
    let plates: Vec<_> = (drawn.shapes.iter())
        .filter_map(|shape| match shape {
            MarkShape::Rect {
                rect, fill, stroke, ..
            } if rect.bottom - rect.top > 4.0 => Some((*rect, *fill, stroke.width)),
            _ => None,
        })
        .collect();
    let [(words, red, _), (price, ground, edge)] = plates.as_slice() else {
        panic!("the words and the price: {plates:?}")
    };
    assert_eq!((price.right, *edge), (GUTTER.min.x, 1.0));
    assert_ne!(
        red, ground,
        "the price is not filled with the mark's colour"
    );
    assert!(words.right < price.left, "{words:?} {price:?}");
    let [(_, tick, _, _)] = ticks(&drawn)[..] else {
        panic!("one tick")
    };
    assert!(tick < GUTTER.min.x, "the tick is inside the plot");
}

#[test]
fn dashed_and_break_even_draw_as_the_trader_chose() {
    let mut paper = tab(2);
    paper.pick_lock_mark(LockMarkPick::LockDashed(true));
    paper.pick_lock_mark(LockMarkPick::BreakEven(true));
    let scale = window(171_900.0, 172_800.0);
    let drawn = scene(&paper, &scale, None);
    let dashed: Vec<_> = (drawn.shapes.iter())
        .filter_map(|shape| match shape {
            MarkShape::DashedLine { points, .. } => Some((points[0], points[1])),
            _ => None,
        })
        .collect();
    let lock_y = scale.y(171_970.0);
    assert_eq!(
        dashed,
        [(Px::new(CHART.min.x, lock_y), Px::new(CHART.max.x, lock_y))],
        "the lock across the pane; break-even keeps its tick"
    );
    assert_eq!(
        texts(&drawn),
        ["day lock \u{b7} -1200", "171970"],
        "a dashed mark keeps its tag and its price shown"
    );
    let ring = (drawn.shapes.iter()).find_map(|shape| match shape {
        MarkShape::Circle { center, .. } => Some(*center),
        _ => None,
    });
    assert_eq!(
        ring,
        Some(Px::new(GUTTER.max.x - 16.0, scale.y(172_570.0))),
        "break-even's tick carries its ring at the inner end"
    );

    // Dashed too, break-even rides on a rim wider than its ink, so its
    // near-black line reads on a dark plot under a light axis.
    paper.pick_lock_mark(LockMarkPick::BreakEvenDashed(true));
    let widths: Vec<f32> = (scene(&paper, &scale, None).shapes.iter())
        .filter_map(|shape| match shape {
            MarkShape::DashedLine { points, stroke, .. } if points[0].y == scale.y(172_570.0) => {
                Some(stroke.width)
            }
            _ => None,
        })
        .collect();
    assert_eq!(widths, [3.5, 1.5], "the rim, then the ink over it");
}

#[test]
fn flat_marks_both_ways_fainter_for_the_ticket_quantity() {
    let paper = tab(0);
    let scale = window(171_800.0, 173_000.0);
    let drawn = ticks(&scene(&paper, &scale, None));
    let ys: Vec<f32> = drawn.iter().map(|tick| tick.2).collect();
    assert_eq!(
        ys,
        [scale.y(171_970.0), scale.y(172_830.0)],
        "a long, then a short"
    );
    assert!(
        drawn.iter().all(|tick| tick.3 < 255),
        "drawn fainter than a position's"
    );
    let hovered = scene(&paper, &scale, Some(Px::new(GUTTER.max.x - 8.0, ys[1])));
    assert_eq!(
        texts(&hovered),
        ["day lock \u{b7} -1200 \u{b7} if short 2", "172830"]
    );
}

#[test]
fn the_axis_menu_heads_the_section_and_a_pick_reaches_every_tab_once() {
    let mut paper = tab(2);
    let labels = |paper: &TabPaper| -> Vec<String> {
        (paper.lock_mark_menu().iter())
            .filter(|entry| matches!(entry.kind, Kind::Label { .. }))
            .map(|entry| entry.label.clone())
            .collect()
    };
    assert_eq!(
        labels(&paper),
        ["DAY LOCK \u{b7} 171970 \u{b7} 430 pts away with 2"]
    );
    let picks: Vec<_> = (paper.lock_mark_menu().into_iter())
        .filter_map(|entry| match entry.kind {
            Kind::Select { choice, .. } => Some(choice),
            Kind::Check { choice, .. } => Some(Some(choice)),
            _ => None,
        })
        .collect();
    assert_eq!(
        picks,
        [
            Some(MenuIntent::LockMark(LockMarkPick::LockDashed(true))),
            None,
            Some(MenuIntent::LockMark(LockMarkPick::BreakEven(true))),
        ],
        "the tick is in force, so only the dashed line and the switch ask"
    );
    let last = paper.lock_mark_menu().pop().expect("the section");
    let rules = Event::Choice(MenuIntent::OpenDiscipline);
    assert!(
        matches!(&last.kind, Kind::Button { event, .. } if *event == rules),
        "the section ends with the way to the rules: {last:?}"
    );
    assert!(paper.take_shared().is_empty());

    paper.pick_lock_mark(LockMarkPick::BreakEven(true));
    assert_eq!(
        labels(&paper)[1],
        "BREAK-EVEN \u{b7} 172570 \u{b7} 170 pts away with 2"
    );
    let sidecar = ScratchFile::new("session-lock-mark-share", "paper-state.toml");
    let mut other = tab(0);
    share_pending(&mut [&mut paper, &mut other], sidecar.path());
    assert!(other.account().lock_mark().break_even, "every tab is told");
    assert!(paper.take_shared().is_empty(), "drained once");
    let mut restored = tab(0);
    restored.restore_settings(&quantick_paper::state::load(sidecar.path()));
    assert_eq!(
        restored.account().lock_mark(),
        MarkDisplay {
            break_even: true,
            ..MarkDisplay::default()
        },
        "and the sidecar remembers it"
    );
}

#[test]
fn the_rule_off_draws_nothing_and_offers_no_section() {
    let mut paper = TabPaper::new(PaperAccount::with_trades_dir(PathBuf::new()));
    paper.account.set_trading_lock(LockHandle::default());
    paper.seed(&print(0, ENTRY));
    assert!(
        scene(&paper, &window(172_000.0, 172_800.0), None)
            .shapes
            .is_empty()
    );
    assert!(paper.lock_mark_menu().is_empty());
}
