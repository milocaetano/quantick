//! The ledger's rows, the headline tiles' words and the trade list's cells as
//! paint lists: a row's card and session-box slices, a group caption, a
//! day's or session's header, a trade's plate and its two lines, the "show
//! older" row, and one row of the trade list. The window allocates each row,
//! senses the pointer and blits; what is painted, and where, is decided here.
//!
//! Every colour is resolved from the theme the caller hands in, the report
//! window's surface palette, so it travels as bytes. Coordinates are the
//! window's own; text is placed by the sizes a [`TextMeasure`] reports.

use std::cmp::Ordering;

use quantick_appearance::panel_chrome::SESSION_CAPTION;
use quantick_appearance::paper::{
    self, CARET_PX, DETAIL_PX, LINE_GAP_PX, Margin, RowFrame, RowKind, RowLook, SIDE_GAP_PX,
    TITLE_PX, TRADE_EDGE_PX, TRADE_PAD, ledger_row,
};
use quantick_appearance::scene::{
    Align, Ink, ScenePrim, Span, Spans, Stroke, TextMeasure, TextRun,
};
use quantick_appearance::{BOLD_STRIKE_PX, FontRole, ResolvedTheme, Token};
use quantick_engine::Side;
use quantick_engine::display::display_decimal;
use rust_decimal::Decimal;

use super::fit::{FACT_SEPARATOR, FittedPieces, elide_to_width, fit_trade_row};
use super::layout::TRADE_LIST_COLUMNS;
use super::ledger_rows::{ExitWords, TradeWords};
use super::{CellInk, ListCell, ReportView, SessionSource};
use crate::format::signed_figure;

/// The size the group caption, the "show older" row and the trade list are
/// set in, in reference points.
const SMALL_PX: f32 = 10.0;

/// How far an exit line stands in from its trade's row.
const EXIT_INDENT_PX: f32 = 18.0;

/// Left padding inside a trade-list cell.
const LIST_CELL_PAD_PX: f32 = 4.0;

fn ink(theme: &ResolvedTheme, token: Token) -> Ink {
    Ink::Rgba(theme.color(token))
}

fn inset([left, top, right, bottom]: [f32; 4], margin: Margin) -> [f32; 4] {
    [
        left + margin.left,
        top + margin.top,
        right - margin.right,
        bottom - margin.bottom,
    ]
}

/// The card and session-box slices behind the row `rect` holds. The caller
/// clips them to `rect`, so a container's border crosses only the rows that
/// open and close it.
#[must_use]
pub fn frame_scene(frame: &RowFrame, rect: [f32; 4], theme: &ResolvedTheme) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    for layer in frame.layers.iter().flatten() {
        let slice @ [left, top, right, bottom] = inset(rect, layer.inset);
        let [top_radius, bottom_radius] = layer.corners();
        prims.push(ScenePrim::Plate(
            slice,
            [top_radius, top_radius, bottom_radius, bottom_radius],
            ink(theme, layer.fill),
            None,
        ));
        let [up, down] = layer.reach();
        let outline = [left + 0.5, top - up + 0.5, right - 0.5, bottom + down - 0.5];
        let stroke = Stroke {
            width: 1.0,
            ink: ink(theme, layer.stroke),
        };
        prims.push(ScenePrim::RectStroke(outline, layer.radius, stroke));
    }
    prims
}

/// A group caption inside the ledger, before its trade rows: THIS SESSION
/// or EARLIER SESSIONS, bold on the panel's ground.
#[must_use]
pub fn group_header_scene(
    [left, _, _, bottom]: [f32; 4],
    label: &str,
    count: usize,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    // Bold: the theme bundles one weight, so the words are struck twice.
    [0.0, BOLD_STRIKE_PX]
        .map(|nudge| {
            ScenePrim::Text(TextRun {
                at: [left + 2.0 + nudge, bottom - 4.0],
                text: format!("{label} · {count}"),
                ink: ink(theme, SESSION_CAPTION.ink),
                align: Align::BottomLeft,
                font: FontRole::Monospace,
                size: SMALL_PX,
            })
        })
        .into()
}

/// The "show older" control at the foot of the saved history, led by
/// `caret`: it names how many trades are still held back.
#[must_use]
pub fn more_row_scene(
    [left, top, right, bottom]: [f32; 4],
    caret: &str,
    remaining: usize,
    hovered: bool,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    let body @ [x0, y0, x1, y1] = [left + 6.0, top + 4.0, right - 6.0, bottom - 4.0];
    let fill = if hovered {
        Token::HoverFill
    } else {
        Token::Control
    };
    vec![
        ScenePrim::Rect(body, 4.0, ink(theme, fill)),
        ScenePrim::Text(TextRun {
            at: [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
            text: format!("{caret}  show older · {remaining} more saved"),
            ink: ink(theme, Token::TextMuted),
            align: Align::Centre,
            font: FontRole::Monospace,
            size: SMALL_PX,
        }),
    ]
}

/// One piece of a line's words: its ink, font and size.
type Piece = (Ink, FontRole, f32);

/// How a line's figure is spelt, in the monospace font at `size`: its words
/// in `words`, each signed number in `signed`'s ink for its sign (below,
/// at and above zero).
#[derive(Clone, Copy)]
struct Figures {
    size: f32,
    words: Ink,
    signed: [Ink; 3],
}

impl Figures {
    /// The ledger's figures: signed numbers in `look`'s gain and loss inks.
    fn of_look(size: f32, words: Ink, look: &RowLook, theme: &ResolvedTheme) -> Self {
        let signed = [Ordering::Less, Ordering::Equal, Ordering::Greater]
            .map(|sign| ink(theme, look.pnl_ink(sign)));
        Self {
            size,
            words,
            signed,
        }
    }

    /// Quiet secondary figures: all words and numbers in `words` ink, without
    /// the gain/loss highlight reserved for the primary figure.
    fn quiet(size: f32, words: Ink) -> Self {
        Self {
            size,
            words,
            signed: [words; 3],
        }
    }

    /// `text` word by word, each signed figure in its ink.
    fn spans(&self, text: &str) -> Vec<Span> {
        let signed = |value: Decimal| match value.cmp(&Decimal::ZERO) {
            Ordering::Less => self.signed[0],
            Ordering::Equal => self.signed[1],
            Ordering::Greater => self.signed[2],
        };
        text.split_inclusive(char::is_whitespace)
            .map(|word| {
                Span::plain(
                    word,
                    signed_figure(word).map_or(self.words, signed),
                    FontRole::Monospace,
                    self.size,
                )
            })
            .collect()
    }

    fn measure(&self, measure: &dyn TextMeasure, text: &str) -> [f32; 2] {
        measure.measure(text, FontRole::Monospace, self.size)
    }
}

/// How wide piece `index` of `pieces` paints; past the last piece, how wide
/// the figure does.
fn widths<'p>(
    measure: &'p dyn TextMeasure,
    pieces: &'p [Piece],
    figures: Figures,
) -> impl Fn(usize, &str) -> f32 + 'p {
    move |index, text| match pieces.get(index) {
        Some((_, font, size)) => measure.measure(text, *font, *size)[0],
        None => figures.measure(measure, text)[0],
    }
}

/// Which side of a line reads bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bold {
    Left,
    Right,
    Neither,
}

/// One line's words from the left and its figure flush right, never wrapped
/// (`report::fit`); a stacked line puts the figure under the words.
struct Line {
    left: Vec<Span>,
    right: Vec<Span>,
    left_height: f32,
    /// The figure's width and height; zero when there is none.
    right_size: [f32; 2],
    stacked: bool,
}

impl Line {
    /// A fitted line, each piece in its font and ink.
    fn of(
        pieces: &[Piece],
        fitted: &FittedPieces,
        figures: Figures,
        measure: &dyn TextMeasure,
    ) -> Self {
        let (mut left, mut left_height) = (Vec::new(), 0.0_f32);
        for ((ink, font, size), text) in pieces.iter().zip(&fitted.left) {
            if !text.is_empty() {
                left_height = left_height.max(measure.measure(text, *font, *size)[1]);
                left.push(Span::plain(text.clone(), *ink, *font, *size));
            }
        }
        let right = &fitted.right;
        Self {
            left,
            right: figures.spans(right),
            left_height,
            right_size: if right.is_empty() {
                [0.0; 2]
            } else {
                figures.measure(measure, right)
            },
            stacked: fitted.stacked,
        }
    }

    fn height(&self) -> f32 {
        let (left, right) = (self.left_height, self.right_size[1]);
        if self.stacked {
            left + right
        } else {
            left.max(right)
        }
    }

    /// The line at `at`, `width` wide, both parts centred on one line unless
    /// stacked; `bold` strikes one part twice.
    fn paint(&self, prims: &mut Vec<ScenePrim>, [x, y]: [f32; 2], width: f32, bold: Bold) {
        let (left, right, height) = (self.left_height, self.right_size[1], self.height());
        let centre = |part: f32| {
            if self.stacked {
                0.0
            } else {
                (height - part) / 2.0
            }
        };
        let mut put = |at: [f32; 2], runs: &[Span], centred: bool| {
            if !runs.is_empty() {
                let runs = runs.to_vec();
                prims.push(ScenePrim::Spans(Spans { at, runs, centred }));
            }
        };
        let left_y = y + centre(left);
        if bold == Bold::Left {
            put([x + BOLD_STRIKE_PX, left_y], &self.left, true);
        }
        put([x, left_y], &self.left, true);
        let right_at = [
            x + (width - self.right_size[0]),
            y + if self.stacked { left } else { centre(right) },
        ];
        if bold == Bold::Right {
            put(
                [right_at[0] + BOLD_STRIKE_PX, right_at[1]],
                &self.right,
                false,
            );
        }
        put(right_at, &self.right, false);
    }
}

/// Fits a header's pieces to a width, given each piece's measured width.
pub type HeadFit<'a> = dyn Fn(f32, &[&str], &dyn Fn(usize, &str) -> f32) -> FittedPieces + 'a;

/// A header's words: its fold caret, an optional glyph in its own ink, the
/// title's pieces, and an optional quieter secondary figure painted below the
/// primary right figure.
pub struct HeadWords<'a> {
    pub caret: &'a str,
    pub glyph: Option<(&'a str, Token)>,
    pub title: &'a [&'a str],
    pub behind: &'a str,
}

/// How a header stands: its look, padding and bold side; `folded`, it
/// closes its container; `lit`, it takes the hover fill.
pub struct HeadStyle {
    pub look: RowLook,
    pub pad: Margin,
    pub bold: Bold,
    pub folded: bool,
    pub lit: bool,
}

/// A day's or a session's header, laid out for a width: a large caret, an
/// optional glyph and the title's pieces, its primary figure flush right,
/// and its secondary figure smaller and quieter below it, inside its padding,
/// on its own plate.
pub struct Head {
    line: Line,
    behind: Option<(Vec<Span>, [f32; 2])>,
    style: HeadStyle,
    /// The line's width inside the padding.
    width: f32,
}

impl Head {
    /// The header `available` points wide.
    #[must_use]
    pub fn lay(
        words: &HeadWords<'_>,
        style: HeadStyle,
        fit: &HeadFit<'_>,
        available: f32,
        theme: &ResolvedTheme,
        measure: &dyn TextMeasure,
    ) -> Self {
        let words_ink = ink(theme, style.look.ink);
        let mut texts = vec![format!("{} ", words.caret)];
        let mut pieces: Vec<Piece> = vec![(words_ink, FontRole::Body, CARET_PX)];
        if let Some((glyph, token)) = words.glyph {
            texts.push(format!("{glyph} "));
            pieces.push((ink(theme, token), FontRole::Body, 10.0));
        }
        for piece in words.title {
            texts.push((*piece).to_owned());
            pieces.push((words_ink, FontRole::Monospace, TITLE_PX));
        }
        let detail = ink(theme, style.look.detail);
        let style = HeadStyle {
            look: style.look.lit_if(style.lit),
            ..style
        };
        let figures = Figures::of_look(TITLE_PX, detail, &style.look, theme);
        let width = (available - style.pad.left - style.pad.right).max(1.0);
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        let fitted = fit(width, &texts, &widths(measure, &pieces, figures));
        let behind = (!words.behind.is_empty() && fitted.right.contains(FACT_SEPARATOR))
            .then(|| {
                let quiet = Figures::quiet(DETAIL_PX, detail);
                let text = elide_to_width(words.behind, width, |t| quiet.measure(measure, t)[0]);
                (!text.is_empty()).then(|| (quiet.spans(&text), quiet.measure(measure, &text)))
            })
            .flatten();
        Self {
            line: Line::of(&pieces, &fitted, figures, measure),
            behind,
            style,
            width,
        }
    }

    /// The header's height with its padding.
    #[must_use]
    pub fn height(&self) -> f32 {
        let behind = self
            .behind
            .as_ref()
            .map_or(0.0, |(_, size)| LINE_GAP_PX + size[1]);
        self.line.height() + behind + self.style.pad.top + self.style.pad.bottom
    }

    /// The header in `rect`, `hovered` or not.
    #[must_use]
    pub fn scene(&self, rect: [f32; 4], hovered: bool, theme: &ResolvedTheme) -> Vec<ScenePrim> {
        let HeadStyle {
            look, pad, folded, ..
        } = &self.style;
        let mut prims = Vec::new();
        if let Some(fill) = look.fill_at(self.style.lit || hovered, false) {
            let radius = (look.radius - 1.0).max(0.0);
            let foot = if *folded { radius } else { 0.0 };
            let [left, top, right, bottom] = rect;
            let plate = [left + 1.0, top + 1.0, right - 1.0, bottom - 1.0];
            let corners = [radius, radius, foot, foot];
            prims.push(ScenePrim::Plate(plate, corners, ink(theme, fill), None));
        }
        let at = [rect[0] + pad.left, rect[1] + pad.top];
        self.line.paint(&mut prims, at, self.width, self.style.bold);
        if let Some((runs, size)) = &self.behind {
            let behind_at = [
                at[0] + (self.width - size[0]),
                at[1] + self.line.height() + LINE_GAP_PX,
            ];
            prims.push(ScenePrim::Spans(Spans {
                at: behind_at,
                runs: runs.clone(),
                centred: false,
            }));
        }
        prims
    }
}

/// A trade row's paint: its plate, its side rule (to be clipped to the
/// box beside it, so the plate's rounded left edge shows), then its words.
pub struct TradeScene {
    pub plate: Vec<ScenePrim>,
    pub edge: Option<([f32; 4], ScenePrim)>,
    pub words: Vec<ScenePrim>,
}

/// A trade's plate in its card colour, its side rule and its two lines as
/// [`fit_trade_row`] words them, laid out for a width.
pub struct TradeRow {
    look: RowLook,
    selected: bool,
    first: Line,
    second: Line,
    lead_below: bool,
    /// The lines' width inside the side rule and padding.
    width: f32,
}

impl TradeRow {
    /// The row `available` points wide. `play` is the glyph a replayed
    /// trade's source mark wears, `carets` the closed and open exit list's.
    #[must_use]
    pub fn lay(
        words: &TradeWords<'_>,
        selected: bool,
        play: &str,
        carets: [&str; 2],
        available: f32,
        theme: &ResolvedTheme,
        measure: &dyn TextMeasure,
    ) -> Self {
        let long = words.side == Side::Buy;
        let look = ledger_row(
            theme.dark,
            RowKind::Trade {
                long,
                result: words.result,
            },
        );
        let words_ink = ink(theme, look.ink);
        let detail = ink(theme, look.detail_at(selected));
        let (mark, mark_token) = source_mark(words.source, &look, play);
        let mut reason = words.detail[2].clone();
        if let Some(open) = words.caret {
            let caret = carets[usize::from(open)];
            reason = reason.replacen("exits", &format!("exits {caret}"), 1);
        }
        let text = words.row_text(mark, &reason);
        let title = |ink| (ink, FontRole::Monospace, TITLE_PX);
        let small = |ink| (ink, FontRole::Monospace, DETAIL_PX);
        let head = [title(words_ink), title(detail)];
        let mut lower = vec![small(ink(theme, mark_token))];
        lower.extend([small(detail); 4]);
        let width = (available - TRADE_EDGE_PX - TRADE_PAD.left - TRADE_PAD.right).max(1.0);
        let lead = Figures::of_look(TITLE_PX, words_ink, &look, theme);
        let behind = Figures::quiet(DETAIL_PX, detail);
        let (one, two) = (
            widths(measure, &head, lead),
            widths(measure, &lower, behind),
        );
        let fit = fit_trade_row(width, SIDE_GAP_PX, &text, one, two);
        let under = if fit.lead_below { lead } else { behind };
        Self {
            look,
            selected,
            first: Line::of(&head, &fit.head, lead, measure),
            second: Line::of(&lower, &fit.detail, under, measure),
            lead_below: fit.lead_below,
            width,
        }
    }

    /// The plate's height.
    #[must_use]
    pub fn height(&self) -> f32 {
        TRADE_PAD.top + self.first.height() + LINE_GAP_PX + self.second.height() + TRADE_PAD.bottom
    }

    /// The row on `plate`, `hovered` or not.
    #[must_use]
    pub fn scene(&self, plate: [f32; 4], hovered: bool, theme: &ResolvedTheme) -> TradeScene {
        let (look, radius) = (&self.look, self.look.radius);
        let fill = look.fill_at(hovered, self.selected);
        let fill = fill.map(|fill| ScenePrim::Rect(plate, radius, ink(theme, fill)));
        let [left, top, _, bottom] = plate;
        let edge = look.edge.map(|edge| {
            let rule = [left, top, left + TRADE_EDGE_PX, bottom];
            (rule, ScenePrim::Rect(plate, radius, ink(theme, edge)))
        });
        let at = [left + (TRADE_EDGE_PX + TRADE_PAD.left), top + TRADE_PAD.top];
        let below = [at[0], at[1] + (self.first.height() + LINE_GAP_PX)];
        let mut words = Vec::new();
        self.first.paint(&mut words, at, self.width, Bold::Right);
        let bold = [Bold::Neither, Bold::Right][usize::from(self.lead_below)];
        self.second.paint(&mut words, below, self.width, bold);
        TradeScene {
            plate: fill.into_iter().collect(),
            edge,
            words,
        }
    }
}

/// The mark a trade's detail line leads with, and its ink: nothing for a
/// broker row, `play` for a replay, `Sim` for the live simulator.
fn source_mark<'a>(
    source: Option<SessionSource>,
    look: &RowLook,
    play: &'a str,
) -> (&'a str, Token) {
    match source {
        // The account mode is the row's hover ([`TradeWords::hover`]).
        Some(SessionSource::Broker(_)) => ("", Token::Warn),
        Some(SessionSource::Replay) => (play, look.mark.unwrap_or(Token::Amber)),
        Some(SessionSource::Live) => ("Sim", look.detail),
        None => ("?", look.detail),
    }
}

/// Height of one exit line under an opened trade: primary result on line one,
/// secondary figure smaller and quieter below it.
#[must_use]
pub fn exit_line_height(measure: &dyn TextMeasure) -> f32 {
    let lead = measure.measure("0", FontRole::Monospace, TITLE_PX)[1];
    let behind = measure.measure("0", FontRole::Monospace, DETAIL_PX)[1];
    TRADE_PAD.top + lead + LINE_GAP_PX + behind + TRADE_PAD.bottom
}

/// One exit line under an opened trade, `rect` wide: its words indented from
/// the left, its primary result flush right and its secondary figure smaller
/// and quieter below it, on the hover or selection fill.
#[must_use]
pub fn exit_line_scene(
    rect @ [left, top, right, bottom]: [f32; 4],
    words: &ExitWords,
    hovered: bool,
    selected: bool,
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let long = words.outcome != Ordering::Less;
    let look = ledger_row(
        theme.dark,
        RowKind::Trade {
            long,
            result: Some(words.outcome),
        },
    );
    let fill = look.fill_at(hovered, selected);
    let mut prims: Vec<ScenePrim> = fill
        .map(|fill| ScenePrim::Rect(rect, look.radius, ink(theme, fill)))
        .into_iter()
        .collect();
    let words_ink = ink(theme, look.ink);
    let detail = ink(theme, look.detail_at(selected));
    let lead = Figures::of_look(TITLE_PX, words_ink, &look, theme);
    let behind = Figures::quiet(DETAIL_PX, detail);
    let [lead_w, lead_h] = lead.measure(measure, &words.result.0);
    let text_h = measure.measure(&words.text, FontRole::Monospace, DETAIL_PX)[1];
    let text_y = (top + bottom - text_h) / 2.0;
    prims.push(ScenePrim::Spans(Spans {
        at: [left + EXIT_INDENT_PX, text_y],
        runs: vec![Span::plain(
            words.text.clone(),
            detail,
            FontRole::Monospace,
            DETAIL_PX,
        )],
        centred: false,
    }));
    let right_edge = right - TRADE_PAD.right;
    let has_behind = !words.result.1.is_empty();
    let lead_y = if has_behind {
        let [_, behind_h] = behind.measure(measure, &words.result.1);
        (top + bottom - (lead_h + LINE_GAP_PX + behind_h)) / 2.0
    } else {
        (top + bottom - lead_h) / 2.0
    };
    let lead_runs = lead.spans(&words.result.0);
    let lead_x = right_edge - lead_w;
    prims.push(ScenePrim::Spans(Spans {
        at: [lead_x + BOLD_STRIKE_PX, lead_y],
        runs: lead_runs.clone(),
        centred: false,
    }));
    prims.push(ScenePrim::Spans(Spans {
        at: [lead_x, lead_y],
        runs: lead_runs,
        centred: false,
    }));
    if has_behind {
        let [behind_w, _] = behind.measure(measure, &words.result.1);
        prims.push(ScenePrim::Spans(Spans {
            at: [right_edge - behind_w, lead_y + lead_h + LINE_GAP_PX],
            runs: behind.spans(&words.result.1),
            centred: false,
        }));
    }
    prims
}

/// One headline tile's words: caption, value with its unit, its ink, and
/// the denominator line under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub label: &'static str,
    pub value: String,
    pub ink: Token,
    pub subline: String,
}

/// The three headline tiles: NET (the one coloured number in the window),
/// WIN RATE and PROFIT FACTOR, each with its denominator under it.
#[must_use]
pub fn tiles(view: &ReportView, theme: &ResolvedTheme) -> [Tile; 3] {
    let report = &view.report;
    let sign = view.net_tint.cmp(&Decimal::ZERO);
    let rate = report.win_rate_pct;
    let factor = report.profit_factor;
    [
        Tile {
            label: "NET",
            value: view.net_text.0.clone(),
            ink: paper::pnl_ink(theme, Token::Inset, sign),
            subline: format!("{} trades · {}", report.trades, view.net_text.1),
        },
        Tile {
            label: "WIN RATE",
            value: rate.map_or_else(|| "—".to_owned(), |rate| display_decimal(rate.round_dp(0)))
                + "%",
            ink: Token::TextPrimary,
            subline: format!(
                "{} W · {} L · {} scratch",
                report.wins, report.losses, report.scratches
            ),
        },
        Tile {
            label: "PROFIT FACTOR",
            value: factor.map_or_else(|| "—".to_owned(), display_decimal),
            ink: Token::TextPrimary,
            subline: format!(
                "+{} / -{}",
                display_decimal(report.gross_profit),
                display_decimal(report.gross_loss)
            ),
        },
    ]
}

/// One trade-list row's cells: its primary text, optional secondary subline,
/// and ink, column by column.
pub type ListCells = [ListCell; 11];

/// The trade list's column widths: each column's floor (scaled with the
/// theme's layout) or its widest caption or cell, so the header and every
/// row agree where a column begins and no value is cut.
#[must_use]
pub fn list_widths(
    rows: impl IntoIterator<Item = ListCells>,
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<f32> {
    let width = |text: &str, size: f32| measure.measure(text, FontRole::Monospace, size)[0];
    let scale = theme.typography.layout_scale();
    let mut widths: Vec<f32> = TRADE_LIST_COLUMNS
        .iter()
        .map(|(label, floor)| (floor * scale).max(width(label, SMALL_PX) + 8.0))
        .collect();
    for cells in rows {
        for (cell, column) in cells.iter().zip(&mut widths) {
            let main_size = if cell.sub.is_empty() {
                SMALL_PX
            } else {
                TITLE_PX
            };
            let cell_w = width(&cell.text, main_size).max(width(&cell.sub, SMALL_PX));
            *column = column.max(cell_w + 2.0 * LIST_CELL_PAD_PX);
        }
    }
    widths
}

/// A trade-list row: the header, or a trade's cells by its ordinal.
pub enum ListRow<'a> {
    Header,
    Trade(usize, &'a ListCells),
}

/// One trade-list row in `rect`, its cells at `widths`: the header with its
/// rule under it, or a trade on its hover fill or alternate band. Cells with
/// a secondary line (P&L) paint the primary figure larger and highlighted
/// above the smaller, quieter secondary figure.
#[must_use]
pub fn list_row_scene(
    rect @ [left, top, right, bottom]: [f32; 4],
    row: &ListRow<'_>,
    hovered: bool,
    widths: &[f32],
    theme: &ResolvedTheme,
    measure: &dyn TextMeasure,
) -> Vec<ScenePrim> {
    let mut prims = Vec::new();
    let cells: Vec<(&str, &str, Token)> = match row {
        ListRow::Header => TRADE_LIST_COLUMNS
            .iter()
            .map(|(label, _)| (*label, "", Token::TextFaint))
            .collect(),
        ListRow::Trade(ordinal, cells) => {
            if hovered {
                prims.push(ScenePrim::Rect(rect, 0.0, ink(theme, Token::HoverFill)));
            } else if ordinal % 2 == 1 {
                prims.push(ScenePrim::Rect(rect, 0.0, ink(theme, Token::Inset)));
            }
            cells
                .iter()
                .map(|cell| {
                    (
                        cell.text.as_str(),
                        cell.sub.as_str(),
                        cell_ink(cell.ink, theme),
                    )
                })
                .collect()
        }
    };
    let centre = (top + bottom) / 2.0;
    let quiet = Figures::quiet(SMALL_PX, ink(theme, Token::TextMuted));
    let mut x = left;
    for ((text, sub, token), width) in cells.into_iter().zip(widths) {
        if sub.is_empty() {
            let figures = financial(ink(theme, token), SMALL_PX, theme);
            let height = figures.measure(measure, text)[1];
            if !text.is_empty() {
                prims.push(ScenePrim::Spans(Spans {
                    at: [x + LIST_CELL_PAD_PX, centre - height / 2.0],
                    runs: figures.spans(text),
                    centred: false,
                }));
            }
        } else {
            let lead = financial(ink(theme, token), TITLE_PX, theme);
            let lead_h = lead.measure(measure, text)[1];
            let sub_h = quiet.measure(measure, sub)[1];
            let top_y = centre - (lead_h + LINE_GAP_PX + sub_h) / 2.0;
            let lead_runs = lead.spans(text);
            let lead_x = x + LIST_CELL_PAD_PX;
            prims.push(ScenePrim::Spans(Spans {
                at: [lead_x + BOLD_STRIKE_PX, top_y],
                runs: lead_runs.clone(),
                centred: false,
            }));
            prims.push(ScenePrim::Spans(Spans {
                at: [lead_x, top_y],
                runs: lead_runs,
                centred: false,
            }));
            prims.push(ScenePrim::Spans(Spans {
                at: [lead_x, top_y + lead_h + LINE_GAP_PX],
                runs: quiet.spans(sub),
                centred: false,
            }));
        }
        x += width;
    }
    if matches!(row, ListRow::Header) {
        let rule = Stroke {
            width: 1.0,
            ink: ink(theme, Token::Border),
        };
        prims.push(ScenePrim::Segment([[left, bottom], [right, bottom]], rule));
    }
    prims
}

/// Financial words on the window's inset: Light writes the words in the
/// inset's ink and each signed figure in its outcome ink; Dark writes it all
/// in `color`.
fn financial(color: Ink, size: f32, theme: &ResolvedTheme) -> Figures {
    if theme.dark {
        return Figures {
            size,
            words: color,
            signed: [color; 3],
        };
    }
    let on = paper::INSET;
    let signed = [Ordering::Less, Ordering::Equal, Ordering::Greater]
        .map(|sign| ink(theme, paper::plate_pnl_ink(theme, on.fill, sign)));
    Figures {
        size,
        words: ink(theme, on.ink),
        signed,
    }
}

/// A trade-list cell's ink in the theme.
fn cell_ink(cell: CellInk, theme: &ResolvedTheme) -> Token {
    match cell {
        CellInk::Faint => Token::TextFaint,
        CellInk::Primary => Token::TextPrimary,
        CellInk::Muted => Token::TextMuted,
        CellInk::Side(side) => {
            if side == Side::Buy {
                Token::Buy
            } else {
                Token::Sell
            }
        }
        CellInk::Outcome(figure) => paper::pnl_ink(theme, Token::Inset, figure.cmp(&Decimal::ZERO)),
        CellInk::Warn => Token::Warn,
    }
}

/// The line that says the current session is there, only filtered out.
#[must_use]
pub fn hidden_live_scene(
    [left, top, _, bottom]: [f32; 4],
    indent: f32,
    hidden: usize,
    theme: &ResolvedTheme,
) -> Vec<ScenePrim> {
    vec![ScenePrim::Text(TextRun {
        at: [left + indent, (top + bottom) * 0.5],
        text: format!("current session · {hidden} hidden by filter"),
        ink: ink(theme, Token::TextFaint),
        align: Align::Left,
        font: FontRole::Monospace,
        size: SMALL_PX,
    })]
}

#[cfg(test)]
mod golden_tests;
