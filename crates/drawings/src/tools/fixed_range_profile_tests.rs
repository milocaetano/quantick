use super::*;
use crate::test_prelude::*;
#[path = "fixed_range_profile/tests/levels.rs"]
mod levels;
#[path = "fixed_range_profile/tests/precise_hit.rs"]
mod precise_hit;
use crate::chart::PriceScale;
use crate::{ChartPoint, ValueUnit};

/// One venue candle's worth of profile — enough to carry a `vol` figure
/// into the status line.
fn some_profile() -> VolumeProfile {
    let bar = quantick_engine::Bar {
        open_time: 0,
        close_time: 60_000,
        open: Decimal::from(100),
        high: Decimal::from(104),
        low: Decimal::from(100),
        close: Decimal::from(102),
        buy_volume: Decimal::from(6),
        sell_volume: Decimal::from(4),
        trade_count: 10,
    };
    let ladder = quantick_engine::BarFootprint::approximated(
        &bar,
        Decimal::ONE,
        quantick_engine::DEFAULT_LEVEL_CAP,
    )
    .expect("the candle traded");
    VolumeProfile::merge(vec![&ladder], quantick_engine::DEFAULT_LEVEL_CAP)
        .expect("one ladder folds")
}

/// A real owner for payload/geometry tests, refreshed through the public domain path.
fn refreshed_cache(rows: &[(i64, i64)], last_slot: usize) -> FrvpCache {
    use crate::anchored::{ProfileInputs, ProfileRequest};
    use quantick_engine::{BarSpec, Side, Trade, bar_registry::BarConfiguration};
    let mut builder = BarConfiguration::from(BarSpec::Tick(1)).build();
    let mut footprint = quantick_engine::FootprintBuilder::new(Decimal::ONE, 4096);
    let mut closed = Vec::new();
    for &(price, quantity) in rows {
        let trade = Trade {
            agg_id: 1,
            timestamp_ms: 0,
            price: Decimal::from(price),
            quantity: Decimal::from(quantity),
            side: Side::Buy,
        };
        builder.push_into(&trade, &mut closed);
        footprint.push(&trade);
    }
    let bars = vec![closed.pop().expect("fixture trade closes a bar"); last_slot + 1];
    let ladder = footprint.close().unwrap();
    let mut owned = None;
    FrvpCache::refresh(
        &mut owned,
        ProfileRequest {
            min_bar: 0.0,
            max_bar: f32::MAX,
            extend_right: true,
            approximate_history: false,
            value_area_pct: DEFAULT_VALUE_AREA_PCT,
        },
        &ProfileInputs {
            closed: &bars,
            ladders: &[ladder],
            prefix: &[],
            partial_ladder: None,
            group: Decimal::ONE,
            series_revision: 0,
            partial_version: 0,
            blocked: false,
            side_inferred: false,
            partial_bucket_slot: None,
            budget: 1500,
        },
    );
    owned.expect("refresh installs a result")
}

fn cache_for(total: usize, covered: usize, approximated: usize) -> ProfileOutput<'static> {
    ProfileOutput {
        key: FrvpCacheKey {
            start_slot: 0,
            end_slot: total.saturating_sub(1),
            group: Decimal::ONE,
            series_revision: 0,

            include_partial: false,
            partial_snapshot: 0,
            value_area_pct: DEFAULT_VALUE_AREA_PCT,
            blocked: false,
            side_inferred: false,
            approximate: approximated > 0,
            partly_covered: false,
        },
        profile: None,
        empty: None,
        bars_covered: covered,
        closed_covered: covered,
        bars_approximated: approximated,
        bars_partly_covered: 0,
        bars_folded: total,
        bars_total: total,
        folding: false,
    }
}

/// The same cache mid-fill: `folded` of `total` bars in, the fold still
/// running over the rest.
fn folding_cache(total: usize, folded: usize) -> ProfileOutput<'static> {
    ProfileOutput {
        folding: true,
        bars_folded: folded,
        ..cache_for(total, folded, 0)
    }
}

/// A profile still filling says so, and says how far it has got. Without
/// this the histogram would read as the whole range's while it is still a
/// prefix of it — a number that moves under the trader with nothing on
/// screen admitting it.
#[test]
fn status_line_counts_out_a_fold_still_running() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &folding_cache(25_003, 4_000), &payload, false);
    assert!(
        status.contains(" · loading 4000 of 25003 bars"),
        "a fold in flight names its progress: {status}"
    );
    // And it does not *also* claim partial coverage: the bars it has not
    // reached are late, not missing.
    assert!(!status.contains("profile from"), "{status}");
}

/// The fold finishing turns the progress line off — a complete profile
/// must not keep counting.
#[test]
fn status_line_drops_the_progress_once_the_fold_is_done() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &cache_for(85, 85, 0), &payload, false);
    assert!(!status.contains("loading"), "{status}");
}

/// The regression that started this: an exact, fully covered profile used
/// to print `vol` with no denominator, so two profiles side by side could
/// not be told apart between "different window" and "different market".
#[test]
fn status_line_always_names_the_bar_count() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &cache_for(85, 85, 0), &payload, false);
    assert!(
        status.contains(" · 85 bars"),
        "a complete range still owes its span: {status}"
    );
    assert!(status.starts_with("vol "), "{status}");
    // Nothing is claimed about coverage or approximation when neither
    // applies — the count alone is the whole story.
    assert!(!status.contains("profile from"), "{status}");
    assert!(!status.contains("approximated"), "{status}");
}

#[test]
fn status_line_counts_one_bar_in_the_singular() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &cache_for(1, 1, 0), &payload, false);
    assert!(status.contains(" · 1 bar"), "{status}");
    assert!(!status.contains("1 bars"), "{status}");
}

/// The approximation caveat reads as a caveat. `approximated from OHLC
/// (85 of 85 bars)` parsed as a coverage reassurance while meaning that
/// every single row placement was a guess.
#[test]
fn status_line_names_approximated_bars_as_a_caveat() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &cache_for(85, 0, 85), &payload, false);
    assert!(status.contains(" · 85 bars"), "the span, always: {status}");
    assert!(
        status.contains(" · 85 of 85 approximated from OHLC"),
        "{status}"
    );
}

/// A range still under construction says so: the same anchors read
/// differently a second later, and that is not a mystery the trader
/// should have to solve.
#[test]
fn status_line_speaks_the_forming_bar() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let mut cache = cache_for(30, 30, 0);
    assert!(!status_line(&profile, &cache, &payload, false).contains("forming"));
    cache.key.include_partial = true;
    let status = status_line(&profile, &cache, &payload, false);
    assert!(status.contains(" · incl. forming bar"), "{status}");
}

/// Delta's sign is the whole reading, so it is written, not implied by
/// the absence of a hyphen. This is the label that sent two readers to
/// the wrong side of the tape.
#[test]
fn delta_writes_its_sign_on_both_sides_of_zero() {
    assert_eq!(fmt_signed_qty(Decimal::from(214)), "+214.00");
    assert_eq!(fmt_signed_qty(Decimal::from(-214)), "-214.00");
    assert_eq!(fmt_signed_qty(Decimal::ZERO), "0.00", "zero took no side");
    // Volume is unsigned and must not grow a `+`.
    assert_eq!(fmt_qty(Decimal::from(985)), "985.00");

    let payload = FrvpPayload::default();
    let status = status_line(&some_profile(), &cache_for(85, 85, 0), &payload, false);
    assert!(
        status.contains("Δ +"),
        "a buy-side delta is signed: {status}"
    );
}

/// The status line slides left to keep its tail — where every caveat
/// lives — inside the pane, and gives up the tail only when the label is
/// wider than the pane itself.
#[test]
fn a_label_near_the_right_edge_slides_in_instead_of_being_clipped() {
    let bounds = PxRect::from_min_max(pos2(100.0, 0.0), pos2(900.0, 400.0));
    // Comfortably inside: left alone.
    assert_eq!(clamped_label_x(200.0, 300.0, bounds), 200.0);
    // Would overrun the right edge: slid back so it ends exactly on it.
    assert_eq!(clamped_label_x(800.0, 300.0, bounds), 600.0);
    // Flush against the right edge is not a slide.
    assert_eq!(clamped_label_x(600.0, 300.0, bounds), 600.0);
    // Wider than the whole pane: the head wins, the tail overflows.
    assert_eq!(clamped_label_x(400.0, 1000.0, bounds), 100.0);
    // Never dragged left of the pane by a range anchored off-screen.
    assert_eq!(clamped_label_x(-50.0, 200.0, bounds), 100.0);
}

/// The same rule down the price axis. A profile folding a long history
/// spans more price than the window shows, so its bottom — and the whole
/// caveat line hanging off it — used to sit below the pane. The label
/// follows the object into view; an object entirely out of view keeps its
/// label out with it.
#[test]
fn a_label_under_a_taller_than_the_window_profile_slides_into_view() {
    let bounds = PxRect::from_min_max(pos2(100.0, 0.0), pos2(900.0, 400.0));
    // Object crossing the pane, label below the bottom edge: slid up so
    // it ends exactly on it.
    assert_eq!(clamped_label_y(900.0, (-500.0, 880.0), 12.0, bounds), 388.0);
    // Comfortably inside: left alone.
    assert_eq!(clamped_label_y(200.0, (150.0, 260.0), 12.0, bounds), 200.0);
    // The object is entirely below the pane: no caption for something
    // that is not on screen.
    assert_eq!(clamped_label_y(900.0, (500.0, 880.0), 12.0, bounds), 900.0);
    // And entirely above it.
    assert_eq!(
        clamped_label_y(-100.0, (-500.0, -120.0), 12.0, bounds),
        -100.0
    );
}

/// The developing mode's live edge lands on the newest covered slot's
/// trailing edge — half a slot past its centre, the same
/// centre-is-the-integer convention the fold reads anchors with. A full
/// slot past it drew the range one candle wider than it folded.
#[test]
fn the_developing_edge_stops_at_the_newest_slots_trailing_edge() {
    let mut payload = FrvpPayload {
        extend_right: true,
        ..FrvpPayload::default()
    };
    // end_slot 30 while the anchors only reach bar 20.
    payload.cache = Some(refreshed_cache(&[(100, 1)], 30));
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0);
    let anchors = [ChartPoint::at(10.0, 104.0), ChartPoint::at(20.0, 96.0)];
    // 10 bars over 200px → 20px per slot, bar 10 at x=100.
    let points = [pos2(100.0, 120.0), pos2(300.0, 280.0)];
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: &payload,
        anchors: &anchors,
        scale: &scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: false,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    };
    let (left, right) = range_edges(&payload, &points, &ctxt);
    assert_eq!(left, 100.0, "the drawn left edge is untouched");
    // Slot 30's centre is at x = 100 + (30-10)*20 = 500; its trailing
    // edge is half a slot further.
    assert_eq!(right, 510.0);
}

/// The short first bar's shortfall is named, not topped up. Without this
/// the range read as fully covered while missing whatever traded in that
/// interval before the app connected — 36% of a minute, 94% of an hour,
/// measured on a live BTCUSDT connect. It is worded for the tape, not for
/// the seam: a pane with no venue history has no seam and a short first
/// bar all the same.
#[test]
fn status_line_speaks_a_partly_covered_first_tape_bar() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let mut cache = cache_for(3, 3, 0);
    assert!(!status_line(&profile, &cache, &payload, false).contains("partly covered"));

    cache.bars_partly_covered = 1;
    cache.key.partly_covered = true;
    let status = status_line(&profile, &cache, &payload, false);
    assert!(
        status.contains(" · first tape bar partly covered"),
        "{status}"
    );
    assert!(!status.contains("seam"), "no seam is claimed: {status}");
    // It is a caveat about one bar, not a coverage shortfall: all three
    // bars still contributed, so the "N of M" clause stays quiet.
    assert!(!status.contains("profile from"), "{status}");
    assert!(status.contains(" · 3 bars"), "{status}");
}

/// Partial coverage keeps its own explicit `N of M`, on top of the span.
#[test]
fn status_line_still_speaks_partial_coverage() {
    let profile = some_profile();
    let payload = FrvpPayload::default();
    let status = status_line(&profile, &cache_for(85, 40, 0), &payload, false);
    assert!(status.contains(" · 85 bars"), "{status}");
    assert!(status.contains(" · profile from 40 of 85 bars"), "{status}");
}

/// The handles sit on the drawn object — each anchor's x at the visible
/// extent's midpoint — and a handle drag moves only that edge's bar,
/// never the anchors' prices. This is what makes the resize findable
/// after any drag: the grab points are wherever the histogram is.
#[test]
fn handles_ride_the_visible_object_and_resize_in_time_only() {
    let chart_rect = PxRect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 400.0));
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0);
    let payload = FrvpPayload::default();
    let anchors = [ChartPoint::at(10.0, 104.0), ChartPoint::at(30.0, 96.0)];
    let points = [pos2(100.0, 120.0), pos2(300.0, 280.0)];
    let ctxt = DrawContext {
        appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
        payload: &payload,
        anchors: &anchors,
        scale: &scale,
        px_per_bar: 20.0,
        unit: ValueUnit::Price,
        primary_band: true,
        style: DrawingStyle::default(),
        selected: true,
        halo: false,
        content_editing: false,
        text: &crate::UNMEASURED,
    };

    let handles = TOOL
        .handles(chart_rect, &points, &ctxt)
        .expect("overridden");
    // No cache: the extent falls back to the anchors' heights, midpoint
    // 200. Each handle keeps its own anchor's x.
    assert_eq!(
        handles.as_slice(),
        &[pos2(100.0, 200.0), pos2(300.0, 200.0)]
    );

    // Dragging the right handle left shrinks the range: only that
    // anchor's x moves, both ys (prices) stay put.
    let dragged = TOOL
        .drag_handle(
            chart_rect,
            &points,
            1,
            pos2(180.0, 350.0),
            &ctxt,
            Constrain::Free,
        )
        .expect("tool owns the gesture");
    assert_eq!(
        dragged.as_slice(),
        &[pos2(100.0, 120.0), pos2(180.0, 280.0)]
    );

    // An extent taller than the viewport clamps the handles into the
    // visible band instead of hiding them off screen.
    let tall = [pos2(100.0, -900.0), pos2(300.0, 1500.0)];
    let clamped = TOOL.handles(chart_rect, &tall, &ctxt).expect("overridden");
    assert!(
        clamped.iter().all(|handle| chart_rect
            .expand(-HANDLE_EDGE_MARGIN_PX + 0.5)
            .contains(*handle)),
        "handles stay inside the band: {clamped:?}"
    );
}

/// The fill→silhouette cut and the developing edge both project through
/// the anchors' own affine bar→x map; anchors sharing a bar have no
/// slope and must answer `None`, never a division blow-up.
#[test]
fn bar_x_extends_the_anchors_affine_map() {
    let anchors = [ChartPoint::at(10.0, 100.0), ChartPoint::at(20.0, 105.0)];
    let points = [pos2(100.0, 0.0), pos2(300.0, 0.0)];
    // 10 bars over 200px → 20px per bar; bar 15 lands halfway.
    assert_eq!(bar_x(&points, &anchors, 15.0), Some(200.0));
    // Extrapolation works the same both ways.
    assert_eq!(bar_x(&points, &anchors, 25.0), Some(400.0));
    assert_eq!(bar_x(&points, &anchors, 5.0), Some(0.0));

    let flat = [ChartPoint::at(10.0, 100.0), ChartPoint::at(10.0, 105.0)];
    assert_eq!(bar_x(&points, &flat, 15.0), None);
}

#[test]
fn a_new_profile_starts_without_labels() {
    assert!(
        !FrvpPayload::default().show_labels,
        "the status line and price plates are opt-in"
    );
}

#[test]
fn a_preset_with_labels_on_keeps_them_on() {
    let labelled = FrvpPayload {
        show_labels: true,
        ..FrvpPayload::default()
    };
    let exported = labelled.export_preset().expect("frvp exports its preset");
    let mut restored = FrvpPayload::default();
    assert!(restored.import_preset(&exported));
    assert!(restored.show_labels, "a saved opt-in survives the new default");
}

#[test]
fn a_preset_saved_before_labels_were_opt_in_opens_without_them() {
    // Every profile saved while labels defaulted on carries
    // `show_labels = true` without the trader ever choosing it.
    let mut legacy = FrvpPayload::default().export_preset().unwrap();
    let table = legacy.as_table_mut().unwrap();
    table.retain(|key, _| key != "labels");
    table.insert("show_labels".into(), toml::Value::Boolean(true));
    let mut restored = FrvpPayload::default();
    assert!(restored.import_preset(&legacy), "the rest of the preset still loads");
    assert!(!restored.show_labels, "an inherited default is not an opt-in");
}

#[test]
fn preset_round_trip_excludes_the_cache() {
    let mut payload = FrvpPayload {
        value_area_pct: 68,
        width_frac: 0.5,
        show_value_area: false,
        show_poc: true,
        delta_coloring: true,
        show_labels: false,
        extend_right: true,
        outline_over_heatmap: false,
        approximate_history: false,
        heat_first_slot: None,
        cache: Some(refreshed_cache(&[(100, 1)], 5)),
    };
    let exported = payload.export_preset().expect("frvp exports its preset");
    // No derived state travels with a preset.
    assert!(!exported.to_string().contains("cache"));

    let mut restored = FrvpPayload::default();
    assert!(restored.import_preset(&exported));
    assert_eq!(restored.value_area_pct, 68);
    assert!(restored.delta_coloring);
    assert!(
        !restored.outline_over_heatmap,
        "the over-heatmap choice travels with the preset"
    );
    assert!(restored.cache.is_none(), "a preset never installs a cache");

    // Equality ignores the cache: dropping it changes nothing.
    let with_cache = payload.clone();
    payload.cache = None;
    assert!(payload.eq_dyn(&with_cache));
}

#[test]
fn import_rejects_bad_versions_and_bad_fractions() {
    let mut payload = FrvpPayload::default();
    let mut bad = payload.export_preset().unwrap();
    if let toml::Value::Table(table) = &mut bad {
        table.insert("version".into(), toml::Value::Integer(99));
    }
    assert!(!payload.import_preset(&bad));

    let mut zero_pct = payload.export_preset().unwrap();
    if let toml::Value::Table(table) = &mut zero_pct {
        table.insert("value_area_pct".into(), toml::Value::Integer(0));
    }
    assert!(!payload.import_preset(&zero_pct));
}
