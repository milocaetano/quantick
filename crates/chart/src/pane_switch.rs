//! Pane switches: the registry of per-pane on/off settings.
//!
//! Contract: each switch is one static [`PaneSwitch`] row of
//! [`PANE_SWITCHES`]: its stable id (the recipe key and the wire's
//! `set_pane_switch` id), its menu label and hint, its default by pane place
//! and its read and write on the pane model ([`PriceView`]). Everything else
//! is generic over the registry: the recipe's capture and apply, the recipe
//! signal, the price-axis menu rows and the menu choice. A new switch is a
//! new row plus the behaviour it gates. Owner: this crate, beside the pane
//! model the switches write.
use std::hash::{Hash, Hasher};

use quantick_chart_interaction::pane_menu::{Entry, pane_switch_entry};
use quantick_workspace::workspace_recipe::{FLOW_PANE, WorkspaceRecipe};

use crate::price_view::PriceView;

/// One per-pane on/off setting.
#[derive(Debug)]
pub struct PaneSwitch {
    /// Stable id: the recipe key and the menu choice's id.
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    /// The value a pane at this place in the recipe opens with and a recipe
    /// leaves out.
    pub default: fn(usize) -> bool,
    pub read: fn(&PriceView) -> bool,
    /// Answers whether the value moved.
    pub write: fn(&mut PriceView, bool) -> bool,
}

/// Whether an expanding price-gutter drag flips the chart: off on the flow
/// pane, so it zooms far out to read resting liquidity; on on every context
/// pane.
pub const FLIP_ON_DRAG: PaneSwitch = PaneSwitch {
    id: "flip_on_drag",
    label: "Flip on drag",
    hint: "Dragging this axis until the bars flatten turns the chart upside down. Off: the drag only squeezes the scale, so you can zoom far out (e.g. to see resting liquidity) without flipping.",
    default: |index| index != FLOW_PANE,
    read: PriceView::flips_on_drag,
    write: PriceView::set_flip_on_drag,
};

/// Every pane switch, in menu order.
pub static PANE_SWITCHES: &[PaneSwitch] = &[FLIP_ON_DRAG];

/// Keep `view`'s switches on the recipe's pane at `index`.
pub fn capture(
    recipe: &mut WorkspaceRecipe,
    index: usize,
    view: &PriceView,
    switches: &[PaneSwitch],
) {
    for switch in switches {
        let on = (switch.read)(view);
        recipe.set_switch(index, switch.id, (switch.default)(index), on);
    }
}

/// Whether `on` is switch `id`'s default for the pane at `index`; a recipe
/// read drops those entries so its sparse map holds non-defaults only.
#[must_use]
pub fn holds_default(id: &str, index: usize, on: bool, switches: &[PaneSwitch]) -> bool {
    switches
        .iter()
        .any(|switch| switch.id == id && (switch.default)(index) == on)
}

/// Put the recipe's switches for the pane at `index` on `view`.
pub fn apply(
    recipe: &WorkspaceRecipe,
    index: usize,
    view: &mut PriceView,
    switches: &[PaneSwitch],
) {
    for switch in switches {
        let on = recipe.switch(index, switch.id, (switch.default)(index));
        (switch.write)(view, on);
    }
}

/// Feed `view`'s switches, in registry order, to a cheap signal.
pub fn hash_into(view: &PriceView, switches: &[PaneSwitch], state: &mut impl Hasher) {
    for switch in switches {
        (switch.read)(view).hash(state);
    }
}

/// One menu row per switch, in registry order.
pub fn entries(view: &PriceView, switches: &[PaneSwitch]) -> Vec<Entry> {
    let row = |switch: &PaneSwitch| {
        pane_switch_entry(switch.id, switch.label, switch.hint, (switch.read)(view))
    };
    switches.iter().map(row).collect()
}

/// Set switch `id` on `view`: whether it moved, or `None` when no switch
/// registers `id`, and nothing changed.
pub fn set(view: &mut PriceView, id: &str, on: bool, switches: &[PaneSwitch]) -> Option<bool> {
    let switch = switches.iter().find(|switch| switch.id == id)?;
    Some((switch.write)(view, on))
}

#[cfg(test)]
#[path = "pane_switch_tests.rs"]
mod tests;
