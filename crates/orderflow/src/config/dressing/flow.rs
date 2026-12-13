//! FLOW emphasis colours in premultiplied gamma-space bytes, without UI types.
use super::HOLLOW_FILL_ALPHA;

pub const BLUE: [u8; 3] = [112, 185, 244];
pub const AMBER: [u8; 3] = [232, 175, 99];
pub const PEAK_OPACITY: f32 = 0.65;
pub const CONTEXT_OPACITY: f32 = 0.12;

/// Compose isolation into the earned sector area. An ordinary context requires
/// an opaque canvas background so overlapping context does not accumulate ink.
/// Background bytes are premultiplied; the oversized opening ignores them.
pub fn colors(background: Option<[u8; 4]>, opening: bool, context: bool) -> [[u8; 4]; 2] {
    colors_with(
        [BLUE, AMBER].map(|[r, g, b]| [r, g, b, 255]),
        background,
        opening,
        context,
    )
}

/// Resolve regional emphasis from configured premultiplied side colors.
pub fn colors_with(
    sides: [[u8; 4]; 2],
    background: Option<[u8; 4]>,
    opening: bool,
    context: bool,
) -> [[u8; 4]; 2] {
    assert!(
        opening || !context || background.is_some_and(|rgba| rgba[3] == 255),
        "FLOW context requires an opaque canvas background"
    );
    let opacity = if opening {
        PEAK_OPACITY * HOLLOW_FILL_ALPHA
    } else if context {
        CONTEXT_OPACITY
    } else {
        PEAK_OPACITY
    };
    compose(sides, background.filter(|_| !opening), opacity)
}

/// Compose gradual ordinary emphasis into an opaque canvas so overlaps do not
/// accumulate brightness. The sector's area remains unchanged.
pub fn ordinary_colors(background: [u8; 4], opacity: f32) -> [[u8; 4]; 2] {
    ordinary_colors_with(
        [BLUE, AMBER].map(|[r, g, b]| [r, g, b, 255]),
        background,
        opacity,
    )
}

/// Configured ordinary emphasis, composited into the opaque canvas.
pub fn ordinary_colors_with(
    sides: [[u8; 4]; 2],
    background: [u8; 4],
    opacity: f32,
) -> [[u8; 4]; 2] {
    assert_eq!(
        background[3], 255,
        "FLOW ordinary emphasis requires an opaque canvas background"
    );
    compose(sides, Some(background), opacity)
}

fn compose(sides: [[u8; 4]; 2], background: Option<[u8; 4]>, opacity: f32) -> [[u8; 4]; 2] {
    sides.map(|color| {
        let source = color.map(|v| (f32::from(v) * opacity + 0.5) as u8);
        let Some(background) = background else {
            return source;
        };
        let remaining = 1.0 - f32::from(source[3]) / 255.0;
        std::array::from_fn(|channel| {
            (f32::from(source[channel]) + f32::from(background[channel]) * remaining).round() as u8
        })
    })
}

#[cfg(test)]
#[path = "flow_tests.rs"]
mod flow_tests;
