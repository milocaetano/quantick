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
/// badge's `⚡` and the route sheet's marks. The footprint note writes `·` and `×`.
#[test]
fn the_installed_fonts_still_draw_the_emoji_the_app_writes() {
    use crate::panel_test_support::TestPass as _;
    let ctx = eframe::egui::Context::default();
    crate::theme::install_fonts(&ctx);
    let _ = ctx.test_pass(eframe::egui::RawInput::default(), |_| {});
    let font = eframe::egui::FontId::proportional(12.0);
    for glyph in ['⚡', '🔴', '⭕', '·', '×'] {
        assert!(
            ctx.fonts_mut(|fonts| fonts.has_glyph(&font, glyph)),
            "no font draws {glyph:?}"
        );
    }
}
