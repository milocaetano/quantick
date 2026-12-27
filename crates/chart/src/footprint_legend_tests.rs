use super::*;
use crate::footprint_style::FootprintStyle;

fn facts() -> LegendFacts<'static> {
    LegendFacts {
        requested_style: "split",
        drawn_style: "split",
        detailed_legend: "sell|buy",
        level: DetailLevel::Profile,
        candle_width: 20.0,
        numbers_at_px: 46.0,
        rows: Decimal::from(10),
        split_hint: Some(2.3),
        min_qty: Decimal::ZERO,
        heat_cells: false,
        aggregated_any: false,
        side_inferred: false,
        plate_over_map: false,
        capped: false,
        zone_cap: None,
        debug: None,
    }
}

#[test]
fn the_legend_names_both_zoom_axes() {
    assert_eq!(
        legend_text(&facts()),
        "footprint · profile · numbers at 2.3× this width · rows 10 · single rows at 2.3× height"
    );
}

#[test]
fn a_hand_over_and_the_filters_are_spoken() {
    let text = legend_text(&LegendFacts {
        drawn_style: "bidask",
        requested_style: "cluster",
        level: DetailLevel::Detailed,
        split_hint: None,
        min_qty: Decimal::from(20),
        plate_over_map: true,
        zone_cap: Some(24),
        ..facts()
    });
    assert_eq!(
        text,
        "footprint · cluster > bidask · sell|buy · rows 10 · min qty 20 \
             · map hidden behind the bars · strongest 24 zones"
    );
}

/// `ui-egui` tests that the label font draws `·` and `×`; every font draws ASCII.
#[test]
fn the_note_writes_only_characters_the_label_font_has() {
    for drawn in FootprintStyle::ALL {
        for level in [
            DetailLevel::Off,
            DetailLevel::Profile,
            DetailLevel::Detailed,
        ] {
            let text = legend_text(&LegendFacts {
                requested_style: "auto",
                drawn_style: drawn.id(),
                detailed_legend: drawn.detailed_legend(),
                level,
                min_qty: Decimal::from(20),
                heat_cells: true,
                aggregated_any: true,
                side_inferred: true,
                plate_over_map: true,
                capped: true,
                zone_cap: Some(24),
                ..facts()
            });
            let known = |glyph: char| glyph.is_ascii() || matches!(glyph, '·' | '×');
            assert!(text.chars().all(known), "{text}");
        }
    }
}
