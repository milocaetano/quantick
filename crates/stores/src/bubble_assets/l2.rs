//! The L2 tab's settings, kept per asset. No look holds them.
//!
//! One row per setting declares what is saved, what reads it from the screen
//! and what puts it back. A setting at its default is not written, and a value
//! unknown or outside the row's range reads as the default.

use std::ops::RangeInclusive;

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use quantick_orderflow::{DisplayGrouping, HeatmapConfig, IntensityMode};

/// The retention the screen's slider offers, 1 minute to 24 hours.
const RETENTION_MS: RangeInclusive<i64> = 60_000..=24 * 60 * 60_000;

macro_rules! l2_settings {
    ($($field:ident: $type:ty, $allowed:expr;)+) => {
        /// What the trader moved on the L2 tab.
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        pub struct L2Settings {
            $(#[serde(deserialize_with = "known")] pub $field: Option<$type>,)+
        }

        impl L2Settings {
            /// The settings of `config` that differ from the defaults.
            #[must_use]
            pub fn of(config: &HeatmapConfig) -> Self {
                let default = HeatmapConfig::default();
                Self {
                    $($field: (config.$field != default.$field).then(|| config.$field.clone()),)+
                }
            }

            /// Put every setting on `config`, the default where none is kept.
            /// A chosen bucket waits while capture records: moving it then
            /// would clear the book.
            pub fn wear(&self, config: &mut HeatmapConfig) {
                let default = HeatmapConfig::default();
                $(
                    let allowed: fn(&$type) -> bool = $allowed;
                    config.$field = self.$field.clone().filter(allowed).unwrap_or(default.$field);
                )+
                if !config.enabled && let Some(bucket) = config.chosen_price_grouping {
                    config.price_grouping = bucket;
                }
            }
        }
    };
}

// `display_grouping` and `intensity_mode` can be TOML tables, so they go last.
l2_settings! {
    show_liquidity: bool, |_| true;
    show_buy_aggressions: bool, |_| true;
    show_sell_aggressions: bool, |_| true;
    show_aligned_depletion: bool, |_| true;
    show_unattributed_reductions: bool, |_| true;
    min_unattributed_reduction: f32, |share| (0.0..=1.0).contains(share);
    min_unattributed_pull_share: f32, |share| (0.0..=1.0).contains(share);
    liquidity_correlation_ms: i64, |ms| (0..=10_000).contains(ms);
    opacity: f32, |opacity| (0.0..=1.0).contains(opacity);
    gamma: f32, |gamma| (0.1..=5.0).contains(gamma);
    retention_ms: i64, |ms| RETENTION_MS.contains(ms);
    chosen_price_grouping: Option<Decimal>, |bucket| bucket.is_none_or(|width| {
        (Decimal::new(1, 8)..=Decimal::from(1_000_000)).contains(&width)
    });
    display_grouping: DisplayGrouping, |grouping| *grouping == grouping.sanitized();
    intensity_mode: IntensityMode, |mode| {
        !matches!(mode, IntensityMode::Fixed(full) if *full <= Decimal::ZERO)
    };
}

impl L2Settings {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A value this build does not know reads absent, and the file still loads.
fn known<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    let value = toml::Value::deserialize(deserializer)?;
    let read = T::deserialize(value.clone()).ok();
    if read.is_none() {
        tracing::warn!(target: "quantick::app", schema_version = 1_u8,
            event_code = "L2_SETTING_UNKNOWN", value = %value,
            "an L2 setting was not understood; it opens at its default");
    }
    Ok(read)
}
