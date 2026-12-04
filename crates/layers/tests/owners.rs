use quantick_layers::{
    ChartLayer as L, LayerActions, LayerEffect, LayerFacts, LayerSource, LayerState, LayerWrites,
    OrderflowSwitch, VisibilityWrite,
};
use std::collections::BTreeMap;

#[derive(Debug, PartialEq)]
enum Landed {
    Tape(bool),
    Effect(LayerSource, bool, VisibilityWrite),
}

/// A pane whose feature owners record what lands on them.
#[derive(Default)]
struct FakePane {
    layers: LayerState,
    facts: LayerFacts,
    landed: Vec<Landed>,
}

impl LayerWrites for FakePane {
    fn layers_mut(&mut self) -> &mut LayerState {
        &mut self.layers
    }
    fn facts(&self) -> LayerFacts {
        self.facts
    }
    fn apply(&mut self, effect: LayerEffect, actions: &mut LayerActions) {
        assert_ne!(
            effect.source,
            LayerSource::Local,
            "local switches stay in LayerState"
        );
        if effect.source == LayerSource::Grid {
            actions.grid = Some(effect.visible);
        }
        (self.landed).push(Landed::Effect(effect.source, effect.visible, effect.write));
    }
    fn restore_tape(&mut self, on: bool) {
        self.landed.push(Landed::Tape(on));
    }
}

fn flow_pane() -> FakePane {
    FakePane {
        facts: LayerFacts {
            flow_pane: true,
            ..LayerFacts::default()
        },
        ..FakePane::default()
    }
}

fn saved(states: &[(L, bool)]) -> BTreeMap<L, bool> {
    states.iter().copied().collect()
}

#[test]
fn a_switch_stays_here_when_local_and_reaches_its_owner_when_delegated() {
    let mut pane = FakePane::default();
    let mut actions = LayerActions::default();
    pane.set_visible(L::Crosshair, false, &mut actions);
    assert!(
        !pane.layers.requested(L::Crosshair),
        "a local switch is kept here"
    );
    assert!(pane.landed.is_empty(), "no owner hears of a local switch");
    pane.set_visible(L::Grid, false, &mut actions);
    assert_eq!(
        pane.landed,
        [Landed::Effect(
            LayerSource::Grid,
            false,
            VisibilityWrite::Change
        )]
    );
    assert_eq!(
        actions.grid,
        Some(false),
        "the owner's window ask reaches the caller"
    );
}

#[test]
fn a_saved_set_restores_the_tape_lane_first_then_only_what_the_pane_draws() {
    let states = saved(&[
        (L::Heatmap, false),
        (L::Drawings, false),
        (L::Crosshair, false),
        (L::TapeChart, false),
    ]);
    let mut candles = FakePane::default();
    candles.apply_states(&states);
    assert_eq!(
        candles.landed[0],
        Landed::Tape(false),
        "the tape lane goes first"
    );
    assert_eq!(
        candles.landed[1..],
        [Landed::Effect(
            LayerSource::Drawings,
            false,
            VisibilityWrite::Change
        )],
        "a candle pane skips the flow pane's layers"
    );
    assert!(!candles.layers.requested(L::Crosshair));

    let mut flow = flow_pane();
    flow.apply_states(&states);
    let heatmap = LayerSource::Orderflow(OrderflowSwitch::Depth);
    assert!(
        flow.landed
            .contains(&Landed::Effect(heatmap, false, VisibilityWrite::Change))
    );
    assert_eq!(
        flow.landed.len(),
        4,
        "tape lane, tape chart, heatmap, drawings"
    );
}

#[test]
fn a_new_pane_inherits_persisted_layers_as_an_opening_baseline() {
    let states = saved(&[
        (L::Drawings, false),
        (L::Bubbles, false),
        (L::TimeGrid, false),
        (L::Crosshair, false),
    ]);
    let mut pane = flow_pane();
    pane.inherit_states(&states);
    assert_eq!(
        pane.landed,
        [Landed::Effect(
            LayerSource::Drawings,
            false,
            VisibilityWrite::Opening
        )],
        "preset and chart-style layers are not the pane's to inherit"
    );
    assert!(!pane.layers.requested(L::Crosshair));
}

#[test]
fn saved_states_cover_persisted_layers_with_the_window_grid() {
    let mut layers = LayerState::default();
    layers.set(L::Crosshair, false).unwrap();
    let states = layers.states(false, |_| true);
    assert_eq!(
        states.get(&L::Grid),
        Some(&false),
        "the window's grid, not the pane's"
    );
    assert_eq!(
        states.get(&L::Drawings),
        Some(&true),
        "a delegated switch from its owner"
    );
    assert_eq!(
        states.get(&L::Crosshair),
        Some(&false),
        "a local switch from here"
    );
    assert_eq!(
        states.get(&L::Bubbles),
        None,
        "a preset layer is not saved here"
    );
    assert_eq!(
        states.get(&L::TimeGrid),
        None,
        "the chart style saves the time grid"
    );
}

#[test]
fn a_switch_reads_local_layers_here_and_asks_the_owner_for_the_rest() {
    let layers = LayerState::default();
    let never = |source| panic!("{source:?} is local");
    assert!(layers.switched_on(L::Crosshair, never));
    assert!(!layers.switched_on(L::Drawings, |source| source != LayerSource::Drawings));
}

#[test]
fn projection_is_demanded_by_local_and_order_flow_switches() {
    let mut layers = LayerState::default();
    let only_flow = |on: bool| move |switch| on && switch == OrderflowSwitch::Marks;
    assert!(
        !layers.projection_demand(only_flow(false)),
        "nobody is asking"
    );
    assert!(layers.projection_demand(only_flow(true)), "lane marks ask");
    layers.set(L::LiveStrip, true).unwrap();
    assert!(
        layers.projection_demand(only_flow(false)),
        "the live strip asks"
    );
}
