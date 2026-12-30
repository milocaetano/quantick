//! A plugin's marks at the price axis: what its script answered, placed on a
//! pane each frame, with no call of the script.
//!
//! Contract: a mark is `{id, price | from_last, on, above, below, hover}`,
//! each group `{shapes}` in points from the mark's point on the axis, and an
//! optional `closed` with the groups that replace them beside a closed axis.
//! `above` and `below` are shown pinned to the edge a mark lies beyond.
//! Owner: `quantick-ui-model`.

use std::borrow::{Borrow, BorrowMut};

use quantick_appearance::scene::ScenePrim;
use quantick_chart::geometry::PriceScale;
use quantick_paper::PaperAccount;
use quantick_session::paper::TabPaper;
use rust_decimal::Decimal;
use rust_decimal::prelude::{FromPrimitive, ToPrimitive};
use serde_json::Value;

use crate::plugin_panel::{Drawing, Place};

/// The most marks one plugin's answer is read for.
pub const MAX_MARKS: usize = 32;
/// The most shapes of one group.
const MAX_GROUP: usize = 64;
/// How far inside the pane a pinned mark sits.
const PIN_INSET: f32 = 6.0;
/// How near the pointer must come to a mark's height on the axis to hover it.
const HOVER_BAND: f32 = 6.0;

/// The marks of `answer`, `[{id, price, ..}]`.
#[must_use]
pub fn read(answer: &Value) -> Vec<Value> {
    let marks = answer.as_array().into_iter().flatten();
    let marks = marks.filter(|mark| mark.is_object());
    marks.take(MAX_MARKS).cloned().collect()
}

fn amount(value: &Value) -> Option<f64> {
    let amount = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())?;
    amount.is_finite().then_some(amount)
}

/// The price `mark` stands at, `last` being the market's last one.
fn price_of(mark: &Value, last: Option<f64>) -> Option<f64> {
    amount(&mark["price"]).or_else(|| Some(last? + amount(&mark["from_last"])?))
}

/// The height a mark at `price` stands at, and the group of an edge it is
/// pinned to.
fn stand(price: f64, scale: &PriceScale) -> (f32, Option<&'static str>) {
    let (top, bottom) = scale.rows();
    let y = scale.y(price);
    if y < top {
        (top + PIN_INSET, Some("above"))
    } else if y > bottom {
        (bottom - PIN_INSET, Some("below"))
    } else {
        (y, None)
    }
}

/// One pane, as its marks see it.
#[derive(Debug, Clone, Copy)]
pub struct Pane<'a> {
    /// The plot's left and right edge, and the price gutter's.
    pub across: [f32; 4],
    pub scale: &'a PriceScale,
    /// The scale under the price tags, which a hover there reads.
    pub axis: &'a PriceScale,
    /// Where the pointer is, anywhere in the window.
    pub pointer: Option<[f32; 2]>,
}

/// The marks of `paper`'s market; none that another market's plugin drew.
fn marks<A: BorrowMut<PaperAccount>>(paper: &TabPaper<A>) -> (&[Value], Option<f64>) {
    let account: &PaperAccount = paper.account().borrow();
    let (symbol, marks) = &paper.plugin_marks;
    let marks = if symbol == account.symbol() {
        marks.as_slice()
    } else {
        &[]
    };
    (marks, account.mark_price().and_then(|price| price.to_f64()))
}

/// The heights the marks take on the price axis of `scale`: a round number
/// there gives way, as it does under a price tag.
pub fn rows<A: BorrowMut<PaperAccount>>(
    paper: &TabPaper<A>,
    scale: PriceScale,
) -> impl Iterator<Item = f32> + use<'_, A> {
    let (marks, last) = marks(paper);
    let prices = marks.iter().filter_map(move |mark| price_of(mark, last));
    prices.map(move |price| stand(price, &scale).0)
}

/// The marks of `paper` on one pane, in painting order.
#[must_use]
pub fn on_pane<A: BorrowMut<PaperAccount>>(paper: &TabPaper<A>, pane: &Pane) -> Vec<ScenePrim> {
    let (marks, last) = marks(paper);
    let account: &PaperAccount = paper.account().borrow();
    let prices = account.prices();
    let label = |price: f64| {
        let price = Decimal::from_f64(price).unwrap_or_default();
        prices.axis(price)
    };
    let forced = paper.desk.gesture.order_hover_force;
    lay(marks, pane, forced, last, label)
}

/// `marks` placed on `pane`; `forced` shows every `hover`.
fn lay(
    marks: &[Value],
    pane: &Pane,
    forced: bool,
    last: Option<f64>,
    label: impl Fn(f64) -> String,
) -> Vec<ScenePrim> {
    let [plot, edge, left, right] = pane.across;
    // Beside a closed axis the marks stand inside the plot, where its tags do.
    let (axis, end) = pane.scale.tag_column(left, right);
    let closed = pane.scale.inside_tags().is_some();
    let mut drawing = Drawing::default();
    for mark in marks {
        let Some(price) = price_of(mark, last) else {
            continue;
        };
        let (y, pinned) = stand(price, pane.scale);
        let tag_y = pane.axis.y(price);
        let hovered = pinned.is_none()
            && (forced
                || pane.pointer.is_some_and(|[x, at]| {
                    x >= axis && x <= end && (at - tag_y).abs() <= HOVER_BAND
                }));
        let text = label(price);
        let place = Place {
            x: [plot, edge, axis, end],
            dy: y,
            line: 0.0,
            floor: pane.scale.rows().1,
            price: Some(&text),
        };
        let groups = [Some(pinned.unwrap_or("on")), hovered.then_some("hover")];
        for group in groups.into_iter().flatten() {
            let own = mark["closed"].get(group).filter(|_| closed);
            let shapes = own.unwrap_or(&mark[group])["shapes"].as_array();
            for shape in shapes.into_iter().flatten().take(MAX_GROUP) {
                let parts = shape.as_array().map(Vec::as_slice).unwrap_or_default();
                let name = parts.first().and_then(Value::as_str).unwrap_or_default();
                let _ = drawing.add(name, parts, &place);
            }
        }
    }
    drawing.prims
}

#[cfg(test)]
#[path = "price_marks_tests.rs"]
mod tests;
