//! The pane strip's hit rects and disclosure glyphs: where the header and the
//! open/close square sit, shared by the paint and the input pass so the glyph
//! and the thing you can click are the same square.

use eframe::egui;
use eframe::egui::Rect;
use egui_phosphor::regular as icons;
use quantick_ui_model::pane::PANE_DIVIDER_HANDLE_PX;

/// Marks a collapsed pane: a closed disclosure, pointing the way it opens.
///
/// From the bundled Phosphor font, like every other glyph in the chrome. The
/// Unicode geometric triangles (`▸`, `▾`) are *not* in it and drew as
/// tofu boxes — a visual capture caught it, which is exactly what one is for.
pub(crate) const COLLAPSED_CHEVRON: &str = icons::CARET_RIGHT;
/// Marks an expanded pane: an open disclosure, pointing the way it closes.
pub(crate) const EXPANDED_CHEVRON: &str = icons::CARET_DOWN;
/// Side of the square at a pane's top-left corner that toggles it open or
/// shut. Bigger than the glyph it holds, because a control you have to aim at
/// is a control a trader does not use mid-tape.
pub(crate) const PANE_DISCLOSURE_PX: f32 = 18.0;

/// The square at a pane's top-left that opens or closes it.
///
/// Shared by the paint and the input pass so the glyph and the thing you can
/// click are the same square — a hit box computed twice is a hit box that
/// drifts. For a collapsed pane the whole strip is the target instead: a
/// one-row band has no room to aim inside, and it has nothing else to click.
#[must_use]
pub(crate) fn pane_disclosure_rect(band: Rect, collapsed: bool) -> Rect {
    if collapsed {
        return band;
    }
    Rect::from_min_size(
        band.left_top(),
        egui::vec2(
            PANE_DISCLOSURE_PX.min(band.width()),
            PANE_DISCLOSURE_PX.min(band.height()),
        ),
    )
}

/// The band over a pane's `top` edge, across the whole `chart`: the resize
/// handle under the candles, and pixels no order, line or menu takes anywhere.
#[must_use]
pub(crate) fn pane_divider_rect(chart: Rect, top: f32) -> Rect {
    let band = top - PANE_DIVIDER_HANDLE_PX..=top + PANE_DIVIDER_HANDLE_PX;
    Rect::from_x_y_ranges(chart.x_range(), band)
}

/// The row along a pane's top that carries its name and its live value — the
/// pane's title bar, and the handle its settings open from.
///
/// A geometric division rather than a measured one: the title is painted in
/// the paint pass and the gesture is read in the input pass, so a hit box cut
/// to the text would be a frame behind the text it claims to cover, and would
/// change size as an indicator retitled itself (`EMA(9)` → `EMA(200)`). The
/// whole row is the target instead, which is also what makes it findable —
/// a trader aims at the header, not at a word.
///
/// The disclosure square is carved out on the left: that corner already means
/// "open/close this pane", and one rect must mean one thing. Empty for a
/// collapsed pane, whose whole strip *is* the disclosure and which therefore
/// reads its double click from there.
#[must_use]
pub(crate) fn pane_header_rect(band: Rect, collapsed: bool, height: f32) -> Rect {
    if collapsed {
        return Rect::NOTHING;
    }
    let disclosure = pane_disclosure_rect(band, collapsed);
    let left = disclosure.right().min(band.right());
    Rect::from_min_max(
        egui::pos2(left, band.top()),
        egui::pos2(band.right(), (band.top() + height).min(band.bottom())),
    )
}
