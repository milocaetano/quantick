//! Virtual ledger rows resolved before a renderer lays them out.
use super::LoadedHistory;
use super::fit::TradeRowText;
use super::ledger_state::{LiveTrade, PositionRef};
use super::scope::ReportOrigin;
use super::sessions::{
    SessionKey, SessionLabel, SessionRow, TradeRef, clock_second, group_by_day_and_session,
    place_session_rows, session_title, source_word, span_of,
};
use super::snapshot::OpenRow;
use crate::format::{Prices, exit_reason_word, position_word};
use crate::pnl::{PnlReader, SymbolPnl};
use quantick_engine::Side;
use quantick_engine::civil::fmt_duration;
use quantick_engine::civil::sanitize_symbol;
use quantick_engine::civil::{CivilDate, TzOffset};
use quantick_engine::display::display_decimal;
use quantick_sim::history::SessionSource;
use quantick_trading::{ClosedTrade, Positions};
use rust_decimal::Decimal;
use std::collections::{BTreeMap, BTreeSet};
/// One virtualised ledger line.
pub enum LedgerRow<'a> {
    /// A group caption and its count.
    Header(&'static str, usize),
    /// A civil day's caption: the date, how many of the rows under it closed on that
    /// day, what they netted (tint, primary and secondary figures), whether it is folded
    /// shut, and the origins its listed sessions hold, which its report menu offers.
    Day(
        CivilDate,
        usize,
        (Decimal, (String, String)),
        bool,
        Vec<ReportOrigin>,
    ),
    /// A session's own row inside its day — every session a file holds.
    SessionHead(SessionHead),
    /// The rename or delete row standing where its session's row was.
    Inline,
    /// A closed trade, one row however many exits it left by: this
    /// session's navigates the chart, a saved one is selectable for its tags.
    Trade(&'a Item<'a>),
    /// One exit of the opened trade above it.
    Exit(&'a Item<'a>, &'a Exit<'a>),
    /// This session's trades the filter hides — said, never dropped.
    HiddenLive(usize),
    /// The control revealing the next page of saved history, with how many are held back.
    More(usize),
}

/// The origins a day's sessions hold, simulator first.
fn day_origins(sessions: &[super::sessions::SessionGroup]) -> Vec<ReportOrigin> {
    let held: BTreeSet<ReportOrigin> = sessions
        .iter()
        .filter_map(|session| session.key.as_ref().map(ReportOrigin::of))
        .collect();
    held.into_iter().collect()
}

/// What the session layer knows of one trade row.
#[derive(Clone, Copy)]
pub struct TradeMeta<'a> {
    /// The session file it is in; `None` when no file under the trades folder took it.
    pub session: Option<&'a SessionKey>,
    pub trade_ref: TradeRef,
    pub source: Option<SessionSource>,
    pub tags: &'a [String],
    /// How its P&L is worded, bound to its own symbol.
    pub pnl: SymbolPnl<'a>,
}

/// What a trade row writes, decided here so a test reads it: side and size, round trip,
/// the instrument where not the chart's ([`shown_symbol`]), source, P&L pair and detail
/// facts; the day's card carries the date.
pub struct TradeWords<'a> {
    pub side: Side,
    pub head: String,
    pub route: String,
    pub symbol: Option<&'a str>,
    pub source: Option<SessionSource>,
    /// The figure the row leads with, and the secondary figure shown below it
    /// ([`SymbolPnl::row_split`]).
    pub pnl: (String, String),
    /// Whether the trade won, lost or came out flat; `None` while the position is open.
    pub result: Option<std::cmp::Ordering>,
    /// The detail line's facts: the closing clock, how long it was held,
    /// and its exit count with its tags.
    pub detail: [String; 3],
    /// Whether the row opens to its exits, and is open: `None` for one exit.
    pub caret: Option<bool>,
    /// The row's hover: what the row itself leaves out.
    pub hover: String,
}

impl<'a> TradeWords<'a> {
    /// A closed trade's row on the `chart`'s list, `expanded` to its exits
    /// or not.
    #[must_use]
    pub fn closed(item: &Item<'a>, chart: &str, tz: TzOffset, expanded: bool) -> Self {
        let trade = &item.total;
        let meta = item.pick().meta;
        let [clock, held, reason] = trade_detail_parts(trade, tz);
        let count = item.exits.len();
        let grouped = count > 1;
        let tags = tag_words(&item.tags);
        let mut facts = Vec::new();
        if grouped {
            facts.push(format!("{count} exits"));
        }
        if !tags.is_empty() {
            facts.push(tags.clone());
        }
        let pnl = meta.pnl.closed_split(trade);
        let prices = Prices::of_trades(item.exits.iter().map(|exit| exit.trade));
        let mut hover = Vec::new();
        if grouped {
            hover.push(format!(
                "One trade with {count} exits. Click to see each one"
            ));
        } else {
            hover.push(format!("exit: {reason}"));
        }
        hover.push(pnl.1.clone());
        hover.extend(account_words(meta.source));
        hover.extend((!tags.is_empty()).then_some(tags));
        Self {
            side: trade.side,
            head: format!(
                "{} {}",
                position_word(trade.side),
                display_decimal(trade.quantity)
            ),
            route: format!(
                "{} → {}",
                prices.average(trade.entry_price),
                prices.average(trade.exit_price)
            ),
            symbol: shown_symbol(item.symbol, chart),
            source: meta.source,
            pnl,
            result: Some(trade.net_points().cmp(&Decimal::ZERO)),
            detail: [clock, held, facts.join(" · ")],
            caret: grouped.then_some(expanded),
            hover: hover.join("\n"),
        }
    }

    /// The open position's row on the `chart`'s list: the current mark as
    /// its provisional exit, its open profit worded by `pnl` (the account's
    /// instrument) as a closed row's is, and no figure before a mark.
    #[must_use]
    pub fn open(open: &OpenRow, pnl: SymbolPnl<'a>, chart: &str) -> Self {
        let summary = &open.summary;
        let exit = open
            .mark_price
            .map_or_else(|| "…".to_owned(), |mark| open.prices.order(mark));
        let held = open
            .held_ms
            .map_or_else(String::new, |ms| format!("open {}", fmt_duration(ms)));
        let figures: (String, String) = summary
            .open_points
            .map(|points| pnl.row_split(points, summary.quantity))
            .unwrap_or_default();
        let mut hover = vec![figures.1.clone()];
        hover.extend(account_words(Some(open.source)));
        hover.retain(|line| !line.is_empty());
        Self {
            side: summary.side,
            head: format!(
                "{} {}{}",
                position_word(summary.side),
                display_decimal(summary.quantity),
                if summary.last_read {
                    " (last read)"
                } else {
                    ""
                }
            ),
            route: format!("{} → {}", open.prices.average(summary.avg_price), exit),
            symbol: shown_symbol(pnl.symbol, chart),
            source: Some(open.source),
            pnl: figures,
            result: None,
            detail: [String::new(), held, "at the last print".to_owned()],
            caret: None,
            hover: hover.join("\n"),
        }
    }

    /// The row's words as [`super::fit::fit_trade_row`] fits them, after the source
    /// `mark` the painter draws; `caret` follows the exit count.
    #[must_use]
    pub fn row_text<'s>(&'s self, mark: &'s str, reason: &'s str) -> TradeRowText<'s> {
        let [clock, held, _] = &self.detail;
        TradeRowText {
            head: &self.head,
            route: &self.route,
            lead: &self.pnl.0,
            mark,
            symbol: self.symbol.unwrap_or_default(),
            clock,
            held,
            reason,
            behind: &self.pnl.1,
        }
    }
}

/// `#scalp #msc`, or nothing.
fn tag_words(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| format!("#{tag}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The broker account a row ran on, which only its hover states; `None` for
/// a simulator row.
fn account_words(source: Option<SessionSource>) -> Option<String> {
    match source {
        Some(source @ SessionSource::Broker(_)) => {
            Some(format!("Account: {}", source.account_label()))
        }
        _ => None,
    }
}

/// What one exit's line writes under its trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitWords {
    /// `out 2 → 169850 · 11:01:30`.
    pub text: String,
    /// The exit's own result: primary figure and secondary figure below it.
    pub result: (String, String),
    pub outcome: std::cmp::Ordering,
    pub hover: String,
}

/// One exit of a listed trade.
pub struct Exit<'a> {
    pub trade: &'a ClosedTrade,
    /// Its index among this session's closed trades; `None` for a saved row.
    pub live: Option<usize>,
    pub meta: TradeMeta<'a>,
}

impl Exit<'_> {
    #[must_use]
    pub fn words(&self, tz: TzOffset) -> ExitWords {
        let trade = self.trade;
        let (result, behind) = self.meta.pnl.closed_split(trade);
        let tags = tag_words(self.meta.tags);
        let mut text = format!(
            "out {} → {} · {}",
            display_decimal(trade.quantity),
            Prices::of_trades([trade]).average(trade.exit_price),
            clock_second(trade.closed_ms, tz)
        );
        if !tags.is_empty() {
            text.push_str(&format!(" · {tags}"));
        }
        let mut hover = vec![
            format!("exit: {}", exit_reason_word(trade.exit_reason)),
            behind.clone(),
        ];
        hover.extend(account_words(self.meta.source));
        ExitWords {
            text,
            result: (result, behind),
            outcome: trade.net_points().cmp(&Decimal::ZERO),
            hover: hover.join("\n"),
        }
    }
}

/// The instrument a row of `instrument` names on the `chart`'s list: none
/// where it is the chart's own, compared as the journal's folders spell
/// them ([`sanitize_symbol`]).
#[must_use]
pub fn shown_symbol<'a>(instrument: &'a str, chart: &str) -> Option<&'a str> {
    (sanitize_symbol(instrument) != sanitize_symbol(chart)).then_some(instrument)
}

/// The detail line under a ledger row: the closing clock, how long the
/// trade was held, and why it ended. Apart, so a narrow row cuts the reason
/// and drops the duration while the clock stays.
#[must_use]
pub fn trade_detail_parts(trade: &ClosedTrade, tz: TzOffset) -> [String; 3] {
    [
        clock_second(trade.closed_ms, tz),
        fmt_duration(trade.closed_ms.saturating_sub(trade.opened_ms)),
        exit_reason_word(trade.exit_reason),
    ]
}

/// One trade before it is cut into rows: a position and the exits it left by.
pub struct Item<'a> {
    /// The whole position, as its row reads it.
    pub total: ClosedTrade,
    pub symbol: &'a str,
    /// Its exits in closing order; never empty.
    pub exits: Vec<Exit<'a>>,
    /// Every exit's tags, each once.
    pub tags: Vec<String>,
}

impl<'a> Item<'a> {
    /// The position `exits`, in closing order, left; `None` for no exits.
    #[must_use]
    pub fn new(symbol: &'a str, exits: Vec<Exit<'a>>) -> Option<Self> {
        let grouped = Positions::group(exits.iter().map(|exit| ((), exit.trade)));
        let total = grouped.all().first()?.total.clone();
        let tags: BTreeSet<&String> = exits.iter().flat_map(|exit| exit.meta.tags).collect();
        let tags = tags.into_iter().cloned().collect();
        Some(Self {
            total,
            symbol,
            exits,
            tags,
        })
    }

    /// This session's positions, as [`Self::live`] makes each.
    #[must_use]
    pub fn live_all(
        positions: Vec<Vec<LiveTrade<'a>>>,
        symbol: &'a str,
        pnl: SymbolPnl<'a>,
    ) -> Vec<Self> {
        (positions.into_iter())
            .filter_map(|exits| Self::live(exits, symbol, pnl))
            .collect()
    }

    /// This session's position as a list item on the chart's `symbol`.
    #[must_use]
    pub fn live(exits: Vec<LiveTrade<'a>>, symbol: &'a str, pnl: SymbolPnl<'a>) -> Option<Self> {
        let exits = exits.into_iter().map(|live| Exit {
            trade: live.trade,
            live: Some(live.index),
            meta: TradeMeta {
                session: live.at.map(|at| &at.session),
                trade_ref: live.at.map_or_else(TradeRef::default, |at| at.trade),
                source: live.source,
                tags: live.tags,
                pnl,
            },
        });
        Self::new(symbol, exits.collect())
    }

    /// The exit the trade's row stands for when picked: its first tagged
    /// one, so the tag strip opens on the tags, else its last.
    #[must_use]
    pub fn pick(&self) -> &Exit<'a> {
        let tagged = self.exits.iter().find(|exit| !exit.meta.tags.is_empty());
        tagged.unwrap_or(&self.exits[self.exits.len() - 1])
    }

    /// Which position this is, as the ledger's opened set names it.
    #[must_use]
    pub fn position(&self) -> PositionRef {
        PositionRef::of(self.pick().meta.session, &self.total)
    }
}

/// The revealed page of saved positions, newest first, as list items: only the `shown`
/// newest of the `kept` ones are walked, so a frame costs one page, not the history.
#[must_use]
pub fn saved_items<'a>(
    cache: Option<&'a LoadedHistory>,
    kept: &[Vec<usize>],
    shown: usize,
    pnl: PnlReader<'a>,
) -> Vec<Item<'a>> {
    let Some(cache) = cache else {
        return Vec::new();
    };
    let exit = |row: &'a super::HistoryRow| Exit {
        trade: &row.trade,
        live: None,
        meta: TradeMeta {
            session: row.session.as_ref(),
            trade_ref: row.trade_ref,
            source: row.source,
            tags: &row.tags,
            pnl: pnl.of(&row.symbol),
        },
    };
    kept.iter()
        .rev()
        .take(shown)
        .filter_map(|rows| {
            let symbol = &cache.rows[*rows.first()?].symbol;
            let exits = rows.iter().map(|&index| exit(&cache.rows[index]));
            Item::new(symbol, exits.collect())
        })
        .collect()
}

/// How the list folds and shows sessions while rows are cut.
pub struct GroupView<'s> {
    pub collapsed_days: &'s BTreeSet<i64>,
    pub collapsed_sessions: &'s BTreeSet<SessionKey>,
    /// Positions opened to their exits.
    pub expanded: &'s BTreeSet<PositionRef>,
    /// The session F2 and Del act on.
    pub focused: Option<&'s SessionKey>,
    /// The session whose row an inline rename or delete replaces.
    pub editing: Option<&'s SessionKey>,
    pub labels: &'s BTreeMap<SessionKey, SessionLabel>,
    /// Sessions a tab still journals to.
    pub live: &'s BTreeSet<SessionKey>,
    pub tz: TzOffset,
}

/// A session's row as the list paints it.
pub struct SessionHead {
    pub day: CivilDate,
    pub key: SessionKey,
    /// What the row writes and every surface calls it: its label, `Live · 12:16–13:56`,
    /// from its first entry to its last exit ([`session_title`]).
    pub title: String,
    pub count: usize,
    /// The session's net: tint, primary figure and secondary figure below it.
    pub net: (Decimal, (String, String)),
    pub folded: bool,
    pub focused: bool,
    /// A tab is still journaling to it: delete is refused.
    pub live: bool,
}

/// Cut `items` (newest first) into rows: a header per civil day, then each
/// session's own row where [`place_session_rows`] gives it one, then the
/// trades. `inline_placed` carries the one inline editor across the lists
/// of one ledger.
pub fn push_groups<'a>(
    rows: &mut Vec<LedgerRow<'a>>,
    items: &'a [Item<'a>],
    view: &GroupView<'_>,
    inline_placed: &mut bool,
) {
    let mut days = group_by_day_and_session(
        items.iter().map(|item| {
            let meta = item.pick().meta;
            (meta.session, meta.pnl, &item.total)
        }),
        view.tz,
    );
    place_session_rows(&mut days, view.editing, view.collapsed_days, inline_placed);
    for day in days {
        let folded = view.collapsed_days.contains(&day.day.day_number());
        rows.push(LedgerRow::Day(
            day.day,
            day.count,
            (day.tint, day.net_text),
            folded,
            day_origins(&day.sessions),
        ));
        // A folded day builds no trade rows: the header keeps the
        // date, count and net, so the day is summarised, not hidden.
        if folded {
            continue;
        }
        for session in day.sessions {
            let first = items[session.items[0]].pick();
            if session.row != SessionRow::Bare
                && let Some(key) = &session.key
            {
                if session.row == SessionRow::Inline {
                    rows.push(LedgerRow::Inline);
                } else {
                    // The label the cut gave it; a session no cut named
                    // yet is titled the same way from what is listed.
                    let title = view.labels.get(key).map_or_else(
                        || {
                            let trades = session.items.iter().map(|&index| &items[index].total);
                            let stem = source_word(first.meta.source);
                            session_title(stem, span_of(trades), view.tz)
                        },
                        |label| label.text.clone(),
                    );
                    rows.push(LedgerRow::SessionHead(SessionHead {
                        day: day.day,
                        key: key.clone(),
                        title,
                        count: session.count,
                        net: (session.tint, session.net_text.clone()),
                        folded: view.collapsed_sessions.contains(key),
                        focused: view.focused == Some(key),
                        live: view.live.contains(key),
                    }));
                }
                if view.collapsed_sessions.contains(key) {
                    continue;
                }
            }
            for &index in &session.items {
                let item = &items[index];
                rows.push(LedgerRow::Trade(item));
                if item.exits.len() > 1 && view.expanded.contains(&item.position()) {
                    rows.extend(item.exits.iter().map(|exit| LedgerRow::Exit(item, exit)));
                }
            }
        }
    }
}

/// The list's rows, newest first, and whether an inline edit row was placed.
#[must_use]
pub fn ledger_rows<'a>(
    live: &'a [Item<'a>],
    hidden_live: usize,
    saved: &'a [Item<'a>],
    kept: usize,
    remaining: usize,
    view: &GroupView<'_>,
) -> (Vec<LedgerRow<'a>>, bool) {
    let mut rows = Vec::new();
    let mut inline_placed = false;
    if !live.is_empty() || hidden_live > 0 {
        rows.push(LedgerRow::Header("THIS SESSION", live.len()));
        if hidden_live > 0 {
            rows.push(LedgerRow::HiddenLive(hidden_live));
        }
        push_groups(&mut rows, live, view, &mut inline_placed);
    }
    if !saved.is_empty() {
        rows.push(LedgerRow::Header("EARLIER SESSIONS", kept));
        push_groups(&mut rows, saved, view, &mut inline_placed);
    }
    if remaining > 0 {
        rows.push(LedgerRow::More(remaining));
    }
    (rows, inline_placed)
}

/// The containers that hold one row, and where it stands in each as
/// `[opens, closes]`: a container's first row opens it, its last closes it
/// (the shape `appearance::paper::ledger_frame` paints from).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowNest {
    pub day: Option<[bool; 2]>,
    pub session: Option<[bool; 2]>,
    /// The list's ordinary spacing follows the row: it stands outside every
    /// card, or it closes the last card before a caption or the list's end.
    pub spaced: bool,
}

/// What a row is to the containers around it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// A caption or control between days.
    Outside,
    /// A day's header: it opens the day's card.
    Day,
    /// A session's header or its inline edit: it opens the session's box.
    Session,
    /// A trade inside its session's box.
    InSession,
    /// A trade no session file holds, loose in its day's card.
    Loose,
}

impl Place {
    fn of(row: &LedgerRow<'_>) -> Self {
        match row {
            LedgerRow::Header(..) | LedgerRow::HiddenLive(_) | LedgerRow::More(_) => Self::Outside,
            LedgerRow::Day(..) => Self::Day,
            LedgerRow::SessionHead(_) | LedgerRow::Inline => Self::Session,
            LedgerRow::Trade(item) | LedgerRow::Exit(item, _) => {
                if item.pick().meta.session.is_some() {
                    Self::InSession
                } else {
                    Self::Loose
                }
            }
        }
    }
}

/// Each row's place in its day's card and its session's box: a day runs
/// from its header to the next caption or day, a session from its header
/// to the next session, loose trade or day. Pure, so the painter and a test
/// read the same nesting.
pub fn nesting(rows: &[LedgerRow<'_>]) -> Vec<RowNest> {
    let places: Vec<Place> = rows.iter().map(Place::of).collect();
    places
        .iter()
        .enumerate()
        .map(|(index, place)| {
            let next = places.get(index + 1).copied().unwrap_or(Place::Outside);
            let day = [
                *place == Place::Day,
                matches!(next, Place::Outside | Place::Day),
            ];
            let session = [*place == Place::Session, next != Place::InSession];
            let spaced = next == Place::Outside;
            match place {
                Place::Outside => RowNest {
                    spaced: true,
                    ..RowNest::default()
                },
                Place::Day | Place::Loose => RowNest {
                    day: Some(day),
                    session: None,
                    spaced,
                },
                Place::Session | Place::InSession => RowNest {
                    day: Some(day),
                    session: Some(session),
                    spaced,
                },
            }
        })
        .collect()
}

/// Which saved history the ledger lists: the chart's instrument (the default), one
/// named instrument without retuning the chart, or every instrument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerScope {
    /// Whatever the chart is showing; the only scope that moves when the chart does.
    Chart,
    /// One named instrument, whatever the chart shows.
    Symbol(String),
    /// Every instrument in the folder, mixed into one timeline.
    All,
}

impl LedgerScope {
    /// The one symbol the list shows on `chart`'s chart; `None` for all.
    #[must_use]
    pub fn named<'a>(&'a self, chart: &'a str) -> Option<&'a str> {
        match self {
            Self::Chart => Some(chart),
            Self::Symbol(symbol) => Some(symbol),
            Self::All => None,
        }
    }

    /// A scripted launch's scope: `chart`, `all`, or a symbol folder name;
    /// blank names none.
    #[must_use]
    pub fn from_hook(value: &str) -> Option<Self> {
        match value.trim() {
            "chart" => Some(Self::Chart),
            "all" => Some(Self::All),
            "" => None,
            symbol => Some(Self::Symbol(symbol.to_owned())),
        }
    }

    /// What an empty list says.
    #[must_use]
    pub fn empty_headline(&self, chart: &str) -> String {
        match self.folder(chart) {
            Some(symbol) if !symbol.is_empty() => format!("No trades for {symbol}."),
            _ => "No trades in this view yet.".to_owned(),
        }
    }

    /// The symbol folder to read, or `None` for the whole folder.
    #[must_use]
    pub fn folder<'a>(&'a self, chart: &'a str) -> Option<&'a str> {
        match self {
            Self::Chart => Some(chart),
            Self::Symbol(symbol) => Some(symbol.as_str()),
            Self::All => None,
        }
    }

    /// What the picker shows for this scope.
    #[must_use]
    pub fn label(&self, chart: &str) -> String {
        match self {
            Self::Chart if chart.is_empty() => "This chart".to_owned(),
            Self::Chart => format!("This chart · {chart}"),
            Self::Symbol(symbol) => symbol.clone(),
            Self::All => "All symbols".to_owned(),
        }
    }
}

pub const LEDGER_PAGE_TRADES: usize = 50;
/// How much saved history the ledger is showing and how much it is
/// holding back. Pure, so the count on the "show older" control and the rows above
/// it can never disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerPage {
    /// Saved trades rendered, newest first.
    pub shown: usize,
    /// Saved trades loaded but not yet revealed.
    pub remaining: usize,
}

impl LedgerPage {
    /// `pages` pages of [`LEDGER_PAGE_TRADES`] each, clamped to `total`.
    /// Page zero is treated as one: the ledger always shows something.
    pub fn of(total: usize, pages: usize) -> Self {
        let shown = LEDGER_PAGE_TRADES.saturating_mul(pages.max(1)).min(total);
        Self {
            shown,
            remaining: total.saturating_sub(shown),
        }
    }
}

#[cfg(test)]
#[path = "ledger_rows_tests.rs"]
mod tests;
