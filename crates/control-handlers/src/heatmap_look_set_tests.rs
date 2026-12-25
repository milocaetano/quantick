//! `orderflow.heatmap.look.set` through a fake config door: the values kept
//! are `HeatmapConfig`'s sanitised ones, the heatmap snapshot reads them back,
//! and a pane without an order-flow view is refused.

use super::*;
use crate::orderflow::HeatmapStateSnapshot;
use crate::test_support::{FakeDoor, FlowPane};
use quantick_control_host::authority::spec_descriptor;
use quantick_orderflow::HeatmapConfig;
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn call(pane: &mut FlowPane, look: Value) -> Result<Value, ControlError> {
    let mut input = json!({"tab_id": "1", "pane_id": "0"});
    input
        .as_object_mut()
        .unwrap()
        .extend(look.as_object().unwrap().clone());
    crate::call::answer(&answer(
        pane,
        serde_json::from_value(input).map_err(crate::invalid)?,
    )?)
}

fn read_back(pane: &mut FlowPane) -> HeatmapStateSnapshot {
    HeatmapStateSnapshot::from_config(&pane.door_mut().config, Decimal::new(5, 0))
}

/// Set, repeat, clamp and leave alone: each answer and the snapshot agree
/// with what `HeatmapConfig::sanitize` keeps.
#[test]
fn the_look_is_set_clamped_read_back_and_refused_without_a_view() {
    let mut pane = FlowPane::with(FakeDoor::default());
    let set = call(&mut pane, json!({"opacity": "0.5", "gamma": "1.25"})).unwrap();
    assert_eq!(
        (&set["opacity"], &set["gamma"], &set["changed"]),
        (&json!("0.5"), &json!("1.25"), &json!(true))
    );
    let snapshot = read_back(&mut pane);
    assert_eq!(snapshot.opacity.unwrap().as_str(), "0.5");
    assert_eq!(snapshot.gamma.unwrap().as_str(), "1.25");
    assert_eq!(pane.door_mut().commits, 1);

    let repeat = call(&mut pane, json!({"opacity": "0.5", "gamma": "1.25"})).unwrap();
    assert_eq!(repeat["changed"], false);
    assert_eq!(pane.door_mut().commits, 1);

    // Only gamma named: opacity is kept.
    let gamma = call(&mut pane, json!({"gamma": "0.8"})).unwrap();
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
        let mut expected = pane.door_mut().config.clone();
        expected.opacity = opacity;
        expected.gamma = gamma;
        let answer = call(&mut pane, look.clone()).unwrap();
        assert_eq!(pane.door_mut().config, expected, "{look}");
        let snapshot = read_back(&mut pane);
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
    assert_eq!(pane.door_mut().config.opacity, 0.0);
    assert_eq!(pane.door_mut().config.gamma, 1.0);

    // Nothing named: nothing changes, and the answer reports the look.
    let none = call(&mut pane, json!({})).unwrap();
    assert_eq!(
        (&none["opacity"], &none["gamma"], &none["changed"]),
        (&json!("0"), &json!("1"), &json!(false))
    );

    // Malformed input reaches no config; a pane without a view is refused.
    let mut fresh = FlowPane::with(FakeDoor::default());
    for bad in [
        json!({"gamma": 1.5}),
        json!({"gamma": "1.50"}),
        json!({"tint": "1"}),
    ] {
        assert!(call(&mut fresh, bad).is_err());
    }
    assert_eq!(fresh.door_mut().commits, 0);
    assert_eq!(fresh.door_mut().config, HeatmapConfig::default());
    let refused = call(&mut FlowPane::default(), json!({"gamma": "1"})).unwrap_err();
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
    let mut pane = FlowPane::with(FakeDoor::default());
    let opened = read_back(&mut pane);
    assert_eq!(opened.colours.as_deref(), Some("bluish"));
    assert_eq!(opened.colours_choice.as_deref(), Some("config"));
    assert_eq!(opened.model, Some(HeatModelChoice::Detailed));

    let set = call(&mut pane, json!({"colours": "classic"})).unwrap();
    assert_eq!(
        (&set["colours"], &set["model"], &set["changed"]),
        (&json!("classic"), &json!("detailed"), &json!(true))
    );
    let set = call(&mut pane, json!({"model": "smoothed"})).unwrap();
    assert_eq!(
        (&set["colours"], &set["model"]),
        (&json!("classic"), &json!("smoothed"))
    );
    let kept = read_back(&mut pane);
    assert_eq!(kept.colours_choice.as_deref(), Some("classic"));
    assert_eq!(kept.model, Some(HeatModelChoice::Smoothed));

    let dropped = call(&mut pane, json!({"colours": "config"})).unwrap();
    assert_eq!(dropped["colours"], "config");
    assert_eq!(pane.door_mut().config.heat_colours, None);
    let refused = call(&mut pane, json!({"colours": "infrared"})).unwrap_err();
    assert!(format!("{refused:?}").contains("bluish"), "{refused:?}");
    // The removed look is refused like any unknown name, with the ones left.
    let removed = format!(
        "{:?}",
        call(&mut pane, json!({"colours": "colourful"})).unwrap_err()
    );
    assert!(
        removed.contains("they are bluish, classic, black_and_white, or config"),
        "{removed}"
    );
}

/// A colour picked and the one before picked again leave the config as it was.
#[test]
fn a_colour_picked_and_picked_back_keeps_every_other_value() {
    let mut pane = FlowPane::with(FakeDoor::default());
    call(&mut pane, json!({"colours": "bluish", "opacity": "0.5"})).unwrap();
    let before = pane.door_mut().config.clone();
    call(&mut pane, json!({"colours": "black_and_white"})).unwrap();
    assert_ne!(pane.door_mut().config, before);
    call(&mut pane, json!({"colours": "bluish"})).unwrap();
    assert_eq!(pane.door_mut().config, before);
}

#[test]
fn the_readback_scope_is_the_heatmap_scope() {
    assert_eq!(
        quantick_control_wire::heatmap_look_set::HEATMAP_SCOPE,
        crate::orderflow::HEATMAP_SCOPE_ID
    );
}
