//! Headless paint lists for chrome controls shared across the toolbar,
//! add-to-canvas menu, icon buttons, layout strip and feed-notice popup.
//!
//! Coordinates are window points and rectangles `[left, top, right, bottom]`;
//! the painter blits at the origin. Colours stay [`Ink::Token`] where the
//! theme owns them and [`Ink::Rgba`] where a control fixes its own contrast.

use crate::chrome_scene::{centre, centred, shrunk};
use crate::color::{RgbaExt, WHITE};
use crate::scene::{Align, FixedFont, FixedRun, Ink, ScenePrim, Stroke, TextMeasure};
use crate::{FontFamily, FontRole, PremultipliedRgba, Token, Typography};

/// Size of the toolbar's `+` add-to-canvas button, in points.
pub const ADD_BUTTON_PX: f32 = 30.0;
/// Width of the add-to-canvas menu, in points.
pub const ADD_MENU_PX: f32 = 280.0;
/// Height of one add-to-canvas row, in points.
pub const ADD_ROW_PX: f32 = 44.0;
/// Size of one add-to-canvas row's miniature, in points.
pub const ADD_MINIATURE_PX: [f32; 2] = [40.0, 28.0];
/// The `+` outline in Light: a medium-grey border on white.
const ADD_LIGHT_EDGE: PremultipliedRgba = PremultipliedRgba::from_rgb(0x7C, 0x7C, 0x7C);
const BLACK: PremultipliedRgba = PremultipliedRgba::from_rgb(0, 0, 0);

/// Corner radius of an icon button's hover/active backdrop and focus ring.
pub const ICON_CORNER_RADIUS: f32 = 4.0;
/// Thickness of the accent bar hugging an armed icon button's outer edge.
pub const ACTIVE_MARKER_WIDTH_PX: f32 = 2.0;
/// Inset of the accent bar from both ends of the button edge it hugs.
pub const ACTIVE_MARKER_INSET_PX: f32 = 6.0;
/// Stroke width of an icon button's keyboard-focus ring.
pub const FOCUS_RING_WIDTH_PX: f32 = 1.5;
/// Stroke width of a vector icon, matching a Phosphor regular glyph.
pub const ICON_STROKE_WIDTH_PX: f32 = 1.4;
/// Radius of a vector icon's anchor dot, as a fraction of the glyph box.
pub const ICON_DOT_RADIUS_RATIO: f32 = 1.9 / 18.0;

/// Layout strip tab geometry and tint constants.
pub const LAYOUT_TAB_PAD_X_PX: f32 = 10.0;
pub const LAYOUT_TAB_RADIUS_PX: f32 = 3.0;
pub const LAYOUT_ACTIVE_RULE_PX: f32 = 1.5;
pub const LAYOUT_LABEL_SIZE_PX: f32 = 11.5;
pub const LAYOUT_ACTIVE_TAB_BRIGHTNESS: f32 = 1.6;
pub const LAYOUT_HOVER_TAB_BRIGHTNESS: f32 = 1.3;
pub const LAYOUT_TAB_INSET_Y_PX: f32 = 2.0;
pub const LAYOUT_RULE_INSET_X_PX: f32 = 2.0;

/// Feed-notice popup geometry constants.
pub const FEED_PAD_PX: f32 = 14.0;
pub const FEED_LINE_GAP_PX: f32 = 6.0;
pub const FEED_DOT_DIAMETER_PX: f32 = 8.0;
pub const FEED_DOT_GAP_PX: f32 = 8.0;
pub const FEED_HEADLINE_PT: f32 = 14.0;
pub const FEED_STEP_PT: f32 = 12.0;
pub const FEED_CAPTION_PT: f32 = 11.0;
pub const FEED_CORNER_RADIUS_PX: f32 = 6.0;
pub const FEED_CAPTION_GAP_PX: f32 = 6.0;

fn proportional(size: f32) -> FixedFont {
    FixedFont {
        family: FontFamily::Proportional,
        size,
        bold: false,
        italic: false,
    }
}

fn body_fixed(typography: &Typography, pt: f32) -> FixedFont {
    let spec = typography.at_size(FontRole::Body, pt);
    FixedFont {
        family: spec.family,
        size: spec.size,
        bold: false,
        italic: false,
    }
}

/// A full-height toolbar group separator.
#[must_use]
pub fn toolbar_separator(rect: [f32; 4]) -> ScenePrim {
    ScenePrim::Rect(rect, 0.0, Token::Border.into())
}

/// The venue-letter badge inside the toolbar's market button.
#[must_use]
pub fn market_chip(rect: [f32; 4], chip: char) -> Vec<ScenePrim> {
    let edge = Stroke {
        width: 1.0,
        ink: Token::Border.into(),
    };
    vec![
        ScenePrim::OutlinedRect(rect, 4.0, Token::Inset.into(), edge),
        ScenePrim::FixedText(FixedRun {
            at: centre(rect),
            text: chip.to_string(),
            ink: Token::TextMuted.into(),
            align: Align::Centre,
            font: proportional(9.5),
            wrap: None,
        }),
    ]
}

/// The toolbar's `+` add-to-canvas button: accent-filled in Dark, outlined
/// white in Light, dimmed slightly while hovered or open; `tint` overrides
/// the border when the workspace wears a colour.
#[must_use]
pub fn add_button(
    rect: [f32; 4],
    dark: bool,
    lit: bool,
    tint: Option<Stroke>,
    plus: &str,
) -> Vec<ScenePrim> {
    let (fill, default_edge, ink) = if dark {
        let fill = if lit {
            Ink::Token(Token::Accent, 0.85)
        } else {
            Token::Accent.into()
        };
        (fill, None, Token::Canvas.into())
    } else {
        let fill = if lit {
            Ink::Rgba(WHITE.gamma_multiply(0.85))
        } else {
            Ink::Rgba(WHITE)
        };
        let edge = Stroke {
            width: 1.0,
            ink: Ink::Rgba(ADD_LIGHT_EDGE),
        };
        (fill, Some(edge), Ink::Rgba(BLACK))
    };
    let edge = tint.or(default_edge);
    vec![
        ScenePrim::Plate(rect, [4.0; 4], fill, edge),
        ScenePrim::FixedText(FixedRun {
            at: centre(rect),
            text: plus.to_owned(),
            ink,
            align: Align::Centre,
            font: proportional(17.0),
            wrap: None,
        }),
    ]
}

/// One row of the ADD TO CANVAS menu: optional hover fill, miniature box with
/// icon glyph, title and subtitle; dimmed to 45% when unavailable.
#[must_use]
pub fn add_row(
    rect: [f32; 4],
    icon: &str,
    title: &str,
    line: &str,
    ready: bool,
    hovered: bool,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(5);
    if ready && hovered {
        prims.push(ScenePrim::Rect(rect, 4.0, Token::HoverFill.into()));
    }
    let fade = if ready { 1.0 } else { 0.45 };
    let mini_left = rect[0] + 6.0;
    let mini_top = rect[1] + (ADD_ROW_PX - ADD_MINIATURE_PX[1]) / 2.0;
    let mini = [
        mini_left,
        mini_top,
        mini_left + ADD_MINIATURE_PX[0],
        mini_top + ADD_MINIATURE_PX[1],
    ];
    let edge = Stroke {
        width: 1.0,
        ink: Token::Border.into(),
    };
    prims.push(ScenePrim::OutlinedRect(
        mini,
        3.0,
        Token::Chrome.into(),
        edge,
    ));
    prims.push(ScenePrim::FixedText(FixedRun {
        at: centre(mini),
        text: icon.to_owned(),
        ink: Ink::Token(Token::Accent, fade),
        align: Align::Centre,
        font: proportional(16.0),
        wrap: None,
    }));
    let left = mini[2] + 10.0;
    let mid_y = centre(rect)[1];
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [left, mid_y - 1.0],
        text: title.to_owned(),
        ink: Ink::Token(Token::TextPrimary, fade),
        align: Align::BottomLeft,
        font: proportional(13.0),
        wrap: None,
    }));
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [left, mid_y + 1.0],
        text: line.to_owned(),
        ink: Ink::Token(Token::TextMuted, fade),
        align: Align::TopLeft,
        font: proportional(11.0),
        wrap: None,
    }));
    prims
}

/// Which outer edge of an icon button the active marker hugs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkerEdge {
    Left,
    Top,
    Bottom,
}

impl MarkerEdge {
    /// The marker bar for a button `rect`, inset from both ends so the bar
    /// floats rather than touching the corners.
    #[must_use]
    pub fn bar(self, [left, top, right, bottom]: [f32; 4]) -> [f32; 4] {
        let inset = ACTIVE_MARKER_INSET_PX;
        let width = ACTIVE_MARKER_WIDTH_PX;
        match self {
            Self::Left => [left, top + inset, left + width, bottom - inset],
            Self::Top => [left + inset, top, right - inset, top + width],
            Self::Bottom => [left + inset, bottom - width, right - inset, bottom],
        }
    }
}

/// What sits at the centre of an icon button: either a single Phosphor glyph
/// or a registry vector icon (polylines, anchor dots and optional letter).
#[derive(Debug, Clone, Copy)]
pub enum IconGlyph<'a> {
    Glyph {
        text: &'a str,
        size: f32,
    },
    Vector {
        box_size: f32,
        strokes: &'a [&'a [(f32, f32)]],
        dots: &'a [(f32, f32)],
        letter: Option<(&'a str, (f32, f32), f32)>,
    },
}

/// Paint list for a vector icon: unit-square polylines scaled into `rect`,
/// anchor dots over them, and the disambiguating letter last.
#[must_use]
pub fn vector_icon(
    rect: [f32; 4],
    strokes: &[&[(f32, f32)]],
    dots: &[(f32, f32)],
    letter: Option<(&str, (f32, f32), f32)>,
    ink: Ink,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let (width, height) = (right - left, bottom - top);
    let at = |(x, y): (f32, f32)| [left + x * width, top + y * height];
    let stroke = Stroke {
        width: ICON_STROKE_WIDTH_PX,
        ink,
    };
    let mut prims = Vec::with_capacity(strokes.len() + dots.len() + usize::from(letter.is_some()));
    for polyline in strokes {
        let points: Vec<[f32; 2]> = polyline.iter().copied().map(at).collect();
        prims.push(ScenePrim::Line(points, stroke));
    }
    let radius = height * ICON_DOT_RADIUS_RATIO;
    for &dot in dots {
        prims.push(ScenePrim::Circle(at(dot), radius, ink));
    }
    if let Some((text, pos, ratio)) = letter {
        prims.push(ScenePrim::FixedText(FixedRun {
            at: at(pos),
            text: text.to_owned(),
            ink,
            align: Align::Centre,
            font: proportional(height * ratio),
            wrap: None,
        }));
    }
    prims
}

/// Paint list for one chrome icon button: optional backdrop fill, glyph or
/// vector icon, optional active edge marker and optional keyboard focus ring.
#[must_use]
pub fn icon_button(
    rect: [f32; 4],
    fill: Option<Ink>,
    glyph: IconGlyph<'_>,
    ink: Ink,
    active_marker: Option<(MarkerEdge, Ink)>,
    focus_ring: Option<Ink>,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    if let Some(fill) = fill {
        prims.push(ScenePrim::Rect(rect, ICON_CORNER_RADIUS, fill));
    }
    match glyph {
        IconGlyph::Glyph { text, size } => {
            prims.push(ScenePrim::FixedText(FixedRun {
                at: centre(rect),
                text: text.to_owned(),
                ink,
                align: Align::Centre,
                font: proportional(size),
                wrap: None,
            }));
        }
        IconGlyph::Vector {
            box_size,
            strokes,
            dots,
            letter,
        } => {
            let box_rect = centred(centre(rect), [box_size, box_size]);
            prims.extend(vector_icon(box_rect, strokes, dots, letter, ink));
        }
    }
    if let Some((edge, accent)) = active_marker {
        prims.push(ScenePrim::Rect(edge.bar(rect), 1.0, accent));
    }
    if let Some(accent) = focus_ring {
        prims.push(ScenePrim::RectStroke(
            shrunk(rect, [1.0, 1.0]),
            ICON_CORNER_RADIUS,
            Stroke {
                width: FOCUS_RING_WIDTH_PX,
                ink: accent,
            },
        ));
    }
    prims
}

/// Background fill and top rule of the pane-local layout strip.
#[must_use]
pub fn layout_strip_chrome(rect: [f32; 4]) -> Vec<ScenePrim> {
    let [left, top, right, _] = rect;
    vec![
        ScenePrim::Rect(rect, 0.0, Token::Chrome.into()),
        ScenePrim::Segment(
            [[left, top], [right, top]],
            Stroke {
                width: 1.0,
                ink: Token::Border.into(),
            },
        ),
    ]
}

/// Width of one layout-strip tab for `name`, including horizontal padding.
#[must_use]
pub fn layout_tab_width(name: &str, measure: &dyn TextMeasure) -> f32 {
    measure.measure(name, FontRole::Body, LAYOUT_LABEL_SIZE_PX)[0] + 2.0 * LAYOUT_TAB_PAD_X_PX
}

/// One tab of the layout strip: active/hover backdrop, label and active rule.
#[must_use]
pub fn layout_strip_tab(
    rect: [f32; 4],
    label: &str,
    active: bool,
    hovered: bool,
) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(3);
    if active || hovered {
        let brightness = if active {
            LAYOUT_ACTIVE_TAB_BRIGHTNESS
        } else {
            LAYOUT_HOVER_TAB_BRIGHTNESS
        };
        prims.push(ScenePrim::Rect(
            shrunk(rect, [0.0, LAYOUT_TAB_INSET_Y_PX]),
            LAYOUT_TAB_RADIUS_PX,
            Ink::Token(Token::Chrome, brightness),
        ));
    }
    let ink = if active {
        Token::TextPrimary
    } else {
        Token::TextMuted
    };
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [rect[0] + LAYOUT_TAB_PAD_X_PX, centre(rect)[1]],
        text: label.to_owned(),
        ink: ink.into(),
        align: Align::Left,
        font: proportional(LAYOUT_LABEL_SIZE_PX),
        wrap: None,
    }));
    if active {
        let [left, _, right, bottom] = rect;
        prims.push(ScenePrim::Rect(
            [
                left + LAYOUT_RULE_INSET_X_PX,
                bottom - LAYOUT_ACTIVE_RULE_PX,
                right - LAYOUT_RULE_INSET_X_PX,
                bottom,
            ],
            0.0,
            Token::Accent.into(),
        ));
    }
    prims
}

/// Layout inputs for the feed-notice popup's painted chrome and wrapped copy.
#[derive(Debug, Clone, Copy)]
pub struct FeedPopup<'a> {
    pub popup: [f32; 4],
    pub accent: Ink,
    pub text_width: f32,
    pub headline: &'a str,
    pub headline_height: f32,
    pub step: Option<&'a str>,
    pub caption: &'a str,
    pub primary_bottom: f32,
}

/// Paint list for the feed-notice popup: chrome fill, severity border, leading
/// dot, wrapped headline, optional wrapped next step and wrapped caption.
#[must_use]
pub fn feed_popup(spec: &FeedPopup<'_>, typography: &Typography) -> Vec<ScenePrim> {
    let [left, top, _, _] = spec.popup;
    let text_left = left + FEED_PAD_PX + FEED_DOT_DIAMETER_PX + FEED_DOT_GAP_PX;
    let headline_top = top + FEED_PAD_PX;
    let mut prims = Vec::with_capacity(6);
    prims.push(ScenePrim::Rect(
        spec.popup,
        FEED_CORNER_RADIUS_PX,
        Token::Chrome.into(),
    ));
    prims.push(ScenePrim::RectStroke(
        spec.popup,
        FEED_CORNER_RADIUS_PX,
        Stroke {
            width: 1.0,
            ink: spec.accent,
        },
    ));
    prims.push(ScenePrim::Circle(
        [
            left + FEED_PAD_PX + FEED_DOT_DIAMETER_PX / 2.0,
            headline_top + FEED_HEADLINE_PT / 2.0,
        ],
        FEED_DOT_DIAMETER_PX / 2.0,
        spec.accent,
    ));
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [text_left, headline_top],
        text: spec.headline.to_owned(),
        ink: Token::TextPrimary.into(),
        align: Align::TopLeft,
        font: body_fixed(typography, FEED_HEADLINE_PT),
        wrap: Some(spec.text_width),
    }));
    if let Some(step) = spec.step {
        prims.push(ScenePrim::FixedText(FixedRun {
            at: [
                text_left,
                headline_top + spec.headline_height + FEED_LINE_GAP_PX,
            ],
            text: step.to_owned(),
            ink: Token::TextMuted.into(),
            align: Align::TopLeft,
            font: body_fixed(typography, FEED_STEP_PT),
            wrap: Some(spec.text_width),
        }));
    }
    prims.push(ScenePrim::FixedText(FixedRun {
        at: [text_left, spec.primary_bottom + FEED_CAPTION_GAP_PX],
        text: spec.caption.to_owned(),
        ink: Token::TextFaint.into(),
        align: Align::TopLeft,
        font: body_fixed(typography, FEED_CAPTION_PT),
        wrap: Some(spec.text_width),
    }));
    prims
}

#[cfg(test)]
#[path = "chrome_widgets_tests.rs"]
mod tests;
