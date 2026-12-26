#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use quantick_engine::test_support::dec;
use std::time::Duration;

use super::*;

use crate::LiveLaneStyle;
use quantick_engine::Side;
use quantick_orderbook::{BookCoverage, BookDelta, BookLevel, BookSnapshot};

/// `first_heat_slot` maps the leftmost cell's normalized x back to the
/// global slot the region grid assigned it — the boundary where a range
/// profile's paint cuts from fill to silhouette.
#[test]
fn first_heat_slot_names_the_oldest_covered_bar() {
    use crate::grouping::EffectiveGrouping;
    use crate::history::RestingSide;
    use crate::projection::{HeatmapCell, HeatmapProjection};

    let grouping = EffectiveGrouping {
        base_width: Decimal::ONE,
        multiple: 1,
        bucket_width: Decimal::ONE,
    };
    let mut projection = HeatmapProjection::empty(true, grouping);
    let cell = |x0: f64| HeatmapCell {
        generation: 1,
        side: RestingSide::Bid,
        price_bucket: Decimal::ONE,
        quantity: Decimal::ONE,
        x0,
        x1: x0 + 0.05,
        y0: 0.2,
        y1: 0.3,
        intensity: 0.5,
        alpha: 0.5,
        carried: false,
        time_averaged: false,
        current_book: false,
        lead_span: None,
    };
    let frame = |projection: HeatmapProjection| VisibleOrderflow {
        first_bar_index: 40,
        ..VisibleOrderflow::fixture(Arc::new(projection), 10)
    };

    // No cells: no boundary — the paint must not invent a cut.
    assert_eq!(frame(projection.clone()).first_heat_slot(), None);

    // Cells in regions 3 and 7 of 10: region 3 wins, slot = 40 + 3.
    projection.cells = Arc::new(vec![cell(0.71), cell(0.34)]);
    assert_eq!(frame(projection).first_heat_slot(), Some(43));
}

#[test]
fn only_states_working_towards_a_live_book_read_as_syncing() {
    assert!(CaptureStatus::Connecting.is_syncing());
    assert!(CaptureStatus::Buffering.is_syncing());
    assert!(CaptureStatus::SnapshotFetching.is_syncing());
    assert!(CaptureStatus::Resyncing { reason: "gap" }.is_syncing());

    assert!(!CaptureStatus::Disabled.is_syncing());
    assert!(
        !CaptureStatus::Live {
            generation: 1,
            last_update_id: 1,
        }
        .is_syncing()
    );
    assert!(
        !CaptureStatus::Disconnected {
            error_class: "read",
        }
        .is_syncing(),
        "a dead connection is a warning, not a wait"
    );
    assert!(!CaptureStatus::Error.is_syncing());
}

#[test]
fn adaptive_base_scales_with_price_and_stays_round() {
    // BTC ~ $1, an index ~ $2, a ~5k contract ~ $0.1, FX stays sub-cent.
    assert_eq!(adaptive_base(65_000.0), Decimal::from(1));
    assert_eq!(adaptive_base(118_000.0), Decimal::from(2));
    assert_eq!(adaptive_base(5_000.0), Decimal::new(1, 1)); // 0.1
    assert!(adaptive_base(1.1) < Decimal::new(1, 2)); // < 0.01
    // Every result is a positive 1/2/5 * 10^k step.
    for price in [0.5, 12.0, 300.0, 4_200.0, 65_000.0, 250_000.0] {
        let base = adaptive_base(price);
        assert!(base > Decimal::ZERO, "price {price} -> {base}");
    }
    // Degenerate prices fall back to the fine default.
    assert_eq!(adaptive_base(0.0), Decimal::new(1, 2));
    assert_eq!(adaptive_base(f64::NAN), Decimal::new(1, 2));
}

#[test]
fn a_declared_tick_size_wins_over_the_price_heuristic_when_it_is_coarser() {
    // B3's mini index: ~177 800 points, 5-point tick. The price heuristic
    // alone would pick 2 and leave three rows in five permanently empty.
    assert_eq!(
        capture_base(Some(Decimal::from(5)), Some(177_800.0)),
        Some((Decimal::from(5), "instrument_price_step"))
    );
    // Mini dollar: ~5 500, half-point tick — same story an order down.
    assert_eq!(
        capture_base(Some(Decimal::new(5, 1)), Some(5_500.0)),
        Some((Decimal::new(5, 1), "instrument_price_step"))
    );
}

#[test]
fn a_fine_tick_size_is_rounded_up_to_a_whole_number_of_ticks() {
    // A dense book on a fine grid must still be captured at a bucket the
    // price scale can afford — but on bucket edges that can really trade.
    let (base, source) = capture_base(Some(Decimal::new(1, 2)), Some(200_000.0)).unwrap();
    assert_eq!(source, "price_step_multiple");
    assert!(base >= adaptive_base(200_000.0));
    assert_eq!(base % Decimal::new(1, 2), Decimal::ZERO);
}

#[test]
fn an_undeclared_tick_size_falls_back_to_the_price_heuristic() {
    assert_eq!(
        capture_base(None, Some(65_000.0)),
        Some((Decimal::from(1), "derived_from_price"))
    );
    // A non-positive declared step is not a price grid; ignore it.
    assert_eq!(
        capture_base(Some(Decimal::ZERO), Some(65_000.0)),
        Some((Decimal::from(1), "derived_from_price"))
    );
    // Nothing known at all: leave the configured bucket alone.
    assert_eq!(capture_base(None, None), None);
}

#[test]
fn auto_base_sizes_the_capture_bucket_from_the_first_snapshot() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    // A ~65k book: the 0.01 default should auto-size up to ~$1.
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation: 1,
        observed_at_ms: 1_100,
        effective_at_ms: 1_000,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(64_999), Decimal::from(2)).unwrap()],
            vec![BookLevel::new(Decimal::from(65_001), Decimal::from(3)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    });
    assert_eq!(engine.base_capture_grouping(), Decimal::from(1));
    assert!(engine.history.book().is_initialized());
}

pub(super) fn snapshot_event(generation: u64) -> DepthEvent {
    DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation,
        observed_at_ms: 1_100,
        effective_at_ms: 999,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(5)).unwrap()],
            vec![BookLevel::new(Decimal::from(101), Decimal::from(6)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1000,
            },
        ),
    }
}

pub(super) fn bar(open_time: i64, close_time: i64) -> Bar {
    Bar {
        open_time,
        close_time,
        open: Decimal::from(100),
        high: Decimal::from(102),
        low: Decimal::from(98),
        close: Decimal::from(101),
        buy_volume: Decimal::ONE,
        sell_volume: Decimal::ONE,
        trade_count: 2,
    }
}

pub(super) fn request(bars: &[Bar], price_range: (f64, f64)) -> ProjectionRequest {
    ProjectionRequest {
        timeline_revision: 0,
        first_bar_index: 0,
        zoom_slots: 0,
        closed: bars.to_vec(),
        partial: None,
        lane: true,
        on_newest_bar: true,
        lane_reference_ms: None,
        lane_now_ms: None,
        lane_end_cap_ms: None,
        price_range,
        dot_zoom: None,
    }
}

/// A book with `levels_per_side` one-unit-spaced levels on each side:
/// bids ending at 999, asks starting at 1 001.
fn dense_snapshot(generation: u64, levels_per_side: usize) -> DepthEvent {
    let coverage = BookCoverage::Limited {
        levels_per_side: 1_000,
    };
    dense_snapshot_covering(generation, levels_per_side, coverage)
}

fn dense_snapshot_covering(
    generation: u64,
    levels_per_side: usize,
    coverage: BookCoverage,
) -> DepthEvent {
    let bids = (0..levels_per_side)
        .map(|i| {
            BookLevel::new(Decimal::from(999) - Decimal::from(i), Decimal::from(i + 1)).unwrap()
        })
        .collect();
    let asks = (0..levels_per_side)
        .map(|i| {
            BookLevel::new(
                Decimal::from(1_001) + Decimal::from(i),
                Decimal::from(i + 1),
            )
            .unwrap()
        })
        .collect();
    DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation,
        observed_at_ms: 1_100,
        effective_at_ms: 999,
        price_step: None,
        snapshot: BookSnapshot::new(10, bids, asks, coverage),
    }
}

fn prices(levels: &[BookLevel]) -> Vec<Decimal> {
    levels.iter().map(|level| level.price()).collect()
}

#[test]
fn the_published_ladder_is_bounded_and_best_first() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    engine.handle_depth_event(dense_snapshot(1, LADDER_LEVELS_PER_SIDE + 2));

    let ladder = engine.published().ladder.expect("ladder");
    assert_eq!(ladder.bids.len(), LADDER_LEVELS_PER_SIDE);
    assert_eq!(ladder.asks.len(), LADDER_LEVELS_PER_SIDE);
    // Best-first on both sides: index 0 is the touch, and the bound cuts
    // the far end of the book, never the spread.
    assert_eq!(ladder.bids[0].price(), Decimal::from(999));
    assert_eq!(ladder.asks[0].price(), Decimal::from(1_001));
    assert!(
        ladder
            .bids
            .windows(2)
            .all(|pair| pair[0].price() > pair[1].price())
    );
    assert!(
        ladder
            .asks
            .windows(2)
            .all(|pair| pair[0].price() < pair[1].price())
    );
    assert_eq!(
        ladder.best_bid.expect("best bid").price(),
        Decimal::from(999)
    );
    assert_eq!(
        ladder.best_ask.expect("best ask").price(),
        Decimal::from(1_001)
    );
}

#[test]
fn the_ladder_clips_to_the_view_but_keeps_the_raw_touch() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    // Bids 996..=999, asks 1 001..=1 004.
    engine.handle_depth_event(dense_snapshot(1, 4));

    engine.note_price_window((997.5, 1_002.5));
    let ladder = engine.published().ladder.expect("ladder");
    assert_eq!(
        prices(&ladder.bids),
        vec![Decimal::from(999), Decimal::from(998)]
    );
    assert_eq!(
        prices(&ladder.asks),
        vec![Decimal::from(1_001), Decimal::from(1_002)]
    );

    // Rows of 4 stand on 996 and 1 000: the row the view's edge cuts keeps every level in it.
    engine.stats.effective_grouping = Decimal::from(4);
    engine.note_price_window((997.5, 1_002.5));
    let ladder = engine.published().ladder.expect("ladder");
    assert_eq!(ladder.bids.len(), 4);
    assert_eq!(
        prices(&ladder.asks),
        [1_001, 1_002, 1_003].map(Decimal::from)
    );
    engine.stats.effective_grouping = Decimal::ONE;

    // A window entirely below the spread shows only bids, yet the touch
    // is still reported from the whole book — the strip needs it to say
    // "best ask is above the view".
    engine.note_price_window((900.0, 997.5));
    let ladder = engine.published().ladder.expect("ladder");
    assert_eq!(
        prices(&ladder.bids),
        vec![Decimal::from(997), Decimal::from(996)]
    );
    assert!(ladder.asks.is_empty());
    assert_eq!(
        ladder.best_bid.expect("best bid").price(),
        Decimal::from(999)
    );
    assert_eq!(
        ladder.best_ask.expect("best ask").price(),
        Decimal::from(1_001)
    );

    // A degenerate window (NaN mid-pan) falls back to the spread cut
    // instead of publishing a half-clipped ladder.
    engine.note_price_window((f64::NAN, 997.5));
    let ladder = engine.published().ladder.expect("ladder");
    assert_eq!(ladder.bids.len(), 4);
    assert_eq!(ladder.asks.len(), 4);
}

/// A cut ladder and a source that shows only part of its book both end a side
/// before the book does; a whole book in reach has no such end.
#[test]
fn the_ladder_says_the_price_each_side_is_known_to() {
    let [bid, ask] = [999 - 127, 1_001 + 127].map(Decimal::from);
    let window = BookCoverage::Window { levels_per_side: 4 };
    for (levels, coverage, known_to) in [
        (
            LADDER_LEVELS_PER_SIDE + 2,
            BookCoverage::Full,
            [Some(bid), Some(ask)],
        ),
        (LADDER_LEVELS_PER_SIDE, BookCoverage::Full, [None; 2]),
        (
            4,
            window,
            [996, 1_004].map(|price| Some(Decimal::from(price))),
        ),
    ] {
        let mut engine = BookEngine::new("BTCUSDT");
        engine.set_enabled(true, 1);
        engine.handle_depth_event(dense_snapshot_covering(1, levels, coverage));
        let ladder = engine.published().ladder.expect("ladder");
        assert_eq!(ladder.known_to, known_to, "{levels} levels, {coverage:?}");
    }
}

#[test]
fn a_tape_grid_sizes_the_bucket_when_no_feed_ever_stated_a_tick() {
    // The case this exists for: a market replay reports no depth at all,
    // so nothing ever states an instrument tick and the bucket would stay
    // on the fine default — rows most of which no print can land in.
    let mut engine = BookEngine::new("WINV26");
    let default_base = engine.config.price_grouping;
    engine.size_from_tape(Decimal::from(5), None);
    assert_ne!(
        engine.published().base_price_grouping,
        default_base,
        "the tape said five and the bucket stayed on the default",
    );
    assert_eq!(engine.published().base_price_grouping, Decimal::from(5));
}

#[test]
fn a_coarse_tick_at_index_magnitude_keeps_the_tick_the_tape_named() {
    // The regression pin. WIN trades near 140k points on a five-point
    // tick, and five points is already the right row: a trader reading
    // that ladder today sees the grouping they expect. Handing the sizing
    // rule the tape's own magnitude must not move it — the price-derived
    // base here is two points, *finer* than the tick, and the instrument's
    // own grid wins whenever that happens.
    let mut engine = BookEngine::new("WINV26");
    engine.size_from_tape(Decimal::from(5), Some(Decimal::from(140_000)));
    assert_eq!(
        engine.published().base_price_grouping,
        Decimal::from(5),
        "the tape's magnitude moved a bucket the instrument's tick already settled",
    );
}

#[test]
fn a_fine_tick_at_bitcoin_magnitude_sizes_the_bucket_from_the_tapes_own_price() {
    // The defect. BTCUSDT prints on a 0.01 grid near $80k, so the tick is
    // a true fact about the instrument and a useless row: a profile over a
    // few hundred dollars of range asks for tens of thousands of them and
    // paints as a jagged wash. `capture_base` has always known to fold that
    // up to ~$1 — but only from a *snapshot's* mid, and a chart with no L2
    // never gets one. The tape's own magnitude is the missing input.
    let mut engine = BookEngine::new("BTCUSDT");
    engine.size_from_tape(Decimal::new(1, 2), Some(Decimal::from(80_000)));
    assert_eq!(
        engine.published().base_price_grouping,
        Decimal::from(1),
        "an $80k instrument stayed on cent-wide rows",
    );
}

#[test]
fn the_tapes_magnitude_only_moves_instruments_whose_tick_is_finer_than_their_scale() {
    // The blast radius of sizing from the tape's own price, stated rather
    // than discovered. A chart whose feed never declares a tick is every
    // chart with the heatmap off, so this rule now reaches all of them —
    // and it should, since a depth-less chart drawing different rows from
    // the same instrument seen with depth is its own defect. What it must
    // not do is move a market whose tick already suits its price.
    //
    // Moved: the tick is far finer than the money these markets travel in,
    // which is the whole disease — cent rows on a four- or five-figure
    // instrument, half-pip rows on a currency.
    for (symbol, step, price, rows) in [
        ("BTCUSDT", "0.01", "80000", "1"),
        ("ETHUSDT", "0.01", "3000", "0.05"),
        ("XAUUSD", "0.01", "2400", "0.05"),
        ("EURUSD", "0.00001", "1.08", "0.00002"),
    ] {
        let mut engine = BookEngine::new(symbol);
        engine.size_from_tape(dec(step), Some(dec(price)));
        assert_eq!(
            engine.published().base_price_grouping,
            dec(rows),
            "{symbol} sized its rows somewhere other than the documented width",
        );
    }

    // Left alone: the instrument's own tick is already at least as coarse
    // as the price-derived width, so the tick wins and nothing moves. The
    // trader's own index and FX futures are both in this half, which is
    // what makes the change safe to ship to the charts they watch daily.
    for (symbol, step, price) in [
        ("WINV26", "5", "177600"),
        ("WDOU26", "0.5", "5500"),
        ("US500", "0.1", "5800"),
        ("PETR4", "0.01", "100"),
    ] {
        let mut engine = BookEngine::new(symbol);
        engine.size_from_tape(dec(step), Some(dec(price)));
        assert_eq!(
            engine.published().base_price_grouping,
            dec(step),
            "{symbol} was regrouped away from the tick its own venue trades on",
        );
    }
}

#[test]
fn a_running_book_is_never_resized_by_a_later_tape_print() {
    // The gate, not the precedence — and it is the gate that matters, since
    // a resize here discards every run and aggression already recorded and
    // leaves the map blank until the venue happens to resync. A tape whose
    // magnitude disagrees with the book's must not be able to reach that.
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol: "BTCUSDT".to_owned(),
        generation: 1,
        observed_at_ms: 1_100,
        effective_at_ms: 1_000,
        price_step: None,
        snapshot: BookSnapshot::new(
            10,
            vec![BookLevel::new(Decimal::from(64_999), Decimal::from(2)).unwrap()],
            vec![BookLevel::new(Decimal::from(65_001), Decimal::from(3)).unwrap()],
            BookCoverage::Limited {
                levels_per_side: 1_000,
            },
        ),
    });
    assert_eq!(engine.base_capture_grouping(), Decimal::from(1));
    // A tape magnitude ten times larger arrives afterwards, which on an
    // empty history would size these rows at $10.
    engine.size_from_tape(Decimal::new(1, 2), Some(Decimal::from(650_000)));
    assert_eq!(
        engine.base_capture_grouping(),
        Decimal::from(1),
        "a tape print resized a book that was already recording against these rows",
    );
}

#[test]
fn a_venue_stated_tick_beats_the_tape_grid() {
    // This is a fallback for a chart that was never told, never an
    // override of one that was. A feed that states a tick has said
    // something the tape can only infer, and it keeps precedence even
    // when the tape later infers something different.
    // The fixture snapshot is BTCUSDT's, and a snapshot for another
    // symbol is refused before it can state anything.
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    let DepthEvent::Snapshot {
        symbol,
        generation,
        observed_at_ms,
        effective_at_ms,
        snapshot,
        ..
    } = snapshot_event(1)
    else {
        unreachable!("the fixture is a snapshot")
    };
    engine.handle_depth_event(DepthEvent::Snapshot {
        symbol,
        generation,
        observed_at_ms,
        effective_at_ms,
        price_step: Some(Decimal::from(2)),
        snapshot,
    });
    assert_eq!(engine.published().base_price_grouping, Decimal::from(2));

    engine.size_from_tape(Decimal::from(5), Some(Decimal::from(140_000)));
    assert_eq!(
        engine.published().base_price_grouping,
        Decimal::from(2),
        "the tape overrode a venue that had already stated its tick",
    );
}

#[test]
fn a_hand_picked_bucket_is_not_resized_by_the_tape() {
    // Every other automatic sizing here steps aside once the trader has
    // chosen; so does this one.
    let mut engine = BookEngine::new("WINV26");
    engine.apply_grouping_now(Decimal::from(2));
    let chosen = engine.published().base_price_grouping;
    engine.size_from_tape(Decimal::from(5), Some(Decimal::from(140_000)));
    assert_eq!(
        engine.published().base_price_grouping,
        chosen,
        "the tape overrode a bucket the trader picked by hand",
    );
    // And it keeps stepping aside as the tape keeps printing: the choice
    // is not merely honoured on the print that follows it. A grid that
    // narrows later — the only direction a GCD moves — must not become a
    // second chance to resize.
    engine.size_from_tape(Decimal::new(1, 2), Some(Decimal::from(140_000)));
    assert_eq!(
        engine.published().base_price_grouping,
        chosen,
        "a later, finer tape grid reopened a bucket the trader had closed",
    );
}

#[test]
fn no_capture_or_empty_book_publishes_no_ladder() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    assert!(
        engine.published().ladder.is_none(),
        "no snapshot yet, nothing honest to publish"
    );

    engine.handle_depth_event(snapshot_event(1));
    assert!(engine.published().ladder.is_some());

    engine.set_enabled(false, 2);
    assert!(
        engine.published().ladder.is_none(),
        "capture off publishes no ladder"
    );
}

#[test]
fn disabled_engine_ignores_book_and_trade_events() {
    let mut engine = BookEngine::new("BTCUSDT");
    // The tape opens drawing prints, and prints are retained for whoever
    // draws them. "Nothing is reading" is therefore something a test now
    // has to say rather than get for free from a fresh engine.
    engine.apply_visual_config(HeatmapConfig {
        live_lane: LiveLaneStyle {
            enabled: false,
            ..LiveLaneStyle::default()
        },
        ..engine.config.clone()
    });
    engine.handle_depth_event(snapshot_event(1));
    engine.record_trade(&Trade {
        agg_id: 1,
        timestamp_ms: 1000,
        price: Decimal::from(100),
        quantity: Decimal::ONE,
        side: Side::Buy,
    });
    assert!(!engine.history.book().is_initialized());
    assert_eq!(engine.history.aggressions().count(), 0);
}

#[test]
fn effective_snapshot_time_allows_earlier_buffered_observation() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 100);
    engine.handle_depth_event(snapshot_event(100));
    assert_eq!(engine.history.latest_book_ms(), Some(999));
    assert_eq!(engine.last_snapshot_observed_ms, Some(1_100));
}

#[test]
fn arrival_latency_only_tracks_depth_data_the_engine_accepts() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event_at(snapshot_event(10), 1_125);
    assert_eq!(engine.health().arrival_latency_ms, Some(25));

    engine.handle_depth_event_at(
        DepthEvent::Update {
            symbol: "BTCUSDT".to_owned(),
            generation: 10,
            event_time_ms: 1_200,
            delta: BookDelta::new(11, 11, Vec::new(), Vec::new()),
        },
        1_233,
    );
    assert_eq!(engine.health().arrival_latency_ms, Some(33));

    let mut wrong_symbol = snapshot_event(11);
    if let DepthEvent::Snapshot { symbol, .. } = &mut wrong_symbol {
        *symbol = "ETHUSDT".to_owned();
    }
    engine.handle_depth_event_at(wrong_symbol, 20_000);
    engine.handle_depth_event_at(snapshot_event(9), 20_000);
    engine.handle_depth_event_at(
        DepthEvent::Update {
            symbol: "BTCUSDT".to_owned(),
            generation: 10,
            event_time_ms: 1_300,
            // #12 is missing, so history rejects this image.
            delta: BookDelta::new(13, 13, Vec::new(), Vec::new()),
        },
        20_000,
    );

    assert_eq!(
        engine.health().arrival_latency_ms,
        Some(33),
        "mismatched, stale and rejected data cannot repopulate health"
    );
}

pub(super) fn confirmation(update_id: u64, event_time_ms: i64) -> DepthEvent {
    DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms,
        delta: BookDelta::new(update_id, update_id, Vec::new(), Vec::new()),
    }
}

/// A feed that re-reads an unchanged book sends an empty delta twenty
/// times a second. It moves the book clock and nothing else: no update is
/// counted and no run is touched. The settled heat ends its open runs at
/// that clock, so it is marked dirty (the cache coalesces the rebuilds),
/// never dropped.
#[test]
fn a_confirmation_only_moves_the_book_clock() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let revision = engine.settled_revision;
    let counters = engine.history.counters();

    engine.handle_depth_event(confirmation(11, 1_200));

    assert_eq!(engine.history.latest_book_ms(), Some(1_200));
    assert_eq!(
        engine.depth_updates, 0,
        "a confirmation is not a book update"
    );
    assert_eq!(
        engine.settled_revision,
        revision + 1,
        "open runs end at the book clock, so the settled heat follows it"
    );
    assert_eq!(
        engine.history.counters().runs_created,
        counters.runs_created
    );
    assert_eq!(engine.history.counters().runs_closed, counters.runs_closed);
    assert!(!matches!(engine.status, CaptureStatus::Error));

    // The confirmation took its sequence id: the next change applies.
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_300,
        delta: BookDelta::new(
            12,
            12,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    assert_eq!(engine.depth_updates, 1);
    assert_eq!(engine.history.latest_book_ms(), Some(1_300));
    assert!(!matches!(engine.status, CaptureStatus::Error));
}

/// Before a snapshot, or after a gap, there is no book to confirm. A
/// confirmation then is not evidence of anything going wrong: it is
/// dropped without a warning, a gap or an error status.
#[test]
fn a_confirmation_without_a_synchronized_book_is_dropped_silently() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(confirmation(11, 1_200));
    assert!(!matches!(engine.status, CaptureStatus::Error));
    assert_eq!(engine.history.latest_book_ms(), None);

    engine.handle_depth_event(snapshot_event(10));
    engine.mark_gap_at_latest("test_gap");
    let status = format!("{:?}", engine.status);
    let gaps = engine.history.counters().gaps;
    let revision = engine.settled_revision;

    for (update_id, event_time_ms) in [(11, 1_100), (12, 1_200), (13, 1_300)] {
        engine.handle_depth_event(confirmation(update_id, event_time_ms));
    }

    assert_eq!(format!("{:?}", engine.status), status);
    assert_eq!(engine.history.counters().gaps, gaps);
    assert_eq!(engine.settled_revision, revision);
    assert_eq!(engine.history.latest_book_ms(), Some(999));
}

/// Volume dots run on the frame the engine publishes, and only when both
/// the trader opted in and the view handed over the rungs its zoom chose:
/// off, or with no zoom, the frame is exactly the plain one. The engine is
/// a pure function of those rungs. The finished half keys on the candles'
/// level alone, so a new candle level rebuilds it; a new tape window or
/// tape level does not. The rungs and the size references reach the
/// health report.
#[test]
fn volume_dots_need_the_setting_and_the_zoom() {
    let zoom = |tape_window_ms: i64, tape_level_ticks: i64, candle_level_ticks: i64| DotZoom {
        native_tape: false,
        tape_window_ms,
        tape_level_ticks,
        candle_level_ticks,
        lane_bars: vec![(900, 1_100)],
        tape_lead_share: 0.0,
    };
    let engine_with = |dots: bool| {
        let mut engine = BookEngine::new("BTCUSDT");
        engine.set_enabled(true, 10);
        engine.handle_depth_event(snapshot_event(10));
        engine.apply_visual_config(HeatmapConfig {
            show_aggressions: true,
            volume_dots: crate::config::VolumeDotStyle {
                enabled: dots,
                ..crate::config::VolumeDotStyle::default()
            },
            ..engine.config.clone()
        });
        for (agg_id, timestamp_ms, quantity, side) in
            [(1, 1_050, 3, Side::Buy), (2, 1_060, 2, Side::Sell)]
        {
            engine.record_trade(&Trade {
                agg_id,
                timestamp_ms,
                price: Decimal::from(101),
                quantity: Decimal::from(quantity),
                side,
            });
        }
        engine
    };
    let frame = |engine: &mut BookEngine, dot_zoom: Option<DotZoom>| {
        let request = ProjectionRequest {
            dot_zoom,
            ..request(&[bar(900, 1_100)], (98.0, 102.0))
        };
        let frame = engine.project(&request, SettledAge::Recent).unwrap();
        (*frame.projection).clone()
    };
    let plain = frame(&mut engine_with(false), None);
    assert_eq!(plain.aggressions.len(), 2, "a buy and a sell, apart");
    assert_eq!(
        frame(&mut engine_with(false), Some(zoom(100, 1, 1))),
        plain,
        "off is today's frame"
    );
    // No zoom, no rungs to key on: the marks are the plain ones, though
    // the tape is already the fixed dots tape.
    let unzoomed = frame(&mut engine_with(true), None);
    assert!(!unzoomed.volume_dots, "no zoom, no rungs to key on");
    let ids = |frame: &HeatmapProjection| {
        let marks = frame.aggressions.iter();
        marks
            .map(|mark| (mark.agg_ids.clone(), mark.quantity))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&unzoomed), ids(&plain));

    let mut engine = engine_with(true);
    let dots = frame(&mut engine, Some(zoom(100, 1, 1)));
    assert!(dots.volume_dots);
    let tape: Vec<_> = dots.aggressions.iter().filter(|mark| mark.live).collect();
    assert_eq!(tape.len(), 1, "one level, one window: a pie");
    assert_eq!(tape[0].quantity, Decimal::from(5));
    assert_eq!(tape[0].buy_quantity, Decimal::from(3));
    let reported = ProjectionRequest {
        dot_zoom: Some(zoom(100, 1, 1)),
        ..request(&[bar(900, 1_100)], (98.0, 102.0))
    };
    let scale = engine
        .project(&reported, SettledAge::Recent)
        .unwrap()
        .volume_dots
        .clone();
    let scale = scale.expect("the rungs are reported");
    assert_eq!(
        (
            scale.tape_window_ms,
            scale.tape_level_ticks,
            scale.candle_level_ticks
        ),
        (100, 1, 1)
    );
    assert_eq!(
        scale.volume_dot_full_quantity,
        Decimal::from(20_000),
        "the dots' own typed full-size quantity"
    );
    assert!(scale.auto_full, "sized relative to each pane by default");
    assert_eq!(scale.price_range, (98.0, 102.0));
    let builds = engine.health().projection_builds;
    frame(&mut engine, Some(zoom(250, 5, 1)));
    assert_eq!(
        engine.health().projection_builds,
        builds,
        "the tape's rungs leave the finished half alone"
    );
    frame(&mut engine, Some(zoom(250, 5, 5)));
    assert_eq!(
        engine.health().projection_builds,
        builds + 1,
        "a new candle level rebuilds it"
    );
}

/// A print the engine has accepted is drawable on the next projection, with
/// no cadence in between — which is the whole point of splitting the frame.
/// The map behind it still moves on the projection interval, so this asserts
/// the two are decoupled: the trade lands while `projection_builds` is flat.
#[test]
fn a_print_reaches_the_next_frame_without_waiting_for_the_cadence() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    engine.apply_visual_config(HeatmapConfig {
        show_aggressions: true,
        ..engine.config.clone()
    });
    let bars = [bar(900, 1_100)];

    let before = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert!(before.projection.aggressions.is_empty());
    assert_eq!(engine.projection_builds, 1);

    engine.record_trade(&Trade {
        agg_id: 7,
        timestamp_ms: 1_050,
        price: Decimal::from(101),
        quantity: Decimal::from(3),
        side: Side::Buy,
    });

    let after = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(
        after.projection.aggressions.len(),
        1,
        "the print is on the very next frame"
    );
    assert_eq!(after.projection.aggressions[0].agg_id, 7);
    assert_eq!(
        engine.projection_builds, 1,
        "and it cost no rebuild of the settled half"
    );
}

#[test]
fn projection_is_cached_at_depth_cadence_and_gap_invalidates_it() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];

    // Every request composes its own frame — the live half is rebuilt for
    // each one — so what the cadence saves is the *settled* half, and that
    // is what the counters and the identical cells below assert.
    let first = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    let second = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 1);
    assert_eq!(engine.projection_cache_hits, 1);
    assert_eq!(first.projection.cells, second.projection.cells);

    // A price window past the rows held around the axis must rebuild:
    // cached cells were built over the old rows only.
    engine
        .project(&request(&bars, (110.0, 114.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 2);

    engine.handle_depth_event(DepthEvent::Status {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        status: DepthStatus::Resyncing {
            reason: DepthResyncReason::SequenceGap {
                expected_update_id: 11,
                first_update_id: 12,
                final_update_id: 13,
            },
        },
    });
    let _ = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 3);
}

/// The settled half is keyed by what it was built from: asking for fresh
/// history alone rebuilds nothing, and new history waits for the worker's
/// cadence ([`crate::book_worker::SettledCadence`]), which coalesces a burst.
#[test]
fn clean_projection_cache_survives_cadence_and_dirty_updates_coalesce() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    let request = request(&bars, (98.0, 102.0));
    let started = Instant::now();
    let mut cadence = crate::book_worker::SettledCadence::default();
    let mut project = |engine: &mut BookEngine, at: Instant| {
        cadence.project(engine, &request, at, || at).unwrap();
    };

    project(&mut engine, started);
    project(&mut engine, started + PROJECTION_INTERVAL * 2);
    assert_eq!(
        engine.projection_builds, 1,
        "elapsed cadence alone must not rescan unchanged history"
    );

    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_000,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    let rebuilt_at = started + PROJECTION_INTERVAL * 2;
    project(&mut engine, rebuilt_at);
    assert_eq!(
        engine.projection_builds, 2,
        "the first update after an idle period rebuilds immediately"
    );

    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_001,
        delta: BookDelta::new(
            12,
            12,
            Vec::new(),
            vec![BookLevel::new(Decimal::from(101), Decimal::from(8)).unwrap()],
        ),
    });
    project(&mut engine, rebuilt_at + Duration::from_millis(1));
    assert_eq!(
        engine.projection_builds, 2,
        "a second update inside the cadence is coalesced"
    );

    let after_cadence = rebuilt_at + PROJECTION_INTERVAL + Duration::from_millis(1);
    project(&mut engine, after_cadence);
    assert_eq!(engine.projection_builds, 3);
    project(&mut engine, after_cadence + PROJECTION_INTERVAL * 2);
    assert_eq!(
        engine.projection_builds, 3,
        "the rebuilt clean revision stays cached across later cadences"
    );
}

/// Both halves are timed on the caller's clock, never the host's: a fake
/// one stepping 3 ms per read times each at exactly 3 ms.
#[test]
fn the_callers_clock_times_the_settled_and_live_halves() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    let start = Instant::now();
    let mut reads = 0_u32;
    let stepping = || {
        reads += 1;
        start + Duration::from_millis(3) * reads
    };
    engine
        .project_timed(&request(&bars, (98.0, 102.0)), SettledAge::Due, stepping)
        .unwrap();
    assert_eq!(engine.projection_builds, 1);
    assert_eq!(engine.stats.projection_ms, 3.0, "the settled half");
    assert_eq!(engine.stats.live_ms, 3.0, "the live half");
}

#[test]
fn a_new_bar_timeline_rebuilds_an_otherwise_identical_layout() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let mut first = request(&[bar(900, 1_100)], (98.0, 102.0));
    first.timeline_revision = 7;
    let mut recut = request(&[bar(800, 1_000)], (98.0, 102.0));
    recut.timeline_revision = 8;
    let rows = super::price_rows::PriceRows::next(None, first.price_range);
    assert_eq!(
        first.layout(&rows),
        recut.layout(&rows),
        "the regression requires the same superficial viewport identity"
    );

    engine.project(&first, SettledAge::Due).unwrap();
    engine.project(&recut, SettledAge::Due).unwrap();

    assert_eq!(
        engine.projection_builds, 2,
        "changed bar boundaries cannot reuse a clean projection forever"
    );
}

#[test]
fn a_price_pan_inside_the_held_rows_reuses_the_settled_half() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];

    let first = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    // The auto-fit range wiggles almost every frame on a live book, and a
    // drag moves it further; inside the rows held past the axis, neither
    // rebuilds.
    let wiggled = engine
        .project(&request(&bars, (98.000_5, 102.000_5)), SettledAge::Recent)
        .unwrap();
    assert_eq!(
        engine.projection_builds, 1,
        "a shift inside the rows reuses the settled half"
    );
    assert_eq!(engine.projection_cache_hits, 1);
    let settled = |frame: &VisibleOrderflow| {
        frame
            .projection
            .cells
            .iter()
            .filter(|cell| !cell.current_book)
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        settled(&first),
        settled(&wiggled),
        "and draws the very same map"
    );

    engine
        .project(&request(&bars, (101.0, 105.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 1, "a screen-high pan is inside");
    // A pan up to the rows' edge opens new ones and must rebuild.
    engine
        .project(&request(&bars, (104.0, 108.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 2);
}

/// A setting, a snapshot or a gap landing in the middle of a drag drops the
/// settled half; the rows it was built over stay, and with them the span
/// the grouping is measured on.
#[test]
fn an_invalidation_keeps_the_rows_and_the_span_they_group_on() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    let rows = |engine: &BookEngine| engine.settled_cache.rows.expect("rows");

    engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    let opened = rows(&engine);
    // Wider, inside the zoom band and the rows: neither is read again.
    let dragged = request(&bars, (97.0, 103.5));
    engine.project(&dragged, SettledAge::Recent).unwrap();
    assert_eq!(rows(&engine), opened, "the drag stays on the held rows");

    engine.invalidate_projection(crate::rebuild_cause::Invalidation::Snapshot);
    engine.project(&dragged, SettledAge::Recent).unwrap();
    assert_eq!(engine.projection_builds, 2, "the settled half is rebuilt");
    assert_eq!(rows(&engine), opened, "on the rows it was built over");

    // A zoom past the band still opens new rows, grouped on the new span.
    let zoomed = (90.0, 110.0);
    engine
        .project(&request(&bars, zoomed), SettledAge::Recent)
        .unwrap();
    assert_eq!(
        rows(&engine),
        super::price_rows::PriceRows::next(None, zoomed),
        "a zoom reads and groups again"
    );
}

#[test]
fn soft_invalidation_keeps_the_last_frame_published() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    let frame = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();

    // A gap invalidates the cache but the published frame survives, so the
    // UI never flashes to an empty heatmap while the rebuild is queued.
    // Only the current book's rows go: a lost generation previews nothing.
    engine.prepare_restart(11, "test_gap");
    let published = engine.published().frame.unwrap();
    assert_eq!(
        published.projection.cells.iter().collect::<Vec<_>>(),
        frame
            .projection
            .cells
            .iter()
            .filter(|cell| !cell.current_book)
            .collect::<Vec<_>>()
    );
    assert_eq!(published.projection.current_book, None);

    // Disabling capture is a hard reset: the frame must vanish.
    engine.set_enabled(false, 12);
    assert!(engine.published().frame.is_none());
}

#[test]
fn cached_preview_keeps_source_identity_and_gap_removes_only_current_rows() {
    let mut engine = BookEngine::new("BTCUSDT");
    let mut config = engine.config.clone();
    config.live_lane.depth_time_averaging = true;
    engine.apply_visual_config(config);
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    let frame = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert!(frame.projection.cells.iter().any(|cell| cell.current_book));
    let source = frame.projection.current_book.unwrap();
    assert_eq!(source.update_id, Some(10));
    assert_eq!(
        source.event_ms, 999,
        "snapshot uses its effective timeline time"
    );
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_150,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(99.into(), 6.into()).unwrap()],
            vec![],
        ),
    });
    let published = engine.published();
    assert_eq!(published.health.last_update_id, Some(11));
    assert_eq!(
        published.frame.unwrap().projection.current_book,
        Some(source)
    );
    engine.prepare_restart(11, "test_gap");
    let gapped = engine.published().frame.unwrap();
    assert!(
        gapped
            .projection
            .cells
            .iter()
            .all(|cell| !cell.current_book)
    );
    assert_eq!(gapped.projection.current_book, None);
}

/// The user's complaint made executable: hiding the map is pixels only.
/// The recorder keeps filling history, the toggle punches no coverage gap,
/// and nothing is projected or published while nobody is watching.
#[test]
fn a_hidden_map_keeps_recording_and_costs_nothing_to_draw() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    let bars = [bar(900, 1_100)];
    engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert_eq!(engine.projection_builds, 1);

    // Hidden on *both* panes: the map on the candles is only half the
    // question now that the tape holds a switch of its own, and a gate
    // that shuts while the tape is still reading would be the bug the
    // split exists to prevent.
    let hidden = HeatmapConfig {
        show_depth: false,
        live_lane: LiveLaneStyle {
            enabled: false,
            ..engine.config.live_lane.clone()
        },
        ..engine.config.clone()
    };
    engine.apply_visual_config(hidden);
    assert!(engine.enabled(), "the recorder keeps running");
    assert!(!engine.depth_visible());
    assert!(
        !engine.any_layer_enabled(),
        "the worker's projection gate is shut, so no frame is built"
    );
    let published = engine.published();
    assert!(published.frame.is_none(), "nothing is left to draw");
    assert!(published.ladder.is_none(), "no ladder is copied per batch");
    assert!(published.live_end_ms.is_none());

    // Depth keeps landing in history while the map is closed.
    let updates_before = engine.depth_updates;
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 1_050,
        delta: BookDelta::new(
            11,
            11,
            vec![BookLevel::new(Decimal::from(99), Decimal::from(7)).unwrap()],
            Vec::new(),
        ),
    });
    assert_eq!(engine.depth_updates, updates_before + 1);
    assert_eq!(
        engine.projection_builds, 1,
        "recording never triggers a build on its own"
    );
    assert_eq!(
        engine.history.coverage_gaps().count(),
        0,
        "hiding the map punches no hole in the recording"
    );

    // Reopening repaints the past it kept recording.
    let shown = HeatmapConfig {
        show_depth: true,
        live_lane: LiveLaneStyle {
            enabled: true,
            ..engine.config.live_lane.clone()
        },
        ..engine.config.clone()
    };
    engine.apply_visual_config(shown);
    let reopened = engine
        .project(&request(&bars, (98.0, 102.0)), SettledAge::Recent)
        .unwrap();
    assert!(!reopened.projection.cells.is_empty());
    assert!(engine.published().ladder.is_some());
}

#[test]
fn events_below_capture_generation_are_ignored() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 500);
    engine.handle_depth_event(snapshot_event(499));
    assert!(!engine.history.book().is_initialized());
}

#[test]
fn delayed_event_from_an_older_reconnect_generation_is_ignored() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(DepthEvent::Status {
        symbol: "BTCUSDT".to_owned(),
        generation: 12,
        status: DepthStatus::Connecting,
    });
    engine.handle_depth_event(snapshot_event(11));
    assert!(!engine.history.book().is_initialized());
    assert_eq!(engine.latest_generation, Some(12));
}

#[test]
fn rejected_delta_closes_coverage_immediately() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    engine.handle_depth_event(DepthEvent::Update {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        event_time_ms: 998,
        delta: BookDelta::new(11, 11, Vec::new(), Vec::new()),
    });

    assert!(matches!(engine.history.status(), HistoryStatus::Gap { .. }));
    assert!(!engine.history.book().is_initialized());
    assert_eq!(engine.history.coverage_gaps().count(), 1);
}

#[test]
fn resync_status_opens_an_explicit_gap() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 10);
    engine.handle_depth_event(snapshot_event(10));
    engine.handle_depth_event(DepthEvent::Status {
        symbol: "BTCUSDT".to_owned(),
        generation: 10,
        status: DepthStatus::Resyncing {
            reason: DepthResyncReason::SequenceGap {
                expected_update_id: 11,
                first_update_id: 12,
                final_update_id: 13,
            },
        },
    });
    assert!(matches!(engine.history.status(), HistoryStatus::Gap { .. }));
    assert_eq!(engine.history.coverage_gaps().count(), 1);
}

#[test]
fn visual_config_update_never_carries_a_stale_bucket_back_in() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.set_enabled(true, 1);
    engine.handle_depth_event(snapshot_event(1));
    let base_after_auto = engine.base_capture_grouping();
    assert!(engine.history.book().is_initialized());

    // A visual update built from a stale UI mirror (default bucket) must
    // not reset the engine's auto-sized bucket or its history.
    let mut stale = HeatmapConfig {
        gamma: 1.2,
        ..HeatmapConfig::default()
    };
    stale.enabled = false; // also stale; engine keeps its own flag
    engine.apply_visual_config(stale);
    assert_eq!(engine.base_capture_grouping(), base_after_auto);
    assert!(engine.enabled());
    assert!(engine.history.book().is_initialized());
    assert_eq!(engine.history.config().gamma, 1.2);
}

#[test]
fn grouping_now_resets_history_and_disables_auto_base() {
    let mut engine = BookEngine::new("BTCUSDT");
    engine.apply_grouping_now(Decimal::new(5, 1));
    assert_eq!(engine.base_capture_grouping(), Decimal::new(5, 1));

    // The next snapshot must keep the hand-picked bucket.
    engine.set_enabled(true, 1);
    engine.handle_depth_event(snapshot_event(1));
    assert_eq!(engine.base_capture_grouping(), Decimal::new(5, 1));
}
/// The tape exists on a feed that streams prints and no book at all.
///
/// This is the end of the chain the mission opened: `live_end_ms` was read
/// off `latest_book_ms` behind a `depth_visible_anywhere()` gate, so
/// MetaTrader without market depth and every recorded replay published no
/// live edge — and with no live edge there is no lane, no divider, no
/// bubbles on the tape and no menu to configure it. The chip said "on" and
/// nothing was drawn.
#[test]
fn a_feed_of_prints_alone_publishes_a_live_edge() {
    let mut engine = BookEngine::new("BTCUSDT");
    let prints_only = HeatmapConfig {
        enabled: false,
        show_depth: false,
        show_aggressions: true,
        live_lane: LiveLaneStyle {
            enabled: true,
            show_depth: false,
            show_aggressions: true,
            ..engine.config.live_lane.clone()
        },
        ..engine.config.clone()
    };
    engine.apply_visual_config(prints_only);
    assert!(
        !engine.depth_visible(),
        "no map is being drawn on either pane"
    );
    assert!(engine.any_layer_enabled(), "the bubbles are, on both panes");

    engine.record_trade(&Trade {
        agg_id: 1,
        timestamp_ms: 4_200,
        price: Decimal::from(100),
        quantity: Decimal::from(2),
        side: Side::Buy,
    });
    assert_eq!(
        engine.published().live_end_ms,
        Some(4_200),
        "a chart fed by prints has a now, and therefore a tape"
    );
}
