//! Firing: judging a closed bar through every gate and turning a signal into an order.

use quantick_engine::{Bar, Side};
use quantick_indicators::javascript::Entry;
use quantick_trading::{Bracket, Command};
use rust_decimal::Decimal;

use super::{
    ArmedState, ArmedStrategy, Execution, Note, Opportunity, Rearm, entry_geometry,
    project_bracket, signal_is_ours,
};
use crate::placement::Placement;
use crate::trigger::Signal;

impl ArmedStrategy {
    /// Feed one closed bar. `region_active` is the caller's answer to "does
    /// the drawing still cover this bar in time?".
    ///
    /// `account_flat` must reflect the whole account, not just this
    /// instance's operation — a bot never trades against an open manual
    /// position, and it decides two things: whether a signal becomes an
    /// order, and whether a live operation has finished.
    ///
    /// It reads as a cross-region coupling, and one region's parked order
    /// muting another region's setup is a real complaint. It cannot be
    /// lifted here: `quantick-sim` models **one** netted position carrying
    /// **one** exit ladder, and a bracketed second entry on the same side
    /// replaces that ladder wholesale (the old legs are cancelled as
    /// `BracketReplaced`) — the first instance keeps a badge reading "in
    /// position" over a position whose protection it no longer owns. Giving each region its own account is
    /// a simulator change, and until it lands this flag is what keeps a
    /// stop attached to the operation that projected it.
    ///
    /// The trigger is fed **unconditionally** so its running averages stay
    /// warm across disarmed stretches; the gates only decide whether a
    /// signal becomes a command.
    pub fn on_closed_bar(
        &mut self,
        bar: &Bar,
        placement: &dyn Placement,
        region_active: bool,
        account_flat: bool,
    ) -> Vec<Command> {
        let signal = self.judge_closed(bar);
        // The *opportunity* is judged for every closed bar, whatever the
        // state machine is doing and whoever holds the account: it is a
        // statement about the setup, not about this instance's ability to
        // act on it. The alarm reads it from here, which is how a trader
        // executing on another platform still hears a signal their spent
        // one-shot instance would never trade.
        // A paused instance has no setups to report, so its alarm stays
        // silent while the ruler keeps warming.
        let judged = signal.as_ref().filter(|_| !self.paused);
        self.last_close_opportunity = judged.and_then(|signal| {
            signal_is_ours(&self.params, region_active, signal).ok()?;
            entry_geometry(&self.params, placement, bar).ok()
        });

        // A live operation ends the moment the account is flat again: its
        // bracket fired, or a human hand closed it — the instance does not
        // care which. Completing before judging the signal lets an Auto
        // instance treat this very bar as a fresh opportunity.
        if self.state == ArmedState::InPosition && account_flat {
            self.state = match self.params.rearm {
                Rearm::OneShot => ArmedState::Done,
                Rearm::Auto => ArmedState::Armed,
            };
        }

        if self.paused || self.state != ArmedState::Armed {
            return Vec::new();
        }
        // Every gate that holds a seen trigger names itself in the note, so
        // the badge never shows a bare "armed" over a force bar that did
        // nothing — the mystery that reads as a broken bot. A bar with no
        // signal clears the note and lets the trigger's own status narrate;
        // `last_hold` is what carries the refusal past it.
        let Some(signal) = signal else {
            self.note = None;
            return Vec::new();
        };
        if let Err(reason) = signal_is_ours(&self.params, region_active, &signal) {
            self.hold(reason);
            return Vec::new();
        }
        // The geometry runs before the account and before the projection: a
        // bar whose body never came near the region could not have traded
        // under any multiplier or any account state, and blaming an
        // unpriceable leg — or a busy account — there sends the trader
        // tuning something that was never the reason. The badge names the
        // gate that actually decided.
        let opportunity = match entry_geometry(&self.params, placement, bar) {
            Ok(opportunity) => opportunity,
            Err(reason) => {
                self.hold(reason);
                return Vec::new();
            }
        };
        // An instance that places no orders stops here, having judged the
        // bar exactly as a trading one would — geometry included, so its
        // badge still names what held a silent alarm. It is not disarmed
        // and not spent: it keeps watching, which is the whole reason a
        // trader arms one.
        if self.params.execution == Execution::AlarmOnly || signal.entry == Entry::RingOnly {
            // Something *was* judged and it qualified, so the standing
            // refusal is spent: a badge reading "last held: opposite side"
            // over a bar that just rang the alarm is the misinformation
            // `last_hold` exists to end.
            self.last_hold = None;
            self.note = Some(Note::Aside(if signal.entry == Entry::RingOnly {
                "alert only — no order placed"
            } else {
                "alarm only — no order placed"
            }));
            return Vec::new();
        }
        if !account_flat {
            self.hold("account not flat");
            return Vec::new();
        }
        // A size the consumer could not read — a ticket that says nothing —
        // holds rather than sending an order the simulator would refuse.
        if self.params.quantity <= Decimal::ZERO {
            self.hold("no order quantity");
            return Vec::new();
        }
        let edge = match opportunity {
            Opportunity::Market => {
                let Some(bracket) = self.project(&signal, signal.reference) else {
                    return Vec::new();
                };
                self.clear_notes();
                self.state = ArmedState::Fired {
                    order_id: None,
                    retest: false,
                };
                return vec![Command::PlaceMarket {
                    side: self.params.side,
                    quantity: self.params.quantity,
                    bracket,
                }];
            }
            Opportunity::Retest { edge } => edge,
        };
        let Some(bracket) = self.project(&signal, edge) else {
            return Vec::new();
        };
        // The projected legs anchor on the trigger bar, but the entry now
        // prices at the edge: a leg that does not clear the edge would be
        // dropped (or rejected) by the simulator, and "never fire
        // unprotected" makes that a reason to hold, not to fire bare.
        let legs_clear_edge = match self.params.side {
            Side::Sell => {
                bracket.stop_loss().is_none_or(|level| level > edge)
                    && bracket.take_profit().is_none_or(|level| level < edge)
            }
            Side::Buy => {
                bracket.stop_loss().is_none_or(|level| level < edge)
                    && bracket.take_profit().is_none_or(|level| level > edge)
            }
        };
        if !legs_clear_edge {
            self.hold("the retest bracket does not clear the edge");
            return Vec::new();
        }
        self.clear_notes();
        self.resting_target = bracket.take_profit().is_some();
        self.state = ArmedState::Fired {
            order_id: None,
            retest: true,
        };
        vec![Command::PlaceLimit {
            side: self.params.side,
            quantity: self.params.quantity,
            price: edge,
            bracket,
            // The projected target doubles as the order's expiry: the move
            // completing without the retest removes the reason to enter.
            cancel_at: bracket.take_profit(),
            // The flat gate held at fire time, but this order can rest for
            // hours: if a human opens a position while it waits, filling
            // would trade against that position — so the simulator stands
            // the order down at its own fill moment instead. "A bot never
            // trades against an open manual position" has to survive the
            // resting window, not just the trigger bar.
            flat_only: true,
        }]
    }

    /// The protective bracket for this signal, or `None` with the reason
    /// already on the badge. A promised leg that cannot be priced is a
    /// reason not to fire, never a reason to fire unprotected — and one
    /// definition of that refusal serves both the market entry and the
    /// retest limit. Fixed distances price off `entry`, where the order
    /// enters, and win over what the signal states; that and the multiples
    /// price off the signal's reference.
    fn project(&mut self, signal: &Signal, entry: Decimal) -> Option<Bracket> {
        let side = self.params.side;
        let bracket = match self.params.bracket {
            // A distance is a multiple of a unit projection.
            Some(legs) => project_bracket(side, entry, Decimal::ONE, legs.gain, legs.stop),
            None => match signal.entry {
                Entry::Unstated => project_bracket(
                    side,
                    signal.reference,
                    signal.projection,
                    self.params.tp_mult,
                    self.params.sl_mult,
                ),
                Entry::Stated { stop, gain } => {
                    project_bracket(side, signal.reference, Decimal::ONE, gain, stop)
                }
                Entry::Invalid => {
                    self.hold("the entry's stop or gain is not a distance");
                    return None;
                }
                // Held above: a ring-only signal never reaches the bracket.
                Entry::RingOnly => return None,
            },
        };
        if bracket.is_none() {
            self.hold("the projection is not priceable");
        }
        bracket
    }
}
