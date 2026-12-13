//! Configuration-owned footprint ramp. Rendering performs indexed lookups only.
use crate::{ColorValue, PremultipliedRgba, ThemeError};
use serde::{Deserialize, Serialize};

pub const HEAT_STEP_COUNT: usize = 6;

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HeatOverride {
    pub buy: Option<[ColorValue; HEAT_STEP_COUNT]>,
    pub sell: Option<[ColorValue; HEAT_STEP_COUNT]>,
    pub ink: Option<[ColorValue; HEAT_STEP_COUNT]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeatRamp {
    pub buy: [PremultipliedRgba; HEAT_STEP_COUNT],
    pub sell: [PremultipliedRgba; HEAT_STEP_COUNT],
    pub ink: [PremultipliedRgba; HEAT_STEP_COUNT],
}

impl HeatOverride {
    pub(crate) fn resolve(&self, fallback: Option<&HeatRamp>) -> Result<HeatRamp, ThemeError> {
        fn ramp(
            name: &str,
            values: Option<&[ColorValue; HEAT_STEP_COUNT]>,
            fallback: Option<[PremultipliedRgba; HEAT_STEP_COUNT]>,
        ) -> Result<[PremultipliedRgba; HEAT_STEP_COUNT], ThemeError> {
            let field = format!("footprint_heat.{name}");
            let Some(values) = values else {
                return fallback
                    .ok_or_else(|| ThemeError::new(field, "required in a complete theme"));
            };
            let mut resolved = [PremultipliedRgba::from_premultiplied([0; 4]); HEAT_STEP_COUNT];
            for (index, value) in values.iter().enumerate() {
                resolved[index] = value.resolve(&format!("{field}[{index}]"))?;
            }
            Ok(resolved)
        }
        Ok(HeatRamp {
            buy: ramp("buy", self.buy.as_ref(), fallback.map(|ramp| ramp.buy))?,
            sell: ramp("sell", self.sell.as_ref(), fallback.map(|ramp| ramp.sell))?,
            ink: ramp("ink", self.ink.as_ref(), fallback.map(|ramp| ramp.ink))?,
        })
    }
}

#[cfg(test)]
#[path = "heat_tests.rs"]
mod heat_tests;
