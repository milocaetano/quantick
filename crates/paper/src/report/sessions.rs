//! Sessions: one journal file each, and the ledger's questions about them.
//!
//! A session is exactly one file the account wrote (`<stamp>.csv`, or
//! `<stamp>.rerun-N.csv` when the same tape was traded again), so three replays of one
//! recording are three sessions. This module names a session ([`SessionKey`]), reads
//! its file ([`SessionInfo`]), filters rows ([`LedgerFilter`]) and groups them by day
//! and session ([`group_by_day_and_session`]); the painting stays in `ui-egui`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use quantick_engine::civil::{CivilDate, DateRange, TzOffset, civil_utc};
use quantick_sim::history::{self, SessionSource};
use quantick_trading::{ClosedTrade, Positions};
use rust_decimal::Decimal;

use super::{SourceFilter, SourceSelection};
use crate::pnl::{PnlTotal, SymbolPnl};

/// Which trade of a session file, what tags are keyed by.
pub use quantick_sim::history::TradeRef;

/// One session file, named relative to the trades folder: `<symbol folder>/<file>.csv`,
/// prefixed with `broker/` for the broker journal. Stable across restarts and the
/// control plane's identifier, so it never carries an absolute path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionKey(Arc<str>);

impl SessionKey {
    /// Read a key a caller sent. `None` unless it is exactly one symbol folder and one
    /// `.csv` file name: no absolute path, no `..`, no hidden folder. A folder may end in a
    /// dot (an MT5 suffix symbol such as `US30.`); since Windows opens `X./a.csv` as
    /// `X/a.csv`, edits compare resolved files, never spellings ([`super::session_edit`]).
    /// No part ends in a space.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let relative = text
            .strip_prefix("broker/")
            .filter(|rest| rest.contains('/'))
            .unwrap_or(text);
        let (folder, file) = relative.split_once('/')?;
        let plain = |part: &str| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with(' ')
                && !part.contains(['/', '\\', ':'])
                && !part.chars().any(char::is_control)
        };
        let csv = file
            .strip_suffix(history::FILE_EXTENSION)
            .is_some_and(|stem| stem.ends_with('.') && stem.len() > 1);
        (plain(folder) && plain(file) && csv).then(|| Self(Arc::from(text)))
    }

    /// The key of `path` when it is a session file directly inside a symbol folder of `dir`.
    #[must_use]
    pub fn of(dir: &Path, path: &Path) -> Option<Self> {
        let under = |root: &Path| {
            let mut parts = path.strip_prefix(root).ok()?.components();
            let folder = parts.next()?.as_os_str().to_str()?;
            let file = parts.next()?.as_os_str().to_str()?;
            if parts.next().is_some() {
                return None;
            }
            Self::parse(&format!("{folder}/{file}"))
        };
        under(dir).or_else(|| under(&super::journals::broker_dir(dir)).map(|key| key.for_broker()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Where the file lives under `dir`.
    #[must_use]
    pub fn path(&self, dir: &Path) -> PathBuf {
        let (folder, file) = self.parts();
        self.root(dir).join(folder).join(file)
    }

    pub fn is_broker(&self) -> bool {
        self.0.starts_with("broker/") && self.0.matches('/').count() == 2
    }

    pub fn for_broker(&self) -> Self {
        if self.is_broker() {
            self.clone()
        } else {
            Self(Arc::from(format!("broker/{}", self.0)))
        }
    }

    pub fn root(&self, dir: &Path) -> PathBuf {
        if self.is_broker() {
            super::journals::broker_dir(dir)
        } else {
            dir.to_path_buf()
        }
    }

    /// The symbol folder and the file name.
    #[must_use]
    pub fn parts(&self) -> (&str, &str) {
        let text = if self.is_broker() {
            &self.0["broker/".len()..]
        } else {
            &self.0
        };
        text.split_once('/').unwrap_or(("", &self.0))
    }

    /// `N` for a `.rerun-N.csv` file (the same tape traded again), else `None`.
    #[must_use]
    pub fn rerun(&self) -> Option<u32> {
        let stem = self.parts().1.strip_suffix(".csv")?;
        stem.rsplit_once(".rerun-")?.1.parse().ok()
    }
}

impl std::fmt::Display for SessionKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// What one session file holds, read with the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub key: SessionKey,
    pub symbol: String,
    /// `None` — a file from before the source was recorded.
    pub source: Option<SessionSource>,
    /// The trader's name for it; `None` until one is given.
    pub name: Option<String>,
    /// A file this app is still writing: its trades are in the simulator and
    /// listed as the current session, and it can never be deleted.
    pub live: bool,
    pub trades: usize,
    /// Net points over its trades.
    pub net: Decimal,
    /// When its first trade closed — the moment its file was named after.
    pub first_closed_ms: Option<i64>,
    /// Its first entry and its last exit: the span its label writes.
    pub span: Option<(i64, i64)>,
    pub tags: BTreeMap<TradeRef, Vec<String>>,
}

impl SessionInfo {
    /// The session as one file read it.
    #[must_use]
    pub fn of(key: SessionKey, symbol: String, parsed: &history::TradeHistory, live: bool) -> Self {
        let source = if key.is_broker() {
            Some(SessionSource::Broker(quantick_trading::TradeMode::Unknown))
        } else {
            parsed.source
        };
        Self {
            key,
            symbol,
            source,
            name: parsed.name.clone(),
            live,
            trades: Positions::group(parsed.trades.iter().map(|trade| ((), trade))).len(),
            net: parsed.trades.iter().fold(Decimal::ZERO, |net, trade| {
                net.saturating_add(trade.net_points())
            }),
            first_closed_ms: parsed.trades.iter().map(|trade| trade.closed_ms).min(),
            span: span_of(&parsed.trades),
            tags: parsed.tags.clone(),
        }
    }

    /// One session read straight from its file under `dir`; `None` if missing or unreadable.
    #[must_use]
    pub fn read(dir: &Path, key: &SessionKey, live: bool) -> Option<Self> {
        let text = std::fs::read_to_string(key.path(dir)).ok()?;
        let parsed = history::parse(&text).ok()?;
        let symbol = parsed
            .symbol
            .clone()
            .unwrap_or_else(|| key.parts().0.to_owned());
        Some(Self::of(key.clone(), symbol, &parsed, live))
    }

    /// What names this session everywhere (ledger header, search, delete confirm, control
    /// plane): [`session_title`] of its [`Self::stem`] and its span,
    /// `Replay · rerun 2 · 12:16–13:56`.
    #[must_use]
    pub fn label(&self, tz: TzOffset) -> String {
        session_title(&self.stem(), self.span, tz)
    }

    /// The label without its clock: the trader's name, or where the trades
    /// came from and which run of the same tape this file is.
    #[must_use]
    pub fn stem(&self) -> String {
        session_stem(self.name.as_deref(), self.source, &self.key)
    }

    /// The tags this session's file gives one of its trades.
    #[must_use]
    pub fn tags_of(&self, trade: &TradeRef) -> &[String] {
        self.tags.get(trade).map_or(&[], Vec::as_slice)
    }
}

/// Where one close was journaled: its session file, and which trade of that
/// file it is; recorded with the close, never derived again per frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournaledTrade {
    pub session: SessionKey,
    pub trade: TradeRef,
}

/// A session's label as the ledger shows it ([`SessionInfo::label`]), lowercased
/// once for the search box rather than per row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLabel {
    pub text: String,
    /// `text` lowercased — what a [`LedgerQuery`]'s words are found in.
    pub folded: String,
}

impl SessionLabel {
    #[must_use]
    pub fn new(text: String) -> Self {
        let folded = text.to_lowercase();
        Self { text, folded }
    }
}

/// A session's name without its clock: the trader's `name`, else its
/// `source`'s word and, for the same tape traded again, `· rerun N`.
#[must_use]
pub fn session_stem(name: Option<&str>, source: Option<SessionSource>, key: &SessionKey) -> String {
    name.map_or_else(
        || {
            let rerun = key
                .rerun()
                .map_or_else(String::new, |rerun| format!(" · rerun {rerun}"));
            format!("{}{rerun}", source_word(source))
        },
        str::to_owned,
    )
}

/// `Live · 12:16–13:56`: a session's `stem`, then its first entry and its
/// last exit in the display timezone; the stem alone without a span.
#[must_use]
pub fn session_title(stem: &str, span: Option<(i64, i64)>, tz: TzOffset) -> String {
    match span {
        Some((from, to)) => format!(
            "{stem} · {}\u{2013}{}",
            clock_minute(from, tz),
            clock_minute(to, tz)
        ),
        None => stem.to_owned(),
    }
}

/// A [`session_title`] split into its stem and its span with the separator
/// before it (` · 09:04–12:02`), so a narrow header can cut the stem and
/// keep the clock. A title without a span is all stem.
#[must_use]
pub fn title_span(title: &str) -> (&str, &str) {
    let is_span = |tail: &str| {
        tail.contains('\u{2013}')
            && tail
                .chars()
                .all(|c| c.is_ascii_digit() || c == ':' || c == '\u{2013}')
    };
    match title.rsplit_once(" · ") {
        Some((stem, tail)) if is_span(tail) => title.split_at(stem.len()),
        _ => (title, ""),
    }
}

/// The first entry and the last exit among `trades`.
#[must_use]
pub fn span_of<'t>(trades: impl IntoIterator<Item = &'t ClosedTrade>) -> Option<(i64, i64)> {
    trades.into_iter().fold(None, widen)
}

fn widen(span: Option<(i64, i64)>, trade: &ClosedTrade) -> Option<(i64, i64)> {
    Some(
        span.map_or((trade.opened_ms, trade.closed_ms), |(from, to)| {
            (from.min(trade.opened_ms), to.max(trade.closed_ms))
        }),
    )
}

/// `HH:MM` of `timestamp_ms` in the display timezone.
#[must_use]
pub fn clock_minute(timestamp_ms: i64, tz: TzOffset) -> String {
    let (.., hour, minute, _) = civil_utc(timestamp_ms.saturating_add(tz.offset_ms()));
    format!("{hour:02}:{minute:02}")
}

/// `HH:MM:SS` of `timestamp_ms` in the display timezone.
#[must_use]
pub fn clock_second(timestamp_ms: i64, tz: TzOffset) -> String {
    let (.., hour, minute, second) = civil_utc(timestamp_ms.saturating_add(tz.offset_ms()));
    format!("{hour:02}:{minute:02}:{second:02}")
}

/// The word a session's source reads as.
#[must_use]
pub fn source_word(source: Option<SessionSource>) -> &'static str {
    match source {
        Some(SessionSource::Broker(_)) => "Broker",
        Some(SessionSource::Live) => "Live",
        Some(SessionSource::Replay) => "Replay",
        None => "Unrecorded",
    }
}

/// The ledger's search box, read: `#tag` tokens must all be on the trade,
/// every other word must appear in its session's label. Case-insensitive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerQuery {
    pub tags: Vec<String>,
    pub words: Vec<String>,
}

impl LedgerQuery {
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut query = Self::default();
        for token in text.split_whitespace() {
            if token.starts_with('#') {
                // A lone `#` is a tag still being typed, not a filter.
                if let Some(tag) = history::normalize_tag(token) {
                    query.tags.push(tag);
                }
            } else {
                query.words.push(token.to_lowercase());
            }
        }
        query
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tags.is_empty() && self.words.is_empty()
    }

    /// Whether a trade carrying `tags`, in a session whose label lowercased
    /// is `folded_label` ([`SessionLabel::folded`]), is what was asked for.
    #[must_use]
    pub fn admits(&self, tags: &[String], folded_label: &str) -> bool {
        self.tags.iter().all(|wanted| tags.contains(wanted))
            && self
                .words
                .iter()
                .all(|word| folded_label.contains(word.as_str()))
    }
}

/// The ledger's filter: any union of source pills, a civil date span and
/// the search box. The default keeps everything.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerFilter {
    pub source: SourceSelection,
    pub range: Option<DateRange>,
    /// The search box's text, kept verbatim; [`LedgerQuery::parse`] reads it.
    pub search: String,
}

impl Default for LedgerFilter {
    fn default() -> Self {
        Self {
            source: SourceFilter::All.into(),
            range: None,
            search: String::new(),
        }
    }
}

impl LedgerFilter {
    /// The date span in words, on the date button and the folded row.
    #[must_use]
    pub fn dates_label(&self) -> String {
        self.range
            .map_or_else(|| "any date".to_owned(), DateRange::label)
    }

    /// The one line the folded filter row reads: dates and search. The
    /// source pills stay in sight above it.
    #[must_use]
    pub fn summary(&self) -> String {
        let dates = self.dates_label();
        let search = self.search.trim();
        let search = if search.is_empty() {
            String::new()
        } else {
            format!(" · {search}")
        };
        format!("{dates}{search}")
    }

    /// Whether this filter keeps every row.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self.source == SourceFilter::All.into()
            && self.range.is_none()
            && LedgerQuery::parse(&self.search).is_empty()
    }

    /// The filter, parsed once for a walk over many rows.
    #[must_use]
    pub fn matcher(&self, tz: TzOffset) -> LedgerMatcher {
        LedgerMatcher {
            source: self.source,
            range: self.range,
            query: LedgerQuery::parse(&self.search),
            tz,
        }
    }
}

/// A [`LedgerFilter`] ready to test rows.
pub struct LedgerMatcher {
    source: SourceSelection,
    range: Option<DateRange>,
    query: LedgerQuery,
    tz: TzOffset,
}

impl LedgerMatcher {
    /// Whether the position `total`, left by the rows `exits` of `history`,
    /// stays in the list: kept or hidden whole, on any exit's source, every
    /// exit's tags and its last exit's day.
    #[must_use]
    pub fn admits_position(
        &self,
        history: &super::LoadedHistory,
        exits: &[usize],
        total: &ClosedTrade,
        label: Option<&SessionLabel>,
    ) -> bool {
        let rows = exits.iter().map(|&at| &history.rows[at]);
        let tags: Vec<String> = rows.clone().flat_map(|row| row.tags.clone()).collect();
        let mut sources = rows.map(|row| row.source);
        sources.any(|source| self.admits(source, total, &tags, label))
    }

    /// Whether one trade stays in the list. `label` is its session's; a
    /// trade no session file holds is matched by its source's word.
    #[must_use]
    pub fn admits(
        &self,
        source: Option<SessionSource>,
        trade: &ClosedTrade,
        tags: &[String],
        label: Option<&SessionLabel>,
    ) -> bool {
        let folded = label.map_or_else(
            || source.map_or("unrecorded", SessionSource::as_str),
            |label| label.folded.as_str(),
        );
        self.source.admits(source)
            && self
                .range
                .is_none_or(|range| range.contains_ms(trade.closed_ms, self.tz))
            && self.query.admits(tags, folded)
    }
}

/// The label each session wears in `tz`: every session of `history`, its
/// span stretched by the closes in `live` (a file read before its newest
/// close), and a session only `live` holds yet.
#[must_use]
pub fn session_labels<'t>(
    history: Option<&super::LoadedHistory>,
    live: impl IntoIterator<Item = (&'t SessionKey, Option<SessionSource>, &'t ClosedTrade)>,
    tz: TzOffset,
) -> BTreeMap<SessionKey, SessionLabel> {
    let mut parts: BTreeMap<SessionKey, (String, Option<(i64, i64)>)> = history
        .into_iter()
        .flat_map(|history| &history.sessions)
        .map(|(key, info)| (key.clone(), (info.stem(), info.span)))
        .collect();
    for (key, source, trade) in live {
        let (_, span) = parts
            .entry(key.clone())
            .or_insert_with(|| (session_stem(None, source, key), None));
        *span = widen(*span, trade);
    }
    parts
        .into_iter()
        .map(|(key, (stem, span))| (key, SessionLabel::new(session_title(&stem, span, tz))))
        .collect()
}

/// The saved positions `filter` keeps, each as its rows in `history.rows`,
/// oldest last exit first, with `labels` from [`session_labels`]; and how many
/// positions `history` holds. Cut once per filter change.
#[must_use]
pub fn kept_positions(
    history: &super::LoadedHistory,
    labels: &BTreeMap<SessionKey, SessionLabel>,
    filter: &LedgerFilter,
    tz: TzOffset,
) -> (Vec<Vec<usize>>, usize) {
    let matcher = filter.matcher(tz);
    let grouped = super::positions::of_rows(&history.rows);
    let kept = grouped
        .all()
        .iter()
        .filter(|position| {
            let session = history.rows[position.exits[0]].session.as_ref();
            let label = session.and_then(|key| labels.get(key));
            matcher.admits_position(history, &position.exits, &position.total, label)
        })
        .map(|position| position.exits.clone())
        .collect();
    (kept, grouped.len())
}

/// Every tag in `history`, on saved rows and the live sessions' trades, with how many
/// trades carry it, most used first, then by name: what the tag editor completes.
#[must_use]
pub fn tag_counts(history: &super::LoadedHistory) -> Vec<(String, usize)> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for info in history.sessions.values() {
        // Exits of one position carry its opening time: a tag on two of
        // them is one trade's.
        let tagged: BTreeSet<(&str, i64)> = info
            .tags
            .iter()
            .flat_map(|(trade, tags)| tags.iter().map(|tag| (tag.as_str(), trade.opened_ms)))
            .collect();
        for (tag, _) in tagged {
            *counts.entry(tag).or_default() += 1;
        }
    }
    let mut counts: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(tag, count)| (tag.to_owned(), count))
        .collect();
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    counts
}

/// One session as a listing reports it: its file's facts and the trades a filter kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSummary<'a> {
    pub info: &'a SessionInfo,
    /// The name, or the default label.
    pub label: String,
    pub live: bool,
    /// Its trades the filter kept, and their net points.
    pub trades: usize,
    pub net: Decimal,
    /// When the newest kept trade closed — the listing's order.
    pub newest_closed_ms: i64,
}

/// Every session holding at least one trade `filter` keeps, newest first,
/// and how many trades the filter kept out. `live` names the sessions a tab
/// is still writing; read `history` with nothing excluded, so their trades
/// are counted from the file like every other session's.
#[must_use]
pub fn summarize_sessions<'a>(
    history: &'a super::LoadedHistory,
    filter: &LedgerFilter,
    tz: TzOffset,
    live: &BTreeSet<SessionKey>,
) -> (Vec<SessionSummary<'a>>, usize) {
    let labels = session_labels(Some(history), std::iter::empty(), tz);
    let matcher = filter.matcher(tz);
    let mut kept: BTreeMap<&SessionKey, (usize, Decimal, i64)> = BTreeMap::new();
    let mut hidden = 0usize;
    for position in super::positions::of_rows(&history.rows).all() {
        let Some(key) = history.rows[position.exits[0]].session.as_ref() else {
            continue;
        };
        if !matcher.admits_position(history, &position.exits, &position.total, labels.get(key)) {
            hidden += 1;
            continue;
        }
        let entry = kept.entry(key).or_insert((0, Decimal::ZERO, i64::MIN));
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(position.total.net_points());
        entry.2 = entry.2.max(position.total.closed_ms);
    }
    let mut sessions: Vec<SessionSummary<'a>> = kept
        .into_iter()
        .filter_map(|(key, (trades, net, newest_closed_ms))| {
            let info = history.sessions.get(key)?;
            Some(SessionSummary {
                info,
                label: labels
                    .get(key)
                    .map(|label| label.text.clone())
                    .unwrap_or_default(),
                live: live.contains(key),
                trades,
                net,
                newest_closed_ms,
            })
        })
        .collect();
    sessions.sort_by(|a, b| {
        b.newest_closed_ms
            .cmp(&a.newest_closed_ms)
            .then_with(|| a.info.key.cmp(&b.info.key))
    });
    (sessions, hidden)
}

/// The keys of the files `live` names under `dir`.
#[must_use]
pub fn live_keys(dir: &Path, live: &[PathBuf]) -> BTreeSet<SessionKey> {
    live.iter()
        .filter_map(|path| SessionKey::of(dir, path))
        .collect()
}

/// One civil day of the ledger, and the sessions that closed trades on it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayGroup {
    pub day: CivilDate,
    pub count: usize,
    pub net: Decimal,
    /// The same net in every figure, and as the header reads it.
    pub pnl: PnlTotal,
    pub net_text: String,
    /// The sign of the header's leading figure, which its colour follows.
    pub tint: Decimal,
    /// In the order their newest trade appears.
    pub sessions: Vec<SessionGroup>,
}

/// One session's trades inside one day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGroup {
    /// `None` for trades no file under the trades folder holds.
    pub key: Option<SessionKey>,
    pub count: usize,
    pub net: Decimal,
    /// The same net in every figure.
    pub pnl: PnlTotal,
    /// The leading figure alone, as the session row writes it.
    pub lead: String,
    /// The sign of the row's leading figure, which its colour follows.
    pub tint: Decimal,
    /// Positions in the grouped input, in input order.
    pub items: Vec<usize>,
    /// The row of its own it gets, set by [`place_session_rows`].
    pub row: SessionRow,
}

/// What stands above a session's trades inside one day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionRow {
    /// Nothing: no file holds this session, so there is nothing to name.
    #[default]
    Bare,
    /// Its row: label, count, net, fold caret.
    Head,
    /// The rename or delete row an edit puts in its place.
    Inline,
}

/// Group rows already in ledger order (newest first) by the civil day they
/// closed on, then by session. Sessions of one day may interleave in time (replays
/// of one tape close trades at the same venue times), so a session collects its rows
/// wherever they fall in the day, and a day collects its rows wherever they fall in
/// the list, so a re-run crossing midnight never lists a day twice. Every net is
/// worded by the last trade's reader, the one reader a ledger holds.
pub fn group_by_day_and_session<'a>(
    items: impl IntoIterator<Item = (Option<&'a SessionKey>, SymbolPnl<'a>, &'a ClosedTrade)>,
    tz: TzOffset,
) -> Vec<DayGroup> {
    let mut days: Vec<DayGroup> = Vec::new();
    let mut day_at: BTreeMap<i64, usize> = BTreeMap::new();
    let mut reader = None;
    for (index, (key, pnl, trade)) in items.into_iter().enumerate() {
        reader = Some(pnl.reader);
        let day = CivilDate::from_ms(trade.closed_ms, tz);
        let at = *day_at.entry(day.day_number()).or_insert_with(|| {
            days.push(DayGroup {
                day,
                count: 0,
                net: Decimal::ZERO,
                pnl: PnlTotal::default(),
                net_text: String::new(),
                tint: Decimal::ZERO,
                sessions: Vec::new(),
            });
            days.len() - 1
        });
        let group = &mut days[at];
        group.count += 1;
        group.net = group.net.saturating_add(trade.net_points());
        pnl.add_to(&mut group.pnl, trade);
        let at = match group
            .sessions
            .iter()
            .position(|session| session.key.as_ref() == key)
        {
            Some(position) => position,
            None => {
                group.sessions.push(SessionGroup {
                    key: key.cloned(),
                    count: 0,
                    net: Decimal::ZERO,
                    pnl: PnlTotal::default(),
                    lead: String::new(),
                    tint: Decimal::ZERO,
                    items: Vec::new(),
                    row: SessionRow::Bare,
                });
                group.sessions.len() - 1
            }
        };
        let session = &mut group.sessions[at];
        session.count += 1;
        session.net = session.net.saturating_add(trade.net_points());
        pnl.add_to(&mut session.pnl, trade);
        session.items.push(index);
    }
    if let Some(reader) = reader {
        for day in &mut days {
            (day.net_text, day.tint) = reader.worded(&day.pnl);
            for session in &mut day.sessions {
                session.lead = reader.word_split(&session.pnl).0;
                session.tint = reader.tint(&session.pnl);
            }
        }
    }
    days
}

/// Give each session of `days` its row. Every session a file holds is headed, even a
/// day's only one; one no file holds stays bare. The edit's inline row stands once, in
/// the newest open day the session closed trades on, so a multi-day session never gets
/// two rename fields or delete confirms. `inline_placed` carries that across every
/// list one ledger cuts; folded days (`collapsed_days`, by day number) show nothing.
pub fn place_session_rows(
    days: &mut [DayGroup],
    editing: Option<&SessionKey>,
    collapsed_days: &BTreeSet<i64>,
    inline_placed: &mut bool,
) {
    for day in days {
        if collapsed_days.contains(&day.day.day_number()) {
            continue;
        }
        for session in &mut day.sessions {
            session.row = match &session.key {
                Some(key) if editing == Some(key) && !*inline_placed => {
                    *inline_placed = true;
                    SessionRow::Inline
                }
                Some(_) => SessionRow::Head,
                None => SessionRow::Bare,
            };
        }
    }
}

#[cfg(test)]
#[path = "sessions_tests.rs"]
mod sessions_tests;
