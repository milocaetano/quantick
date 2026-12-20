//! The words the bubble panel shows for its settings: plain formatting,
//! kept beside the settings they name rather than in the UI crate.

use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

use quantick_orderflow::config::{BubbleRenderMode, BubbleSizeReference, ConsumptionMark};

/// The cluster window, or raw.
#[must_use]
pub fn cluster_label(milliseconds: i64) -> String {
    if milliseconds == 0 {
        "Raw".to_owned()
    } else {
        format!("{milliseconds} ms")
    }
}

/// The tape's cluster window, which may follow history's.
#[must_use]
pub fn lane_cluster_label(window: Option<i64>, inherited: i64) -> String {
    match window {
        None => format!("Same as history · {}", dust_label(inherited)),
        Some(0) => "Raw · one bubble per print".to_owned(),
        Some(milliseconds) => dust_label(milliseconds),
    }
}

/// A region's height in rows, or off.
#[must_use]
pub fn region_label(rows: u32) -> String {
    if rows <= 1 {
        "Off · one mark per row".to_owned()
    } else {
        format!("{rows} rows")
    }
}

/// A region's time window.
#[must_use]
pub fn region_window_label(milliseconds: i64) -> String {
    if milliseconds % 1_000 == 0 {
        format!("{} s", milliseconds / 1_000)
    } else {
        format!("{milliseconds} ms")
    }
}

/// The dust fold's window, or off.
#[must_use]
pub fn dust_label(milliseconds: i64) -> String {
    if milliseconds == 0 {
        "Off · draw every print".to_owned()
    } else if milliseconds % 1_000 == 0 {
        format!("{} s", milliseconds / 1_000)
    } else {
        format!("{milliseconds} ms")
    }
}

/// How the full-size reference is chosen.
#[must_use]
pub const fn size_reference_label(reference: BubbleSizeReference) -> &'static str {
    match reference {
        BubbleSizeReference::VisibleP99 => "Auto · session P99",
        BubbleSizeReference::VisibleMax => "Auto · largest in session",
        BubbleSizeReference::Fixed => "Fixed quantity",
    }
}

/// Flat or sphere.
#[must_use]
pub const fn render_mode_label(mode: BubbleRenderMode) -> &'static str {
    match mode {
        BubbleRenderMode::Flat => "Flat · 2D disc",
        BubbleRenderMode::Sphere => "Sphere · 3D shaded",
    }
}

/// How a print that ate liquidity says so.
#[must_use]
pub const fn consumption_mark_label(mark: ConsumptionMark) -> &'static str {
    match mark {
        ConsumptionMark::Crown => "Crown · arc outside the rim",
        ConsumptionMark::Front => "Front · line through the bubble",
        ConsumptionMark::None => "None",
    }
}

/// Significant figures a quantity label keeps at most.
const LABEL_SIGNIFICANT_FIGURES: u32 = 3;

/// A quantity as a bubble labels it: three significant figures at most,
/// thousands as `K`, millions as `M`, billions as `B`. Below one unit the
/// figures are counted from the first nonzero digit, exactly, so a positive
/// fraction of a coin never reads as `0`.
#[must_use]
pub fn format_quantity(quantity: Decimal) -> String {
    if !quantity.is_zero() && quantity.abs() < Decimal::ONE {
        return quantity
            .round_sf(LABEL_SIGNIFICANT_FIGURES)
            .unwrap_or(quantity)
            .normalize()
            .to_string();
    }
    let value = quantity.to_f64().unwrap_or(0.0);
    let absolute = value.abs();
    let (scaled, suffix) = if absolute >= 1_000_000_000.0 {
        (value / 1_000_000_000.0, "B")
    } else if absolute >= 1_000_000.0 {
        (value / 1_000_000.0, "M")
    } else if absolute >= 1_000.0 {
        (value / 1_000.0, "K")
    } else {
        (value, "")
    };
    let decimals = if scaled.abs() >= 100.0 {
        0
    } else if scaled.abs() >= 10.0 {
        1
    } else {
        2
    };
    let formatted = format!("{scaled:.decimals$}");
    format!("{}{suffix}", trim_decimal_zeros(&formatted))
}

/// [`format_quantity`] at the short precision a sphere's label can afford:
/// whole units of the suffix from 10 up (`86K` for 86,307), one decimal
/// below (`8.6K`).
#[must_use]
pub fn format_quantity_compact(quantity: Decimal) -> String {
    if !quantity.is_zero() && quantity.abs() < Decimal::ONE {
        return format_quantity(quantity);
    }
    let value = quantity.to_f64().unwrap_or(0.0);
    let absolute = value.abs();
    let (scaled, suffix) = if absolute >= 1_000_000_000.0 {
        (value / 1_000_000_000.0, "B")
    } else if absolute >= 1_000_000.0 {
        (value / 1_000_000.0, "M")
    } else if absolute >= 1_000.0 {
        (value / 1_000.0, "K")
    } else {
        (value, "")
    };
    let decimals = usize::from(scaled.abs() < 10.0);
    let formatted = format!("{scaled:.decimals$}");
    // Rounding can reach the next suffix: 999,500 is `1M`, never `1000K`.
    let carried = match suffix {
        "K" => Some("M"),
        "M" => Some("B"),
        _ => None,
    };
    match carried {
        Some(next) if formatted.trim_start_matches('-') == "1000" => {
            format!("{}1{next}", if value < 0.0 { "-" } else { "" })
        }
        _ => format!("{}{suffix}", trim_decimal_zeros(&formatted)),
    }
}

#[cfg(test)]
#[path = "compact_tests.rs"]
mod compact_tests;

fn trim_decimal_zeros(value: &str) -> &str {
    if value.contains('.') {
        value.trim_end_matches('0').trim_end_matches('.')
    } else {
        value
    }
}

/// Quantity and execution count inside a bubble. A cluster uses `×`; a
/// canvas-budget fold uses the renderer's supplied circled-plus glyph, so
/// visual aggregation cannot masquerade as executions at one price.
#[must_use]
pub fn bubble_label(
    quantity: Decimal,
    trade_count: usize,
    folded: u32,
    show_quantity: bool,
    show_count: bool,
    folded_glyph: &str,
) -> Option<String> {
    let mark = if folded > 1 { folded_glyph } else { "×" };
    match (show_quantity, show_count && trade_count > 1) {
        (false, false) => None,
        (true, false) => Some(format_quantity(quantity)),
        (false, true) => Some(format!("{mark}{trade_count}")),
        (true, true) => Some(format!(
            "{} · {mark}{trade_count}",
            format_quantity(quantity)
        )),
    }
}

#[cfg(test)]
#[path = "labels_inline_tests.rs"]
mod labels_inline_tests;
