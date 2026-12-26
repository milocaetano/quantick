//! The columns' words in the time row: "+ columns", which opens their list,
//! each column's name under it, and the close mark on a pointed one.
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};

use super::ColumnPlace;
use crate::axis_scene::{LANE_AXIS_FONT_PX, axis_ink};
use crate::flow_geometry::FlowRect;

/// The door to the list, and what is left of it on a narrow row.
const DOOR: [&str; 2] = ["+ columns", "+"];
/// Clear room either side of a word.
const WORD_GAP_PX: f32 = 6.0;
/// The most of the candles' time row the whole door may take.
const DOOR_MOST_OF_ROW: f32 = 0.25;
/// The close mark's box, its distance from the column's corner, and its cross.
const CLOSE_PX: f32 = 16.0;
const CLOSE_INSET_PX: f32 = 3.0;
const CLOSE_ARM_PX: f32 = 3.5;

/// Where the row's words may stand.
pub struct ColumnRowInputs<'a> {
    /// The candles' segment of the time row, as far as the last price leaves it.
    pub strip: FlowRect,
    pub candles_right: f32,
    pub places: &'a [ColumnPlace],
    /// The jump-to-live chip, which every word stands aside for.
    pub chip: Option<FlowRect>,
}

/// The row's words, laid out once for the paint, the press and the time labels
/// that stand aside.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnRow {
    /// The door's box: a press on it opens the list.
    pub door: FlowRect,
    /// Each word and the middle it is written at.
    words: Vec<([f32; 2], &'static str)>,
}

/// Lay the words out; `None` where not even the short door has room.
#[must_use]
pub fn column_row(inputs: &ColumnRowInputs<'_>, measure: &dyn TextMeasure) -> Option<ColumnRow> {
    let strip = inputs.strip;
    let width = |word| measure.measure(word, FontRole::ChartAxis, LANE_AXIS_FONT_PX)[0];
    let middle = f32::midpoint(strip.top, strip.bottom);
    let chip = inputs.chip.map_or(f32::INFINITY, |chip| chip.left);
    let right = inputs.candles_right.min(strip.right).min(chip);
    let room = right - strip.left;
    let whole = width(DOOR[0]) + 2.0 * WORD_GAP_PX;
    let word = DOOR[usize::from(whole > room * DOOR_MOST_OF_ROW)];
    let left = right - width(word) - 2.0 * WORD_GAP_PX;
    if left < strip.left {
        return None;
    }
    let mut words = vec![([f32::midpoint(left, right), middle], word)];
    for ColumnPlace { column, rect } in inputs.places {
        // Without a tape the row ends where the columns begin.
        let fits = width(column.name) <= rect.width() && rect.right <= strip.right;
        if fits && rect.right <= chip {
            words.push(([f32::midpoint(rect.left, rect.right), middle], column.name));
        }
    }
    let door = FlowRect {
        left,
        right,
        ..strip
    };
    Some(ColumnRow { door, words })
}

/// The row's words, the door brighter under the pointer.
#[must_use]
pub fn row_prims(row: &ColumnRow, hovered: bool, theme: &ResolvedTheme) -> Vec<ScenePrim> {
    let word = |(index, (at, word)): (usize, &([f32; 2], &str))| {
        let ink = if hovered && index == 0 {
            Token::TextPrimary.into()
        } else {
            axis_ink(theme)
        };
        ScenePrim::Text(TextRun {
            at: *at,
            text: (*word).to_owned(),
            ink,
            align: Align::Centre,
            font: FontRole::ChartAxis,
            size: LANE_AXIS_FONT_PX,
        })
    };
    row.words.iter().enumerate().map(word).collect()
}

/// The close mark's box, in the top right corner of a column; `None` in one too
/// narrow to hold it.
#[must_use]
pub fn close_mark(column: FlowRect) -> Option<FlowRect> {
    if column.width() < CLOSE_PX + 2.0 * CLOSE_INSET_PX {
        return None;
    }
    let (right, top) = (column.right - CLOSE_INSET_PX, column.top + CLOSE_INSET_PX);
    Some(FlowRect {
        left: right - CLOSE_PX,
        top,
        right,
        bottom: top + CLOSE_PX,
    })
}

/// The close mark, its cross brighter under the pointer.
#[must_use]
pub fn close_mark_prims(mark: FlowRect, hovered: bool) -> Vec<ScenePrim> {
    let [x, y] = [
        f32::midpoint(mark.left, mark.right),
        f32::midpoint(mark.top, mark.bottom),
    ];
    let ink = Ink::from(if hovered {
        Token::TextPrimary
    } else {
        Token::TextMuted
    });
    let arm = |rise: f32| {
        let ends = [[x - CLOSE_ARM_PX, y - rise], [x + CLOSE_ARM_PX, y + rise]];
        ScenePrim::Segment(ends, Stroke { width: 1.5, ink })
    };
    vec![
        ScenePrim::Rect(
            [mark.left, mark.top, mark.right, mark.bottom],
            3.0,
            Token::PanelGround.into(),
        ),
        arm(CLOSE_ARM_PX),
        arm(-CLOSE_ARM_PX),
    ]
}
