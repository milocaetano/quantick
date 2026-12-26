//! The side columns: narrow price-aligned readings beside the candles, which
//! the trader switches one by one.
//!
//! Contract: a column is a chart layer plus one [`COLUMNS`] row. Its file under
//! `side_columns/` holds the [`SideColumn`]: the layer that switches it, its
//! name in the time row, its width and the scene it draws from the facts lent
//! in [`ColumnInputs`]. A new column declares its own `LayerDescriptor` there
//! too, and the pane's layer registry takes it from [`extension_layers`]; that
//! gives it the saved switch, the `layers.visibility.set` call, the readback
//! and the reason it is blocked, with no other line.
use quantick_appearance::PremultipliedRgba;
use quantick_engine::BarFootprint;
use quantick_layers::ChartLayer;
use quantick_orderflow::config::theme::{OrderflowRenderStyle, ThemeBubbleRgb};
use quantick_orderflow::engine::BookPublished;
use quantick_orderflow::projection::HeatmapProjection;

use crate::flow_geometry::FlowRect;
use crate::geometry::PriceScale;
use crate::indicator_scene::SceneLayer;

mod book_now;
pub mod candle;
mod row;

pub use row::{ColumnRow, ColumnRowInputs, close_mark, close_mark_prims, column_row, row_prims};

/// Every column, left to right as they stand.
pub const COLUMNS: &[SideColumn] = &[book_now::COLUMN, candle::COLUMN];

/// One column a pane can stand beside its candles.
#[derive(Debug)]
pub struct SideColumn {
    /// The layer that switches it.
    pub layer: ChartLayer,
    /// Its name in the time row and in the list.
    pub name: &'static str,
    pub width_px: f32,
    /// Its scene: the frame around it, then what is cut at its box.
    pub scene: fn(&ColumnInputs<'_>) -> [SceneLayer; 2],
}

/// What a pane knows this frame that a column may read.
#[derive(Clone, Copy)]
pub struct ColumnFacts<'a> {
    /// The frame on screen, the outgoing one while its successor is owed.
    pub frame: Option<&'a HeatmapProjection>,
    pub published: &'a BookPublished,
    /// The prints are drawn on the native tape, so the candles hold none.
    pub native_tape: bool,
    /// The forming bar's open; `None` without one.
    pub bar_open_ms: Option<i64>,
    pub forming: Option<&'a BarFootprint>,
}

/// Everything one column's scene is built from.
pub struct ColumnInputs<'a> {
    pub rect: FlowRect,
    /// The chart's own price scale, so rows line up with the candles.
    pub scale: &'a PriceScale,
    pub background: PremultipliedRgba,
    /// The bubbles' buy and sell colours.
    pub colors: ThemeBubbleRgb,
    /// The depth map's look.
    pub style: &'a OrderflowRenderStyle,
    pub facts: ColumnFacts<'a>,
}

/// A shown column and its box this frame.
#[derive(Debug, Clone, Copy)]
pub struct ColumnPlace {
    pub column: &'static SideColumn,
    pub rect: FlowRect,
}

/// The layers of the columns that are not built-in layers, in column order.
pub fn extension_layers() -> impl Iterator<Item = ChartLayer> {
    (COLUMNS.iter())
        .map(|column| column.layer)
        .filter(|layer| !ChartLayer::ALL.contains(layer))
}

/// Whether `layer` is switched from the column list alone: a column with no
/// row of its own in the chart's layer menu.
#[must_use]
pub fn listed_alone(layer: ChartLayer) -> bool {
    extension_layers().any(|column| column == layer)
}

/// The width the columns `shown` answers for take together.
pub fn width(shown: impl Fn(ChartLayer) -> bool) -> f32 {
    (COLUMNS.iter())
        .filter(|column| shown(column.layer))
        .map(|column| column.width_px)
        .sum()
}

/// The `shown` columns' boxes in the `strip` carved for them. A strip narrower
/// than they ask for keeps the rightmost whole: the leftmost narrows, then goes.
pub fn places(strip: FlowRect, shown: impl Fn(ChartLayer) -> bool) -> Vec<ColumnPlace> {
    let mut right = strip.right;
    let mut places: Vec<_> = (COLUMNS.iter().rev())
        .filter(|column| shown(column.layer))
        .map_while(|column| {
            let left = (right - column.width_px).max(strip.left);
            let rect = FlowRect {
                left,
                right,
                ..strip
            };
            right = left;
            rect.is_positive().then_some(ColumnPlace { column, rect })
        })
        .collect();
    places.reverse();
    places
}

#[cfg(test)]
#[path = "side_columns/tests.rs"]
mod tests;
