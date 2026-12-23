//! The window chrome's own marks as paint lists: the title bar's window
//! buttons, the agent pill's outline and the menu button's press, a floating
//! chart's frame, the status bar's lead and the toolbar's discipline lamp.
//!
//! Coordinates are the window's own and rectangles `[left, top, right,
//! bottom]`; the painter blits at the origin. Chrome colours stay
//! [`Ink::Token`], which the window's palette resolves. The rectangle
//! arithmetic repeats the renderer's own, operation for operation, so a mark
//! lands on the same float it always did.

use crate::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use crate::{FontRole, PremultipliedRgba, ResolvedTheme, Token, Typography};

/// The window buttons' strokes, at the size the Windows Terminal draws its own.
pub const WINDOW_GLYPH_PX: f32 = 10.0;
/// The agent pill's outline, and its gap to the pill's hit area, so it reads
/// as a pill on the strip.
pub const AGENT_OUTLINE_PX: f32 = 1.0;
pub const AGENT_OUTLINE_INSET: [f32; 2] = [3.0, 5.0];
/// The outline a floating chart wears, and Light's blue for it.
pub const FLOAT_OUTLINE_PX: f32 = 1.5;
const LIGHT_FLOAT_OUTLINE: PremultipliedRgba = PremultipliedRgba::from_rgb(0x7C, 0x9C, 0xD6);
/// A floating chart's drop shadow: down by this much, blurred over that.
const FLOAT_SHADOW_DROP_PX: f32 = 6.0;
const FLOAT_SHADOW_BLUR_PX: f32 = 18.0;
const FLOAT_SHADOW_RADIUS_PX: f32 = 4.0;
const FLOAT_SHADOW: PremultipliedRgba = PremultipliedRgba::from_premultiplied([0, 0, 0, 90]);
/// The status bar's state dot, and the air between it and its word.
pub const STATE_DOT_DIAMETER_PX: f32 = 8.0;
pub const DOT_WORD_GAP_PX: f32 = 4.0;
/// The discipline lamp's width, which the toolbar's collapse plan reserves;
/// longer words widen it rather than overlap.
pub const LAMP_WIDTH_PX: f32 = 190.0;
pub const LAMP_HEIGHT_PX: f32 = 26.0;
/// The lamp's bar at its widest; it narrows, then hides, before touching
/// the figures.
const LAMP_BAR_PX: f32 = 56.0;
const LAMP_AIR_PX: f32 = 8.0;
const LAMP_TEXT_PX: f32 = 13.0;
/// The padlocks, as the window's icon font numbers them.
pub const LOCK: &str = "\u{e2fa}";
pub const LOCK_OPEN: &str = "\u{e306}";

/// A rectangle's centre, as the renderer takes it.
pub(crate) fn centre([left, top, right, bottom]: [f32; 4]) -> [f32; 2] {
    [(left + right) / 2.0, (top + bottom) / 2.0]
}

/// The rectangle of `size` centred on `at`.
pub(crate) fn centred([x, y]: [f32; 2], [w, h]: [f32; 2]) -> [f32; 4] {
    [x - w * 0.5, y - h * 0.5, x + w * 0.5, y + h * 0.5]
}

/// `rect` moved by `by`, keeping its size.
fn moved([left, top, right, bottom]: [f32; 4], [dx, dy]: [f32; 2]) -> [f32; 4] {
    let (width, height) = (right - left, bottom - top);
    let (left, top) = (left + dx, top + dy);
    [left, top, left + width, top + height]
}

/// `rect` pulled in by `x` across and `y` down each side.
pub(crate) fn shrunk([left, top, right, bottom]: [f32; 4], [x, y]: [f32; 2]) -> [f32; 4] {
    [left + x, top + y, right - x, bottom - y]
}

fn segment(from: [f32; 2], to: [f32; 2], line: Stroke) -> ScenePrim {
    ScenePrim::Segment([from, to], line)
}

/// A size in `points` of the proportional body face, whatever the theme
/// scales that role to.
fn body_size(points: f32, typography: &Typography) -> f32 {
    points / typography.scale(FontRole::Body)
}

/// Which window button a mark is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowButton {
    Minimize,
    Maximize,
    /// Maximize while the window is maximized: two stacked frames.
    Restore,
    Close,
}

/// One window button in `rect`: the hover fill while it is `hot` (hovered or
/// focused), then its glyph in vector strokes, crisp at every DPI.
#[must_use]
pub fn window_button(
    button: WindowButton,
    rect: [f32; 4],
    hot: bool,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let close = button == WindowButton::Close;
    let mut prims = Vec::new();
    if hot {
        let fill = if close { Token::Warn } else { Token::BareHover };
        prims.push(ScenePrim::Rect(rect, 0.0, fill.into()));
    }
    let ink = match (close, hot) {
        (true, true) => Ink::Rgba(theme.ink_on(theme.color(Token::Warn))),
        (false, true) => Token::TextPrimary.into(),
        (_, false) => Token::TextMuted.into(),
    };
    let line = Stroke { width: 1.0, ink };
    let icon = centred(centre(rect), [WINDOW_GLYPH_PX, WINDOW_GLYPH_PX]);
    let [left, top, right, bottom] = icon;
    match button {
        WindowButton::Minimize => {
            let y = centre(icon)[1];
            prims.push(segment([left, y], [right, y], line));
        }
        WindowButton::Restore => {
            let [l, t, r, b] = shrunk(moved(icon, [2.0, -2.0]), [2.0, 2.0]);
            prims.push(segment([l, t], [r, t], line));
            prims.push(segment([r, t], [r, b], line));
            let front = shrunk(moved(icon, [-2.0, 2.0]), [2.0, 2.0]);
            prims.push(ScenePrim::RectStroke(front, 0.0, line));
        }
        WindowButton::Maximize => prims.push(ScenePrim::RectStroke(icon, 0.0, line)),
        WindowButton::Close => {
            prims.push(segment([left, top], [right, bottom], line));
            prims.push(segment([right, top], [left, bottom], line));
        }
    }
    prims
}

/// The agent pill's amber outline inside its hit area `rect`.
#[must_use]
pub fn agent_pill(rect: [f32; 4]) -> ScenePrim {
    let line = Stroke {
        width: AGENT_OUTLINE_PX,
        ink: Token::Amber.into(),
    };
    let radius = rect[3] - rect[1];
    ScenePrim::RectStroke(shrunk(rect, AGENT_OUTLINE_INSET), radius, line)
}

/// The menu button's fill while its menu is open or it is held: an underlay.
#[must_use]
pub fn menu_press(rect: [f32; 4]) -> ScenePrim {
    ScenePrim::Rect(rect, 0.0, Token::Control.into())
}

/// A floating chart's frame at `rect`: its drop shadow, its ground and its
/// outline, Light's blue or Dark's accent.
#[must_use]
pub fn float_frame(rect: [f32; 4], dark: bool) -> Vec<ScenePrim> {
    let shadow = moved(rect, [0.0, FLOAT_SHADOW_DROP_PX]);
    let outline = if dark {
        Token::Accent.into()
    } else {
        Ink::Rgba(LIGHT_FLOAT_OUTLINE)
    };
    let line = Stroke {
        width: FLOAT_OUTLINE_PX,
        ink: outline,
    };
    vec![
        ScenePrim::BlurredRect(
            shadow,
            FLOAT_SHADOW_RADIUS_PX,
            Ink::Rgba(FLOAT_SHADOW),
            FLOAT_SHADOW_BLUR_PX,
        ),
        ScenePrim::Rect(rect, 0.0, Token::Chrome.into()),
        ScenePrim::RectStroke(rect, 0.0, line),
    ]
}

/// The status bar's lead: a state dot and the word beside it, in the small
/// face.
#[derive(Debug, Clone, PartialEq)]
pub struct Lead<'a> {
    pub word: &'a str,
    pub dot: Ink,
    /// A plate under both, while the word is a door that is open or hovered.
    pub plate: bool,
}

fn lead_word(lead: &Lead<'_>, measure: &dyn TextMeasure) -> [f32; 2] {
    measure.measure(lead.word, FontRole::Small, FontRole::Small.reference_size())
}

/// The room a lead takes: the dot, the gap and the word, as tall as the
/// taller of the dot and the word.
#[must_use]
pub fn lead_size(lead: &Lead<'_>, measure: &dyn TextMeasure) -> [f32; 2] {
    let [width, height] = lead_word(lead, measure);
    [
        STATE_DOT_DIAMETER_PX + DOT_WORD_GAP_PX + width,
        height.max(STATE_DOT_DIAMETER_PX),
    ]
}

/// The lead laid out in `rect`, which [`lead_size`] sized.
#[must_use]
pub fn lead(rect: [f32; 4], lead: &Lead<'_>) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let mut prims = Vec::new();
    if lead.plate {
        let plate = [left - 2.0, top - 2.0, right + 2.0, bottom + 2.0];
        prims.push(ScenePrim::Rect(plate, 3.0, Token::Control.into()));
    }
    let y = centre(rect)[1];
    let radius = STATE_DOT_DIAMETER_PX / 2.0;
    prims.push(ScenePrim::Circle([left + radius, y], radius, lead.dot));
    prims.push(ScenePrim::Text(TextRun {
        at: [left + STATE_DOT_DIAMETER_PX + DOT_WORD_GAP_PX, y],
        text: lead.word.to_owned(),
        ink: Token::LoadingMeta.into(),
        align: Align::Left,
        font: FontRole::Small,
        size: FontRole::Small.reference_size(),
    }));
    prims
}

/// The toolbar's discipline lamp: a padlock, the word, a bar filling with
/// the day's loss and the figures.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp<'a> {
    /// The tone's colour, or `None` for the window's quiet ink.
    pub tone: Option<[u8; 3]>,
    /// A rule stands: the lamp is a solid fill under white ink, shut.
    pub locked: bool,
    pub word: &'a str,
    pub figures: &'a str,
    /// How much of the day's loss limit is used, `0..=1`.
    pub fill: Option<f32>,
}

/// The lamp's three words and their measured sizes, in paint order.
fn lamp_words<'a>(
    lamp: &Lamp<'a>,
    typography: &Typography,
    measure: &dyn TextMeasure,
) -> [(&'a str, [f32; 2]); 3] {
    let size = body_size(LAMP_TEXT_PX, typography);
    let glyph = if lamp.locked { LOCK } else { LOCK_OPEN };
    [glyph, lamp.word, lamp.figures].map(|text| (text, measure.measure(text, FontRole::Body, size)))
}

/// The lamp's width: [`LAMP_WIDTH_PX`] unless its words need more.
#[must_use]
pub fn lamp_width(lamp: &Lamp<'_>, typography: &Typography, measure: &dyn TextMeasure) -> f32 {
    let [(_, glyph), (_, word), (_, figures)] = lamp_words(lamp, typography, measure);
    let words = glyph[0] + 6.0 + word[0] + LAMP_AIR_PX + figures[0];
    LAMP_WIDTH_PX.max(words + 2.0 * LAMP_AIR_PX)
}

/// The lamp laid out in `rect`, which [`lamp_width`] and [`LAMP_HEIGHT_PX`]
/// sized.
#[must_use]
pub fn lamp(
    rect: [f32; 4],
    lamp: &Lamp<'_>,
    typography: &Typography,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [left, _, right, _] = rect;
    let tone = lamp
        .tone
        .map(|[r, g, b]| Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b)));
    let ink = match tone {
        _ if lamp.locked => Ink::Rgba(PremultipliedRgba::from_rgb(255, 255, 255)),
        Some(tone) => tone,
        None => Token::TextMuted.into(),
    };
    let fill = if lamp.locked {
        tone.unwrap_or(ink)
    } else {
        Token::Control.into()
    };
    let edge = Stroke {
        width: 1.0,
        ink: tone.unwrap_or_else(|| Token::Border.into()),
    };
    let mut prims = vec![ScenePrim::Plate(rect, [4.0; 4], fill, Some(edge))];
    let mid = centre(rect)[1];
    let [
        (glyph, glyph_size),
        (word, word_size),
        (figures, figures_size),
    ] = lamp_words(lamp, typography, measure);
    let word_x = left + LAMP_AIR_PX + glyph_size[0] + 6.0;
    let figures_x = right - LAMP_AIR_PX - figures_size[0];
    let bar_x = word_x + word_size[0] + LAMP_AIR_PX;
    let bar_px = (figures_x - LAMP_AIR_PX - bar_x).min(LAMP_BAR_PX);
    if let Some(share) = lamp.fill.filter(|_| bar_px >= 16.0) {
        let top = mid - 2.5;
        let bar = [bar_x, top, bar_x + bar_px, top + 5.0];
        prims.push(ScenePrim::Rect(bar, 2.5, Token::Border.into()));
        let used = [bar_x, top, bar_x + bar_px * share, top + 5.0];
        let used_ink = tone.unwrap_or_else(|| Token::TextMuted.into());
        prims.push(ScenePrim::Rect(used, 2.5, used_ink));
    }
    let size = body_size(LAMP_TEXT_PX, typography);
    for (x, text) in [
        (left + LAMP_AIR_PX, glyph),
        (word_x, word),
        (figures_x, figures),
    ] {
        prims.push(ScenePrim::Text(TextRun {
            at: [x, mid],
            text: text.to_owned(),
            ink,
            align: Align::Left,
            font: FontRole::Body,
            size,
        }));
    }
    prims
}

/// Modal backdrop scrim covering `bounds`.
#[must_use]
pub fn modal_scrim(bounds: [f32; 4]) -> Vec<ScenePrim> {
    vec![ScenePrim::Rect(bounds, 0.0, Token::ModalScrim.into())]
}

/// Modal backdrop scrim plus a 2 px danger outline around the doomed chart.
#[must_use]
pub fn remove_chart_scrim(screen: [f32; 4], doomed: [f32; 4], danger: Ink) -> Vec<ScenePrim> {
    vec![
        ScenePrim::Rect(screen, 0.0, Token::ModalScrim.into()),
        ScenePrim::RectStroke(
            shrunk(doomed, [1.0, 1.0]),
            0.0,
            Stroke {
                width: 2.0,
                ink: danger,
            },
        ),
    ]
}

/// A toggle switch pill track and circular knob.
#[must_use]
pub fn toggle_switch(bounds: [f32; 4], on: bool, enabled: bool) -> Vec<ScenePrim> {
    const SWITCH_INSET_PX: f32 = 2.0;
    const DISABLED_DIM: f32 = 0.4;
    let [left, top, right, bottom] = bounds;
    let radius = (bottom - top) * 0.5;
    let cy = (top + bottom) * 0.5;
    let cx = if on { right - radius } else { left + radius };
    let opacity = if enabled { 1.0 } else { DISABLED_DIM };
    let track_token = if on { Token::Accent } else { Token::TextFaint };
    vec![
        ScenePrim::Rect(bounds, radius, Ink::Token(track_token, opacity)),
        ScenePrim::Circle(
            [cx, cy],
            radius - SWITCH_INSET_PX,
            Ink::Token(Token::Inset, opacity),
        ),
    ]
}

/// The replay transport seek track: background bar, filled progress and handle.
#[must_use]
pub fn seek_track(bounds: [f32; 4], shown: f32, active: bool) -> Vec<ScenePrim> {
    const HANDLE_RADIUS: f32 = 4.5;
    const HANDLE_RADIUS_HOVERED: f32 = 6.0;
    let [left, top, right, bottom] = bounds;
    let fill_right = left + (right - left) * shown.clamp(0.0, 1.0);
    let cy = (top + bottom) * 0.5;
    let radius = if active {
        HANDLE_RADIUS_HOVERED
    } else {
        HANDLE_RADIUS
    };
    vec![
        ScenePrim::Rect(bounds, 3.0, Token::Control.into()),
        ScenePrim::Rect(
            [left, top, fill_right, bottom],
            3.0,
            Token::ReplayPlate.into(),
        ),
        ScenePrim::Circle([fill_right, cy], radius, Token::ReplayPlate.into()),
    ]
}

/// The armed drawing-tool pencil cursor: outlined glyph lifted from a hot-spot dot.
#[must_use]
pub fn pencil_cursor(
    at: [f32; 2],
    glyph: &str,
    ink: PremultipliedRgba,
    edge: PremultipliedRgba,
    typography: &Typography,
) -> Vec<ScenePrim> {
    const PENCIL_CURSOR_PX: f32 = 20.0;
    const PENCIL_LIFT: [f32; 2] = [2.0, -2.0];
    let size = body_size(PENCIL_CURSOR_PX, typography);
    let base = [at[0] + PENCIL_LIFT[0], at[1] + PENCIL_LIFT[1]];
    let mut prims = Vec::with_capacity(6);
    for [dx, dy] in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
        prims.push(ScenePrim::Text(TextRun {
            at: [base[0] + dx, base[1] + dy],
            text: glyph.to_owned(),
            ink: Ink::Rgba(edge),
            align: Align::BottomLeft,
            font: FontRole::Body,
            size,
        }));
    }
    prims.push(ScenePrim::Text(TextRun {
        at: base,
        text: glyph.to_owned(),
        ink: Ink::Rgba(ink),
        align: Align::BottomLeft,
        font: FontRole::Body,
        size,
    }));
    prims.push(ScenePrim::OutlinedCircle(
        at,
        2.5,
        Ink::Rgba(ink),
        Stroke {
            width: 1.0,
            ink: Ink::Rgba(edge),
        },
    ));
    prims
}

/// A horizontal baseline with vertical violet ticks at each normalized mark in `[0, 1]`.
#[must_use]
pub fn signal_timeline([left, top, right, bottom]: [f32; 4], marks: &[f32]) -> Vec<ScenePrim> {
    let cy = (top + bottom) * 0.5;
    let mut prims = Vec::with_capacity(1 + marks.len());
    prims.push(segment(
        [left, cy],
        [right, cy],
        Stroke {
            width: 1.0,
            ink: Token::Border.into(),
        },
    ));
    let span = right - left;
    for &mark in marks {
        let x = left + span * mark;
        prims.push(segment(
            [x, top + 4.0],
            [x, bottom - 4.0],
            Stroke {
                width: 2.0,
                ink: Token::DrawViolet.into(),
            },
        ));
    }
    prims
}

/// Open-position indicator dot on the right-edge dock's trading tab button.
#[must_use]
pub fn dock_badge([_, top, right, _]: [f32; 4], radius: f32, buy: bool) -> Vec<ScenePrim> {
    let token = if buy { Token::Buy } else { Token::Sell };
    vec![ScenePrim::Circle(
        [right - radius - 1.0, top + radius + 1.0],
        radius,
        token.into(),
    )]
}

/// Centered preview watermark near the top edge of `bounds`.
#[must_use]
pub fn preview_watermark(
    [left, top, right, _]: [f32; 4],
    top_offset: f32,
    text: &str,
    font_size: f32,
) -> Vec<ScenePrim> {
    vec![ScenePrim::Text(TextRun {
        at: [(left + right) * 0.5, top + top_offset],
        text: text.to_owned(),
        ink: Token::Accent.into(),
        align: Align::TopCentre,
        font: FontRole::Body,
        size: font_size,
    })]
}

/// A circular colour swatch centred inside `bounds`.
#[must_use]
pub fn color_dot(bounds: [f32; 4], radius: f32, rgba: PremultipliedRgba) -> Vec<ScenePrim> {
    vec![ScenePrim::Circle(centre(bounds), radius, Ink::Rgba(rgba))]
}

/// A horizontal line-style swatch centred vertically inside `bounds`.
#[must_use]
pub fn line_swatch(
    [left, top, right, bottom]: [f32; 4],
    width: f32,
    rgba: PremultipliedRgba,
) -> Vec<ScenePrim> {
    let y = (top + bottom) * 0.5;
    vec![segment(
        [left, y],
        [right, y],
        Stroke {
            width,
            ink: Ink::Rgba(rgba),
        },
    )]
}

/// Vertical insertion marker painted across `bounds` at `x` during a tab drag.
#[must_use]
pub fn tab_insertion_line(
    [_, top, _, bottom]: [f32; 4],
    x: f32,
    ink: PremultipliedRgba,
) -> Vec<ScenePrim> {
    vec![segment(
        [x, top],
        [x, bottom],
        Stroke {
            width: 3.0,
            ink: Ink::Rgba(ink),
        },
    )]
}

#[cfg(test)]
#[path = "chrome_scene_tests.rs"]
mod tests;
