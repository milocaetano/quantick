//! Named whole looks and tick spheres over the addressed pane's own bubbles:
//! the window resolves the pane, the pane and its order-flow view serve it,
//! and a whole look is dressed in the theme the workspace lends.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::bubble_pane::{BubbleLook, BubblePane, BubbleTheme, SphereRefusal};
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::orderflow::BubblesStateSnapshot;
use crate::tabs::OpenTabs;
use quantick_control::wire::WireU64;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::bubble_preset::{
    ApplyInput, ApplyResult, BUBBLE_PRESET_APPLY, BUBBLE_PRESETS_LIST, BUBBLE_RESET,
    BubbleAssetSnapshot, ListInput, ListResult, ResetInput,
};
use quantick_control_wire::tick_bubbles::{TICK_BUBBLES, TickBubblesInput, TickBubblesResult};
use quantick_orderflow::TickTuning;

const NO_VIEW: &str = "The pane has no order-flow view";

/// The theme the addressed pane's look is dressed in.
pub(crate) type PaneTheme<H> = <<H as AddressedPanePort>::Pane as BubblePane>::Theme;

pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: AddressedPanePort<Pane: BubblePane>
        + OpenTabs<Workspace: BubbleTheme<PaneTheme<H>>>
        + ?Sized,
    A: JournalAccess,
{
    dock_call::<Apply, H, A>(registry)?;
    dock_call::<Presets, H, A>(registry)?;
    dock_call::<Reset, H, A>(registry)
}

/// `orderflow.bubbles.preset.apply`: wear a named whole look.
pub struct Apply;

impl<H> Call<H> for Apply
where
    H: AddressedPanePort<Pane: BubblePane>
        + OpenTabs<Workspace: BubbleTheme<PaneTheme<H>>>
        + ?Sized,
{
    type Input = ApplyInput;
    type Answer = ApplyResult;
    const SPEC: CallSpec = CallSpec::traced(BUBBLE_PRESET_APPLY);

    fn run<A: JournalAccess>(
        input: ApplyInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ApplyResult, ControlError> {
        let theme = host.workspace_reads().bubble_theme();
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        // A whole look brings its spheres by the rule tick.set asks.
        let spheres = pane.tick_sphere_pane().may_choose();
        let owner = pane.bubble_look().ok_or_else(|| crate::invalid(NO_VIEW))?;
        let changed = owner
            .wear_preset(&input.preset, spheres, &theme)
            .map_err(crate::invalid)?;
        Ok(answer(input.tab_id, input.pane_id, changed, owner))
    }
}

/// `orderflow.bubbles.reset`: back to the asset's factory look.
pub struct Reset;

impl<H: AddressedPanePort<Pane: BubblePane> + ?Sized> Call<H> for Reset {
    type Input = ResetInput;
    type Answer = ApplyResult;
    const SPEC: CallSpec = CallSpec::traced(BUBBLE_RESET);

    fn run<A: JournalAccess>(
        input: ResetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ApplyResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let owner = pane.bubble_look().ok_or_else(|| crate::invalid(NO_VIEW))?;
        let changed = owner.restore_factory_look();
        Ok(answer(input.tab_id, input.pane_id, changed, owner))
    }
}

/// `orderflow.bubbles.presets.list`: the looks the pane's asset offers.
pub struct Presets;

impl<H: AddressedPanePort<Pane: BubblePane> + ?Sized> Call<H> for Presets {
    type Input = ListInput;
    type Answer = ListResult;
    const SPEC: CallSpec = CallSpec::traced(BUBBLE_PRESETS_LIST);

    fn run<A: JournalAccess>(
        input: ListInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<ListResult, ControlError> {
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let owner = pane.bubble_look().ok_or_else(|| crate::invalid(NO_VIEW))?;
        owner.presets_page(&input).map_err(crate::invalid)
    }
}

/// What a whole look worn on the pane `(tab_id, pane_id)` answers.
fn applied(
    (tab_id, pane_id): (WireU64, WireU64),
    changed: bool,
    snapshot: BubblesStateSnapshot,
    config: &quantick_orderflow::HeatmapConfig,
) -> ApplyResult {
    ApplyResult {
        tab_id,
        pane_id,
        changed,
        preset: snapshot.preset,
        native_tape_requested: config.live_lane.native_tape,
        native_tape: snapshot.native_tape,
        stable_size: snapshot.stable_size,
        depth_time_averaging: snapshot.depth_time_averaging,
        forward_book_preview: snapshot.forward_book_preview,
        tick_bubbles: snapshot.tick_bubbles,
        asset: snapshot.asset,
    }
}

/// The bubble layer a pane wearing `look` reports.
pub fn snapshot(
    config: &quantick_orderflow::HeatmapConfig,
    floored: rust_decimal::Decimal,
    scale: Option<&quantick_orderflow::DotScale>,
    bursts: &[i64],
    look: &quantick_stores::bubble_look::BubbleLook,
) -> BubblesStateSnapshot {
    let mut snapshot = BubblesStateSnapshot::from_config(
        config,
        floored,
        scale,
        bursts,
        look.asset()
            .map(|binding| BubbleAssetSnapshot::of(binding, look.look_name())),
        look.tick_presets(),
    );
    snapshot.preset = look.look_name().to_owned();
    snapshot
}

/// What a whole look answers: whether it moved, and the look it wears now.
fn answer<T>(
    tab_id: WireU64,
    pane_id: WireU64,
    changed: bool,
    owner: &dyn BubbleLook<T>,
) -> ApplyResult {
    let snapshot = owner.look_snapshot();
    applied((tab_id, pane_id), changed, snapshot, owner.look_config())
}

/// The chart-only selector: the rule reads the pane's facts, and the pane's
/// view wears what it admitted. The policy stays here.
pub fn register_tick<H: AddressedPanePort<Pane: BubblePane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Tick, H, A>(registry)
}

/// `orderflow.bubbles.tick.set`: choose the tick-sphere preset.
pub struct Tick;

impl<H: AddressedPanePort<Pane: BubblePane> + ?Sized> Call<H> for Tick {
    type Input = TickBubblesInput;
    type Answer = TickBubblesResult;
    const SPEC: CallSpec = CallSpec::traced(TICK_BUBBLES);

    fn run<A: JournalAccess>(
        input: TickBubblesInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<TickBubblesResult, ControlError> {
        let tuning = tick_tuning(&input)?;
        let pane = host.addressed_pane(input.tab_id, input.pane_id)?;
        let preset = input.preset.as_deref();
        pane.tick_sphere_pane().admit(preset)?;
        let owner = pane.bubble_look().ok_or_else(|| crate::invalid(NO_VIEW))?;
        let changed = owner.wear_tick(preset, tuning).map_err(crate::invalid)?;
        let worn = owner.look_config().volume_dots.tick_bubbles;
        Ok(TickBubblesResult {
            tab_id: input.tab_id,
            pane_id: input.pane_id,
            changed,
            tick_bubbles: worn.map(Into::into),
        })
    }
}

/// The tuning `input` asks of its preset, validated before any edit: an
/// opacity the panel's slider could set, and none without a preset.
fn tick_tuning(input: &TickBubblesInput) -> Result<TickTuning, ControlError> {
    use quantick_orderflow::config::controls::OPACITY_RANGE;
    let opacity = input
        .opacity
        .as_ref()
        .map(|value| {
            value
                .as_str()
                .parse::<f32>()
                .ok()
                .filter(|opacity| OPACITY_RANGE.contains(opacity))
                .ok_or_else(|| {
                    crate::invalid(format!(
                        "opacity must be a decimal from {} to {}",
                        OPACITY_RANGE.start(),
                        OPACITY_RANGE.end()
                    ))
                })
        })
        .transpose()?;
    let tuning = TickTuning {
        peak_spheres: input.peak_spheres,
        opacity,
    };
    if input.preset.is_none() && tuning != TickTuning::default() {
        return Err(crate::invalid(SphereRefusal::NoNamedPreset.reason()));
    }
    Ok(tuning)
}

use quantick_operability::{Mapping, Source, UiBehaviour};
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "orderflow.bubbles.preset.apply",
        title: "Apply or reapply a named whole bubble look",
        reach: "Bubbles settings, whole-look preset picker",
        keys: &[(
            Source::Authored,
            "whole-look preset selection permits same-name reapplication",
        )],
        mapping: Mapping::Capabilities(&["orderflow.bubbles.preset.apply"]),
    },
    UiBehaviour {
        id: "orderflow.bubbles.reset",
        title: "Reset the bubble look to the asset's factory preset",
        reach: "Bubbles settings, reset bubble visuals",
        keys: &[(
            Source::Authored,
            "the reset button at the foot of the Bubbles settings",
        )],
        mapping: Mapping::Capabilities(&["orderflow.bubbles.reset"]),
    },
];

#[cfg(test)]
#[path = "bubble_preset_tests.rs"]
mod tests;
