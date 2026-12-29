//! Headless scene builders for the drawing context bar, its colour/width
//! popovers, the linked-alert clock marker, and the drawing inspector title bar.
//!
//! Coordinates are window points `[left, top, right, bottom]`; the painter
//! blits at the origin.

use quantick_appearance::color::with_opacity;
use quantick_appearance::contrast::ACTIVE_TINT_ALPHA;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use quantick_drawings::alerts::MARK_CHIP_PX;
use quantick_drawings::context_bar::SEPARATOR_WIDTH_PX;
use quantick_drawings::icons;

/// Phosphor icon codepoints painted by the drawing chrome scenes; pinned to
/// `egui_phosphor::regular` by the app's pin tests.
pub const DOTS_SIX_VERTICAL: &str = "\u{EAE2}";

/// Context bar separator inset from the bar's top and bottom edges.
pub const SEPARATOR_INSET_Y_PX: f32 = 8.0;
/// Context bar grip glyph font size.
pub const GRIP_GLYPH_PX: f32 = 14.0;
/// Side of the colour swatch painted inside its 32 px slot.
pub const SWATCH_SIDE_PX: f32 = 20.0;
/// Corner radius of a colour swatch.
pub const SWATCH_RADIUS_PX: f32 = 4.0;
/// Gap between a palette swatch and the ring that marks it selected.
pub const SELECTED_RING_GAP_PX: f32 = 1.5;
/// Corner radius of the selected-swatch ring.
pub const SELECTED_RING_RADIUS_PX: f32 = 5.0;
/// Length of the stroke preview painted inside the width slot.
pub const WIDTH_PREVIEW_LEN_PX: f32 = 18.0;
/// Horizontal inset for width-popover row previews and labels.
pub const WIDTH_ROW_PAD_X_PX: f32 = 8.0;
/// Label font size in the width popover.
pub const WIDTH_ROW_LABEL_PX: f32 = 11.0;
/// Corner radius of a width-popover row highlight.
pub const WIDTH_ROW_RADIUS_PX: f32 = 4.0;
/// Linked-alert clock glyph size on the selected drawing.
pub const ALERT_MARKER_PX: f32 = 14.0;
/// Corner radius of the chip under it.
pub const ALERT_CHIP_RADIUS_PX: f32 = 4.0;
/// Inspector title bar horizontal metrics and font sizes.
pub const INSPECTOR_TITLE_PAD_X_PX: f32 = 2.0;
pub const INSPECTOR_TITLE_TEXT_X_PX: f32 = 18.0;
pub const INSPECTOR_TITLE_GRIP_GLYPH_PX: f32 = 14.0;
pub const INSPECTOR_TITLE_TEXT_PX: f32 = 13.0;

fn centre([left, top, right, bottom]: [f32; 4]) -> [f32; 2] {
    [(left + right) * 0.5, (top + bottom) * 0.5]
}

fn active_tint(theme: &ResolvedTheme) -> Ink {
    Ink::Rgba(with_opacity(theme.color(Token::Accent), ACTIVE_TINT_ALPHA))
}

/// The drag grip on the drawing context bar.
#[must_use]
pub fn bar_grip(rect: [f32; 4], hovered: bool) -> ScenePrim {
    let ink = if hovered {
        Token::TextMuted
    } else {
        Token::TextFaint
    };
    ScenePrim::Text(TextRun {
        at: centre(rect),
        text: DOTS_SIX_VERTICAL.to_owned(),
        ink: ink.into(),
        align: Align::Centre,
        font: FontRole::Body,
        size: GRIP_GLYPH_PX,
    })
}

/// A vertical separator hairline inside the drawing context bar.
#[must_use]
pub fn bar_separator(rect @ [_, top, _, bottom]: [f32; 4]) -> ScenePrim {
    let cx = centre(rect)[0];
    ScenePrim::Segment(
        [
            [cx, top + SEPARATOR_INSET_Y_PX],
            [cx, bottom - SEPARATOR_INSET_Y_PX],
        ],
        Stroke {
            width: SEPARATOR_WIDTH_PX,
            ink: Token::Border.into(),
        },
    )
}

/// A colour swatch centred inside a context-bar slot, with a 1 px border.
#[must_use]
pub fn swatch_slot(rect: [f32; 4], swatch: PremultipliedRgba) -> Vec<ScenePrim> {
    let [cx, cy] = centre(rect);
    let half = SWATCH_SIDE_PX * 0.5;
    let box_rect = [cx - half, cy - half, cx + half, cy + half];
    vec![
        ScenePrim::Rect(box_rect, SWATCH_RADIUS_PX, Ink::Rgba(swatch)),
        ScenePrim::RectStroke(
            box_rect,
            SWATCH_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: Token::Border.into(),
            },
        ),
    ]
}

/// The line-width preview stroke inside the context bar's width slot.
#[must_use]
pub fn width_slot(rect: [f32; 4], width_px: f32, hovered: bool) -> ScenePrim {
    let [cx, cy] = centre(rect);
    let half = WIDTH_PREVIEW_LEN_PX * 0.5;
    let ink = if hovered {
        Token::TextPrimary
    } else {
        Token::TextMuted
    };
    ScenePrim::Segment(
        [[cx - half, cy], [cx + half, cy]],
        Stroke {
            width: width_px,
            ink: ink.into(),
        },
    )
}

/// One colour swatch in the colour popover, with an outer selection ring or a
/// hover outline.
#[must_use]
pub fn palette_swatch(
    rect @ [left, top, right, bottom]: [f32; 4],
    swatch: PremultipliedRgba,
    selected: bool,
    hovered: bool,
) -> Vec<ScenePrim> {
    let mut prims = vec![ScenePrim::Rect(rect, SWATCH_RADIUS_PX, Ink::Rgba(swatch))];
    if selected {
        let ring = [
            left - SELECTED_RING_GAP_PX,
            top - SELECTED_RING_GAP_PX,
            right + SELECTED_RING_GAP_PX,
            bottom + SELECTED_RING_GAP_PX,
        ];
        prims.push(ScenePrim::RectStroke(
            ring,
            SELECTED_RING_RADIUS_PX,
            Stroke {
                width: 2.0,
                ink: Token::TextPrimary.into(),
            },
        ));
    } else if hovered {
        prims.push(ScenePrim::RectStroke(
            rect,
            SWATCH_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: Token::TextMuted.into(),
            },
        ));
    }
    prims
}

/// One row of the width popover: optional active/hover backdrop, a stroke
/// preview on the left, and the width label on the right.
#[must_use]
pub fn width_popover_row(
    rect @ [left, _, right, _]: [f32; 4],
    width_px: f32,
    label: &str,
    active: bool,
    hovered: bool,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    if active {
        prims.push(ScenePrim::Rect(
            rect,
            WIDTH_ROW_RADIUS_PX,
            active_tint(theme),
        ));
    } else if hovered {
        prims.push(ScenePrim::Rect(
            rect,
            WIDTH_ROW_RADIUS_PX,
            Token::HoverFill.into(),
        ));
    }
    let ink = if active {
        Token::Accent
    } else {
        Token::TextMuted
    };
    let mid_y = centre(rect)[1];
    prims.push(ScenePrim::Segment(
        [
            [left + WIDTH_ROW_PAD_X_PX, mid_y],
            [
                left + WIDTH_ROW_PAD_X_PX + WIDTH_PREVIEW_LEN_PX * 2.0,
                mid_y,
            ],
        ],
        Stroke {
            width: width_px,
            ink: ink.into(),
        },
    ));
    prims.push(ScenePrim::Text(TextRun {
        at: [right - WIDTH_ROW_PAD_X_PX, mid_y],
        text: label.to_owned(),
        ink: Token::TextFaint.into(),
        align: Align::Right,
        font: FontRole::Body,
        size: WIDTH_ROW_LABEL_PX,
    }));
    prims
}

/// The alarm clock on its chip, centred where the selected drawing places it,
/// when alerts are linked to it. The glyph comes from a fallback font, so it
/// is centred on its ink rather than on its line box.
#[must_use]
pub fn alert_marker([x, y]: [f32; 2], ink: Ink) -> [ScenePrim; 3] {
    let half = MARK_CHIP_PX * 0.5;
    let chip = [x - half, y - half, x + half, y + half];
    [
        ScenePrim::Rect(chip, ALERT_CHIP_RADIUS_PX, Token::Chrome.into()),
        ScenePrim::RectStroke(
            chip,
            ALERT_CHIP_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: Token::Border.into(),
            },
        ),
        ScenePrim::Text(TextRun {
            at: [x, y],
            text: icons::ALARM.to_owned(),
            ink,
            align: Align::InkCentre,
            font: FontRole::Body,
            size: ALERT_MARKER_PX,
        }),
    ]
}

/// The drawing inspector's title bar: optional drag grip (when floating) and
/// the title text.
#[must_use]
pub fn inspector_title(
    bar_rect @ [left, _, _, _]: [f32; 4],
    title: &str,
    floating: bool,
) -> Vec<ScenePrim> {
    let mid_y = centre(bar_rect)[1];
    let mut prims = Vec::with_capacity(2);
    if floating {
        prims.push(ScenePrim::Text(TextRun {
            at: [left + INSPECTOR_TITLE_PAD_X_PX, mid_y],
            text: DOTS_SIX_VERTICAL.to_owned(),
            ink: Token::TextFaint.into(),
            align: Align::Left,
            font: FontRole::Body,
            size: INSPECTOR_TITLE_GRIP_GLYPH_PX,
        }));
    }
    let title_x = if floating {
        INSPECTOR_TITLE_TEXT_X_PX
    } else {
        INSPECTOR_TITLE_PAD_X_PX
    };
    prims.push(ScenePrim::Text(TextRun {
        at: [left + title_x, mid_y],
        text: title.to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::Left,
        font: FontRole::Body,
        size: INSPECTOR_TITLE_TEXT_PX,
    }));
    prims
}

#[cfg(test)]
#[path = "scene_tests.rs"]
mod tests;
