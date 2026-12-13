use super::*;
#[test]
fn snapshot_missing_decoration_uses_legacy_bytes_without_discarding_saved_colors() {
    let authored = quantick_appearance::ResolvedTheme::parse(
        "version=1\nname='Authored decoration'\n[orderflow.colors]\nseparator='#223344AA'",
    )
    .unwrap();
    let mut saved = authored.orderflow;
    saved.buy = [12, 34, 56, 255];
    let source = toml::to_string(&PaletteChoice::Snapshot(saved)).unwrap();
    let legacy = source
        .lines()
        .filter(|line| !line.starts_with("crown_backing =") && !line.starts_with("separator ="))
        .collect::<Vec<_>>()
        .join("\n");
    let choice: PaletteChoice = toml::from_str(&legacy).unwrap();
    let restored = choice.resolve(&authored.orderflow);
    assert_eq!(restored.buy, [12, 34, 56, 255]);
    assert_eq!(restored.crown_backing, [0, 0, 0, 110]);
    assert_eq!(restored.separator, [0, 0, 0, 170]);
    let roundtrip: PaletteChoice = toml::from_str(&toml::to_string(&choice).unwrap()).unwrap();
    assert_eq!(roundtrip, choice);
    assert_eq!(
        PaletteChoice::Snapshot(saved)
            .resolve(&quantick_appearance::ResolvedTheme::default().orderflow),
        saved
    );
    assert_eq!(
        PaletteChoice::Historical(HeatmapTheme::Bookmap)
            .resolve(&authored.orderflow)
            .separator,
        [0, 0, 0, 170]
    );
    assert_ne!(
        PaletteChoice::Inherited
            .resolve(&authored.orderflow)
            .separator,
        [0, 0, 0, 170]
    );
}
