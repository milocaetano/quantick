//! The candles' bars as the pane keeps them ([`KeptScreen`]), painted: the
//! ones the frame was not built over, and over the frame's own heat what each
//! bar's picture replaced as it fades out.

use std::ops::Range;

use quantick_appearance::PremultipliedRgba;
use quantick_appearance::scene::Quads;
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::kept_screen::{BarPicture, KeptMarks, KeptScreen, Shows};
use quantick_orderflow::projection::MarketTransform;

use super::heatmap::push_heat_cell;
use crate::flow_geometry::{FlowRect, ProjectedLayout};
use crate::indicator_scene::SceneLayer;

/// Where a kept picture lands: the frame's layout, and the `(low, high)`
/// price axis painted now, which its rows are moved onto.
pub(super) type On<'a> = (ProjectedLayout<'a>, (f64, f64));

/// `picture` onto `mesh` over `slots`: a bar's own, or the run of bars it is
/// carried over. `rows_only` paints just the book carried past its own.
fn paint(
    mesh: &mut Quads,
    picture: &BarPicture,
    slots: Range<usize>,
    (layout, axis): On<'_>,
    style: &OrderflowRenderStyle,
    rows_only: bool,
) {
    let onto = MarketTransform::IDENTITY.onto_axis_from(picture.price_window(), axis);
    let run = (layout.bars_only(slots.start, slots.len())).with_transform(onto);
    if !rows_only {
        for cell in picture.bands().iter() {
            push_heat_cell(mesh, cell, run, style, (false, false));
        }
    }
    for row in picture.carried_bands(axis) {
        push_heat_cell(mesh, &row, run, style, (false, false));
    }
}

/// The kept pictures of the bars in `slots` onto `mesh`. Whether every one
/// had a picture.
pub(super) fn paint_bars(
    mesh: &mut Quads,
    kept: &KeptScreen,
    slots: Range<usize>,
    on: On<'_>,
    style: &OrderflowRenderStyle,
) -> bool {
    let mut slot = slots.start;
    let mut whole = true;
    while slot < slots.end {
        let from = slot;
        slot += 1;
        let picture = match kept.shows(from) {
            Shows::Drawn(picture) => picture,
            Shows::Carried(picture) => {
                let on = |slot| matches!(kept.shows(slot), Shows::Carried(next) if next.carried_with(picture));
                while slot < slots.end && on(slot) {
                    slot += 1;
                }
                picture
            }
            Shows::NotYetRead => {
                whole = false;
                continue;
            }
        };
        paint(mesh, picture, from..slot, on, style, false);
    }
    whole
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
        // Scaled as painted: a colour given less alpha before it is
        // premultiplied adds light, and the bar would flash mid-change.
        let veil = canvas.gamma_multiply(replaced.weight);
        let left = layout.slot_edge_x(slot).max(history.left);
        let right = layout.slot_edge_x(slot + 1).min(history.right);
        mesh.gradient_rect([left, history.top, right, history.bottom], veil, veil);
        if let Some(old) = replaced.old {
            let from = mesh.0.len();
            paint(mesh, old, slot..slot + 1, on, style, false);
            for quad in &mut mesh.0[from..] {
                quad.left = quad.left.gamma_multiply(replaced.weight);
                quad.right = quad.right.gamma_multiply(replaced.weight);
            }
        }
    }
}

/// `layout` with `run`'s frame on the slots its bars have now, its rows moved
/// onto the axis painted now.
pub(super) fn marks_layout<'a>(run: &KeptMarks, (layout, axis): On<'a>) -> ProjectedLayout<'a> {
    let onto = MarketTransform::IDENTITY.onto_axis_from(run.projection.price_window, axis);
    (layout.bars_only(run.first_bar_index, run.slot_count)).with_transform(onto)
}

/// `run`'s bars on `layout`.
pub(super) fn marks_band(run: &KeptMarks, layout: ProjectedLayout<'_>) -> FlowRect {
    slots_band(&run.slots, layout)
}

/// The bars in `slots` on `layout`'s candle pane.
pub(super) fn slots_band(slots: &Range<usize>, layout: ProjectedLayout<'_>) -> FlowRect {
    let history = layout.history_rect();
    FlowRect {
        left: layout.slot_edge_x(slots.start).max(history.left),
        right: layout.slot_edge_x(slots.end).min(history.right),
        ..history
    }
}

/// What a band draws while its marks change: the layers, each at its opacity.
pub(super) struct Handover {
    pub band: FlowRect,
    pub parts: Vec<(Vec<SceneLayer>, f32)>,
}

/// `now`, but on each band whose marks change what its [`Handover`] says.
pub(super) fn crossfaded(now: Vec<SceneLayer>, replaced: Vec<Handover>) -> Vec<SceneLayer> {
    if replaced.is_empty() {
        return now;
    }
    let part = |layer: &SceneLayer, band: FlowRect, opacity: f32| {
        let clip = layer.clip.map_or(band, |own| band.intersect(own));
        clip.is_positive().then(|| {
            let mut layer = SceneLayer {
                clip: Some(clip),
                ..layer.clone()
            };
            if opacity < 1.0 {
                layer.prims.iter_mut().for_each(|prim| prim.fade(opacity));
            }
            layer
        })
    };
    let mut layers = vec![];
    for layer in &now {
        let mut from = f32::NEG_INFINITY;
        for Handover { band, .. } in &replaced {
            let untouched = FlowRect {
                left: from,
                right: band.left,
                ..*band
            };
            layers.extend(part(layer, untouched, 1.0));
            from = band.right;
        }
        let rest = replaced.last().map(|last| FlowRect {
            left: from,
            right: f32::INFINITY,
            ..last.band
        });
        layers.extend(rest.and_then(|rest| part(layer, rest, 1.0)));
    }
    for Handover { band, parts } in &replaced {
        for (drawn, opacity) in parts {
            layers.extend(
                drawn
                    .iter()
                    .filter_map(|layer| part(layer, *band, *opacity)),
            );
        }
    }
    layers
}
