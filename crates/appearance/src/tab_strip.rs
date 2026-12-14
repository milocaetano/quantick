//! The market tab strip's colour decisions, so every painter of a tab reads
//! the same answer (`docs/ux/layout-appearance-2026-11-06`).
use std::cmp::Ordering;

use crate::Token;

/// The mark beside a tab's symbol. Which one a tab wears is the caller's
/// rule (`quantick_workspace`'s tab feed state); this is only how it looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedMark {
    Live,
    /// Connected while the venue reports a failure.
    Attention,
    Replay,
    /// A live session was lost.
    Lost,
    Stopped,
}

/// The mark's shape: the state survives without its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkShape {
    Dot,
    Diamond,
    Triangle,
    Ring,
}

/// The mark's shape: attention's filled diamond is neither live's dot nor
/// lost's hollow ring, though it shares the ring's ink.
#[must_use]
pub const fn feed_shape(mark: FeedMark) -> MarkShape {
    match mark {
        FeedMark::Live => MarkShape::Dot,
        FeedMark::Attention => MarkShape::Diamond,
        FeedMark::Replay => MarkShape::Triangle,
        FeedMark::Lost | FeedMark::Stopped => MarkShape::Ring,
    }
}

/// Amber is not here: on a tab it means unsaved edits.
#[must_use]
pub const fn feed_token(mark: FeedMark) -> Token {
    match mark {
        FeedMark::Live => Token::BuyInk,
        FeedMark::Replay => Token::ReplayInk,
        FeedMark::Attention | FeedMark::Lost => Token::Warn,
        FeedMark::Stopped => Token::TextFaint,
    }
}

/// The fill behind a tab: the active one is the toolbar's own sheet, every
/// other one a block lifted off the strip. A hovered or focused idle tab adds
/// the hover wash over its block ([`Token::BareHover`]).
#[must_use]
pub const fn tab_fill(selected: bool) -> Token {
    if selected {
        Token::ToolbarSheet
    } else {
        Token::TabIdleFill
    }
}

/// The glow behind the Home Q, by distance from its centre as a fraction of
/// its radius: a Gaussian that is 1 at the centre and reaches 0 at the rim, so
/// the edge never shows. Outside the radius it is 0.
#[must_use]
pub fn glow_falloff(distance: f32) -> f32 {
    if !(0.0..1.0).contains(&distance) {
        return 0.0;
    }
    // A sigma of a third of the radius, renormalised so the rim is exactly 0.
    let gaussian = |d: f32| (-4.5 * d * d).exp();
    let rim = gaussian(1.0);
    (gaussian(distance) - rim) / (1.0 - rim)
}

/// The Home glow as the approved mock draws it: its diameter in points (a
/// ~28 pt light, blurred), its centre's offset from the Q's centre (behind
/// the Q's tail and the "u"), and its strength while the pointer is over Home.
pub const HOME_GLOW_DIAMETER_PT: f32 = 60.0;
pub const HOME_GLOW_OFFSET_PT: [f32; 2] = [11.0, 1.0];
pub const HOME_GLOW_HOVER: f32 = 0.5;

/// How strong the Home glow is: full while Home is shown, half while the
/// pointer is over it, none otherwise.
#[must_use]
pub fn home_glow_strength(shown: bool, hovered: bool) -> Option<f32> {
    if shown {
        Some(1.0)
    } else {
        hovered.then_some(HOME_GLOW_HOVER)
    }
}

/// The Home glow as triangles: each vertex's offset from the Q's centre in
/// points (the glow's own centre is [`HOME_GLOW_OFFSET_PT`] away) and its
/// strength (0 to 1), and the triangles' vertex indices.
#[derive(Debug, Clone, PartialEq)]
pub struct GlowMesh {
    pub vertices: Vec<([f32; 2], f32)>,
    pub indices: Vec<u32>,
}

/// A disc [`HOME_GLOW_DIAMETER_PT`] across in rings, shaded by [`glow_falloff`],
/// built once.
#[must_use]
pub fn glow_mesh() -> &'static GlowMesh {
    static MESH: std::sync::OnceLock<GlowMesh> = std::sync::OnceLock::new();
    MESH.get_or_init(build_glow_mesh)
}

fn build_glow_mesh() -> GlowMesh {
    const RINGS: u32 = 14;
    const SEGMENTS: u32 = 48;
    let radius = HOME_GLOW_DIAMETER_PT / 2.0;
    let mut vertices = vec![(HOME_GLOW_OFFSET_PT, glow_falloff(0.0))];
    for ring in 1..=RINGS {
        let distance = ring as f32 / RINGS as f32;
        for segment in 0..SEGMENTS {
            let angle = std::f32::consts::TAU * segment as f32 / SEGMENTS as f32;
            let [x, y] = [angle.cos(), angle.sin()].map(|unit| unit * radius * distance);
            let at = [HOME_GLOW_OFFSET_PT[0] + x, HOME_GLOW_OFFSET_PT[1] + y];
            vertices.push((at, glow_falloff(distance)));
        }
    }
    let vertex = |ring: u32, segment: u32| 1 + (ring - 1) * SEGMENTS + segment % SEGMENTS;
    let mut indices = Vec::new();
    for segment in 0..SEGMENTS {
        indices.extend([0, vertex(1, segment), vertex(1, segment + 1)]);
        for ring in 1..RINGS {
            let (a, b) = (vertex(ring, segment), vertex(ring, segment + 1));
            let (c, d) = (vertex(ring + 1, segment), vertex(ring + 1, segment + 1));
            indices.extend([a, c, b, b, c, d]);
        }
    }
    GlowMesh { vertices, indices }
}

/// The active tab's accent band along its top edge, and a tab's top corner
/// radius, in points.
pub const TAB_BAND_PT: f32 = 2.0;
pub const TAB_CORNER_PT: f32 = 6.0;

/// One rounded-top layer of a market tab's shape, bottom to top.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TabLayer {
    /// How far below the tab's top edge the layer starts.
    pub inset: f32,
    /// Its top corners' radius, less the inset so nested corners follow.
    pub corner_inset: f32,
    pub fill: Token,
    /// A 1 pt edge.
    pub outline: Option<Token>,
    /// How tall the layer is, or to the tab's floor when `None`.
    pub height: Option<f32>,
}

/// A market tab's layers, in the theme's own palette: the active one an accent
/// band under the toolbar sheet, inset by [`TAB_BAND_PT`] so the band shows
/// along its top; an idle one an edged block. Light's idle edge is
/// transparent: its warm grey block needs none. A hovered or focused tab lifts
/// its ink, not its block, so its text keeps the block's contrast.
#[must_use]
pub fn tab_layers(selected: bool) -> Vec<TabLayer> {
    let layer = |inset, fill, outline| TabLayer {
        inset,
        corner_inset: inset,
        fill,
        outline,
        height: None,
    };
    if selected {
        // The band ends where the sheet's corners do: the sheet's
        // anti-aliased straight sides never sit over it.
        let band = TabLayer {
            height: Some(TAB_CORNER_PT),
            ..layer(0.0, Token::TabBand, None)
        };
        return vec![band, layer(TAB_BAND_PT, tab_fill(true), None)];
    }
    vec![layer(0.0, tab_fill(false), Some(Token::TabIdleOutline))]
}

/// A market tab's text and glyphs: its symbol and the ×.
#[must_use]
pub const fn tab_ink(lit: bool) -> Token {
    if lit {
        Token::TextPrimary
    } else {
        Token::TextMuted
    }
}

/// The disc an asset the config names no icon for wears.
pub const ICON_NEUTRAL: Token = Token::TextFaint;
/// The darker of an icon's two glyph inks, for a light disc.
pub const ICON_GLYPH_DARK: [u8; 3] = [0x1E, 0x23, 0x29];
/// A disc this light (Rec. 709 luma, 0 to 255) or lighter takes the dark glyph.
pub const ICON_LIGHT_LUMA: f32 = 160.0;

/// The day's change: on the open tab the theme's tab gain ink up and loss
/// ink down, flat in the tab's ink; on a closed tab always the tab's ink.
#[must_use]
pub const fn change_token(sign: Ordering, open: bool, lit: bool) -> Token {
    match (open, sign) {
        (true, Ordering::Greater) => Token::TabChangeUp,
        (true, Ordering::Less) => Token::TabChangeDown,
        _ => tab_ink(lit),
    }
}

/// An icon's disc and glyph: the asset's colour on the open tab, grey of the
/// same lightness on the others; `None` is the [`ICON_NEUTRAL`] disc, under
/// a white glyph.
#[must_use]
pub fn icon_inks(rgb: Option<[u8; 3]>, open: bool) -> (Option<[u8; 3]>, [u8; 3]) {
    let disc = rgb.map(|rgb| if open { rgb } else { icon_grey(rgb) });
    (disc, disc.map_or([0xFF; 3], icon_glyph_ink))
}

/// A closed tab's icon disc: `rgb` in grey of the same luma.
#[must_use]
pub fn icon_grey(rgb: [u8; 3]) -> [u8; 3] {
    let grey = luma(rgb).round().clamp(0.0, 255.0) as u8;
    [grey; 3]
}

/// The glyph on a disc of `rgb`: white, or [`ICON_GLYPH_DARK`] on a light disc.
#[must_use]
pub fn icon_glyph_ink(rgb: [u8; 3]) -> [u8; 3] {
    if luma(rgb) >= ICON_LIGHT_LUMA {
        ICON_GLYPH_DARK
    } else {
        [0xFF; 3]
    }
}

/// Rec. 709 luma of straight sRGB, 0 to 255.
fn luma([r, g, b]: [u8; 3]) -> f32 {
    0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)
}

/// The bar in the workspace's colour at the workspace button's left edge, cut
/// by its corner (the trader's ask of 2026-11-13).
pub const WORKSPACE_CAPSULE_BAR_PT: f32 = 4.0;

/// The legs of the filled triangle every market tab paints in its workspace's
/// colour at its top-left corner (the trader's pick of 2026-11-23, "Canto
/// cheio"); the tab's face starts past it.
pub const WORKSPACE_CORNER_PT: f32 = 17.0;
/// How many straight pieces stand for the corner's quarter circle.
const CORNER_ARC_STEPS: u16 = 6;

/// The corner mark's outline from the sheet's top-left, clockwise: down the
/// left leg's end, round the sheet's corner of `radius`, out along the top to
/// the other leg's end; the hypotenuse closes it. Convex, so one fill.
#[must_use]
pub fn corner_mark(radius: f32) -> Vec<[f32; 2]> {
    let radius = radius.clamp(0.0, WORKSPACE_CORNER_PT);
    let arc = (0..=CORNER_ARC_STEPS).map(|step| {
        let turn = std::f32::consts::FRAC_PI_2 * f32::from(step) / f32::from(CORNER_ARC_STEPS);
        [radius * (1.0 - turn.cos()), radius * (1.0 - turn.sin())]
    });
    std::iter::once([0.0, WORKSPACE_CORNER_PT])
        .chain(arc)
        .chain(std::iter::once([WORKSPACE_CORNER_PT, 0.0]))
        .collect()
}

#[cfg(test)]
#[path = "tab_strip_tests.rs"]
mod tab_strip_tests;
