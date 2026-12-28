//! What the footprint layer says of itself, as text: what it is drawing, how
//! much further to zoom (wider for numbers, taller for single rows), what a row
//! stands for and every filter in force. The chart paints none of it: the
//! `orderflow.footprint` read answers the whole line, and a pane shows a warning
//! mark only while [`warning_text`] has something to say.

use rust_decimal::Decimal;

use crate::footprint_lod::DetailLevel;
use crate::footprint_projection::fmt_qty;
use crate::footprint_style::FootprintStyle;

/// Everything the legend says, measured by the caller for this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct LegendFacts<'a> {
    /// The style the trader asked for, by id.
    pub requested_style: &'a str,
    /// The style actually drawn, by id: a hand-over names both.
    pub drawn_style: &'a str,
    /// What the drawn style's Detailed columns are ("sell|buy", ...).
    pub detailed_legend: &'a str,
    pub level: DetailLevel,
    /// The candle width on screen, in pixels.
    pub candle_width: f32,
    /// The on-screen candle width at which the summary numbers arrive.
    pub numbers_at_px: f32,
    /// The price one display row stands for (capture group times multiple).
    pub rows: Decimal,
    /// How much taller merged rows must draw to split (`height_to_split`).
    pub split_hint: Option<f32>,
    /// The imbalance floor in force.
    pub min_qty: Decimal,
    /// The drawn style is the heat-coloured cluster.
    pub heat_cells: bool,
    /// A cap-coarsened ladder was hidden.
    pub aggregated_any: bool,
    /// The depth map is shown and the drawn style paints an opaque plate.
    pub plate_over_map: bool,
    /// The cell budget ran out before every row was painted.
    pub capped: bool,
    /// The zone cap kept only this many of the strongest zones.
    pub zone_cap: Option<usize>,
    /// The `QUANTICK_FOOTPRINT_DEBUG` suffix, when asked for.
    pub debug: Option<&'a str>,
}

/// The words of the last frame the layer drew.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FootprintWords {
    /// The whole line, [`legend_text`].
    pub legend: String,
    /// What is missing or was swapped, [`warning_text`].
    pub warning: Option<String>,
}

impl FootprintWords {
    #[must_use]
    pub fn of(facts: &LegendFacts<'_>) -> Self {
        Self {
            legend: legend_text(facts),
            warning: warning_text(facts),
        }
    }
}

/// What the pane's warning mark says, a line per note, and only while the drawing
/// leaves data out or is not the style asked for. The map hidden behind the bars is
/// not here: with both layers on it always is, and a mark always lit says nothing.
#[must_use]
pub fn warning_text(facts: &LegendFacts<'_>) -> Option<String> {
    let mut lines = Vec::new();
    if facts.capped {
        lines.push("Footprint cut short: too many rows for one screen".to_owned());
    }
    if facts.aggregated_any {
        lines.push("Footprint hidden on bars with coarser rows".to_owned());
    }
    if let Some(cap) = facts.zone_cap {
        lines.push(format!("Only the strongest {cap} zones are marked"));
    }
    // `auto` asked for whatever fits, so what it got is no swap; under the
    // profile neither style draws its bars yet.
    let asked = facts.requested_style;
    if asked != facts.drawn_style
        && asked != FootprintStyle::Auto.id()
        && facts.level >= DetailLevel::Profile
    {
        let drawn = facts.drawn_style;
        lines.push(format!(
            "Footprint drawn as {drawn}: no room for {asked} at this zoom"
        ));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// The legend line for `facts`.
#[must_use]
pub fn legend_text(facts: &LegendFacts<'_>) -> String {
    let level = facts.level;
    let mut text = String::from("footprint");
    // A style that handed over says so, naming both: a chart that quietly became
    // a different chart is the same defect as a layer that is on and invisible.
    // The label font has no arrow glyph.
    if facts.drawn_style != facts.requested_style {
        text.push_str(&format!(
            " · {} > {}",
            facts.requested_style, facts.drawn_style
        ));
    }
    match level {
        DetailLevel::Off => text.push_str(" · zoom in for detail"),
        DetailLevel::Marks => text.push_str(" · marks"),
        DetailLevel::Profile => text.push_str(" · profile"),
        DetailLevel::Compact => text.push_str(" · delta"),
        // The legend names what the columns actually are — "sell|buy" over
        // a delta ladder would misread every number (data honesty).
        DetailLevel::Detailed => {
            text.push_str(" · ");
            text.push_str(facts.detailed_legend);
        }
    }
    // How much further to zoom, in the only unit the gesture has: a trader must
    // tell a nudge from a different chart entirely.
    if level < DetailLevel::Compact && facts.candle_width > 0.0 {
        let further = facts.numbers_at_px / facts.candle_width;
        if further > 1.05 {
            text.push_str(&format!(" · numbers at {further:.1}× this width"));
        }
    }
    // The effective grouping is always spoken: the number a row stands for
    // must never change meaning silently (data honesty).
    text.push_str(&format!(" · rows {}", facts.rows));
    // Merged rows say how much taller the candles must get to split them.
    if let Some(taller) = facts.split_hint {
        text.push_str(&format!(" · single rows at {taller:.1}× height"));
    }
    // The imbalance floor in force, spoken like the rows are: a highlight
    // whose threshold is secret reads as arbitrary.
    if level > DetailLevel::Off && !facts.min_qty.is_zero() {
        text.push_str(&format!(" · min qty {}", fmt_qty(facts.min_qty)));
    }
    // What the cell colours mean: bright could be "a lot" or "imbalanced", and
    // the two lead to opposite trades.
    if facts.heat_cells && level >= DetailLevel::Detailed {
        text.push_str(" · heat: cell volume vs the screen");
    }
    if facts.aggregated_any {
        text.push_str(" · coarsened bars hidden");
    }
    // The plate is opaque, so the map does not show through it: said out loud,
    // and only where a plate is painted.
    if facts.plate_over_map && level >= DetailLevel::Profile {
        text.push_str(" · map hidden behind the bars");
    }
    if facts.capped {
        text.push_str(" · capped");
    }
    if let Some(cap) = facts.zone_cap {
        text.push_str(&format!(" · strongest {cap} zones"));
    }
    if let Some(debug) = facts.debug {
        text.push_str(debug);
    }
    text
}

#[cfg(test)]
#[path = "footprint_legend_tests.rs"]
mod footprint_legend_tests;
