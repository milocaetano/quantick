//! Versioned transport-neutral wire scalars, revisions, and availability DTOs.

use std::{fmt, str::FromStr};

use rust_decimal::Decimal;
use rust_decimal::prelude::FromPrimitive as _;
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize, de};

use crate::id::{ModuleId, static_id};

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("{0}")]
pub struct WireValueError(&'static str);

/// One run of opaque bytes on the wire: standard base64 with padding.
///
/// Resources are the only place the control plane carries bytes rather than
/// values — a chunk of a retained evidence bundle today — and they need one
/// spelling, declared here beside the rest of the transport vocabulary rather
/// than invented by whichever module happens to page bytes first. Padded
/// standard alphabet, because a chunk is decoded by an ordinary reader in
/// whatever language the client is written in; the unpadded URL-safe alphabet
/// stays where it belongs, on the runtime identifiers that travel in
/// identifiers and file names.
///
/// The digest of a chunk is taken over the *raw* bytes, never over this text
/// (contract section 3), so re-encoding can never change what a manifest
/// attests.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct Base64Bytes(
    #[schemars(
        regex(pattern = r"^[A-Za-z0-9+/]*={0,2}$"),
        extend("contentEncoding" = "base64")
    )]
    String,
);

impl Base64Bytes {
    pub fn from_bytes(bytes: &[u8]) -> Self {
        use base64::Engine as _;
        Self(base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub fn new(encoded: impl Into<String>) -> Result<Self, WireValueError> {
        use base64::Engine as _;
        let encoded = encoded.into();
        base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| WireValueError("invalid base64 resource chunk"))?;
        Ok(Self(encoded))
    }

    pub fn decode(&self) -> Result<Vec<u8>, WireValueError> {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD
            .decode(self.0.as_bytes())
            .map_err(|_| WireValueError("invalid base64 resource chunk"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for Base64Bytes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, JsonSchema)]
pub struct WireU64(#[schemars(with = "String", regex(pattern = r"^(0|[1-9][0-9]*)$"))] pub u64);

impl WireU64 {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn get(self) -> u64 {
        self.0
    }

    /// A count, `u64::MAX` where it would not fit.
    #[must_use]
    pub fn count(value: usize) -> Self {
        Self(u64::try_from(value).unwrap_or(u64::MAX))
    }
}

impl fmt::Display for WireU64 {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl Serialize for WireU64 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl FromStr for WireU64 {
    type Err = WireValueError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty()
            || (value.len() > 1 && value.starts_with('0'))
            || !value.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(WireValueError("invalid canonical unsigned integer"));
        }
        value
            .parse::<u64>()
            .map(Self)
            .map_err(|_| WireValueError("unsigned integer is outside the u64 range"))
    }
}

impl<'de> Deserialize<'de> for WireU64 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct CanonicalDecimal(
    #[schemars(regex(pattern = r"^-?(0|[1-9][0-9]*)(\.[0-9]*[1-9])?$"))] String,
);

impl CanonicalDecimal {
    pub fn new(value: impl Into<String>) -> Result<Self, WireValueError> {
        let value = value.into();
        validate_decimal(&value)?;
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl<'de> Deserialize<'de> for CanonicalDecimal {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

fn validate_decimal(value: &str) -> Result<(), WireValueError> {
    if value.is_empty() || value == "-0" || value.starts_with('+') || value.contains(['e', 'E']) {
        return Err(WireValueError("invalid canonical decimal"));
    }
    let unsigned = value.strip_prefix('-').unwrap_or(value);
    let (integer, fraction) = match unsigned.split_once('.') {
        Some((integer, fraction)) => (integer, Some(fraction)),
        None => (unsigned, None),
    };
    if integer.is_empty()
        || !integer.bytes().all(|byte| byte.is_ascii_digit())
        || (integer.len() > 1 && integer.starts_with('0'))
    {
        return Err(WireValueError("invalid canonical decimal"));
    }
    if let Some(fraction) = fraction
        && (fraction.is_empty()
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
            || fraction.ends_with('0'))
    {
        return Err(WireValueError("invalid canonical decimal"));
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModuleRevision {
    pub module_id: ModuleId,
    pub revision: WireU64,
}

/// Whether something is there to be read or acted on, and the coded reason
/// when it is not.
///
/// The reason is a stable identifier, never the sentence an interface shows a
/// human: a client made to parse that sentence would break the day it is
/// reworded, and translating the interface would break every such client at
/// once.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AvailabilitySnapshot {
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn available() -> AvailabilitySnapshot {
    AvailabilitySnapshot {
        available: true,
        reason: None,
    }
}

pub fn unavailable(reason: &str) -> AvailabilitySnapshot {
    AvailabilitySnapshot {
        available: false,
        reason: Some(reason.to_owned()),
    }
}

/// A scene control listed with no rectangle: it is on screen, and where is not
/// recorded.
pub fn bounds_not_recorded() -> AvailabilitySnapshot {
    unavailable("bounds_are_not_recorded_for_this_control")
}

/// Decimal places every screen coordinate on the wire is rounded to.
///
/// One constant, because two scopes are meant to be comparable without either
/// being rounded first: `interaction.cursor` reports where the pointer is and
/// `scene.controls` reports where a control is, and a client that asks whether
/// the first is inside the second must not lose the answer to a rounding
/// difference. Raising it for one of them raises it for both.
pub const SCREEN_DECIMAL_PLACES: u32 = 3;

pub fn canonical_decimal(value: Decimal) -> CanonicalDecimal {
    static_id(CanonicalDecimal::new(value.normalize().to_string()))
}

pub fn canonical_f64(value: f64, decimal_places: u32) -> Option<CanonicalDecimal> {
    if !value.is_finite() {
        return None;
    }
    let value = Decimal::from_f64(value)?
        .round_dp(decimal_places)
        .normalize();
    Some(canonical_decimal(value))
}

pub fn canonical_f32(value: f32, decimal_places: u32) -> Option<CanonicalDecimal> {
    canonical_f64(f64::from(value), decimal_places)
}

pub fn wire_usize(value: usize) -> WireU64 {
    WireU64::new(u64::try_from(value).unwrap_or(u64::MAX))
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod wire_tests;
