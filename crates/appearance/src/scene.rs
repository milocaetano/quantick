//! A paint list: what a headless builder lays a surface out as, in points from
//! an origin the painter is handed. The window's one painter maps each prim to
//! one shape and decides nothing; a builder that places text by its size asks
//! a [`TextMeasure`] for it.
//!
//! Owned here, beside [`Token`] and [`PremultipliedRgba`], so every builder
//! crate can name it without depending on another builder.

use crate::{FontFamily, FontRole, PremultipliedRgba, Token};

/// A colour as a builder decides it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Ink {
    /// A theme role the painter resolves, its every channel scaled by the
    /// opacity in gamma space (`1.0` leaves it as the theme has it).
    Token(Token, f32),
    /// Fixed bytes, for a colour the builder resolved itself.
    Rgba(PremultipliedRgba),
}

impl From<Token> for Ink {
    fn from(token: Token) -> Self {
        Self::Token(token, 1.0)
    }
}

impl From<PremultipliedRgba> for Ink {
    fn from(rgba: PremultipliedRgba) -> Self {
        Self::Rgba(rgba)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stroke {
    /// In points.
    pub width: f32,
    pub ink: Ink,
}

/// Where a text item's anchor sits on the text. Every variant but
/// the corners centres the text vertically on the anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Centre,
    /// The middle of what a [`FixedRun`]'s glyphs ink, not of their line box.
    InkCentre,
    Right,
    /// The top-left corner, for a builder that measured the text.
    TopLeft,
    /// The top-right corner.
    TopRight,
    /// The bottom-right corner.
    BottomRight,
    /// The bottom-left corner.
    BottomLeft,
    /// Centred across the anchor, whose y is the text's top.
    TopCentre,
    /// Centred across the anchor, whose y is the text's bottom.
    BottomCentre,
}

/// One run of unwrapped text.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub at: [f32; 2],
    pub text: String,
    pub ink: Ink,
    pub align: Align,
    /// The theme's font for this role, at `size` reference points.
    pub font: FontRole,
    pub size: f32,
}

/// One row of unwrapped text whose pieces wear their own inks, laid out as
/// one run: the words of a label in one ink, its signed figures in another.
#[derive(Debug, Clone, PartialEq)]
pub struct SpanRun {
    pub at: [f32; 2],
    pub align: Align,
    pub font: FontRole,
    pub size: f32,
    /// The pieces in order, each in its ink; together they are the text.
    pub spans: Vec<(String, Ink)>,
}

/// One run of [`Spans`]: its text, ink, the theme's font at `size`, and
/// optional inline formatting (leading space, letter spacing in reference
/// points, and synthetic italics).
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub text: String,
    pub ink: Ink,
    pub font: FontRole,
    pub size: f32,
    /// Horizontal space inserted before this run, in points.
    pub leading_space: f32,
    /// Extra letter spacing in reference points, scaled with the font.
    pub letter_spacing: f32,
    /// Synthetic slant applied by the text renderer.
    pub italics: bool,
}

impl Span {
    /// A plain span with no extra spacing or slant.
    #[must_use]
    pub fn plain(text: impl Into<String>, ink: Ink, font: FontRole, size: f32) -> Self {
        Self {
            text: text.into(),
            ink,
            font,
            size,
            leading_space: 0.0,
            letter_spacing: 0.0,
            italics: false,
        }
    }
}

/// Runs set one after another as one unwrapped line, its top-left at `at`:
/// mixed fonts and inks laid out as a single piece of text. `centred` sets
/// every run on the middle of the line's height, else on its bottom.
#[derive(Debug, Clone, PartialEq)]
pub struct Spans {
    pub at: [f32; 2],
    pub runs: Vec<Span>,
    pub centred: bool,
}

/// A face a builder fixed itself rather than took from a theme role: its
/// family, its size in points, which no theme scales, and its style.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedFont {
    pub family: FontFamily,
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
}

/// One run of text in a [`FixedFont`], wrapped at `wrap` points when given.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedRun {
    pub at: [f32; 2],
    pub text: String,
    pub ink: Ink,
    pub align: Align,
    pub font: FixedFont,
    pub wrap: Option<f32>,
}

/// Triangles with a colour at every vertex.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    pub vertices: Vec<([f32; 2], PremultipliedRgba)>,
    /// Three per triangle, into `vertices`.
    pub indices: Vec<u32>,
}

impl Mesh {
    /// A `[left, top, right, bottom]` box shaded across from `left` to
    /// `right`; nothing when it has no area.
    pub fn gradient_rect(
        &mut self,
        [x0, y0, x1, y1]: [f32; 4],
        left: PremultipliedRgba,
        right: PremultipliedRgba,
    ) {
        if !(x0 < x1 && y0 < y1) {
            return;
        }
        let base = u32::try_from(self.vertices.len()).unwrap_or(u32::MAX);
        self.vertices.extend_from_slice(&[
            ([x0, y0], left),
            ([x1, y0], right),
            ([x1, y1], right),
            ([x0, y1], left),
        ]);
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// A `[left, top, right, bottom]` box shaded across from `left` to `right`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub rect: [f32; 4],
    pub left: PremultipliedRgba,
    pub right: PremultipliedRgba,
}

/// Many shaded boxes the painter lays out as one mesh, four vertices each:
/// the compact form of a frame's cells, so the painter writes the triangles
/// once.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quads(pub Vec<Quad>);

impl Quads {
    /// Add a box; nothing when it has no area.
    pub fn gradient_rect(
        &mut self,
        rect @ [x0, y0, x1, y1]: [f32; 4],
        left: PremultipliedRgba,
        right: PremultipliedRgba,
    ) {
        if x0 < x1 && y0 < y1 {
            self.0.push(Quad { rect, left, right });
        }
    }
}

/// One thing to paint.
#[derive(Debug, Clone, PartialEq)]
pub enum ScenePrim {
    /// A filled `[left, top, right, bottom]` rectangle, its corners rounded
    /// by the radius.
    Rect([f32; 4], f32, Ink),
    /// The outline of a rectangle given as for [`ScenePrim::Rect`].
    RectStroke([f32; 4], f32, Stroke),
    /// A filled rectangle given as for [`ScenePrim::Rect`], each corner its
    /// own radius (`[nw, ne, sw, se]`), and its edge when it has one: one
    /// shape, so the edge and the fill share their outline.
    Plate([f32; 4], [f32; 4], Ink, Option<Stroke>),
    Text(TextRun),
    Spans(Spans),
    SpanRun(SpanRun),
    /// A polyline through its points.
    Line(Vec<[f32; 2]>, Stroke),
    Segment([[f32; 2]; 2], Stroke),
    /// Centre and radius, filled.
    Circle([f32; 2], f32, Ink),
    /// Centre and radius, outlined.
    Ring([f32; 2], f32, Stroke),
    Mesh(Mesh),
    /// Shaded boxes laid out as one mesh.
    Quads(Quads),
    /// A convex polygon, filled.
    Polygon(Vec<[f32; 2]>, Ink),
    /// A convex polygon, filled and outlined.
    OutlinedPolygon(Vec<[f32; 2]>, Ink, Stroke),
    /// A polyline cut into `dash` points of line and `gap` points of nothing.
    Dashed(Vec<[f32; 2]>, Stroke, f32, f32),
    /// A text run kept to one row of at most this many points, cut where it
    /// no longer fits.
    FittedText(TextRun, f32),
    /// A rectangle filled as for [`ScenePrim::Rect`], its edge blurred over
    /// the last many points: a soft shadow.
    BlurredRect([f32; 4], f32, Ink, f32),
    /// Centre and radius, filled and outlined as one shape.
    OutlinedCircle([f32; 2], f32, Ink, Stroke),
    /// Text in a face the builder fixed.
    FixedText(FixedRun),
    /// Unwrapped text in a fixed face, rotated clockwise by `angle` radians
    /// around its anchored corner.
    RotatedText(FixedRun, f32),
    /// Text on a plate the painter sizes to it.
    Tag(Box<TagRun>),
}

/// The plate of a [`ScenePrim::Tag`]. `run.at` is the plate's left or right
/// edge, as `run.align` says, and its middle, or its bottom for a bottom
/// alignment.
#[derive(Debug, Clone, PartialEq)]
pub struct TagRun {
    pub run: FixedRun,
    /// Room between the text and the plate's edge, across and down.
    pub pad: [f32; 2],
    pub rounding: f32,
    pub fill: Ink,
    pub edge: Option<Stroke>,
    /// The lowest the plate reaches: it moves up to stay above.
    pub floor: f32,
}

impl TagRun {
    /// The plate `[left, top, right, bottom]` around text of `size`.
    #[must_use]
    pub fn plate(&self, [width, height]: [f32; 2]) -> [f32; 4] {
        let (width, half) = (width + 2.0 * self.pad[0], height / 2.0 + self.pad[1]);
        let [x, y] = self.run.at;
        let (left, y) = match self.run.align {
            Align::Right => (x - width, y),
            Align::BottomRight => (x - width, y - half),
            Align::BottomLeft => (x, y - half),
            _ => (x, y),
        };
        let edge = self.edge.map_or(0.0, |edge| edge.width / 2.0);
        let y = y.min(self.floor - half - edge);
        [left, y - half, left + width, y + half]
    }
}

impl Ink {
    /// This ink at `opacity` of itself.
    #[must_use]
    pub fn faded(self, opacity: f32) -> Self {
        match self {
            Self::Token(token, own) => Self::Token(token, own * opacity),
            Self::Rgba(rgba) => Self::Rgba(rgba.gamma_multiply(opacity)),
        }
    }
}

impl ScenePrim {
    /// Every colour it paints at `opacity` of itself: one side of a crossfade.
    pub fn fade(&mut self, opacity: f32) {
        let ink = |ink: &mut Ink| *ink = ink.faded(opacity);
        let rgba = |color: &mut PremultipliedRgba| *color = color.gamma_multiply(opacity);
        match self {
            Self::Rect(.., fill)
            | Self::Circle(.., fill)
            | Self::Polygon(_, fill)
            | Self::BlurredRect(_, _, fill, _) => ink(fill),
            Self::RectStroke(.., line)
            | Self::Line(_, line)
            | Self::Segment(_, line)
            | Self::Ring(.., line)
            | Self::Dashed(_, line, ..) => ink(&mut line.ink),
            Self::Plate(.., fill, line) => {
                ink(fill);
                line.iter_mut().for_each(|line| ink(&mut line.ink));
            }
            Self::OutlinedPolygon(_, fill, line) | Self::OutlinedCircle(.., fill, line) => {
                ink(fill);
                ink(&mut line.ink);
            }
            Self::Text(run) | Self::FittedText(run, _) => ink(&mut run.ink),
            Self::FixedText(run) | Self::RotatedText(run, _) => ink(&mut run.ink),
            Self::Spans(spans) => spans.runs.iter_mut().for_each(|run| ink(&mut run.ink)),
            Self::SpanRun(run) => run.spans.iter_mut().for_each(|(_, own)| ink(own)),
            Self::Mesh(mesh) => mesh.vertices.iter_mut().for_each(|(_, color)| rgba(color)),
            Self::Quads(quads) => quads.0.iter_mut().for_each(|quad| {
                rgba(&mut quad.left);
                rgba(&mut quad.right);
            }),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod testkit;

/// Every text item, in paint order, a [`Spans`] run by run: what a read of
/// the scene says.
pub fn texts(prims: &[ScenePrim]) -> impl Iterator<Item = &str> {
    prims.iter().flat_map(|prim| match prim {
        ScenePrim::Text(run) | ScenePrim::FittedText(run, _) => vec![run.text.as_str()],
        ScenePrim::FixedText(run) | ScenePrim::RotatedText(run, _) => vec![run.text.as_str()],
        ScenePrim::Spans(spans) => spans.runs.iter().map(|run| run.text.as_str()).collect(),
        ScenePrim::SpanRun(run) => run.spans.iter().map(|(text, _)| text.as_str()).collect(),
        _ => Vec::new(),
    })
}

/// Text as the window's fonts lay it out: the port a builder measures through,
/// so it can place text by size without holding a font.
pub trait TextMeasure {
    /// `text`'s unwrapped `[width, height]` in the theme's `font` at `size`
    /// reference points.
    fn measure(&self, text: &str, font: FontRole, size: f32) -> [f32; 2];

    /// Unwrapped `[width, height]` of a [`Spans`] line.
    fn measure_spans(&self, runs: &[Span], _centred: bool) -> [f32; 2] {
        let mut width = 0.0_f32;
        let mut height = 0.0_f32;
        for run in runs {
            let [w, h] = self.measure(&run.text, run.font, run.size);
            let chars = run.text.chars().count();
            let spacing = run.letter_spacing * chars.saturating_sub(1) as f32;
            width += run.leading_space + w + spacing;
            height = height.max(h);
        }
        [width, height]
    }
}
