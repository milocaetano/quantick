//! The plugin venue's decisions, with no I/O: the plugin's messages become
//! [`VenueEvent`]s and read state.
//!
//! Time comes in through [`PluginCore::tell_time`] and [`PluginCore::on_clock`],
//! the session through [`PluginCore::on_event`], and messages leave through
//! [`PluginCore::take_outbox`]. The same calls give the same answers.
//!
//! `position` holds what is known of the net position, `readout` what is known of
//! any symbol. This file holds the session, the gates of an entry and the reads.

mod position;
mod readout;

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::Trade;
use quantick_plugin_protocol::{
    self as wire, AccountName, EntryGate, HostToPluginMsg, OrderReport, PluginToHostMsg,
    PositionReport,
};
use quantick_trading::{
    AccountFacts, Book, LinkState, MarginMode, Position, TradeMode, VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;

use crate::link::ExecEvent;

pub const LINK_DOWN: &str = "the execution plugin cannot reach the broker - nothing was sent";
pub const NO_STATE: &str =
    "the plugin has not reported this symbol's account, orders and position yet - wait a moment";
pub const NO_ACCOUNT: &str = "the plugin has not named its account in a way that can be read - nothing is sent until it does";
pub const NOT_NETTING: &str =
    "only an account with one net position per symbol is traded here - this one is not known to be";
pub const NOT_DEMO: &str =
    "this version sends orders to demo accounts only - this account counts as real money";
pub const UNMAPPED: &str =
    "this chart's symbol is not in the plugin's symbol map - add the contract it trades";
pub const EXPIRED: &str =
    "this chart's entry in the plugin's symbol map has expired - update the contract it trades";
pub const ENTRIES_BLOCKED: &str = "the plugin takes no new entries now";
pub const POSITION_UNKNOWN: &str = "the plugin does not know the open position, so new orders are refused - check it at the broker's own terminal";
pub const PRICE_UNCHECKED: &str =
    "no recent price of the contract to check the chart against - entries wait for one";
pub const PRICE_GAP: &str = "the chart's price and the contract's price are too far apart - check the symbol map before trading";

/// How long a session may be silent.
pub const WAIT_MS: i64 = 6_000;
/// How often a snapshot is asked for again while something is unsettled.
pub const SNAPSHOT_EVERY_MS: i64 = 1_000;
/// How old the contract's last price may be when an entry is checked against it.
/// The check is there to catch a wrong symbol map, not to time an entry: a quiet
/// contract may well print nothing for most of a minute.
pub const QUOTE_RECENT_MS: i64 = 60_000;

/// What a chart symbol trades as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MappedSymbol {
    /// The contract, exactly as the broker names it.
    pub symbol: String,
    /// From this moment on new entries are refused.
    pub until_ms: Option<i64>,
}

/// Chart symbol to contract.
pub type ExecSymbols = BTreeMap<String, MappedSymbol>;

/// What the venue is told once, at construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginVenueConfig {
    pub symbols: ExecSymbols,
    /// Read the account as real money whatever the plugin says of it.
    pub treat_as_real: bool,
    /// With `price_check`, the widest gap in percent between the chart's price
    /// and the contract's.
    pub max_price_gap_percent: Option<Decimal>,
}

/// Whether [`WAIT_MS`] has passed since `since`. A clock set back counts as yes:
/// it would hide how long it was.
fn waited(since: i64, now_ms: i64) -> bool {
    !(0..WAIT_MS).contains(&now_ms.saturating_sub(since))
}

/// What one session said. A new one starts with none of it.
#[derive(Debug)]
struct Session {
    number: u64,
    /// The plugin reaches its broker.
    broker_up: bool,
    /// It named the account, so [`PluginCore::account`] is current.
    account_said: bool,
    entries_allowed: bool,
    /// A complete snapshot of the symbol, on this account, arrived, and nothing
    /// said since disagrees with what is shown.
    read: bool,
    /// When something last arrived, once there is a clock.
    heard_ms: Option<i64>,
    /// Nothing arrived for [`WAIT_MS`].
    silent: bool,
}

/// The plugin venue's state machine. See the module doc.
#[derive(Debug)]
pub struct PluginCore {
    config: PluginVenueConfig,
    chart: String,
    mapped: Option<MappedSymbol>,
    session: Option<Session>,
    link: LinkState,
    clock: Option<i64>,
    /// The last one named, by this session or an earlier one.
    account: Option<AccountFacts>,
    /// Its name as the plugin gave it: another one is another account.
    named: Option<AccountName>,
    /// Working orders on the symbol that nobody sent from here.
    foreign: usize,
    /// Working orders a core sent, by this run or an earlier one.
    own: usize,

    last_request: u64,
    /// Snapshots asked for up to this number say nothing any more.
    stale_request: u64,
    asked_ms: Option<i64>,
    /// The foreign orders changed since they were counted.
    recount: bool,
    state_reads: u64,

    book: Book,
    /// The book started from a snapshot of this symbol and account.
    baselined: bool,
    /// Nobody knows the position: the book holds none, `last_known` the old one.
    unknown: bool,
    last_known: Option<Position>,
    /// The entry price is an estimate, so no result is worked out from it.
    estimated: bool,
    /// The plugin only inferred the position, by its last snapshot with a net or by a
    /// line since.
    inferred: bool,
    /// See [`PluginCore::position_proven`].
    proven: bool,
    /// The contracts where the account named has something open, as last known.
    open_on: BTreeSet<String>,

    /// The chart's last print.
    mark: Option<Trade>,
    /// When it was heard, once there is a clock.
    mark_heard_ms: Option<i64>,
    /// The contract's last price, and when it was heard.
    quote: Option<(Decimal, i64)>,
    /// Each message with the session it is for.
    outbox: Vec<(u64, HostToPluginMsg)>,
}

impl PluginCore {
    #[must_use]
    pub fn new(config: PluginVenueConfig, chart: &str) -> Self {
        Self {
            chart: chart.to_owned(),
            mapped: config.symbols.get(chart).cloned(),
            session: None,
            link: LinkState::NeverConnected,
            clock: None,
            account: None,
            named: None,
            foreign: 0,
            own: 0,
            last_request: 0,
            stale_request: 0,
            asked_ms: None,
            recount: false,
            state_reads: 0,
            book: Book::off_tape(),
            baselined: false,
            unknown: false,
            last_known: None,
            estimated: false,
            inferred: false,
            proven: false,
            open_on: BTreeSet::new(),
            mark: None,
            mark_heard_ms: None,
            quote: None,
            outbox: Vec::new(),
            config,
        }
    }

    // --- gates of an entry ------------------------------------------------

    /// Whether the plugin answers and reaches its broker. A silence counts before
    /// the tick that notes it, since an order may be asked for between the two.
    fn reached(&self) -> bool {
        self.session.as_ref().is_some_and(|said| {
            let overdue = (said.heard_ms.zip(self.clock)).is_some_and(|(at, now)| waited(at, now));
            said.broker_up && !said.silent && !overdue
        })
    }

    /// Why a new entry would be refused now, if it would. No exit asks this.
    #[must_use]
    pub fn entry_block(&self) -> Option<&'static str> {
        let Some(session) = self.session.as_ref().filter(|_| self.reached()) else {
            return Some(LINK_DOWN);
        };
        let Some(mapped) = &self.mapped else {
            return Some(UNMAPPED);
        };
        let (true, Some(account), Some(now_ms)) = (session.read, &self.account, self.clock) else {
            return Some(NO_STATE);
        };
        if !account.margin_mode.nets() {
            return Some(NOT_NETTING);
        }
        if account.trade_mode != TradeMode::Demo {
            return Some(NOT_DEMO);
        }
        if mapped.until_ms.is_some_and(|until| now_ms >= until) {
            return Some(EXPIRED);
        }
        if !session.entries_allowed {
            return Some(ENTRIES_BLOCKED);
        }
        if self.unknown {
            return Some(POSITION_UNKNOWN);
        }
        self.price_block(now_ms)
    }

    /// The contract's last price, while it says something about now.
    fn recent_quote(&self, now_ms: i64) -> Option<Decimal> {
        let (last, heard) = self.quote?;
        is_recent(heard, now_ms).then_some(last)
    }

    /// A wrong symbol map shows as two prices that have nothing in common.
    fn price_block(&self, now_ms: i64) -> Option<&'static str> {
        let percent = self.config.max_price_gap_percent?;
        let (Some(last), Some(mark)) = (self.recent_quote(now_ms), self.mark_price()) else {
            return Some(PRICE_UNCHECKED);
        };
        let gap = last.saturating_sub(mark).abs();
        let allowed = percent.saturating_mul(last);
        (gap.saturating_mul(Decimal::ONE_HUNDRED) > allowed).then_some(PRICE_GAP)
    }

    // --- the place traded -------------------------------------------------

    /// Follow the chart to another symbol; nothing at the broker is touched.
    pub fn set_symbol(&mut self, chart: &str) {
        if chart == self.chart {
            return;
        }
        self.chart = chart.to_owned();
        self.mapped = self.config.symbols.get(chart).cloned();
        self.mark = None;
        self.leave_place();
        self.watch();
    }

    /// Nothing read so far is about the symbol and account traded from here on.
    fn leave_place(&mut self) {
        self.forget_position();
        self.foreign = 0;
        self.quote = None;
        self.drop_reads();
    }

    /// What is shown is the last known state from here on, and an answer still on
    /// its way is of the time before.
    fn drop_reads(&mut self) {
        if let Some(session) = &mut self.session {
            session.read = false;
        }
        self.stale_request = self.last_request;
    }

    // --- messages out -----------------------------------------------------

    /// Queue `message` for the session of this moment, and for no other.
    fn push(&mut self, message: HostToPluginMsg) {
        if let Some(session) = &self.session {
            self.outbox.push((session.number, message));
        }
    }

    /// Messages waiting for the link, oldest first, each with its session.
    pub fn take_outbox(&mut self) -> Vec<(u64, HostToPluginMsg)> {
        std::mem::take(&mut self.outbox)
    }

    fn watch(&mut self) {
        if let Some(symbol) = self.symbol().map(str::to_owned) {
            self.push(HostToPluginMsg::ExecWatch { symbol });
        }
    }

    /// Ask for a snapshot: a read, repeated freely. Its number is above every
    /// earlier one and above the time, so without a clock nothing is asked.
    pub fn ask(&mut self) {
        let (Some(symbol), Some(now_ms)) = (self.symbol().map(str::to_owned), self.clock) else {
            return;
        };
        self.asked_ms = Some(now_ms);
        let time = u64::try_from(now_ms).unwrap_or(0);
        self.last_request = self.last_request.max(time).saturating_add(1);
        let request = self.last_request;
        self.push(HostToPluginMsg::ExecSnapshotRequest { request, symbol });
    }

    /// Ask at once while something is unsettled, and then every
    /// [`SNAPSHOT_EVERY_MS`], however fast the plugin gives reasons to.
    fn ask_if_unsettled(&mut self) {
        let unread = self.session.as_ref().is_some_and(|said| !said.read);
        let just_asked = (self.asked_ms.zip(self.clock))
            .is_some_and(|(at, now)| (0..SNAPSHOT_EVERY_MS).contains(&now.saturating_sub(at)));
        if self.reached() && (unread || self.unknown || self.recount) && !just_asked {
            self.ask();
        }
    }

    // --- time -------------------------------------------------------------

    /// The time alone, before waiting messages are read. Judges nothing.
    pub fn tell_time(&mut self, now_ms: i64) {
        self.clock = Some(now_ms);
    }

    /// The time, once a frame, after waiting messages were read: a session silent
    /// for too long is lost, an unsettled state asked for again.
    pub fn on_clock(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        self.clock = Some(now_ms);
        let mut events = Vec::new();
        if let Some(session) = &mut self.session {
            let since = *session.heard_ms.get_or_insert(now_ms);
            if !session.silent && waited(since, now_ms) {
                session.silent = true;
                self.drop_reads();
            }
        }
        self.ask_if_unsettled();
        self.note_link(&mut events);
        events
    }

    // --- the session ------------------------------------------------------

    /// Fold one thing the session observed into the venue.
    pub fn on_event(&mut self, event: ExecEvent) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        match event {
            ExecEvent::Connected { session, .. } => {
                // One without a goodbye before it still ends the one it replaces.
                self.drop_reads();
                self.session = Some(Session {
                    number: session,
                    broker_up: false,
                    account_said: false,
                    entries_allowed: false,
                    read: false,
                    heard_ms: self.clock,
                    silent: false,
                });
                // Nothing was asked of this one yet.
                self.asked_ms = None;
                self.watch();
            }
            ExecEvent::Disconnected => {
                self.drop_reads();
                self.session = None;
            }
            ExecEvent::Message(message) => {
                if !self.hear() {
                    // From a session that ended.
                } else if breaks_a_rule(&message) {
                    self.refuse_position();
                } else {
                    self.on_message(*message, &mut events);
                }
            }
            ExecEvent::Refused { kind } => {
                if self.hear() {
                    self.refuse_line(kind.as_deref(), &mut events);
                }
            }
        }
        self.ask_if_unsettled();
        self.note_link(&mut events);
        events
    }

    /// A line nobody could read said something that is not known now. It may have
    /// been another login or `entries: "blocked"`: nothing asks the plugin for
    /// those again, so entries wait until it says them, in this session or a new.
    /// A price alone says nothing of a position.
    fn refuse_line(&mut self, kind: Option<&str>, events: &mut Vec<VenueEvent>) {
        if kind == Some("quote_reference") {
            return;
        }
        self.refuse_position();
        if let Some(session) = &mut self.session {
            if matches!(kind, None | Some("exec_account")) {
                if std::mem::take(&mut session.account_said) || kind.is_some() {
                    events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NO_ACCOUNT)));
                }
                session.read = false;
            }
            if matches!(kind, None | Some("exec_status")) {
                session.entries_allowed = false;
            }
        }
    }

    /// Whether a session is there to hear, and now it was heard.
    fn hear(&mut self) -> bool {
        let Some(session) = &mut self.session else {
            return false;
        };
        session.heard_ms = self.clock;
        session.silent = false;
        true
    }

    /// Say when the link comes and goes. Up needs the account and, where the
    /// chart has a contract, its state.
    fn note_link(&mut self, events: &mut Vec<VenueEvent>) {
        let ready = (self.session.as_ref())
            .is_some_and(|said| said.account_said && (said.read || self.mapped.is_none()));
        match (self.link, self.reached()) {
            (LinkState::Up, false) => {
                self.link = LinkState::Lost;
                events.push(VenueEvent::Notice(VenueNotice::LinkLost));
            }
            (LinkState::NeverConnected | LinkState::Lost, true) if ready => {
                if self.link == LinkState::Lost {
                    events.push(VenueEvent::Notice(VenueNotice::LinkRestored));
                }
                self.link = LinkState::Up;
            }
            _ => {}
        }
    }

    // --- messages in ------------------------------------------------------

    fn on_message(&mut self, message: PluginToHostMsg, events: &mut Vec<VenueEvent>) {
        let Some(session) = &mut self.session else {
            return;
        };
        match message {
            PluginToHostMsg::ExecLink { up, .. } => {
                session.broker_up = up;
                if !up {
                    self.drop_reads();
                }
            }
            PluginToHostMsg::ExecStatus { entries, .. } => {
                session.entries_allowed = entries == EntryGate::Allowed;
            }
            PluginToHostMsg::ExecAccount {
                login,
                server,
                company,
                trade_mode,
                margin_mode,
                balance,
                currency,
            } => {
                let name = AccountName {
                    login,
                    server: server.clone(),
                    trade_mode,
                };
                if name.validate().is_err() {
                    self.refuse_line(Some("exec_account"), events);
                    return;
                }
                let facts = AccountFacts {
                    login,
                    server,
                    company,
                    trade_mode: self.trade_mode(trade_mode),
                    margin_mode: margin(margin_mode),
                    balance,
                    currency,
                };
                self.on_account(name, facts, events);
            }
            PluginToHostMsg::QuoteReference { symbol, last, .. } => {
                if Some(symbol.as_str()) == self.symbol()
                    && let (Some(last), Some(now_ms)) = (last, self.clock)
                {
                    self.quote = Some((last, now_ms));
                }
            }
            // Until the account is named, nobody knows whose the rest is. The
            // snapshot read after that has it all.
            _ if !session.account_said => {}
            // Nothing sent from here exists yet: the next snapshot counts them.
            PluginToHostMsg::OrderReport(row) => {
                if Some(row.symbol.as_str()) == self.symbol() {
                    self.recount = true;
                    if !row.filled.is_zero() {
                        // It moved the position, or did so before: only a snapshot tells.
                        self.disagree();
                    }
                }
                self.note_order(&row);
            }
            PluginToHostMsg::PositionReport(said) => self.on_position(&said),
            PluginToHostMsg::ExecSnapshot {
                request,
                symbol,
                orders,
                position,
                complete,
            } => {
                let asked = request > self.stale_request && request <= self.last_request;
                if asked && Some(symbol.as_str()) == self.symbol() {
                    self.on_snapshot(request, &orders, &position, complete, events);
                }
            }
            _ => {}
        }
    }

    fn trade_mode(&self, said: wire::TradeMode) -> TradeMode {
        match said {
            _ if self.config.treat_as_real => TradeMode::Real,
            wire::TradeMode::Demo => TradeMode::Demo,
            wire::TradeMode::Contest => TradeMode::Contest,
            wire::TradeMode::Real => TradeMode::Real,
            wire::TradeMode::Unknown => TradeMode::Unknown,
        }
    }

    fn on_account(&mut self, name: AccountName, facts: AccountFacts, events: &mut Vec<VenueEvent>) {
        let changed = self.named.as_ref().is_some_and(|known| *known != name);
        let nets = facts.margin_mode.nets();
        self.account = Some(facts);
        self.named = Some(name);
        let first = (self.session.as_mut())
            .is_some_and(|session| !std::mem::replace(&mut session.account_said, true));
        if changed {
            events.push(VenueEvent::Notice(VenueNotice::AccountChanged));
            self.leave_place();
            self.open_on.clear();
        }
        if !nets && (changed || first) {
            events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NOT_NETTING)));
        }
    }

    /// The orders and the position of one moment. Only a complete one says what
    /// the position is.
    fn on_snapshot(
        &mut self,
        request: u64,
        rows: &[OrderReport],
        position: &PositionReport,
        complete: bool,
        events: &mut Vec<VenueEvent>,
    ) {
        rows.iter().for_each(|row| self.note_order(row));
        if !complete {
            self.on_position(position);
            return;
        }
        self.note_net(position);
        // An answer may not say it twice, nor may an older one follow.
        self.stale_request = request;
        self.recount = false;
        let live = |own| move |row: &&OrderReport| row.own == own && !row.status.is_final();
        self.foreign = rows.iter().filter(live(false)).count();
        self.own = rows.iter().filter(live(true)).count();
        let settled = self.take_net(position, events);
        if let Some(session) = &mut self.session {
            session.read = settled;
        }
        self.note_flat();
    }

    // --- the market -------------------------------------------------------

    pub fn seed(&mut self, trade: &Trade) {
        self.mark = Some(trade.clone());
        self.mark_heard_ms = self.clock;
        self.observe(trade.price);
    }

    // --- reads ------------------------------------------------------------

    /// The contract the chart trades as.
    #[must_use]
    pub fn symbol(&self) -> Option<&str> {
        self.mapped.as_ref().map(|mapped| mapped.symbol.as_str())
    }

    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.mark.as_ref().map(|mark| mark.price)
    }

    #[must_use]
    pub fn mark_timestamp_ms(&self) -> Option<i64> {
        self.mark.as_ref().map(|mark| mark.timestamp_ms)
    }

    #[must_use]
    pub fn book(&self) -> &Book {
        &self.book
    }

    /// Whether nobody knows the position: [`Self::book`] holds none then, which
    /// does not mean flat.
    #[must_use]
    pub fn position_unknown(&self) -> bool {
        self.unknown
    }

    /// Whether what was stated shows how the position came about. An open one is
    /// proven once the broker stated it, one that came with nothing to explain it
    /// once it is stated again. None open is never proven here: a broker may say
    /// so wrongly while one is open, and only the fills that closed it would show
    /// it. Nothing that may protect a position is taken away without this.
    #[must_use]
    pub fn position_proven(&self) -> bool {
        self.proven && self.is_read() && !self.unknown
    }

    /// Whether the plugin worked the position out, and the broker did not state it.
    #[must_use]
    pub fn position_inferred(&self) -> bool {
        self.inferred
    }

    /// The position before it became unknown, to be shown as "last known" and
    /// never calculated with.
    #[must_use]
    pub fn last_known_position(&self) -> Option<&Position> {
        self.last_known.as_ref()
    }

    #[must_use]
    pub fn foreign_orders(&self) -> usize {
        self.foreign
    }

    #[must_use]
    pub fn account(&self) -> Option<&AccountFacts> {
        self.account.as_ref()
    }

    #[must_use]
    pub fn link_state(&self) -> LinkState {
        self.link
    }

    /// Whether what is shown was read from the account named, in this session.
    #[must_use]
    pub fn is_read(&self) -> bool {
        self.session.as_ref().is_some_and(|said| said.read)
    }

    /// Complete snapshots that said the position.
    #[must_use]
    pub fn state_reads(&self) -> u64 {
        self.state_reads
    }
}

fn is_recent(heard_ms: i64, now_ms: i64) -> bool {
    (0..=QUOTE_RECENT_MS).contains(&now_ms.saturating_sub(heard_ms))
}

/// Whether a message that may be about the position breaks a rule of the protocol
/// that reading its line does not check. It is dropped then, like a refused line.
fn breaks_a_rule(message: &PluginToHostMsg) -> bool {
    match message {
        PluginToHostMsg::OrderReport(row) => row.validate().is_err(),
        PluginToHostMsg::PositionReport(said) => {
            said.symbol.is_empty() || said.symbol.trim() != said.symbol
        }
        PluginToHostMsg::ExecSnapshot {
            symbol,
            orders,
            position,
            ..
        } => {
            let wrong = |row: &OrderReport| row.validate().is_err() || row.symbol != *symbol;
            position.symbol != *symbol || orders.iter().any(wrong)
        }
        _ => false,
    }
}

fn margin(said: wire::MarginMode) -> MarginMode {
    match said {
        wire::MarginMode::Netting => MarginMode::Netting,
        wire::MarginMode::Exchange => MarginMode::Exchange,
        wire::MarginMode::Hedging => MarginMode::Hedging,
        wire::MarginMode::Unknown => MarginMode::Unknown,
    }
}
