//! The candles' bars as the pane keeps them ([`KeptScreen`]), painted: the
//! ones the frame was not built over, and over the frame's own heat what each
//! bar's picture replaced as it fades out.

use std::ops::Range;

use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::Quads;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::kept_screen::{BarPicture, KeptMarks, KeptScreen, Shows};
use quantick_orderflow::projection::{CARRIED_BOOK_ALPHA, MarketTransform};

use super::heatmap::{fill_unread, push_heat_cell, read_layout};
use crate::flow_geometry::{FlowRect, ProjectedLayout};

/// Where a kept picture lands: the frame's layout, and the `(low, high)`
/// price axis painted now, which its rows are moved onto.
pub(super) type On<'a> = (ProjectedLayout<'a>, (f64, f64));

/// `picture` onto `mesh` over `slots`: a bar's own, or the run of bars it is
/// carried over. `past_newest_only` paints just the book carried
/// past its own.
fn paint(
    mesh: &mut Quads,
    picture: &BarPicture,
    slots: Range<usize>,
    (layout, axis): On<'_>,
    style: &OrderflowRenderStyle,
    past_newest_only: bool,
) {
    let onto = MarketTransform::IDENTITY.onto_axis_from(picture.price_window(), axis);
    let run = (layout.bars_only(slots.start, slots.len())).with_transform(onto);
    let style = &picture.painting(style);
    let own = (!past_newest_only).then(|| picture.bands());
    let carried = picture.carried_bands();
    let bands = || own.iter().flat_map(|own| own.iter()).chain(&carried);
    for cell in bands() {
        push_heat_cell(mesh, cell, run, style, (false, false));
    }
    let on = read_layout(run);
    let booked = bands().map(|cell| {
        (
            on.heat_cell_rect(cell, 0.0, false),
            (cell.intensity, cell.alpha),
        )
    });
    fill_unread(mesh, run, style, booked);
}

/// The kept pictures of the bars in `slots` onto `mesh`. The runs of them
/// with no book to show, not even one to carry, and whether one is coming.
pub(super) fn paint_bars(
    mesh: &mut Quads,
    kept: &KeptScreen,
    slots: Range<usize>,
    on: On<'_>,
    style: &OrderflowRenderStyle,
) -> Vec<(Range<usize>, bool)> {
    let mut slot = slots.start;
    let mut bare: Vec<(Range<usize>, bool)> = vec![];
    let mut leave = |slots: Range<usize>, coming| match bare.last_mut() {
        Some((last, same)) if last.end == slots.start && *same == coming => last.end = slots.end,
        _ => bare.push((slots, coming)),
    };
    while slot < slots.end {
        let from = slot;
        slot += 1;
        let picture = match kept.shows(from) {
            Shows::Drawn(picture) if picture.bands().is_empty() && kept.before_book(from) => {
                leave(from..slot, false);
                continue;
            }
            Shows::Drawn(picture) => picture,
            Shows::Carried(picture) => {
                let on = |slot| matches!(kept.shows(slot), Shows::Carried(next) if next.carried_with(picture));
                while slot < slots.end && on(slot) {
                    slot += 1;
                }
                if picture.bands().is_empty() {
                    leave(from..slot, true);
                    continue;
                }
                picture
            }
            Shows::NotYetRead => {
                leave(from..slot, true);
                continue;
            }
            Shows::NoBook => {
                leave(from..slot, false);
                continue;
            }
        };
        let painted = mesh.0.len();
        paint(mesh, picture, from..slot, on, style, false);
        // These bars are painted here only when the frame's book is no longer
        // the book now, so a book that stood then is carried like any other.
        if picture.stands_now() {
            fade(mesh, painted, CARRIED_BOOK_ALPHA);
        }
    }
    bare
}

/// Over the frame's own heat: on the bars in `framed`, the book carried
/// where it has none; on those in `shown`, the picture each replaced as it fades.
/// Under that one the canvas returns as far as it still shows, so neither
/// picture shows through the other brighter than it settles.
pub(super) fn hand_over(
    mesh: &mut Quads,
    kept: &KeptScreen,
    (framed, shown): (Range<usize>, Range<usize>),
    on: On<'_>,
    style: &OrderflowRenderStyle,
) {
    for slot in framed {
        if let Shows::Drawn(picture) = kept.shows(slot) {
            paint(mesh, picture, slot..slot + 1, on, style, true);
        }
    }
    if !kept.fading() {
        return;
    }
    let (layout, history) = (on.0, on.0.history_rect());
    let [red, green, blue, _] = style.canvas_background;
    let canvas = PremultipliedRgba::from_rgb(red, green, blue);
    for slot in shown {
        let Some(replaced) = kept.fading_at(slot) else {
            continue;
        };
        let veil = canvas.gamma_multiply(replaced.weight);
        let left = layout.slot_edge_x(slot).max(history.left);
        let right = layout.slot_edge_x(slot + 1).min(history.right);
        mesh.gradient_rect([left, history.top, right, history.bottom], veil, veil);
        let from = mesh.0.len();
        paint(mesh, replaced.old, slot..slot + 1, on, style, false);
        fade(mesh, from, replaced.weight);
    }
}

/// The bands pushed onto `mesh` since it held `from`, at `opacity`. Scaled as
/// painted: a colour given less alpha before it is premultiplied adds light,
/// and the bar would flash mid-change.
fn fade(mesh: &mut Quads, from: usize, opacity: f32) {
    for quad in &mut mesh.0[from..] {
        quad.left = quad.left.gamma_multiply(opacity);
        quad.right = quad.right.gamma_multiply(opacity);
    }
}

/// `layout` with `run`'s frame on the slots its bars have now, its rows moved
/// onto the axis painted now.
pub(super) fn marks_layout<'a>(run: &KeptMarks, (layout, axis): On<'a>) -> ProjectedLayout<'a> {
    let onto = MarketTransform::IDENTITY.onto_axis_from(run.projection.price_window, axis);
    (layout.bars_only(run.first_bar_index, run.slot_count)).with_transform(onto)
}

/// `run`'s bars on `layout`'s candle pane.
pub(super) fn marks_band(run: &KeptMarks, layout: ProjectedLayout<'_>) -> FlowRect {
    let history = layout.history_rect();
    FlowRect {
        left: layout.slot_edge_x(run.slots.start).max(history.left),
        right: layout.slot_edge_x(run.slots.end).min(history.right),
        ..history
    }
}
