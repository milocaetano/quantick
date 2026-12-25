//! `orderflow.heatmap.look.set` through a fake config door: the values kept
//! are `HeatmapConfig`'s sanitised ones, the heatmap snapshot reads them back,
//! and a pane without an order-flow view is refused.

use super::*;
use crate::orderflow::HeatmapStateSnapshot;
use crate::test_support::FakeDoor;
use quantick_control_host::authority::spec_descriptor;
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn call(door: Option<&mut dyn ConfigDoor>, look: Value) -> Result<Value, ControlError> {
    let mut input = json!({"tab_id": "1", "pane_id": "0"});
    input
        .as_object_mut()
        .unwrap()
        .extend(look.as_object().unwrap().clone());
    crate::call::answer(&answer(
        door,
        serde_json::from_value(input).map_err(crate::invalid)?,
    )?)
}

fn read_back(door: &FakeDoor) -> HeatmapStateSnapshot {
    HeatmapStateSnapshot::from_config(&door.config, Decimal::new(5, 0))
}

/// Set, repeat, clamp and leave alone: each answer and the snapshot agree
/// with what `HeatmapConfig::sanitize` keeps.
#[test]
fn the_look_is_set_clamped_read_back_and_refused_without_a_view() {
    let mut door = FakeDoor::default();
    let set = call(Some(&mut door), json!({"opacity": "0.5", "gamma": "1.25"})).unwrap();
    assert_eq!(
        (&set["opacity"], &set["gamma"], &set["changed"]),
        (&json!("0.5"), &json!("1.25"), &json!(true))
    );
    let snapshot = read_back(&door);
    assert_eq!(snapshot.opacity.unwrap().as_str(), "0.5");
    assert_eq!(snapshot.gamma.unwrap().as_str(), "1.25");
    assert_eq!(door.commits, 1);

    let repeat = call(Some(&mut door), json!({"opacity": "0.5", "gamma": "1.25"})).unwrap();
    assert_eq!(repeat["changed"], false);
    assert_eq!(door.commits, 1);

    // Only gamma named: opacity is kept.
    let gamma = call(Some(&mut door), json!({"gamma": "0.8"})).unwrap();
    assert_eq!(
        (&gamma["opacity"], &gamma["gamma"]),
        (&json!("0.5"), &json!("0.8"))
    );

    // Out of range clamps as the config's sanitising does.
    for (look, opacity, gamma) in [
        (json!({"opacity": "7", "gamma": "99"}), 1.0, 5.0),
        (json!({"opacity": "-1", "gamma": "0.001"}), 0.0, 0.1),
        (json!({"gamma": "0"}), 0.0, 1.0),
    ] {
        let mut expected = door.config.clone();
        expected.opacity = opacity;
        expected.gamma = gamma;
        let answer = call(Some(&mut door), look.clone()).unwrap();
        assert_eq!(door.config, expected, "{look}");
        let snapshot = read_back(&door);
        assert_eq!(
            Some(answer["opacity"].clone()),
            snapshot.opacity.map(|d| json!(d.as_str())),
            "{look}"
        );
        assert_eq!(
            Some(answer["gamma"].clone()),
            snapshot.gamma.map(|d| json!(d.as_str())),
            "{look}"
        );
    }
    assert_eq!(door.config.opacity, 0.0);
    assert_eq!(door.config.gamma, 1.0);

    // Nothing named: nothing changes, and the answer reports the look.
    let none = call(Some(&mut door), json!({})).unwrap();
    assert_eq!(
        (&none["opacity"], &none["gamma"], &none["changed"]),
        (&json!("0"), &json!("1"), &json!(false))
    );

    // Malformed input reaches no config; a pane without a view is refused.
    let mut fresh = FakeDoor::default();
    for bad in [
        json!({"gamma": 1.5}),
        json!({"gamma": "1.50"}),
        json!({"tint": "1"}),
    ] {
        assert!(call(Some(&mut fresh), bad).is_err());
    }
    assert_eq!(fresh.commits, 0);
    assert_eq!(fresh.config, HeatmapConfig::default());
    let refused = call(None, json!({"gamma": "1"})).unwrap_err();
    assert_eq!(refused, crate::flow_door::no_view());
    assert!(
        spec_descriptor::<HeatmapLookSetInput, HeatmapLookSetResult>(&HEATMAP_LOOK_SET)
            .preconditions
            .is_empty()
    );
}

/// The colours and the model are set apart, kept when left out, dropped by
/// `config`, and the snapshot reads both back.
#[test]
fn the_colours_and_the_model_are_set_kept_and_dropped() {
    let mut door = FakeDoor::default();
    let opened = read_back(&door);
    assert_eq!(opened.colours.as_deref(), Some("bluish"));
    assert_eq!(opened.colours_choice.as_deref(), Some("config"));
    assert_eq!(opened.model, Some(HeatModelChoice::Detailed));

    let set = call(Some(&mut door), json!({"colours": "classic"})).unwrap();
    assert_eq!(
        (&set["colours"], &set["model"], &set["changed"]),
        (&json!("classic"), &json!("detailed"), &json!(true))
    );
    let set = call(Some(&mut door), json!({"model": "smoothed"})).unwrap();
    assert_eq!(
        (&set["colours"], &set["model"]),
        (&json!("classic"), &json!("smoothed"))
    );
    let kept = read_back(&door);
    assert_eq!(kept.colours_choice.as_deref(), Some("classic"));
    assert_eq!(kept.model, Some(HeatModelChoice::Smoothed));

    let dropped = call(Some(&mut door), json!({"colours": "config"})).unwrap();
    assert_eq!(dropped["colours"], "config");
    assert_eq!(door.config.heat_colours, None);
    let refused = call(Some(&mut door), json!({"colours": "infrared"})).unwrap_err();
    assert!(format!("{refused:?}").contains("bluish"), "{refused:?}");
    // The removed look is refused like any unknown name, with the ones left.
    let removed = format!(
        "{:?}",
        call(Some(&mut door), json!({"colours": "colourful"})).unwrap_err()
    );
    assert!(
        removed.contains("they are bluish, classic, black_and_white, or config"),
        "{removed}"
    );
}

/// A colour picked and the one before picked again leave the config as it was.
#[test]
fn a_colour_picked_and_picked_back_keeps_every_other_value() {
    let mut door = FakeDoor::default();
    call(
        Some(&mut door),
        json!({"colours": "bluish", "opacity": "0.5"}),
    )
    .unwrap();
    let before = door.config.clone();
    call(Some(&mut door), json!({"colours": "black_and_white"})).unwrap();
    assert_ne!(door.config, before);
    call(Some(&mut door), json!({"colours": "bluish"})).unwrap();
    assert_eq!(door.config, before);
}

#[test]
fn the_readback_scope_is_the_heatmap_scope() {
    assert_eq!(
        quantick_control_wire::heatmap_look_set::HEATMAP_SCOPE,
        crate::orderflow::HEATMAP_SCOPE_ID
    );
}
