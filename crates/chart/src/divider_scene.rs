//! The provenance marks across a candle pane as paint lists: the dashed seam
//! where venue candles give way to bars built from prints, the solid rule
//! where backfilled prints give way to live ones, and a small mark at the foot
//! of the pane at every feed gap.
//!
//! Every position, colour and string is decided here; the window's scene
//! painter only blits the list. Each colour is resolved from the theme the
//! caller hands in, the pane's own surface palette, so it travels as bytes.
use crate::flow_geometry::FlowRect;
use crate::viewport::Viewport;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};

/// Dash length, in pixels, of the venue seam. Long enough to
/// read as deliberate beside the solid backfill divider, short enough not to
/// be mistaken for one.
pub const SEAM_DASH_PX: f32 = 5.0;

/// See [`SEAM_DASH_PX`].
pub const SEAM_GAP_PX: f32 = 4.0;

/// Font size of the caption beside a mark, in reference points.
///
/// Shared by the venue seam, the gap mark and the backfill rule: they are the
/// same kind of caption answering the same question about the bars either side
/// of a line, and two copies would drift the first time one moved.
pub const SEAM_LABEL_PT: f32 = 11.0;

/// Gap between a mark and its caption, in pixels, and the seam caption's drop
/// from the top of the pane.
pub const SEAM_LABEL_INSET_PX: f32 = 4.0;

/// Height of a feed gap's mark, just over its caption's line.
const GAP_MARK_PX: f32 = SEAM_LABEL_PT + SEAM_LABEL_INSET_PX;

/// The room a gap caption needs right of its mark: "3599 s gap" at
/// [`SEAM_LABEL_PT`]. Closer than that to the pane's edge, where the live
/// strip would cover it, the caption stands left of the mark.
const GAP_CAPTION_ROOM_PX: f32 = 96.0;

/// How far a gap caption stands above the pane's bottom: above the footer and
/// backfill captions, away from the top overlays and flow legend.
const GAP_CAPTION_BOTTOM_CLEARANCE_PX: f32 = 3.0 * SEAM_LABEL_PT;

/// Where the pane's bars stand this frame.
#[derive(Debug, Clone, Copy)]
pub struct DividerFrame<'a> {
    /// The candles' own pane, which every mark spans and is clipped to.
    pub pane: FlowRect,
    /// Every slot on the chart, the venue prefix included.
    pub total: usize,
    pub candle_width: f32,
    pub viewport: &'a Viewport,
    /// How many venue bars sit in front of the trade-derived ones.
    pub seam: usize,
}

impl DividerFrame<'_> {
    /// The left edge of `slot`, or `None` off-screen.
    fn edge(&self, slot: usize) -> Option<f32> {
        let x = self.viewport.x_center(slot, self.pane.right, self.total) - self.candle_width / 2.0;
        (!(x < self.pane.left || x > self.pane.right)).then_some(x)
    }

    /// A dashed rule down the pane at `x`, cut where the pane ends.
    fn dashed(&self, x: f32, ink: Ink, prims: &mut Vec<ScenePrim>) {
        let line = Stroke { width: 1.0, ink };
        let mut y = self.pane.top;
        while y < self.pane.bottom {
            let end = (y + SEAM_DASH_PX).min(self.pane.bottom);
            prims.push(ScenePrim::Segment([[x, y], [x, end]], line));
            y += SEAM_DASH_PX + SEAM_GAP_PX;
        }
    }
}

/// The dashed venue seam and its caption; nothing without a venue prefix,
/// without bars after it, or with the seam off-screen.
#[must_use]
pub fn seam(frame: &DividerFrame<'_>, theme: &ResolvedTheme) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    if frame.seam == 0 || frame.seam >= frame.total {
        return prims;
    }
    let Some(x) = frame.edge(frame.seam) else {
        return prims;
    };
    frame.dashed(x, rgba(theme, Token::SeamLine), &mut prims);
    let at = [
        x - SEAM_LABEL_INSET_PX,
        frame.pane.top + SEAM_LABEL_INSET_PX,
    ];
    prims.push(caption(
        at,
        "venue".to_owned(),
        Align::TopRight,
        rgba(theme, Token::SeamLabel),
    ));
    prims
}

/// The solid backfill rule at the first live bar, captioned on both sides;
/// nothing when nothing was backfilled or the rule is off-screen.
#[must_use]
pub fn backfill(
    frame: &DividerFrame<'_>,
    boundary: Option<usize>,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    // The engine counts its own bars; the venue prefix sits in front of
    // them, so the slot is offset by however many bars that is.
    let Some(x) = boundary
        .filter(|&boundary| boundary > 0)
        .and_then(|boundary| frame.edge(boundary + frame.seam))
    else {
        return Vec::new();
    };
    let (top, bottom) = (frame.pane.top, frame.pane.bottom);
    let amber = rgba(theme, Token::Amber);
    let y = bottom - SEAM_LABEL_INSET_PX;
    vec![
        ScenePrim::Segment(
            [[x, top], [x, bottom]],
            Stroke {
                width: 1.0,
                ink: amber,
            },
        ),
        caption(
            [x - SEAM_LABEL_INSET_PX, y],
            "backfill".to_owned(),
            Align::BottomRight,
            rgba(theme, Token::TextMuted),
        ),
        caption(
            [x + SEAM_LABEL_INSET_PX, y],
            "live".to_owned(),
            Align::BottomLeft,
            amber,
        ),
    ]
}

/// A small mark at the first bar after each gap, captioned with how long
/// nothing was heard. `gaps` yields each gap's resumption time and its
/// duration label; `bars` are the trade-derived bars after the venue prefix.
#[must_use]
pub fn feed_gaps(
    frame: &DividerFrame<'_>,
    bars: &[quantick_engine::Bar],
    gaps: impl IntoIterator<Item = (i64, String)>,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    let (line, label) = (rgba(theme, Token::GapLine), rgba(theme, Token::GapLabel));
    let pane = frame.pane;
    let clearance = GAP_CAPTION_BOTTOM_CLEARANCE_PX.min((pane.bottom - pane.top) / 2.0);
    for (to_ms, duration) in gaps {
        let index = bars.partition_point(|bar| bar.open_time < to_ms);
        if index >= bars.len() {
            continue;
        }
        let slot = frame.seam + index;
        if slot == 0 || slot >= frame.total {
            continue;
        }
        let Some(x) = frame.edge(slot) else {
            continue;
        };
        let foot = pane.bottom - clearance;
        let mark = Stroke {
            width: 1.0,
            ink: line,
        };
        let top = (foot - GAP_MARK_PX).max(pane.top);
        prims.push(ScenePrim::Segment([[x, top], [x, foot]], mark));
        let (dx, align) = if x + GAP_CAPTION_ROOM_PX > pane.right {
            (-SEAM_LABEL_INSET_PX, Align::BottomRight)
        } else {
            (SEAM_LABEL_INSET_PX, Align::BottomLeft)
        };
        prims.push(caption(
            [x + dx, foot],
            format!("{duration} gap"),
            align,
            label,
        ));
    }
    prims
}

fn rgba(theme: &ResolvedTheme, token: Token) -> Ink {
    Ink::Rgba(theme.color(token))
}

fn caption(at: [f32; 2], text: String, align: Align, ink: Ink) -> ScenePrim {
    ScenePrim::Text(TextRun {
        at,
        text,
        ink,
        align,
        font: FontRole::ChartLabel,
        size: SEAM_LABEL_PT,
    })
}

#[cfg(test)]
#[path = "divider_scene/golden_tests.rs"]
mod golden_tests;
