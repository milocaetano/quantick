//! Lifecycle: following an operation through the simulator, disarm, re-arm and the badge line.

use quantick_trading::{Command, VenueEvent};
use rust_decimal::Decimal;

use super::{ArmedState, ArmedStrategy, DisarmReason, HoldReason, Note, Rearm, project_bracket};

impl ArmedStrategy {
    /// Feed simulator events back in, and apply whatever the instance
    /// answers with. Call with the batch returned by applying this
    /// instance's own commands (placement acknowledgements and rejections
    /// are attributed by arrival there), and with every batch the simulator
    /// emits — prints *and* manual commands: a flatten from the human's
    /// hand sweeps the bot's pending entry through the same stream.
    ///
    /// The returned commands are the instance protecting itself: today only
    /// `ClosePosition` when the simulator dropped a promised protective leg
    /// at fill time (`BracketDropped` in the same batch as this instance's
    /// entry fill — netting and the flat gate make that attribution exact).
    /// The market outran the level between trigger close and fill, so the
    /// exit the leg would have taken is executed at the next print, late but
    /// honest, and the instance disarms as [`DisarmReason::ProtectionDropped`].
    /// Applying a returned `ClosePosition` emits no events of its own, so
    /// feeding its (empty) apply-result back is a no-op by construction.
    ///
    /// An instance bracketed by fixed distances ([`StrategyParams::bracket`](super::StrategyParams::bracket))
    /// answers a clean entry fill with a `SetBracket` pricing both legs off
    /// the fill itself, before any later print, so the distances hold from
    /// the price actually paid. Refused, it leaves the legs the order
    /// carried. A fill that dropped a leg is closed as above instead: the
    /// re-price is withdrawn, so no answer can leave the position bare.
    #[must_use]
    pub fn on_sim_events(&mut self, events: &[VenueEvent]) -> Vec<Command> {
        // Whether this batch contains this instance's own entry fill: the
        // window in which a BracketDropped can only be about our bracket.
        let mut my_fill_in_batch = false;
        let mut commands = Vec::new();
        for event in events {
            match (&self.state, event) {
                (
                    ArmedState::Fired {
                        order_id: None,
                        retest,
                    },
                    VenueEvent::Placed(order),
                ) => {
                    self.state = ArmedState::Fired {
                        order_id: Some(order.id),
                        retest: *retest,
                    };
                }
                (ArmedState::Fired { order_id: None, .. }, VenueEvent::Rejected(reason)) => {
                    self.state = ArmedState::Disarmed {
                        reason: DisarmReason::EntryRejected(*reason),
                    };
                }
                (
                    ArmedState::Fired {
                        order_id: Some(id), ..
                    },
                    VenueEvent::Filled(fill),
                ) if fill.role == quantick_trading::FillRole::Entry(*id) => {
                    self.state = ArmedState::InPosition;
                    my_fill_in_batch = true;
                    let at_fill = (self.params.bracket).and_then(|legs| {
                        project_bracket(
                            self.params.side,
                            fill.price,
                            Decimal::ONE,
                            legs.gain,
                            legs.stop,
                        )
                    });
                    if let Some(bracket) = at_fill.filter(|bracket| !bracket.is_empty()) {
                        commands.push(Command::SetBracket {
                            stop_loss: bracket.stop_loss(),
                            take_profit: bracket.take_profit(),
                        });
                    }
                }
                (
                    ArmedState::Fired {
                        order_id: Some(id), ..
                    },
                    VenueEvent::Cancelled { order, reason },
                ) if order.id == *id => {
                    self.state = match reason {
                        // The order's own cancel-at level: the tape reached
                        // the projected target before the retest. No trade
                        // happened — an auto instance goes straight back to
                        // hunting, a one-shot stops with the reason named.
                        quantick_trading::CancelReason::PriceTouched => match self.params.rearm {
                            Rearm::Auto => ArmedState::Armed,
                            Rearm::OneShot => ArmedState::Disarmed {
                                reason: DisarmReason::TargetBeforeRetest,
                            },
                        },
                        // The order stood down because a human's position
                        // occupied the account at its fill moment. An auto
                        // instance returns to hunting (its fire gate will
                        // hold until the account is clean again); one shot
                        // stops with the reason on the badge.
                        quantick_trading::CancelReason::AccountOccupied => {
                            match self.params.rearm {
                                Rearm::Auto => ArmedState::Armed,
                                Rearm::OneShot => ArmedState::Disarmed {
                                    reason: DisarmReason::AccountOccupied,
                                },
                            }
                        }
                        // A human hand (or a reset) swept the entry away;
                        // the bot does not insist.
                        _ => ArmedState::Disarmed {
                            reason: DisarmReason::EntryCancelled,
                        },
                    };
                }
                (ArmedState::InPosition, VenueEvent::BracketDropped { .. }) if my_fill_in_batch => {
                    // "Never fire unprotected" extends past the fill: an
                    // operation whose promised leg could not be priced is
                    // closed, not ridden bare.
                    commands.retain(|command| !matches!(command, Command::SetBracket { .. }));
                    self.state = ArmedState::Disarmed {
                        reason: DisarmReason::ProtectionDropped,
                    };
                    commands.push(Command::ClosePosition);
                }
                _ => {}
            }
        }
        commands
    }

    /// Stop watching, with the reason the badge will show. An in-position
    /// instance hands its operation to the human: the position and its
    /// bracket live on in the simulator untouched.
    ///
    /// A *pending* entry is different — the bot asked for it and no human
    /// ever saw it fill, so the instance sweeps it on the way out: the
    /// returned commands cancel it, and the caller applies them to the
    /// simulator. (Under [`DisarmReason::TimelineReset`] the simulator's
    /// own reset is already cancelling everything with the honest reason,
    /// so nothing is returned — a second cancel would only address an id
    /// that no longer exists.) Before retest limits a pending entry lived
    /// for exactly one print; now it can rest for hours, which is what
    /// makes the sweep worth commanding.
    /// The cancel for this instance's still-pending entry, if one is
    /// resting or queued. One definition of "what the instance owes the
    /// simulator on the way out", shared by [`Self::disarm`] and every
    /// removal path in the consumer — two copies of this match would drift
    /// over the money path.
    #[must_use]
    pub fn pending_entry_cancel(&self) -> Option<Command> {
        match &self.state {
            ArmedState::Fired {
                order_id: Some(id), ..
            } => Some(Command::CancelOrder { id: *id }),
            _ => None,
        }
    }

    #[must_use = "apply the returned cleanup commands to the simulator"]
    pub fn disarm(&mut self, reason: DisarmReason) -> Vec<Command> {
        let cleanup = if matches!(reason, DisarmReason::TimelineReset) {
            Vec::new()
        } else {
            self.pending_entry_cancel().into_iter().collect()
        };
        self.state = ArmedState::Disarmed { reason };
        cleanup
    }

    /// Re-arm from `Done` or `Disarmed`. A live operation (`Fired`,
    /// `InPosition`) cannot be re-armed over; `Armed` is already armed.
    ///
    /// When the disarm reason says the *series itself* changed under the
    /// ruler ([`DisarmReason::resets_series`]) the trigger's running window
    /// is reset too: an average blending bodies from two different tapes
    /// would judge with a ruler no chart shows. The honest cost is a fresh
    /// warmup — which the consumer can pay down with [`Self::warm`] — and
    /// the badge narrates whatever remains.
    pub fn rearm(&mut self) {
        match &self.state {
            ArmedState::Disarmed { reason } if reason.resets_series() => {
                self.trigger.reset();
                self.closed.clear();
                self.clear_notes();
                self.state = ArmedState::Armed;
            }
            ArmedState::Done | ArmedState::Disarmed { .. } => {
                self.clear_notes();
                self.state = ArmedState::Armed;
            }
            ArmedState::Armed | ArmedState::Fired { .. } | ArmedState::InPosition => {}
        }
    }

    /// The refusal standing over this instance: the reason, and whether it
    /// is about the bar that just closed.
    ///
    /// Both halves, because the reason alone is a claim about *now* and a
    /// standing refusal is not one. "account not flat" printed flat over an
    /// account the trader has since closed out of is the badge saying the
    /// bot is blocked when it is not — the same misinformation in the
    /// opposite direction from the silence this exists to end. A surface
    /// that shows a stale reason owes it a word (`last held`), and one with
    /// no room for that word shows only the fresh one.
    ///
    /// Handed out unframed so every surface phrases it for itself, and so
    /// an operator that is not looking at any of them can compare a value
    /// instead of parsing English out of `status_line`.
    #[must_use]
    pub fn hold_reason(&self) -> Option<HoldReason> {
        match self.note {
            Some(Note::Held(reason)) => Some(HoldReason {
                reason,
                fresh: true,
            }),
            Some(Note::Aside(_)) => None,
            None => self.last_hold.map(|reason| HoldReason {
                reason,
                fresh: false,
            }),
        }
    }

    /// One line for the on-chart badge.
    #[must_use]
    pub fn status_line(&self) -> String {
        if self.paused && self.state == ArmedState::Armed {
            return "paused".to_owned();
        }
        match &self.state {
            // Fresh first: the bar just judged is the most useful sentence
            // there is. Once it has passed, the ruler's live reading leads
            // and the last refusal rides behind it — the trader reads this
            // badge after the move, not during it.
            ArmedState::Armed => match (self.note, self.last_hold) {
                (Some(note), _) => format!("armed · {}", note.line()),
                (None, Some(held)) => {
                    format!("armed · {} · last held: {held}", self.trigger.status())
                }
                (None, None) => format!("armed · {}", self.trigger.status()),
            },
            ArmedState::Fired { retest: false, .. } => "fired · waiting for fill".to_owned(),
            // Only promise the self-cancel when the order actually carries
            // one: without a take-profit leg there is no target level.
            ArmedState::Fired { retest: true, .. } => {
                let wants_target = self
                    .params
                    .bracket
                    .map_or(self.params.tp_mult, |legs| legs.gain);
                if wants_target > Decimal::ZERO {
                    "retest limit resting at the edge · cancels at target".to_owned()
                } else {
                    "retest limit resting at the edge · until filled or disarmed".to_owned()
                }
            }
            ArmedState::InPosition => "in position".to_owned(),
            ArmedState::Done => "done · one shot".to_owned(),
            ArmedState::Disarmed { reason } => reason.label().to_owned(),
        }
    }
}
