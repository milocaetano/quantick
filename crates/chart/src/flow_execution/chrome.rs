//! Place measured FLOW chrome without moving or covering factual spheres.
use super::{FlowBounds, FlowRegionVisual};

/// Includes the painted separator rim and a small readable gap.
const CHROME_SPHERE_CLEARANCE_PX: f32 = 3.0;

/// Compact optional chrome stays beside its header instead of spanning price content.
pub const FLOW_CHROME_MAX_WIDTH_PX: f32 = 320.0;
/// A complete measured caption or key must fit within this header-local height.
pub const FLOW_CHROME_MAX_HEIGHT_PX: f32 = 96.0;

/// Rows of measured legend entries, independent of a font or painter.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowChromeLayout {
    pub positions: Vec<[f32; 2]>,
    pub size: [f32; 2],
}

pub fn flow_chrome_layout(
    widths: &[f32],
    max_width: f32,
    row_height: f32,
    gap: f32,
) -> FlowChromeLayout {
    let max_width = max_width.max(1.0);
    let row_height = row_height.max(1.0);
    let gap = gap.max(0.0);
    let mut positions = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    let mut y = 0.0;
    let mut widest: f32 = 0.0;
    for &raw_width in widths {
        let width = raw_width.max(0.0);
        if x > 0.0 && x + width > max_width {
            widest = widest.max((x - gap).max(0.0));
            x = 0.0;
            y += row_height;
        }
        positions.push([x, y]);
        x += width + gap;
    }
    widest = widest.max((x - gap).max(0.0)).min(max_width);
    let height = if widths.is_empty() {
        0.0
    } else {
        y + row_height
    };
    FlowChromeLayout {
        positions,
        size: [widest, height],
    }
}

/// Keep optional chrome at its preferred header position. A collision or incomplete
/// fit omits chrome; searching lower would cover candles or price lines.
pub fn place_flow_chrome(
    area: FlowBounds,
    panel: FlowBounds,
    regions: &[FlowRegionVisual],
) -> Option<FlowBounds> {
    let [[left, top], [right, bottom]] = panel;
    let height = bottom - top;
    if !area
        .iter()
        .chain(&panel)
        .flatten()
        .all(|value| value.is_finite())
        || left < area[0][0]
        || right > area[1][0]
        || right <= left
        || right - left > FLOW_CHROME_MAX_WIDTH_PX
        || height <= 0.0
        || height > FLOW_CHROME_MAX_HEIGHT_PX
        || top < area[0][1]
        || bottom > area[1][1]
    {
        return None;
    }
    let blocked = regions.iter().any(|region| {
        let disc = region.disc;
        let radius = disc.radius + CHROME_SPHERE_CLEARANCE_PX;
        let dx = (left - disc.center[0]).max(disc.center[0] - right).max(0.0);
        let dy = (top - disc.center[1]).max(disc.center[1] - bottom).max(0.0);
        dx * dx + dy * dy < radius * radius
    });
    (!blocked).then_some(panel)
}

#[cfg(test)]
#[path = "chrome_tests.rs"]
mod chrome_tests;
