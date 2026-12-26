//! The order-flow pane's help: one row per mark, what it is in one plain
//! sentence, and whether the pane draws it now. The window lays the rows out;
//! `flow_scene::mark_swatch` draws each picture.

use quantick_orderflow::config::theme::OrderflowRenderStyle;

/// What a row's picture shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Heat,
    Matched,
    Unattributed,
    Gap,
    Buy,
    Sell,
    Both,
}

/// One mark of the help.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkRow {
    pub mark: Mark,
    pub name: &'static str,
    pub says: String,
    /// Off, the row stays, dimmed: a missing row would read as a missing mark.
    pub on: bool,
}

/// The rows, under their two captions. A mark is on when something on the pane
/// draws it: the candles or the tape with its own switch on, or, for trades,
/// FLOW on the candles (`flow_on_candles`), which reads neither side's switch.
/// `grouping_multiple` is how many price steps one painted row of the book joins.
#[must_use]
pub fn mark_rows(
    style: &OrderflowRenderStyle,
    flow_on_candles: bool,
    grouping_multiple: u32,
) -> [(&'static str, Vec<MarkRow>); 2] {
    let depth = style.depth_layer || style.lane_depth_layer;
    let trades = style.aggression_layer || style.lane_aggression_layer;
    let buys = flow_on_candles || trades && style.show_buy;
    let sells = flow_on_candles || trades && style.show_sell;
    // A bubble keeps its arc while either reduction is worked out.
    let arcs = trades && style.show_unattributed;
    let row = |mark, name, says: &str, on| MarkRow {
        mark,
        name,
        says: says.to_owned(),
        on,
    };
    let mut resting =
        "Orders waiting at each price, from little (left) to a lot (right).".to_owned();
    if grouping_multiple > 1 {
        resting.push_str(&format!(" Each row joins {grouping_multiple} price steps."));
    }
    [
        (
            "ORDER BOOK (L2)",
            vec![
                row(
                    Mark::Heat,
                    "Resting orders",
                    &resting,
                    depth && style.show_liquidity,
                ),
                row(
                    Mark::Matched,
                    "Reduction matched to trades",
                    "Waiting size shrank at the price and time of a trade. A match, not proof. A notch in the book, an arc on the bubble.",
                    depth && (style.show_aligned || arcs),
                ),
                row(
                    Mark::Unattributed,
                    "Unattributed L2 reduction",
                    "A line where waiting size shrank with no matching trade. The data does not say why. Drawn when zoomed in.",
                    depth && style.show_unattributed,
                ),
                row(
                    Mark::Gap,
                    "L2 gap",
                    "No book data here. The book may not have been empty.",
                    depth && style.show_gaps,
                ),
            ],
        ),
        (
            "TRADES: BIGGER BUBBLE, MORE VOLUME",
            vec![
                row(
                    Mark::Buy,
                    "Buys",
                    "Buyers took the sellers' price (ask).",
                    buys,
                ),
                row(
                    Mark::Sell,
                    "Sells",
                    "Sellers took the buyers' price (bid).",
                    sells,
                ),
                row(
                    Mark::Both,
                    "Buys and sells together",
                    "One bubble holding both. The slices show each side's share.",
                    buys && sells,
                ),
            ],
        ),
    ]
}

#[cfg(test)]
#[path = "marks_tests.rs"]
mod tests;
