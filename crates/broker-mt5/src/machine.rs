//! The broker venue's decisions, with no I/O: intents become request lines,
//! bridge lines become [`VenueEvent`]s and read state.
//!
//! Nothing in here reads a clock, opens a socket or spawns a thread. Lines
//! come in through [`BrokerCore::on_line`] and the link's comings and goings
//! through [`BrokerCore::on_disconnected`]; request lines leave through
//! [`BrokerCore::take_outbox`]. The same lines in give the same events out,
//! which is what lets every rule below be tested with a scripted bridge.
//!
//! # Whose state the reads are
//!
//! The broker's. A position, a working order, a protective price: each read
//! is the last snapshot the terminal pushed, plus what this side has sent and
//! not yet heard back about — an order placed but not acknowledged, a price
//! moved but not confirmed. Those are marked (see
//! [`BrokerCore::is_acknowledged`]) so a surface can draw them as provisional
//! rather than as fact.

mod apply;
mod doubt;
mod exit;
mod kill;
mod left;
mod proof;
mod reread;
mod unclear;
mod unsent;

use std::collections::{BTreeMap, BTreeSet};

use quantick_engine::{Side, Trade};
use quantick_trading::doubt::DoubtLedger;
use quantick_trading::reconcile::{
    ACCOUNT_UNREAD, Mismatch, ORDER_IN_DOUBT, Persisting, ReconcileReport, UNRECONCILED,
};
use quantick_trading::{
    Book, Bracket, BracketTarget, CancelReason, CloseAmount, EntryKind, Order, OrderId,
    OrderIntent, OrderRole, POSITION_UNKNOWN, Position, RejectReason, VenueEvent, VenueNotice,
    VenueRequest,
};
use rust_decimal::Decimal;

use crate::account::AccountFacts;
use crate::wire::{AccountName, Request, Stamp};

use reread::Reread;
pub use reread::{EXIT_WAITS_MS, READING_AGAIN};

/// The link is down: nothing can reach the terminal.
pub const LINK_DOWN: &str = "the broker bridge is not connected - orders cannot reach the terminal; start the execution bridge, close what is open at the terminal itself, or trade on Simulado";
/// Connected, but the terminal has not reported this symbol's state yet.
pub const NO_STATE: &str =
    "the broker has not reported this symbol's account state yet - wait a moment and try again";
/// The terminal is not logged into any account.
pub const NO_ACCOUNT: &str =
    "the terminal is not logged into an account - log in at the terminal first";
/// The terminal is logged in, but its positions or orders could not be read.
pub const LISTS_UNREAD: &str = "the terminal could not read the account's positions and orders - nothing is sent until it can; if this stays, check the terminal";
/// The terminal does not say whether the account is demo or real.
pub const MODE_UNREAD: &str = "the terminal does not say whether this account is demo or real - no new orders until it does; closing and cancelling still work";
/// The account does not net positions.
pub const NOT_NETTING: &str = "this account hedges positions (or reports a mode Quantick does not know) - Quantick trades netting accounts only; log into a netting account";
/// The bridge speaks another protocol version.
pub const INCOMPATIBLE: &str = "the execution bridge speaks another protocol version - update plugins/metatrader/bridge to match this build of Quantick";
/// Another program's position or order rests on the symbol.
pub const FOREIGN_EXPOSURE: &str = "another program's position or order is open on this symbol at the broker - new orders are blocked until it is gone; close it at the terminal";
/// A multi-part exit ladder.
pub const NO_LADDER: &str = "the broker holds one stop and one target per position or order - merge the exit ladder into a single bracket";
/// A cancel-at price, which no broker order type carries.
pub const NO_CANCEL_AT: &str =
    "the broker has no native cancel-at price - place the limit without one";
/// A fill-only-when-flat condition, which no broker order type carries.
pub const NO_FLAT_ONLY: &str =
    "the broker cannot hold an order that fills only while flat - place it without that condition";
/// An order with no broker ticket yet.
pub const NOT_ACKNOWLEDGED: &str =
    "the broker has not acknowledged this order yet - wait for its ticket, then change it";
/// An order whose last change is still unanswered.
pub const CHANGE_PENDING: &str =
    "the broker has not answered the last change to this order yet - wait for it";
/// A position whose last stop/target change is still unanswered.
pub const STOPS_PENDING: &str =
    "the broker has not answered the last stop/target change yet - wait for it";
/// The venue has not been handed the time yet, so a request could not say
/// when it stops being waited for.
pub const NO_CLOCK: &str =
    "the broker venue has not been handed the time yet - wait a moment and try again";
/// Everything open is already on its way out in a close not yet filled.
pub const CLOSE_PENDING: &str =
    "a close for the whole position is already on its way to the broker - wait for its fill";
/// A partial close, while an order on its way may take the whole position off.
pub const ORDER_CROSSES: &str = "an order still on its way may already take this position off - press Close to exit whatever it leaves open";
/// The same over a close with no answer, where no Close waits by itself.
pub const PRESS_AFTER_ORDER: &str = "nothing was sent: an order still on its way may already take this position off - press again once it is answered; the kill switch and the terminal still close it now";
/// An exit is not finished yet, so no entry may cross it.
pub const EXIT_WAITS: &str = "an exit is waiting for an order still on its way - it closes what is left as soon as that order is answered";

/// How often the bridge pushes a state when nothing changed
/// (`STATE_HEARTBEAT_S` in `plugins/metatrader/bridge/quantick_bridge_exec.py`).
pub const HEARTBEAT_MS: i64 = 2_000;
/// Silence for this long - three missed heartbeats - and a connected link is
/// declared lost: a hung bridge keeps its socket open and says nothing.
pub const STALE_AFTER_MS: i64 = 3 * HEARTBEAT_MS;

/// MetaTrader's return codes that mean the request was carried out.
/// `10025` is "no changes": the terminal already held exactly that.
const ACCEPTED_RETCODES: [i64; 4] = [10008, 10009, 10010, 10025];

fn accepted(retcode: Option<i64>) -> bool {
    retcode.is_some_and(|code| ACCEPTED_RETCODES.contains(&code))
}

/// What the venue is told once, at construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokerConfig {
    /// The symbol whose orders and position this venue trades and reads.
    pub symbol: String,
    /// Stamped on every order; positions and orders carrying any other
    /// magic are someone else's. Never 0: that is the terminal's own hand.
    pub magic: u64,
    /// Slippage allowed on a market order, in points.
    pub deviation_points: u32,
    /// Unique per run of the application: it prefixes every request id, so
    /// a bridge that outlived a restart can never answer a new request from
    /// an old one's memory. Chosen by whoever owns a clock.
    pub session_tag: String,
}

/// Whether the execution channel is up: the venue-neutral state.
pub use quantick_trading::broker::LinkState;

/// A position on the symbol that carries another magic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignPosition {
    pub ticket: u64,
    pub side: Side,
    pub quantity: Decimal,
    pub avg_price: Decimal,
    pub magic: u64,
}

/// A working order on the symbol that carries another magic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignOrder {
    pub ticket: u64,
    pub side: Option<Side>,
    /// The terminal's word for it: `limit`, `stop`, `stop_limit`, ...
    pub kind: String,
    pub quantity: Decimal,
    pub price: Decimal,
    pub magic: u64,
}

/// Everything on the symbol this venue did not place and will never touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignExposure {
    pub positions: Vec<ForeignPosition>,
    pub orders: Vec<ForeignOrder>,
}

impl ForeignExposure {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty() && self.orders.is_empty()
    }
}

/// Own exposure the bridge reports on another symbol than this venue's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnElsewhere {
    pub symbol: String,
    /// Bought positive, sold negative; `None` when the line did not read.
    pub net_volume: Option<Decimal>,
    pub positions: u32,
    pub orders: u32,
}

/// What one unanswered request was for.
#[derive(Debug, Clone)]
enum Pending {
    Watch,
    Submit(OrderId),
    Cancel {
        id: OrderId,
        reason: CancelReason,
    },
    Modify {
        id: OrderId,
        previous: Box<Order>,
    },
    PositionStops {
        /// The position's ticket.
        of: u64,
        previous: (Option<Decimal>, Option<Decimal>),
    },
    /// A close of `volume` on `side` of the asset `of`, sized against what was
    /// already closing there.
    Close {
        side: Side,
        volume: Decimal,
        of: Option<left::AssetKey>,
    },
    Halt,
    Resume,
}

impl Pending {
    /// The kind a refusal of this request names; a watch is no order.
    fn request(&self) -> Option<VenueRequest> {
        match self {
            Self::Watch | Self::Halt | Self::Resume => None,
            Self::Submit(_) => Some(VenueRequest::Submit),
            Self::Cancel { .. } => Some(VenueRequest::Cancel),
            Self::Modify { .. } => Some(VenueRequest::Modify),
            Self::PositionStops { .. } => Some(VenueRequest::Stops),
            Self::Close { .. } => Some(VenueRequest::Close),
        }
    }
}

/// A request sent and not yet answered, and the line to resend it with.
#[derive(Debug, Clone)]
struct Unanswered {
    pending: Pending,
    line: String,
    /// The told time it was sent, or asked about again.
    sent: Option<i64>,
    /// Asked about again on a new connection: a state may answer it first.
    asked_again: bool,
    /// The account it was made for, and whether it takes risk off.
    made_for: Option<AccountName>,
    exit: bool,
}

/// The broker venue's state machine. See the module doc.
#[derive(Debug)]
pub struct BrokerCore {
    config: BrokerConfig,
    link: LinkState,
    incompatible: bool,
    /// The bridge process last seen, by its hello.
    instance: Option<String>,
    /// The account the terminal is logged into now.
    account: Option<AccountFacts>,
    /// The last account ever seen, kept through a log-out so a log-in to a
    /// different one is still noticed.
    known_account: Option<AccountFacts>,
    /// The terminal's last state did not say the account's trade mode.
    mode_unread: bool,
    /// The mode last read under each login and server.
    modes: quantick_trading::ModesRead,
    /// A state for this symbol arrived since the link last came up.
    has_state: bool,
    state_reads: u64,
    mark: Mark,
    next_order: u64,
    next_request: u64,
    /// Own resting orders, in placement order.
    working: Vec<Order>,
    /// Own market entries between the click and their fill.
    entries: Vec<Order>,
    /// The position and its round trips this session. Off the tape: a
    /// broker deal is not proven by a print on it.
    book: Book,
    position_ticket: Option<u64>,
    foreign: ForeignExposure,
    kill: KillSwitch,
    ids: Tickets,
    changing: BTreeSet<OrderId>,
    /// Cancels asked for before the order had a ticket to cancel by.
    cancel_on_ack: BTreeMap<OrderId, CancelReason>,
    /// The ticket of the position whose stops wait for an answer.
    stops_pending: Option<u64>,
    requests: BTreeMap<u64, Unanswered>,
    outbox: Vec<String>,
    /// Close orders the terminal accepted that are still taking quantity
    /// off, by ticket, with what each has left to fill. A close sent with
    /// return filling can fill in parts while its remainder keeps working.
    closing: BTreeMap<u64, exit::Closing>,
    /// Every close order the terminal accepted: a deal of one of these is
    /// the close's, whenever it arrives.
    close_tickets: BTreeSet<u64>,
    /// An exit not finished yet ([`exit`]).
    exit: Option<exit::WaitingExit>,
    /// The exits refused or not sent, and not acknowledged ([`unsent`]).
    unsent: BTreeMap<unsent::ExitKey, String>,
    /// Where a flatten cancelled orders, until nothing is open there.
    stopless: BTreeSet<unsent::ExitKey>,
    loose: exit::Loose,
    /// Closes sent and not settled, by request ([`unclear`]).
    closes: BTreeMap<u64, unclear::SentClose>,
    /// A deal with no name may be a close's: this broker keeps none, and from
    /// here on whose fill it was is a guess.
    nameless: bool,
    /// New orders nobody knows the fate of.
    doubts: DoubtLedger,
    /// The last state carried a deal and the position from before it: the
    /// bridge reads the position first. The next state is whole.
    torn: bool,
    /// Then: what the deals read made of the position and it does not show.
    torn_by: Decimal,
    torn_since: Option<i64>,
    /// What the last whole state showed beyond the booked deals.
    unbooked: Decimal,
    deals: DealCursor,
    /// What stood on the assets this venue no longer reads.
    left: left::LeftViews,
    malformed_lines: usize,
    silence: Silence,
    recon: Reconciling,
}

/// The book against the broker's snapshots (`quantick_trading::reconcile`).
#[derive(Debug, Default)]
struct Reconciling {
    /// The own net position from the deals alone, set from the first state.
    booked: Decimal,
    /// The same without what the trader acknowledged: whether deals explain
    /// the position listed.
    proof: proof::Proof,
    /// That position with the entry price the deals gave it: what a closing
    /// deal is priced from, whatever the snapshot shows by then.
    made: Option<Position>,
    persisting: Persisting,
    unreconciled: Vec<Mismatch>,
    /// Acknowledged mismatches, whole: a change in their numbers unacks them.
    acked: Vec<Mismatch>,
    /// Own positions held this session, with their last open price: a close
    /// deal arriving after its position left the snapshot is still ours.
    held: BTreeMap<u64, Decimal>,
    /// What the deals read filled, by order ticket: broker-wide numbers, so
    /// kept across assets and logins.
    filled: BTreeMap<u64, Decimal>,
    /// The last state was not compared.
    paused: bool,
    revision: u64,
    /// Own exposure on other symbols, as the last state reported it.
    elsewhere: Vec<OwnElsewhere>,
    /// The bridge could not list the account in the last state.
    elsewhere_unknown: bool,
    /// It names no account because its lists could not be read.
    lists_unread: bool,
    /// The symbols of the last list the bridge could make.
    listed: BTreeSet<String>,
}

/// The kill switch as this side holds it (`kill.rs`).
#[derive(Debug, Default)]
struct KillSwitch {
    /// The accounts it is for, as pressed here or named by the bridge.
    accounts: Vec<AccountName>,
    /// Pressed before any account was seen: it is for the first to log in.
    first_login: bool,
    /// The bridge keeps a halt to its accounts.
    by_account: bool,
    /// The bridge's latch in the last state.
    bridge: bool,
    /// That latch is for the account the state was of.
    held_here: bool,
    /// Latched by a halt, a state or a refusal; cleared by a state after an answered resume.
    latched: bool,
    /// The resume the bridge answered as cleared since the last halt.
    resume_answered: Option<u64>,
    /// Why it refused the last resume.
    kept: Option<String>,
    /// The last halt's request number: an older resume's answer is stale.
    halted_from: u64,
    /// The bridge's answer to the last halt: whether it wrote its halt file.
    durable: Option<bool>,
    /// The account the bridge sweeps with something still open, and since when.
    open_since: Option<(AccountName, i64)>,
}

/// How long the bridge has said nothing, counted only from times handed in.
#[derive(Debug, Default)]
struct Silence {
    /// A line arrived since the clock last looked.
    heard: bool,
    /// When the clock last saw the bridge alive.
    alive_at: Option<i64>,
    /// The link was declared lost for its silence, its socket still open.
    stalled: bool,
    /// The last time handed in.
    clock: Option<i64>,
}

/// The last print the venue was shown.
#[derive(Debug, Default)]
struct Mark {
    price: Option<Decimal>,
    ms: i64,
    agg_id: u64,
}

/// Own orders and the broker tickets they go by, both ways.
#[derive(Debug, Default)]
struct Tickets {
    by_id: BTreeMap<OrderId, u64>,
    by_ticket: BTreeMap<u64, OrderId>,
    /// Orders the broker has confirmed holding.
    acked: BTreeSet<OrderId>,
    /// Own orders that stopped working here (filled, cancelled, refused).
    /// A snapshot taken a moment before the broker removed one must not
    /// bring it back.
    retired: BTreeSet<OrderId>,
    /// Tickets adopted after the first state: the book never expects them.
    adopted: BTreeSet<u64>,
    /// Orders this session sent, so their first size is known.
    sent: BTreeSet<OrderId>,
    /// What the deals read so far leave of an order: of the size sent, or of
    /// the size last listed.
    left: BTreeMap<OrderId, Decimal>,
}

impl Tickets {
    fn bind(&mut self, id: OrderId, ticket: u64) {
        self.by_id.insert(id, ticket);
        self.by_ticket.insert(ticket, id);
        self.acked.insert(id);
    }

    fn ticket(&self, id: OrderId) -> Option<u64> {
        self.by_id.get(&id).copied()
    }

    fn order(&self, ticket: u64) -> Option<OrderId> {
        self.by_ticket.get(&ticket).copied()
    }
}

/// Which deals have been turned into events already.
#[derive(Debug, Default)]
struct DealCursor {
    seen: BTreeSet<u64>,
    /// The first logged-in state's deals are history from before this session
    /// and produce no events; after it, every unseen deal is news.
    baselined: bool,
    /// The first state's own position did not read: what the deals make is
    /// compared with the broker only from a state that reads on.
    unbased: bool,
    /// The bridge has pushed a state since it was last told what to watch: a
    /// deal it sent then is not sent again.
    pushed: bool,
    /// The bridge is to push its whole window again.
    reread: Option<Reread>,
    /// A re-read ended and its first state has not come yet.
    relisted: bool,
}

impl BrokerCore {
    #[must_use]
    pub fn new(config: BrokerConfig) -> Self {
        Self {
            config,
            link: LinkState::NeverConnected,
            incompatible: false,
            instance: None,
            account: None,
            known_account: None,
            mode_unread: false,
            modes: quantick_trading::ModesRead::default(),
            has_state: false,
            state_reads: 0,
            mark: Mark::default(),
            next_order: 1,
            next_request: 1,
            working: Vec::new(),
            entries: Vec::new(),
            book: Book::off_tape(),
            position_ticket: None,
            foreign: ForeignExposure::default(),
            kill: KillSwitch::default(),
            ids: Tickets::default(),
            changing: BTreeSet::new(),
            cancel_on_ack: BTreeMap::new(),
            stops_pending: None,
            requests: BTreeMap::new(),
            outbox: Vec::new(),
            closing: BTreeMap::new(),
            close_tickets: BTreeSet::new(),
            exit: None,
            unsent: BTreeMap::new(),
            stopless: BTreeSet::new(),
            loose: exit::Loose::default(),
            closes: BTreeMap::new(),
            nameless: false,
            doubts: DoubtLedger::default(),
            torn: false,
            torn_by: Decimal::ZERO,
            torn_since: None,
            unbooked: Decimal::ZERO,
            deals: DealCursor::default(),
            left: BTreeMap::new(),
            malformed_lines: 0,
            silence: Silence::default(),
            recon: Reconciling::default(),
        }
    }

    // --- gates ------------------------------------------------------------

    /// Why no command can reach the broker right now, if one cannot.
    #[must_use]
    pub fn write_block(&self) -> Option<&'static str> {
        if self.incompatible {
            return Some(INCOMPATIBLE);
        }
        if self.link != LinkState::Up {
            return Some(LINK_DOWN);
        }
        if !self.has_state {
            return Some(NO_STATE);
        }
        match &self.account {
            None if self.recon.lists_unread => Some(LISTS_UNREAD),
            None => Some(NO_ACCOUNT),
            Some(account) if !account.margin_mode.nets() => Some(NOT_NETTING),
            Some(_) => self.silence.clock.is_none().then_some(NO_CLOCK),
        }
    }

    /// Why a new entry would be refused right now, if it would: everything
    /// [`Self::write_block`] says, plus another program's exposure on the
    /// symbol, which a netting account would merge an entry into, and an own
    /// order that may be live unseen.
    #[must_use]
    pub fn entry_block(&self) -> Option<&'static str> {
        self.write_block()
            .or_else(|| self.position_unknown().then_some(POSITION_UNKNOWN))
            .or_else(|| (!self.foreign.is_empty()).then_some(FOREIGN_EXPOSURE))
            .or_else(|| self.deals.reread.is_some().then_some(READING_AGAIN))
            .or_else(|| self.account_unread().then_some(ACCOUNT_UNREAD))
            .or_else(|| self.exit_waits().then_some(EXIT_WAITS))
            .or_else(|| self.in_doubt().next().map(|_| ORDER_IN_DOUBT))
            .or_else(|| self.unreconciled_unacked().then_some(UNRECONCILED))
            .or_else(|| self.mode_unread.then_some(MODE_UNREAD))
    }

    /// Whether the last state could not say what is open elsewhere: the
    /// account is then unreconciled, never flat.
    #[must_use]
    pub fn account_unread(&self) -> bool {
        self.recon.elsewhere_unknown || self.recon.elsewhere.iter().any(|l| l.net_volume.is_none())
    }

    fn blocked(sentence: &'static str) -> Vec<VenueEvent> {
        vec![VenueEvent::Rejected(RejectReason::Blocked(sentence))]
    }

    // --- writes -----------------------------------------------------------

    /// Why `intent` is not sent now, if it is not.
    fn submit_refusal(&self, intent: &OrderIntent) -> Option<RejectReason> {
        if self.kill.latched {
            return Some(RejectReason::KillHalted);
        }
        if let Some(sentence) = self.entry_block() {
            return Some(RejectReason::Blocked(sentence));
        }
        if intent.quantity <= Decimal::ZERO {
            return Some(RejectReason::QuantityNotPositive);
        }
        if intent.price.is_some_and(|price| price <= Decimal::ZERO) || not_a_price(&intent.bracket)
        {
            return Some(RejectReason::PriceNotPositive);
        }
        let blocked = if intent.bracket.is_laddered() {
            NO_LADDER
        } else if intent.cancel_at.is_some() {
            NO_CANCEL_AT
        } else if intent.flat_only {
            NO_FLAT_ONLY
        } else {
            return None;
        };
        Some(RejectReason::Blocked(blocked))
    }

    pub fn submit(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        if let Some(reason) = self.submit_refusal(&intent) {
            return vec![VenueEvent::Rejected(reason)];
        }
        let id = OrderId(self.next_order);
        self.next_order = self.next_order.saturating_add(1);
        let order = Order {
            id,
            side: intent.side,
            kind: intent.kind,
            price: intent.price,
            quantity: intent.quantity,
            bracket: intent.bracket,
            cancel_at: None,
            flat_only: false,
            placed_ms: self.mark.ms,
            role: OrderRole::Entry,
            oco: None,
            reduce_only: false,
            origin: None,
        };
        let kind = match intent.kind {
            EntryKind::Market => "market",
            EntryKind::Limit => "limit",
            EntryKind::Stop => "stop",
        };
        self.note_sent(&order, self.request_id(self.next_request));
        self.queue(
            Pending::Submit(id),
            &Request::Submit {
                symbol: self.config.symbol.clone(),
                side: intent.side,
                kind,
                volume: intent.quantity,
                price: intent.price,
                sl: intent.bracket.stop_loss(),
                tp: intent.bracket.take_profit(),
            },
        );
        self.ids.sent.insert(id);
        self.ids.left.insert(id, intent.quantity);
        if intent.rests() {
            self.working.push(order.clone());
        } else {
            self.entries.push(order.clone());
        }
        vec![VenueEvent::Placed(order)]
    }

    pub fn amend_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        if price <= Decimal::ZERO {
            return vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)];
        }
        if self.kill.latched && (self.working.iter()).any(|o| o.id == id && o.price != Some(price))
        {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        self.change_order(id, |order| order.price = Some(price))
    }

    pub fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        if bracket.is_laddered() {
            return Self::blocked(NO_LADDER);
        }
        if not_a_price(&bracket) {
            return vec![VenueEvent::Rejected(RejectReason::PriceNotPositive)];
        }
        if self.kill.latched && self.loosens(target, &bracket) {
            return vec![VenueEvent::Rejected(RejectReason::KillHalted)];
        }
        match target {
            BracketTarget::Order(id) => self.change_order(id, |order| order.bracket = bracket),
            BracketTarget::Position => self.change_position_stops(bracket),
        }
    }

    /// Whether `bracket` moves a held stop away from the price or removes
    /// it: what the bridge refuses while its kill switch is latched.
    fn loosens(&self, target: BracketTarget, bracket: &Bracket) -> bool {
        let held = match target {
            BracketTarget::Order(id) => (self.working.iter())
                .find(|order| order.id == id)
                .map(|order| (order.side, order.bracket.stop_loss())),
            BracketTarget::Position => {
                (self.book.position()).map(|open| (open.side, open.stop_loss))
            }
        };
        held.is_some_and(|(side, held)| bracket.loosens_stop(side, held))
    }

    /// Change a working order here first, then ask the broker to agree.
    fn change_order(&mut self, id: OrderId, change: impl FnOnce(&mut Order)) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        let Some(index) = self.working.iter().position(|order| order.id == id) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        let Some(ticket) = self.ids.ticket(id) else {
            return Self::blocked(NOT_ACKNOWLEDGED);
        };
        if self.changing.contains(&id) {
            return Self::blocked(CHANGE_PENDING);
        }
        let previous = self.working[index].clone();
        let order = &mut self.working[index];
        change(order);
        let (Some(price), changed) = (order.price, order.clone()) else {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        };
        self.queue(
            Pending::Modify {
                id,
                previous: Box::new(previous),
            },
            &Request::Modify {
                order: ticket,
                price,
                sl: changed.bracket.stop_loss(),
                tp: changed.bracket.take_profit(),
            },
        );
        self.changing.insert(id);
        vec![VenueEvent::Updated(changed)]
    }

    fn change_position_stops(&mut self, bracket: Bracket) -> Vec<VenueEvent> {
        if self.position_unknown() {
            return Self::blocked(POSITION_UNKNOWN);
        }
        let (Some(position), Some(ticket)) = (self.book.position_mut(), self.position_ticket)
        else {
            return vec![VenueEvent::Rejected(RejectReason::NoPosition)];
        };
        if self.stops_pending == Some(ticket) {
            return Self::blocked(STOPS_PENDING);
        }
        let previous = (position.stop_loss, position.take_profit);
        position.stop_loss = bracket.stop_loss();
        position.take_profit = bracket.take_profit();
        self.stops_pending = Some(ticket);
        self.queue(
            Pending::PositionStops {
                of: ticket,
                previous,
            },
            &Request::PositionStops {
                symbol: self.config.symbol.clone(),
                position: ticket,
                sl: bracket.stop_loss(),
                tp: bracket.take_profit(),
            },
        );
        vec![VenueEvent::BracketSet {
            stop_loss: bracket.stop_loss(),
            take_profit: bracket.take_profit(),
        }]
    }

    pub fn cancel(&mut self, id: OrderId) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        if !self.working.iter().any(|order| order.id == id) {
            return vec![VenueEvent::Rejected(RejectReason::UnknownOrder(id))];
        }
        self.cancel_working(id, CancelReason::User);
        Vec::new()
    }

    /// Ask the broker to remove an own order now, or as soon as it has a
    /// ticket to remove it by.
    fn cancel_working(&mut self, id: OrderId, reason: CancelReason) {
        if reason == CancelReason::Flatten {
            self.stops_go();
        }
        match self.ids.ticket(id) {
            Some(ticket) => self.queue(
                Pending::Cancel { id, reason },
                &Request::Cancel { order: ticket },
            ),
            None => {
                self.cancel_on_ack.insert(id, reason);
            }
        }
    }

    /// Close some or all of the position. Sized against what earlier closes
    /// still take off, unanswered or accepted and unfilled: on a netting
    /// account a close for more than is open would open the other way. With
    /// anything else unsettled, closing all may take two steps ([`exit`]).
    pub fn close(&mut self, amount: CloseAmount) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        if self.position_unknown() {
            // It has no size to close by; a flatten needs none.
            return Self::blocked(POSITION_UNKNOWN);
        }
        let (Some(open), Some(ticket)) = (self.book.position(), self.position_ticket) else {
            return vec![VenueEvent::Rejected(RejectReason::NoPosition)];
        };
        let side = open.side.opposite();
        let available = self.free_to_close(open);
        // Earlier closes of this position only make this one smaller.
        let others = self.torn
            || self
                .unsettled()
                .any(|sent| !sent.close || sent.side != side);
        let waits = self.exit_waits() && !self.sweeps_here();
        if waits || (amount == CloseAmount::All && others) {
            return self.exit_in_parts();
        }
        if available <= Decimal::ZERO {
            return Self::blocked(if others { ORDER_CROSSES } else { CLOSE_PENDING });
        }
        let volume = match amount {
            CloseAmount::All => available,
            CloseAmount::Partial(quantity) if quantity <= Decimal::ZERO => {
                return vec![VenueEvent::Rejected(RejectReason::QuantityNotPositive)];
            }
            CloseAmount::Partial(quantity) => quantity.min(available),
        };
        self.send_close(ticket, side, volume);
        self.say_if_changing()
    }

    fn send_close(&mut self, position: u64, side: Side, volume: Decimal) {
        let of = self.view_key();
        self.note_close(position, side, volume, of.clone());
        self.queue(
            Pending::Close { side, volume, of },
            &Request::Close { position, volume },
        );
    }

    pub fn flatten(&mut self) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        self.cancel_resting();
        if self.exit_must_wait() {
            let events = self.exit_in_parts();
            self.exit_takes_orders();
            if let Some(exit) = &mut self.exit {
                (exit.by_hand, exit.hand, exit.over) = (false, None, None);
            }
            return events;
        }
        self.close_whatever_is_open()
    }

    /// Latch the kill switch here at once and ask the bridge to latch its own. The bridge
    /// sweeps own exposure on every symbol, so nothing is cancelled or closed from this
    /// side; a link that is down is asked when it is back.
    pub fn halt(&mut self) -> Vec<VenueEvent> {
        self.kill.latched = true;
        self.kill.kept = None;
        if self.kill.resume_answered.take().is_some() {
            // Cleared, only no state said so yet: those accounts are not meant.
            self.kill.accounts.clear();
            self.kill.first_login = false;
        }
        self.kill.halted_from = self.next_request;
        match self.known_account.as_ref().map(kill::name_of) {
            Some(on_screen) => self.halt_covers(on_screen),
            None => self.kill.first_login = true,
        }
        self.doubt_exit(); // the sweep changes the position too
        if self.link == LinkState::Up {
            self.ask_halt_again();
        }
        Vec::new()
    }

    /// Ask the bridge to clear its kill switch. This side stays latched
    /// until the bridge has answered and a state after that says it is clear.
    pub fn resume(&mut self) -> Vec<VenueEvent> {
        if let Some(sentence) = self.write_block() {
            return Self::blocked(sentence);
        }
        self.kill.kept = None;
        self.queue(Pending::Resume, &Request::Resume);
        Vec::new()
    }

    /// Whether the kill switch is latched as this side holds it.
    #[must_use]
    pub fn halted(&self) -> bool {
        self.kill.latched
    }

    /// The chart's timeline is gone; the broker's account is not. Nothing is
    /// closed or cancelled, and the event says so.
    pub fn reset(&mut self) -> Vec<VenueEvent> {
        self.mark.price = None;
        vec![self.left_open()]
    }

    fn left_open(&self) -> VenueEvent {
        VenueEvent::Notice(VenueNotice::ResetLeftOpen {
            working: self.working.len(),
            position: self.may_be_open(),
        })
    }

    /// Trade and read another symbol. What rests on the old one stays at the
    /// broker, untouched, and the event says so.
    pub fn set_symbol(&mut self, symbol: &str) -> Vec<VenueEvent> {
        if symbol == self.config.symbol {
            return Vec::new();
        }
        let mut events = vec![self.left_open()];
        self.drop_exit(&mut events);
        self.forget_symbol_view();
        self.config.symbol = symbol.to_owned();
        self.ask_view();
        self.mark.price = None;
        if self.link == LinkState::Up {
            self.queue(
                Pending::Watch,
                &Request::Watch {
                    symbol: symbol.to_owned(),
                },
            );
        }
        events.extend(self.say_uncounted());
        events
    }

    /// Drop everything known about orders and the position on this symbol,
    /// but what [`Self::recall_view`] takes back on return.
    /// Unanswered requests stay: their replies still arrive, and find
    /// nothing left to act on.
    fn forget_symbol_view(&mut self) {
        self.remember_view();
        self.working.clear();
        self.entries.clear();
        self.book.set_position(None);
        self.position_ticket = None;
        self.foreign = ForeignExposure::default();
        self.ids = Tickets::default();
        self.changing.clear();
        self.cancel_on_ack.clear();
        self.stops_pending = None;
        self.closing.clear();
        self.close_tickets.clear();
        self.forget_unsettled();
        self.deals = DealCursor::default();
        self.has_state = false;
        self.recon.revision += 1;
        // `booked` restarts at the next first state, or comes back with a kept
        // view; `elsewhere` is account-wide.
        self.recon.persisting = Persisting::default();
        self.recon.unreconciled.clear();
        self.recon.acked.clear();
        self.recon.held.clear();
        self.recon.made = None;
        self.recon.proof = proof::Proof::default();
    }

    /// The time, handed in by a caller that owns a clock, once a frame or so.
    /// A link up and silent for [`STALE_AFTER_MS`] is declared lost, once,
    /// and every request still unanswered is given up on: the bridge behind
    /// the silent socket may still wake, but it refuses each of them as
    /// expired (see [`Self::expiry`]).
    pub fn on_clock(&mut self, now_ms: i64) -> Vec<VenueEvent> {
        self.silence.clock = Some(now_ms);
        self.note_unclosed(now_ms);
        if self.link != LinkState::Up {
            self.silence.alive_at = None;
            return Vec::new();
        }
        let heard = std::mem::take(&mut self.silence.heard);
        let alive_at = match self.silence.alive_at {
            Some(at) if !heard => at,
            _ => {
                self.silence.alive_at = Some(now_ms);
                return self.give_up(now_ms);
            }
        };
        if now_ms.saturating_sub(alive_at) < STALE_AFTER_MS {
            return self.give_up(now_ms);
        }
        self.link = LinkState::Lost;
        self.has_state = false;
        self.count_absent_anew();
        self.silence = Silence {
            stalled: true,
            clock: Some(now_ms),
            ..Silence::default()
        };
        let mut events = vec![VenueEvent::Notice(VenueNotice::LinkLost)];
        self.abandon_unanswered(&mut events);
        events
    }

    /// The time alone: what a request sent next expires by ([`Self::expiry`]).
    /// Only [`Self::on_clock`] starts the clock; until then writes stay
    /// refused ([`NO_CLOCK`]).
    pub fn tell_time(&mut self, now_ms: i64) {
        if let Some(clock) = &mut self.silence.clock {
            *clock = now_ms;
        }
    }

    /// When a request sent now stops being waited for: the earliest moment
    /// [`Self::on_clock`] could declare the link lost if the bridge says
    /// nothing more. Heard since the clock last read, it is alive from that
    /// reading on; otherwise from when the clock last saw it alive.
    fn expiry(&self) -> Option<i64> {
        let now = self.silence.clock?;
        let alive = if self.silence.heard {
            now
        } else {
            self.silence.alive_at.unwrap_or(now)
        };
        Some(alive.saturating_add(STALE_AFTER_MS))
    }

    /// A request's id, and the comment the broker keeps on its order.
    fn request_id(&self, number: u64) -> String {
        format!("{}-{number}", self.config.session_tag)
    }

    /// The request of this session that `id`, or a comment, names.
    fn request_number(&self, id: &str) -> Option<u64> {
        let number = id.strip_prefix(self.config.session_tag.as_str())?;
        number.strip_prefix('-')?.parse().ok()
    }

    /// Whether a refusal of `request` leaves a position the trader believes
    /// closed or protected. A new or changed order does when it is against what
    /// is open, and when that cannot be told: the position not read, or an order
    /// on its way that this one would be against.
    fn is_exit(&self, pending: &Pending, request: &Request) -> bool {
        let side = match (pending, request) {
            // Its stop protects what it filled.
            (Pending::Modify { previous, .. }, Request::Modify { order, sl, .. })
                if *sl != previous.bracket.stop_loss() && self.recon.filled.contains_key(order) =>
            {
                return true;
            }
            (Pending::Modify { previous, .. }, _) => previous.side,
            (_, Request::Submit { side, .. }) => *side,
            _ => return true,
        };
        let against = |of: Side| of != side;
        self.torn
            || self.position_unknown()
            || (self.book.position()).is_some_and(|open| against(open.side))
            || (self.unsettled()).any(|sent| !sent.close && against(sent.side))
    }

    fn queue(&mut self, pending: Pending, request: &Request) {
        let made_for = self.known_account.as_ref().map(kill::name_of);
        let exit = self.is_exit(&pending, request);
        let number = self.next_request;
        self.next_request = self.next_request.saturating_add(1);
        let id = self.request_id(number);
        let line = request.encode(
            &id,
            Stamp {
                magic: self.config.magic,
                deviation_points: self.config.deviation_points,
                expires_ms: self.expiry(),
                account: made_for.as_ref(),
                exit,
            },
        );
        self.outbox.push(line.clone());
        let sent = self.silence.clock;
        let request = Unanswered {
            pending,
            line,
            sent,
            asked_again: false,
            made_for,
            exit,
        };
        self.requests.insert(number, request);
    }

    /// Request lines waiting for the link, oldest first.
    pub fn take_outbox(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbox)
    }

    // --- the market -------------------------------------------------------

    pub fn seed(&mut self, trade: &Trade) {
        self.mark = Mark {
            price: Some(trade.price),
            ms: trade.timestamp_ms,
            agg_id: trade.agg_id,
        };
        self.book.observe(trade.price);
    }

    // --- reads ------------------------------------------------------------

    #[must_use]
    pub fn mark_price(&self) -> Option<Decimal> {
        self.mark.price
    }

    #[must_use]
    pub fn mark_timestamp_ms(&self) -> Option<i64> {
        self.mark.price.map(|_| self.mark.ms)
    }

    /// Whether the last state listed an own position that did not read: its
    /// ticket is known and nothing else of it.
    #[must_use]
    pub fn position_unknown(&self) -> bool {
        self.position_ticket.is_some() && self.book.position().is_none()
    }

    /// See [`quantick_trading::BrokerVenue::position_proven`].
    #[must_use]
    pub fn position_proven(&self) -> bool {
        self.is_read()
            && self.deals.baselined
            && !self.deals.unbased
            && !self.torn
            && !self.position_unknown()
            && self.recon.proof.holds(self.shown_net())
    }

    fn may_be_open(&self) -> bool {
        self.book.position().is_some() || self.position_unknown()
    }

    /// The position and the round trips booked from the broker's deals.
    #[must_use]
    pub fn book(&self) -> &Book {
        &self.book
    }

    #[must_use]
    pub fn working_orders(&self) -> &[Order] {
        &self.working
    }

    /// Everything unsettled ([`exit`]), a fill only half read, and an exit
    /// still waiting.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.unsettled().count() + usize::from(self.torn) + usize::from(self.exit_waits())
    }

    /// Closes the bridge has not answered, accepted ones not filled, and the
    /// rest of an exit still waiting.
    #[must_use]
    pub fn closes_in_flight(&self) -> usize {
        let filled = self.closing.values().filter(|close| close.filled).count();
        let closes = self.unsettled().filter(|sent| sent.close).count();
        closes.saturating_sub(filled) + usize::from(self.exit_waits())
    }

    /// Whether the last state applied is of the account logged in now, on this
    /// symbol and link, its deals included.
    #[must_use]
    pub fn is_read(&self) -> bool {
        let read = self.deals.reread.is_none() && !self.deals.relisted;
        read && self.has_state && self.account.is_some()
    }

    /// States of the watched symbol read so far.
    #[must_use]
    pub fn state_reads(&self) -> u64 {
        self.state_reads
    }

    pub fn in_flight_entries(&self, out: &mut Vec<OrderId>) {
        out.extend(self.entries.iter().map(|order| order.id));
    }

    /// The in-flight entry `id`, while the terminal has not answered it.
    #[must_use]
    pub fn in_flight_entry(&self, id: OrderId) -> Option<&Order> {
        self.entries.iter().find(|order| order.id == id)
    }

    /// The broker's ticket for an own order, once it has one.
    #[must_use]
    pub fn ticket(&self, id: OrderId) -> Option<u64> {
        self.ids.ticket(id)
    }

    /// Whether the broker holds this order exactly as shown: it has a
    /// ticket and no change to it is still unanswered. A surface draws
    /// anything else as provisional.
    #[must_use]
    pub fn is_acknowledged(&self, id: OrderId) -> bool {
        self.ids.acked.contains(&id) && !self.changing.contains(&id)
    }

    /// The price a change of order `id` asks for, until it is answered.
    #[must_use]
    pub fn wanted_price(&self, id: OrderId) -> Option<Decimal> {
        let mut sent = (self.requests.values()).filter(|_| self.changing.contains(&id));
        let was = sent.find_map(|sent| match &sent.pending {
            Pending::Modify { id: of, previous } if *of == id => Some(previous.price),
            _ => None,
        })?;
        let now = self.working.iter().find(|order| order.id == id)?.price;
        now.filter(|_| now != was)
    }

    /// The stop and the target of the position that a change on its way asks for.
    #[must_use]
    pub fn wanted_levels(&self) -> Bracket {
        let mut sent = self
            .requests
            .values()
            .filter(|_| !self.position_stops_acknowledged());
        let was = sent.find_map(|sent| match sent.pending {
            Pending::PositionStops { of, previous } if Some(of) == self.position_ticket => {
                Some(previous)
            }
            _ => None,
        });
        let (Some((stop, target)), Some(open)) = (was, self.book.position()) else {
            return Bracket::none();
        };
        Bracket::whole(
            open.stop_loss.filter(|_| open.stop_loss != stop),
            open.take_profit.filter(|_| open.take_profit != target),
        )
    }

    /// Whether the position's protective prices are the broker's, rather
    /// than a change still on its way there.
    #[must_use]
    pub fn position_stops_acknowledged(&self) -> bool {
        self.stops_pending.is_none() || self.stops_pending != self.position_ticket
    }

    /// The broker's ticket for the open position.
    #[must_use]
    pub fn position_ticket(&self) -> Option<u64> {
        self.position_ticket
    }

    #[must_use]
    pub fn account(&self) -> Option<&AccountFacts> {
        self.account.as_ref()
    }

    #[must_use]
    pub fn link_state(&self) -> LinkState {
        self.link
    }

    /// Whether the reads are the last known state rather than the current
    /// one: the link is down, or it came up and no state has arrived since.
    #[must_use]
    pub fn is_stale(&self) -> bool {
        self.link != LinkState::Up || !self.has_state
    }

    #[must_use]
    pub fn foreign_exposure(&self) -> &ForeignExposure {
        &self.foreign
    }

    /// Whether the bridge's own kill switch was latched in the last state.
    #[must_use]
    pub fn bridge_halted(&self) -> bool {
        self.kill.bridge
    }

    /// The bridge's kill switch as it last said: latched, durable, and
    /// whether it knew what is open on other symbols.
    #[must_use]
    pub fn kill_bridge(&self) -> quantick_trading::broker::KillBridge {
        quantick_trading::broker::KillBridge {
            halted: self.kill.latched,
            confirmed: self.kill.bridge,
            durable: self.kill.durable,
            own_elsewhere_unknown: self.recon.elsewhere_unknown,
            accounts: self.halted_accounts(),
            note: self.halt_note(),
            held_here: self.account.is_some() && self.kill.held_here,
            open_elsewhere: self.open_elsewhere(),
            late: self.kill.latched && self.sweep_late(),
            kept: self.kill.kept.clone(),
        }
    }

    /// Own exposure on other symbols, as the last state reported it.
    #[must_use]
    pub fn own_elsewhere(&self) -> &[OwnElsewhere] {
        &self.recon.elsewhere
    }

    /// Where the broker and the book disagreed in two states in a row, as of
    /// the last state that could be compared. Never patched into the book.
    #[must_use]
    pub fn unreconciled(&self) -> &[Mismatch] {
        &self.recon.unreconciled
    }

    pub fn reconcile_report(&self) -> ReconcileReport {
        let doubted = self.in_doubt().chain(&self.recon.unreconciled);
        ReconcileReport {
            mismatches: doubted.cloned().chain(self.unsent_exits()).collect(),
            acked: self.recon.acked.clone(),
            account_unread: self.account_unread(),
            paused: self.recon.paused,
            revision: self.recon.revision,
        }
    }

    /// The trader's ack of the mismatches `revision` showed; a position's
    /// re-bases by its delta. The orders in doubt are [`Self::ack_doubts`]'s.
    pub fn ack_reconcile(&mut self, revision: u64) -> Result<(), &'static str> {
        let report = self.reconcile_report();
        report.ack_block(revision).map_or(Ok(()), Err)?;
        let fresh: Vec<_> = (report.unacked().filter(|m| !m.is_doubt()).cloned()).collect();
        let mut deltas = fresh.iter().filter_map(Mismatch::delta).peekable();
        let moved = deltas.peek().is_some();
        if moved {
            self.recon.made = self.book.position().cloned();
        }
        self.recon.booked += deltas.sum::<Decimal>();
        if moved {
            self.recon.proof.accept(self.shown_net());
        }
        if fresh.iter().any(Mismatch::is_unsent) {
            self.unsent.clear();
            self.recon.revision += 1;
        }
        self.recon.acked.extend(fresh);
        self.recon.acked.retain(|mismatch| !mismatch.is_unsent());
        Ok(())
    }

    /// Whether a mismatch is unacknowledged, or changed since its ack.
    #[must_use]
    pub fn unreconciled_unacked(&self) -> bool {
        (self.reconcile_report().unacked()).any(|mismatch| !mismatch.is_unsent())
    }

    /// Whether the last state could not say what is open elsewhere.
    #[must_use]
    pub fn own_elsewhere_unknown(&self) -> bool {
        self.recon.elsewhere_unknown
    }

    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.config.symbol
    }

    #[must_use]
    pub fn config(&self) -> &BrokerConfig {
        &self.config
    }

    /// Lines from the bridge this side could not read, this session.
    #[must_use]
    pub fn malformed_lines(&self) -> usize {
        self.malformed_lines
    }
}

/// Bought positive, sold negative.
fn signed(side: Side, quantity: Decimal) -> Decimal {
    match side {
        Side::Buy => quantity,
        Side::Sell => -quantity,
    }
}

fn net_of(position: Option<&Position>) -> Decimal {
    position.map_or(Decimal::ZERO, |open| signed(open.side, open.quantity))
}

/// Whether `bracket` asks for a level of zero or less: to MetaTrader zero is
/// "no stop", never a price.
fn not_a_price(bracket: &Bracket) -> bool {
    let mut levels = (bracket.parts()).flat_map(|part| [part.stop_loss, part.take_profit]);
    levels.any(|level| level.is_some_and(|level| level <= Decimal::ZERO))
}
