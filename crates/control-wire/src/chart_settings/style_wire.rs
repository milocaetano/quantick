//! Decimal geometry uses the control plane's canonical string representation.
use quantick_control::wire::CanonicalDecimal;
use quantick_engine::invariant::Invariant as _;
use quantick_stores::chart_style::StyleFile;
use serde_json::Value;

const GEOMETRY: &[(&str, &[&str])] = &[
    (
        "candles",
        &[
            "fill_opacity",
            "outline_opacity",
            "outline_width",
            "wick_opacity",
            "wick_width",
            "body_width_frac",
            "gap_px",
            "corner_radius",
            "min_body_height",
            "forming_opacity",
        ],
    ),
    ("canvas", &["grid_opacity"]),
];

pub fn encode(style: &StyleFile) -> Value {
    let mut value = serde_json::to_value(style).invariant("finite chart style");
    for (section, fields) in GEOMETRY {
        for field in *fields {
            let number = value[section][field].as_f64().invariant("style geometry") as f32;
            let text = if number == 0.0 {
                "0".into()
            } else {
                number.to_string()
            };
            value[section][field] = serde_json::to_value(
                CanonicalDecimal::new(text).invariant("bounded style decimal"),
            )
            .invariant("decimal serialization");
        }
    }
    value
}

pub fn decode(mut value: Value) -> Result<StyleFile, &'static str> {
    for (section, fields) in GEOMETRY {
        for field in *fields {
            let text = value[section][field]
                .as_str()
                .ok_or("style geometry must be canonical decimal strings")?;
            let decimal =
                CanonicalDecimal::new(text).map_err(|_| "invalid canonical style decimal")?;
            let number: f32 = decimal
                .as_str()
                .parse()
                .map_err(|_| "invalid style geometry")?;
            if !number.is_finite() {
                return Err("style geometry must be finite");
            }
            value[section][field] =
                serde_json::to_value(number).map_err(|_| "invalid style geometry")?;
        }
    }
    serde_json::from_value(value).map_err(|_| "invalid chart style document")
}

#[cfg(test)]
#[path = "style_wire_tests.rs"]
pub(super) mod style_wire_tests;
