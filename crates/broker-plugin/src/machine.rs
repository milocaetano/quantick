//! The plugin venue's decisions, with no I/O: intents become protocol messages,
//! the plugin's messages become [`VenueEvent`]s and read state.
//!
//! Time comes in through [`PluginCore::tell_time`] and [`PluginCore::on_clock`],
//! the session through [`PluginCore::on_event`], and messages leave through
//! [`PluginCore::take_outbox`]. The same calls give the same answers.
//!
//! `orders` holds the rule for one order, `position` what is known of the net
//! position, `exit` the rule for closing it, `hand` its presses by hand, `protect` its
//! stop and target, `bare` a position with none, `amend` their moves and those of a resting limit, `halt` the kill switch, `readout` what is known of any symbol. This file holds the session,
//! the gates of an entry and the reads.

mod amend;
mod bare;
mod exit;
mod halt;
mod hand;
mod orders;
mod position;
mod protect;
mod readout;

pub use amend::{CHANGE_PENDING, NOT_CONFIRMED};
pub use bare::{
    CLOSE_LAST_SEEN, CLOSE_NO_STOP, CLOSE_PAIR, CLOSE_POSITION_NOT_KNOWN, CLOSE_STOP_NOT_KNOWN,
    CLOSE_UNSETTLED, NO_STOP_NO_LINK, NO_STOP_ORDER, STOP_NOT_KNOWN, STOP_SHORT,
};
pub use exit::{
    CLOSE_COVERED, CLOSE_FLAT, CLOSE_INFERRED_FLAT, CLOSE_NOT_SENT, CLOSE_SETTLING, CLOSE_TURNED,
    CLOSE_UNKNOWN, EXIT_ALREADY, FLATTEN_BLIND, FLATTEN_COVERED, FLATTEN_RUNS, NO_ACCOUNT_TO_CLOSE,
    NOTHING_SENT, REVERSE_CUT, SESSION_ENDING, UNMAPPED_EXIT,
};
pub use halt::{HALT_CUT_OFF, HALT_MAPPED_ONLY, HALT_OWED, HALT_UNREAD, OWED_UNTAKEN};
pub use position::RESULT_UNREAD;
pub use protect::{
    CANCEL_STUCK, NO_LADDER, NO_LEVELS, NO_MOVE, NO_PAIR, NO_STOP, NO_TICK, PAIR_APART, PAIR_ENDS,
    SET_ENDING, SET_WAITS, STOP_AWAY, STOP_BEHIND, STOP_COMING, STOP_LEFT, STOP_OVER, STOP_SIZE,
    STOP_TRIGGERED, STOP_TURNED, STOP_WRONG,
};

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::{Side, Trade};
use quantick_plugin_protocol::{
    self as wire, AccountName, EntryGate, FlattenCancels, HostToPluginMsg, OrderReport,
    PluginExecution, PluginToHostMsg, PositionReport, RefusalReason,
};
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    AccountFacts, Book, LinkState, MarginMode, Order, OrderId, Position, RejectReason, TradeMode,
    VenueEvent, VenueNotice, VenueRequest, VenueText,
};
use rust_decimal::Decimal;

use crate::link::ExecEvent;
use exit::{SentExit, Unsent, Waiting};
use halt::Halt;
use orders::{Tracked, engine_side, tag_of, was_not_sent};
use position::Unbooked;
use protect::Protection;

pub const LINK_DOWN: &str = "the execution plugin cannot reach the broker - nothing was sent";
pub const NO_STATE: &str =
    "the plugin has not reported this symbol's account, orders and position yet - wait a moment";
pub const NO_ACCOUNT: &str = "the plugin has not named its account in a way that can be read - nothing is sent until it does";
pub const NOT_NETTING: &str =
    "only an account with one net position per symbol is traded here - this one is not known to be";
pub const MODE_REFUSED: &str = "this account takes no entry, stop or target from here: a demo one does, a real one only with allow_real_account = true under [broker.plugins.<id>], a contest or unread one never";
pub const UNMAPPED: &str =
    "this chart's symbol is not in the plugin's symbol map - add the contract it trades";
pub const EXPIRED: &str =
    "this chart's entry in the plugin's symbol map has expired - update the contract it trades";
pub const ENTRIES_BLOCKED: &str = "the plugin takes no new entries now";
pub const POSITION_UNKNOWN: &str = "the plugin does not know the open position, so new orders are refused - check it at the broker's own terminal";
pub const PRICE_UNCHECKED: &str = "the chart's price and the contract's price cannot be compared, one is missing or old - entries wait for it";
pub const PRICE_GAP: &str = "the chart's price and the contract's price are too far apart - check the symbol map before trading";
pub const NO_BRACKET: &str = "a resting order cannot carry a stop or target here yet - place it without one, or enter at the market";
pub const NO_STOP_ENTRY: &str = "this venue does not carry a stop entry yet - use a limit order";
pub const NO_CONDITION: &str =
    "the broker cannot hold a cancel-at price or a fill-only-when-flat order - place it without";
pub const CANCEL_NOT_SENT: &str = "the order was NOT cancelled, as nothing was sent: the session with the execution plugin is ending - cancel it again once the link is back, or at the broker's own terminal";
pub const OTHER_ACCOUNT: &str = "the plugin is on another account now - nothing was sent";
pub const NOT_VALID: &str = "this order does not fit the plugin's rules - nothing was sent";
pub const CANCELS_EVERY_ORDER: &str = "this plugin's flatten also cancels orders placed outside this application, so it takes no new entries - exits still go";

/// How long an order or a cancel may go unanswered, and a session silent.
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
    /// The first half of every order id, `<run>-<number>`. **It must never repeat**,
    /// on this machine or another that trades the account. Whoever builds this
    /// config guarantees that; the venue cannot tell. If it does repeat, a plugin
    /// takes the new order for the earlier one: it sends nothing and answers with
    /// that one's state, so an order is lost and an old fill is counted twice.
    pub run: String,
    pub symbols: ExecSymbols,
    /// Read the account as real money whatever the plugin says of it.
    pub treat_as_real: bool,
    /// Let a real account take entries and protective sets, not only a demo.
    pub allow_real_account: bool,
    /// With `price_check`, the widest gap in percent between the chart's price
    /// and the contract's.
    pub max_price_gap_percent: Option<Decimal>,
}

/// Whether [`WAIT_MS`] has passed since `since`.
fn waited(since: i64, now_ms: i64) -> bool {
    is_past(since, WAIT_MS, now_ms)
}

/// Whether `wait` has passed since `since`. A clock set back counts as yes: it would
/// hide how long it was.
fn is_past(since: i64, wait: i64, now_ms: i64) -> bool {
    !(0..wait).contains(&now_ms.saturating_sub(since))
}

/// What one session said. A new one starts with none of it.
#[derive(Debug)]
struct Session {
    number: u64,
    execution: PluginExecution,
    /// The plugin reaches its broker.
    broker_up: bool,
    /// It named the account, so [`PluginCore::account`] is current.
    account_said: bool,
    /// Its newest `exec_account` could not be read, so nothing that names an
    /// account leaves.
    account_refused: bool,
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
    /// The side and quantity left of each stop among them that could still close.
    foreign_stops: Vec<(Side, Decimal)>,
    /// By contract, the side and sentence of the uncovered position last toasted.
    bare_told: BTreeMap<String, (Side, &'static str)>,

    next_order: u64,
    /// Every order this side knows by id, kept after it ends.
    orders: BTreeMap<OrderId, Tracked>,
    /// Of the list of orders in doubt shown: moves with it.
    revision: u64,
    /// Views of `orders` the port lends out: those here that rest, and the
    /// market entries.
    working: Vec<Order>,
    entries: Vec<Order>,
    /// Cancels without an answer, by request number.
    cancels: BTreeMap<u64, (OrderId, i64)>,
    halt: Halt,
    protection: Protection,
    /// Every exit sent, on any symbol and account.
    exits: Vec<SentExit>,
    /// The one pressed since, for the symbol and account shown.
    waiting: Option<Waiting>,
    unsent: Vec<Unsent>,
    /// The contracts where a close filled while another was shown.
    filled_away: BTreeSet<String>,

    /// Why the link lets no entry out, if it does not.
    link_block: Option<&'static str>,
    /// Whether the session was told to end, so that no exit reaches the plugin.
    link_ends: bool,
    last_request: u64,
    /// Snapshots asked for up to this number say nothing any more.
    stale_request: u64,
    asked_ms: Option<i64>,
    /// The foreign orders, or whether the position is stated, changed since the last
    /// complete snapshot.
    recount: bool,
    state_reads: u64,

    book: Book,
    /// The book started from a snapshot of this symbol and account.
    baselined: bool,
    /// Nobody knows the position: the book holds none, `last_known` the old one.
    unknown: bool,
    last_known: Option<Position>,
    /// Filled since the last complete snapshot, and left for the next to settle.
    unbooked: Unbooked,
    /// Filled by somebody else since then, as far as reports said, and at most this much.
    elsewhere: Unbooked,
    /// The net the plugin said last, while it is not the one shown.
    said_net: Option<Decimal>,
    /// The entry price is an estimate, so no result is worked out from it.
    estimated: bool,
    /// The plugin only inferred the position, by its last snapshot with a net or by a
    /// line since.
    inferred: bool,
    /// See [`PluginCore::position_proven`].
    proven: bool,
    /// The link was lost or the position unknown, and no snapshot was taken since.
    lost: bool,
    /// The contracts where the account named has something open, as last known.
    open_on: BTreeMap<String, Decimal>,
    /// By contract, what our orders filled, bought positive, since the broker
    /// stated a net there.
    unnetted: BTreeMap<String, Decimal>,
    /// The orders of ours that were first heard of when they had filled and ended.
    ended_unseen: BTreeSet<String>,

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
            foreign_stops: Vec::new(),
            bare_told: BTreeMap::new(),
            next_order: 1,
            orders: BTreeMap::new(),
            revision: 0,
            working: Vec::new(),
            entries: Vec::new(),
            cancels: BTreeMap::new(),
            halt: Halt::default(),
            protection: Protection::default(),
            exits: Vec::new(),
            waiting: None,
            unsent: Vec::new(),
            filled_away: BTreeSet::new(),
            link_block: None,
            link_ends: false,
            last_request: 0,
            stale_request: 0,
            asked_ms: None,
            recount: false,
            state_reads: 0,
            book: Book::off_tape(),
            baselined: false,
            unknown: false,
            last_known: None,
            unbooked: Unbooked::default(),
            elsewhere: Unbooked::default(),
            said_net: None,
            estimated: false,
            inferred: false,
            proven: false,
            lost: false,
            open_on: BTreeMap::new(),
            unnetted: BTreeMap::new(),
            ended_unseen: BTreeSet::new(),
            mark: None,
            mark_heard_ms: None,
            quote: None,
            outbox: Vec::new(),
            config,
        }
    }

    // --- gates of an entry ------------------------------------------------

    /// Whether a session runs and was heard lately. A silence counts before the tick
    /// that notes it, since an order may be asked for between the two.
    fn answers(&self) -> bool {
        self.session.as_ref().is_some_and(|said| {
            let overdue = (said.heard_ms.zip(self.clock)).is_some_and(|(at, now)| waited(at, now));
            !said.silent && !overdue
        })
    }

    /// Whether the plugin answers and reaches its broker.
    fn reached(&self) -> bool {
        self.answers() && self.session.as_ref().is_some_and(|said| said.broker_up)
    }

    /// `events` of a flatten that was pressed, led by the warning where the
    /// plugin's flatten cancels orders placed by hand too.
    fn warned(&self, events: Vec<VenueEvent>) -> Vec<VenueEvent> {
        let all = |said: &Session| said.execution.flatten_cancels == FlattenCancels::All;
        let warning = (self.session.as_ref().is_some_and(all))
            .then_some(VenueEvent::Notice(VenueNotice::FlattenCancelsByHand));
        warning.into_iter().chain(events).collect()
    }

    /// Why a new entry would be refused now, if it would. No exit asks this.
    #[must_use]
    pub fn entry_block(&self) -> Option<&'static str> {
        let Some(session) = self.session.as_ref().filter(|_| self.reached()) else {
            return Some(LINK_DOWN);
        };
        if self.link_block.is_some() {
            return self.link_block;
        }
        if session.execution.flatten_cancels == FlattenCancels::All {
            return Some(CANCELS_EVERY_ORDER);
        }
        let Some(mapped) = &self.mapped else {
            return Some(UNMAPPED);
        };
        if session.account_refused {
            return Some(NO_ACCOUNT);
        }
        let (true, Some(account), Some(now_ms)) = (session.read, &self.account, self.clock) else {
            return Some(NO_STATE);
        };
        if !account.margin_mode.nets() {
            return Some(NOT_NETTING);
        }
        if let Some(sentence) = self.mode_block(account) {
            return Some(sentence);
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
        if self.held_by_an_order(now_ms) {
            return Some(ORDER_IN_DOUBT);
        }
        if self.flatten_runs() {
            return Some(FLATTEN_RUNS);
        }
        if let Some(sentence) = self.stop_trouble() {
            return Some(sentence);
        }
        self.price_block(now_ms)
    }

    /// Why the account's trade mode takes no entry and no protective set, if it
    /// does not. `treat_as_real` reads any account as real, so the plugin's own
    /// word is asked too: a contest or unread account is never let through.
    pub(super) fn mode_block(&self, account: &AccountFacts) -> Option<&'static str> {
        let named = self.named.as_ref().map(|name| name.trade_mode);
        let said = matches!(named, Some(wire::TradeMode::Demo | wire::TradeMode::Real));
        match account.trade_mode {
            TradeMode::Demo => None,
            TradeMode::Real if self.config.allow_real_account && said => None,
            _ => Some(MODE_REFUSED),
        }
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

    #[must_use]
    pub fn blocked(sentence: &'static str) -> Vec<VenueEvent> {
        vec![VenueEvent::Rejected(RejectReason::Blocked(sentence))]
    }

    // --- the place traded -------------------------------------------------

    /// The chart's timeline is gone; the broker's account is not.
    pub fn reset(&mut self) -> Vec<VenueEvent> {
        self.mark = None;
        vec![VenueEvent::Notice(VenueNotice::ResetLeftOpen {
            working: self.working.len(),
            position: self.book.position().is_some() || self.unknown,
        })]
    }

    /// Follow the chart to another symbol; nothing at the broker is touched.
    pub fn set_symbol(&mut self, chart: &str) -> Vec<VenueEvent> {
        if chart == self.chart {
            return Vec::new();
        }
        let mut events = self.reset();
        if self.leaves_no_stop() {
            events.extend(Self::blocked(STOP_AWAY));
        } else if self.leaves_a_stop_behind() {
            events.extend(Self::blocked(STOP_BEHIND));
        }
        self.drop_waiting(&mut events);
        self.note_flat();
        self.chart = chart.to_owned();
        self.mapped = self.config.symbols.get(chart).cloned();
        self.leave_place(&mut events);
        if let Some(mapped) = &self.mapped {
            self.filled_away.remove(&mapped.symbol);
        }
        self.watch();
        self.refresh_views();
        events
    }

    /// Nothing read so far is about the symbol and account traded from here on.
    /// Orders and doubts stay: each knows its own place.
    fn leave_place(&mut self, events: &mut Vec<VenueEvent>) {
        self.forget_position(events);
        self.foreign = 0;
        self.foreign_stops.clear();
        self.quote = None;
        self.protection.trouble = None;
        self.drop_reads();
        // Another list of doubts is shown now.
        self.revision = self.revision.saturating_add(1);
    }

    /// What is shown is the last known state from here on, and an answer still on
    /// its way is of the time before.
    fn drop_reads(&mut self) {
        if let Some(session) = &mut self.session {
            session.read = false;
        }
        self.lose_proof();
        self.stale_request = self.last_request;
        self.halt.unread(self.last_request);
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

    /// The highest number an earlier run may have used.
    pub fn start_after(&mut self, last: u64) {
        self.last_request = self.last_request.max(last);
    }

    /// Whether the link lets entries out, asked before every act.
    pub fn hold_entries(&mut self, block: Option<&'static str>) {
        self.link_block = block;
    }

    /// A request number above every earlier one and above the time.
    fn take_request(&mut self, now_ms: i64) -> u64 {
        let time = u64::try_from(now_ms).unwrap_or(0);
        self.last_request = self.last_request.max(time).saturating_add(1);
        self.last_request
    }

    /// Ask for a snapshot: a read, repeated freely. Without a clock there is no
    /// number for it, and nothing is asked.
    pub fn ask(&mut self) {
        let (Some(symbol), Some(now_ms)) = (self.symbol().map(str::to_owned), self.clock) else {
            return;
        };
        self.asked_ms = Some(now_ms);
        let request = self.take_request(now_ms);
        self.push(HostToPluginMsg::ExecSnapshotRequest { request, symbol });
    }

    /// Ask at once while something is unsettled, and then every
    /// [`SNAPSHOT_EVERY_MS`], however fast the plugin gives reasons to.
    fn ask_if_unsettled(&mut self) {
        let unread = self.session.as_ref().is_some_and(|said| !said.read);
        let just_asked = (self.asked_ms.zip(self.clock))
            .is_some_and(|(at, now)| (0..SNAPSHOT_EVERY_MS).contains(&now.saturating_sub(at)));
        let doubt = self.doubts_here().next().is_some();
        let lacks = self.recount || self.wants_position() || self.wants_a_price();
        let unsettled = unread || doubt || self.unknown || lacks;
        if self.reached() && unsettled && !just_asked {
            self.ask();
        }
        self.ask_elsewhere();
    }

    // --- time -------------------------------------------------------------

    /// The time alone, before waiting messages are read. Judges nothing.
    pub fn tell_time(&mut self, now_ms: i64) {
        self.clock = Some(now_ms);
    }

    /// The time, once a frame, after waiting messages were read: a session silent
    /// for too long is lost, what waited too long is in doubt, an unsettled state
    /// asked for again. Nothing leaves that creates an order, but the exit that
    /// waited for its turn.
    pub fn on_clock(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        self.clock = Some(now_ms);
        let mut events = Vec::new();
        if let Some(session) = &mut self.session {
            let since = *session.heard_ms.get_or_insert(now_ms);
            if !session.silent && waited(since, now_ms) {
                session.silent = true;
                self.lose_session(&mut events);
            }
        }
        self.doubt_unanswered(Some(now_ms), &mut events);
        self.drop_cancels(Some(now_ms), &mut events);
        self.doubt_changes(Some(now_ms), &mut events);
        self.run_exits(&mut events);
        self.run_protection(&mut events);
        self.ask_if_unsettled();
        self.note_link(&mut events);
        self.refresh_views();
        events
    }

    // --- the session ------------------------------------------------------

    /// Fold one thing the session observed into the venue.
    pub fn on_event(&mut self, event: ExecEvent) -> Vec<VenueEvent> {
        let mut events = Vec::new();
        match event {
            ExecEvent::Connected { session, execution } => {
                // One without a goodbye before it still ends the one it replaces.
                self.lose_session(&mut events);
                self.session = Some(Session {
                    number: session,
                    execution,
                    broker_up: false,
                    account_said: false,
                    account_refused: false,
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
                self.say_owed(&mut events);
                self.lose_session(&mut events);
                self.session = None;
                self.note_unanswered_closes();
            }
            ExecEvent::Message(message) => {
                if !self.hear() {
                    // From a session that ended.
                } else if breaks_a_rule(&message) {
                    if !self.answers_elsewhere(&message) {
                        self.refuse_position();
                    }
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
        self.press_owed(&mut events);
        self.run_exits(&mut events);
        self.run_protection(&mut events);
        self.ask_if_unsettled();
        self.note_link(&mut events);
        self.refresh_views();
        events
    }

    /// A line nobody could read said something that is not known now. It may have
    /// been another login, a lost broker or `entries: "blocked"`: nothing asks for
    /// those again, so entries wait until it says them, in this session or a new.
    /// A price alone says nothing of a position.
    fn refuse_line(&mut self, kind: Option<&str>, events: &mut Vec<VenueEvent>) {
        if kind == Some("quote_reference") {
            return;
        }
        self.refuse_position();
        if let Some(session) = &mut self.session {
            session.account_refused |= kind == Some("exec_account");
            if matches!(kind, None | Some("exec_account")) {
                if std::mem::take(&mut session.account_said) || kind.is_some() {
                    events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NO_ACCOUNT)));
                }
                session.read = false;
            }
            if matches!(kind, None | Some("exec_link")) {
                session.broker_up = false;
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

    /// The session ended or fell silent: what it did not answer may never be.
    fn lose_session(&mut self, events: &mut Vec<VenueEvent>) {
        self.drop_reads();
        self.drop_waiting(events);
        self.doubt_unanswered(None, events);
        self.drop_cancels(None, events);
        self.doubt_changes(None, events);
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
        let refused_for_account =
            matches!(&message, PluginToHostMsg::OrderReport(row) if was_not_sent(row));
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
                session.account_refused = false;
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
            PluginToHostMsg::QuoteReference {
                symbol,
                last,
                tick_size,
                ..
            } => {
                if let Some(tick) = tick_size.filter(|tick| *tick > Decimal::ZERO) {
                    self.protection.ticks.insert(symbol.clone(), tick);
                }
                if Some(symbol.as_str()) == self.symbol()
                    && let (Some(last), Some(now_ms)) = (last, self.clock)
                {
                    self.quote = Some((last, now_ms));
                }
            }
            PluginToHostMsg::RequestResult {
                request,
                ok,
                reason,
                text,
            } => {
                let said = (!ok).then_some((reason, text.as_deref()));
                if self.on_change_result(request, said, events) {
                    return;
                }
                let refused = (!ok).then(|| refusal(reason, text.as_deref(), VenueRequest::Cancel));
                self.on_result(request, refused, events);
            }
            // The numbers of this run, so the answer is to a flatten it sent.
            PluginToHostMsg::FlattenResult {
                request,
                sent,
                orders,
                reason,
                text,
            } => self.on_flatten_result(request, sent, &orders, (reason, text.as_deref()), events),
            // Until the account is named, nobody knows whose the rest is. The
            // snapshot read after that has it all.
            _ if !session.account_said && !refused_for_account => {}
            PluginToHostMsg::OrderReport(row) => {
                self.note_order(&row);
                match tag_of(&row) {
                    Some(tag) => {
                        let first = !self.knows(tag) && !row.filled.is_zero();
                        if first && Some(row.symbol.as_str()) == self.symbol() {
                            // The position shown may lack what it filled.
                            self.disagree();
                        }
                        self.on_order(tag, &row, events);
                    }
                    // Foreign: the next snapshot counts it.
                    None if Some(row.symbol.as_str()) == self.symbol() => {
                        self.recount = true;
                        if !row.filled.is_zero() {
                            // It moved the position, or did so before: only a snapshot
                            // tells, and no fill of ours explains what that shows.
                            self.disagree();
                            self.proven = false;
                            self.elsewhere.add(engine_side(row.side), row.filled);
                        }
                    }
                    None => {}
                }
            }
            PluginToHostMsg::PositionReport(said) => self.on_position(&said),
            PluginToHostMsg::ExecSnapshot {
                request,
                symbol,
                orders,
                position,
                complete,
            } => {
                if request > self.last_request {
                    // Nobody asked for it.
                } else if Some(symbol.as_str()) != self.symbol() {
                    self.on_snapshot_elsewhere(request, &orders, &position, complete, events);
                } else if request > self.stale_request {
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
        if changed {
            // Nobody answers for the other account's orders any more, but to say
            // that one was not sent.
            self.doubt_unanswered(None, events);
            self.drop_waiting(events);
        }
        self.account = Some(facts);
        self.named = Some(name);
        let first = (self.session.as_mut())
            .is_some_and(|session| !std::mem::replace(&mut session.account_said, true));
        if changed {
            events.push(VenueEvent::Notice(VenueNotice::AccountChanged));
            self.leave_place(events);
            self.open_on.clear();
            self.unnetted.clear();
            self.protection.wants.clear();
            self.ended_unseen.clear();
            self.halt.checked.clear();
            self.filled_away.clear();
        }
        if !nets && (changed || first) {
            events.push(VenueEvent::Notice(VenueNotice::AccountRefused(NOT_NETTING)));
        }
    }

    /// The orders and the position of one moment. Only a complete one says what
    /// the position is, and what it leaves out.
    fn on_snapshot(
        &mut self,
        request: u64,
        rows: &[OrderReport],
        position: &PositionReport,
        complete: bool,
        events: &mut Vec<VenueEvent>,
    ) {
        self.on_rows(complete.then_some(request), rows, position, events);
        if !complete {
            self.on_position(position);
            self.sweep(&position.symbol, position.net, false, events);
            return;
        }
        // An answer may not say it twice, nor may an older one follow.
        self.stale_request = request;
        self.recount = false;
        let foreign = |row: &&OrderReport| tag_of(row).is_none() && !row.status.is_final();
        self.foreign = rows.iter().filter(foreign).count();
        let stop = |row: &&OrderReport| {
            row.kind == wire::OrderKind::Stop
                && row.status != wire::OrderStatus::Unknown
                && row.triggered != Some(true)
        };
        let stops = rows.iter().filter(foreign).filter(stop);
        let left = |row: &OrderReport| {
            let left = row.quantity.saturating_sub(row.filled);
            (engine_side(row.side), left)
        };
        self.foreign_stops = stops.map(left).collect();
        self.doubt_absent(request, rows, events);
        self.refresh_views();
        let settled = self.take_net(position, events);
        self.note_over();
        let stated = settled && !position.inferred;
        if stated && let Some(net) = position.net {
            self.finish_exits(&position.symbol, request, net, events);
        }
        let stated = stated && position.net.is_some();
        if stated {
            self.halt.checked.remove(&position.symbol);
        }
        self.sweep(&position.symbol, position.net, stated, events);
        if let Some(session) = &mut self.session {
            session.read = settled;
        }
        self.note_flat();
    }

    fn on_rows(
        &mut self,
        listed: Option<u64>,
        rows: &[OrderReport],
        position: &PositionReport,
        events: &mut Vec<VenueEvent>,
    ) {
        for row in rows {
            self.note_order(row);
            if let Some(tag) = tag_of(row) {
                self.move_adopted(tag, row);
                self.on_order(tag, row, events);
                if let Some(request) = listed {
                    self.keep_a_stop_listed(request, tag, row);
                }
            }
        }
        // Last, as this net counts what the rows filled.
        self.note_net(position);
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

    /// Whether what was stated and filled shows how the position came about. An
    /// open one is proven once the broker stated it, one that came with nothing to
    /// explain it once it is stated again. None open is proven only by the fills
    /// that closed a proven one: a broker may say so wrongly while one is open.
    /// Nothing that may protect a position is taken away without this.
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
    pub fn working_orders(&self) -> &[Order] {
        &self.working
    }

    #[must_use]
    pub fn entries_in_flight(&self) -> &[Order] {
        &self.entries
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
        PluginToHostMsg::FlattenResult { orders, .. } => {
            orders.iter().any(|row| row.validate().is_err())
        }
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

/// A refusal in the plugin's own words.
fn refusal(reason: Option<RefusalReason>, text: Option<&str>, request: VenueRequest) -> VenueEvent {
    VenueEvent::Rejected(RejectReason::Venue {
        code: None,
        message: VenueText::new(said_why(reason, text)),
        request: Some(request),
    })
}

fn said_why(reason: Option<RefusalReason>, text: Option<&str>) -> &str {
    let said = text.map(str::trim).filter(|said| !said.is_empty());
    let named = (reason == Some(RefusalReason::AccountMismatch)).then_some(OTHER_ACCOUNT);
    said.or(named).unwrap_or("no reason given")
}
