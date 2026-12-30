//! What a broker-backed venue says beyond the order port.
//!
//! [`TradingVenue`] is the lifecycle every surface trades through, and a
//! simulator answers all of it. A broker answers more: which account it is
//! logged into and whether real money is at stake, whether the link to it is
//! up, the broker's own ticket for an order, and whether the broker has
//! confirmed it yet. [`BrokerVenue`] is that extension, so the account that
//! routes orders and the surfaces that label them read one vocabulary and
//! never the adapter crate that implements it.
//!
//! The facts are read, never configured: a route the trader picks is checked
//! against [`AccountFacts::trade_mode`], not the other way round.

use std::collections::BTreeMap;

use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::events::VenueEvent;
use crate::order::OrderId;
use crate::venue::TradingVenue;
use crate::{CloseAmount, OrderIntent, TradeOrigin};

mod readout;
#[cfg(test)]
mod tests;

pub use readout::{Fact, SymbolReadout};

/// Whether real money is at stake, as the terminal reports it. Read, never
/// configured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TradeMode {
    Demo,
    Contest,
    Real,
    /// A value the adapter does not know. Treated as real by every caller
    /// that has to choose: guessing "demo" is the mistake that costs money.
    Unknown,
}

impl TradeMode {
    /// Whether a caller must treat the account as real money.
    #[must_use]
    pub fn is_real_money(self) -> bool {
        matches!(self, Self::Real | Self::Unknown)
    }
}

/// How the account holds positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginMode {
    /// One net position per symbol (retail netting).
    Netting,
    /// One net position per symbol, on an exchange (B3).
    Exchange,
    /// Several positions per symbol. Refused: every surface reads one net
    /// position, and a hedged account would show the trader a sum that is
    /// not what the broker closes.
    Hedging,
    Unknown,
}

impl MarginMode {
    /// Whether the account nets, the only kind a broker venue trades.
    #[must_use]
    pub fn nets(self) -> bool {
        matches!(self, Self::Netting | Self::Exchange)
    }
}

/// The account facts a surface shows beside a broker route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountFacts {
    pub login: u64,
    pub server: String,
    pub company: String,
    pub trade_mode: TradeMode,
    pub margin_mode: MarginMode,
    /// `None` when the terminal sent something that is not a number.
    pub balance: Option<Decimal>,
    pub currency: String,
}

impl AccountFacts {
    /// Whether `other` is the same account: its name, which is the login, the
    /// server and [`Self::named_mode`]. A demo and a real account may share
    /// login and server, and never what is remembered about them.
    #[must_use]
    pub fn same_account(&self, other: &Self) -> bool {
        self.login == other.login
            && self.server == other.server
            && self.named_mode() == other.named_mode()
    }

    /// The trade mode as the account's name holds it: one that cannot be read
    /// counts as real money, and so never as a demo account's.
    #[must_use]
    pub fn named_mode(&self) -> TradeMode {
        match self.trade_mode {
            TradeMode::Unknown => TradeMode::Real,
            mode => mode,
        }
    }

    /// The short name a label wears: the broker's first word and the login
    /// (`XP 51234567`). The company is the broker's own spelling; an empty
    /// one leaves the login alone.
    #[must_use]
    pub fn short_name(&self) -> String {
        match self.company.split_whitespace().next() {
            Some(word) => format!("{word} {}", self.login),
            None => self.login.to_string(),
        }
    }
}

/// The last trade mode read under each login and server: one that cannot be
/// read is that one, whatever was logged in between. A venue keeps one and
/// asks it of each account it reads, before comparing it.
#[derive(Debug, Default)]
pub struct ModesRead(BTreeMap<(u64, String), TradeMode>);

impl ModesRead {
    /// Give `facts` that mode where its own cannot be read.
    pub fn keep(&mut self, facts: &mut AccountFacts) {
        let pair = (facts.login, facts.server.clone());
        if facts.trade_mode != TradeMode::Unknown {
            self.0.insert(pair, facts.trade_mode);
        } else if let Some(mode) = self.0.get(&pair) {
            facts.trade_mode = *mode;
        }
    }
}

/// Why a first flatten sends nothing: closes with no answer cover it all.
/// Ends in [`crate::FLATTEN_AGAIN`].
pub const UNCLEAR_CLOSE: &str = "nothing was sent: an earlier close got no answer and may still fill - flatten again to send another";

/// Whether the link to the broker is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkState {
    /// Nothing has connected yet.
    NeverConnected,
    Up,
    /// It was up and dropped. Reads are the last known state, stale.
    Lost,
}

/// An account a kill switch is for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HaltedAccount {
    pub login: u64,
    pub server: String,
}

/// A broker venue's kill switch: its latch and what its bridge said.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct KillBridge {
    /// Latched as this side holds it.
    pub halted: bool,
    /// The bridge's last state said its latch is on.
    pub confirmed: bool,
    /// The bridge's answer to the last halt: `false` means it wrote no halt
    /// file, so its restart forgets the latch; `None` until it answered.
    pub durable: Option<bool>,
    /// The bridge could not say what own exposure is open on other symbols.
    pub own_elsewhere_unknown: bool,
    /// The accounts it is for, by which alone it closes; none while not known.
    #[serde(default)]
    pub accounts: Vec<HaltedAccount>,
    /// What the trader is told for as long as it stands for another account
    /// than the one logged in, or for none known, or leaves a position open.
    #[serde(default)]
    pub note: Option<String>,
    /// The bridge's last state holds it on the account logged in, so its
    /// sweep closes there.
    #[serde(default)]
    pub held_here: bool,
    /// The last state listed own positions or orders on other symbols.
    #[serde(default)]
    pub open_elsewhere: bool,
    /// What the sweep closes is still open long after it should be.
    #[serde(default)]
    pub late: bool,
    /// Why the bridge did not clear it when last asked.
    #[serde(default)]
    pub kept: Option<String>,
}

/// A [`TradingVenue`] backed by a broker account: the order port plus the
/// reads only a broker has.
///
/// Object-safe for the reason the port is: an account holds one behind a
/// `Box` and must not learn which broker answers.
///
/// No method here has a default: an adapter answers every read and command,
/// so one added later cannot read as known where the adapter never said.
/// An adapter that answers all of them compiles:
///
/// ```no_run
/// # use quantick_engine::Trade;
/// # use quantick_trading::broker::{HaltedAccount, KillBridge, SymbolReadout};
/// # use quantick_trading::reconcile::ReconcileReport;
/// # use quantick_trading::*;
/// # use rust_decimal::Decimal;
/// # struct Adapter;
/// # impl TradingVenue for Adapter {
/// #     fn submit(&mut self, _: OrderIntent) -> Vec<VenueEvent> { todo!() }
/// #     fn amend_price(&mut self, _: OrderId, _: Decimal) -> Vec<VenueEvent> { todo!() }
/// #     fn amend_bracket(&mut self, _: BracketTarget, _: Bracket) -> Vec<VenueEvent> { todo!() }
/// #     fn cancel(&mut self, _: OrderId) -> Vec<VenueEvent> { todo!() }
/// #     fn close(&mut self, _: CloseAmount) -> Vec<VenueEvent> { todo!() }
/// #     fn flatten(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn halt(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn resume(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn halted(&self) -> bool { todo!() }
/// #     fn on_trade(&mut self, _: &Trade) -> Vec<VenueEvent> { todo!() }
/// #     fn seed(&mut self, _: &Trade) { todo!() }
/// #     fn reset(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn mark_price(&self) -> Option<Decimal> { todo!() }
/// #     fn mark_timestamp_ms(&self) -> Option<i64> { todo!() }
/// #     fn book(&self) -> &Book { todo!() }
/// #     fn position_unknown(&self) -> bool { todo!() }
/// #     fn working_orders(&self) -> &[Order] { todo!() }
/// #     fn in_flight(&self) -> usize { todo!() }
/// #     fn closing(&self) -> Decimal { todo!() }
/// #     fn in_flight_entries(&self, _: &mut Vec<OrderId>) { todo!() }
/// #     fn in_flight_entry(&self, _: OrderId) -> Option<&Order> { todo!() }
/// # }
/// impl BrokerVenue for Adapter {
/// #   fn poll(&mut self) -> Vec<VenueEvent> { todo!() }
/// #   fn clock(&mut self, _: i64) { todo!() }
/// #   fn tick(&mut self, _: i64) -> Vec<VenueEvent> { todo!() }
/// #   fn set_symbol(&mut self, _: &str) -> Vec<VenueEvent> { todo!() }
/// #   fn account(&self) -> Option<&AccountFacts> { todo!() }
/// #   fn link_state(&self) -> LinkState { todo!() }
/// #   fn entry_block(&self) -> Option<&'static str> { todo!() }
/// #   fn foreign_counts(&self) -> (usize, usize) { todo!() }
/// #   fn order_ref(&self, _: OrderId) -> Option<u64> { todo!() }
/// #   fn closes_in_flight(&self) -> usize { todo!() }
/// #   fn exit_waits(&self) -> bool { todo!() }
/// #   fn unclear_closes(&self) -> Vec<String> { todo!() }
/// #   fn flatten_by_hand(&mut self, _: &TradeOrigin, _: &[String]) -> Vec<VenueEvent> { todo!() }
/// #   fn close_by_hand(&mut self, _: &TradeOrigin, _: CloseAmount, _: &[String], _: &'static str) -> Vec<VenueEvent> { todo!() }
/// #   fn reverse_by_hand(&mut self, _: OrderIntent, _: &[String], _: &'static str) -> Vec<VenueEvent> { todo!() }
/// #   fn others_in_flight(&self) -> usize { todo!() }
/// #   fn state_reads(&self) -> u64 { todo!() }
/// #   fn is_read(&self) -> bool { todo!() }
/// #   fn readout(&self, _: &str) -> SymbolReadout { todo!() }
/// #   fn position_ref(&self) -> Option<u64> { todo!() }
/// #   fn is_acknowledged(&self, _: OrderId) -> bool { todo!() }
/// #   fn kill_bridge(&self) -> KillBridge { todo!() }
/// #   fn hold_halt(&mut self, _: &[HaltedAccount]) -> Vec<VenueEvent> { todo!() }
/// #   fn reconcile(&self) -> ReconcileReport { todo!() }
/// #   fn ack_reconcile(&mut self, _: u64) -> Result<(), &'static str> { todo!() }
/// #   fn ack_doubts(&mut self, _: u64) -> Result<(), &'static str> { todo!() }
///     fn doubt_on(&self) -> Option<String> { None }
/// }
/// ```
///
/// The same adapter missing one does not:
///
/// ```compile_fail,E0046
/// # use quantick_engine::Trade;
/// # use quantick_trading::broker::{HaltedAccount, KillBridge, SymbolReadout};
/// # use quantick_trading::reconcile::ReconcileReport;
/// # use quantick_trading::*;
/// # use rust_decimal::Decimal;
/// # struct Adapter;
/// # impl TradingVenue for Adapter {
/// #     fn submit(&mut self, _: OrderIntent) -> Vec<VenueEvent> { todo!() }
/// #     fn amend_price(&mut self, _: OrderId, _: Decimal) -> Vec<VenueEvent> { todo!() }
/// #     fn amend_bracket(&mut self, _: BracketTarget, _: Bracket) -> Vec<VenueEvent> { todo!() }
/// #     fn cancel(&mut self, _: OrderId) -> Vec<VenueEvent> { todo!() }
/// #     fn close(&mut self, _: CloseAmount) -> Vec<VenueEvent> { todo!() }
/// #     fn flatten(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn halt(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn resume(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn halted(&self) -> bool { todo!() }
/// #     fn on_trade(&mut self, _: &Trade) -> Vec<VenueEvent> { todo!() }
/// #     fn seed(&mut self, _: &Trade) { todo!() }
/// #     fn reset(&mut self) -> Vec<VenueEvent> { todo!() }
/// #     fn mark_price(&self) -> Option<Decimal> { todo!() }
/// #     fn mark_timestamp_ms(&self) -> Option<i64> { todo!() }
/// #     fn book(&self) -> &Book { todo!() }
/// #     fn position_unknown(&self) -> bool { todo!() }
/// #     fn working_orders(&self) -> &[Order] { todo!() }
/// #     fn in_flight(&self) -> usize { todo!() }
/// #     fn closing(&self) -> Decimal { todo!() }
/// #     fn in_flight_entries(&self, _: &mut Vec<OrderId>) { todo!() }
/// #     fn in_flight_entry(&self, _: OrderId) -> Option<&Order> { todo!() }
/// # }
/// impl BrokerVenue for Adapter {
/// #   fn poll(&mut self) -> Vec<VenueEvent> { todo!() }
/// #   fn clock(&mut self, _: i64) { todo!() }
/// #   fn tick(&mut self, _: i64) -> Vec<VenueEvent> { todo!() }
/// #   fn set_symbol(&mut self, _: &str) -> Vec<VenueEvent> { todo!() }
/// #   fn account(&self) -> Option<&AccountFacts> { todo!() }
/// #   fn link_state(&self) -> LinkState { todo!() }
/// #   fn entry_block(&self) -> Option<&'static str> { todo!() }
/// #   fn foreign_counts(&self) -> (usize, usize) { todo!() }
/// #   fn order_ref(&self, _: OrderId) -> Option<u64> { todo!() }
/// #   fn closes_in_flight(&self) -> usize { todo!() }
/// #   fn exit_waits(&self) -> bool { todo!() }
/// #   fn unclear_closes(&self) -> Vec<String> { todo!() }
/// #   fn flatten_by_hand(&mut self, _: &TradeOrigin, _: &[String]) -> Vec<VenueEvent> { todo!() }
/// #   fn close_by_hand(&mut self, _: &TradeOrigin, _: CloseAmount, _: &[String], _: &'static str) -> Vec<VenueEvent> { todo!() }
/// #   fn reverse_by_hand(&mut self, _: OrderIntent, _: &[String], _: &'static str) -> Vec<VenueEvent> { todo!() }
/// #   fn others_in_flight(&self) -> usize { todo!() }
/// #   fn state_reads(&self) -> u64 { todo!() }
/// #   fn is_read(&self) -> bool { todo!() }
/// #   fn readout(&self, _: &str) -> SymbolReadout { todo!() }
/// #   fn position_ref(&self) -> Option<u64> { todo!() }
/// #   fn is_acknowledged(&self, _: OrderId) -> bool { todo!() }
/// #   fn kill_bridge(&self) -> KillBridge { todo!() }
/// #   fn hold_halt(&mut self, _: &[HaltedAccount]) -> Vec<VenueEvent> { todo!() }
/// #   fn reconcile(&self) -> ReconcileReport { todo!() }
/// #   fn ack_reconcile(&mut self, _: u64) -> Result<(), &'static str> { todo!() }
/// #   fn ack_doubts(&mut self, _: u64) -> Result<(), &'static str> { todo!() }
///     // `doubt_on` is left out.
/// }
/// ```
pub trait BrokerVenue: TradingVenue {
    /// Everything the broker said since the last drain, folded in. A caller
    /// with no print to hand calls this once per frame.
    fn poll(&mut self) -> Vec<VenueEvent>;

    /// The time, before prints or the broker's lines that waited are drained:
    /// a request sent from here on expires by it, however long the caller was
    /// away. Judges nothing; [`Self::tick`] does, after the drain.
    fn clock(&mut self, now_ms: i64);

    /// The time, in Unix milliseconds, handed in by a caller that owns a
    /// clock, once a frame: a venue whose link has a heartbeat declares a
    /// silent one lost here.
    fn tick(&mut self, now_ms: i64) -> Vec<VenueEvent>;

    /// Trade and read another symbol. Nothing at the broker is touched.
    fn set_symbol(&mut self, symbol: &str) -> Vec<VenueEvent>;

    /// The account the broker is logged into, once it has said.
    fn account(&self) -> Option<&AccountFacts>;

    /// Whether the link is up.
    fn link_state(&self) -> LinkState;

    /// Why a new entry would be refused right now, if it would.
    fn entry_block(&self) -> Option<&'static str>;

    /// Positions and working orders on the symbol that belong to someone
    /// else (another magic, the terminal's own hand): shown, never touched.
    fn foreign_counts(&self) -> (usize, usize);

    /// The broker's ticket for a working order, once it has one.
    fn order_ref(&self, id: OrderId) -> Option<u64>;

    /// Closes sent and not done: unanswered, or accepted and not filled.
    fn closes_in_flight(&self) -> usize;

    /// Whether an exit still waits for an order on its way before it closes
    /// the rest. It counts in [`Self::closes_in_flight`].
    fn exit_waits(&self) -> bool;

    /// The closes sent on the symbol and account shown that may still fill
    /// unseen, by request: no answer, deal or order state settled them.
    fn unclear_closes(&self) -> Vec<String>;

    /// [`TradingVenue::flatten`] as a hand presses it. Over any
    /// [`Self::unclear_closes`] it closes only what no close on its way covers,
    /// and says [`VenueNotice::ClosedBeside`]; with nothing such, or a position
    /// that cannot be read, it is refused with [`UNCLEAR_CLOSE`]. The closes in
    /// `beside` cover nothing: their warning was answered. What they covered is
    /// never sent by itself later. An exit waits for the `hand` that pressed
    /// it: an agent's press never drops the trader's or another agent's.
    fn flatten_by_hand(&mut self, hand: &TradeOrigin, beside: &[String]) -> Vec<VenueEvent>;

    /// [`TradingVenue::close`] as a hand presses it. Over any
    /// [`Self::unclear_closes`] not in `beside` it sends nothing, and an exit
    /// `hand` left waiting is not sent later either ([`Self::flatten_by_hand`]
    /// says whose). It is refused with
    /// `warning` when a press beside all of them would send, else with why it
    /// would not. With all of them in `beside` it closes at once what no other
    /// close or order on its way may take, and leaves nothing to wait.
    fn close_by_hand(
        &mut self,
        hand: &TradeOrigin,
        amount: CloseAmount,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent>;

    /// [`TradingVenue::submit`] of the order that turns the position, as a hand
    /// presses it. Over any [`Self::unclear_closes`] not in `beside` it is
    /// refused with `warning`, unless the venue refuses the order anyway. Sent
    /// beside them, it says [`VenueNotice::ReversedBeside`].
    fn reverse_by_hand(
        &mut self,
        intent: OrderIntent,
        beside: &[String],
        warning: &'static str,
    ) -> Vec<VenueEvent>;

    /// [`TradingVenue::in_flight`] without the [`Self::unclear_closes`]: a hand
    /// is asked about those instead.
    fn others_in_flight(&self) -> usize;

    /// How many states of the watched symbol the broker sent so far: another
    /// number means that the position was read again.
    fn state_reads(&self) -> u64;

    /// Whether what the venue shows was read from the account it names: not so
    /// between a log-in, a new symbol or a new link and the first state read.
    fn is_read(&self) -> bool;

    /// Whether fills explain the position shown, none included: a broker may
    /// list none while one is open, so a list alone never proves it closed.
    /// Nothing that may protect a position is taken away without it. An adapter
    /// that cannot tell says no.
    fn position_proven(&self) -> bool {
        false
    }

    /// What is known of `symbol`, watched or left. An adapter that lacks a read
    /// says [`Fact::Unknown`]. Callers hold tabs and entries while
    /// [`SymbolReadout::exit_unread`] may be: with no close sent it is `No`.
    fn readout(&self, symbol: &str) -> SymbolReadout;

    /// The broker's ticket for the open position.
    fn position_ref(&self) -> Option<u64>;

    /// Whether the broker confirmed this order as it stands. `false` paints
    /// it dashed: sent, not yet held.
    fn is_acknowledged(&self, id: OrderId) -> bool;

    /// The kill switch: this side's latch, and its bridge's where it has one.
    fn kill_bridge(&self) -> KillBridge;

    /// Hold a kill switch already tripped: latched for `accounts` and those
    /// the bridge names, and for no other.
    fn hold_halt(&mut self, accounts: &[HaltedAccount]) -> Vec<VenueEvent>;

    /// Whether the stop and target of the position stay with the broker while
    /// this application cannot reach it. A venue that may have none answers
    /// from what it last saw rest there.
    fn stops_rest_at_broker(&self) -> bool {
        true
    }

    /// What is wrong with the stop of the open position, with the orders it is
    /// about, while the venue knows of something.
    fn stop_trouble_in_full(&self) -> Option<String> {
        None
    }

    /// The trader asks for the wanted stop and target to be set again. The
    /// default has none to set and says nothing.
    fn protect_again(&mut self) -> Vec<VenueEvent> {
        Vec::new()
    }

    /// The book against the broker's state.
    fn reconcile(&self) -> crate::reconcile::ReconcileReport;

    /// The trader's ack of the mismatches [`Self::reconcile`] reported at
    /// `revision`; the orders in doubt are [`Self::ack_doubts`]'s.
    fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str>;

    /// The symbol, watched or not, and any other login, of an order that may be live and is known
    /// nowhere but here: this venue must not be dropped.
    fn doubt_on(&self) -> Option<String>;

    /// The trader checked the terminal for the orders in doubt reported at
    /// `revision`: refused only when that list moved.
    fn ack_doubts(&mut self, revision: u64) -> Result<(), &'static str>;
}

/// Why a chart takes no orders when the venue only follows its feed.
pub const FEED_CANNOT_ROUTE: &str = "this source does not route orders";

/// The active chart, as a venue judges whether it takes orders from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartRoute<'a> {
    /// The chart's symbol; empty while no chart is open.
    pub symbol: &'a str,
    /// The chart's own feed can route orders. For a venue that brings its own
    /// symbol map, the host's word that the config lets this chart trade by it.
    pub feed_routes: bool,
    /// The chart plays a recording.
    pub replay: bool,
}

/// What builds the one broker venue the first time a route needs it, with
/// whatever it needs running beside it (a bridge process, a socket).
///
/// The route owns the decision of *when*; the implementor owns *how*, so the
/// account that routes orders never learns which broker answers or what it
/// takes to reach it. Ending the implementor ends what it started.
pub trait BrokerConnector {
    /// The venue's name, shown until its account says a better one.
    fn label(&self) -> &'static str {
        "broker"
    }

    /// Why the venue takes no orders from `chart`, in the sentence the trader
    /// reads, or `None` when it does. Asked every frame, before a venue is
    /// built too: it answers from what is known and starts nothing. By
    /// default the chart's own feed decides.
    fn route_block(&self, chart: ChartRoute<'_>) -> Option<&'static str> {
        (!chart.feed_routes).then_some(FEED_CANNOT_ROUTE)
    }

    /// A venue trading `symbol`, or `None` when it cannot be built now (the
    /// implementor says why in its log). Asked again the next time a route
    /// needs one.
    fn connect(&mut self, symbol: &str) -> Option<Box<dyn BrokerVenue>>;

    /// Cut the link on purpose: a staged capture's lost link. A real link
    /// only drops on its own, so the default does nothing.
    fn sever(&mut self) {}

    /// The venue built earlier has lost its link, or [`Self::trouble`] says
    /// something, and a route asks for it again: restart whatever it needs running beside it, trading `symbol`,
    /// if that has ended. The same venue then hears the new link's hello.
    /// The default has nothing to restart.
    fn revive(&mut self, _symbol: &str) {}

    /// The trader asks for the link again, asked after [`Self::revive`] and also
    /// while the link is up. An implementor that waits for the trader after some
    /// ends starts again here. The default has nothing that waits.
    fn revive_by_hand(&mut self, _symbol: &str) {}

    /// Why the broker cannot be reached, in the trader's words, while the
    /// implementor knows it.
    fn trouble(&self) -> Option<String> {
        None
    }

    /// End what this started, for good, without waiting for it. The caller asks
    /// [`Self::has_ended`] until it says yes, and may go on showing its window.
    fn begin_end(&mut self) {}

    /// Whether everything this started is gone. It moves the end on, so it is
    /// asked again and again: once a frame, or in a loop after the window has gone.
    fn has_ended(&mut self) -> bool {
        true
    }

    /// One turn of the app's exit with its `venue`, asked again and again like
    /// [`Self::has_ended`] and in its place: an exit that waits in the venue goes
    /// out only while the venue hears its broker and is told the time. Never waits.
    /// `said` gets what the trader has to know, an exit that was not sent included;
    /// after `true` it is complete.
    fn wind_down(
        &mut self,
        venue: &mut dyn BrokerVenue,
        now_ms: i64,
        said: &mut Vec<VenueEvent>,
    ) -> bool {
        self.begin_end();
        // Asked first, so that the venue hears the last words before the answer.
        let ended = self.has_ended();
        venue.clock(now_ms);
        said.extend(venue.poll());
        said.extend(venue.tick(now_ms));
        ended
    }
}
