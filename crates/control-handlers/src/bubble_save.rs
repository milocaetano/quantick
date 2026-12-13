//! "Save changes for this asset" over the addressed pane's bubble look: the
//! window resolves the pane, the look's asset binding answers the switch.
use crate::addressed_pane::AddressedPanePort;
use crate::bubble_pane::BubblePane;
use crate::call::{answer, parse};
use crate::wire::bubble_save::{SAVE_CHANGES, SaveChangesInput, SaveChangesResult};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

pub fn register<H: AddressedPanePort<Pane: BubblePane> + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register(
        spec_descriptor::<SaveChangesInput, SaveChangesResult>(&SAVE_CHANGES),
        set,
    )
}

fn set<H: AddressedPanePort<Pane: BubblePane> + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: SaveChangesInput = parse(value)?;
    let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
    let view = pane
        .asset_save()
        .ok_or_else(|| crate::invalid("the requested pane has no order-flow view"))?;
    let unbound =
        || crate::invalid("the requested pane's bubbles belong to no asset; address the flow pane");
    let asset = view.asset_key().ok_or_else(unbound)?.to_owned();
    let switch = view
        .switch_asset_save(input.save_changes)
        .ok_or_else(unbound)?;
    answer(&input.result(asset, switch))
}

use quantick_operability::{Mapping, Source, UiBehaviour};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "orderflow.bubbles.save_changes.set",
    title: "Choose whether bubble changes are saved for the asset on screen",
    reach: "Bubbles settings, Save changes for this asset",
    keys: &[(
        Source::Authored,
        "the per-asset save switch is a checkbox under the bubble preset picker",
    )],
    mapping: Mapping::Capabilities(&["orderflow.bubbles.save_changes.set"]),
}];

#[cfg(test)]
#[path = "bubble_save_tests.rs"]
mod tests;
