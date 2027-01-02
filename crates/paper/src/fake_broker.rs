//! A broker double: a simulator wearing a broker account's reads, steered
//! by a script the test keeps. For tests here and, through the
//! `test-support` feature, for the crates that route a paper account to a
//! broker (`quantick-session`'s entry pause).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use quantick_engine::Trade;
use quantick_sim::Simulator;
pub use quantick_trading::TradeMode;
use quantick_trading::broker::{Fact, HaltedAccount, SymbolReadout, UNCLEAR_CLOSE};
use quantick_trading::reconcile::{Mismatch, ORDER_IN_DOUBT};
use quantick_trading::{
    AccountFacts, Book, Bracket, BracketTarget, BrokerVenue, CloseAmount, LinkState, MarginMode,
    Order, OrderId, OrderIntent, POSITION_UNKNOWN, RejectReason, TradeOrigin, TradingVenue,
    VenueEvent, VenueNotice,
};
use rust_decimal::Decimal;

/// What the test changes about the broker after handing it over.
#[derive(Default)]
pub struct Script {
    pub link: Option<LinkState>,
    pub said: Vec<VenueEvent>,
    pub tickets: BTreeMap<OrderId, u64>,
    /// The time told before a drain, and the one known at each print.
    pub clock: Option<i64>,
    pub prints_at: Vec<Option<i64>>,
    /// Every time the desk handed the venue, and what it says then.
    pub ticked: Vec<i64>,
    pub on_tick: Vec<VenueEvent>,
    /// The terminal logged into another account of the same kind.
    pub login: Option<u64>,
    pub server: Option<&'static str>,
    pub trade_mode: Option<TradeMode>,
    /// A fill print delivered by the broker poll instead of the chart tape.
    pub poll_print: Option<Trade>,
    /// Every entry the account sent.
    pub submits: u32,
    /// Every flatten the account sent.
    pub flattens: u32,
    /// A flatten is counted and goes no further: the broker will refuse it.
    pub loses_flattens: bool,
    /// A cancel is sent and goes no further.
    pub loses_cancels: bool,
    /// An ack of the mismatches is refused with this.
    pub refuses_ack: Option<&'static str>,
    /// Polls bring no state while set; otherwise each brings one.
    pub silent: bool,
    pub state_reads: u64,
    /// The symbol whose states list the position; every one when unset.
    pub position_on: Option<String>,
    /// The terminal is logged out, or gone: its states name no account and
    /// list nothing, over a link that is up.
    pub logged_out: bool,
    /// Logged out, it shows the position it read last, as the MT5 venue does.
    pub remembers: bool,
    /// What the kill switch says while it is not this account's alone.
    pub halt_note: Option<String>,
    /// The accounts it is for, and those handed over with a halt not pressed.
    pub halted_on: Vec<HaltedAccount>,
    /// The rest of what its bridge said of the kill switch.
    pub kill: quantick_trading::broker::KillBridge,
    pub halt_kept: Option<Vec<HaltedAccount>>,
    /// Every halt pressed, and whether a resume is refused.
    pub halts: u32,
    /// A file read at every halt pressed, and its text then.
    pub read_at_halt: Option<std::path::PathBuf>,
    pub text_at_halt: Option<String>,
    pub refuses_resume: bool,
    /// A resume is sent and goes no further until a poll finds this set.
    pub clears: Option<bool>,
    /// Every halt and resume, by the name given here, in one shared list.
    pub heard: (&'static str, Rc<RefCell<Vec<String>>>),
    /// The closes with no answer, and whether each press by hand was a second one.
    pub unclear: Vec<String>,
    pub by_hand: Vec<bool>,
    /// What a first flatten closes and leaves covered; with none it is refused.
    pub free_part: Option<(Decimal, Decimal)>,
    /// An exit waits for an order on its way.
    pub exit_waits: bool,
    /// The account named has nothing open: another login than the fills'.
    pub flat: bool,
    /// The position is listed, but its line does not read.
    pub position_unknown: bool,
    /// With `flat`: no fill shows why, as when a terminal's list is wrong.
    pub unproven: bool,
    /// The account named was not read yet.
    pub unread: bool,
    /// The other symbols the account has something open on.
    pub open_on: Vec<String>,
    /// The symbols with a close whose result is not read, and those of them
    /// that filled since.
    pub unread_on: Vec<String>,
    pub filled_on: Vec<String>,
    /// What it answers about a symbol in place of the three lists above.
    pub readouts: BTreeMap<String, SymbolReadout>,
    pub reconcile: quantick_trading::reconcile::ReconcileReport,
    /// No stop rests at the broker.
    pub no_stops: bool,
    /// What is wrong with the stop, and every press to set it again.
    pub stop_trouble: Option<String>,
    pub protects: u32,
    /// The venue's refusal of that press.
    pub refuses_stop: Option<&'static str>,
}

impl Script {
    /// The position, open all the same, is listed no more, or again.
    pub fn hide_position(&mut self, hidden: bool) {
        (self.flat, self.unproven) = (hidden, hidden);
    }

    fn hear(&self, what: &str) {
        let (name, heard) = &self.heard;
        heard.borrow_mut().push(format!("{what} {name}"));
    }
}

struct FakeBroker {
    sim: Simulator,
    nothing: Book,
    symbol: String,
    facts: AccountFacts,
    script: Rc<RefCell<Script>>,
}

impl FakeBroker {
    /// Notes the press; whether a close not in `beside` is unclear.
    fn warns(&self, beside: &[String]) -> bool {
        let mut script = self.script.borrow_mut();
        script.by_hand.push(!beside.is_empty());
        (script.unclear.iter()).any(|close| !beside.contains(close))
    }

    fn fill_print(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        let mut events = self.sim.on_trade(trade);
        for event in &mut events {
            if let VenueEvent::Closed { broker_account, .. } = event {
                *broker_account = Some(self.facts.trade_mode);
            }
        }
        events
    }
}

impl TradingVenue for FakeBroker {
    fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        if let Some(why) = self.entry_block() {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(why))];
        }
        self.script.borrow_mut().submits += 1;
        self.sim.submit(intent)
    }
    fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        self.sim.amend_price(id, price)
    }
    fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        self.sim.amend_bracket(target, bracket)
    }
    fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        if self.script.borrow().loses_cancels {
            return Vec::new();
        }
        self.sim.cancel(id)
    }
    fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        if self.position_unknown() {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(
                POSITION_UNKNOWN,
            ))];
        }
        self.sim.close(amount)
    }
    fn flatten(&mut self) -> Vec<VenueEvent> {
        let mut script = self.script.borrow_mut();
        script.flattens += 1;
        if script.loses_flattens {
            return Vec::new();
        }
        drop(script);
        self.sim.flatten()
    }
    fn halt(&mut self) -> Vec<VenueEvent> {
        self.script.borrow_mut().halts += 1;
        self.script.borrow().hear("halt");
        let at = self.script.borrow().read_at_halt.clone();
        if let Some(at) = at {
            self.script.borrow_mut().text_at_halt = std::fs::read_to_string(at).ok();
        }
        self.sim.halt()
    }
    fn resume(&mut self) -> Vec<VenueEvent> {
        if self.script.borrow().refuses_resume {
            return vec![VenueEvent::Rejected(RejectReason::Blocked("link down"))];
        }
        self.script.borrow().hear("resume");
        if self.script.borrow().clears == Some(false) {
            return Vec::new();
        }
        self.sim.resume()
    }
    fn halted(&self) -> bool {
        self.sim.halted()
    }
    fn on_trade(&mut self, trade: &Trade) -> Vec<VenueEvent> {
        // As the MetaTrader venue does: a print drains what the broker said.
        let mut events = self.fill_print(trade);
        let script = &mut *self.script.borrow_mut();
        script.prints_at.push(script.clock);
        events.append(&mut script.said);
        events
    }
    fn seed(&mut self, trade: &Trade) {
        self.sim.seed(trade);
    }
    fn reset(&mut self) -> Vec<VenueEvent> {
        Vec::new()
    }
    fn mark_price(&self) -> Option<Decimal> {
        self.sim.mark_price()
    }
    fn mark_timestamp_ms(&self) -> Option<i64> {
        self.sim.mark_timestamp_ms()
    }
    fn book(&self) -> &Book {
        let script = self.script.borrow();
        let out = script.logged_out && !script.remembers;
        let elsewhere = (script.position_on.as_ref()).is_some_and(|on| *on != self.symbol);
        if out || script.flat || script.position_unknown || elsewhere {
            return &self.nothing;
        }
        self.sim.book()
    }
    fn position_unknown(&self) -> bool {
        self.script.borrow().position_unknown
    }
    fn working_orders(&self) -> &[Order] {
        self.sim.working_orders()
    }
    fn in_flight(&self) -> usize {
        self.sim.in_flight()
    }
    fn closing(&self) -> Decimal {
        self.sim.closing()
    }
    fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        self.sim.in_flight_entries(out);
    }
    fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        self.sim.in_flight_entry(id)
    }
}

impl BrokerVenue for FakeBroker {
    fn poll(&mut self) -> Vec<VenueEvent> {
        {
            let mut script = self.script.borrow_mut();
            script.state_reads += u64::from(!script.silent);
            if script.clears.take_if(|clears| *clears).is_some() {
                let _ = self.sim.resume();
            }
        }
        let print = self.script.borrow_mut().poll_print.take();
        let mut events = print.map_or_else(Vec::new, |print| self.fill_print(&print));
        events.append(&mut self.script.borrow_mut().said);
        events
    }
    fn clock(&mut self, now_ms: i64) {
        self.script.borrow_mut().clock = Some(now_ms);
    }
    fn tick(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        let mut script = self.script.borrow_mut();
        if let Some(login) = script.login {
            self.facts.login = login;
        }
        if let Some(server) = script.server {
            server.clone_into(&mut self.facts.server);
        }
        if let Some(mode) = script.trade_mode {
            self.facts.trade_mode = mode;
        }
        script.ticked.push(now_ms);
        std::mem::take(&mut script.on_tick)
    }
    fn set_symbol(&mut self, symbol: &str) -> Vec<VenueEvent> {
        symbol.clone_into(&mut self.symbol);
        Vec::new()
    }
    fn account(&self) -> Option<&AccountFacts> {
        // A terminal that has not said hello has not said which account.
        let script = self.script.borrow();
        let known = !script.logged_out && script.link != Some(LinkState::NeverConnected);
        known.then_some(&self.facts)
    }
    fn link_state(&self) -> LinkState {
        self.script.borrow().link.unwrap_or(LinkState::Up)
    }
    fn entry_block(&self) -> Option<&'static str> {
        if self.position_unknown() {
            return Some(POSITION_UNKNOWN);
        }
        let report = self.reconcile();
        let here = |m: &Mismatch| m.is_doubt() && m.symbol == self.symbol;
        let doubted = report.unacked().any(here);
        doubted.then_some(ORDER_IN_DOUBT)
    }
    fn foreign_counts(&self) -> (usize, usize) {
        (1, 0)
    }
    fn order_ref(&self, id: OrderId) -> Option<u64> {
        self.script.borrow().tickets.get(&id).copied()
    }
    fn kill_bridge(&self) -> quantick_trading::broker::KillBridge {
        quantick_trading::broker::KillBridge {
            halted: self.halted(),
            note: self.script.borrow().halt_note.clone(),
            accounts: self.script.borrow().halted_on.clone(),
            ..self.script.borrow().kill.clone()
        }
    }
    fn hold_halt(&mut self, accounts: &[HaltedAccount]) -> Vec<VenueEvent> {
        self.script.borrow_mut().halt_kept = Some(accounts.to_vec());
        self.sim.halt()
    }
    fn closes_in_flight(&self) -> usize {
        let mut entries = Vec::new();
        self.sim.in_flight_entries(&mut entries);
        self.sim.in_flight() - entries.len()
    }
    fn exit_waits(&self) -> bool {
        self.script.borrow().exit_waits
    }
    fn unclear_closes(&self) -> Vec<String> {
        self.script.borrow().unclear.clone()
    }
    fn flatten_by_hand(&mut self, _hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent> {
        let first = self.warns(beside);
        if first && let Some((closing, covered)) = self.script.borrow().free_part {
            let notice = VenueNotice::ClosedBeside { closing, covered };
            return vec![VenueEvent::Notice(notice)];
        }
        if first {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(UNCLEAR_CLOSE))];
        }
        self.flatten()
    }
    fn close_by_hand(
        &mut self,
        _hand: &TradeOrigin,
        amount: CloseAmount,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        if self.warns(beside) {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(warning))];
        }
        self.close(amount)
    }
    fn reverse_by_hand(
        &mut self,
        intent: OrderIntent,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent> {
        if self.warns(beside) {
            return vec![VenueEvent::Rejected(RejectReason::Blocked(warning))];
        }
        self.submit(intent)
    }
    fn others_in_flight(&self) -> usize {
        self.in_flight()
    }
    fn state_reads(&self) -> u64 {
        self.script.borrow().state_reads
    }
    fn is_read(&self) -> bool {
        self.account().is_some() && !self.script.borrow().unread
    }
    fn readout(&self, symbol: &str) -> SymbolReadout {
        let script = self.script.borrow();
        let listed = |on: &[String]| {
            if on.iter().any(|listed| listed == symbol) {
                Fact::Yes
            } else {
                Fact::No
            }
        };
        let told = script.readouts.get(symbol).copied();
        told.unwrap_or_else(|| SymbolReadout {
            own_open: listed(&script.open_on),
            exit_unread: listed(&script.unread_on),
            fill_to_fetch: listed(&script.filled_on),
        })
    }
    fn position_proven(&self) -> bool {
        !self.script.borrow().unproven
    }
    fn position_ref(&self) -> Option<u64> {
        Some(88_412_094)
    }
    fn is_acknowledged(&self, id: OrderId) -> bool {
        self.script.borrow().tickets.contains_key(&id)
    }
    fn stops_rest_at_broker(&self) -> bool {
        !self.script.borrow().no_stops
    }
    fn stop_trouble_in_full(&self) -> Option<String> {
        self.script.borrow().stop_trouble.clone()
    }
    fn protect_again(&mut self) -> Vec<VenueEvent> {
        let mut script = self.script.borrow_mut();
        script.protects += 1;
        let refused = script.refuses_stop.map(RejectReason::Blocked);
        refused.map(VenueEvent::Rejected).into_iter().collect()
    }
    fn reconcile(&self) -> quantick_trading::reconcile::ReconcileReport {
        self.script.borrow().reconcile.clone()
    }
    fn ack_reconcile(&mut self, _revision: u64) -> Result<(), &'static str> {
        self.script.borrow().refuses_ack.map_or(Ok(()), Err)?;
        let report = self.reconcile();
        let fresh = report.unacked().filter(|m| !m.is_doubt()).cloned();
        self.script.borrow_mut().reconcile.acked.extend(fresh);
        Ok(())
    }
    fn doubt_on(&self) -> Option<String> {
        let report = self.reconcile();
        let doubt = report.unacked().find(|m| m.is_doubt());
        doubt.map(|doubt| doubt.symbol.clone())
    }
    fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str> {
        let report = &mut self.script.borrow_mut().reconcile;
        report.doubt_ack_block(revision).map_or(Ok(()), Err)?;
        report.mismatches.retain(|m| !m.is_doubt());
        Ok(())
    }
}

/// A broker on an account of `mode`, and the script that steers it.
#[must_use]
pub fn broker(mode: TradeMode) -> (Box<dyn BrokerVenue>, Rc<RefCell<Script>>) {
    let script = Rc::new(RefCell::new(Script::default()));
    let venue = FakeBroker {
        sim: Simulator::new(),
        nothing: Book::default(),
        symbol: String::new(),
        facts: AccountFacts {
            login: 51_234_567,
            server: "XPMT5-PRD".to_owned(),
            company: "XP Investimentos".to_owned(),
            trade_mode: mode,
            margin_mode: MarginMode::Exchange,
            balance: Some(Decimal::new(1_234_000, 2)),
            currency: "BRL".to_owned(),
        },
        script: Rc::clone(&script),
    };
    (Box::new(venue), script)
}
