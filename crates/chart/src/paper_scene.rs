//! The paper-trading overlay as a paint list: the lines of the working
//! orders, the position and their stop and target legs, the price chips in
//! the gutter, the tags inside the plot with their ✕, the `SL`/`TP` handles,
//! and the aim with its echo in the other panes.
//!
//! Every position, colour and string placement is decided here; the window's
//! scene painter only blits the list. Each colour is resolved from the theme
//! the caller hands in, the pane's own surface palette, so it travels as
//! bytes. Which level is drawn, and in which state, is the caller's. `chart`
//! and `paper` stand at one rank, so the desk's tag geometry and its reading
//! of a signed figure come in through [`Desk`]: the very functions the
//! press-time hit-test asks, so a ✕ is painted exactly where it is pressable.
use std::cmp::Ordering;

use quantick_appearance::color::with_opacity;
use quantick_appearance::paper::{self, LevelState};
use quantick_appearance::scene::{Align, Ink, ScenePrim, SpanRun, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use rust_decimal::Decimal;

use crate::flow_geometry::FlowRect;

/// Dash of a pending order's line (the last-price line's rhythm).
pub const ORDER_DASH_PX: f32 = 4.0;
/// Gap between dashes of a pending order's line.
pub const ORDER_GAP_PX: f32 = 4.0;
/// How far the axis notch reaches back into the plot: small enough to read
/// as a pointer rather than as another line, big enough to find on a busy
/// heat map.
pub const GUTTER_NOTCH_PX: f32 = 6.0;
/// The position's entry line leads the paper lines: it is the one that is
/// history rather than an order, and it matches the drawings' default width.
pub const POSITION_LINE_WIDTH_PX: f32 = 1.5;
/// Resting width of every other paper line (orders, stop, target).
pub const LINE_WIDTH_PX: f32 = 1.0;
/// Width of a paper line while the pointer is within grab range — the same
/// emphasis step the drawings use.
pub const LINE_HOVER_WIDTH_PX: f32 = 1.5;
/// Width of a paper line while it is being dragged.
pub const LINE_DRAG_WIDTH_PX: f32 = 2.0;
/// How much wider than the line the halo pass paints.
pub const DRAG_HALO_EXTRA_WIDTH_PX: f32 = 3.5;
/// Horizontal padding inside a tag.
pub const TAG_PAD_X: f32 = 6.0;
/// Alpha of the ink hairline between a tag's ✕ zone and its words.
pub const CLOSE_DIVIDER_ALPHA: u8 = 90;
/// Most dash segments the aim line paints. It runs from the pointer all the
/// way to the axis, which on a maximised chart is thousands of pixels and
/// one segment per dash every frame the modifier is held; past this the
/// dash period stretches instead, so the cost is bounded and the rhythm
/// still reads.
pub const CMD_LINE_MAX_DASHES: f32 = 96.0;
/// The aim's echo in the panes it was not made in: a side-coloured line as
/// wide as a hovered order line and nearly opaque, so the level reads across
/// a busy chart. Its long 12/4 dash, against the 4/4 of the aim and of every
/// working order and leg, and its hollow chip say it is a level, not an
/// order.
pub const AIM_ECHO_ALPHA: f32 = 0.85;
const AIM_ECHO_WIDTH_PX: f32 = LINE_HOVER_WIDTH_PX;
const AIM_ECHO_DASH_PX: f32 = 12.0;
const AIM_ECHO_GAP_PX: f32 = 4.0;
/// The tags', chips' and close glyphs' monospace size, in reference points.
const TAG_FONT_PT: f32 = 11.0;
/// A bracket handle's label size.
const HANDLE_FONT_PT: f32 = 9.0;
/// The armed placement's hint size.
const ARMED_HINT_PT: f32 = 12.0;
/// The wheel hint's size under the aim's label.
const WHEEL_HINT_PT: f32 = 10.0;
/// The one-time hint under the aim's label while no stop rides it.
pub const WHEEL_HINT: &str = "roll the wheel for a stop and target";
/// The radius every tag, plate and handle rounds its corners by.
const TAG_RADIUS_PX: f32 = 3.0;

/// The desk's tag geometry and figure reading (`quantick_paper`): the same
/// functions and constants its press-time hit-test reads.
#[derive(Debug, Clone, Copy)]
pub struct Desk {
    pub tag_height: f32,
    /// Between a tag's right edge and the tag band's.
    pub tag_gap: f32,
    /// The ✕ zone's width.
    pub tag_button: f32,
    /// A tag's centre row for a line at `y`, kept inside `top..bottom`.
    pub tag_center: fn(y: f32, top: f32, bottom: f32) -> f32,
    /// The ✕ zone of a tag in a band ending at `tag_right`, centred on a row.
    pub close_button: fn(tag_right: f32, center_y: f32) -> FlowRect,
    /// A gutter chip's row for a line at `y`, clear of the reserved row.
    pub chip_y: fn(y: f32, reserved: Option<f32>, top: f32, bottom: f32) -> f32,
    /// The signed amount a word writes, if it writes one.
    pub signed_figure: fn(&str) -> Option<Decimal>,
}

/// Where the overlay stands this frame.
#[derive(Debug, Clone, Copy)]
pub struct PaperFrame {
    /// The plot every line spans and every tag stays inside.
    pub chart: FlowRect,
    /// Right edge of the band the tags anchor in.
    pub tag_right: f32,
    /// Left edge of the price axis: lines run to it, chips sit past it.
    pub axis_x: f32,
    /// The price gutter is closed: a level is an arrow on its strip, its tag says
    /// the price, and only the aim's chip stands inside the plot, ending at `axis_x`
    /// and outlined.
    pub inside: bool,
    /// The last-price chip's row, which every gutter chip dodges.
    pub reserved_chip_y: Option<f32>,
    /// The pointer, `Some` only on the pane that owns paper input.
    pub pointer: Option<[f32; 2]>,
}

/// `text` split after each whitespace, each word with the signed amount it
/// writes: the pieces a label's signed figures are inked by.
pub fn signed_words(
    text: &str,
    figure: fn(&str) -> Option<Decimal>,
) -> impl Iterator<Item = (&str, Option<Decimal>)> {
    text.split_inclusive(char::is_whitespace)
        .map(move |word| (word, figure(word)))
}

/// The overlay's paint list, built level by level in paint order.
pub struct PaperScene<'a> {
    theme: &'a ResolvedTheme,
    measure: &'a dyn TextMeasure,
    desk: Desk,
    frame: PaperFrame,
    prims: Vec<ScenePrim>,
    chip_rows: Vec<f32>,
}

impl<'a> PaperScene<'a> {
    #[must_use]
    pub fn new(
        theme: &'a ResolvedTheme,
        measure: &'a dyn TextMeasure,
        desk: Desk,
        frame: PaperFrame,
    ) -> Self {
        Self {
            theme,
            measure,
            desk,
            frame,
            prims: Vec::new(),
            chip_rows: Vec::new(),
        }
    }

    /// Where the price chips drawn so far stand: a round number there gives way,
    /// as it does under a price tag.
    #[must_use]
    pub fn chip_rows(&self) -> &[f32] {
        &self.chip_rows
    }

    /// The list, in paint order.
    #[must_use]
    pub fn finish(self) -> Vec<ScenePrim> {
        self.prims
    }

    fn color(&self, token: Token) -> PremultipliedRgba {
        self.theme.color(token)
    }

    fn over(&self, rect: FlowRect) -> bool {
        self.frame.pointer.is_some_and(|at| holds(rect, at))
    }

    fn in_range(&self, y: f32) -> bool {
        y >= self.frame.chart.top && y <= self.frame.chart.bottom
    }

    /// The plate (fill, ink) a light chart lays under a level drawn in
    /// `color`; `None` keeps the accent and side colours (`paper::plate_for`).
    fn plate(&self, color: PremultipliedRgba) -> Option<(PremultipliedRgba, PremultipliedRgba)> {
        let plate = paper::plate_for(self.theme, color)?;
        Some((self.color(plate.fill), self.color(plate.ink)))
    }

    /// The paper plate (`paper::paper_plate`) a light chart lays under a
    /// level in `color` while it is `state`: (fill, edge, ink, dashed).
    fn paper(
        &self,
        color: PremultipliedRgba,
        state: LevelState,
    ) -> Option<(
        PremultipliedRgba,
        PremultipliedRgba,
        PremultipliedRgba,
        bool,
    )> {
        let plate = paper::paper_plate(self.theme, color, state)?;
        Some((
            self.color(plate.fill),
            self.color(plate.edge),
            self.color(plate.ink),
            plate.dashed,
        ))
    }

    /// The line itself: hover thickens it, a drag thickens it further and
    /// paints the drawings' halo beneath, so a grabbed stop feels identical
    /// to a grabbed drawing.
    pub fn level_line(
        &mut self,
        y: f32,
        color: PremultipliedRgba,
        dashed: bool,
        base_width: f32,
        hovered: bool,
        dragged: bool,
    ) {
        let color = self.plate(color).map_or(color, |(plate, _)| plate);
        let width = if dragged {
            LINE_DRAG_WIDTH_PX
        } else if hovered {
            LINE_HOVER_WIDTH_PX.max(base_width)
        } else {
            base_width
        };
        let points = [[self.frame.chart.left, y], [self.frame.axis_x, y]];
        if dragged {
            let halo = self.color(Token::TradeSelectionHalo);
            self.prims.push(ScenePrim::Segment(
                points,
                Stroke {
                    width: width + DRAG_HALO_EXTRA_WIDTH_PX,
                    ink: halo.into(),
                },
            ));
        }
        let stroke = Stroke {
            width,
            ink: color.into(),
        };
        self.prims.push(if dashed {
            ScenePrim::Dashed(points.to_vec(), stroke, ORDER_DASH_PX, ORDER_GAP_PX)
        } else {
            ScenePrim::Segment(points, stroke)
        });
    }

    /// The gutter chip: the price and nothing else, on the last-price chip's
    /// geometry. The line stays at its true price; only the chip dodges the
    /// reserved last-price row.
    pub fn gutter_chip(&mut self, y: f32, color: PremultipliedRgba, text: &str) {
        self.level_chip(y, color, text, LevelState::Resting);
    }

    /// The gutter chip of a level that is `state`: a light chart fills one
    /// under the hand, or the aim, in its side's colour (`paper::level_chip`).
    pub fn level_chip(&mut self, y: f32, color: PremultipliedRgba, text: &str, state: LevelState) {
        if self.frame.inside && state != LevelState::Aimed {
            let (axis_x, plot) = (self.frame.axis_x, self.frame.chart);
            let arrow = crate::price_tag::strip_arrow(axis_x, y, plot, color.into());
            self.prims.push(arrow);
            return self.chip_rows.push(y);
        }
        if self.frame.inside {
            return self.hollow_gutter_chip(y, color, text);
        }
        let (fill, ink) = paper::level_chip(self.theme, color, state).map_or_else(
            || (color, self.color(Token::ChipInk)),
            |plate| (self.color(plate.fill), self.color(plate.ink)),
        );
        self.chip(y, fill, text, (fill, ink, None));
    }

    /// Hollow: a `color` border and ink on the chart's ground, for a level
    /// that is no order (the aim's echo).
    pub fn hollow_gutter_chip(&mut self, y: f32, color: PremultipliedRgba, text: &str) {
        let border = Stroke {
            width: LINE_WIDTH_PX,
            ink: color.into(),
        };
        let canvas = self.color(Token::Canvas);
        self.chip(y, color, text, (canvas, color, Some(border)));
    }

    fn chip(
        &mut self,
        y: f32,
        color: PremultipliedRgba,
        text: &str,
        (fill, ink, border): (PremultipliedRgba, PremultipliedRgba, Option<Stroke>),
    ) {
        let chart = self.frame.chart;
        let [width, height] = self.measure.measure(text, FontRole::Monospace, TAG_FONT_PT);
        // Never into the time row under the plot, as no price tag hangs there, nor
        // the half of its border painted outside it.
        let outside = border.map_or(0.0, |border| border.width / 2.0);
        let foot = chart.bottom - height / 2.0 - 1.0 - outside;
        let reserved = self.frame.reserved_chip_y.filter(|_| !self.frame.inside);
        let chip_y = (self.desk.chip_y)(y.min(foot), reserved, chart.top, chart.bottom).min(foot);
        self.chip_rows.push(chip_y);
        let text_x = if self.frame.inside {
            self.frame.axis_x - 3.0 - width
        } else {
            self.frame.axis_x + 6.0
        };
        let (left, top) = (text_x - 3.0, chip_y - height / 2.0 - 1.0);
        let bg = [left, top, left + (width + 6.0), top + (height + 2.0)];
        self.prims.push(match border {
            Some(border) => ScenePrim::Plate(bg, [2.0; 4], fill.into(), Some(border)),
            None => ScenePrim::Rect(bg, 2.0, fill.into()),
        });
        self.text(
            [text_x, chip_y],
            text,
            Align::Left,
            (FontRole::Monospace, TAG_FONT_PT),
            ink,
        );
        // A chip dodged away from its own line is a price with no arrow back
        // to it, and near a chart edge every chip is dodged. The notch is
        // drawn at the *line's* height, not the chip's, so the two are only
        // ever read together. Inside the plot the line runs under the chip.
        if !self.frame.inside {
            self.gutter_notch(y, color);
        }
    }

    /// A small triangle on the axis edge, pointing into the plot at `y`: the
    /// dashed line says where across the width, this says where on the axis,
    /// the half a trader reads when the line is behind the tape band or the
    /// heat map.
    fn gutter_notch(&mut self, y: f32, color: PremultipliedRgba) {
        if !self.in_range(y) {
            return;
        }
        let x = self.frame.axis_x;
        self.prims.push(ScenePrim::Polygon(
            vec![
                [x - GUTTER_NOTCH_PX, y],
                [x, y - GUTTER_NOTCH_PX * 0.75],
                [x, y + GUTTER_NOTCH_PX * 0.75],
            ],
            color.into(),
        ));
    }

    /// The one plate under every tag and label: `fill` at the tags' radius
    /// and, given one, a 1 px edge, dashed while its order is unsent.
    fn plate_body(
        &mut self,
        rect: FlowRect,
        fill: PremultipliedRgba,
        edge: Option<(PremultipliedRgba, bool)>,
    ) {
        let bounds = corners(rect);
        self.prims
            .push(ScenePrim::Rect(bounds, TAG_RADIUS_PX, fill.into()));
        let Some((color, dashed)) = edge else { return };
        let stroke = Stroke {
            width: 1.0,
            ink: color.into(),
        };
        self.prims.push(if dashed {
            let (a, b) = ([rect.left, rect.top], [rect.right, rect.bottom]);
            let ring = vec![a, [b[0], a[1]], b, [a[0], b[1]], a];
            ScenePrim::Dashed(ring, stroke, paper::PAPER_DASH_PX, paper::PAPER_GAP_PX)
        } else {
            ScenePrim::RectStroke(bounds, TAG_RADIUS_PX, stroke)
        });
    }

    /// A solid tag on a line, right-anchored inside the plot. When it is
    /// closable (`with_close` — everything but a mid-drag preview) its ✕
    /// occupies the tag's right edge on the desk's `close_button` — the exact
    /// rect the press-time hit-test computes. A `ghost` tag is outlined
    /// instead, for a leg that has not armed yet.
    pub fn chip_tag(
        &mut self,
        y: f32,
        fill: PremultipliedRgba,
        text: &str,
        with_close: bool,
        ghost: bool,
    ) {
        // A light chart's tag is its plate; a ghost is the paper plate, edged
        // in its side's tag colour so a pending TP and SL differ.
        let plated = self.plate(fill);
        let paper = self.paper(fill, LevelState::Pending).filter(|_| ghost);
        let outline = paper.map_or(fill, |(_, edge, ..)| edge);
        let fill = plated.map_or(fill, |(plate, _)| plate);
        let plate_ink = plated.filter(|_| !ghost).map(|(_, ink)| ink);
        let figure = self.desk.signed_figure;
        let financial = plate_ink.is_none()
            && !self.theme.dark
            && text.split_whitespace().any(|word| figure(word).is_some());
        let ink = if let Some(ink) = plate_ink {
            ink
        } else if financial {
            self.color(Token::TextPrimary)
        } else if ghost {
            fill
        } else {
            self.color(paper::trade_action_ink(self.theme, fill))
        };
        let [width, _] = self.measure.measure(text, FontRole::Monospace, TAG_FONT_PT);
        let (center_y, full) = self.tag_rect(y, width + 2.0 * TAG_PAD_X, with_close);
        if ghost || financial {
            let body = paper.map_or_else(|| self.color(Token::Inset), |(body, ..)| body);
            self.plate_body(full, body, Some((outline, false)));
        } else {
            self.plate_body(full, fill, None);
        }
        let at = [full.left + TAG_PAD_X, center_y];
        if plate_ink.is_some() {
            self.plate_text(at, text, ink);
        } else if financial {
            self.financial_text(at, text, ink);
        } else {
            self.text(
                at,
                text,
                Align::Left,
                (FontRole::Monospace, TAG_FONT_PT),
                ink,
            );
        }
        if !with_close {
            return;
        }
        let button = (self.desk.close_button)(self.frame.tag_right, center_y);
        // Only a plate's glyph dims at rest; the others keep their one ink.
        let lit = plate_ink.is_none() || self.over(button);
        let glyph = with_opacity(ink, paper::close_glyph_alpha(lit));
        let divider = with_opacity(ink, CLOSE_DIVIDER_ALPHA);
        self.close_zone(button, full, glyph, (4.0, divider));
    }

    /// The tag row for a line at `y` holding `words` wide of content, the ✕
    /// zone added when `with_close`: (centre row, rect).
    fn tag_rect(&self, y: f32, words: f32, with_close: bool) -> (f32, FlowRect) {
        let button = if with_close {
            self.desk.tag_button
        } else {
            0.0
        };
        self.tag_row(y, words + button)
    }

    fn tag_row(&self, y: f32, content_w: f32) -> (f32, FlowRect) {
        let half = self.desk.tag_height / 2.0;
        let chart = self.frame.chart;
        let center_y = (self.desk.tag_center)(y, chart.top, chart.bottom);
        let right = self.frame.tag_right - self.desk.tag_gap;
        let full = FlowRect {
            left: right - content_w,
            top: center_y - half,
            right,
            bottom: center_y + half,
        };
        (center_y, full)
    }

    /// The ✕ in `button` and, `inset` from the tag's edges, a hairline
    /// between it and the words, so the zone reads as a button rather than
    /// a longer label.
    fn close_zone(
        &mut self,
        button: FlowRect,
        full: FlowRect,
        glyph: PremultipliedRgba,
        (inset, divider): (f32, PremultipliedRgba),
    ) {
        let font = (FontRole::Monospace, TAG_FONT_PT);
        self.text(centre(button), "×", Align::Centre, font, glyph);
        self.prims.push(ScenePrim::Segment(
            [
                [button.left, full.top + inset],
                [button.left, full.bottom - inset],
            ],
            Stroke {
                width: 1.0,
                ink: divider.into(),
            },
        ));
    }

    /// The position's tag wears the card grammar, not a chip: a position is
    /// a fact about the account, not an order that will fire. Its ✕ sits at
    /// the right edge on the desk's `close_button`, like every chart close.
    /// Returns the tag's rect (the handle-reveal hover zone).
    pub fn position_tag(
        &mut self,
        y: f32,
        side_color: PremultipliedRgba,
        side_text: &str,
        points: Option<(&str, PremultipliedRgba)>,
    ) -> FlowRect {
        let mono = (FontRole::Monospace, TAG_FONT_PT);
        // A light chart lays the label on the order plate in white, its rail
        // in the side's plate ink; Dark keeps the card in the side colour.
        let plate = self.plate(side_color);
        let ink = plate.map(|_| self.color(Token::OrderPlateInk));
        let side_color = plate.map_or(side_color, |(_, rail)| rail);
        let side_ink = match ink {
            Some(ink) => ink,
            None if self.theme.dark => side_color,
            None => self.color(Token::TextPrimary),
        };
        let [side_w, _] = self.measure.measure(side_text, mono.0, mono.1);
        let points_w = points.map(|(text, _)| self.measure.measure(text, mono.0, mono.1)[0]);
        let rail = 3.0;
        let mut content_w = rail + TAG_PAD_X + side_w + TAG_PAD_X + self.desk.tag_button;
        if let Some(width) = points_w {
            content_w += width + TAG_PAD_X;
        }
        let (center_y, full) = self.tag_row(y, content_w);
        let (body, edge) = plate.map_or_else(
            || (self.color(Token::Inset), self.color(Token::Border)),
            |(p, _)| (p, p),
        );
        let bounds = corners(full);
        self.prims
            .push(ScenePrim::Rect(bounds, TAG_RADIUS_PX, body.into()));
        self.prims.push(ScenePrim::RectStroke(
            bounds,
            TAG_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: edge.into(),
            },
        ));
        // The side rail rides the card's left edge.
        self.prims.push(ScenePrim::Plate(
            [
                full.left + 1.0,
                full.top + 1.0,
                full.left + 1.0 + rail,
                full.bottom - 1.0,
            ],
            [2.0, 0.0, 2.0, 0.0],
            side_color.into(),
            None,
        ));
        let mut x = full.left + rail + TAG_PAD_X;
        self.text([x, center_y], side_text, Align::Left, mono, side_ink);
        x += side_w + TAG_PAD_X;
        if let Some((text, color)) = points {
            match ink {
                Some(ink) => self.plate_text([x, center_y], text, ink),
                None => self.financial_text([x, center_y], text, color),
            }
        }
        let button = (self.desk.close_button)(self.frame.tag_right, center_y);
        let over_button = self.over(button);
        let glyph = match ink {
            Some(ink) => with_opacity(ink, paper::close_glyph_alpha(over_button)),
            None if over_button => self.color(Token::TextPrimary),
            None => self.color(Token::TextMuted),
        };
        let divider = ink.map_or(edge, |ink| with_opacity(ink, CLOSE_DIVIDER_ALPHA));
        self.close_zone(button, full, glyph, (3.0, divider));
        full
    }

    /// A labelled `SL`/`TP` handle on the entry line: quiet control fill,
    /// the leg's own colour on hover.
    pub fn bracket_handle(&mut self, rect: FlowRect, label: &str, leg_color: PremultipliedRgba) {
        let hovered = self.over(rect);
        let bounds = corners(rect);
        let control = self.color(Token::Control);
        self.prims
            .push(ScenePrim::Rect(bounds, TAG_RADIUS_PX, control.into()));
        let edge = if hovered {
            leg_color
        } else {
            self.color(Token::Border)
        };
        self.prims.push(ScenePrim::RectStroke(
            bounds,
            TAG_RADIUS_PX,
            Stroke {
                width: 1.0,
                ink: edge.into(),
            },
        ));
        let ink = self.color(if hovered {
            Token::TextPrimary
        } else {
            Token::TextMuted
        });
        let font = (FontRole::Monospace, HANDLE_FONT_PT);
        self.text(centre(rect), label, Align::Centre, font, ink);
    }

    /// The aim: a dashed line across `from..to` a step above a resting
    /// order's and the price on the gutter, both on `row` and left out without
    /// one (this side does not reach the price), and the label plate saying what
    /// the click sends — full fill, since while it paints the click is live; a
    /// light chart lays the paper plate, edged dashed because the order is not
    /// sent yet.
    pub fn aim(
        &mut self,
        [from, to]: [f32; 2],
        (label, text): (FlowRect, &str),
        color: PremultipliedRgba,
        (row, price): (Option<f32>, &str),
    ) {
        let (stroke, ink) = self
            .plate(color)
            .unwrap_or_else(|| (color, self.color(Token::ChipInk)));
        let width = LINE_HOVER_WIDTH_PX;
        let line_stroke = Stroke {
            width,
            ink: stroke.into(),
        };
        if let Some(row) = row {
            let line = [[from, row], [to, row]];
            self.dashed_run(line, line_stroke, ORDER_DASH_PX, ORDER_GAP_PX);
            self.level_chip(row, color, price, LevelState::Aimed);
        }
        let ink = match self.paper(color, LevelState::Aimed) {
            Some((fill, edge, ink, dashed)) => {
                self.plate_body(label, fill, Some((edge, dashed)));
                ink
            }
            None => {
                self.plate_body(label, stroke, None);
                ink
            }
        };
        let font = (FontRole::Monospace, TAG_FONT_PT);
        self.text(centre(label), text, Align::Centre, font, ink);
    }

    /// The faint line under the aim's label naming the wheel, the one path
    /// to a stop with no strategy armed.
    pub fn wheel_hint(&mut self, label: FlowRect) {
        let at = [centre(label)[0], label.bottom + 3.0];
        let ink = self.color(Token::TextSupport);
        let font = (FontRole::Body, WHEEL_HINT_PT);
        self.text(at, WHEEL_HINT, Align::TopCentre, font, ink);
    }

    /// What an armed placement waits for, bottom-left: the top-left corner
    /// belongs to the position HUD.
    pub fn armed_hint(&mut self, hint: &str) {
        let chart = self.frame.chart;
        let ink = self.color(Token::Accent);
        let font = (FontRole::Body, ARMED_HINT_PT);
        let at = [chart.left + 8.0, chart.bottom - 8.0];
        self.text(at, hint, Align::BottomLeft, font, ink);
    }

    /// The aim as another pane sees it: the aimed price as a long-dashed line
    /// across `band` and a hollow gutter chip on this pane's own axis.
    pub fn aim_echo(&mut self, band: FlowRect, y: f32, color: PremultipliedRgba, price: &str) {
        let ends = [[band.left, y], [band.right, y]];
        let stroke = Stroke {
            width: AIM_ECHO_WIDTH_PX,
            ink: color.gamma_multiply(AIM_ECHO_ALPHA).into(),
        };
        self.dashed_run(ends, stroke, AIM_ECHO_DASH_PX, AIM_ECHO_GAP_PX);
        self.hollow_gutter_chip(y, color, price);
    }

    /// A horizontal dashed run in a `dash`:`gap` rhythm whose period
    /// stretches on a very wide plot (see [`CMD_LINE_MAX_DASHES`]); the dash
    /// keeps its share of the period.
    fn dashed_run(&mut self, ends: [[f32; 2]; 2], stroke: Stroke, dash: f32, gap: f32) {
        let period = ((ends[1][0] - ends[0][0]) / CMD_LINE_MAX_DASHES).max(dash + gap);
        let on = period * dash / (dash + gap);
        self.prims
            .push(ScenePrim::Dashed(ends.to_vec(), stroke, on, period - on));
    }

    fn text(
        &mut self,
        at: [f32; 2],
        text: &str,
        align: Align,
        (font, size): (FontRole, f32),
        ink: PremultipliedRgba,
    ) {
        self.prims.push(ScenePrim::Text(TextRun {
            at,
            text: text.to_owned(),
            ink: ink.into(),
            align,
            font,
            size,
        }));
    }

    /// `text` left-anchored at `at`, each word in `ink` or, for a signed
    /// figure, in what `signed` makes of its sign.
    fn signed_text(
        &mut self,
        at: [f32; 2],
        text: &str,
        ink: PremultipliedRgba,
        signed: impl Fn(Ordering) -> PremultipliedRgba,
    ) {
        let spans = signed_words(text, self.desk.signed_figure)
            .map(|(word, figure)| {
                let ink = figure.map_or(ink, |value| signed(value.cmp(&Decimal::ZERO)));
                (word.to_owned(), Ink::from(ink))
            })
            .collect();
        self.prims.push(ScenePrim::SpanRun(SpanRun {
            at,
            align: Align::Left,
            font: FontRole::Monospace,
            size: TAG_FONT_PT,
            spans,
        }));
    }

    /// `text` on a dark plate: words in `ink`, signed figures in the plate's
    /// gain and loss inks.
    fn plate_text(&mut self, at: [f32; 2], text: &str, ink: PremultipliedRgba) {
        let (gain, loss) = (self.color(Token::PlateGain), self.color(Token::PlateLoss));
        self.signed_text(at, text, ink, |sign| match sign {
            Ordering::Greater => gain,
            Ordering::Less => loss,
            Ordering::Equal => ink,
        });
    }

    /// Financial text on the chart's inset: Dark writes it all in `color`;
    /// Light writes its words in the inset's ink and only its signed figures
    /// in the outcome ink, since a quantity or a price is no gain or loss.
    fn financial_text(&mut self, at: [f32; 2], text: &str, color: PremultipliedRgba) {
        if self.theme.dark {
            return self.signed_text(at, text, color, |_| color);
        }
        let theme = self.theme;
        let words = theme.color(paper::INSET.ink);
        self.signed_text(at, text, words, |sign| {
            theme.color(paper::plate_pnl_ink(theme, paper::INSET.fill, sign))
        });
    }
}

fn corners(rect: FlowRect) -> [f32; 4] {
    [rect.left, rect.top, rect.right, rect.bottom]
}

fn centre(rect: FlowRect) -> [f32; 2] {
    [
        (rect.left + rect.right) / 2.0,
        (rect.top + rect.bottom) / 2.0,
    ]
}

/// Whether `at` is inside `rect`, edges included.
fn holds(rect: FlowRect, [x, y]: [f32; 2]) -> bool {
    rect.left <= x && x <= rect.right && rect.top <= y && y <= rect.bottom
}

#[cfg(test)]
mod golden_tests;
