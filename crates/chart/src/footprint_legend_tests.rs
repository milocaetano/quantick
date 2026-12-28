use super::*;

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

/// The mark is lit by missing data and a swapped style, never by a setting's
/// steady effect, routine words or `auto` doing what it was asked to.
#[test]
fn only_missing_data_or_a_swapped_style_warns() {
    let quiet = [
        facts(),
        LegendFacts {
            plate_over_map: true,
            debug: Some(" · [w20]"),
            ..facts()
        },
        LegendFacts {
            requested_style: "auto",
            drawn_style: "bidask",
            ..facts()
        },
        LegendFacts {
            requested_style: "cluster",
            drawn_style: "bidask",
            level: DetailLevel::Marks,
            ..facts()
        },
    ];
    for facts in quiet {
        assert_eq!(warning_text(&facts), None, "{facts:?}");
    }
    let lit = LegendFacts {
        capped: true,
        aggregated_any: true,
        zone_cap: Some(24),
        requested_style: "cluster",
        drawn_style: "bidask",
        ..facts()
    };
    assert_eq!(
        warning_text(&lit).expect("four notes"),
        "Footprint cut short: too many rows for one screen\n\
         Footprint hidden on bars with coarser rows\n\
         Only the strongest 24 zones are marked\n\
         Footprint drawn as bidask: no room for cluster at this zoom"
    );
}

/// The warning is painted, and the label font lacks some glyphs, such as an arrow;
/// every font draws ASCII.
#[test]
fn the_warning_writes_only_characters_every_font_has() {
    for asked in FootprintStyle::ALL {
        for drawn in FootprintStyle::ALL {
            let text = warning_text(&LegendFacts {
                requested_style: asked.id(),
                drawn_style: drawn.id(),
                level: DetailLevel::Detailed,
                aggregated_any: true,
                capped: true,
                zone_cap: Some(24),
                ..facts()
            })
            .expect("a cut footprint warns");
            assert!(text.is_ascii(), "{text}");
        }
    }
}
