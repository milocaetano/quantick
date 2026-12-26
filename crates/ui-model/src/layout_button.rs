//! The button naming a chart's layout, at its pane's bottom-left: the maximize
//! button's twin across the time row, on the same plate, with the footprint's
//! warning mark beside it. Where both stand, how much of the name fits and how each
//! state looks, in window points; the window measures, paints and presses.
use quantick_appearance::chrome_widgets::LAYOUT_LABEL_SIZE_PX;
use quantick_appearance::scene::{Align, FixedRun, ScenePrim, TextMeasure};
use quantick_appearance::{FontRole, Token};
use quantick_chart::geometry::PixelRect;
use quantick_chart::pane_bands::{LIVE_CHIP_MARGIN_PX, LIVE_CHIP_WIDTH_PX};
use quantick_chart::price_tag::{ROW_PLATE_PX, TAG_EDGE_PX, row_plate};

use crate::pane_menu_scene::{
    BRACKETS_PX, PLATE_WIDTH_PX, even, fixed_proportional, hover_edge, plate,
};

/// The most of its pane the button takes, and the most it ever is wide.
const MOST_OF_PANE: f32 = 0.4;
const MOST_PX: f32 = 140.0;
/// A pane narrower than this shows the icon alone.
const NAMED_FROM_PX: f32 = 160.0;
/// The fewest letters a cut name keeps.
const LEAST_LETTERS: usize = 3;
/// The name stands this far into the icon's cell, whose glyph leaves air there,
/// and this far from the plate's end.
const NAME_OVERLAP_PX: f32 = 1.5;
const NAME_PAD_PX: f32 = 7.0;
/// Between the button, its mark and the row's other words.
const GAP_PX: f32 = 4.0;
/// In from the plot's corner, where there is no time row.
const PLOT_INSET_PX: f32 = 4.0;

/// A chart's foot, as it was drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Foot {
    pub pane: PixelRect,
    /// The candles' plot.
    pub plot: PixelRect,
    /// The candles' part of the time row.
    pub time: Option<PixelRect>,
    /// Where that part is free to: the last price's chip, or its own end.
    pub free_to: f32,
}

/// The layout button of one chart.
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutButton {
    /// `[left, top, right, bottom]`, all of it pressed.
    pub rect: [f32; 4],
    /// The name as it fits, `None` where only the icon does.
    pub name: Option<String>,
    /// Some of the name is not written.
    pub cut: bool,
    /// The warning mark's plate.
    pub mark: Option<[f32; 4]>,
    scale: f32,
}

impl LayoutButton {
    /// The button of a layout called `name` at `foot`, a warning mark after it
    /// where `marked`, on whole device pixels, `scale` of them to a point.
    /// `font_scale` is the theme's scale of [`FontRole::Body`].
    #[must_use]
    pub fn at(
        foot: Foot,
        name: &str,
        marked: bool,
        (scale, font_scale): (f32, f32),
        measure: &dyn TextMeasure,
    ) -> Self {
        let px = |points: f32| (points * scale).round();
        let pane = foot.pane;
        let ([top, bottom], left) = if let Some(time) = foot.time {
            let row = row_plate([time.top, pane.bottom], scale);
            (row, px(pane.left + TAG_EDGE_PX))
        } else {
            let bottom = px(foot.plot.bottom - PLOT_INSET_PX);
            let top = bottom - px(ROW_PLATE_PX);
            ([top, bottom], px(foot.plot.left + PLOT_INSET_PX))
        };
        let cell = even(px(PLATE_WIDTH_PX), bottom - top);
        let around = NAME_PAD_PX - NAME_OVERLAP_PX;
        let wide = pane.right - pane.left;
        let most = (wide * MOST_OF_PANE).min(MOST_PX);
        // The candles' jump-to-live chip ends their part of the row.
        let live = LIVE_CHIP_WIDTH_PX + 2.0 * LIVE_CHIP_MARGIN_PX;
        let own = foot.time.filter(|time| time.right - time.left >= 1.0);
        let beside = if marked {
            GAP_PX + (bottom - top) / scale
        } else {
            0.0
        };
        let kept = live + beside + GAP_PX;
        let free = own.map_or(most, |_| foot.free_to - kept - left / scale);
        let room = most.min(free) - cell / scale - around;
        let width = |text: &str| {
            measure.measure(text, FontRole::Body, LAYOUT_LABEL_SIZE_PX / font_scale)[0]
        };
        let shown = (wide >= NAMED_FROM_PX).then(|| fitted(name, room, &width));
        let shown = shown.flatten();
        let named = (shown.as_deref()).map_or(0.0, |text| ((width(text) + around) * scale).ceil());
        let right = left + cell + named;
        let points = |at: [f32; 4]| at.map(|edge| edge / scale);
        let mark = square(right + px(GAP_PX), [top, bottom]);
        Self {
            rect: points([left, top, right, bottom]),
            cut: shown.as_deref().unwrap_or_default() != name,
            name: shown,
            mark: marked.then(|| points(mark)),
            scale,
        }
    }

    /// Where a press is the button's.
    #[must_use]
    pub fn pressed(&self) -> PixelRect {
        let [left, top, right, bottom] = self.rect;
        PixelRect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The button and its mark in one rectangle.
    #[must_use]
    pub fn bounds(&self) -> [f32; 4] {
        let [left, top, right, bottom] = self.rect;
        let right = self.mark.map_or(right, |mark| mark[2]);
        [left, top, right, bottom]
    }

    /// How much of the row it takes from the left edge of `pane`.
    #[must_use]
    pub fn takes(&self, pane: PixelRect) -> f32 {
        self.bounds()[2] + GAP_PX - pane.left
    }

    /// What the pointer reads on it: `hint`, under the whole name where it is cut.
    #[must_use]
    pub fn hover_text(&self, name: &str, hint: &str) -> String {
        if self.cut {
            format!("{name}\n{hint}")
        } else {
            hint.to_owned()
        }
    }

    /// The plate, the `icon` and the name: edged at rest, so it reads as a button
    /// with no pointer near, edged in the accent under the pointer, filled while
    /// `lit`, pressed or its strip open.
    #[must_use]
    pub fn prims(&self, hovered: bool, lit: bool, icon: &str) -> Vec<ScenePrim> {
        let at = self.rect.map(|edge| (edge * self.scale).round());
        let edge = if hovered {
            hover_edge(self.scale)
        } else {
            (1.0, Token::TextMuted)
        };
        let (mut prims, ink) = plate(at, Some(edge), lit, self.scale);
        let [left, top, _, bottom] = self.rect;
        let y = f32::midpoint(top, bottom);
        let cell = even((PLATE_WIDTH_PX * self.scale).round(), at[3] - at[1]) / self.scale;
        prims.push(glyph([left + cell / 2.0, y], icon, ink));
        prims.extend(self.name.as_ref().map(|name| {
            ScenePrim::FixedText(FixedRun {
                at: [left + cell - NAME_OVERLAP_PX, y],
                text: name.clone(),
                ink: ink.into(),
                align: Align::Left,
                font: fixed_proportional(LAYOUT_LABEL_SIZE_PX),
                wrap: None,
            })
        }));
        prims
    }

    /// The warning mark: the same plate without an edge, for it is no button.
    #[must_use]
    pub fn mark_prims(&self, icon: &str) -> Vec<ScenePrim> {
        let Some(mark) = self.mark else {
            return Vec::new();
        };
        let at = mark.map(|edge| (edge * self.scale).round());
        let (mut prims, _) = plate(at, None, false, self.scale);
        let middle = [
            f32::midpoint(mark[0], mark[2]),
            f32::midpoint(mark[1], mark[3]),
        ];
        prims.push(glyph(middle, icon, Token::Amber));
        prims
    }
}

/// The square plate as tall as `[top, bottom]` that starts at `left`.
fn square(left: f32, [top, bottom]: [f32; 2]) -> [f32; 4] {
    [left, top, left + bottom - top, bottom]
}

fn glyph(at: [f32; 2], icon: &str, ink: Token) -> ScenePrim {
    ScenePrim::FixedText(FixedRun {
        at,
        text: icon.to_owned(),
        ink: ink.into(),
        align: Align::Centre,
        font: fixed_proportional(BRACKETS_PX),
        wrap: None,
    })
}

/// `name` whole in `room`, or its longest start that leaves room for "…"; `None`
/// where fewer than [`LEAST_LETTERS`] do, which name nothing.
fn fitted(name: &str, room: f32, width: &dyn Fn(&str) -> f32) -> Option<String> {
    if name.is_empty() || width(name) <= room {
        return (!name.is_empty()).then(|| name.to_owned());
    }
    let ends = name.char_indices().map(|(at, _)| at).skip(LEAST_LETTERS);
    let cuts: Vec<String> = ends
        .map(|end| format!("{}…", name[..end].trim_end()))
        .collect();
    cuts.into_iter().rev().find(|cut| width(cut) <= room)
}

#[cfg(test)]
#[path = "layout_button_tests.rs"]
mod tests;
