use super::*;
use crate::chart::PriceScale;
use crate::test_prelude::*;
use crate::{ChartPoint, ValueUnit};
use quantick_indicators::native::AVWAP_PLOT_COUNT as AVWAP_ROW_WIDTH;

fn cache_with_rows(first_slot: usize, rows: &[[f64; AVWAP_ROW_WIDTH]]) -> AverageOutput<'_> {
    AverageOutput {
        key: AvwapCacheKey {
            anchor_slot: first_slot,
            timeline_revision: 0,
            closed_len: first_slot + rows.len(),
            prefix_len: 0,
            source: SourceId::Hlc3,
            bands: AvwapPayload::default().bands,
        },
        partial: None,
        first_slot,
        rows,
    }
}

#[test]
fn preset_round_trip_excludes_the_cache() {
    let mut payload = AvwapPayload {
        source: SourceId::Close,
        bands: [
            AvwapBand {
                on: true,
                mult: 1.5,
            },
            AvwapBand {
                on: true,
                mult: 2.5,
            },
            AvwapBand {
                on: false,
                mult: 3.0,
            },
        ],
        cache: None,
    };
    let mut builder =
        quantick_engine::bar_registry::BarConfiguration::from(quantick_engine::BarSpec::Tick(1))
            .build();
    let mut closed = Vec::new();
    builder.push_into(
        &quantick_engine::Trade {
            agg_id: 1,
            timestamp_ms: 0,
            price: rust_decimal::Decimal::from(100),
            quantity: rust_decimal::Decimal::ONE,
            side: quantick_engine::Side::Buy,
        },
        &mut closed,
    );
    let bar = closed.pop().unwrap();
    AvwapCache::refresh(
        &mut payload.cache,
        crate::anchored::AverageRequest {
            anchor_bar: 2.0,
            source: payload.source,
            bands: payload.bands,
        },
        &crate::anchored::AverageInputs {
            closed: &[bar.clone(), bar.clone(), bar],
            partial: None,
            prefix: &[],
            timeline_revision: 0,
        },
    );
    assert!(payload.cache.is_some());
    let exported = payload.export_preset().expect("avwap exports its preset");
    assert!(!exported.to_string().contains("cache"));

    let mut restored = AvwapPayload::default();
    assert!(restored.import_preset(&exported));
    assert_eq!(restored.source, SourceId::Close);
    assert_eq!(restored.bands[0].mult, 1.5);
    assert!(restored.bands[1].on);
    assert!(restored.cache.is_none(), "a preset never installs a cache");

    // Equality ignores the cache: dropping it changes nothing.
    let with_cache = payload.clone();
    payload.cache = None;
    assert!(payload.eq_dyn(&with_cache));
}

#[test]
fn import_rejects_bad_versions_flow_sources_and_bad_mults() {
    let mut payload = AvwapPayload::default();
    let mut bad = payload.export_preset().unwrap();
    if let toml::Value::Table(table) = &mut bad {
        table.insert("version".into(), toml::Value::Integer(99));
    }
    assert!(!payload.import_preset(&bad));

    let mut flow = payload.export_preset().unwrap();
    if let toml::Value::Table(table) = &mut flow {
        table.insert("source".into(), toml::Value::String("cvd".into()));
    }
    assert!(
        !payload.import_preset(&flow),
        "a flow series on the price axis is refused at load"
    );

    let mut negative = payload.export_preset().unwrap();
    if let toml::Value::Table(table) = &mut negative {
        table.insert(
            "band_mult".into(),
            toml::Value::Array(vec![
                toml::Value::Float(-1.0),
                toml::Value::Float(2.0),
                toml::Value::Float(3.0),
            ]),
        );
    }
    assert!(!payload.import_preset(&negative));
}

#[test]
fn every_avwap_source_is_price_scaled() {
    for source in AVWAP_SOURCES {
        assert!(source.is_price_scaled(), "{source:?}");
    }
}

#[test]
fn hit_test_finds_the_line_and_na_breaks_it() {
    let scale = PriceScale::from_range(90.0, 110.0, 0.0, 400.0);
    let payload = AvwapPayload::default();
    let rows = [
        [
            100.0,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
        ],
        [f64::NAN; AVWAP_ROW_WIDTH],
        [
            100.0,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
            f64::NAN,
        ],
    ];
    let cache = cache_with_rows(10, &rows);
    let anchors = [ChartPoint::at(10.0, 100.0)];
    let chart_rect = PxRect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 400.0));
    // Anchor bar 10 sits at x=100 with 20 px per bar.
    let anchor_screen = [pos2(100.0, scale.y(100.0))];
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
    let y = scale.y(100.0);
    // On the line at slot 10 and slot 12.
    assert!(hit_output(
        chart_rect,
        &anchor_screen,
        pos2(100.0, y),
        4.0,
        &ctxt,
        Some(cache)
    ));
    assert!(hit_output(
        chart_rect,
        &anchor_screen,
        pos2(140.0, y),
        4.0,
        &ctxt,
        Some(cache)
    ));
    // Slot 11 is `na`: nothing to grab there but the neighbours' reach.
    assert!(!hit_output(
        chart_rect,
        &anchor_screen,
        pos2(120.0, y + 30.0),
        4.0,
        &ctxt,
        Some(cache)
    ));
    // Far from the line and the anchor: no hit.
    assert!(!hit_output(
        chart_rect,
        &anchor_screen,
        pos2(300.0, y - 80.0),
        4.0,
        &ctxt,
        Some(cache)
    ));
}

#[test]
fn visible_rows_clips_to_the_chart() {
    let rows = [[100.0; AVWAP_ROW_WIDTH]; 100];
    let cache = cache_with_rows(0, &rows);
    let chart_rect = PxRect::from_min_max(pos2(0.0, 0.0), pos2(200.0, 400.0));
    // 20 px per bar, anchor bar 0 at x=0: slots 0..=10 are on screen.
    let range = visible_rows(&cache, 0.0, 0.0, 20.0, chart_rect);
    assert!(range.start == 0);
    assert!(range.end <= 13, "one slot of padding each side: {range:?}");
    assert!(range.end >= 11, "every on-screen slot draws: {range:?}");
    // A pane that cannot name its bar width draws nothing.
    assert_eq!(visible_rows(&cache, 0.0, 0.0, 0.0, chart_rect), 0..0);
}
