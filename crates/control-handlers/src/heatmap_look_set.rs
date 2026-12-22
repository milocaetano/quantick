//! The depth heatmap's look through the pane's order-flow config door: the
//! values go through `HeatmapConfig`'s own sanitising clamps, so the call adds
//! no range of its own, and the answer reports what was kept.
use crate::JournalAccess;
use crate::addressed_pane::AddressedPanePort;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::flow_door::{self, FlowConfigPane};
use quantick_control::wire::CanonicalDecimal;
use quantick_control::wire::canonical_f32;
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::heatmap_look_set::{
    HEATMAP_LOOK_SET, HeatColoursChoice, HeatModelChoice, HeatmapLookSetInput, HeatmapLookSetResult,
};
use quantick_control_wire::tape_view::SETTING_DECIMAL_PLACES;
use quantick_orderflow::{HeatColours, HeatModel, HeatmapConfig};

pub fn register<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<HeatmapLookSet, H, A>(registry)
}

/// `orderflow.heatmap.look.set`: the call, run on the addressed pane.
pub struct HeatmapLookSet;

impl<H: AddressedPanePort<Pane: FlowConfigPane> + ?Sized> Call<H> for HeatmapLookSet {
    type Input = HeatmapLookSetInput;
    type Answer = HeatmapLookSetResult;
    const SPEC: CallSpec = CallSpec::traced(HEATMAP_LOOK_SET);

    fn run<A: JournalAccess>(
        input: HeatmapLookSetInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<HeatmapLookSetResult, ControlError> {
        answer(host.addressed_pane(input.tab_id, input.pane_id)?, input)
    }
}

fn answer<P: FlowConfigPane + ?Sized>(
    pane: &mut P,
    input: HeatmapLookSetInput,
) -> Result<HeatmapLookSetResult, ControlError> {
    let opacity = input.opacity.as_ref().map(number).transpose()?;
    let gamma = input.gamma.as_ref().map(number).transpose()?;
    let mut kept = HeatmapConfig::default();
    let changed = flow_door::edit(pane, |config| {
        if let Some(opacity) = opacity {
            config.opacity = opacity;
        }
        if let Some(gamma) = gamma {
            config.gamma = gamma;
        }
        if let Some(colours) = input.colours {
            config.heat_colours = chosen(colours);
        }
        if let Some(model) = input.model {
            config.set_heat_model(match model {
                HeatModelChoice::Detailed => HeatModel::Detailed,
                HeatModelChoice::Smoothed => HeatModel::Smoothed,
            });
        }
        config.sanitize();
        kept.clone_from(config);
    })?;
    Ok(HeatmapLookSetResult {
        tab_id: input.tab_id,
        pane_id: input.pane_id,
        opacity: decimal(kept.opacity)?,
        gamma: decimal(kept.gamma)?,
        colours: colours_choice(kept.heat_colours),
        model: model_choice(&kept),
        changed,
    })
}

const fn chosen(colours: HeatColoursChoice) -> Option<HeatColours> {
    match colours {
        HeatColoursChoice::Bluish => Some(HeatColours::Bluish),
        HeatColoursChoice::Colourful => Some(HeatColours::Colourful),
        HeatColoursChoice::Config => None,
    }
}

pub(crate) const fn colours_choice(colours: Option<HeatColours>) -> HeatColoursChoice {
    match colours {
        Some(HeatColours::Bluish) => HeatColoursChoice::Bluish,
        Some(HeatColours::Colourful) => HeatColoursChoice::Colourful,
        None => HeatColoursChoice::Config,
    }
}

pub(crate) fn model_choice(config: &HeatmapConfig) -> HeatModelChoice {
    match config.heat_model() {
        HeatModel::Detailed => HeatModelChoice::Detailed,
        HeatModel::Smoothed => HeatModelChoice::Smoothed,
    }
}

fn number(value: &CanonicalDecimal) -> Result<f32, ControlError> {
    value.as_str().parse::<f32>().map_err(crate::invalid)
}

fn decimal(value: f32) -> Result<CanonicalDecimal, ControlError> {
    canonical_f32(value, SETTING_DECIMAL_PLACES)
        .ok_or_else(|| crate::invalid("a heatmap look value is not finite"))
}

#[cfg(test)]
#[path = "heatmap_look_set_tests.rs"]
mod heatmap_look_set_tests;
