//! Decimal transport for native settings; domain values remain floating point.
use quantick_control::wire::CanonicalDecimal;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};

fn canonical(
    value: impl ToString,
) -> Result<CanonicalDecimal, quantick_control::wire::WireValueError> {
    let text = value.to_string();
    CanonicalDecimal::new(if text == "-0" { "0".into() } else { text })
}

pub mod float {
    use super::*;
    pub fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        canonical(value)
            .map_err(ser::Error::custom)?
            .serialize(serializer)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        let decimal = CanonicalDecimal::deserialize(deserializer)?;
        let value = decimal.as_str().parse::<f64>().map_err(de::Error::custom)?;
        if !value.is_finite() {
            return Err(de::Error::custom("native float must be finite"));
        }
        Ok(value)
    }
}

pub mod width {
    use super::*;
    pub fn serialize<S: Serializer>(value: &Option<f32>, serializer: S) -> Result<S::Ok, S::Error> {
        value
            .map(canonical)
            .transpose()
            .map_err(ser::Error::custom)?
            .serialize(serializer)
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<f32>, D::Error> {
        Option::<CanonicalDecimal>::deserialize(deserializer)?
            .map(|decimal| {
                let value = decimal.as_str().parse::<f32>().map_err(de::Error::custom)?;
                if !value.is_finite() {
                    return Err(de::Error::custom("plot width must be finite"));
                }
                Ok(value)
            })
            .transpose()
    }
}

#[cfg(test)]
#[path = "decimal_tests.rs"]
mod decimal_tests;
