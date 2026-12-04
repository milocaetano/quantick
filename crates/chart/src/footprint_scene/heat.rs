//! Scene inks for the configuration-owned footprint heat ramp.
pub(super) use crate::footprint_projection::heat::{HeatScale, heat_scale, heat_step};
use quantick_appearance::heat::HeatRamp;
use quantick_appearance::scene::Ink;
use quantick_engine::Side;

pub(super) const HEAT_INK_FLIP_STEP: usize = 4;

pub(super) fn heat_fill(ramp: &HeatRamp, side: Side, step: usize) -> Ink {
    Ink::Rgba(
        (match side {
            Side::Buy => ramp.buy,
            Side::Sell => ramp.sell,
        })[step.min(5)],
    )
}
pub(super) fn heat_ink(ramp: &HeatRamp, step: usize) -> Ink {
    Ink::Rgba(ramp.ink[step.min(5)])
}
