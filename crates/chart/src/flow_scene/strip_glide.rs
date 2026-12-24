//! The current book's strip between frames: a row whose colour changed
//! glides to it from the colour on screen instead of jumping. Paint only:
//! the cells, their read-outs and what a pointer reads are the book's at once.

use std::cell::RefCell;
use std::collections::BTreeMap;

use quantick_appearance::color::PremultipliedRgba;
use quantick_orderflow::grouping::EffectiveGrouping;
use quantick_orderflow::projection::PriceWindow;

/// The share of the way to its colour a row covers each frame: at sixty
/// frames a second 92% of a change shows within 100 ms and all of it within
/// 200 ms; at twenty-five, 66% and 95% within 280 ms.
const STEP: f32 = 0.35;
/// Closer than this on every channel, in bytes, a colour has arrived.
const ARRIVED: f32 = 0.5;
const CLEAR: [f32; 4] = [0.0; 4];

/// A row of the strip: whether it is an ask, so that asks paint over bids
/// as the bands do, and where it stands among the rows read.
pub(super) type RowKey = (bool, u64);
/// What the rows were read on: a glide never crosses a change of either.
pub(super) type Scope = (EffectiveGrouping, Option<PriceWindow>);
/// A row's `(y0, y1)` among the rows read, and its colour.
pub(super) type Painted = ((f64, f64), PremultipliedRgba);

#[derive(Debug, Clone, Copy)]
struct Row {
    /// Premultiplied, in bytes: the colour on screen.
    shown: [f32; 4],
    rows: (f64, f64),
}

#[derive(Debug, Default)]
struct Glide {
    scope: Option<Scope>,
    rows: BTreeMap<RowKey, Row>,
}

/// The colours the strip's rows had on the last frame. The pane keeps one
/// across frames; without one the strip paints each frame's colours as they
/// are.
#[derive(Debug, Default)]
pub struct StripGlide(RefCell<Glide>);

impl StripGlide {
    /// Forget the colours on screen: the strip was not painted this frame,
    /// so the next one it is paints the book as it is.
    pub(super) fn rest(&self) {
        *self.0.borrow_mut() = Glide::default();
    }

    /// This frame's rows: each of `targets` a step closer to its colour from
    /// the one it had, a row no longer among them fading out, a new one
    /// fading in. An update during a glide goes on from the colour on
    /// screen. Rows read on another `scope` than the last frame's (a pan
    /// past the rows read, a zoom, a regrouping) are painted as they are, at
    /// once: only a change of the book glides.
    pub(super) fn step(
        &self,
        scope: Scope,
        targets: impl IntoIterator<Item = (RowKey, Painted)>,
    ) -> Vec<Painted> {
        let mut glide = self.0.borrow_mut();
        let snap = glide.scope != Some(scope);
        if snap {
            glide.rows.clear();
            glide.scope = Some(scope);
        }
        let wanted: BTreeMap<RowKey, ((f64, f64), [f32; 4])> = (targets.into_iter())
            .map(|(key, (rows, colour))| (key, (rows, colour.to_array().map(f32::from))))
            .collect();
        for (&key, &(rows, target)) in &wanted {
            if let Some(row) = glide.rows.get_mut(&key) {
                row.rows = rows;
                continue;
            }
            // A row that changed side goes on from the colour the other
            // side left there, never down through the canvas.
            let other = (!key.0, key.1);
            let left = (!wanted.contains_key(&other))
                .then(|| glide.rows.remove(&other))
                .flatten();
            let shown = match left {
                _ if snap => target,
                Some(left) => left.shown,
                None => CLEAR,
            };
            glide.rows.insert(key, Row { shown, rows });
        }
        glide.rows.retain(|key, row| {
            let target = wanted.get(key).map_or(CLEAR, |wanted| wanted.1);
            for (shown, target) in row.shown.iter_mut().zip(target) {
                *shown += (target - *shown) * STEP;
            }
            let arrived = |(shown, target): (&f32, f32)| (target - shown).abs() < ARRIVED;
            if row.shown.iter().zip(target).all(arrived) {
                row.shown = target;
            }
            wanted.contains_key(key) || row.shown != CLEAR
        });
        (glide.rows.values())
            .map(|row| (row.rows, bytes(row.shown)))
            .collect()
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a blend of two bytes stays in u8 range"
)]
fn bytes(shown: [f32; 4]) -> PremultipliedRgba {
    PremultipliedRgba::from_premultiplied(shown.map(|channel| channel.round() as u8))
}

#[cfg(test)]
#[path = "strip_glide_tests.rs"]
mod strip_glide_tests;
