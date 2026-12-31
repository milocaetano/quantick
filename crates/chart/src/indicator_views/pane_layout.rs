//! Font-aware pane height allocation, independent of window geometry.
use super::{COLLAPSED_PANE_HEIGHT_PX, MAX_PANES, MIN_PANE_HEIGHT_PX, PaneSizing};
pub const MIN_CHART_HEIGHT_PX: f32 = 120.0;
/// The header height the collapsed strip's [`COLLAPSED_PANE_HEIGHT_PX`] is
/// sized for; a larger header scales the strip with it.
pub const BASE_PANE_HEADER_PX: f32 = 18.0;

/// One indicator pane as stacked under the candles: where it starts, how
/// tall it is, and whether only its name shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StackedPane {
    pub top: f32,
    pub height: f32,
    /// Too little room to draw the curve legibly: a labelled strip instead.
    pub collapsed: bool,
}

impl StackedPane {
    #[must_use]
    pub fn bottom(&self) -> f32 {
        self.top + self.height
    }
}

/// The band from `top`, `band_height` tall, carved: the candles' height,
/// then each pane top to bottom under them. The strip scales with
/// `header_height`, and a pane at the strip height is collapsed.
#[must_use]
pub fn stack_panes(
    top: f32,
    band_height: f32,
    sizing: &[PaneSizing],
    header_height: f32,
) -> (f32, Vec<StackedPane>) {
    let strip_height = COLLAPSED_PANE_HEIGHT_PX * (header_height / BASE_PANE_HEADER_PX);
    let heights = pane_heights(band_height, sizing, strip_height);
    let total: f32 = heights.iter().sum();
    let chart_height = (band_height - total).max(0.0);
    let mut at = top + chart_height;
    let panes = heights
        .into_iter()
        .map(|height| {
            let pane = StackedPane {
                top: at,
                height,
                collapsed: height <= strip_height,
            };
            at += height;
            pane
        })
        .collect();
    (chart_height, panes)
}

pub fn pane_heights(band_height: f32, sizing: &[PaneSizing], strip_height: f32) -> Vec<f32> {
    let count = sizing.len().min(MAX_PANES);
    if count == 0 {
        return Vec::new();
    }
    let band_height = band_height.max(0.0);
    // Strips are mandatory chrome; only the expansion above a strip is negotiated.
    // A band too short for them is shared, so none reaches into a neighbouring pane.
    let strip_height = strip_height.min(band_height / count as f32);
    let mandatory = strip_height * count as f32;
    let mut budget = (band_height - MIN_CHART_HEIGHT_PX - mandatory).max(0.0);

    // Explicit choices are served first, in two passes over the same order: a pane
    // the user dragged or expanded must get its height even when the automatic ones
    // above it would have spent the budget.
    let mut heights = vec![strip_height; count];
    for explicit in [true, false] {
        for (index, sizing) in sizing[..count].iter().enumerate() {
            if matches!(sizing, PaneSizing::Manual(_)) != explicit {
                continue;
            }
            if matches!(sizing, PaneSizing::Collapsed) {
                continue;
            }
            // A saved drag height may no longer fit after a horizontal split.
            // Use the readable room now without changing the requested sizing.
            let desired = sizing.desired(band_height).min(budget + strip_height);
            let extra = desired - strip_height;
            if desired >= MIN_PANE_HEIGHT_PX && extra > 0.0 {
                budget -= extra;
                heights[index] = desired;
            }
        }
    }

    heights
}

/// Above this magnitude a headline value is shown with fewer decimals.
const LARGE_VALUE_THRESHOLD: f64 = 1000.0;
/// Decimals shown at or above [`LARGE_VALUE_THRESHOLD`].
const LARGE_VALUE_DECIMALS: usize = 1;
pub fn format_value(v: f64) -> String {
    if v.abs() >= LARGE_VALUE_THRESHOLD {
        format!("{v:.*}", LARGE_VALUE_DECIMALS)
    } else {
        quantick_engine::display::display_f64(v)
    }
}

#[cfg(test)]
#[path = "pane_layout_inline_tests.rs"]
mod pane_layout_inline_tests;
#[cfg(test)]
#[path = "value_tests.rs"]
mod value_tests;

#[cfg(test)]
#[path = "pane_split_tests.rs"]
mod pane_split_tests;
