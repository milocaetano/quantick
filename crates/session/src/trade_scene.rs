//! Closed-trade paint: entry/exit marks and their connectors on the chart,
//! as the one layer the window's scene painter draws.
//!
//! Which trades paint is the pane's "Show trades" choice ([`TradeDisplay`]),
//! applied by [`shown_trades`]: this session's closes, filled, and with the
//! scope `All` the market's journaled ones too, hollow, so a mark read back
//! from disk never passes for one the tape on screen printed. Each passes only
//! while its source (live, replay, broker) is on. The trade picked in the
//! ledger paints whatever the choice says, and stops once the pick is let go.
//!
//! The same test runs per trade, against the bars the pane holds *now*: a
//! fill whose instant is older than the oldest bar, or newer than the newest
//! print, paints nothing at all. A replay seek keeps the round trips (they
//! happened) and rebuilds the bars under them, so without this every earlier
//! trade would be clamped onto whichever bar sits at the edge and accumulate
//! there — marks at the start of the day for fills the tape has not reached.
//! How many were left off is said in the corner, beside the cap's own count:
//! an empty chart with trades shown must not read as a lost ledger.
//! That line says "bars", not "tape": the canvas has a surface *called* the
//! tape, and a trader reading the corner must not think the count is about
//! that lane.
//!
//! The encoding is scannable for outcomes: marks and connectors take the
//! *outcome* colour (win/loss/scratch), while direction is carried by
//! shape — a filled triangle pointing the trade's way at the entry, a
//! diamond at the exit. Both anchor to the fill *price* (the honest datum)
//! on the bar that held the fill's venue time, and every mark wears a ring
//! in the canvas colour so it survives a same-coloured candle behind it.
//!
//! A round trip whose two fills share one bar is only a small dot at its
//! entry, in the outcome colour: marks and a connector would cover the candle
//! they stand on. Its words wait for the pointer.
//!
//! With the scope `None` nothing but the pick paints; nothing is forgotten
//! either — the trades stay in the ledger and on disk.

use quantick_engine::civil::fmt_duration;
use quantick_engine::display::display_decimal;
use std::fmt::Write as _;

use quantick_appearance::color::rgba_unmultiplied;
use quantick_appearance::paper::pnl_ink;
use quantick_appearance::scene::{Align, Ink, ScenePrim, Stroke, TextMeasure, TextRun};
use quantick_appearance::{FontRole, PremultipliedRgba, ResolvedTheme, Token};
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::geometry::PriceScale;
use quantick_chart::indicator_scene::SceneLayer;
use quantick_chart::time_marks::fmt_time;
use quantick_chart_interaction::trade_display::TradeDisplay;
use quantick_engine::Side;
use quantick_engine::civil::TzOffset;
use quantick_paper::PaperAccount;
use quantick_paper::format::{Prices, exit_reason_word, position_word};
use quantick_paper::pnl::SymbolPnl;
use quantick_paper::report::chart_trades::{ChartPick, JournaledTrades};
use quantick_paper::report::{HistoryRow, SessionSource};
use quantick_trading::ClosedTrade;
use rust_decimal::prelude::ToPrimitive;

/// Entry triangle footprint (width × height), sized to read at 100% and
/// stay under one candle body.
const ENTRY_MARKER_W_PX: f32 = 11.0;
/// Entry triangle height (see `ENTRY_MARKER_W_PX`).
const ENTRY_MARKER_H_PX: f32 = 8.0;
/// Half-diagonal of the exit diamond — a 9 px mark, visibly smaller than
/// the entry triangle because an exit is a point event.
const EXIT_MARKER_RADIUS_PX: f32 = 4.5;
/// Gap between a mark's tip and the price pixel the fill owns.
const MARKER_GAP_PX: f32 = 3.0;
/// Ring around every mark, in the canvas colour, for legibility over a
/// same-coloured candle.
const MARKER_RING_PX: f32 = 1.0;
/// Connector dash length — distinct from the last-price line's 4/4 rhythm.
const CONNECTOR_DASH_PX: f32 = 2.0;
/// Connector gap (see `CONNECTOR_DASH_PX`).
const CONNECTOR_GAP_PX: f32 = 3.0;
/// Connector alpha: an annotation crossing candles, not a series.
const CONNECTOR_ALPHA: u8 = 115;
/// Emphasis width of a selected trade's connector.
const SELECTED_CONNECTOR_WIDTH_PX: f32 = 1.5;
/// Outline width of a journaled trade's hollow mark.
const HOLLOW_OUTLINE_PX: f32 = 1.5;
/// How far past a mark's edge the selection halo reaches.
const SELECTION_HALO_EXTRA_PX: f32 = 3.5;
/// At most this many trades paint, newest first; past it the paint is
/// noise (≈ one mark per 4 px on a 1600 px chart). The withheld count is
/// said out loud, never silently dropped.
const TRADE_PAINT_LIMIT: usize = 200;
/// How close (px) the pointer must be to a mark for its tooltip.
const HOVER_RADIUS_PX: f32 = 8.0;
/// Radius of the dot a round trip inside one bar paints, ring excluded.
const DOT_RADIUS_PX: f32 = 2.0;
/// Most round trips one dot's tooltip lists; the rest are counted.
const DOT_LIST_LIMIT: usize = 12;
/// The cap notice's size, and its distance from the chart's left and bottom.
const NOTE_FONT_PX: f32 = 10.0;
const NOTE_INSET_PX: [f32; 2] = [8.0, 24.0];

type Point = [f32; 2];

/// The frame geometry the paint reads, handed over by the pane.
pub struct TradeFrame<'a> {
    pub chart: FlowRect,
    pub scale: &'a PriceScale,
    /// The pane's resolved canvas colour — the marks' ring.
    pub background: PremultipliedRgba,
    /// The pointer, for the hover tooltip; `None` paints no tooltip.
    pub pointer: Option<Point>,
    pub tz: TzOffset,
    /// Words a trade's P&L the way the ticket leads with it.
    pub pnl: SymbolPnl<'a>,
    /// Writes a trade's prices in the decimals of the chart's price axis.
    pub prices: Prices,
    pub theme: &'a ResolvedTheme,
}

/// What the pane's own mappings say about a trade's fills: the slot of the
/// bar holding an instant (`None` where the bars do not reach it) and the x
/// of a slot.
pub struct TradeAxes<'a> {
    pub slot_at_time: &'a dyn Fn(i64) -> Option<usize>,
    pub x_at_slot: &'a dyn Fn(usize) -> f32,
}

/// One round trip a pane paints, and whether it was read back from a journal.
#[derive(Debug, Clone, Copy)]
pub struct ShownTrade<'a> {
    pub trade: &'a ClosedTrade,
    pub journaled: bool,
}

/// The trades `display` lets a pane paint, journaled ones first (they closed
/// earlier), then this session's: the broker's, read back from the files it
/// still writes, and the simulator's `(closes, sources)`, index-aligned; and
/// where among them the ledger's `pick` stands. The pick paints even where
/// the display hides it.
#[must_use]
pub fn shown_trades<'a>(
    display: TradeDisplay,
    (session, sources): (&'a [ClosedTrade], &[SessionSource]),
    (journaled, session_broker): (&'a [HistoryRow], &'a [HistoryRow]),
    pick: Option<ChartPick<'_>>,
) -> (Vec<ShownTrade<'a>>, Option<usize>) {
    // A file from before sources were recorded was live trading.
    let wanted = |journaled: bool, source: Option<SessionSource>| {
        let source_on = match source {
            None | Some(SessionSource::Live) => display.live,
            Some(SessionSource::Replay) => display.replay,
            Some(SessionSource::Broker(_)) => display.broker,
        };
        display.shown && (display.journaled || !journaled) && source_on
    };
    let mut shown = Vec::new();
    let mut selected = None;
    let mut offer = |trade, journaled, source, picked: bool| {
        if picked {
            selected = Some(shown.len());
        }
        if picked || wanted(journaled, source) {
            shown.push(ShownTrade { trade, journaled });
        }
    };
    let rows = (journaled.iter().map(|row| (row, true)))
        .chain(session_broker.iter().map(|row| (row, false)));
    for (row, journaled) in rows {
        let picked = matches!(pick, Some(ChartPick::Journaled(session, at))
            if row.session.as_ref() == Some(session) && row.trade_ref == at);
        offer(&row.trade, journaled, row.source, picked);
    }
    for (index, trade) in session.iter().enumerate() {
        let picked = pick == Some(ChartPick::Session(index));
        offer(trade, false, sources.get(index).copied(), picked);
    }
    (shown, selected)
}

/// [`shown_trades`] over `account`'s session closes and `journaled`'s rows.
#[must_use]
pub fn account_trades<'a>(
    display: TradeDisplay,
    account: &'a PaperAccount,
    journaled: &'a JournaledTrades,
    pick: Option<ChartPick<'_>>,
) -> (Vec<ShownTrade<'a>>, Option<usize>) {
    let session = (account.simulator_trades(), account.session_trade_sources());
    let journal = (journaled.rows(), journaled.session_broker_rows());
    shown_trades(display, session, journal, pick)
}

/// Where the picked trade's two marks stand, so the host can tell a click on
/// the pick from one outside it; `None` with no pick or where these bars do
/// not reach its fills.
#[must_use]
pub fn picked_marks(
    frame: &TradeFrame<'_>,
    trades: &[ShownTrade<'_>],
    selected: Option<usize>,
    axes: &TradeAxes<'_>,
) -> Option<[Point; 2]> {
    let trade = trades.get(selected?)?.trade;
    endpoints(frame, trade, axes).map(|(entry, exit, _)| [entry, exit])
}

/// Whether a chart click at `pointer` lands off the [`picked_marks`]: farther
/// from both than the tooltip reaches, or anywhere when none stand.
#[must_use]
pub fn off_pick(marks: Option<[Point; 2]>, pointer: Point) -> bool {
    !marks
        .is_some_and(|marks| (marks.iter()).any(|mark| distance(*mark, pointer) <= HOVER_RADIUS_PX))
}

/// One drawable mark, kept for the hover pass.
struct Mark {
    position: Point,
    trade: usize,
    dot: bool,
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The [`shown_trades`] as one layer: connectors under marks, newest trades
/// first when the cap bites, the selected one emphasized.
#[must_use]
pub fn trade_scene(
    frame: &TradeFrame<'_>,
    trades: &[ShownTrade<'_>],
    selected: Option<usize>,
    axes: &TradeAxes<'_>,
    measure: &dyn TextMeasure,
) -> SceneLayer {
    let chart = frame.chart;
    let mut prims = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    let mut drawn = 0usize;
    let mut withheld = 0usize;
    let mut off_tape = 0usize;
    // Dots paint after every other mark, or a neighbour's mark hides one.
    let mut dots = Vec::new();
    for (index, &ShownTrade { trade, journaled }) in trades.iter().enumerate().rev() {
        let Some((entry, exit, one_bar)) = endpoints(frame, trade, axes) else {
            off_tape += 1;
            continue;
        };
        let visible = entry[0].max(exit[0]) >= chart.left && entry[0].min(exit[0]) <= chart.right;
        if !visible {
            continue;
        }
        if drawn >= TRADE_PAINT_LIMIT {
            withheld += 1;
            continue;
        }
        drawn += 1;
        let is_selected = selected == Some(index);
        // Win, loss or scratch — the one hue the whole round trip wears,
        // the same verdict every signed P&L reads; direction is carried by
        // the entry mark's shape instead.
        let token = pnl_ink(
            frame.theme,
            Token::ChartCanvas,
            trade.net_points().cmp(&rust_decimal::Decimal::ZERO),
        );
        let ink = Ink::from(token);
        let inverted = frame.scale.is_inverted();
        // Filled in its ring for this session; hollow, the canvas inside an
        // outcome-coloured outline, for a trade read back from the journal.
        let (fill, ring) = if journaled {
            let outline = Stroke {
                width: HOLLOW_OUTLINE_PX,
                ink,
            };
            (frame.background.into(), outline)
        } else {
            let ring = Stroke {
                width: MARKER_RING_PX,
                ink: frame.background.into(),
            };
            (ink, ring)
        };
        if one_bar {
            if is_selected {
                let halo = Stroke {
                    width: SELECTION_HALO_EXTRA_PX,
                    ink: Token::TradeSelectionHalo.into(),
                };
                dots.push(ScenePrim::Ring(entry, DOT_RADIUS_PX + ring.width, halo));
            }
            dots.push(ScenePrim::OutlinedCircle(entry, DOT_RADIUS_PX, fill, ring));
            marks.push(Mark {
                position: entry,
                trade: index,
                dot: true,
            });
            continue;
        }
        let connector = if is_selected {
            Stroke {
                width: SELECTED_CONNECTOR_WIDTH_PX,
                ink: token.into(),
            }
        } else {
            let [r, g, b, _] = frame.theme.color(token).to_array();
            Stroke {
                width: 1.0,
                ink: Ink::Rgba(rgba_unmultiplied(r, g, b, CONNECTOR_ALPHA)),
            }
        };
        prims.push(ScenePrim::Dashed(
            vec![entry, exit],
            connector,
            CONNECTOR_DASH_PX,
            CONNECTOR_GAP_PX,
        ));
        let entry_mark = entry_triangle(entry, trade.side, inverted);
        prims.extend(marker(entry_mark, fill, ring, is_selected));
        prims.extend(marker(exit_diamond(exit), fill, ring, is_selected));
        for position in [entry, exit] {
            marks.push(Mark {
                position,
                trade: index,
                dot: false,
            });
        }
    }
    prims.append(&mut dots);
    notice(&mut prims, frame, (drawn, withheld, off_tape), measure);
    if let Some(pointer) = frame.pointer {
        let reached = |mark: &&Mark| distance(mark.position, pointer) <= HOVER_RADIUS_PX;
        let nearest = marks.iter().filter(reached).min_by(|a, b| {
            let [to_a, to_b] = [a, b].map(|mark| distance(mark.position, pointer));
            // On a tie the dot wins: it is the one painted on top.
            to_a.total_cmp(&to_b).then(b.dot.cmp(&a.dot))
        });
        if let Some(nearest) = nearest {
            // Dots can stand on one another, so a dot speaks for every dot
            // the pointer reaches.
            let dots = || marks.iter().filter(reached).filter(|mark| mark.dot);
            let entries: Vec<[String; 2]> = if nearest.dot {
                dots()
                    .take(DOT_LIST_LIMIT)
                    .map(|mark| dot_words(frame, trades[mark.trade].trade))
                    .collect()
            } else {
                vec![mark_words(frame, trades[nearest.trade].trade)]
            };
            let more = if nearest.dot {
                dots().count() - entries.len()
            } else {
                0
            };
            tooltip(&mut prims, frame, pointer, (entries, more), measure);
        }
    }
    SceneLayer {
        clip: Some(chart),
        axes: false,
        prims,
    }
}

/// Both ways a round trip can fail to reach the screen are said out loud
/// — the cap, and the tape not covering the fill. An empty chart with
/// trades shown is otherwise indistinguishable from trades hidden,
/// from a bug, or from the trades having been lost; after a replay
/// seek that is every trade of the session at once. Nothing is allocated
/// on a frame with nothing to report.
fn notice(
    prims: &mut Vec<ScenePrim>,
    frame: &TradeFrame<'_>,
    (drawn, withheld, off_tape): (usize, usize, usize),
    measure: &dyn TextMeasure,
) {
    if withheld == 0 && off_tape == 0 {
        return;
    }
    let mut note = String::from("trade paint: ");
    if withheld > 0 {
        let _ = write!(note, "{drawn} of {} shown", drawn + withheld);
    }
    if off_tape > 0 {
        if withheld > 0 {
            note.push_str(" · ");
        }
        let _ = write!(note, "{off_tape} off the bars on screen");
    }
    // Anchored at the bottom left, which the painter has no word for.
    let height = measure.measure(&note, FontRole::ChartLabel, NOTE_FONT_PX)[1];
    let at = [
        frame.chart.left + NOTE_INSET_PX[0],
        frame.chart.bottom - NOTE_INSET_PX[1] - height,
    ];
    prims.push(ScenePrim::Text(TextRun {
        at,
        text: note,
        ink: Token::TextFaint.into(),
        align: Align::TopLeft,
        font: FontRole::ChartLabel,
        size: NOTE_FONT_PX,
    }));
}

/// Screen endpoints of a round trip — entry and exit fills at their prices
/// on the bars that held their venue times. `None` unless the series covers
/// *both* moments: an empty pane, a fresh tape after a reset, or a round
/// trip the bars on screen have not reached (or have already dropped).
///
/// Both ends or neither. One endpoint covered and the other clamped would
/// draw a connector running to a bar the fill has nothing to do with, which
/// is the lie this whole rule exists to refuse; the trade stays in the
/// ledger, where nothing about it was ever lost.
///
/// The flag says both fills share one bar; the exit point is then the entry's,
/// where the trade's one dot stands.
fn endpoints(
    frame: &TradeFrame<'_>,
    trade: &ClosedTrade,
    axes: &TradeAxes<'_>,
) -> Option<(Point, Point, bool)> {
    let entry_slot = (axes.slot_at_time)(trade.opened_ms)?;
    let exit_slot = (axes.slot_at_time)(trade.closed_ms)?;
    let at = |slot, price: rust_decimal::Decimal| {
        [
            (axes.x_at_slot)(slot),
            frame.scale.y(price.to_f64().unwrap_or_default()),
        ]
    };
    let entry = at(entry_slot, trade.entry_price);
    let one_bar = entry_slot == exit_slot;
    let exit = if one_bar {
        entry
    } else {
        at(exit_slot, trade.exit_price)
    };
    Some((entry, exit, one_bar))
}

/// A filled triangle pointing the trade's way, its apex one gap off the
/// entry price: on the price side below the level for a long, above it for a
/// short. The glyph mirrors with the chart (`inverted`): this triangle is the
/// only carrier of trade direction — the hue says win or loss — and a fixed
/// screen offset would read every long as a short the moment the chart turns
/// over.
fn entry_triangle(at: Point, side: Side, inverted: bool) -> Vec<Point> {
    // +1 points the apex toward higher screen y; the product mirrors the
    // whole glyph when the chart is upside down.
    let side_sign = if side == Side::Buy { 1.0 } else { -1.0 };
    let orientation = if inverted { -1.0 } else { 1.0 };
    let sign = side_sign * orientation;
    let apex_y = at[1] + sign * MARKER_GAP_PX;
    let base_y = apex_y + sign * ENTRY_MARKER_H_PX;
    let half = ENTRY_MARKER_W_PX / 2.0;
    vec![
        [at[0], apex_y],
        [at[0] - half, base_y],
        [at[0] + half, base_y],
    ]
}

/// A diamond centred exactly on the exit price — a point event; its
/// direction is already told by the entry.
fn exit_diamond(at: Point) -> Vec<Point> {
    let r = EXIT_MARKER_RADIUS_PX;
    vec![
        [at[0], at[1] - r],
        [at[0] + r, at[1]],
        [at[0], at[1] + r],
        [at[0] - r, at[1]],
    ]
}

/// One mark: the selection halo under it when selected, then the mark in its
/// ring.
fn marker(points: Vec<Point>, ink: Ink, ring: Stroke, selected: bool) -> Vec<ScenePrim> {
    let mut prims = Vec::with_capacity(2);
    if selected {
        let halo = Ink::from(Token::TradeSelectionHalo);
        let reach = Stroke {
            width: SELECTION_HALO_EXTRA_PX,
            ink: halo,
        };
        prims.push(ScenePrim::OutlinedPolygon(points.clone(), halo, reach));
    }
    prims.push(ScenePrim::OutlinedPolygon(points, ink, ring));
    prims
}

/// A mark's two tooltip lines, in the ledger's own vocabulary so the two
/// surfaces never disagree about a trade.
fn mark_words(frame: &TradeFrame<'_>, trade: &ClosedTrade) -> [String; 2] {
    let head = head_words(frame, trade, &frame.pnl.compact(trade));
    let detail = format!(
        "{} · {} · {}",
        exit_reason_word(trade.exit_reason),
        fmt_time(trade.closed_ms, frame.tz),
        fmt_duration(trade.closed_ms.saturating_sub(trade.opened_ms)),
    );
    [head, detail]
}

/// A dot's two lines: it draws nothing of the round trip, so they carry both
/// times and the result in both its figures.
fn dot_words(frame: &TradeFrame<'_>, trade: &ClosedTrade) -> [String; 2] {
    let head = head_words(frame, trade, &frame.pnl.closed(trade));
    let detail = format!(
        "{} → {} · {}",
        fmt_time(trade.opened_ms, frame.tz),
        fmt_time(trade.closed_ms, frame.tz),
        exit_reason_word(trade.exit_reason),
    );
    [head, detail]
}

fn head_words(frame: &TradeFrame<'_>, trade: &ClosedTrade, result: &str) -> String {
    format!(
        "{} {} · {} → {} · {result}",
        position_word(trade.side),
        display_decimal(trade.quantity),
        frame.prices.average(trade.entry_price),
        frame.prices.average(trade.exit_price),
    )
}

/// The hover tooltip: each entry's head over its detail, in as many columns
/// as the chart's height asks for and its width holds, then the count of
/// those left out.
fn tooltip(
    prims: &mut Vec<ScenePrim>,
    frame: &TradeFrame<'_>,
    pointer: Point,
    (entries, more): (Vec<[String; 2]>, usize),
    measure: &dyn TextMeasure,
) {
    let chart = frame.chart;
    let size = |text: &str, font_px| measure.measure(text, FontRole::ChartAxis, font_px);
    let (mut column, mut head_height, mut detail_height) = (0.0f32, 0.0f32, 0.0f32);
    for [head, detail] in &entries {
        let [head_width, head_tall] = size(head, 11.0);
        let [detail_width, detail_tall] = size(detail, 10.0);
        column = column.max(head_width).max(detail_width);
        head_height = head_height.max(head_tall);
        detail_height = detail_height.max(detail_tall);
    }
    let row = head_height + detail_height + 6.0;
    let spare = chart.bottom - chart.top - 8.0 - detail_height - 2.0;
    let per_column = ((spare / row) as usize).max(1);
    let stride = column + 16.0;
    let columns = (((chart.right - chart.left) / stride) as usize).max(1);
    let shown = entries.len().min(per_column * columns);
    let more = more + entries.len() - shown;
    let mut lines: Vec<(Point, String, f32, Token)> = Vec::new();
    for (index, [head, detail]) in entries.into_iter().take(shown).enumerate() {
        let across = (index / per_column) as f32 * stride;
        let down = 4.0 + (index % per_column) as f32 * row;
        lines.push(([across, down], head, 11.0, Token::TextPrimary));
        let under = [across, down + head_height + 4.0];
        lines.push((under, detail, 10.0, Token::TextMuted));
    }
    let mut width = shown.div_ceil(per_column) as f32 * stride - 16.0;
    let mut bottom = 4.0 + shown.min(per_column) as f32 * row;
    if more > 0 {
        let note = format!("+{more} more");
        let [note_width, note_height] = size(&note, 10.0);
        width = width.max(note_width);
        lines.push(([0.0, bottom], note, 10.0, Token::TextMuted));
        bottom += note_height + 2.0;
    }
    let (width, height) = (width + 16.0, bottom + 4.0);
    let left = (pointer[0] + 12.0).min(chart.right - width).max(chart.left);
    let top = (pointer[1] + (-height - 8.0)).max(chart.top);
    let bounds = [left, top, left + width, top + height];
    prims.push(ScenePrim::Rect(bounds, 4.0, Token::TagBg.into()));
    prims.extend(
        lines
            .into_iter()
            .map(|([across, down], text, font_px, token)| {
                ScenePrim::Text(TextRun {
                    at: [left + 8.0 + across, top + down],
                    text,
                    ink: token.into(),
                    align: Align::TopLeft,
                    font: FontRole::ChartAxis,
                    size: font_px,
                })
            }),
    );
}
