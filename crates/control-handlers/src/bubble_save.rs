//! "Save changes for this asset" over the addressed pane's bubble look: the
//! window resolves the pane, the look's asset binding answers the switch.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::bubble_pane::BubblePane;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::bubble_save::{SAVE_CHANGES, SaveChangesInput, SaveChangesResult};

pub fn register<H: AddressedPanePort<Pane: BubblePane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<SaveChanges, H, A>(registry)
}

/// `orderflow.bubbles.save_changes.set`: the call, run on the addressed pane.
pub struct SaveChanges;

impl<H: AddressedPanePort<Pane: BubblePane> + ?Sized> Call<H> for SaveChanges {
    type Input = SaveChangesInput;
    type Answer = SaveChangesResult;
    const SPEC: CallSpec = CallSpec::traced(SAVE_CHANGES);

    fn run<A: JournalAccess>(
        input: SaveChangesInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<SaveChangesResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let view = pane
            .asset_save()
            .ok_or_else(|| crate::invalid("the requested pane has no order-flow view"))?;
        let unbound = || {
            crate::invalid("the requested pane's bubbles belong to no asset; address the flow pane")
        };
        let asset = view.asset_key().ok_or_else(unbound)?.to_owned();
        let switch = view
            .switch_asset_save(input.save_changes)
            .ok_or_else(unbound)?;
        Ok(input.result(asset, switch))
    }
}

use quantick_operability::{Mapping, Source, UiBehaviour};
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
