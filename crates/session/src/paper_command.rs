//! Every paper-trading action as one command, and the one place that runs it.
//!
//! A toolbar press, a menu shortcut, the position card, an order row's ✕ and
//! a named control call all used to compose the trade rules themselves: which
//! bracket an entry carries, whether the risk per trade refuses it, whether
//! the ruler is put away, what the venue answered. [`TabPaper::execute`] owns
//! those decisions now, so every surface asks for the same [`TradeCommand`]
//! and gets the same [`TradeOutcome`].
//!
//! The one decision made before any of that: while the host says the chart
//! is out of sync with its feed ([`TabPaper::set_trade_gate`]), a command
//! that would open or grow exposure is refused with the cause, on every
//! route; one that only reduces it never is (`paper_gate.rs`). The trading
//! lock (`quantick_paper::trading_lock`) judges the same entries, and a
//! bracket edit - a working entry's or the open position's - that loosens
//! its stop, inside the account; its refusal comes back as
//! [`TradeRefusal::Locked`].

use std::borrow::BorrowMut;

use quantick_engine::Side;
use quantick_paper::PaperAccount;
use quantick_paper::account::{AccountEnv, EntryRefusal, SCRIPT_LOCK};
use quantick_paper::trading_lock::Reason;
use quantick_sources::sync::Desync;
use quantick_trading::{
    Bracket, EntryKind, OrderId, OrderIntent, POSITION_UNKNOWN, TradeOrigin, VenueEvent,
};
use rust_decimal::Decimal;

use super::{ProtectInput, TabPaper};

/// Why a reversal of no position is refused.
pub const NOTHING_TO_REVERSE: &str = "the account is flat: there is no position to reverse";

/// Why one chart's desk refuses the kill switch: it reaches every chart.
const KILL_ELSEWHERE: &str = "the kill switch runs through the window's route, not one chart";

/// One paper-trading action, said once for every surface. The two variants
/// that carry a ladder box it, so a bare press stays a small value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeCommand {
    /// Enter at the market with the ticket's quantity and offsets, sized by
    /// the risk per trade — the toolbar's BUY/SELL.
    Market {
        /// Which way to enter.
        side: Side,
    },
    /// Place one order stated in full — the named call's entry.
    Place {
        /// The order. Its bracket is the protection the caller named; an
        /// empty one takes the bracket the ticket has armed, as a click does.
        intent: Box<OrderIntent>,
    },
    /// Replace a working order's protective prices.
    Amend {
        /// The working order.
        id: OrderId,
        /// Its new protection.
        bracket: Box<Bracket>,
    },
    /// Remove one working order without trading.
    Cancel {
        /// The working order.
        id: OrderId,
    },
    /// Remove every working order without trading.
    CancelAll,
    /// Move the open position's protection as `trade.position.protect`
    /// states it — the position card's ✕, `Set` and Breakeven: the legs it
    /// names move, the others stay, and under a ladder one leg alone is
    /// refused aloud rather than replacing the rungs.
    Protect(Box<ProtectInput>),
    /// Replace the open position's protection whole: each level, or `None`
    /// for no leg — what [`Self::Protect`] resolves to.
    SetBracket {
        /// The protective stop.
        stop_loss: Option<Decimal>,
        /// The profit target.
        take_profit: Option<Decimal>,
    },
    /// Exit at most this much of the open position at the market; it never
    /// reverses — the position card's Close 50%.
    ClosePartial {
        /// The quantity to close.
        quantity: Decimal,
    },
    /// Exit the open position at the market.
    Close,
    /// Flip the open position in one market order.
    Reverse,
    /// Exit the open position and remove every working order.
    Flatten,
    /// Trip (`on`) or clear the kill switch (`trade.kill.trip`,
    /// `trade.kill.clear`): the window's route runs it on every venue.
    Kill {
        /// Trip it; `false` clears it.
        on: bool,
    },
}

impl TradeCommand {
    /// The card's ✕ and `Set`: the stop, or the target, at `level` (`None`
    /// removes it), named alone so [`Self::Protect`]'s rule keeps the other.
    #[must_use]
    pub fn protect_leg(stop: bool, level: Option<Decimal>) -> Self {
        let leg = Some(level.map(|level| level.to_string()));
        let (stop_loss, take_profit) = if stop { (leg, None) } else { (None, leg) };
        Self::Protect(Box::new(ProtectInput {
            stop_loss,
            take_profit,
            breakeven: false,
        }))
    }

    /// The card's Breakeven: the stop to the average entry, the target kept.
    #[must_use]
    pub fn breakeven() -> Self {
        Self::Protect(Box::new(ProtectInput {
            breakeven: true,
            ..ProtectInput::default()
        }))
    }
}

/// What one [`TradeCommand`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[must_use]
pub struct TradeOutcome {
    /// What the venue answered, in order; empty when nothing reached it.
    pub events: Vec<VenueEvent>,
    /// Why the command never reached the venue, if it did not.
    pub refusal: Option<TradeRefusal>,
}

/// Why a [`TradeCommand`] was refused before it reached the venue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeRefusal {
    /// The ticket's, the risk's or the venue's complaint, in the words the
    /// trader's toast carries.
    Ticket(String),
    /// New entries pause while the chart is out of sync with its feed:
    /// nothing was sent, so a retry is safe once it catches up.
    Paused(Desync),
    /// The trader's trading lock refuses new entries now, or a working
    /// entry's stop loosened past its stop rules: the rule and the number.
    /// Nothing was sent; a retry is refused the same way until the rule
    /// stops standing.
    Locked(Reason),
}

impl TradeRefusal {
    /// The refusal in the toast's words, without the route's.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::Ticket(sentence) => sentence.clone(),
            Self::Paused(gate) => gate.sentence(),
            Self::Locked(refusal) => refusal.sentence.clone(),
        }
    }
}

impl TradeOutcome {
    fn sent(events: Vec<VenueEvent>) -> Self {
        Self {
            events,
            ..Self::default()
        }
    }

    fn refused(sentence: String) -> Self {
        Self {
            refusal: Some(TradeRefusal::Ticket(sentence)),
            ..Self::default()
        }
    }

    /// An entry the account refused, typed by who refused it.
    fn refused_entry(refusal: EntryRefusal) -> Self {
        match refusal {
            EntryRefusal::Lock(refusal) => Self {
                refusal: Some(TradeRefusal::Locked(refusal)),
                ..Self::default()
            },
            EntryRefusal::Risk(_) | EntryRefusal::ReverseWaits | EntryRefusal::Plan(_) => {
                Self::refused(refusal.sentence())
            }
        }
    }
}

impl<A: BorrowMut<PaperAccount>> TabPaper<A> {
    /// Run one trade command: the bracket choice, the risk refusal, the
    /// ruler clear and the venue's answer, the same for every caller.
    pub fn execute(&mut self, command: TradeCommand) -> TradeOutcome {
        if let Some(gate) = self.entry_paused(&command) {
            return TradeOutcome {
                refusal: Some(TradeRefusal::Paused(gate)),
                ..TradeOutcome::default()
            };
        }
        // Whatever is not named here waits for the broker venue.
        let waits = !matches!(
            command,
            TradeCommand::Market { .. } | TradeCommand::Place { .. } | TradeCommand::Kill { .. }
        );
        if waits && let Some(refused) = self.core_mut().nothing_goes_out() {
            return TradeOutcome::sent(refused);
        }
        match command {
            TradeCommand::Market { side } => self.market_entry(side),
            TradeCommand::Place { intent } => self.place(*intent),
            TradeCommand::Amend { id, bracket } => {
                match self.core_mut().set_order_bracket(id, *bracket) {
                    Ok(events) => TradeOutcome::sent(events),
                    Err(refusal) => TradeOutcome::refused_entry(EntryRefusal::Lock(refusal)),
                }
            }
            TradeCommand::Cancel { id } => TradeOutcome::sent(self.core_mut().cancel_order(id)),
            TradeCommand::CancelAll => TradeOutcome::sent(self.core_mut().cancel_all_orders()),
            TradeCommand::Protect(input) => match TradeCommand::try_from((*input, self.core())) {
                Ok(bracket) => self.execute(bracket),
                Err(sentence) => self.refused_aloud(sentence.to_string()),
            },
            TradeCommand::SetBracket {
                stop_loss,
                take_profit,
            } => self.protect(stop_loss, take_profit),
            TradeCommand::ClosePartial { quantity } => {
                TradeOutcome::sent(self.core_mut().close_half(quantity))
            }
            TradeCommand::Close => TradeOutcome::sent(self.core_mut().close_position()),
            TradeCommand::Reverse => self.reverse(),
            TradeCommand::Flatten => TradeOutcome::sent(self.core_mut().flatten_by_hand()),
            // Every venue, every chart: the route session's (`BrokerSession::kill`).
            TradeCommand::Kill { .. } => TradeOutcome::refused(KILL_ELSEWHERE.to_owned()),
        }
    }

    /// [`Self::execute`] on behalf of `origin`: what it places, and the
    /// positions and round trips that opens, read as `origin`'s. Every other
    /// surface is the trader's own hand, so the account goes back to it.
    pub fn execute_as(&mut self, command: TradeCommand, origin: TradeOrigin) -> TradeOutcome {
        self.core_mut().set_origin(origin);
        let outcome = self.execute(command);
        self.core_mut().set_origin(TradeOrigin::Trader);
        outcome
    }

    /// [`Self::execute`] for a surface whose answer the toast already
    /// carries.
    pub fn send(&mut self, command: TradeCommand) {
        let _ = self.execute(command);
    }

    /// The ruler's distance was for this trade, so an accepted entry puts it
    /// away; a refused one was no trade, and the distance stays for the retry.
    fn market_entry(&mut self, side: Side) -> TradeOutcome {
        let reference = self.core().mark_price().unwrap_or_default();
        let Some(ticket) = self.parse_bracket(side, reference) else {
            return self.refused_by_toast();
        };
        let env = self.account_env(side, reference);
        match self.core_mut().market_events(side, reference, ticket, &env) {
            Ok(events) => {
                self.desk.ruler.clear();
                TradeOutcome::sent(events)
            }
            // On the chart's strip, not on the toast.
            Err(Some(refusal)) if refusal.rule == SCRIPT_LOCK => {
                TradeOutcome::refused_entry(EntryRefusal::Lock(refusal))
            }
            Err(_) => self.refused_by_toast(),
        }
    }

    /// Levels the caller named win; otherwise the order takes what the
    /// ticket is set to, as a click does. A refusal posts nothing: the caller
    /// reads the sentence from the outcome.
    fn place(&mut self, intent: OrderIntent) -> TradeOutcome {
        let named = intent.bracket;
        let bracket = if named.is_empty() {
            let reference = intent
                .price
                .or_else(|| self.core().mark_price())
                .unwrap_or_default();
            let env = self.account_env(intent.side, reference);
            let quantity = Some(intent.quantity);
            let must_stand = intent.flat_only || intent.kind != EntryKind::Market;
            if let Some(reason) =
                (self.core()).exit_refusal(intent.side, reference, quantity, must_stand, &env)
            {
                return TradeOutcome::refused_entry(EntryRefusal::Plan(reason));
            }
            self.armed_bracket(intent.side, reference, intent.quantity)
        } else {
            named
        };
        match self
            .core_mut()
            .try_place_intent(intent.with_bracket(bracket))
        {
            Ok(events) => {
                // The ruler shaped this one order; the next starts bare.
                self.desk.ruler.clear();
                TradeOutcome::sent(events)
            }
            Err(refusal) => TradeOutcome::refused_entry(refusal),
        }
    }

    /// The account says which way and at what mark; the ticket resolves the
    /// protection for that side, because the offsets are its text. Flat, it
    /// is refused without a toast: a press on nothing stays silent, and a
    /// named caller learns its read went stale.
    fn reverse(&mut self) -> TradeOutcome {
        if self.core().venue().position_unknown() {
            return self.refused_aloud(POSITION_UNKNOWN.to_owned());
        }
        let Some((side, reference)) = self.core().reverse_aim() else {
            return TradeOutcome::refused(NOTHING_TO_REVERSE.to_owned());
        };
        let Some(typed) = self.parse_bracket(side, reference) else {
            return self.refused_by_toast();
        };
        // The leg it opens, without the ruler; the account refuses a plan that
        // cannot be used.
        let size = (self.core().venue().position()).map_or(Decimal::ONE, |open| open.quantity);
        let env = AccountEnv {
            ruler_levels: None,
            ..self.account_env(side, reference)
        };
        let bracket = self.core().aim_bracket(side, reference, size, typed, &env);
        match self.core_mut().try_reverse_position(bracket) {
            Ok(events) => TradeOutcome::sent(events),
            Err(refusal) => {
                self.core_mut().toast_refusal(&refusal);
                TradeOutcome::refused_entry(refusal)
            }
        }
    }

    /// The position's new protection, the lock asked first when its stop
    /// loosens; a refusal is toasted for the card, as a reversal's is.
    fn protect(
        &mut self,
        stop_loss: Option<Decimal>,
        take_profit: Option<Decimal>,
    ) -> TradeOutcome {
        match self.core_mut().set_position_bracket(stop_loss, take_profit) {
            Ok(events) => TradeOutcome::sent(events),
            Err(refusal) => {
                let refusal = EntryRefusal::Lock(refusal);
                self.core_mut().toast_refusal(&refusal);
                TradeOutcome::refused_entry(refusal)
            }
        }
    }

    /// A refusal a press would otherwise meet in silence, toasted in the
    /// route's word.
    fn refused_aloud(&mut self, sentence: String) -> TradeOutcome {
        let word = self.core().route_kind().word();
        self.show_toast(format!("{word}: {sentence}"));
        TradeOutcome::refused(sentence)
    }

    /// A refusal the account already posted as the toast, answered with the
    /// same words.
    fn refused_by_toast(&self) -> TradeOutcome {
        TradeOutcome::refused(self.core().peek_toast().cloned().unwrap_or_default())
    }
}
