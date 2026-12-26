//! Each picture tells its mark from the others, on the pane's ground, and
//! follows the pane's own colours.

use super::bubble_support::rect;
use super::mark_swatch::{SWATCH_PX, mark_swatch};
use crate::flow_words::marks::{Mark, mark_rows};
use quantick_appearance::scene::{Ink, ScenePrim};
use quantick_orderflow::config::theme::OrderflowRenderStyle;

fn marks() -> Vec<Mark> {
    let rows = mark_rows(&OrderflowRenderStyle::default(), false, 1);
    let rows = rows.into_iter().flat_map(|(_, rows)| rows);
    rows.map(|row| row.mark).collect()
}

#[test]
fn every_mark_has_its_own_picture_on_the_panes_ground() {
    let style = OrderflowRenderStyle {
        canvas_background: [9, 8, 7, 255],
        ..OrderflowRenderStyle::default()
    };
    let pictures: Vec<_> = marks()
        .into_iter()
        .map(|mark| mark_swatch(mark, rect(SWATCH_PX[0], SWATCH_PX[1]), &style))
        .collect();
    for (at, picture) in pictures.iter().enumerate() {
        let ScenePrim::Rect(_, _, Ink::Rgba(ground)) = picture[0] else {
            panic!("no ground: {:?}", picture[0]);
        };
        assert_eq!([ground.r(), ground.g(), ground.b()], [9, 8, 7]);
        assert!(picture.len() > 1);
        assert!(!pictures[..at].contains(picture), "picture {at} repeats");
    }
}

/// A side colour the trader picked repaints the trade pictures, not the book's.
#[test]
fn a_bubble_colour_override_reaches_the_pictures() {
    let plain = OrderflowRenderStyle::default();
    let mut picked = plain.clone();
    picked.bubbles.buy_color = Some([1, 2, 3]);
    for mark in marks() {
        let paint = |style| mark_swatch(mark, rect(SWATCH_PX[0], SWATCH_PX[1]), style);
        let wears_buy = matches!(mark, Mark::Buy | Mark::Both | Mark::Matched);
        assert_eq!(paint(&plain) != paint(&picked), wears_buy, "{mark:?}");
    }
}
