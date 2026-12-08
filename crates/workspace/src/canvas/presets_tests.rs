//! The preset registry is data: unique names, each reachable, the flow pane
//! last, and never more panes than the canvas allows.
use super::presets::{LAYOUT_PRESETS, MAX_CANVAS_PANES, PaneKind, preset};

/// The registry is the vocabulary. Every id is a name a config file, the
/// `QUANTICK_LAYOUT` hook and a saved workspace may all use, so two
/// presets answering to one name would make a saved layout ambiguous.
#[test]
fn every_preset_id_is_unique() {
    for (index, preset) in LAYOUT_PRESETS.iter().enumerate() {
        for other in LAYOUT_PRESETS.iter().skip(index + 1) {
            assert_ne!(preset.id, other.id, "two presets answer to {}", preset.id);
        }
    }
}

#[test]
fn every_preset_is_reachable_by_its_id() {
    for entry in LAYOUT_PRESETS {
        assert_eq!(preset(entry.id), Some(entry));
    }
    assert_eq!(preset("no such layout"), None);
    assert_eq!(preset("  flow  "), preset("flow"), "ids are read trimmed");
}

/// The rule that keeps the heatmap the protagonist, held as data rather
/// than as a check inside the layout engine: a preset that draws the flow
/// pane draws it **last**, so context charts default to its left.
#[test]
fn the_flow_pane_is_always_the_rightmost_pane_a_preset_holds() {
    for entry in LAYOUT_PRESETS {
        let flow_at = entry.kinds.iter().position(|kind| *kind == PaneKind::Flow);
        if let Some(index) = flow_at {
            assert_eq!(
                index,
                entry.kinds.len() - 1,
                "preset {} puts a context pane right of the flow pane",
                entry.id
            );
        }
        assert_eq!(
            entry.kinds.iter().filter(|k| **k == PaneKind::Flow).count(),
            flow_at.map_or(0, |_| 1),
            "preset {} holds more than one flow pane",
            entry.id
        );
    }
}

#[test]
fn no_preset_asks_for_more_panes_than_the_canvas_allows() {
    for entry in LAYOUT_PRESETS {
        assert!(!entry.kinds.is_empty(), "preset {} draws nothing", entry.id);
        assert!(
            entry.kinds.len() <= MAX_CANVAS_PANES,
            "preset {} wants {} panes",
            entry.id,
            entry.kinds.len()
        );
    }
}
