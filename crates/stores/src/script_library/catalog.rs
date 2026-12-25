//! The embedded JavaScript library and its stable file identities.

use quantick_indicators::script_runtime::script_stem;

/// Embedded starter scripts: (menu name, source), all JavaScript.
pub const EMBEDDED_SCRIPTS: &[(&str, &str)] = &[
    ("ema.js", include_str!("../../../ui-egui/scripts/ema.js")),
    ("sma.js", include_str!("../../../ui-egui/scripts/sma.js")),
    ("rsi.js", include_str!("../../../ui-egui/scripts/rsi.js")),
    ("macd.js", include_str!("../../../ui-egui/scripts/macd.js")),
    (
        "bollinger_bands.js",
        include_str!("../../../ui-egui/scripts/bollinger_bands.js"),
    ),
    ("atr.js", include_str!("../../../ui-egui/scripts/atr.js")),
    (
        "vwap_cumulative.js",
        include_str!("../../../ui-egui/scripts/vwap_cumulative.js"),
    ),
    ("cvd.js", include_str!("../../../ui-egui/scripts/cvd.js")),
    (
        "force_bar.js",
        include_str!("../../../ui-egui/scripts/force_bar.js"),
    ),
    (
        "exhaustion_reversal.js",
        include_str!("../../../ui-egui/scripts/exhaustion_reversal.js"),
    ),
    (
        "absorption.js",
        include_str!("../../../ui-egui/scripts/absorption.js"),
    ),
    (
        "renko_poc_flip.js",
        include_str!("../../../ui-egui/scripts/renko_poc_flip.js"),
    ),
];

/// The names the library once shipped in Pine: a saved chart naming one
/// loads its JavaScript twin, or an error slot saying it was removed.
pub const RETIRED_BUILTINS: &[(&str, Option<&str>)] = &[
    ("ema.pine", Some("ema.js")),
    ("sma.pine", Some("sma.js")),
    ("rsi.pine", Some("rsi.js")),
    ("macd.pine", Some("macd.js")),
    ("bollinger_bands.pine", Some("bollinger_bands.js")),
    ("atr.pine", Some("atr.js")),
    ("vwap_cumulative.pine", Some("vwap_cumulative.js")),
    ("cvd.pine", Some("cvd.js")),
    ("force_bar.pine", Some("force_bar.js")),
    ("exhaustion_reversal.pine", Some("exhaustion_reversal.js")),
    ("wma.pine", None),
    ("vwma.pine", None),
    ("hma.pine", None),
    ("rma.pine", None),
    ("stochastic.pine", None),
    ("stochastic_rsi.pine", None),
    ("adx.pine", None),
    ("cci.pine", None),
    ("roc.pine", None),
    ("momentum.pine", None),
    ("williams_r.pine", None),
    ("obv.pine", None),
    ("mfi.pine", None),
    ("cmf.pine", None),
    ("donchian_channels.pine", None),
    ("keltner_channels.pine", None),
    ("delta_histogram.pine", None),
    ("zigzag.pine", None),
    ("range_box.pine", None),
    ("copilot.pine", None),
];

/// Friendly catalog metadata; `id` remains the existing file identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptMetadata {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub description: &'static str,
}

/// The distinct market indicators; no presets or aliases.
pub const POPULAR_INDICATORS: &[ScriptMetadata] = &[
    ScriptMetadata {
        id: "sma.js",
        title: "Simple Moving Average",
        category: "Moving averages",
        description: "Arithmetic average of closing prices.",
    },
    ScriptMetadata {
        id: "ema.js",
        title: "Exponential Moving Average",
        category: "Moving averages",
        description: "Exponential smoothing with an SMA seed.",
    },
    ScriptMetadata {
        id: "rsi.js",
        title: "Relative Strength Index",
        category: "Momentum",
        description: "Relative Wilder-smoothed gains and losses.",
    },
    ScriptMetadata {
        id: "macd.js",
        title: "MACD",
        category: "Momentum",
        description: "Fast and slow EMA difference, signal and histogram.",
    },
    ScriptMetadata {
        id: "bollinger_bands.js",
        title: "Bollinger Bands",
        category: "Volatility",
        description: "SMA with population standard deviation bands.",
    },
    ScriptMetadata {
        id: "atr.js",
        title: "Average True Range",
        category: "Volatility",
        description: "Wilder-smoothed true range including price gaps.",
    },
    ScriptMetadata {
        id: "absorption.js",
        title: "Absorption",
        category: "Order flow",
        description: "Heavy aggression at a level that held, checked against the book.",
    },
];

/// Display title for a stable identity, also valid for user files.
pub fn script_title(id: &str) -> String {
    POPULAR_INDICATORS
        .iter()
        .find(|entry| entry.id == id)
        .map_or_else(
            || {
                if let Some((_, source)) = EMBEDDED_SCRIPTS.iter().find(|(name, _)| *name == id)
                    && let Some(title) = source.lines().find_map(|line| {
                        line.trim()
                            .strip_prefix("indicator(\"")
                            .and_then(|rest| rest.split('"').next())
                    })
                {
                    return title.to_owned();
                }
                match script_stem(id) {
                    Some(stem) => stem.replace(['_', '-'], " "),
                    None => id.to_owned(),
                }
            },
            |entry| entry.title.to_owned(),
        )
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod catalog_tests;
