//! Placing, amending and cancelling what the account has working.
//!
//! The venue-facing half: every command the ticket issues goes through
//! [`PaperAccount::dispatch`] here, and every bracket amendment resolves its
//! owner here. The prices are computed in [`super::risk`].

use quantick_engine::Side;
use quantick_trading::{
    Bracket, BracketTarget, Command, EntryKind, OrderId, OrderIntent, RejectReason, VenueEvent,
};
use rust_decimal::Decimal;

use super::unclear_close::asks_again;
use super::{AccountEnv, ExitChoice, Leg, PaperAccount};
use crate::order_strategies::OrderStrategy;
use crate::trading_lock::Reason;

impl PaperAccount {
    /// Rest an entry at `price`, protected by `ticket`; answers whether anything rests.
    /// One already through the market is refused here, on every route: a broker's
    /// adapter sends it as it is, and the broker decides.
    pub fn place_resting(
        &mut self,
        side: Side,
        kind: EntryKind,
        price: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> bool {
        let Some((quantity, bracket)) = self.entry_size(side, price, ticket, env, true) else {
            return false;
        };
        let admit = match self.lock_entry(side, quantity, price, &bracket, false) {
            Ok(admit) => admit,
            Err(refusal) => {
                self.say_lock_refusal(&refusal);
                return false;
            }
        };
        if let Some(reason) = RejectReason::of_resting(side, kind, price, self.mark_price()) {
            self.handle_events(vec![VenueEvent::Rejected(reason)]);
            return false;
        }
        let (quantity, bracket) = (admit.quantity, admit.protection(side, &bracket));
        let command = match kind {
            EntryKind::Limit => Command::PlaceLimit {
                side,
                quantity,
                price,
                bracket,
                cancel_at: None,
                flat_only: false,
            },
            EntryKind::Stop => Command::PlaceStop {
                side,
                quantity,
                trigger: price,
                bracket,
            },
            // Market never rests; the buttons fire it directly.
            EntryKind::Market => return false,
        };
        let events = self.dispatch(command);
        let placed = events
            .iter()
            .any(|event| matches!(event, VenueEvent::Placed(_)));
        self.handle_events(events.clone());
        self.say_lock_note(&admit, &events);
        placed
    }

    /// The side and mark a reversal would be taken at, or `None` when flat.
    /// Split out because the caller needs the side to resolve its protection.
    pub fn reverse_aim(&self) -> Option<(Side, Decimal)> {
        let position = self.venue.position()?;
        Some((
            position.side.opposite(),
            self.venue.mark_price().unwrap_or_default(),
        ))
    }

    /// Turn the open position around in one order, protected by `bracket`. The
    /// risk lock measures only the leg it opens, as the entry it is, once the
    /// trading lock sized it; a reversal the trading lock leaves nothing to
    /// open is the close it still is.
    pub fn reverse_position(&mut self, bracket: Bracket) {
        if let Err(refusal) = self.try_reverse_position(bracket) {
            self.toast_refusal(&refusal);
        }
    }

    /// [`Self::reverse_position`] for a caller that branches on a refusal:
    /// what the venue did (nothing while flat), or the typed refusal with no
    /// acknowledgement posted. Refused while anything is on its way: a second
    /// one sized on the same position would open twice.
    pub fn try_reverse_position(
        &mut self,
        bracket: Bracket,
    ) -> Result<Vec<VenueEvent>, super::EntryRefusal> {
        let answer = self.send_reversal(bracket);
        if answer.is_err() {
            self.asked.forget_reverse();
        }
        answer
    }

    fn send_reversal(&mut self, bracket: Bracket) -> Result<Vec<VenueEvent>, super::EntryRefusal> {
        if let Some(refused) = self.nothing_goes_out() {
            return Ok(refused);
        }
        let (Some(position), Some((side, _))) =
            (self.venue.position().cloned(), self.reverse_aim())
        else {
            return Ok(Vec::new());
        };
        if self.reverse_waits() {
            return Err(super::EntryRefusal::ReverseWaits);
        }
        let whole = position.quantity.saturating_add(position.quantity);
        let mark = self.venue.mark_price().unwrap_or_default();
        // An unusable plan is said before any lock speaks: only a reversal the
        // lock trims to a plain close still goes.
        if let Some(error) = self.plan_error(side, mark, position.quantity) {
            let trimmed = self.lock_closing_only(side, whole, position.quantity, mark, &bracket);
            let Some(admit) = trimmed else {
                return Err(super::EntryRefusal::Plan(self.plan_sentence(error)));
            };
            let events = self.close_reversing();
            if asks_again(&events).is_none() {
                self.say_lock_note(&admit, &events);
            }
            return Ok(events);
        }
        let admit = (self.lock_entry(side, whole, mark, &bracket, false))
            .inspect_err(|refusal| self.strip_refusal(refusal))
            .map_err(super::EntryRefusal::Lock)?;
        let opens = admit.quantity - position.quantity;
        if opens <= Decimal::ZERO {
            let events = self.close_reversing();
            if asks_again(&events).is_none() {
                self.say_lock_note(&admit.without_question(), &events);
            }
            return Ok(events);
        }
        if let Some(error) = self.plan_error(side, mark, opens) {
            return Err(super::EntryRefusal::Plan(self.plan_sentence(error)));
        }
        let bracket = admit.protection(side, &bracket);
        let opening = OrderIntent::market(side, opens).with_bracket(bracket);
        if let Some(refusal) = self.risk_refusal(&opening) {
            return Err(super::EntryRefusal::Risk(refusal));
        }
        let events =
            self.send_reverse(OrderIntent::market(side, admit.quantity).with_bracket(bracket));
        if asks_again(&events).is_none() {
            self.say_lock_note(&admit, &events);
        }
        Ok(events)
    }

    /// Place one order, stated in full: the control plane's entry point. It takes
    /// the kind rather than inferring it from the mark, so the action replays.
    pub fn place_intent(&mut self, intent: OrderIntent) -> Vec<VenueEvent> {
        match self.try_place_intent(intent) {
            Ok(events) => events,
            Err(refusal) => {
                // Nothing is fabricated onto the venue's event stream: the lock is
                // this application's policy, not a fact the venue reported.
                self.toast_refusal(&refusal);
                Vec::new()
            }
        }
    }

    /// [`Self::place_intent`] for a caller that branches on a refusal: the risk
    /// lock's or the trading lock's answer as a typed [`super::EntryRefusal`],
    /// no acknowledgement posted. A refused order never reaches the venue, so
    /// retrying the same intent is safe.
    pub fn try_place_intent(
        &mut self,
        mut intent: OrderIntent,
    ) -> Result<Vec<VenueEvent>, super::EntryRefusal> {
        // The risk per trade is a ceiling on the account, not on the mouse: a named
        // call must hit the same lock the ticket enforces.
        if let Some(refusal) = self.risk_refusal(&intent) {
            return Err(super::EntryRefusal::Risk(refusal));
        }
        let reference = (intent.price)
            .or_else(|| self.venue.mark_price())
            .unwrap_or_default();
        let admit = self
            .lock_entry(
                intent.side,
                intent.quantity,
                reference,
                &intent.bracket,
                intent.flat_only,
            )
            .inspect_err(|refusal| self.strip_refusal(refusal))
            .map_err(super::EntryRefusal::Lock)?;
        intent.quantity = admit.quantity;
        intent.bracket = admit.protection(intent.side, &intent.bracket);
        let events = self.venue.submit(intent);
        self.handle_events(events.clone());
        self.say_lock_note(&admit, &events);
        Ok(events)
    }

    /// Replace a working order's protective prices. A working entry's stop
    /// removed or moved farther from its price, or a first one farther than the
    /// stop its fill would replace, is judged by the trading lock's stop rules
    /// first, with nothing sent when refused. Refused for parts beyond the order's
    /// size alone, it goes without them, and that is said.
    ///
    /// # Errors
    ///
    /// The lock's refusal, for the caller to say; nothing was sent.
    pub fn set_order_bracket(
        &mut self,
        id: OrderId,
        mut bracket: Bracket,
    ) -> Result<Vec<VenueEvent>, Reason> {
        let admit = (self.lock_order_bracket(id, &mut bracket))
            .inspect_err(|refusal| self.strip_refusal(refusal))?;
        let events =
            (self.venue).act(|venue| venue.amend_bracket(BracketTarget::Order(id), bracket));
        self.handle_events(events.clone());
        self.say_edit_note(&admit, &events);
        Ok(events)
    }

    /// Replace the open position's protection with `stop_loss` and
    /// `take_profit`, `None` for no leg. A stop removed or moved farther from
    /// the average entry is judged by the trading lock's stop rules first,
    /// with nothing sent when refused.
    ///
    /// # Errors
    ///
    /// The lock's refusal, for the caller to say; nothing was sent.
    pub fn set_position_bracket(
        &mut self,
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
    ) -> Result<Vec<VenueEvent>, Reason> {
        let admit = (self.lock_position_stop(&Bracket::whole(stop_loss, take_profit)))
            .inspect_err(|refusal| self.strip_refusal(refusal))?;
        let events = self.dispatch(Command::SetBracket {
            stop_loss,
            take_profit,
        });
        self.handle_events(events.clone());
        self.say_edit_note(&admit, &events);
        Ok(events)
    }

    /// A chart gesture's bracket for `owner`, asking the lock as
    /// [`Self::set_order_bracket`] or [`Self::set_position_bracket`] does;
    /// a refusal is said and nothing is sent.
    fn send_bracket(&mut self, owner: BracketTarget, mut bracket: Bracket) {
        let judged = match owner {
            BracketTarget::Order(id) => self.lock_order_bracket(id, &mut bracket),
            BracketTarget::Position => self.lock_position_stop(&bracket),
        };
        match judged {
            Ok(admit) => {
                let events = (self.venue).act(|venue| venue.amend_bracket(owner, bracket));
                self.handle_events(events.clone());
                self.say_edit_note(&admit, &events);
            }
            Err(refusal) => self.say_lock_refusal(&refusal),
        }
    }

    /// Remove one working order without trading.
    pub fn cancel_order(&mut self, id: OrderId) -> Vec<VenueEvent> {
        let events = self.venue.act(|venue| venue.cancel(id));
        self.handle_events(events.clone());
        events
    }

    /// Move one working order to `price`; a working entry that would grow
    /// exposure is judged by the trading lock as the entry it becomes there,
    /// with nothing sent when refused.
    pub fn amend_order_price(&mut self, id: OrderId, price: Decimal) -> Vec<VenueEvent> {
        let admit = match self.lock_reprice(id, price) {
            Ok(admit) => admit,
            Err(refusal) => {
                self.say_lock_refusal(&refusal);
                return Vec::new();
            }
        };
        let events = self.venue.act(|venue| venue.amend_price(id, price));
        self.note_repriced(id, &events);
        self.handle_events(events.clone());
        self.say_edit_note(&admit, &events);
        events
    }

    /// Hand one [`Command`] to the attached venue, for callers that already speak
    /// it (strategy kernel, demo, tests); gestures build [`OrderIntent`]s instead.
    pub fn dispatch(&mut self, command: Command) -> Vec<VenueEvent> {
        self.venue.dispatch(command)
    }

    /// A bracket owner as every gesture sees it: side, reference (the position's
    /// average entry or the order's price, as the venue validates), current
    /// bracket, and the size that turns a level into points.
    pub fn bracket_owner(&self, owner: BracketTarget) -> Option<(Side, Decimal, Bracket, Decimal)> {
        match owner {
            BracketTarget::Position => self.venue.position().map(|position| {
                (
                    position.side,
                    position.avg_price,
                    self.position_bracket(position),
                    position.quantity,
                )
            }),
            BracketTarget::Order(id) => self
                .venue
                .working_orders()
                .iter()
                .find(|order| order.id == id)
                .and_then(|order| {
                    order
                        .price
                        .map(|price| (order.side, price, order.bracket, order.quantity))
                }),
        }
    }

    /// Set or clear one protective leg, keeping the other. A ladder has no one
    /// stop to keep, so its target is refused aloud while there is any, a stop
    /// for the whole position beside the ladder included.
    pub fn amend_leg(&mut self, owner: BracketTarget, leg: Leg, level: Option<Decimal>) {
        let Some((.., bracket, _)) = self.bracket_owner(owner) else {
            return;
        };
        let beside = (owner == BracketTarget::Position)
            .then(|| self.venue.position()?.stop_loss)
            .flatten();
        let stopped = beside.is_some() || bracket.parts().any(|part| part.stop_loss.is_some());
        if leg == Leg::TakeProfit && bracket.is_laddered() && stopped {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: {TARGET_KEEPS_STOPS}"));
            return;
        }
        self.send_bracket(owner, leg.applied(bracket, level));
    }

    /// Everything that can carry a bracket right now, topmost first (**the reverse
    /// of the paint**), so a press resolves to the leg the trader sees. An iterator,
    /// not a `Vec`: both callers run per frame.
    pub fn bracket_owners(&self) -> impl Iterator<Item = BracketTarget> + '_ {
        self.venue
            .position()
            .is_some()
            .then_some(BracketTarget::Position)
            .into_iter()
            .chain(
                self.venue
                    .working_orders()
                    .iter()
                    .rev()
                    // A protective leg *is* protection; the venue refuses a bracket on
                    // it, so the chart must not offer the gesture.
                    .filter(|order| !order.is_protective())
                    .map(|order| BracketTarget::Order(order.id)),
            )
    }

    /// Set one rung's leg on a resting entry, or clear it with `None`; other rungs
    /// carry through, the named strategy is untouched, and an empty rung is dropped.
    pub fn amend_rung(&mut self, order: OrderId, index: usize, leg: Leg, level: Option<Decimal>) {
        let Some(entry) = self
            .venue
            .working_orders()
            .iter()
            .find(|working| working.id == order)
        else {
            return;
        };
        let mut parts: Vec<quantick_trading::ExitPart> = entry.bracket.parts().copied().collect();
        let Some(part) = parts.get_mut(index) else {
            return;
        };
        match leg {
            Leg::StopLoss => part.stop_loss = level,
            Leg::TakeProfit => part.take_profit = level,
        }
        parts.retain(|part| !part.is_empty());
        let Ok(bracket) = Bracket::ladder(&parts) else {
            return;
        };
        self.send_bracket(BracketTarget::Order(order), bracket);
    }

    /// Cancel every working order (resting and queued), trading nothing.
    pub fn cancel_all_orders(&mut self) -> Vec<VenueEvent> {
        let events = self.venue.act(|venue| {
            let working = venue.working_orders().iter();
            let mut ids: Vec<OrderId> = working.map(|order| order.id).collect();
            venue.in_flight_entries(&mut ids);
            ids.into_iter().flat_map(|id| venue.cancel(id)).collect()
        });
        self.handle_events(events.clone());
        events
    }

    /// The strategies the trader keeps, in their own order.
    pub fn order_strategies(&self) -> &[OrderStrategy] {
        &self.strategies
    }

    /// Keep one more strategy, after the others. Returns its index.
    pub fn add_order_strategy(&mut self, strategy: OrderStrategy) -> usize {
        self.strategies.push(strategy);
        self.strategies.len() - 1
    }

    /// One kept strategy, for the editor; list order and selection stay the account's.
    pub fn order_strategy_mut(&mut self, index: usize) -> Option<&mut OrderStrategy> {
        self.strategies.get_mut(index)
    }

    /// Stop keeping one strategy, keeping the selection on the strategy it named
    /// (re-found by name, since later indices shift); removing the selected one
    /// selects nothing.
    pub fn remove_order_strategy(&mut self, index: usize) -> Option<OrderStrategy> {
        if index >= self.strategies.len() {
            return None;
        }
        let selected = self
            .selected_order_strategy()
            .map(|strategy| strategy.name.clone());
        let removed = self.strategies.remove(index);
        if self.exit != ExitChoice::None {
            self.exit = selected
                .filter(|name| *name != removed.name)
                .and_then(|name| self.strategies.iter().position(|item| item.name == name))
                .map_or(ExitChoice::Manual, ExitChoice::Plan);
        }
        Some(removed)
    }

    /// Replace the kept strategies and the selection, by name; an unknown name
    /// is [`ExitChoice::Manual`] rather than arming another.
    pub fn set_order_strategies(&mut self, strategies: Vec<OrderStrategy>, selected: Option<&str>) {
        self.exit = selected
            .and_then(|name| strategies.iter().position(|item| item.name == name))
            .map_or(ExitChoice::Manual, ExitChoice::Plan);
        self.strategies = strategies;
    }

    /// Apply a strategy-issued command through the manual-order funnel (journal,
    /// toasts) and return the simulator's immediate answer for attribution.
    pub fn apply_strategy_command(&mut self, mut command: Command) -> Vec<VenueEvent> {
        // An armed strategy is automation: it trades the simulator only, never
        // a broker, whatever the route.
        if self.broker_shown() {
            return vec![VenueEvent::Rejected(
                quantick_trading::RejectReason::Blocked(STRATEGIES_SIM_ONLY),
            )];
        }
        let admit = match self.lock_strategy(&mut command) {
            Ok(admit) => admit,
            Err(_) => {
                let why = match command {
                    Command::SetBracket { .. } | Command::SetOrderBracket { .. } => {
                        super::STRATEGY_STOP_LOCKED
                    }
                    _ => super::STRATEGY_ENTRY_LOCKED,
                };
                return vec![VenueEvent::Rejected(
                    quantick_trading::RejectReason::Blocked(why),
                )];
            }
        };
        let repriced = match command {
            Command::ModifyOrder { id, .. } => Some(id),
            _ => None,
        };
        let events = self.dispatch(command);
        if let Some(id) = repriced {
            self.note_repriced(id, &events);
        }
        self.handle_events(events.clone());
        if let Some(mut admit) = admit {
            // Nobody pressed anything: a strategy's order asks the trader nothing.
            if let Some(note) = &mut admit.note {
                note.question = None;
            }
            self.say_edit_note(&admit, &events);
        }
        events
    }

    /// The lock's word on a strategy's command: its entries and its
    /// reprices as any entry, an entry trimmed in place to the size
    /// allowed, and a working order's or the position's bracket as any
    /// bracket edit; anything else never waits (`None`). No toast on a
    /// refusal — a strategy acts on every print, and the venue's answer is
    /// its refusal.
    fn lock_strategy(&self, command: &mut Command) -> Result<Option<super::lock::Admit>, Reason> {
        let mark = self.venue.mark_price().unwrap_or_default();
        let flat_only = matches!(
            command,
            Command::PlaceLimit {
                flat_only: true,
                ..
            }
        );
        let (side, quantity, reference, bracket) = match command {
            Command::PlaceMarket {
                side,
                quantity,
                bracket,
            } => (*side, quantity, mark, bracket),
            Command::PlaceLimit {
                side,
                quantity,
                price,
                bracket,
                ..
            } => (*side, quantity, *price, bracket),
            Command::PlaceStop {
                side,
                quantity,
                trigger,
                bracket,
            } => (*side, quantity, *trigger, bracket),
            Command::ModifyOrder { id, price } => return self.lock_reprice(*id, *price).map(Some),
            Command::SetBracket {
                stop_loss,
                take_profit,
            } => {
                let bracket = Bracket::whole(*stop_loss, *take_profit);
                return self.lock_position_stop(&bracket).map(Some);
            }
            Command::SetOrderBracket { id, bracket } => {
                return self.lock_order_bracket(*id, bracket).map(Some);
            }
            _ => return Ok(None),
        };
        let admit = self.lock_entry(side, *quantity, reference, bracket, flat_only)?;
        *quantity = admit.quantity;
        *bracket = admit.protection(side, bracket);
        Ok(Some(admit))
    }
}

/// Why a target alone is not set on a ladder: it would replace all of it.
const TARGET_KEEPS_STOPS: &str = "these exits are a ladder, and one target would remove its stops - move the ladder's own lines, or set one stop first";

/// Why a strategy instance's order is refused on a broker route.
pub const STRATEGIES_SIM_ONLY: &str = "automated strategies trade the simulator only";
