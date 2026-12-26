use super::*;
use crate::scratch::ScratchDir;

/// The built-in catalogue: every layer this file can name.
fn registry() -> LayerRegistry {
    LayerRegistry::default()
}

/// Files this build cannot read all open on the shipped answer alone.
#[test]
fn an_unknown_file_opens_on_the_shipped_default() {
    let dir = ScratchDir::new("chart-layers-fallback");
    for (row, text) in [
        ("missing", None),
        (
            "unknown version",
            Some("version = 99\n[layers]\nheatmap = false\n"),
        ),
        ("unreadable", Some("this is = = not toml")),
    ] {
        let path = dir.join(format!("{}.toml", row.replace(' ', "-")));
        if let Some(text) = text {
            std::fs::write(&path, text).unwrap();
        }
        let fresh = load(&path, &registry());
        assert_eq!(fresh, shipped_default(&registry()), "{row}");
        assert!(
            !fresh.is_empty(),
            "{row}: the shipped file has to reach the app"
        );
    }
}

/// The file is tracked and compiled in, so anything wrong with it is a
/// build-time mistake — and one that would otherwise degrade silently into
/// "the code decides", which is the state this file exists to end.
#[test]
fn the_shipped_default_parses_and_opens_the_flow_layers() {
    let shipped = shipped_default(&registry());
    for layer in [
        ChartLayer::Heatmap,
        ChartLayer::Footprint,
        ChartLayer::LiveStrip,
    ] {
        assert_eq!(
            shipped.get(&layer),
            Some(&true),
            "{} is what the chart is for; a first launch draws it",
            layer.id()
        );
    }
    assert_eq!(
        shipped.get(&ChartLayer::BackfillDivider),
        Some(&false),
        "the one layer a fresh chart holds back"
    );
    // The compass, on. The bars here are cut by ticks and volume, so
    // without it the only way to learn when a candle happened is to arm
    // the crosshair tool — a fresh install that cannot answer "when was
    // this?" while you point at a candle is the gap this project's own
    // bar types create.
    for layer in [ChartLayer::PointerPrice, ChartLayer::PointerTime] {
        assert_eq!(
            shipped.get(&layer),
            Some(&true),
            "{} opens on, and each axis's menu is where it is switched off",
            layer.id()
        );
    }
    // Every layer this file owns is stated, so no reader has to know which
    // ones fall through to a struct initialiser.
    for layer in ChartLayer::ALL.into_iter().filter(|l| l.persisted()) {
        assert!(
            shipped.contains_key(&layer),
            "{} has no entry in config/chart-layers.toml",
            layer.id()
        );
    }
    // And nothing else: reading drops a layer that is unknown or saved
    // elsewhere without a word.
    let file: toml::Table = toml::from_str(EMBEDDED_DEFAULT).unwrap();
    for id in file["layers"].as_table().unwrap().keys() {
        assert!(
            ChartLayer::from_id(id).is_some_and(ChartLayer::persisted),
            "config/chart-layers.toml names {id}, which it does not save"
        );
    }
    assert!(
        !shipped.contains_key(&ChartLayer::LaneMarks),
        "the preset is the lane marks' only home"
    );
    assert!(
        !shipped.contains_key(&ChartLayer::Bubbles),
        "the aggression bubbles are each asset's own"
    );
}

/// A file silent on a layer gets the shipped answer; an explicit `false`
/// outranks it.
#[test]
fn the_traders_own_choice_outranks_the_shipped_default() {
    let dir = ScratchDir::new("chart-layers-outranks");
    let path = dir.write(
        "chart-layers.toml",
        "version = 1\n[layers]\nheatmap = false\n",
    );
    let loaded = load(&path, &registry());
    assert_eq!(loaded.get(&ChartLayer::Heatmap), Some(&false));
    assert_eq!(
        loaded.get(&ChartLayer::Footprint),
        shipped_default(&registry()).get(&ChartLayer::Footprint),
        "silence is the shipped answer, not the code's"
    );
}

#[test]
fn visibility_round_trips_through_disk() {
    let dir = ScratchDir::new("chart-layers-round-trip");
    let path = dir.join("chart-layers.toml");
    let states = BTreeMap::from([
        (ChartLayer::Crosshair, false),
        (ChartLayer::Grid, false),
        (ChartLayer::Heatmap, true),
        (ChartLayer::Drawings, true),
        (ChartLayer::PointerPrice, true),
        (ChartLayer::PointerTime, false),
    ]);
    save(&path, &states).unwrap();
    let mut expected = shipped_default(&registry());
    expected.extend(states.iter().filter(|(layer, _)| layer.persisted()));
    assert_eq!(load(&path, &registry()), expected);
}

/// A file this build cannot read is kept, never overwritten by the next save.
#[test]
fn a_broken_file_is_kept_and_the_shipped_default_opens() {
    let dir = ScratchDir::new("chart-layers-kept");
    crate::versioned_store::fixture::assert_kept_through_a_save(
        &dir.join("chart-layers.toml"),
        |path| assert_eq!(load(path, &registry()), shipped_default(&registry())),
        |path| save(path, &shipped_default(&registry())).unwrap(),
    );
}
