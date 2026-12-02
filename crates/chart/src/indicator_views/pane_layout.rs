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
mod value_tests {
    use super::*;
    #[test]
    fn format_value_drops_decimals_only_at_price_scale() {
        assert_eq!(format_value(1234.5678), "1234.6");
        assert_eq!(format_value(0.12345), "0.12");
        assert_eq!(format_value(-9999.99), "-10000.0");
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_requested_height_shrinks_to_readable_room_and_recovers_on_resize() {
        let sizing = [PaneSizing::Manual(300.0), PaneSizing::Collapsed];
        for (height, expected) in [
            (600.0, 300.0),
            (300.0, 160.0),
            (240.0, 100.0),
            (239.0, 20.0),
            (600.0, 300.0),
        ] {
            assert_eq!(pane_heights(height, &sizing, 20.0), [expected, 20.0]);
        }
    }

    #[test]
    fn a_partial_manual_height_keeps_priority_over_automatic_panes() {
        assert_eq!(
            pane_heights(300.0, &[PaneSizing::Auto, PaneSizing::Manual(300.0)], 20.0),
            [20.0, 160.0]
        );
    }

    #[test]
    fn enlarged_strips_keep_explicit_priority_and_collapsed_floor() {
        for strip in [24.0, 48.0] {
            let heights = pane_heights(
                400.0,
                &[
                    PaneSizing::Auto,
                    PaneSizing::Manual(160.0),
                    PaneSizing::Collapsed,
                ],
                strip,
            );
            assert_eq!(heights[1], 160.0);
            assert_eq!(heights[2], strip);
            assert!(heights.iter().all(|h| *h >= strip));
            assert!(heights.iter().sum::<f32>() <= 280.0);
        }
    }

    /// A band too short for every pane folds one to its strip rather than
    /// squeezing them all below the readable floor; a tall band opens them all.
    #[test]
    fn a_short_band_folds_a_pane_and_a_tall_one_opens_every_pane() {
        let strip = super::super::COLLAPSED_PANE_HEIGHT_PX;
        let auto = [PaneSizing::Auto; MAX_PANES];
        let short = pane_heights(400.0, &auto, strip);
        assert_eq!(short.len(), MAX_PANES);
        assert!(short.contains(&strip), "something folds: {short:?}");
        assert!(
            short
                .iter()
                .all(|h| *h == strip || *h >= super::super::MIN_PANE_HEIGHT_PX),
            "nothing open is below the floor: {short:?}"
        );
        let tall = pane_heights(1000.0, &auto, strip);
        assert!(!tall.contains(&strip), "room for every pane: {tall:?}");
    }
}

#[cfg(test)]
#[path = "pane_split_tests.rs"]
mod pane_split_tests;
