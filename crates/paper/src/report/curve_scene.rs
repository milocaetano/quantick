//! The equity curve as a paint list: one walk of [`ReportView::equity`] laid
//! out in the box the window allotted it, plus the hover card that reads the
//! trade under the pointer in the ledger's vocabulary.
//!
//! Every colour is resolved from the theme the caller hands in, the report
//! window's surface palette, so it travels as bytes. Coordinates are the
//! window's own; the painter blits at the origin.

use quantick_appearance::color::with_opacity;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, ResolvedTheme, Token};
use quantick_engine::civil::fmt_offset_minute;
use quantick_engine::display::display_decimal;
use rust_decimal::Decimal;

use super::ReportView;
use super::layout::{CURVE_FILL_ALPHA, CURVE_GRID_LINE_ALPHA, CURVE_GUTTER_PX, CURVE_MAX_POINTS};
use super::readout::EquityWalk;
use crate::format::position_word;

/// The size every curve word is set in, in reference points.
const WORD_SIZE: f32 = 10.0;

/// The realized equity curve, `E_k` by trade index — the closing order
/// that defines the drawdown, so calling the axis "time" would misstate
/// what is plotted. One quiet line; a diverging fill against the zero
/// baseline answers "was I ever under water?" at a glance; the deepest
/// drawdown is annotated so the number in the grid below is locatable.
///
/// `rect` is `[left, top, right, bottom]`; `pointer` is where the pointer
/// hovers, if it does. Passes run in the order the eye reads them: grid,
/// fill, baseline and line, drawdown, axis words, hover.
#[must_use]
pub fn curve_scene(
    view: &ReportView,
    walk: &EquityWalk,
    rect: [f32; 4],
    pointer: Option<[f32; 2]>,
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let [left, top, right, bottom] = rect;
    let curve = CurveFrame {
        theme,
        rect,
        plot: [
            left + CURVE_GUTTER_PX,
            top + 4.0,
            right - 4.0,
            bottom - 14.0,
        ],
        n: view.rows.len(),
        trades: view.report.trades as usize,
        low: walk.low,
        span: (walk.high - walk.low).max(f32::EPSILON),
        walk,
        prims: Vec::new(),
    };
    curve.paint(view, pointer, measure)
}

/// One frame of the curve: where it is painted and how a trade index and
/// an equity value map into it.
struct CurveFrame<'a> {
    theme: &'a ResolvedTheme,
    rect: [f32; 4],
    /// The plotting area inside `rect`, past the tick gutter.
    plot: [f32; 4],
    /// Trades plotted; the walk holds `n + 1` points.
    n: usize,
    /// Positions behind the curve; `n` counts its exits.
    trades: usize,
    low: f32,
    span: f32,
    walk: &'a EquityWalk,
    prims: Vec<ScenePrim>,
}

impl CurveFrame<'_> {
    fn paint(
        mut self,
        view: &ReportView,
        pointer: Option<[f32; 2]>,
        measure: &dyn TextMeasure,
    ) -> Vec<ScenePrim> {
        self.grid();
        let stride = self.walk.stride(CURVE_MAX_POINTS);
        self.fill_and_line(stride);
        if let Some((peak, trough, _)) = self.walk.drawdown {
            self.drawdown(peak, trough, measure);
        }
        self.axis_words(stride);
        // Hover: snap to the nearest trade index and answer in the ledger's
        // vocabulary, so the two surfaces never disagree.
        let [left, top, right, bottom] = self.plot;
        if let Some([x, y]) = pointer
            && (left..=right).contains(&x)
            && (top..=bottom).contains(&y)
        {
            self.hover([x, y], view, measure);
        }
        self.prims
    }

    fn ink(&self, token: Token) -> Ink {
        Ink::Rgba(self.theme.color(token))
    }

    fn stroke(&self, width: f32, token: Token) -> Stroke {
        Stroke {
            width,
            ink: self.ink(token),
        }
    }

    fn word(&mut self, at: [f32; 2], align: Align, text: String, font: FontRole, token: Token) {
        let ink = self.ink(token);
        self.prims.push(ScenePrim::Text(TextRun {
            at,
            text,
            ink,
            align,
            font,
            size: WORD_SIZE,
        }));
    }

    fn x_at(&self, k: f32) -> f32 {
        let [left, _, right, _] = self.plot;
        left + (right - left) * k / (self.n as f32)
    }

    fn y_at(&self, value: f32) -> f32 {
        let [_, top, _, bottom] = self.plot;
        bottom - (value - self.low) / self.span * (bottom - top)
    }

    /// Gridlines + y ticks at the floor, zero and the ceiling.
    fn grid(&mut self) {
        let [left, _, right, _] = self.plot;
        let grid = with_opacity(self.theme.color(Token::Control), CURVE_GRID_LINE_ALPHA);
        let line = Stroke {
            width: 1.0,
            ink: Ink::Rgba(grid),
        };
        let mut ticks = vec![self.low, 0.0, self.walk.high];
        ticks.dedup_by(|a, b| (*a - *b).abs() < f32::EPSILON);
        for tick in ticks {
            let y = self.y_at(tick);
            self.prims
                .push(ScenePrim::Segment([[left, y], [right, y]], line));
            let text =
                display_decimal(Decimal::from_f64_retain(f64::from(tick)).unwrap_or_default());
            let at = [left - 6.0, y];
            self.word(
                at,
                Align::Right,
                text,
                FontRole::Monospace,
                Token::TextFaint,
            );
        }
    }

    /// Diverging fill to the zero baseline: gains and losses each in their
    /// own area colour (`paper::equity_area`), split where the walk crosses
    /// zero (`EquityWalk::fill_pieces`). Then the zero baseline over the
    /// fill, and the line over everything.
    fn fill_and_line(&mut self, stride: usize) {
        let [left, top, right, bottom] = self.plot;
        let dark = self.theme.dark;
        for piece in self.walk.fill_pieces(stride) {
            let area = quantick_appearance::paper::equity_area(dark, piece.gain);
            let fill = Ink::Rgba(with_opacity(self.theme.color(area), CURVE_FILL_ALPHA));
            let corners = piece.corners.into_iter();
            let corners = corners.map(|(k, value)| [self.x_at(k), self.y_at(value)]);
            self.prims.push(ScenePrim::Polygon(corners.collect(), fill));
        }
        let zero_y = self.y_at(0.0);
        let baseline = self.stroke(1.0, Token::Border);
        let baseline = ScenePrim::Segment([[left, zero_y], [right, zero_y]], baseline);
        self.prims.push(baseline);
        let equity = &self.walk.plot;
        let drawn = self.walk.drawn(stride).into_iter();
        let points = drawn.map(|k| [self.x_at(k as f32), self.y_at(equity[k])]);
        let line = ScenePrim::Line(points.collect(), self.stroke(1.5, Token::TextPrimary));
        self.prims.push(line);
        if self.n == 1 {
            let dot = [self.x_at(1.0), self.y_at(equity[1])];
            let ink = self.ink(Token::TextPrimary);
            self.prims.push(ScenePrim::Circle(dot, 2.0, ink));
            let centre = [(left + right) / 2.0, (top + bottom) / 2.0];
            let text = "one trade — no curve yet".to_owned();
            self.word(
                centre,
                Align::Centre,
                text,
                FontRole::Monospace,
                Token::TextFaint,
            );
        }
    }

    /// The deepest drawdown, locatable: its peak level dotted, the drop
    /// solid, the number on a chip at the drop's midpoint.
    fn drawdown(&mut self, peak: usize, trough: usize, measure: &dyn TextMeasure) {
        if trough > self.n {
            return;
        }
        let peak_x = self.x_at(peak as f32);
        let peak_y = self.y_at(self.walk.plot[peak]);
        let trough_x = self.x_at(trough as f32);
        let trough_y = self.y_at(self.walk.plot[trough]);
        let drop = self.stroke(1.0, Token::Sell);
        let level = vec![[peak_x, peak_y], [trough_x, peak_y]];
        self.prims.push(ScenePrim::Dashed(level, drop, 2.0, 3.0));
        let drop = ScenePrim::Segment([[trough_x, peak_y], [trough_x, trough_y]], drop);
        self.prims.push(drop);
        let label = self.walk.drawdown_text();
        let chip = quantick_appearance::paper::drawdown_chip(self.theme.dark);
        let [width, height] = measure.measure(&label, FontRole::Monospace, WORD_SIZE);
        let (half_w, half_h) = ((width + 8.0) * 0.5, (height + 4.0) * 0.5);
        let centre = [(peak_x + trough_x) / 2.0, (peak_y + trough_y) / 2.0];
        let (min_x, min_y) = (centre[0] - half_w, centre[1] - half_h);
        let bg = [min_x, min_y, centre[0] + half_w, centre[1] + half_h];
        self.prims
            .push(ScenePrim::Rect(bg, 2.0, self.ink(chip.fill)));
        let at = [min_x + 4.0, min_y + 2.0];
        self.word(at, Align::TopLeft, label, FontRole::Monospace, chip.ink);
    }

    /// Axis words: first and last trade index, with the unit between them,
    /// and the downsampling note when the line skips trades.
    fn axis_words(&mut self, stride: usize) {
        let [left, top, right, _] = self.plot;
        let bottom = self.rect[3];
        let (mono, faint) = (FontRole::Monospace, Token::TextFaint);
        self.word(
            [left, bottom],
            Align::BottomLeft,
            "1".to_owned(),
            mono,
            faint,
        );
        let last = self.trades.to_string();
        self.word([right, bottom], Align::BottomRight, last, mono, faint);
        let centre = (left + right) / 2.0;
        let unit = "trades".to_owned();
        self.word([centre, bottom], Align::BottomCentre, unit, mono, faint);
        if stride > 1 {
            let note = format!(
                "curve downsampled to ~{CURVE_MAX_POINTS} points; every metric uses every trade"
            );
            let at = [left + 4.0, top + 2.0];
            self.word(at, Align::TopLeft, note, FontRole::Body, Token::TextSupport);
        }
    }

    /// The crosshair at the trade nearest the pointer, and its card.
    fn hover(&mut self, pointer: [f32; 2], view: &ReportView, measure: &dyn TextMeasure) {
        let n = self.n;
        let [left, top, right, bottom] = self.plot;
        let k = (((pointer[0] - left) / (right - left)) * (n as f32))
            .round()
            .clamp(0.0, n as f32) as usize;
        let x = self.x_at(k as f32);
        let crosshair = self.stroke(1.0, Token::TextFaint);
        self.prims
            .push(ScenePrim::Segment([[x, top], [x, bottom]], crosshair));
        let head = if k == 0 {
            "start".to_owned()
        } else {
            let row = &view.rows[k - 1];
            format!(
                "#{} · {} · {} {} · {}",
                view.positions.ordinal(k - 1) + 1,
                row.symbol,
                position_word(row.trade.side),
                display_decimal(row.trade.quantity),
                view.trade_text(k - 1),
            )
        };
        let lines = [
            head,
            format!("equity {}", self.walk.text(k)),
            if k == 0 {
                String::new()
            } else {
                // The curve's stamp reads on the same clock as the list
                // under it, not on UTC: two dates for one trade in one
                // window is the confusion this goal exists to end.
                fmt_offset_minute(view.rows[k - 1].trade.closed_ms, view.tz)
            },
        ];
        self.hover_card(pointer, lines, measure);
    }

    /// A small TAG_BG hover card with up to three lines, clamped into `rect`.
    fn hover_card(&mut self, pointer: [f32; 2], lines: [String; 3], measure: &dyn TextMeasure) {
        let mono = FontRole::Monospace;
        let lines: Vec<(String, [f32; 2])> = lines
            .into_iter()
            .filter(|line| !line.is_empty())
            .map(|line| {
                let size = measure.measure(&line, mono, WORD_SIZE);
                (line, size)
            })
            .collect();
        if lines.is_empty() {
            return;
        }
        let width = lines.iter().map(|(_, [w, _])| *w).fold(0.0_f32, f32::max) + 12.0;
        let height: f32 = lines.iter().map(|(_, [_, h])| *h).sum::<f32>() + 10.0;
        let [left, top, right, _] = self.rect;
        let x = (pointer[0] + 10.0).min(right - width).max(left);
        let y = (pointer[1] + (-height - 6.0)).max(top);
        let tag = self.ink(Token::TagBg);
        self.prims
            .push(ScenePrim::Rect([x, y, x + width, y + height], 4.0, tag));
        let mut line_y = y + 5.0;
        for (line, [_, advance]) in lines {
            self.word(
                [x + 6.0, line_y],
                Align::TopLeft,
                line,
                mono,
                Token::TextPrimary,
            );
            line_y += advance;
        }
    }
}

#[cfg(test)]
#[path = "curve_scene/golden_tests.rs"]
mod golden_tests;
