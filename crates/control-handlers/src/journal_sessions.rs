//! `session.journal.set` and `session.journal.delete`: the Trades ledger's
//! session acts — list through the ledger's filter, rename, tag, set what
//! the ledger shows, delete — over the window's [`PaperOwner`].
//!
//! Every write goes through the owner's `edit_journal`, which the window
//! answers with the very call its ledger gestures make, so a refusal here and
//! a refusal on screen are one refusal. Listing reads the folder directly:
//! it changes nothing the window holds. A view call sets the active tab's
//! ledger through the same state its filter row and fold carets change.
//! `session.journal.pick` picks a ledger row through the transition a row
//! click takes, so the chart marks and centres on it as it does for a click.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use crate::trade::PaperOwner;
use quantick_control::{
    error::{ControlError, codes},
    registry::RegistryError,
    wire::{WireU64, canonical_decimal},
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::{admission::known_error, journal::NewEvent};
use quantick_control_wire::journal_sessions::{
    JOURNAL_DELETE, JOURNAL_DELETE_CAPABILITY_ID, JOURNAL_EXPAND, JOURNAL_EXPAND_CAPABILITY_ID,
    JOURNAL_PICK, JOURNAL_PICK_CAPABILITY_ID, JOURNAL_PICK_EVENT_KIND, JOURNAL_SESSIONS,
    JOURNAL_SESSIONS_CAPABILITY_ID, JOURNAL_SESSIONS_EVENT_KIND, JOURNAL_SOURCES,
    JOURNAL_SOURCES_CAPABILITY_ID, JournalDeleteInput, JournalExpandInput, JournalLedgerView,
    JournalOpenedTrade, JournalPickInput, JournalPickResult, JournalSessionSnapshot,
    JournalSessionsInput, JournalSessionsResult, JournalSourceFilter, JournalSourcesInput,
    JournalTaggedTrade, MAX_LISTED_SESSIONS, MAX_LISTED_TAGGED_TRADES,
};
use quantick_control_wire::session::MODULE_ID;
use quantick_engine::civil::{DateRange, parse_iso_date};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_paper::report::chart_trades::{ChartPick, PickRefusal};
use quantick_paper::report::journals::load as load_history;
use quantick_paper::report::ledger_state::{LedgerView, LedgerViewChange, PositionRef};
use quantick_paper::report::session_edit::{JournalEdit, JournalEditOutcome, SessionEditError};
use quantick_paper::report::sessions::{
    LedgerFilter, SessionInfo, SessionKey, TradeRef, live_keys, source_word, summarize_sessions,
};
use quantick_paper::report::{SourceFilter, SourceSelection};

use serde_json::json;

/// The Trades ledger family: these calls and `session.report.open` borrow
/// the window's [`PaperOwner`] for their length.
pub struct Ledger;

impl Family for Ledger {
    type Lent<'a> = Box<dyn PaperOwner + 'a>;
}

/// Dock the five calls. They act on the trader's trades journal, which no
/// tape owns: a replay's control trace never records them, and a replay
/// never renames, tags, deletes or picks by itself.
///
/// # Errors
/// A capability already docked.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Ledger> + ?Sized,
    A: JournalAccess,
{
    dock_call::<JournalSessionsInput, H, A>(registry)?;
    dock_call::<JournalDeleteInput, H, A>(registry)?;
    dock_call::<JournalExpandInput, H, A>(registry)?;
    dock_call::<JournalSourcesInput, H, A>(registry)?;
    dock_call::<JournalPickInput, H, A>(registry)
}

/// `session.journal.pick`: a ledger row picked through the transition a row
/// click takes.
impl<H: Lend<Ledger> + ?Sized> Call<H> for JournalPickInput {
    type Input = Self;
    type Answer = JournalPickResult;
    const SPEC: CallSpec = CallSpec::untraced(JOURNAL_PICK);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<JournalPickResult, ControlError> {
        if input.journaled_trade.is_some() && input.paper_trade_row.is_some() {
            return Err(ControlError::invalid_request(
                "name either journaled_trade or paper_trade_row, not both",
            ));
        }
        let trade = input.journaled_trade.as_ref();
        let session = trade.map(|trade| key(&trade.session)).transpose()?;
        let pick = match (trade.zip(session.as_ref()), input.paper_trade_row) {
            (Some((trade, session)), _) => Some(ChartPick::Journaled(
                session,
                TradeRef {
                    opened_ms: trade.opened_unix_ms,
                    closed_ms: trade.closed_unix_ms,
                    nth: trade.nth,
                },
            )),
            (None, Some(row)) => Some(ChartPick::Session(
                usize::try_from(row.get()).map_err(|_| pick_refusal(PickRefusal::UnknownTrade))?,
            )),
            (None, None) => None,
        };
        let centred = host.lend().pick_ledger_trade(pick).map_err(pick_refusal)?;
        let result = JournalPickResult {
            journaled_trade: input.journaled_trade,
            paper_trade_row: input.paper_trade_row,
            centred,
        };
        let payload = json!({ "journal_pick": crate::call::answer(&result)? });
        cx.access.record_event(NewEvent::by(
            MODULE_ID,
            JOURNAL_PICK_EVENT_KIND,
            cx.actor,
            payload,
        ));
        Ok(result)
    }
}

/// A pick's refusal, its stable `details.code` beside the control code.
fn pick_refusal(refusal: PickRefusal) -> ControlError {
    let (code, message, detail, next_step) = match refusal {
        PickRefusal::NoLedger => (
            codes::CAPABILITY_UNAVAILABLE,
            "no tab holds a Trades ledger",
            "no_ledger",
            "open a chart tab and call again",
        ),
        PickRefusal::UnknownTrade => (
            codes::INVALID_REQUEST,
            "the Trades ledger holds no such trade",
            "trade_not_found",
            "send a row exactly as interaction.selection or session.journal.set's listing reports it",
        ),
    };
    let mut error = known_error(code, message, false);
    error.context.details = Some(json!({ "code": detail }));
    error.context.next_steps = vec![next_step.to_owned()];
    error
}

/// `session.journal.set`: list through the ledger's filter, set its view,
/// rename or tag.
impl<H: Lend<Ledger> + ?Sized> Call<H> for JournalSessionsInput {
    type Input = Self;
    type Answer = JournalSessionsResult;
    const SPEC: CallSpec = CallSpec::untraced(JOURNAL_SESSIONS);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<JournalSessionsResult, ControlError> {
        let mut owner = host.lend();
        let paper = &mut *owner;
        let edit = match input {
            Self::List {
                source,
                from,
                to,
                search,
                symbol,
            } => {
                let filter = LedgerFilter {
                    source: source_filter(source.unwrap_or_default()).into(),
                    range: date_range(from.as_deref(), to.as_deref())?,
                    search: search.unwrap_or_default(),
                };
                return Ok(list(paper, &filter, symbol.as_deref()));
            }
            Self::View {
                clear,
                source,
                from,
                to,
                search,
                fold,
            } => {
                let change = LedgerViewChange {
                    clear,
                    source: source.map(|source| source_filter(source).into()),
                    range: date_range(from.as_deref(), to.as_deref())?.map(Some),
                    search,
                    fold: fold
                        .iter()
                        .map(|fold| Ok((key(&fold.session)?, fold.folded)))
                        .collect::<Result<_, ControlError>>()?,
                    ..LedgerViewChange::default()
                };
                return view(paper, cx, &change);
            }
            Self::Rename { session, name } => JournalEdit::Rename {
                session: key(&session)?,
                name,
            },
            Self::Tag {
                session,
                opened_unix_ms,
                closed_unix_ms,
                nth,
                tags,
            } => JournalEdit::Tag {
                session: key(&session)?,
                trade: TradeRef {
                    opened_ms: opened_unix_ms,
                    closed_ms: closed_unix_ms,
                    nth,
                },
                tags,
            },
        };
        run_edit(paper, cx, &edit)
    }
}

/// `session.journal.expand`: a grouped row's click.
impl<H: Lend<Ledger> + ?Sized> Call<H> for JournalExpandInput {
    type Input = Self;
    type Answer = JournalSessionsResult;
    const SPEC: CallSpec = CallSpec::untraced(JOURNAL_EXPAND);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<JournalSessionsResult, ControlError> {
        let position = PositionRef {
            session: Some(key(&input.session)?),
            opened_ms: input.opened_unix_ms,
            long: input.long,
        };
        let change = LedgerViewChange {
            expand: vec![(position, input.expanded)],
            ..LedgerViewChange::default()
        };
        view(&mut *host.lend(), cx, &change)
    }
}

/// `session.journal.sources`: the source pills.
impl<H: Lend<Ledger> + ?Sized> Call<H> for JournalSourcesInput {
    type Input = Self;
    type Answer = JournalSessionsResult;
    const SPEC: CallSpec = CallSpec::untraced(JOURNAL_SOURCES);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<JournalSessionsResult, ControlError> {
        if input.sources.len() > SourceFilter::PILLS.len() {
            let mut error = ControlError::invalid_request("at most five sources");
            error.context.details = Some(json!({"code": "invalid_sources"}));
            return Err(error);
        }
        let change = LedgerViewChange {
            source: Some(union_of(input.sources)),
            ..LedgerViewChange::default()
        };
        view(&mut *host.lend(), cx, &change)
    }
}

/// `session.journal.delete`: move a saved session out of the journal.
impl<H: Lend<Ledger> + ?Sized> Call<H> for JournalDeleteInput {
    type Input = Self;
    type Answer = JournalSessionsResult;
    const SPEC: CallSpec = CallSpec::untraced(JOURNAL_DELETE);

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<JournalSessionsResult, ControlError> {
        let edit = JournalEdit::Delete {
            session: key(&input.session)?,
        };
        run_edit(&mut *host.lend(), cx, &edit)
    }
}

/// One edit through the window, read back and journaled.
fn run_edit<A: JournalAccess>(
    paper: &mut dyn PaperOwner,
    cx: &mut CallCx<'_, A>,
    edit: &JournalEdit,
) -> Result<JournalSessionsResult, ControlError> {
    let outcome = paper.edit_journal(edit).map_err(refusal)?;
    let scope = paper.journal_scope();
    let tz = paper.journal_timezone();
    let live = live_keys(&scope.dir, &scope.live);
    let result = match &outcome {
        JournalEditOutcome::Deleted { session, moved_to } => {
            let relative = moved_to
                .strip_prefix(session.root(&scope.dir))
                .map_err(|_| {
                    ControlError::invalid_request(
                        "deleted session destination is outside its journal",
                    )
                })?;
            let origin = if session.is_broker() { "broker/" } else { "" };
            JournalSessionsResult {
                moved_to: Some(format!(
                    "{origin}{}",
                    relative.to_string_lossy().replace('\\', "/")
                )),
                ..answer("delete", true)
            }
        }
        JournalEditOutcome::Renamed { session, .. }
        | JournalEditOutcome::Tagged { session, .. } => {
            let action = match outcome {
                JournalEditOutcome::Renamed { .. } => "rename",
                _ => "tag",
            };
            JournalSessionsResult {
                session: SessionInfo::read(&scope.dir, session, live.contains(session))
                    .map(|info| snapshot(&info, info.label(tz), info.trades, info.net)),
                ..answer(action, true)
            }
        }
    };
    journal_event(cx, &result)?;
    Ok(result)
}

/// Set or read the active ledger's view; a change that moved it journals.
fn view<A: JournalAccess>(
    paper: &mut dyn PaperOwner,
    cx: &mut CallCx<'_, A>,
    change: &LedgerViewChange,
) -> Result<JournalSessionsResult, ControlError> {
    let ledger = paper.active_desk_mut().map(|desk| desk.ledger_view(change));
    let (view, changed) = ledger.ok_or_else(|| {
        let mut error = known_error(
            codes::CAPABILITY_UNAVAILABLE,
            "no tab holds a Trades ledger",
            false,
        );
        error.context.details = Some(json!({ "code": "no_ledger" }));
        error.context.next_steps = vec!["open a chart tab and call again".to_owned()];
        error
    })?;
    let result = JournalSessionsResult {
        view: Some(ledger_view(&view)),
        ..answer("view", changed)
    };
    if changed {
        journal_event(cx, &result)?;
    }
    Ok(result)
}

fn journal_event<A: JournalAccess>(
    cx: &mut CallCx<'_, A>,
    result: &JournalSessionsResult,
) -> Result<(), ControlError> {
    let payload = json!({ "journal_session": crate::call::answer(result)? });
    cx.access.record_event(NewEvent::by(
        MODULE_ID,
        JOURNAL_SESSIONS_EVENT_KIND,
        cx.actor,
        payload,
    ));
    Ok(())
}

/// A result carrying nothing but its action.
fn answer(action: &str, changed: bool) -> JournalSessionsResult {
    JournalSessionsResult {
        action: action.to_owned(),
        changed,
        session: None,
        moved_to: None,
        view: None,
        sessions: Vec::new(),
        session_count: WireU64::new(0),
        sessions_truncated: false,
        hidden_trades: WireU64::new(0),
    }
}

/// The listing: the folder read with nothing excluded, so a live session's
/// trades count from its file like every other session's.
fn list(
    paper: &mut dyn PaperOwner,
    filter: &LedgerFilter,
    symbol: Option<&str>,
) -> JournalSessionsResult {
    let scope = paper.journal_scope();
    let tz = paper.journal_timezone();
    let history = load_history(&scope.dir, symbol, &[]);
    let live = live_keys(&scope.dir, &scope.live);
    let (summaries, hidden) = summarize_sessions(&history, filter, tz, &live);
    let count = summaries.len();
    let sessions = summaries
        .iter()
        .take(MAX_LISTED_SESSIONS)
        .map(|summary| {
            let mut info = summary.info.clone();
            info.live = summary.live;
            snapshot(&info, summary.label.clone(), summary.trades, summary.net)
        })
        .collect();
    JournalSessionsResult {
        sessions,
        session_count: wire_count(count),
        sessions_truncated: count > MAX_LISTED_SESSIONS,
        hidden_trades: wire_count(hidden),
        ..answer("list", false)
    }
}

fn snapshot(
    info: &SessionInfo,
    label: String,
    trades: usize,
    net: rust_decimal::Decimal,
) -> JournalSessionSnapshot {
    let tagged_trades = info
        .tags
        .iter()
        .take(MAX_LISTED_TAGGED_TRADES)
        .map(|(trade, tags)| JournalTaggedTrade {
            opened_unix_ms: trade.opened_ms,
            closed_unix_ms: trade.closed_ms,
            nth: trade.nth,
            tags: tags.clone(),
        })
        .collect();
    JournalSessionSnapshot {
        session: info.key.to_string(),
        symbol: info.symbol.clone(),
        source: source_word(info.source).to_lowercase(),
        name: info.name.clone(),
        label,
        live: info.live,
        trade_count: wire_count(trades),
        net_points: canonical_decimal(net),
        first_closed_unix_ms: info.first_closed_ms,
        tagged_trades,
        tagged_trades_truncated: info.tags.len() > MAX_LISTED_TAGGED_TRADES,
    }
}

fn ledger_view(view: &LedgerView) -> JournalLedgerView {
    let selected = view.filter.source;
    JournalLedgerView {
        source: selected
            .single()
            .map_or_else(Default::default, source_word_of),
        sources: selected.parts().map(source_word_of).collect(),
        from: view.filter.range.map(|range| range.start.iso()),
        to: view.filter.range.map(|range| range.end.iso()),
        search: view.filter.search.clone(),
        folded_sessions: view.folded.iter().map(SessionKey::to_string).collect(),
        expanded_trades: view
            .expanded
            .iter()
            .filter_map(|position| {
                Some(JournalOpenedTrade {
                    session: position.session.as_ref()?.to_string(),
                    opened_unix_ms: position.opened_ms,
                    long: position.long,
                })
            })
            .collect(),
    }
}

fn wire_count(count: usize) -> WireU64 {
    WireU64::new(u64::try_from(count).unwrap_or(u64::MAX))
}

fn source_word_of(source: SourceFilter) -> JournalSourceFilter {
    match source {
        SourceFilter::Real => JournalSourceFilter::Real,
        SourceFilter::Broker => JournalSourceFilter::Broker,
        SourceFilter::Simulator => JournalSourceFilter::Simulator,
        SourceFilter::Replay => JournalSourceFilter::Replay,
        SourceFilter::All => JournalSourceFilter::Both,
    }
}

pub(crate) fn union_of(sources: Vec<JournalSourceFilter>) -> SourceSelection {
    sources
        .into_iter()
        .fold(SourceSelection::default(), |selection, source| {
            selection.union(source_filter(source))
        })
}

pub(crate) fn source_filter(source: JournalSourceFilter) -> SourceFilter {
    match source {
        JournalSourceFilter::Real => SourceFilter::Real,
        JournalSourceFilter::Broker => SourceFilter::Broker,
        JournalSourceFilter::Simulator => SourceFilter::Simulator,
        JournalSourceFilter::Replay => SourceFilter::Replay,
        JournalSourceFilter::Both => SourceFilter::All,
    }
}

/// `from`..=`to`; either alone keeps that one day.
fn date_range(from: Option<&str>, to: Option<&str>) -> Result<Option<DateRange>, ControlError> {
    let day = |field: &str, text: &str| {
        parse_iso_date(text).ok_or_else(|| {
            let mut error = ControlError::invalid_request(format!(
                "{field} must be YYYY-MM-DD, found `{text}`"
            ));
            error.context.details = Some(json!({ "field": field, "sent": text }));
            error
        })
    };
    Ok(match (from, to) {
        (None, None) => None,
        (Some(from), None) => Some(DateRange::new(day("from", from)?, day("from", from)?)),
        (None, Some(to)) => Some(DateRange::new(day("to", to)?, day("to", to)?)),
        (Some(from), Some(to)) => Some(DateRange::new(day("from", from)?, day("to", to)?)),
    })
}

fn key(text: &str) -> Result<SessionKey, ControlError> {
    SessionKey::parse(text).ok_or_else(|| refusal(SessionEditError::InvalidKey(text.to_owned())))
}

/// An edit's refusal, its stable `details.code` beside the control code.
pub(crate) fn refusal(error: SessionEditError) -> ControlError {
    let code = match &error {
        SessionEditError::NotFound(_) => codes::RESOURCE_GONE,
        SessionEditError::LiveSession(_)
        | SessionEditError::WritesRefused(_)
        | SessionEditError::Io(_) => codes::CAPABILITY_UNAVAILABLE,
        SessionEditError::DayNotInSession(_)
        | SessionEditError::EmptyScope(_)
        | SessionEditError::InvalidKey(_)
        | SessionEditError::TradeNotFound(..)
        | SessionEditError::InvalidTag(_)
        | SessionEditError::Unreadable(..) => codes::INVALID_REQUEST,
    };
    let next_step = match &error {
        SessionEditError::DayNotInSession(_) => {
            "send a civil day shown under this session in the Trades ledger"
        }
        SessionEditError::EmptyScope(_) => {
            "send a day or tag the Trades ledger shows under that origin"
        }
        SessionEditError::LiveSession(_) => {
            "a tab is still journaling to this session; it can be deleted once that tab moves to another feed, replay or symbol"
        }
        SessionEditError::NotFound(_) | SessionEditError::InvalidKey(_) => {
            "call session.journal.set with action list and send a session exactly as listed"
        }
        SessionEditError::TradeNotFound(..) => {
            "send opened_unix_ms, closed_unix_ms and nth of a trade the session holds, as session.paper, the ledger or a listing reports them"
        }
        SessionEditError::InvalidTag(_) => "send tags as single words, with or without a leading #",
        SessionEditError::Unreadable(..) => {
            "the file is not a quantick-trades file; it cannot be edited"
        }
        SessionEditError::WritesRefused(_) => {
            "another instance owns the stores; edit from that instance"
        }
        SessionEditError::Io(_) => "retry; the trades folder refused the write",
    };
    let mut control = known_error(code, error.to_string(), error.retryable());
    control.context.details = Some(json!({ "code": error.code() }));
    control.context.next_steps = vec![next_step.to_owned()];
    control
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "trade.journal.filter",
        title: "Filter the trades ledger by source, dates, #tags or session name",
        reach: "the Trades tab's filter row",
        keys: &[(
            Source::Authored,
            "the Trades tab source pills, date picker and search box",
        )],
        mapping: Mapping::Capabilities(&[JOURNAL_SESSIONS_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.session.delete",
        title: "Delete a saved trading session behind an inline confirm",
        reach: "a session row's menu in the Trades tab, Del over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab session menu and Del over the ledger",
        )],
        mapping: Mapping::Capabilities(&[JOURNAL_DELETE_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.session.fold",
        title: "Fold a trading session shut inside its day, or open it",
        reach: "a session row's caret in the Trades tab",
        keys: &[(Source::Authored, "the Trades tab session row caret")],
        mapping: Mapping::Capabilities(&[JOURNAL_SESSIONS_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.trade.expand",
        title: "Open a trade with several exits to one line per exit, or close it",
        reach: "a grouped trade row's click in the Trades tab",
        keys: &[(Source::Authored, "the Trades tab grouped trade row click")],
        mapping: Mapping::Capabilities(&[JOURNAL_EXPAND_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.sources",
        title: "Toggle which execution origins the Trades ledger lists",
        reach: "the source pills over the Trades tab",
        keys: &[(Source::Authored, "the Trades tab source pills")],
        mapping: Mapping::Capabilities(&[JOURNAL_SOURCES_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.session.rename",
        title: "Name a trading session",
        reach: "a session row's menu in the Trades tab, F2 over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab session menu and F2 over the ledger",
        )],
        mapping: Mapping::Capabilities(&[JOURNAL_SESSIONS_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.trade.pick",
        title: "Pick a trade in the ledger: the chart marks it and centres on it",
        reach: "a trade row's click in the Trades tab",
        keys: &[(Source::Authored, "the Trades tab trade row click")],
        mapping: Mapping::Capabilities(&[JOURNAL_PICK_CAPABILITY_ID]),
    },
    UiBehaviour {
        id: "trade.journal.trade.tag",
        title: "Tag a closed trade",
        reach: "the Trades tab's tag strip for the selected trade, # over the ledger",
        keys: &[(
            Source::Authored,
            "the Trades tab tag strip and # over the ledger",
        )],
        mapping: Mapping::Capabilities(&[JOURNAL_SESSIONS_CAPABILITY_ID]),
    },
];

#[cfg(test)]
#[path = "journal_sessions_tests.rs"]
mod journal_sessions_tests;
