//! A market tab's paint as scene prims in window points: its sheet, the face
//! on it, the hot ×'s disc, the focus ring and Home's glow. The strip's
//! widget lays the tabs out and hands each its boxes; this decides every
//! mark, ink and size. Theme roles stay [`Ink::Token`]: the window blits a
//! market tab in the strip's palette and Home in its own.
use quantick_appearance::color::RgbaExt as _;
use quantick_appearance::scene::{Align, Ink, Mesh, ScenePrim, Stroke, TextRun};
use quantick_appearance::tab_strip::{
    ICON_NEUTRAL, MarkShape, TAB_CORNER_PT, TabLayer, change_token, corner_mark, feed_shape,
    feed_token, glow_mesh, icon_inks, tab_ink, tab_layers,
};
use quantick_appearance::{FontRole, PremultipliedRgba, Token};
use quantick_session::tab_chip::{self as face_layout, FaceLayout, Spot};
use quantick_workspace::arrangement::strip::chip_parts;

use super::{Chip, feed_mark};

/// How far a second strike of the symbol sits from the first. The bundled face
/// has one weight, and this is what reads as 600 at 13 pt.
const SEMIBOLD_STRIKE_PT: f32 = 0.35;
/// How far the sheet runs past the strip's floor, onto the toolbar.
const SHEET_OVERHANG_PT: f32 = 2.0;
const TAG_RADIUS_PT: f32 = 3.0;
const FOCUS_RING_PT: f32 = 2.0;

/// The face's text role; its sizes are fixed points, so each is divided by
/// the role's scale to paint at exactly that size. The strip measures the
/// face in it too.
pub const FACE_FONT: FontRole = FontRole::Body;

/// A run of a tab's face, clipped to `clip` (inside the face's own) when set.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FaceRun {
    pub clip: Option<[f32; 4]>,
    pub prims: Vec<ScenePrim>,
}

/// A market tab's sheet, bottom to top: its [`tab_layers`], then its
/// workspace's `corner` on the top layer's corner. `rect` runs to the strip's
/// floor; the sheet reaches past it, where the clip opens it onto the toolbar.
#[must_use]
pub fn sheet(rect: [f32; 4], selected: bool, corner: Option<[u8; 3]>) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let bottom = bottom + SHEET_OVERHANG_PT;
    let layer = |layer: &TabLayer| {
        let radius = TAB_CORNER_PT - layer.corner_inset;
        let top = top + layer.inset;
        let bottom = layer.height.map_or(bottom, |height| top + height);
        let edge = layer.outline.map(|token| Stroke {
            width: 1.0,
            ink: token.into(),
        });
        let corners = [radius, radius, 0.0, 0.0];
        ScenePrim::Plate([left, top, right, bottom], corners, layer.fill.into(), edge)
    };
    let layers = tab_layers(selected);
    let mut prims: Vec<ScenePrim> = layers.iter().map(layer).collect();
    if let (Some([r, g, b]), Some(layer)) = (corner, layers.last()) {
        let (x, y) = (left, top + layer.inset);
        let points = corner_mark(TAB_CORNER_PT - layer.corner_inset);
        let points = points.into_iter().map(|[dx, dy]| [x + dx, y + dy]);
        let ink = PremultipliedRgba::from_rgb(r, g, b).into();
        prims.push(ScenePrim::Polygon(points.collect(), ink));
    }
    prims
}

/// The keyboard focus ring just inside `rect`, a tab's or Home's.
#[must_use]
pub fn focus_ring([left, top, right, bottom]: [f32; 4]) -> ScenePrim {
    let inside = [left + 1.0, top + 1.0, right - 1.0, bottom - 1.0];
    let ring = Stroke {
        width: FOCUS_RING_PT,
        ink: Token::Accent.into(),
    };
    ScenePrim::RectStroke(inside, TAB_CORNER_PT, ring)
}

/// The disc under a × the pointer is on, centred in its target.
#[must_use]
pub fn close_hover(centre: [f32; 2]) -> ScenePrim {
    let radius = face_layout::CLOSE_TARGET_PT / 2.0 - 2.0;
    ScenePrim::Circle(centre, radius, Token::BareHover.into())
}

/// The face inside `body`: the icon, the symbol in its heavier strike (in its
/// workspace's colour on the open tab), the venue's code in its tag (its own
/// run, clipped to the tag), an unhealthy feed's mark and "Replay", the price
/// and the day's change, each where the face's stage puts it. `font_scale` is
/// the theme's scale of the face's role.
#[must_use]
pub fn face(
    (chip, face): (&Chip, &FaceLayout),
    body: [f32; 4],
    (lit, open): (bool, bool),
    font_scale: f32,
) -> [FaceRun; 3] {
    let (left, y) = (body[0], (body[1] + body[3]) / 2.0);
    let put = |text: &str, spot: Spot, ink: Ink| {
        ScenePrim::Text(TextRun {
            at: [left + spot.x, y + spot.dy],
            text: text.to_owned(),
            ink,
            align: Align::Left,
            font: FACE_FONT,
            size: spot.pt / font_scale,
        })
    };
    let rgb = |[r, g, b]: [u8; 3]| Ink::Rgba(PremultipliedRgba::from_rgb(r, g, b));
    let (ink, (disc, glyph)) = (Ink::from(tab_ink(lit)), icon_inks(chip.icon.rgb, open));
    let own = chip.look.filter(|_| open).map(|look| rgb(look.symbol_ink));
    let centre = [left + face.icon.x, y + face.icon.dy];
    let fill = disc.map_or(ICON_NEUTRAL.into(), rgb);
    let mut lead = vec![ScenePrim::Circle(centre, face.icon.pt / 2.0, fill)];
    lead.push(ScenePrim::Text(TextRun {
        at: centre,
        text: chip.icon.glyph.clone(),
        ink: rgb(glyph),
        align: Align::Centre,
        font: FACE_FONT,
        size: face.icon.pt * face_layout::ICON_GLYPH_SHARE / font_scale,
    }));
    let strikes = face.symbol.map(|at| [at, at.right(SEMIBOLD_STRIKE_PT)]);
    for at in strikes.into_iter().flatten() {
        lead.push(put(chip_parts(&chip.label).0, at, own.unwrap_or(ink)));
    }
    let (middle, half) = (y + face.tag.dy, face.tag_half_height());
    let tag_left = left + face.tag.x;
    let tag = [
        tag_left,
        middle - half,
        tag_left + face.tag_width,
        middle + half,
    ];
    let mut muted = Ink::from(Token::TextMuted);
    // Filled in the route's colour while the tab's orders go to a broker.
    if let Some(fill) = chip.tag_fill {
        lead.push(ScenePrim::Rect(tag, TAG_RADIUS_PT, rgb(fill)));
        muted = Ink::Rgba(PremultipliedRgba::from_rgb(255, 255, 255));
    }
    let [l, t, r, b] = tag;
    let edge = Stroke {
        width: 1.0,
        ink: muted,
    };
    let outline = [l + 0.5, t + 0.5, r - 0.5, b - 0.5];
    lead.push(ScenePrim::RectStroke(outline, TAG_RADIUS_PT, edge));
    let code = vec![put(&chip.venue_code, face.code, muted)];
    let mark = feed_mark(chip.feed);
    let feed_ink = Ink::from(feed_token(mark));
    let mut tail = Vec::new();
    if let Some(x) = face.mark {
        tail.push(feed_mark_prim([left + x, y], feed_shape(mark), feed_ink));
    }
    if let (Some(word), Some(at)) = (chip.feed.word(), face.word) {
        tail.push(put(word, at, feed_ink));
    }
    if let (Some(price), Some(at)) = (&chip.quote.price, face.price) {
        tail.push(put(price, at, ink));
    }
    if let (Some(change), Some(at)) = (&chip.quote.change, face.change) {
        let change_ink = change_token(change.sign, open, lit).into();
        tail.push(put(&change.text, at, change_ink));
    }
    [
        FaceRun {
            clip: None,
            prims: lead,
        },
        FaceRun {
            clip: Some(tag),
            prims: code,
        },
        FaceRun {
            clip: None,
            prims: tail,
        },
    ]
}

/// A dot, a diamond, a play triangle or a hollow ring centred `at`: the state
/// survives without colour.
fn feed_mark_prim([x, y]: [f32; 2], shape: MarkShape, ink: Ink) -> ScenePrim {
    let r = face_layout::MARK_RADIUS_PT;
    // Corners in radii; the diamond's 1.25 gives it about the dot's area.
    let fill = |unit: &[(f32, f32)]| {
        let points = unit.iter().map(|&(dx, dy)| [x + r * dx, y + r * dy]);
        ScenePrim::Polygon(points.collect(), ink)
    };
    match shape {
        MarkShape::Dot => ScenePrim::Circle([x, y], r, ink),
        MarkShape::Diamond => fill(&[(0.0, -1.25), (1.25, 0.0), (0.0, 1.25), (-1.25, 0.0)]),
        MarkShape::Ring => ScenePrim::Ring([x, y], r - 0.5, Stroke { width: 1.0, ink }),
        MarkShape::Triangle => fill(&[(-1.0, -1.0), (1.0, 0.0), (-1.0, 1.0)]),
    }
}

/// Home's glow behind the Q centred at `centre`: the theme's `glow` at
/// `strength` ([`quantick_appearance::tab_strip::home_glow_strength`]).
#[must_use]
pub fn home_glow([x, y]: [f32; 2], glow: PremultipliedRgba, strength: f32) -> ScenePrim {
    let mesh = glow_mesh();
    let vertex = |&([dx, dy], shade): &([f32; 2], f32)| {
        ([x + dx, y + dy], glow.gamma_multiply(shade * strength))
    };
    ScenePrim::Mesh(Mesh {
        vertices: mesh.vertices.iter().map(vertex).collect(),
        indices: mesh.indices.clone(),
    })
}

#[cfg(test)]
#[path = "scene/golden_tests.rs"]
mod golden_tests;
