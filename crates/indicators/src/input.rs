//! Input model: what an indicator lets the user configure.
//!
//! Inputs are *declared* ([`InputSpec`], extracted once at load time) and
//! *valued* ([`InputValue`]); the app builds its settings UI from the specs.
//! Changing a value means a full recompute of that indicator, so every run is
//! a pure function of (bars, inputs).

use quantick_engine::civil::{fmt_time_of_day, parse_time_of_day};

use crate::bar::IndicatorBar;
use crate::output::Rgba8;

/// A selectable price/flow series — the value set of a `source` input.
/// Closed, so an unknown source name fails at load, not at bar one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceId {
    Open,
    High,
    Low,
    Close,
    /// `(high + low) / 2`.
    Hl2,
    /// `(high + low + close) / 3`.
    Hlc3,
    /// `(open + high + low + close) / 4`.
    Ohlc4,
    /// `(high + low + close + close) / 4`.
    Hlcc4,
    /// Total traded quantity.
    Volume,
    /// Buy volume minus sell volume.
    Delta,
    BuyVolume,
    SellVolume,
    TradeCount,
    /// Cumulative volume delta (host-maintained running sum of `delta`).
    Cvd,
}

impl SourceId {
    /// Every selectable source, for building a settings dropdown.
    pub const ALL: [SourceId; 14] = [
        SourceId::Open,
        SourceId::High,
        SourceId::Low,
        SourceId::Close,
        SourceId::Hl2,
        SourceId::Hlc3,
        SourceId::Ohlc4,
        SourceId::Hlcc4,
        SourceId::Volume,
        SourceId::Delta,
        SourceId::BuyVolume,
        SourceId::SellVolume,
        SourceId::TradeCount,
        SourceId::Cvd,
    ];

    /// Resolve this source against one bar. `cvd` is the host-maintained
    /// cross-bar running sum.
    #[must_use]
    pub fn value(self, bar: &IndicatorBar, cvd: f64) -> f64 {
        match self {
            SourceId::Open => bar.open,
            SourceId::High => bar.high,
            SourceId::Low => bar.low,
            SourceId::Close => bar.close,
            SourceId::Hl2 => bar.hl2(),
            SourceId::Hlc3 => bar.hlc3(),
            SourceId::Ohlc4 => bar.ohlc4(),
            SourceId::Hlcc4 => bar.hlcc4(),
            SourceId::Volume => bar.volume(),
            SourceId::Delta => bar.delta(),
            SourceId::BuyVolume => bar.buy_volume,
            SourceId::SellVolume => bar.sell_volume,
            SourceId::TradeCount => bar.trade_count,
            SourceId::Cvd => cvd,
        }
    }

    /// True when this series lives on the price scale and may overlay price.
    /// Flow series (volume, delta, cvd, …) need their own pane.
    #[must_use]
    pub fn is_price_scaled(self) -> bool {
        matches!(
            self,
            SourceId::Open
                | SourceId::High
                | SourceId::Low
                | SourceId::Close
                | SourceId::Hl2
                | SourceId::Hlc3
                | SourceId::Ohlc4
                | SourceId::Hlcc4
        )
    }

    /// The script-facing / persistence name of this source.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            SourceId::Open => "open",
            SourceId::High => "high",
            SourceId::Low => "low",
            SourceId::Close => "close",
            SourceId::Hl2 => "hl2",
            SourceId::Hlc3 => "hlc3",
            SourceId::Ohlc4 => "ohlc4",
            SourceId::Hlcc4 => "hlcc4",
            SourceId::Volume => "volume",
            SourceId::Delta => "delta",
            SourceId::BuyVolume => "buy_volume",
            SourceId::SellVolume => "sell_volume",
            SourceId::TradeCount => "trade_count",
            SourceId::Cvd => "cvd",
        }
    }
}

/// One declared input: its identity, label, default and constraints. Each
/// settings widget maps to exactly one variant.
#[derive(Debug, Clone, PartialEq)]
pub enum InputSpec {
    /// Whole-number input (`input.int`).
    Int {
        /// Stable identifier (persistence key, script argument name).
        name: String,
        title: String,
        default: i64,
        /// Inclusive lower bound, if constrained.
        min: Option<i64>,
        /// Inclusive upper bound, if constrained.
        max: Option<i64>,
        step: Option<i64>,
        /// When non-empty, the value must be one of these (a dropdown).
        options: Vec<i64>,
    },
    /// Floating-point input (`input.float`).
    Float {
        name: String,
        title: String,
        default: f64,
        /// Inclusive lower bound, if constrained.
        min: Option<f64>,
        /// Inclusive upper bound, if constrained.
        max: Option<f64>,
        step: Option<f64>,
        /// When non-empty, the value must be one of these.
        options: Vec<f64>,
    },
    /// Checkbox (`input.bool`).
    Bool {
        name: String,
        title: String,
        default: bool,
    },
    /// Color picker (`input.color`).
    Color {
        name: String,
        title: String,
        default: Rgba8,
    },
    /// Text input, optionally constrained to fixed options (`input.string`).
    Str {
        name: String,
        title: String,
        default: String,
        /// When non-empty, the value must be one of these.
        options: Vec<String>,
    },
    /// A time of day (`input.time`). Its value is an [`InputValue::Str`],
    /// always `HH:MM`, so two compare as text in the order of the day.
    Time {
        name: String,
        title: String,
        default: String,
    },
    /// Series selector (`input.source`), including the flow series Pine
    /// doesn't have (`delta`, `cvd`, …).
    Source {
        name: String,
        title: String,
        default: SourceId,
    },
}

impl InputSpec {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            InputSpec::Int { name, .. }
            | InputSpec::Float { name, .. }
            | InputSpec::Bool { name, .. }
            | InputSpec::Color { name, .. }
            | InputSpec::Str { name, .. }
            | InputSpec::Time { name, .. }
            | InputSpec::Source { name, .. } => name,
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        match self {
            InputSpec::Int { title, .. }
            | InputSpec::Float { title, .. }
            | InputSpec::Bool { title, .. }
            | InputSpec::Color { title, .. }
            | InputSpec::Str { title, .. }
            | InputSpec::Time { title, .. }
            | InputSpec::Source { title, .. } => title,
        }
    }

    /// The default as a value, for seeding a fresh instance's input set.
    #[must_use]
    pub fn default_value(&self) -> InputValue {
        match self {
            InputSpec::Int { default, .. } => InputValue::Int(*default),
            InputSpec::Float { default, .. } => InputValue::Float(*default),
            InputSpec::Bool { default, .. } => InputValue::Bool(*default),
            InputSpec::Color { default, .. } => InputValue::Color(*default),
            InputSpec::Str { default, .. } | InputSpec::Time { default, .. } => {
                InputValue::Str(default.clone())
            }
            InputSpec::Source { default, .. } => InputValue::Source(*default),
        }
    }

    /// Whether `value` is of this input's type; a time of day also reads as one.
    #[must_use]
    pub fn takes_type_of(&self, value: &InputValue) -> bool {
        match (self, value) {
            (InputSpec::Time { .. }, InputValue::Str(text)) => is_time_of_day(text),
            _ => std::mem::discriminant(&self.default_value()) == std::mem::discriminant(value),
        }
    }

    /// Whether this input takes `value`: its type, limits and options.
    #[must_use]
    pub fn allows(&self, value: &InputValue) -> bool {
        fn within<T: PartialOrd>(value: &T, min: Option<&T>, max: Option<&T>, of: &[T]) -> bool {
            min.is_none_or(|min| value >= min)
                && max.is_none_or(|max| value <= max)
                && (of.is_empty() || of.contains(value))
        }
        match (self, value) {
            (
                InputSpec::Int {
                    min, max, options, ..
                },
                InputValue::Int(value),
            ) => within(value, min.as_ref(), max.as_ref(), options),
            (
                InputSpec::Float {
                    min, max, options, ..
                },
                InputValue::Float(value),
            ) => value.is_finite() && within(value, min.as_ref(), max.as_ref(), options),
            (InputSpec::Str { options, .. }, InputValue::Str(value)) => {
                options.is_empty() || options.contains(value)
            }
            _ => self.takes_type_of(value),
        }
    }
}

/// Which way a value of an input lets more orders through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Looser {
    /// A larger number, a later time, or `true`.
    Up,
    Down,
}

/// What a lock says of one of its inputs besides its [`InputSpec`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputDetails {
    /// Written after the value, such as `pts`.
    pub unit: Option<String>,
    /// A sentence about it.
    pub hint: Option<String>,
    /// `None`: any change may let more through.
    pub looser: Option<Looser>,
    /// It may have a value of its own for each asset.
    pub per_asset: bool,
}

/// Whether `text` is a time of day in the one spelling that compares in order:
/// `09:30`, never `9:30`.
fn is_time_of_day(text: &str) -> bool {
    parse_time_of_day(text).is_some_and(|minutes| fmt_time_of_day(minutes) == text)
}

/// A concrete value for one declared input, same variant as its spec; a time
/// of day is text.
#[derive(Debug, Clone, PartialEq)]
pub enum InputValue {
    Int(i64),
    Float(f64),
    Bool(bool),
    Color(Rgba8),
    Str(String),
    Source(SourceId),
}

/// What [`bind_by_position`] made of a saved value set.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundInputs {
    /// One value per declared input, in declaration order.
    pub values: Vec<InputValue>,
    /// How many saved cells were taken as they stood. Fewer than were saved
    /// means some setting fell back to its default: tell the trader.
    pub kept: usize,
}

/// Bind saved values to declared inputs **by position**, cell by cell.
///
/// Saved sets (state file, presets) carry no names, so a value is taken only
/// when the input now at its index still has its type. Otherwise the declared
/// default applies: an input added since, a changed type, or an unreadable
/// cell (`None`, which holds its place so later values do not shift). A saved
/// tail past the declared inputs is ignored.
///
/// Safe only if **new inputs are appended**: an inserted input silently shifts
/// same-typed values onto their neighbours. Scripts pin their input order in a
/// test.
#[must_use]
pub fn bind_by_position(specs: &[InputSpec], saved: &[Option<InputValue>]) -> BoundInputs {
    let mut kept = 0;
    let values = specs
        .iter()
        .enumerate()
        .map(
            |(index, spec)| match saved.get(index).and_then(Option::as_ref) {
                Some(value) if spec.takes_type_of(value) => {
                    kept += 1;
                    value.clone()
                }
                _ => spec.default_value(),
            },
        )
        .collect();
    BoundInputs { values, kept }
}

/// Bind values saved in the order of the inputs `saved_as` to the inputs
/// `specs` declares, **by name**: a value follows its input through a new
/// order or new neighbours. An input that is new, or changed type, takes its
/// declared default, and a value whose input is gone is dropped.
#[must_use]
pub fn bind_by_name(
    saved_as: &[InputSpec],
    saved: &[Option<InputValue>],
    specs: &[InputSpec],
) -> BoundInputs {
    let named = specs.iter().map(|spec| {
        let index = saved_as.iter().position(|old| old.name() == spec.name())?;
        saved.get(index)?.clone()
    });
    bind_by_position(specs, &named.collect::<Vec<_>>())
}

/// An edit made under the inputs `from`, as the values of a version declaring
/// `to` that runs `current`: each value follows its input's name, and an input
/// the edit does not have, or has as another type, keeps its current value.
#[must_use]
pub fn carry_by_name(
    from: &[InputSpec],
    values: &[InputValue],
    to: &[InputSpec],
    current: &[Option<InputValue>],
) -> Vec<InputValue> {
    let carried = to.iter().enumerate().map(|(at, spec)| {
        let index = from.iter().position(|old| old.name() == spec.name());
        index
            .and_then(|index| values.get(index))
            .filter(|value| spec.takes_type_of(value))
            .or_else(|| current.get(at)?.as_ref())
            .cloned()
    });
    bind_by_position(to, &carried.collect::<Vec<_>>()).values
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod input_tests;
