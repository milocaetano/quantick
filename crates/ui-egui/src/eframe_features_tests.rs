//! eframe 0.38 builds with `default-features = false`, which drops the
//! system clipboard and opening links in the browser unless the workspace
//! names them; 0.29's defaults had both.

#[test]
fn eframe_keeps_the_clipboard_and_link_features() {
    let manifest: toml::Table = include_str!("../../../Cargo.toml").parse().unwrap();
    let features = &manifest["workspace"]["dependencies"]["eframe"]["features"];
    let features: Vec<_> = features
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.as_str())
        .collect();
    for needed in ["clipboard", "links"] {
        assert!(
            features.contains(&needed),
            "eframe lost its `{needed}` feature: {features:?}"
        );
    }
}

/// egui 0.37 moved the NotoEmoji and emoji-icon fallback fonts behind its
/// `monochrome_emoji_fonts` feature. 0.29 drew these from them: the strategy
/// badge's `⚡` and the route sheet's marks.
#[test]
fn the_installed_fonts_still_draw_the_emoji_the_app_writes() {
    use crate::panel_test_support::TestPass as _;
    let ctx = eframe::egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let _ = ctx.test_pass(eframe::egui::RawInput::default(), |_| {});
    let font = eframe::egui::FontId::proportional(12.0);
    for glyph in ['⚡', '🔴', '⭕'] {
        assert!(
            ctx.fonts_mut(|fonts| fonts.has_glyph(&font, glyph)),
            "no font draws {glyph:?}"
        );
    }
}

/// The footprint note is drawn in the chart label font: every character of its
/// longest forms has a glyph there, whatever style it names.
#[test]
fn the_label_font_draws_every_character_of_the_footprint_note() {
    use crate::panel_test_support::TestPass as _;
    use quantick_chart::footprint_legend::{LegendFacts, legend_text};
    use quantick_chart::footprint_lod::DetailLevel;
    use quantick_chart::footprint_style::FootprintStyle;
    let ctx = eframe::egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let _ = ctx.test_pass(eframe::egui::RawInput::default(), |_| {});
    let font = eframe::egui::FontId::proportional(10.5);
    let missing = |text: &str| -> Vec<char> {
        let drawn = |glyph| ctx.fonts_mut(|fonts| fonts.has_glyph(&font, glyph));
        text.chars().filter(|&glyph| !drawn(glyph)).collect()
    };
    assert_eq!(missing("a → b"), ['→'], "the control: no arrow");
    for style in FootprintStyle::ALL {
        for level in [
            DetailLevel::Off,
            DetailLevel::Marks,
            DetailLevel::Profile,
            DetailLevel::Compact,
            DetailLevel::Detailed,
        ] {
            let text = legend_text(&LegendFacts {
                requested_style: "auto",
                drawn_style: style.id(),
                detailed_legend: style.detailed_legend(),
                level,
                candle_width: 20.0,
                numbers_at_px: 46.0,
                rows: 10.into(),
                split_hint: Some(2.3),
                min_qty: 20.into(),
                heat_cells: true,
                aggregated_any: true,
                side_inferred: true,
                plate_over_map: true,
                capped: true,
                zone_cap: Some(24),
                debug: None,
            });
            let missing = missing(&text);
            assert!(missing.is_empty(), "{missing:?} in {text}");
        }
    }
}
