//! What the Trades ledger keeps between frames, without its painting.
//!
//! The view (the filter row and folded sessions) and the session layer's gestures:
//! the focused session row, the saved trade the tag strip edits, a pending rename or
//! delete, and the filter's cut of the saved rows. The window paints this state and
//! turns input into [`SessionPress`]es; the control plane uses [`LedgerView::apply`].

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::civil::{DateRange, TzOffset};
use quantick_sim::history::{self, SessionSource};
use quantick_trading::{ClosedTrade, Positions};

use super::session_edit::JournalEdit;
use super::sessions::{
    JournaledTrade, LedgerFilter, SessionKey, SessionLabel, TradeRef, kept_positions,
    session_labels, tag_counts,
};
use super::{LoadedHistory, SourceSelection};

/// One of this session's closed trades as the ledger lists it: where it was
/// journaled, and the tags its file gives it.
pub struct LiveTrade<'a> {
    /// Its index among the session's closed trades.
    pub index: usize,
    pub trade: &'a ClosedTrade,
    /// `None` for a close no file under the trades folder holds.
    pub at: Option<&'a JournaledTrade>,
    pub source: Option<SessionSource>,
    pub tags: &'a [String],
}

/// Which position of the ledger: its session file, opening time and side,
/// what [`Positions`] groups by. A position no file holds has no session.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct PositionRef {
    pub session: Option<SessionKey>,
    pub opened_ms: i64,
    pub long: bool,
}

impl PositionRef {
    #[must_use]
    pub fn of(session: Option<&SessionKey>, trade: &ClosedTrade) -> Self {
        Self {
            session: session.cloned(),
            opened_ms: trade.opened_ms,
            long: trade.side == quantick_engine::Side::Buy,
        }
    }
}

/// What the ledger lists: its filter, the sessions folded shut inside their
/// day and the positions opened to their exits. Not persisted — the ledger
/// opens on everything, each position on one row.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerView {
    pub filter: LedgerFilter,
    pub folded: BTreeSet<SessionKey>,
    pub expanded: BTreeSet<PositionRef>,
}

/// One change to a [`LedgerView`]; what it leaves `None` stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerViewChange {
    /// Drop every filter first: every source, any date, no search.
    pub clear: bool,
    pub source: Option<SourceSelection>,
    /// `Some(None)` drops the date span.
    pub range: Option<Option<DateRange>>,
    pub search: Option<String>,
    /// Sessions to fold (`true`) or open.
    pub fold: Vec<(SessionKey, bool)>,
    /// Positions to open to their exits (`true`) or close.
    pub expand: Vec<(PositionRef, bool)>,
}

impl LedgerView {
    /// Apply `change`; answers whether the view moved.
    pub fn apply(&mut self, change: &LedgerViewChange) -> bool {
        let before = self.clone();
        if change.clear {
            self.filter = LedgerFilter::default();
        }
        if let Some(source) = change.source {
            self.filter.source = source;
        }
        if let Some(range) = change.range {
            self.filter.range = range;
        }
        if let Some(search) = &change.search {
            self.filter.search.clone_from(search);
        }
        for (key, folded) in &change.fold {
            self.set_folded(key.clone(), *folded);
        }
        for (position, expanded) in &change.expand {
            self.set_expanded(position.clone(), *expanded);
        }
        *self != before
    }

    pub fn set_expanded(&mut self, position: PositionRef, expanded: bool) {
        if expanded {
            self.expanded.insert(position);
        } else {
            self.expanded.remove(&position);
        }
    }

    pub fn set_folded(&mut self, key: SessionKey, folded: bool) {
        if folded {
            self.folded.insert(key);
        } else {
            self.folded.remove(&key);
        }
    }
}

/// A session edit waiting on its inline row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LedgerEdit {
    Rename {
        session: SessionKey,
        text: String,
    },
    ConfirmDelete {
        session: SessionKey,
        label: String,
        trades: usize,
    },
}

impl LedgerEdit {
    #[must_use]
    pub fn session(&self) -> &SessionKey {
        match self {
            Self::Rename { session, .. } | Self::ConfirmDelete { session, .. } => session,
        }
    }
}

/// What a session row, its menu, an inline row or a key asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPress {
    Report(super::scope::ReportRequest),
    Fold(SessionKey, bool),
    StartRename(SessionKey),
    /// The session, its label and its trade count, which the confirm names.
    StartDelete(SessionKey, String, usize),
    Cancel,
    Apply(JournalEdit),
}

/// This session's own closes as the host holds them, index-aligned: the
/// trades, where each was journaled and the source it closed under.
#[derive(Clone, Copy, Default)]
pub struct LiveCloses<'a> {
    pub trades: &'a [ClosedTrade],
    pub at: &'a [Option<JournaledTrade>],
    pub sources: &'a [SessionSource],
}

impl<'a> LiveCloses<'a> {
    /// Each journaled close: its session, its source and the trade.
    fn journaled(
        self,
    ) -> impl Iterator<Item = (&'a SessionKey, Option<SessionSource>, &'a ClosedTrade)> {
        self.trades
            .iter()
            .enumerate()
            .filter_map(move |(index, trade)| {
                let at = self.at.get(index)?.as_ref()?;
                Some((&at.session, self.sources.get(index).copied(), trade))
            })
    }
}

/// The saved rows a filter keeps and every session's label, for the filter,
/// timezone and count of this session's closes it was cut with.
pub struct LedgerCut {
    tz: TzOffset,
    filter: LedgerFilter,
    live: usize,
    /// Each kept position as its history rows, oldest last exit first.
    pub kept: Vec<Vec<usize>>,
    /// How many positions the history holds, kept or not.
    pub saved: usize,
    pub labels: BTreeMap<SessionKey, SessionLabel>,
}

/// The ledger's session layer between frames.
#[derive(Default)]
pub struct LedgerState {
    pub view: LedgerView,
    /// A saved row the trader selected — what the tag strip edits.
    pub selected_saved: Option<(SessionKey, TradeRef)>,
    /// The session row F2 and Del act on.
    pub focused: Option<SessionKey>,
    /// A rename or a delete waiting on its inline row.
    pub edit: Option<LedgerEdit>,
    /// The edit just started: its inline row takes the keyboard once, when next drawn.
    pub focus_edit: bool,
    /// The tag strip's text and the trade it was opened for.
    pub tag_text: Option<(SessionKey, TradeRef, String)>,
    /// Every tag on record with its count, for the strip's completions.
    pub known_tags: Vec<(String, usize)>,
    /// The filter's cut; [`Self::ensure_cut`] keeps it current.
    pub cut: Option<LedgerCut>,
    /// Moves on every journal write, edit, import or folder change the
    /// ledger hears of: what reads the journals beside it reads again.
    pub journal_generation: u64,
}

impl LedgerState {
    /// The folder was read again: the cut and the completions go stale, and a session
    /// the read no longer holds leaves the focus, the selection, an open edit, the tag
    /// strip and the folds, so nothing acts on it again.
    pub fn reloaded(&mut self, history: &LoadedHistory) {
        self.cut = None;
        self.known_tags = tag_counts(history);
        let held = |key: &SessionKey| history.sessions.contains_key(key);
        self.view.folded.retain(held);
        self.view
            .expanded
            .retain(|position| position.session.as_ref().is_none_or(held));
        if self.focused.as_ref().is_some_and(|key| !held(key)) {
            self.focused = None;
        }
        if self
            .selected_saved
            .as_ref()
            .is_some_and(|(key, _)| !held(key))
        {
            self.selected_saved = None;
        }
        if self.edit.as_ref().is_some_and(|edit| !held(edit.session())) {
            self.edit = None;
            self.focus_edit = false;
        }
        if self.tag_text.as_ref().is_some_and(|(key, ..)| !held(key)) {
            self.tag_text = None;
        }
    }

    /// Cut the saved rows for the filter in force, unless the standing cut matches this
    /// filter, timezone and count of `live`'s closes. Labels are built once per cut; a
    /// close since the folder was read stretches its session's span so every surface agrees.
    pub fn ensure_cut(
        &mut self,
        history: Option<&LoadedHistory>,
        live: LiveCloses<'_>,
        tz: TzOffset,
    ) {
        if let Some(cut) = self.project_cut(history, live, tz) {
            self.cut = Some(cut);
        }
    }

    /// Borrow the current inputs to prepare a cut without installing it.
    /// UI models can carry the result through their own revision-checked update.
    pub fn project_cut(
        &self,
        history: Option<&LoadedHistory>,
        live: LiveCloses<'_>,
        tz: TzOffset,
    ) -> Option<LedgerCut> {
        let closes = live.trades.len();
        if self
            .cut
            .as_ref()
            .is_some_and(|cut| cut.tz == tz && cut.filter == self.view.filter && cut.live == closes)
        {
            return None;
        }
        let labels = session_labels(history, live.journaled(), tz);
        let (kept, saved) = history.map_or_else(Default::default, |history| {
            kept_positions(history, &labels, &self.view.filter, tz)
        });
        Some(LedgerCut {
            tz,
            filter: self.view.filter.clone(),
            live: closes,
            kept,
            saved,
            labels,
        })
    }

    /// Apply what a session row, an inline row or a key asked for; an edit
    /// leaves for the host. A rename starts from the name `history` holds.
    pub fn apply(
        &mut self,
        press: SessionPress,
        history: Option<&LoadedHistory>,
    ) -> Option<JournalEdit> {
        match press {
            SessionPress::Report(_) => None,
            SessionPress::Fold(key, folded) => {
                self.view.set_folded(key.clone(), folded);
                self.focused = Some(key);
                None
            }
            SessionPress::StartRename(key) => {
                self.focused = Some(key.clone());
                let text = history
                    .and_then(|history| history.sessions.get(&key))
                    .and_then(|info| info.name.clone())
                    .unwrap_or_default();
                self.edit = Some(LedgerEdit::Rename { session: key, text });
                self.focus_edit = true;
                None
            }
            SessionPress::StartDelete(key, label, trades) => {
                self.focused = Some(key.clone());
                self.edit = Some(LedgerEdit::ConfirmDelete {
                    session: key,
                    label,
                    trades,
                });
                self.focus_edit = true;
                None
            }
            SessionPress::Cancel => {
                self.edit = None;
                None
            }
            SessionPress::Apply(edit) => {
                self.edit = None;
                Some(edit)
            }
        }
    }

    /// A trade row was selected: F2 and Del no longer act on a session row picked
    /// before it, nor on the trade's own session.
    pub fn trade_selected(&mut self) {
        self.focused = None;
    }

    /// The rows were cut; `placed` says whether they hold the edit's inline
    /// row. An edit whose row is unreachable (folded, filtered away or past the
    /// revealed pages) is cancelled.
    pub fn edit_placed(&mut self, placed: bool) {
        if !placed {
            self.edit = None;
            self.focus_edit = false;
        }
    }

    /// This session's positions the filter in force keeps, newest first,
    /// each as its exits in closing order, and how many it hides — said on
    /// screen, never dropped. `at` and `sources` are index-aligned with
    /// `trades`; tags are read from each trade's own file, the label from the
    /// standing cut.
    #[must_use]
    pub fn live_trades<'a>(
        &self,
        trades: &'a [ClosedTrade],
        at: &'a [Option<JournaledTrade>],
        sources: &[SessionSource],
        history: Option<&'a LoadedHistory>,
        tz: TzOffset,
    ) -> (Vec<Vec<LiveTrade<'a>>>, usize) {
        let matcher = self.view.filter.matcher(tz);
        let labels = self.cut.as_ref().map(|cut| &cut.labels);
        let journaled = |index: usize| at.get(index).and_then(Option::as_ref);
        let grouped = Positions::group(
            trades
                .iter()
                .enumerate()
                .map(|(index, trade)| (journaled(index).map(|at| &at.session), trade)),
        );
        let mut hidden = 0;
        let mut kept = Vec::new();
        for position in grouped.all().iter().rev() {
            let exits: Vec<LiveTrade<'a>> = position
                .exits
                .iter()
                .map(|&index| {
                    let at = journaled(index);
                    LiveTrade {
                        index,
                        trade: &trades[index],
                        at,
                        source: sources.get(index).copied(),
                        tags: at
                            .and_then(|at| Some((history?.sessions.get(&at.session)?, at)))
                            .map_or(&[][..], |(info, at)| info.tags_of(&at.trade)),
                    }
                })
                .collect();
            let label = exits
                .first()
                .and_then(|exit| labels?.get(&exit.at?.session));
            let tags: Vec<String> = exits.iter().flat_map(|exit| exit.tags.to_vec()).collect();
            let admits =
                |exit: &LiveTrade<'_>| matcher.admits(exit.source, &position.total, &tags, label);
            if exits.iter().any(admits) {
                kept.push(exits);
            } else {
                hidden += 1;
            }
        }
        (kept, hidden)
    }

    /// The trade the tag strip edits, and its tags as its file holds them.
    /// `live` is the selected live trade's journal entry (`Some(None)` for one no file
    /// holds, with nothing to tag); `None` leaves the saved selection to answer.
    #[must_use]
    pub fn tag_target(
        &self,
        live: Option<Option<&JournaledTrade>>,
        history: Option<&LoadedHistory>,
    ) -> Option<(SessionKey, TradeRef, Vec<String>)> {
        let (key, trade) = match live {
            Some(at) => {
                let at = at?;
                (at.session.clone(), at.trade)
            }
            None => self.selected_saved.clone()?,
        };
        let tags = history
            .and_then(|history| history.sessions.get(&key))
            .map(|info| info.tags_of(&trade).to_vec())
            .unwrap_or_default();
        Some((key, trade, tags))
    }

    /// What F2 (`rename`) or Del asks for, on the focused session only, never a selected
    /// trade's; Del on a session in `live` asks for nothing, as a tab is still writing it.
    #[must_use]
    pub fn key_press(
        &self,
        rename: bool,
        live: &BTreeSet<SessionKey>,
        history: Option<&LoadedHistory>,
    ) -> Option<SessionPress> {
        let key = self.focused.clone()?;
        if rename {
            return Some(SessionPress::StartRename(key));
        }
        if live.contains(&key) {
            return None;
        }
        let label = self
            .cut
            .as_ref()
            .and_then(|cut| cut.labels.get(&key))
            .map_or_else(|| key.to_string(), |label| label.text.clone());
        let trades = history
            .and_then(|history| history.sessions.get(&key))
            .map_or(0, |info| info.trades);
        Some(SessionPress::StartDelete(key, label, trades))
    }
}

/// The tags on record (`known`, most used first) that complete the tag
/// strip's `text`, at most `limit`: those starting with the token being
/// typed (the last one, unless the text ends in a space), none already typed.
#[must_use]
pub fn tag_suggestions<'k>(
    known: &'k [(String, usize)],
    text: &str,
    limit: usize,
) -> Vec<(&'k str, usize)> {
    let (typed, partial) = split_typing(text);
    let typed: Vec<String> = typed
        .split_whitespace()
        .filter_map(history::normalize_tag)
        .collect();
    let prefix = partial.trim_start_matches('#').to_lowercase();
    known
        .iter()
        .filter(|(tag, _)| tag.starts_with(&prefix) && !typed.contains(tag))
        .take(limit)
        .map(|(tag, count)| (tag.as_str(), *count))
        .collect()
}

/// The tag strip's `text` with the token being typed replaced by `#tag`
/// and a space, ready for the next one.
#[must_use]
pub fn complete_tag(text: &str, tag: &str) -> String {
    let (typed, _) = split_typing(text);
    if typed.trim().is_empty() {
        format!("#{tag} ")
    } else {
        format!("{} #{tag} ", typed.trim_end())
    }
}

/// `text` split before the token being typed: everything up to its last
/// whitespace, and what follows it — empty when the text ends in a space.
fn split_typing(text: &str) -> (&str, &str) {
    text.rsplit_once(char::is_whitespace).unwrap_or(("", text))
}

#[cfg(test)]
#[path = "ledger_state_tests.rs"]
mod ledger_state_tests;
