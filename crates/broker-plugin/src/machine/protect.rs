//! The protective set: the stop and the target of the open position.
//!
//! [`Want`] holds the levels wanted on a contract, the rows of `orders` what became of
//! the orders sent for them. At most one set exists: a new one leaves only when each
//! order of the earlier one is final or acknowledged, under new ids.
//!
//! A stop or a target that a hand adds beside the other one leaves alone, and the other
//! stays as it is. Nothing links the two at the broker then ([`Want::apart`]), so the
//! core cancels one as soon as the other closed the position. A restart keeps only the
//! ids, so they say it: the target sent with a stop is numbered right after it, and one
//! added beside a stop never is. A set taken over from other ids counts as not linked.
//!
//! `due` says that a set is owed. An entry's first fill, a size that no longer fits, or
//! a hand makes it so; the set that leaves, or a flatten, ends it. A refusal, a silence
//! or a set the broker ended owes nothing: that is said, and waits for a hand.
//!
//! While the session is told to end nothing leaves: a hand is refused, and a set that
//! is owed goes in the next session.
//!
//! To change the size, the old set is cancelled first, its target before its stop. It
//! stays while an entry still fills and until a close is finished. One that is on the
//! wrong side, or left with nothing open, goes at once, but the venue has
//! [`CORRECTS_MS`] to correct a pair by itself.

use quantick_engine::Side;
use quantick_plugin_protocol::{self as wire, HostToPluginMsg, ProtectPlace, StopStyle};
use quantick_trading::reconcile::ORDER_IN_DOUBT;
use quantick_trading::{
    Bracket, BracketTarget, OrderId, OrderIntent, RejectReason, VenueEvent, VenueRequest, VenueText,
};
use rust_decimal::{Decimal, RoundingStrategy};

use super::bare::NO_STOP_ORDER;
use super::orders::{Stage, Tracked, wire_side};
use super::{
    LINK_DOWN, NO_BRACKET, NO_STATE, NOT_NETTING, NOT_VALID, POSITION_UNKNOWN, PluginCore, WAIT_MS,
    is_past,
};

pub const NO_LADDER: &str =
    "this venue carries one stop and one target for the whole position - no exit in parts";
pub const NO_PAIR: &str =
    "the plugin's broker cannot link a stop to a target, and both could fill - use one of the two";
pub const NO_TICK: &str = "the broker's stop needs a limit price, and the contract's price step or the configured offset is missing - no stop can be sent";
pub const NO_MOVE: &str = "the stop and target at the broker are not one of each for this position - nothing was sent, press Flatten, or change them at the broker's own terminal";
pub const PAIR_APART: &str = "the stop and target are not linked at the broker: keep quantick open until the position is closed";
pub const PAIR_ENDS: &str = "the stop or target that is left has no position to close, and the broker does not link it to the other one - its cancel was sent";
pub const NO_LEVELS: &str = "no stop or target is known for this position, so there is none to set again - set one by its price";
pub const SET_WAITS: &str =
    "an exit is not finished yet - set the stop once the position was read after it";
pub const CANCEL_STUCK: &str = "nothing was sent: the cancel of a stop or target here was refused or got no answer - press Flatten, or cancel it at the broker's own terminal";
pub const SET_ENDING: &str = "the session with the execution plugin is ending - nothing was sent, set the stop or target again once the link is back";
pub const STOP_COMING: &str = "the stop is on its way, not confirmed yet";
pub const NO_STOP: &str =
    "THIS POSITION HAS NO CONFIRMED STOP - set one, close it, or check the broker's own terminal";
pub const STOP_TRIGGERED: &str =
    "the stop triggered and has not filled - the position is still open";
pub const STOP_SIZE: &str = "the stop at the broker covers less than the open position";
pub const STOP_LEFT: &str = "a stop or target may still rest at the broker with no open position known, and IT CAN OPEN ONE - if it stays, press Flatten, or cancel it at the broker's own terminal";
pub const STOP_OVER: &str = "the stop or target at the broker is larger than the open position, and WHAT IS OVER CAN OPEN ONE THE OTHER WAY - if it stays, press Flatten, or cancel it at the broker's own terminal";
pub const STOP_WRONG: &str = "a stop or target of an earlier position still rests at the broker: it does not protect this one, and IT CAN ADD TO IT - if it stays, press Flatten, or cancel it at the broker's own terminal";
pub const STOP_BEHIND: &str = "the chart left a contract where a stop or target rests beside an order that may close the position: after that, IT CAN OPEN ONE - show that contract again, or check the broker's own terminal";
pub const STOP_TURNED: &str =
    "THE POSITION TURNED, and its old stop does not protect it - set a new one, or close it";
pub const STOP_AWAY: &str = "the stop on the contract this chart left is not confirmed, and nothing is sent for it until a chart shows it again";

/// How long the venue may correct a pair of which one order filled, and how long
/// something is wrong with the stop before it is said.
const CORRECTS_MS: i64 = 2_000;

impl Want {
    pub(super) fn wants_a_stop_for(&self, side: Side) -> bool {
        self.stop.is_some() && self.side == side
    }

    pub(super) fn is_due(&self) -> bool {
        self.due
    }

    pub(super) fn has_levels(&self) -> bool {
        self.stop.is_some() || self.target.is_some()
    }
}

/// The levels wanted on one contract of the account named.
#[derive(Debug, Clone)]
pub(super) struct Want {
    /// Of the position they protect.
    side: Side,
    stop: Option<Decimal>,
    target: Option<Decimal>,
    /// A set is owed. See the module doc.
    due: bool,
    /// One left later than the other, so the broker links neither to the other.
    apart: bool,
    /// That was said.
    apart_said: bool,
    /// Both of such a pair filled, and what that opened has no stop.
    turned: bool,
    /// When a hand took one of the two away. A venue that ends the other one with it
    /// gets that one again.
    removed_ms: Option<i64>,
    /// When an order of the set was reported last.
    heard_ms: Option<i64>,
}

impl Want {
    fn new(side: Side, stop: Option<Decimal>, target: Option<Decimal>, due: bool) -> Self {
        Self {
            side,
            stop,
            target,
            due,
            apart: false,
            apart_said: false,
            turned: false,
            removed_ms: None,
            heard_ms: None,
        }
    }

    fn level(&mut self, stops: bool) -> &mut Option<Decimal> {
        if stops {
            &mut self.stop
        } else {
            &mut self.target
        }
    }
}

/// Whether one message sent the stop and the target of these ids: see the module doc.
/// Only an id whose run is `run_len` long is a core's: a plugin's own tells nothing.
fn sent_as_one(stop: &str, target: &str, run_len: usize) -> bool {
    let next = |(run, number): (&str, &str)| {
        let run = Some(run).filter(|run| run.len() == run_len)?;
        let number = number.parse::<u64>().ok()?.checked_add(1)?;
        Some(format!("{run}-{number}"))
    };
    stop.rsplit_once('-').and_then(next).as_deref() == Some(target)
}

/// What is wrong with the stop here, since when, and whether that was said.
type Trouble = Option<(&'static str, i64, bool)>;

/// What this module keeps.
#[derive(Debug, Default)]
pub(super) struct Protection {
    /// By contract.
    pub(super) wants: std::collections::BTreeMap<String, Want>,
    /// The price step of each contract, as said last.
    pub(super) ticks: std::collections::BTreeMap<String, Decimal>,
    /// From a stop to its limit, in steps.
    offset: Option<Decimal>,
    pub(super) trouble: Trouble,
}

impl PluginCore {
    /// How many price steps past the stop its limit goes, 1 to 1,000. Without it a
    /// plugin whose stops are limit orders gets no stop.
    #[must_use]
    pub fn with_stop_offset(mut self, ticks: u32) -> Self {
        let sane = (1..=1_000).contains(&ticks);
        self.protection.offset = sane.then(|| Decimal::from(ticks));
        self
    }

    // --- wanted -----------------------------------------------------------

    pub(super) fn want(&self) -> Option<&Want> {
        self.protection.wants.get(self.symbol()?)
    }

    /// Why an entry on `side` cannot have `bracket`. One it adds to keeps the levels
    /// that the bracket leaves out.
    pub(super) fn bracket_block(&self, side: Side, bracket: &Bracket) -> Option<RejectReason> {
        if bracket.is_empty() {
            return None;
        }
        let kept = self.want().filter(|want| want.side == side);
        let stop = bracket.stop_loss().or(kept.and_then(|want| want.stop));
        let target = bracket.take_profit().or(kept.and_then(|want| want.target));
        self.levels_block(side, bracket.is_laddered(), stop, target)
    }

    /// `price` on the contract's price step, as it is while the step is not known.
    fn stepped(&self, price: Decimal, to: RoundingStrategy) -> Decimal {
        let tick = self.symbol().and_then(|at| self.protection.ticks.get(at));
        let steps = tick.and_then(|tick| Some((tick, price.checked_div(*tick)?)));
        match steps.filter(|_| price > Decimal::ZERO) {
            Some((tick, steps)) => {
                let whole = steps.round_dp_with_strategy(0, to).max(Decimal::ONE);
                whole.saturating_mul(*tick)
            }
            None => price,
        }
    }

    pub(super) fn nearest_step(&self, price: Decimal) -> Decimal {
        self.stepped(price, RoundingStrategy::MidpointAwayFromZero)
    }

    /// The levels of a position on `side` on the price step. The trading lock judged
    /// them as they came, so a stop goes to the step nearer to the market and never
    /// risks more than was allowed. A target goes to the step farther from it.
    pub(super) fn on_step(&self, side: Side, bracket: Bracket) -> Bracket {
        if bracket.is_empty() || bracket.is_laddered() {
            return bracket;
        }
        // Both are up for a long, and down for a short.
        let to = match side {
            Side::Buy => RoundingStrategy::ToPositiveInfinity,
            Side::Sell => RoundingStrategy::ToNegativeInfinity,
        };
        let level = |price: Decimal| self.stepped(price, to);
        Bracket::whole(
            bracket.stop_loss().map(level),
            bracket.take_profit().map(level),
        )
    }

    pub(super) fn links_exits(&self) -> bool {
        (self.session.as_ref()).is_some_and(|said| said.execution.linked_exits)
    }

    pub(super) fn levels_block(
        &self,
        side: Side,
        laddered: bool,
        stop: Option<Decimal>,
        target: Option<Decimal>,
    ) -> Option<RejectReason> {
        let sentence = if laddered {
            NO_LADDER
        } else if stop.is_some() && target.is_some() && !self.links_exits() {
            NO_PAIR
        } else if stop.is_some_and(|stop| self.limit_of(side, stop).is_err()) {
            NO_TICK
        } else {
            let mark = self.mark_price()?;
            let past = |level: Option<Decimal>, below: bool| {
                level.is_some_and(|level| if below { level >= mark } else { level <= mark })
            };
            let long = side == Side::Buy;
            return if past(stop, long) {
                Some(RejectReason::StopLossOnWrongSide(side))
            } else if past(target, !long) {
                Some(RejectReason::TakeProfitOnWrongSide(side))
            } else {
                None
            };
        };
        Some(RejectReason::Blocked(sentence))
    }

    /// The limit of a stop at `stop` that protects a position on `side`: none where a
    /// triggered stop is a market order.
    pub(super) fn limit_of(
        &self,
        side: Side,
        stop: Decimal,
    ) -> Result<Option<Decimal>, &'static str> {
        let session = self.session.as_ref().ok_or(LINK_DOWN)?;
        if session.execution.stops == StopStyle::Market {
            return Ok(None);
        }
        let tick = self.symbol().and_then(|at| self.protection.ticks.get(at));
        let (tick, offset) = tick.zip(self.protection.offset).ok_or(NO_TICK)?;
        let away = tick.saturating_mul(offset);
        Ok(Some(match side {
            Side::Buy => stop.saturating_sub(away),
            Side::Sell => stop.saturating_add(away),
        }))
    }

    /// The entry `id` filled: its levels are wanted from its first fill on. Those of a
    /// reverse are not while the old position is still open.
    pub(super) fn arm(&mut self, id: OrderId) {
        let Some(one) = self.orders.get(&id) else {
            return;
        };
        let (side, bracket) = (one.side(), one.bracket());
        if one.armed || bracket.is_empty() || !one.is_on(self.named.as_ref()) {
            return;
        }
        let open = self.book.position().filter(|_| self.is_here(one));
        if open.is_some_and(|open| open.side != side) {
            return;
        }
        let symbol = one.place().1;
        let old = self.protection.wants.get(&symbol);
        let old = old.filter(|want| want.side == side);
        let want = Want {
            side,
            stop: bracket.stop_loss().or(old.and_then(|old| old.stop)),
            target: bracket.take_profit().or(old.and_then(|old| old.target)),
            due: true,
            apart: old.is_some_and(|old| old.apart),
            apart_said: old.is_some_and(|old| old.apart_said),
            turned: old.is_some_and(|old| old.turned),
            removed_ms: None,
            heard_ms: old.and_then(|old| old.heard_ms),
        };
        self.protection.wants.insert(symbol, want);
        if let Some(one) = self.orders.get_mut(&id) {
            one.armed = true;
        }
    }

    /// The venue said something of the set on `symbol`.
    pub(super) fn hear_set(&mut self, symbol: &str) {
        if let Some(want) = self.protection.wants.get_mut(symbol) {
            want.heard_ms = self.clock;
        }
    }

    /// The order `id` of a set is at `level` now: a set of another size keeps that.
    pub(super) fn want_level(&mut self, id: OrderId, level: Decimal) {
        // The levels wanted are those of the account named, and no other's.
        let here = |one: &&Tracked| one.is_protective() && one.is_on(self.named.as_ref());
        let Some(one) = self.orders.get(&id).filter(here) else {
            return;
        };
        if let Some(want) = self.protection.wants.get_mut(&one.place().1) {
            // One that a hand took away stays away.
            let its = want.level(one.is_stop());
            *its = its.map(|_| level);
        }
    }

    /// A hand takes the stop here away, or the target.
    pub(super) fn want_no_more(&mut self, stops: bool) {
        let now_ms = self.clock;
        let Some(symbol) = self.symbol().map(str::to_owned) else {
            return;
        };
        if let Some(want) = self.protection.wants.get_mut(&symbol) {
            *want.level(stops) = None;
            want.removed_ms = now_ms;
        }
    }

    /// A flatten takes the set away, and nothing here brings it back.
    pub(super) fn owe_no_set(&mut self, symbol: &str) {
        if let Some(want) = self.protection.wants.get_mut(symbol) {
            (want.due, want.removed_ms) = (false, None);
        }
    }

    // --- pressed ----------------------------------------------------------

    /// Set the stop and the target of the open position, or move, add or take away one
    /// of those that are set.
    pub fn amend_bracket(&mut self, target: BracketTarget, bracket: Bracket) -> Vec<VenueEvent> {
        if target != BracketTarget::Position {
            return Self::blocked(NO_BRACKET);
        }
        if self.unknown {
            return Self::blocked(POSITION_UNKNOWN);
        }
        let side = self.book.position().map(|open| open.side);
        let (Some(side), Some(symbol)) = (side, self.symbol().map(str::to_owned)) else {
            return vec![VenueEvent::Rejected(RejectReason::NoPosition)];
        };
        let bracket = self.on_step(side, bracket);
        if let Some(sentence) = self.set_block() {
            return Self::blocked(sentence);
        }
        if self.holds_a_set() {
            let changed = self.change_set(side, &bracket);
            return changed.unwrap_or_else(|| Self::blocked(NO_MOVE));
        }
        if bracket.is_empty() {
            self.protection.wants.remove(&symbol);
            return Vec::new();
        }
        let (stop, target) = (bracket.stop_loss(), bracket.take_profit());
        if let Some(reason) = self.levels_block(side, bracket.is_laddered(), stop, target) {
            return vec![VenueEvent::Rejected(reason)];
        }
        let want = Want::new(side, stop, target, true);
        self.protection.wants.insert(symbol, want);
        let mut events = Vec::new();
        self.run_protection(&mut events);
        self.refresh_views();
        events
    }

    /// Set the levels that were wanted here again, in one press.
    pub fn protect_again(&mut self) -> Vec<VenueEvent> {
        let some = |want: &&Want| want.stop.is_some() || want.target.is_some();
        let Some(want) = self.want().filter(some) else {
            return Self::blocked(NO_LEVELS);
        };
        let bracket = Bracket::whole(want.stop, want.target);
        let (may, sent) = (self.set_block().is_none(), self.outbox.len());
        let mut events = self.amend_bracket(BracketTarget::Position, bracket);
        let stuck = self.set_here().any(|one| one.cancel_failed);
        if may && stuck && self.outbox.len() == sent {
            events.extend(Self::blocked(CANCEL_STUCK));
        }
        events
    }

    /// Whether the broker was last seen holding the stop, and the target where
    /// one is wanted, with nothing wrong known of them.
    #[must_use]
    pub fn stops_rest_at_broker(&self) -> bool {
        let rests = |stop: bool| {
            self.set_here()
                .any(|one| one.is_stop() == stop && one.stage() == Stage::Working && !one.triggered)
        };
        let target = self.want().is_some_and(|want| want.target.is_some());
        self.stop_trouble().is_none() && rests(true) && (!target || rests(false))
    }

    /// Why a hand cannot set a stop or a target now.
    fn set_block(&self) -> Option<&'static str> {
        if self.session_ends() {
            return Some(SET_ENDING);
        }
        if !self.reached() || self.exit_account().is_err() {
            return Some(LINK_DOWN);
        }
        if !self.is_position_read() || !self.is_read() {
            return Some(NO_STATE);
        }
        if let Some(sentence) = self.account_block() {
            return Some(sentence);
        }
        if self.exit_waits() || self.exits_here().next().is_some() {
            return Some(SET_WAITS);
        }
        if self.set_here().any(|one| one.stage() == Stage::InDoubt) {
            return Some(ORDER_IN_DOUBT);
        }
        None
    }

    /// Send a stop alone beside the target here, or a target beside the stop.
    pub(super) fn add_to_set(&mut self, stops: bool, level: Decimal) -> Vec<VenueEvent> {
        let Some(symbol) = self.symbol().map(str::to_owned) else {
            return Self::blocked(NOT_VALID);
        };
        let alone = |its: bool| (its == stops).then_some(level);
        let next = format!("{}-{}", self.config.run, self.next_order);
        if !stops
            && self
                .set_here()
                .any(|one| one.is_stop() && sent_as_one(one.tag(), &next, self.config.run.len()))
        {
            self.next_order = self.next_order.saturating_add(1);
        }
        if let Err(sentence) = self.send_set(&symbol, alone(true), alone(false)) {
            return Self::blocked(sentence);
        }
        if let Some(want) = self.protection.wants.get_mut(&symbol) {
            *want.level(stops) = Some(level);
            (want.apart, want.apart_said) = (true, false);
        }
        self.refresh_views();
        Vec::new()
    }

    /// Only what an entry may go to, though a set only ever reduces.
    pub(super) fn account_block(&self) -> Option<&'static str> {
        let Some(account) = &self.account else {
            return Some(NO_STATE);
        };
        if !account.margin_mode.nets() {
            return Some(NOT_NETTING);
        }
        self.mode_block(account)
    }

    // --- followed ---------------------------------------------------------

    /// The orders of a set here that may still trade.
    pub(super) fn set_here(&self) -> impl Iterator<Item = &Tracked> {
        self.shown().filter(|one| one.is_protective())
    }

    /// What the stops here, or the targets, may still trade.
    fn set_left(&self, stops: bool) -> Decimal {
        let its = self.set_here().filter(|one| one.is_stop() == stops);
        its.map(|one| one.left().quantity)
            .fold(Decimal::ZERO, Decimal::saturating_add)
    }

    #[must_use]
    pub fn holds_a_set(&self) -> bool {
        self.set_here().next().is_some()
    }

    /// After everything heard and every tick, once the exits were followed.
    pub(super) fn run_protection(&mut self, events: &mut Vec<VenueEvent>) {
        if let Some(symbol) = self.symbol().map(str::to_owned)
            && self.is_position_read()
            && self.exit_account().is_ok()
            && !self.a_flatten_is_open()
        {
            match self.book.position().map(|open| (open.side, open.quantity)) {
                Some((side, open)) => self.protect(&symbol, side, open, events),
                None => self.leave_nothing(&symbol, events),
            }
        }
        self.show_levels(events);
        self.say_apart(events);
        self.say_trouble(events);
    }

    /// Nothing is open. A set may be cancelled only when that is proven, for else it
    /// may be all that protects a position.
    fn leave_nothing(&mut self, symbol: &str, events: &mut Vec<VenueEvent>) {
        if !self.is_read() || self.inferred {
            return;
        }
        if !self.holds_a_set() {
            let fills = (self.want()).is_some_and(|want| self.an_entry_fills(want.side));
            if !fills {
                self.protection.wants.remove(symbol);
            } else if let Some(want) = self.protection.wants.get_mut(symbol) {
                want.due = true;
            }
        } else if self.position_proven() && !self.venue_corrects() {
            let rests = |core: &Self| core.set_here().any(|one| !one.cancelled);
            let apart = self.want().is_some_and(|want| want.apart) && rests(self);
            self.cancel_set(true, Decimal::ZERO, events);
            if apart && !rests(self) {
                events.extend(Self::blocked(PAIR_ENDS));
            }
        }
    }

    fn protect(&mut self, symbol: &str, side: Side, open: Decimal, events: &mut Vec<VenueEvent>) {
        let turned = |want: &Want| want.side != side;
        if self.want().is_some_and(turned)
            && let Some(old) = self.protection.wants.remove(symbol)
            && old.stop.is_some()
        {
            events.extend(Self::blocked(STOP_TURNED));
            if old.apart && !self.holds_a_set() {
                let bare = Want {
                    turned: true,
                    ..Want::new(side, None, None, false)
                };
                self.protection.wants.insert(symbol.to_owned(), bare);
            }
        }
        self.take_over(symbol, side);
        self.follow_the_pair(symbol);
        if self.holds_a_set() {
            if !self.is_read() {
                return;
            }
            let sizes = [true, false].map(|stops| self.set_left(stops));
            let wrong = self.set_here().any(|one| one.side() == side);
            let over = sizes.iter().any(|left| *left > open);
            let short = (sizes.iter()).any(|left| !left.is_zero() && *left < open);
            let waits = if wrong {
                self.venue_corrects()
            } else {
                self.exits_here().next().is_some()
                    || (!over && self.an_entry_fills(side))
                    || (over && self.venue_corrects())
            };
            if waits {
                return;
            }
            let want = self.protection.wants.get_mut(symbol);
            let owed = want.is_some_and(|want| {
                want.due |= wrong || over || short;
                want.due
            });
            if wrong || over || short {
                self.cancel_set(wrong, open, events);
            } else if owed {
                self.complete_the_set(symbol, events);
            }
            return;
        }
        let exits_are_over = !self.exit_waits() && self.exits_here().all(|exit| exit.is_over());
        let some = self.closable().is_some_and(|(_, size)| !size.is_zero());
        if self.want().is_some_and(|want| want.due) && exits_are_over && some {
            let levels = self.want().map(|want| (want.stop, want.target));
            let (stop, mut target) = levels.unwrap_or_default();
            if stop.is_some() && target.is_some() && !self.links_exits() {
                target = None;
                if let Some(want) = self.protection.wants.get_mut(symbol) {
                    want.target = None;
                }
                events.extend(Self::blocked(NO_PAIR));
            }
            let sent = self.send_set(symbol, stop, target);
            self.owe_no_set(symbol);
            if let Some(want) = self.protection.wants.get_mut(symbol) {
                want.apart = false;
            }
            if let Err(sentence) = sent {
                events.extend(Self::blocked(sentence));
            }
        }
    }

    /// What is left of a set that is owed again has the size that is open: it stays, and
    /// one at another level is moved, and the one that lacks leaves beside it. A stop
    /// that fits is never cancelled.
    fn complete_the_set(&mut self, symbol: &str, events: &mut Vec<VenueEvent>) {
        let settles = |one: &Tracked| one.change.is_some() || (one.cancelled && !one.cancel_failed);
        if self.set_here().any(settles) {
            return;
        }
        self.owe_no_set(symbol);
        let levels = self.want().map(|want| [want.stop, want.target]);
        for (stops, level) in [true, false].into_iter().zip(levels.unwrap_or_default()) {
            let Some(level) = level else {
                continue;
            };
            let its = (self.set_here().find(|one| one.is_stop() == stops))
                .map(|one| (one.id(), one.price(), self.order_block(one)));
            events.extend(match its {
                None => self.add_to_set(stops, level),
                Some((_, at, _)) if at == Some(level) => Vec::new(),
                Some((_, _, Some(sentence))) => Self::blocked(sentence),
                Some((id, _, None)) => self.send_changes(&[(id, level)]),
            });
        }
    }

    /// A target that was added and is gone is wanted no more, unless a new set is owed.
    /// What a hand left there, and the venue ended with the other one, is owed. What it
    /// took away and the broker did not cancel is wanted as before.
    fn follow_the_pair(&mut self, symbol: &str) {
        let any = self.holds_a_set();
        let target = self.set_here().any(|one| !one.is_stop());
        let side = self.want().map(|want| want.side.opposite());
        let stays = |stops: bool| {
            // One of an earlier position, on the other side, is no level of this one.
            let its = |one: &&Tracked| one.is_stop() == stops && Some(one.side()) == side;
            let mut its = self.set_here().filter(its);
            its.find(|one| one.cancel_failed).and_then(Tracked::price)
        };
        let stays = [stays(true), stays(false)];
        let now_ms = self.clock;
        let Some(want) = self.protection.wants.get_mut(symbol) else {
            return;
        };
        want.stop = want.stop.or(stays[0]);
        want.target = want.target.or(stays[1]);
        let removed = want.removed_ms.zip(now_ms);
        let just_now = removed.is_some_and(|(at, now)| !is_past(at, WAIT_MS, now));
        if just_now && !any && (want.stop.is_some() || want.target.is_some()) {
            (want.due, want.removed_ms) = (true, None);
        }
        if want.apart && !want.due && !target {
            (want.target, want.apart) = (None, false);
        }
    }

    /// The levels of a set nobody here asked for: of an earlier run, or of an account
    /// that was left and is back.
    fn take_over(&mut self, symbol: &str, side: Side) {
        if self.want().is_some() {
            return;
        }
        let order = |stops: bool| {
            (self.set_here()).find(|one| one.is_stop() == stops && one.side() == side.opposite())
        };
        let (stop, target) = (order(true), order(false));
        let run_len = self.config.run.len();
        let apart = (stop.zip(target))
            .is_some_and(|(stop, target)| !sent_as_one(stop.tag(), target.tag(), run_len));
        let level = |one: Option<&Tracked>| one.and_then(Tracked::price);
        let (stop, target) = (level(stop), level(target));
        if stop.is_some() || target.is_some() {
            let want = Want {
                apart,
                ..Want::new(side, stop, target, false)
            };
            self.protection.wants.insert(symbol.to_owned(), want);
        }
    }

    /// Whether the venue may still be correcting a pair, one order for the other.
    fn venue_corrects(&self) -> bool {
        self.want().is_some_and(|want| {
            let heard = want.heard_ms.zip(self.clock);
            want.stop.is_some()
                && want.target.is_some()
                && !want.apart
                && heard.is_some_and(|(at, now)| !is_past(at, CORRECTS_MS, now))
        })
    }

    /// Whether an entry on `side` here has filled in part or is about to fill.
    fn an_entry_fills(&self, side: Side) -> bool {
        (self.shown()).any(|one| one.side() == side && one.is_filling_entry())
    }

    /// Ask for the end of the set, once for each order: `whole` at once, else the
    /// target first and the stop when that is gone. A target that would not go does
    /// not hold back a stop larger than what is `open`.
    fn cancel_set(&mut self, whole: bool, open: Decimal, events: &mut Vec<VenueEvent>) {
        let mut set: Vec<&Tracked> = self.set_here().collect();
        set.sort_by_key(|one| one.is_stop());
        if !whole {
            if set.iter().any(|one| one.cancel_failed) {
                set.retain(|one| !one.cancel_failed && one.left().quantity > open);
            }
            set.truncate(1);
        }
        let asks = set.into_iter().filter(|one| !one.cancelled);
        for id in asks.map(Tracked::id).collect::<Vec<_>>() {
            events.extend(self.cancel(id));
        }
    }

    /// A close leaves while a triggered stop rests: both could fill.
    pub(super) fn cancel_triggered(&mut self) {
        let rests = |one: &&Tracked| one.triggered && !one.cancelled;
        let ids: Vec<OrderId> = self.set_here().filter(rests).map(Tracked::id).collect();
        for id in ids {
            self.cancel(id);
        }
    }

    /// The only place a protective set is built: its ids are drawn here and never again.
    fn send_set(
        &mut self,
        symbol: &str,
        stop: Option<Decimal>,
        target: Option<Decimal>,
    ) -> Result<(), &'static str> {
        if let Some(sentence) = self.account_block() {
            return Err(sentence);
        }
        let (account, sent_ms) = self.exit_account().map_err(|_| LINK_DOWN)?;
        let (Some(want), Some((side, quantity)), Some(session)) = (
            self.protection.wants.get(symbol),
            self.closable(),
            &self.session,
        ) else {
            return Err(NOT_VALID);
        };
        let stop_limit = match stop {
            Some(stop) => self.limit_of(want.side, stop)?,
            None => None,
        };
        let name = |number: u64| format!("{}-{number}", self.config.run);
        let second = self.next_order.saturating_add(u64::from(stop.is_some()));
        let set = ProtectPlace {
            account,
            stop_id: stop.map(|_| name(self.next_order)),
            target_id: target.map(|_| name(second)),
            symbol: symbol.to_owned(),
            side: wire_side(side),
            quantity,
            stop_price: stop,
            stop_limit,
            target_price: target,
        };
        if set.validate(&session.execution).is_err() {
            return Err(NOT_VALID);
        }
        let orders = [
            (&set.stop_id, stop, wire::OrderRole::Stop),
            (&set.target_id, target, wire::OrderRole::Target),
        ];
        for (id, price, role) in orders {
            let (Some(id), Some(price)) = (id, price) else {
                continue;
            };
            let intent = match role {
                wire::OrderRole::Stop => OrderIntent::stop(side, quantity, price),
                _ => OrderIntent::limit(side, quantity, price),
            };
            let stage = Stage::OnItsWay { sent_ms };
            self.track(id.clone(), symbol.to_owned(), intent, role, true, stage)
                .ok_or(LINK_DOWN)?;
        }
        self.push(HostToPluginMsg::ProtectPlace(set));
        Ok(())
    }

    // --- said -------------------------------------------------------------

    /// What is wrong with the stop of the position shown, if one was wanted. No exit
    /// asks this.
    #[must_use]
    pub fn stop_trouble(&self) -> Option<&'static str> {
        if self.unknown || !self.baselined {
            return None;
        }
        let Some(open) = self.book.position() else {
            return self.holds_a_set().then_some(STOP_LEFT);
        };
        // Its size says nothing: filled, it adds to the position.
        if self.set_here().any(|one| one.side() == open.side) {
            return Some(STOP_WRONG);
        }
        let over = [true, false].map(|stops| self.set_left(stops) > open.quantity);
        let over = over.contains(&true).then_some(STOP_OVER);
        if self
            .want()
            .is_some_and(|want| want.turned && want.stop.is_none())
        {
            return Some(STOP_TURNED);
        }
        let Some(want) = self.want().filter(|want| want.stop.is_some()) else {
            return over;
        };
        let stops: Vec<&Tracked> = self.set_here().filter(|one| one.is_stop()).collect();
        let any = |is: fn(&Tracked) -> bool| stops.iter().any(|one| is(one));
        let coming = any(|one| matches!(one.stage(), Stage::OnItsWay { .. } | Stage::Queued));
        // No set leaves beside an order that would not go.
        let stuck = self.set_here().any(|one| one.cancel_failed);
        if coming || (stops.is_empty() && want.due && !stuck) {
            Some(self.unless_cut_off(STOP_COMING))
        } else if stops.is_empty() || any(|one| one.stage() == Stage::InDoubt) {
            Some(self.unless_cut_off(NO_STOP))
        } else if any(|one| one.triggered) {
            Some(STOP_TRIGGERED)
        } else {
            over.or((self.set_left(true) < open.quantity).then_some(STOP_SIZE))
        }
    }

    /// The same with the ids of the orders it is about, or else that a position has
    /// no stop order at all.
    #[must_use]
    pub fn stop_trouble_in_full(&self) -> Option<String> {
        let sentence = self.stop_trouble().or_else(|| self.bare())?;
        let ids: Vec<&str> = self.set_here().map(|one| one.tag().as_str()).collect();
        Some(if ids.is_empty() {
            sentence.to_owned()
        } else {
            format!("{sentence} ({})", ids.join(", "))
        })
    }

    /// The venue refused to cancel the protective order `one`. If it is larger than what
    /// is open, it is named: it may open a position.
    pub(super) fn say_cancel_refused(&self, one: &Tracked, events: &mut Vec<VenueEvent>) {
        let open = self.book.position().filter(|open| open.side != one.side());
        if one.left().quantity > open.map_or(Decimal::ZERO, |open| open.quantity) {
            let said = format!(
                "to cancel {}: it may OPEN A POSITION - use the terminal",
                one.tag()
            );
            events.push(VenueEvent::Rejected(RejectReason::Venue {
                code: None,
                message: VenueText::new(&said),
                request: Some(VenueRequest::Cancel),
            }));
        }
    }

    /// Say once what stays wrong.
    fn say_trouble(&mut self, events: &mut Vec<VenueEvent>) {
        let Some(now_ms) = self.clock else {
            return;
        };
        let known = self.protection.trouble;
        self.protection.trouble = self.sentence_due().map(|sentence| {
            let known = known.filter(|(known, ..)| *known == sentence);
            let (_, since, said) = known.unwrap_or((sentence, now_ms, false));
            let stays = is_past(since, CORRECTS_MS, now_ms);
            if stays && !said {
                events.extend(Self::blocked(sentence));
                if sentence == NO_STOP_ORDER {
                    self.bare_told
                        .extend(self.mapped.as_ref().map(|to| to.symbol.clone()));
                }
            }
            (sentence, since, said || stays)
        });
    }

    /// Before the chart leaves: whether a position there may lack the stop it was to have.
    pub(super) fn leaves_no_stop(&self) -> bool {
        let unarmed = |one: &Tracked| !one.armed && !one.bracket().is_empty();
        self.stop_trouble().is_some() || self.shown().any(unarmed)
    }

    /// Whether a stop and a target rest here that the broker does not link.
    #[must_use]
    pub fn pair_is_apart(&self) -> bool {
        let holds = |stops: bool| self.set_here().any(|one| one.is_stop() == stops);
        self.want().is_some_and(|want| want.apart) && holds(true) && holds(false)
    }

    /// Say once of such a pair, when the broker holds both, what depends on this core.
    fn say_apart(&mut self, events: &mut Vec<VenueEvent>) {
        let held = self.pair_is_apart() && self.set_here().all(|one| one.stage() == Stage::Working);
        let Some(symbol) = self.symbol().map(str::to_owned).filter(|_| held) else {
            return;
        };
        let want = self.protection.wants.get_mut(&symbol);
        if let Some(want) = want.filter(|want| !want.apart_said) {
            want.apart_said = true;
            events.extend(Self::blocked(PAIR_APART));
        }
    }

    /// Before the chart leaves: whether a set stays beside an order that may close
    /// its position, with nobody here to cancel it then. The other one of a pair that is
    /// not linked is such an order.
    pub(super) fn leaves_a_stop_behind(&self) -> bool {
        let side = self.book.position().map(|open| open.side);
        let closes = |one: &Tracked| !one.is_protective() && Some(one.side()) != side;
        self.pair_is_apart() || (self.holds_a_set() && self.shown().any(closes))
    }

    /// The position's levels are those the broker holds, for all that is open.
    fn show_levels(&mut self, events: &mut Vec<VenueEvent>) {
        let (stop, target) = (self.held(true), self.held(false));
        let Some(open) = self.book.position_mut() else {
            return;
        };
        if (open.stop_loss, open.take_profit) == (stop, target) {
            return;
        }
        (open.stop_loss, open.take_profit) = (stop, target);
        if stop.is_some() || target.is_some() {
            events.push(VenueEvent::BracketSet {
                stop_loss: stop,
                take_profit: target,
            });
        }
    }

    pub(super) fn held(&self, stops: bool) -> Option<Decimal> {
        let open = self.book.position()?;
        let holds = |one: &&Tracked| {
            one.is_stop() == stops
                && one.stage() == Stage::Working
                && !one.triggered
                && one.side() != open.side
                && one.left().quantity >= open.quantity
        };
        self.set_here().find(holds)?.price()
    }
}
