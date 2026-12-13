use super::*;
use crate::indicator::Indicator;
use crate::input::{InputValue, SourceId};

#[test]
fn ema_overlay_follows_the_source_scale() {
    assert!(Ema::new(9, SourceId::Close).descriptor().overlay);
    assert!(Ema::new(9, SourceId::Hl2).descriptor().overlay);
    assert!(
        !Ema::new(9, SourceId::Delta).descriptor().overlay,
        "an EMA of delta lives on the flow scale, not the price scale"
    );
    assert!(!Ema::new(9, SourceId::Cvd).descriptor().overlay);
}

#[test]
fn ema_title_names_non_default_sources() {
    assert_eq!(Ema::new(9, SourceId::Close).descriptor().title, "EMA(9)");
    assert_eq!(
        Ema::new(21, SourceId::Delta).descriptor().title,
        "EMA(21, delta)"
    );
}

#[test]
fn the_catalog_ships_the_shipped_natives() {
    let ids: Vec<&str> = NATIVES
        .iter()
        .map(|native| native.id)
        .filter(|id| !id.starts_with("native.fake"))
        .collect();
    assert_eq!(
        ids,
        ["native.ema", "native.cvd", "native.volume"],
        "the ids are serialised into a trader's workspace; changing one              orphans every saved indicator that names it"
    );
}

/// The menu a trader reads, pinned.
///
/// These strings moved here from the toolbar when the menu became a loop
/// over this catalog. A loop is exactly the kind of change that quietly
/// rewords an entry — composing `"Add " + title` would have turned "Add
/// CVD pane" into "Add CVD" — so the labels are asserted whole, in menu
/// order, where they are now owned.
#[test]
fn the_menu_reads_exactly_as_it_did() {
    let labels: Vec<&str> = NATIVES
        .iter()
        .filter(|entry| !entry.id.starts_with("native.fake"))
        .map(|entry| entry.menu_label)
        .collect();
    assert_eq!(
        labels,
        ["Add EMA(9) on close", "Add CVD pane", "Add Volume"]
    );
}

#[test]
fn every_entry_builds_and_is_uniquely_addressable() {
    for entry in NATIVES {
        assert!(
            !entry.menu_label.is_empty(),
            "{} has no menu label",
            entry.id
        );
        assert_eq!(
            native(entry.id).map(|found| found.id),
            Some(entry.id),
            "{} is in the catalog but not findable by its own id",
            entry.id
        );
        // Building is the whole contract the app depends on; a native
        // that panics here would take the toolbar down with it.
        assert!(!entry.build().descriptor().title.is_empty());
    }
}

#[test]
fn an_unknown_id_is_none_rather_than_a_substitute() {
    assert!(native("native.nonesuch").is_none());
    assert!(native("").is_none());
    assert!(
        native("NATIVE.EMA").is_none(),
        "ids are matched exactly; a near miss is a different indicator"
    );
}

#[test]
fn default_inputs_come_from_the_constructor() {
    let ema = native("native.ema").expect("the EMA is in the catalog");
    let inputs = ema.default_inputs();
    assert_eq!(inputs.len(), 2);
    assert_eq!(inputs[0].name(), "len");
    assert!(
        native("native.cvd")
            .expect("the CVD is in the catalog")
            .default_inputs()
            .is_empty()
    );
}

#[test]
fn build_with_binds_saved_values_and_falls_back_to_defaults() {
    let ema = native("native.ema").expect("the EMA is in the catalog");
    assert_eq!(ema.build().descriptor().title, "EMA(9)");
    assert_eq!(
        ema.build_with(&[InputValue::Int(21), InputValue::Source(SourceId::Delta)])
            .descriptor()
            .title,
        "EMA(21, delta)"
    );
    // A native that declares no inputs has no `rebind`, and must still
    // come back as itself rather than as nothing.
    let cvd = native("native.cvd").expect("the CVD is in the catalog");
    assert_eq!(cvd.build_with(&[]).descriptor().title, "CVD");
}

#[test]
fn descriptors_declare_their_settings() {
    let ema = Ema::default();
    assert_eq!(ema.descriptor().inputs.len(), 2);
    assert_eq!(ema.descriptor().inputs[0].name(), "len");
    assert!(Cvd::new().descriptor().inputs.is_empty());
}
