//! One pane's layer switches landed on the feature owners they delegate to.
//!
//! Contract: the host implements [`LayerWrites`] once per pane, lending its
//! [`LayerState`] and landing each delegated [`LayerEffect`] on the owner its
//! source names. Which switch reaches an owner, in what order a saved set is
//! restored, and what a new pane inherits are decided here; the host owns
//! the feature owners and every effect on them.
use crate::{ChartLayer, LayerActions, LayerEffect, LayerFacts, LayerState};
use std::collections::BTreeMap;

/// The host side of one pane's layer switches; the decisions over it are the
/// free functions below, so no host can override them.
pub trait LayerWrites {
    fn layers_mut(&mut self) -> &mut LayerState;
    /// The pane's facts, without feed capabilities.
    fn facts(&self) -> LayerFacts;
    /// Land one delegated transition on its owner; a window-wide change is
    /// asked for through `actions`. Never handed a local source.
    fn apply(&mut self, effect: LayerEffect, actions: &mut LayerActions);
    /// Restore the tape lane's own enabled switch from a saved set.
    fn restore_tape(&mut self, on: bool);
}

/// Common operation for menus, toolbar commands and admitted control calls.
pub fn set_visible(
    owner: &mut impl LayerWrites,
    layer: ChartLayer,
    visible: bool,
    actions: &mut LayerActions,
) {
    if let Ok(Some(effect)) = owner.layers_mut().set(layer, visible) {
        owner.apply(effect, actions);
    }
}

/// Apply a saved set: the tape lane first, then every layer this pane
/// can restore, as ordinary changes; window-wide asks are discarded.
pub fn apply_states(owner: &mut impl LayerWrites, states: &BTreeMap<ChartLayer, bool>) {
    let facts = owner.facts();
    let mut discarded = LayerActions::default();
    if let Some(&on) = states.get(&ChartLayer::TapeChart) {
        owner.restore_tape(on);
    }
    for (&layer, &visible) in states {
        if LayerState::restorable(layer, facts) {
            set_visible(owner, layer, visible, &mut discarded);
        }
    }
}

/// Open a new pane on another pane's set, as an opening baseline rather
/// than undoable changes; window-wide asks are discarded.
pub fn inherit_states(owner: &mut impl LayerWrites, states: &BTreeMap<ChartLayer, bool>) {
    let facts = owner.facts();
    let mut discarded = LayerActions::default();
    for (&layer, &visible) in states {
        if let Ok(Some(effect)) = owner.layers_mut().initialize(layer, visible, facts) {
            owner.apply(effect, &mut discarded);
        }
    }
}
