//! A plugin's marks at the price axis: what its script answered, placed on a
//! pane each frame, with no call of the script.
//!
//! Contract: a mark is `{id, price | from_last, on, above, below, hover}`,
//! each group `{shapes}` in points from the mark's point on the axis, and an
//! optional `closed` with the groups that replace them beside a closed axis.
//! `above` and `below` are shown pinned to the edge a mark lies beyond. With
//! `press: id` a mark not pinned takes a click: on `on`'s plates, else the axis.
//! Owner: `quantick-ui-model`.

use std::borrow::BorrowMut;

use quantick_appearance::scene::ScenePrim;
use quantick_chart::geometry::PriceScale;
use quantick_drawings::{Px, PxRect, TextMetrics};
use quantick_paper::PaperAccount;
use quantick_paper::desk::{Bounds, MarkTarget, Point};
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

/// The marks of `answer`, `[{id, price, ..}]`, drawn by `screen`.
#[must_use]
pub fn read(answer: &Value, screen: &str) -> Vec<Value> {
    let marks = answer.as_array().into_iter().flatten();
    let marks = marks.filter(|mark| mark.is_object());
    // Whose click it is is quantick's to say, never the script's.
    let by = |mut mark: Value| {
        mark["screen"] = screen.into();
        mark
    };
    marks.take(MAX_MARKS).cloned().map(by).collect()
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

/// The marks of `paper`'s market; none that another market's plugin drew.
fn marks<A: BorrowMut<PaperAccount>>(paper: &TabPaper<A>) -> (&[Value], Option<f64>) {
    let account: &PaperAccount = std::borrow::Borrow::borrow(paper.account());
    let (symbol, _, _, marks) = &paper.plugin_marks;
    let marks = (symbol == account.symbol()).then_some(marks.as_slice());
    let last = account.mark_price().and_then(|price| price.to_f64());
    (marks.unwrap_or_default(), last)
}

/// The heights the marks take on the price axis of `scale`: a round number
/// there gives way, as it does under a price tag. None while they are hidden.
pub fn rows<A: BorrowMut<PaperAccount>>(
    paper: &TabPaper<A>,
    scale: PriceScale,
    visible: bool,
) -> impl Iterator<Item = f32> + use<'_, A> {
    let (marks, last) = marks(paper);
    let marks = marks.iter().filter(move |_| visible);
    let prices = marks.filter_map(move |mark| price_of(mark, last));
    prices.map(move |price| stand(price, &scale).0)
}

fn bounds([left, top, right, bottom]: [f32; 4]) -> Bounds {
    Bounds::from_min_max(Point::new(left, top), Point::new(right, bottom))
}

/// The marks of `paper` on one pane, in painting order, and whether the pointer
/// is over one a click changes. The desk is told where those clicks land.
#[must_use]
pub fn on_pane<A: BorrowMut<PaperAccount>>(
    paper: &mut TabPaper<A>,
    [scale, axis]: [&PriceScale; 2],
    [chart, gutter]: [PxRect; 2],
    pointer: Option<Px>,
    fonts: &dyn TextMetrics,
) -> (Vec<ScenePrim>, bool) {
    let (marks, last) = marks(paper);
    let account: &PaperAccount = std::borrow::Borrow::borrow(paper.account());
    let prices = account.prices();
    let label = |price| prices.axis(Decimal::from_f64(price).unwrap_or_default());
    let across = [chart.min.x, chart.max.x, gutter.min.x, gutter.max.x];
    let pointer = pointer.map(|at| [at.x, at.y]);
    // The capture hook that opens every tag stands for a pointer on each.
    let forced = paper.desk.gesture.order_hover_force;
    let hand = (pointer, forced);
    let (drawing, targets) = lay(marks, across, [scale, axis], hand, last, label, fonts);
    let plot = bounds([chart.min.x, chart.min.y, chart.max.x, chart.max.y]);
    let prims = drawing.placed(fonts);
    let marks = &mut paper.desk.gesture.marks;
    // Detached windows paint the same plots: the one under the pointer tells.
    if pointer.is_some() {
        marks.show(plot, targets);
    }
    (prims, pointer.is_some() && marks.hand == Some(plot))
}

/// `marks` placed on one pane: `across` is the plot's left and right edge and
/// the price gutter's; `axis` the scale under the price tags, read by a hover.
fn lay(
    marks: &[Value],
    across: [f32; 4],
    [scale, axis_scale]: [&PriceScale; 2],
    (pointer, forced): (Option<[f32; 2]>, bool),
    last: Option<f64>,
    label: impl Fn(f64) -> String,
    fonts: &dyn TextMetrics,
) -> (Drawing, Vec<MarkTarget>) {
    let mut targets = Vec::new();
    let [plot, edge, left, right] = across;
    // Beside a closed axis the marks stand inside the plot, where its tags do.
    let (axis, end) = scale.tag_column(left, right);
    let closed = scale.inside_tags().is_some();
    let mut drawing = Drawing::default();
    for mark in marks {
        let Some(price) = price_of(mark, last) else {
            continue;
        };
        let (y, pinned) = stand(price, scale);
        let tag_y = axis_scale.y(price);
        let near = |to: f32, row: f32| (to - row).abs() <= HOVER_BAND;
        let on_it = |[x, to]: [f32; 2]| x >= axis && x <= end && (near(to, tag_y) || near(to, y));
        let hovered = pinned.is_none() && (forced || pointer.is_some_and(on_it));
        let text = label(price);
        let place = Place {
            x: [plot, edge, axis, end].map(Some),
            dy: y,
            line: 0.0,
            floor: scale.rows().1,
            price: Some(&text),
        };
        let groups = [Some(pinned.unwrap_or("on")), hovered.then_some("hover")];
        for group in groups.into_iter().flatten() {
            let before = drawing.tags.len();
            let own = mark["closed"].get(group).filter(|_| closed);
            let shapes = own.unwrap_or(&mark[group])["shapes"].as_array();
            for shape in shapes.into_iter().flatten().take(MAX_GROUP) {
                let parts = shape.as_array().map(Vec::as_slice).unwrap_or_default();
                let name = parts.first().and_then(Value::as_str).unwrap_or_default();
                // A mark takes no press, and its lists are never copied.
                if !matches!(name, "press" | "input" | "choice") {
                    let _ = drawing.add(name, parts, &place);
                }
            }
            if group == "on"
                && let Some(press) = mark["press"].as_str()
            {
                let plates = drawing.tags[before..].iter();
                let mut rects: Vec<_> = plates.map(|(_, tag)| tag.bounds(fonts).0).collect();
                if rects.is_empty() {
                    rects.push([axis, y - HOVER_BAND, end, y + HOVER_BAND]);
                }
                let screen = mark["screen"].as_str().unwrap_or_default();
                targets.extend(rects.into_iter().map(|rect| MarkTarget {
                    rect: bounds(rect),
                    screen: screen.to_owned(),
                    press: press.to_owned(),
                }));
            }
        }
    }
    (drawing, targets)
}

#[cfg(test)]
#[path = "price_marks_tests.rs"]
mod tests;
