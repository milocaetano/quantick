//! One sample print for a style picture, drawn through [`bubble`], never an
//! approximation of it: a picture that drew its own bubble would show a look
//! the chart never produces.

use super::bubble::{BubbleColors, BubbleMark, bubble, bubble_radius};
use quantick_appearance::scene::ScenePrim;
use quantick_engine::Side;
use quantick_orderflow::config::painting::PREVIEW_MATCHED_FRACTION;
use quantick_orderflow::config::theme::finite_unit;

/// One sample print of a style picture.
#[derive(Debug, Clone, Copy)]
pub struct PreviewBubble {
    pub center: [f32; 2],
    /// Normalized print size, as the projection would report it.
    pub size: f32,
    pub side: Side,
    /// Whether this sample ate resting liquidity, so it shows the marks.
    pub linked_reduction: bool,
    /// Buy share of the sample, so the picture shows the pie the chart
    /// would actually draw.
    pub buy_share: f32,
}

/// One sample print exactly the way the chart would draw it.
///
/// It goes through [`bubble`], the same function the live chart uses: a
/// sample that renders its own approximation would show a look the chart
/// never produces.
pub fn preview_bubble(
    prims: &mut Vec<ScenePrim>,
    print: PreviewBubble,
    bubbles: &quantick_orderflow::BubbleStyle,
    colors: &BubbleColors,
) {
    let PreviewBubble {
        center: [x, y],
        size,
        side,
        linked_reduction,
        buy_share,
    } = print;
    let lean = (finite_unit(buy_share) - 0.5) * 2.0;
    let center = [x, y + -lean * bubbles.side_offset];
    let radius = bubble_radius(size, bubbles.min_radius, bubbles.max_radius);
    bubble(
        prims,
        BubbleMark {
            center,
            radius,
            side,
            size,
            matched: linked_reduction.then_some(PREVIEW_MATCHED_FRACTION),
            buy_share,
            folded: 0,
        },
        bubbles,
        colors,
    );
}
