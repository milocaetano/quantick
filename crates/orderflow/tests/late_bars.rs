//! Prints stamped back in time open bars back in time on a tick chart: the
//! engine still draws the frame, every print and book run once.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use quantick_engine::{Bar, BarBuilder, Side, TickBarBuilder, Trade};
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot, DepthEvent};
use quantick_orderflow::engine::{BookEngine, ProjectionRequest, SettledAge};
use quantick_orderflow::{HeatmapConfig, LiveLaneStyle};
use rust_decimal::Decimal;

const T0: i64 = 1_790_046_000_000;
const GENERATION: u64 = 10;
const PRINTS: i64 = 200;

fn level(price: i64) -> BookLevel {
    BookLevel::new(Decimal::from(price), Decimal::from(5)).unwrap()
}

/// When print `n` says it traded.
fn stamp(n: i64, late: &std::ops::Range<i64>, back_ms: i64) -> i64 {
    T0 + n * 400 - if late.contains(&n) { back_ms } else { 0 }
}

/// Several bars in a row stamped ahead are a clock that then goes back and
/// stays back: the bars after them get thin slots.
fn clock_stays_back(late: &std::ops::Range<i64>, back_ms: i64) -> bool {
    back_ms < 0 && late.end - late.start > 1
}

/// Two hundred prints, 400 ms apart, those of `late` stamped back by
/// `back_ms`, or ahead when it is negative, cut into bars of two.
fn session(native_tape: bool, late: std::ops::Range<i64>, back_ms: i64) -> (BookEngine, Vec<Bar>) {
    let mut engine = BookEngine::new("X".to_owned());
    engine.apply_visual_config(HeatmapConfig {
        enabled: true,
        show_depth: true,
        show_aggressions: true,
        live_lane: LiveLaneStyle {
            native_tape,
            ..LiveLaneStyle::default()
        },
        ..HeatmapConfig::default()
    });
    engine.set_enabled(true, GENERATION);
    engine.handle_depth_event_at(
        DepthEvent::Snapshot {
            symbol: "X".into(),
            generation: GENERATION,
            observed_at_ms: T0,
            effective_at_ms: T0,
            price_step: Some(Decimal::ONE),
            snapshot: BookSnapshot::new(
                GENERATION,
                (90..100).map(level).collect(),
                (101..111).map(level).collect(),
                BookCoverage::Limited {
                    levels_per_side: 10,
                },
            ),
        },
        T0,
    );
    let mut builder = TickBarBuilder::new(2);
    let mut bars = Vec::new();
    for n in 0..PRINTS {
        let trade = Trade {
            agg_id: u64::try_from(n).unwrap() + 1,
            timestamp_ms: stamp(n, &late, back_ms),
            price: Decimal::from(95 + n % 10),
            quantity: Decimal::ONE,
            side: Side::Buy,
        };
        let id = GENERATION + trade.agg_id;
        let event_time_ms = T0 + n * 400;
        engine.handle_depth_event_at(
            DepthEvent::Update {
                symbol: "X".into(),
                generation: GENERATION,
                event_time_ms,
                delta: BookDelta::new(id, id, vec![level(90 + n % 10)], Vec::new()),
            },
            event_time_ms,
        );
        engine.record_trade(&trade);
        builder.push_into(&trade, &mut bars);
    }
    (engine, bars)
}

/// Draw `bars` and answer the prints drawn, each once, and the width of the
/// narrowest and widest book row; no row covers one stretch twice.
fn drawn_once(
    engine: &mut BookEngine,
    (bars, first): (&[Bar], usize),
    lane: bool,
    case: &str,
) -> (Vec<u64>, (f64, f64)) {
    let newest = first + bars.len() == usize::try_from(PRINTS).unwrap() / 2;
    let request = ProjectionRequest {
        timeline_revision: 1,
        first_bar_index: first,
        zoom_slots: 0,
        closed: bars.to_vec(),
        partial: None,
        lane,
        on_newest_bar: newest,
        lane_reference_ms: Some(800),
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range: (85.0, 115.0),
        dot_zoom: None,
    };
    let frame = engine.project(&request, SettledAge::Due).expect("a frame");
    let mut rows: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    for cell in frame.projection.heat_cells() {
        let row = format!("{:?} {}", cell.side, cell.price_bucket);
        rows.entry(row).or_default().push((cell.x0, cell.x1));
    }
    assert!(!rows.is_empty(), "{case}: the book is drawn");
    let mut widths = (f64::INFINITY, 0.0_f64);
    for (row, mut spans) in rows {
        let width: f64 = spans.iter().map(|span| span.1 - span.0).sum();
        widths = (widths.0.min(width), widths.1.max(width));
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(
            spans.is_sorted_by(|a, b| a.1 <= b.0 + 1e-9),
            "{case}: {row} twice {spans:?}"
        );
    }
    // A closed bar's summary repeats what the tape still shows, by design.
    let mut ids: Vec<u64> = (frame.projection.aggressions.iter())
        .filter(|mark| !(frame.projection.summarized && mark.live))
        .flat_map(|mark| mark.agg_ids.iter().copied())
        .collect();
    let marks = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), marks, "{case}: a print is drawn once");
    (ids, widths)
}

/// The view moves over the bars on one engine, as a pan does. Two rows of the
/// table are what was seen before the slots kept time order: one print 1 s
/// late, two bars, native tape and lane on, ended the worker; a run of late
/// prints without a lane left the book blank.
#[test]
fn late_prints_never_stop_the_frame_or_draw_anything_twice() {
    for native_tape in [false, true] {
        for lane in [false, true] {
            for late in [160..161, 160..170, 190..200] {
                for back_ms in [1, 1_000, 10_000, 60_000, -1_000, -10_000, -60_000] {
                    if clock_stays_back(&late, back_ms) {
                        continue;
                    }
                    for shown in [1, 2, 3, 10] {
                        let (mut engine, bars) = session(native_tape, late.clone(), back_ms);
                        for first in 70..=bars.len() - shown {
                            if back_ms < 0 && (first, shown) == (80, 1) {
                                // The bar ahead alone: nothing on screen says so.
                                continue;
                            }
                            let window = &bars[first..first + shown];
                            let case = format!(
                                "native {native_tape} late {late:?} back {back_ms} \
                                 lane {lane} bars {first}+{shown}"
                            );
                            drawn_once(&mut engine, (window, first), lane, &case);
                        }
                    }
                }
            }
        }
    }
}

/// Over all the bars, every print stamped within them is drawn. One stamped
/// before the first bar opened, or ahead of the last bar's close, is in no
/// slot and is not drawn.
#[test]
fn every_print_within_the_bars_and_the_whole_book_are_drawn() {
    for late in [10..11, 160..161, 160..170, 190..200] {
        for back_ms in [0, 1, 1_000, 60_000, -1_000, -60_000] {
            if clock_stays_back(&late, back_ms) {
                continue;
            }
            let (mut engine, bars) = session(false, late.clone(), back_ms);
            let case = format!("late {late:?} back {back_ms}");
            let (ids, widths) = drawn_once(&mut engine, (&bars, 0), false, &case);
            // Late or not, a print is never past the last bar's slot; one
            // stamped ahead can be.
            let last_ms = if back_ms < 0 {
                bars[bars.len() - 1].close_time
            } else {
                i64::MAX
            };
            let within = bars[0].open_time..=last_ms;
            let expected: Vec<u64> = (0..PRINTS)
                .filter(|n| within.contains(&stamp(*n, &late, back_ms)))
                .map(|n| u64::try_from(n).unwrap() + 1)
                .collect();
            assert_eq!(ids, expected, "{case}");
            let slot = 1.0 / bars.len() as f64;
            assert!(
                widths.0 > 1.0 - 1.5 * slot && widths.1 <= 1.0 + 1e-9,
                "{case}: {widths:?}"
            );
        }
    }
}
