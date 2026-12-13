use super::*;
use crate::{DrawingPayload, FontFamily, PresetContext, TextPayload};
use quantick_appearance::ChartSurface;

#[test]
fn light_creates_black_drawings_and_blue_gray_profiles_without_recoloring_saved_styles() {
    let path = crate::scratch::thread_dir("light-drawing-defaults").join(PRESETS_FILE);
    let mut store = PresetStore::load_from(&path);
    let mut appearance = quantick_appearance::Appearance::default();
    store.sync_theme(&appearance);
    let original: Vec<_> = crate::DRAWING_TOOLS
        .into_iter()
        .map(|tool| PresetContext::new(&store, ChartSurface::Paper.into()).new_drawing(tool))
        .collect();
    appearance.apply(quantick_appearance::LIGHT).unwrap();
    store.sync_theme(&appearance);
    for (tool, existing) in crate::DRAWING_TOOLS.into_iter().zip(original) {
        let fresh = PresetContext::new(&store, ChartSurface::Paper.into()).new_drawing(tool);
        // Every tool is born black on paper but those whose colour is
        // their meaning: the buy and sell marks and the profile. The
        // anchored VWAP keeps its own slate role colour.
        let expected = match tool.id() {
            "fixed-range-profile" => [122, 142, 194, 255],
            "arrow-mark-up" => [31, 122, 52, 255],
            "arrow-mark-down" => [198, 40, 40, 255],
            "anchored-vwap" => [43, 54, 64, 255],
            _ => [0, 0, 0, 255],
        };
        assert_eq!(fresh.style.color.to_array(), expected, "{}", tool.id());
        assert_eq!(fresh.style.width_px, existing.style.width_px);
        assert_eq!(fresh.style.fill_alpha, existing.style.fill_alpha);
        assert_eq!(existing.style, tool.default_style());
    }
    let line = crate::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "trend-line")
        .unwrap();
    let legacy: StoredStyle =
        toml::from_str("color = '#8ab4f8'\nwidth_px = 1.0\nfill_alpha = 20").unwrap();
    let authored = legacy.to_style().unwrap();
    store.set_default_style(line.id(), Ground::Light, Some(authored));
    let mut loaded = PresetStore::load_from(&path);
    loaded.sync_theme(&appearance);
    assert_eq!(
        PresetContext::new(&loaded, ChartSurface::Paper.into())
            .new_drawing(line)
            .style,
        authored
    );
    let profile = crate::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "fixed-range-profile")
        .unwrap();
    loaded.set_default_style(profile.id(), Ground::Light, Some(authored));
    let mut restored = PresetStore::load_from(&path);
    restored.sync_theme(&appearance);
    assert_eq!(
        PresetContext::new(&restored, ChartSurface::Paper.into())
            .new_drawing(profile)
            .style,
        authored
    );
    assert_ne!(
        appearance
            .resolved()
            .color(quantick_appearance::Token::Accent),
        appearance
            .resolved()
            .color(quantick_appearance::Token::DrawingDefault)
    );
}

#[test]
fn every_registered_tool_keeps_its_historical_dark_default() {
    use crate::ToolCatalog;
    let dark = quantick_appearance::ResolvedTheme::default();
    for tool in crate::DRAWING_TOOLS {
        assert_eq!(
            tool.themed_style(Some(&dark)),
            tool.default_style(),
            "{}",
            tool.id()
        );
    }
}

#[test]
fn new_objects_follow_the_theme_and_saved_defaults_roundtrip_as_authored() {
    // The bundled appearance paints a dark canvas, so its saves land on the dark ground.
    let path = crate::scratch::thread_dir("appearance-drawing").join(PRESETS_FILE);
    let _ = std::fs::remove_file(&path);
    let mut store = PresetStore::load_from(&path);
    let mut appearance = quantick_appearance::Appearance::default();
    store.sync_theme(&appearance);
    let text = crate::DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "text")
        .unwrap();
    let original = PresetContext::new(&store, ChartSurface::Paper.into()).new_drawing(text);
    let source = "version = 1\nname = 'new defaults'\n[colors]\ndrawing_default = '#12345680'\n[typography.drawing]\nfamily = 'monospace'\nsize = 32.0";
    appearance.apply(source).unwrap();
    store.sync_theme(&appearance);
    let themed = PresetContext::new(&store, ChartSurface::Paper.into()).new_drawing(text);
    assert_ne!(themed.style.color, original.style.color);
    assert_eq!(original.style, text.default_style());
    let payload = themed
        .payload
        .as_any()
        .downcast_ref::<TextPayload>()
        .unwrap();
    assert_eq!(
        (payload.size_px, payload.family),
        (32.0, FontFamily::Monospace)
    );
    store.set_default_style(text.id(), Ground::Dark, Some(themed.style));
    store.set_default_config(text.id(), Ground::Dark, payload.export_preset());
    let mut loaded = PresetStore::load_from(&path);
    loaded.sync_theme(&quantick_appearance::Appearance::default());
    let saved = PresetContext::new(&loaded, ChartSurface::Paper.into()).new_drawing(text);
    assert_eq!(
        saved.style, themed.style,
        "translucent premultiplied bytes roundtrip exactly"
    );
    assert!(saved.payload.eq_dyn(themed.payload.as_ref()));
    // An explicit saved color equal to the old factory default is still authored.
    loaded.set_default_style(text.id(), Ground::Dark, Some(original.style));
    let mut loaded = PresetStore::load_from(&path);
    loaded.sync_theme(&appearance);
    assert_eq!(
        PresetContext::new(&loaded, ChartSurface::Paper.into())
            .new_drawing(text)
            .style,
        original.style
    );
    // Legacy config had only a size: it captures the historical proportional face.
    loaded.set_default_config(
        text.id(),
        Ground::Dark,
        Some(toml::from_str("size_px = 18.0").unwrap()),
    );
    let fresh = PresetContext::new(&loaded, ChartSurface::Paper.into()).new_drawing(text);
    let payload = fresh
        .payload
        .as_any()
        .downcast_ref::<TextPayload>()
        .unwrap();
    assert_eq!(
        (payload.size_px, payload.family),
        (18.0, FontFamily::Proportional)
    );
    let legacy: StoredStyle =
        toml::from_str("color = '#8ab4f8'\nwidth_px = 1.0\nfill_alpha = 20").unwrap();
    assert_eq!(legacy.to_style().unwrap().color, original.style.color);
}
