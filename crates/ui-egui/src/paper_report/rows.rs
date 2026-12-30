//! One row of the ledger, allocated, sensed and blitted.
//!
//! A day header, a group header, an open position, a closed trade, and the
//! "N more" row that reveals the next page. Each is an allocation, a hit
//! test and a blit of the paint list `quantick_paper::report::row_scene`
//! lays out, with no state of its own - what to draw arrives as an argument,
//! and what the pointer did leaves as a return value. Every row stands in the
//! day card and session box `paper::ledger_frame` gives it; [`framed`]
//! paints those behind it.

use eframe::egui;
use egui_phosphor::regular as icons;
use quantick_appearance::paper::{
    DAY_PAD, RowFrame, RowKind, SIDE_GAP_PX, TRADE_GAP_PX, ledger_row,
};
use quantick_paper::pnl::SymbolPnl;
use quantick_paper::report::fit::fit_pieces;
use quantick_paper::report::row_scene::{
    self, Bold, Head, HeadFit, HeadStyle, HeadWords, TradeRow,
};
use rust_decimal::Decimal;

use super::{LEDGER_PAGE_TRADES, LEDGER_ROW_HEIGHT_PX, OpenRow};
use crate::paper_calendar::CivilDate;
use crate::scene_painter::{self, FontMeasure};
use crate::theme;
use quantick_engine::civil::TzOffset;

pub(super) use quantick_paper::report::ledger_rows::{
    Exit, GroupView, Item, LedgerRow, TradeMeta, TradeWords,
};

/// What one painted ledger row reported back.
#[derive(Default)]
pub(super) struct LedgerRowResponse {
    pub(super) clicked: bool,
    pub(super) navigate: bool,
    /// The row's own response, for its context menu.
    pub(super) response: Option<egui::Response>,
}

/// Draw one row inside `frame`'s content margin, then paint the frame's
/// card and box slices behind it, clipped to the row so a container's
/// border crosses only the rows that open and close it.
pub(super) fn framed<R>(
    ui: &mut egui::Ui,
    frame: &RowFrame,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let palette = theme::get(ui.ctx());
    let back = scene_painter::reserve(ui.painter());
    let full = ui.available_rect_before_wrap();
    let top = ui.cursor().top();
    let margin = frame.content;
    let content = egui::Rect::from_min_max(
        egui::pos2(full.left() + margin.left, top + margin.top),
        egui::pos2(
            full.right() - margin.right,
            full.bottom().max(top) - margin.bottom,
        ),
    );
    let inner = ui
        .scope_builder(egui::UiBuilder::new().max_rect(content), draw)
        .inner;
    ui.add_space(frame.content.bottom);
    let rect = egui::Rect::from_x_y_ranges(full.x_range(), top..=ui.cursor().top());
    let prims = row_scene::frame_scene(frame, bounds(rect), &palette.resolved);
    let painter = ui.painter().with_clip_rect(rect);
    scene_painter::set(&painter, back, &prims, &palette);
    inner
}

/// An egui box as a scene's `[left, top, right, bottom]`.
fn bounds(rect: egui::Rect) -> [f32; 4] {
    [rect.left(), rect.top(), rect.right(), rect.bottom()]
}

/// A group caption inside the ledger, before its measured trade rows:
/// THIS SESSION or EARLIER SESSIONS, bold on the panel's ground.
pub(super) fn draw_group_header(ui: &mut egui::Ui, label: &str, count: usize) {
    let palette = theme::get(ui.ctx());
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, palette.layout(LEDGER_ROW_HEIGHT_PX)),
        egui::Sense::hover(),
    );
    if !ui.is_rect_visible(rect) {
        return;
    }
    let prims = row_scene::group_header_scene(bounds(rect), label, count, &palette.resolved);
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
}

/// A day's or a session's header (`row_scene::Head`) on its own plate
/// inside its container's border. Hovered, or `lit` (the session F2 acts
/// on), it takes the hover fill instead; `folded`, it closes the container.
pub(super) fn draw_header(
    ui: &mut egui::Ui,
    words: &HeadWords<'_>,
    mut style: HeadStyle,
    fit: &HeadFit<'_>,
) -> egui::Response {
    let palette = theme::get(ui.ctx());
    // egui reads this frame's hover off the last frame's rects: known before the layout.
    let hover = ui.ctx().read_response(ui.next_auto_id());
    style.lit |= hover.is_some_and(|response| response.hovered());
    let measure = FontMeasure(ui.ctx(), &palette);
    let available = ui.available_width();
    let head = Head::lay(words, style, fit, available, &palette.resolved, &measure);
    let size = egui::vec2(available, head.height());
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let prims = head.scene(bounds(rect), response.hovered(), &palette.resolved);
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
    response
}

/// A day's header, the top of its card: a large caret and the bold date,
/// its complete count and primary net flush right with its secondary net
/// smaller and quieter below (`paper::RowKind::Day`). A click folds the day;
/// folded, the header closes its card.
pub(super) fn draw_day_header(
    ui: &mut egui::Ui,
    date: CivilDate,
    count: usize,
    net: &(Decimal, (String, String)),
    folded: bool,
) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let (lead, behind) = &net.1;
    let figures = format!("{count} \u{00b7} {lead}");
    let title = date.long();
    let words = HeadWords {
        caret: caret(folded),
        glyph: None,
        title: &[&title],
        behind,
    };
    let style = HeadStyle {
        look: ledger_row(palette.resolved.dark, RowKind::Day),
        pad: DAY_PAD,
        bold: Bold::Left,
        folded,
        lit: false,
    };
    draw_header(ui, &words, style, &|width, texts, measure| {
        fit_pieces(width, SIDE_GAP_PX, texts, &figures, true, measure)
    })
    .on_hover_text(format!(
        "{} · {count} trade(s) closed · {lead} ({behind}) on the day - click to {}, right-click for reports",
        date.iso(),
        if folded { "open it" } else { "fold it shut" },
    ))
}

/// The fold caret a day or session row leads with.
pub(super) fn caret(folded: bool) -> &'static str {
    if folded {
        icons::CARET_RIGHT
    } else {
        icons::CARET_DOWN
    }
}

/// The "show older" control at the foot of the saved history: it names how
/// many trades are still held back, so the end of the list is never
/// mistaken for the end of the history.
pub(super) fn draw_more_row(ui: &mut egui::Ui, remaining: usize) -> bool {
    let palette = theme::get(ui.ctx());
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, palette.layout(LEDGER_ROW_HEIGHT_PX)),
        egui::Sense::click(),
    );
    if !ui.is_rect_visible(rect) {
        return response.clicked();
    }
    let prims = row_scene::more_row_scene(
        bounds(rect),
        icons::CARET_DOWN,
        remaining,
        response.hovered(),
        &palette.resolved,
    );
    scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    response
        .on_hover_text(format!(
            "reveal the next {LEDGER_PAGE_TRADES} saved trade(s) - {remaining} still held back"
        ))
        .clicked()
}

/// The glyphs a grouped row's exit count wears, closed and open.
const CARETS: [&str; 2] = [icons::CARET_RIGHT, icons::CARET_DOWN];

/// The pinned open-position row uses the current mark as its provisional exit.
pub(super) fn draw_open_row(ui: &mut egui::Ui, open: &OpenRow, pnl: SymbolPnl<'_>, chart: &str) {
    let words = TradeWords::open(open, pnl, chart);
    let response = paint_trade(ui, &words, false, egui::Sense::hover());
    if !words.hover.is_empty() {
        response.on_hover_text(words.hover);
    }
}

/// A trade's plate, side rule and two lines (`row_scene::TradeRow`). Only
/// the plate answers the pointer.
fn paint_trade(
    ui: &mut egui::Ui,
    words: &TradeWords<'_>,
    selected: bool,
    sense: egui::Sense,
) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let measure = FontMeasure(ui.ctx(), &palette);
    let available = ui.available_width();
    let row = TradeRow::lay(
        words,
        selected,
        icons::PLAY,
        CARETS,
        available,
        &palette.resolved,
        &measure,
    );
    let size = egui::vec2(available, row.height());
    let (plate, response) = ui.allocate_exact_size(size, sense);
    ui.add_space(TRADE_GAP_PX);
    if ui.is_rect_visible(plate) {
        let scene = row.scene(bounds(plate), response.hovered(), &palette.resolved);
        let painter = ui.painter();
        scene_painter::paint(painter, egui::Pos2::ZERO, &scene.plate, &palette);
        if let Some(([left, top, right, bottom], edge)) = scene.edge {
            let rule = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom));
            let clipped = painter.with_clip_rect(rule);
            scene_painter::paint(&clipped, egui::Pos2::ZERO, &[edge], &palette);
        }
        scene_painter::paint(painter, egui::Pos2::ZERO, &scene.words, &palette);
    }
    response
}

/// One closed trade in the ledger, one row however many exits it left by.
/// Every row selects on click (the tag strip edits the selected one; the flow
/// chart centres on a row of its own market, quietly where its bars do not
/// reach it), a grouped one also opens to its exits, and it carries its tags
/// on the detail line; session rows also carry a separate jump-to-chart link.
/// The day's card above carries the date, and the row names its instrument
/// only where it is not the `chart`'s.
pub(super) fn draw_ledger_row(
    ui: &mut egui::Ui,
    item: &Item<'_>,
    chart: &str,
    selected: bool,
    expanded: bool,
    tz: TzOffset,
) -> LedgerRowResponse {
    let words = TradeWords::closed(item, chart, tz, expanded);
    let response =
        paint_trade(ui, &words, selected, egui::Sense::click()).on_hover_text(words.hover.as_str());
    // Navigation gets its own row; it never covers the date or financial text.
    // An accent text action, not a pill: the row is the thing, this a link.
    let navigate = item.pick().live.is_some()
        && ui
            .link(egui::RichText::new(format!("{} Center on chart", icons::ARROW_UP_RIGHT)).small())
            .clicked();
    LedgerRowResponse {
        clicked: response.clicked() && !navigate,
        navigate,
        response: Some(response),
    }
}

/// One exit line of an opened trade.
pub(super) fn draw_exit_row(
    ui: &mut egui::Ui,
    exit: &Exit<'_>,
    selected: bool,
    tz: TzOffset,
) -> egui::Response {
    let palette = theme::get(ui.ctx());
    let words = exit.words(tz);
    let height = row_scene::exit_line_height(&FontMeasure(ui.ctx(), &palette));
    let size = egui::vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let prims = row_scene::exit_line_scene(
            bounds(rect),
            &words,
            response.hovered(),
            selected,
            &palette.resolved,
            &FontMeasure(ui.ctx(), &palette),
        );
        scene_painter::paint(ui.painter(), egui::Pos2::ZERO, &prims, &palette);
    }
    response.on_hover_text(words.hover)
}
