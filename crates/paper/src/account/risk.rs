//! Sizing the entry and pricing the protection around it.
//!
//! The arithmetic half of the account: how many contracts the capital and
//! the risk-per-trade setting allow, what stop and target are worth in money,
//! where the bracket's prices land and how they are snapped. Nothing here
//! reaches a venue or draws; placement is [`super::orders`].

use quantick_engine::Side;
use quantick_trading::{
    Bracket, Currency, InstrumentMoney, Money, OcoId, OrderIntent, OrderRole, Position,
};
use rust_decimal::Decimal;

use super::{AccountEnv, PaperAccount};
use crate::format::fmt_decimal;
use crate::pnl::{PnlBook, PnlSettings};
use crate::risk_sizing::{self, Capital, InstrumentBook, RiskSettings};
use crate::route::Route;

/// The risk lock refused an order. Typed so a non-human caller can branch
/// without reading English; [`Self::sentence`] is the one wording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RiskRefusal {
    /// What the order would lose at its stop went over the risk per trade,
    /// both in the instrument's currency.
    OverBudget { risk: Money, budget: Money },
    /// The risk per trade is an amount in another currency than the
    /// instrument's. Nothing here converts, so an order whose stop the lock
    /// measures is refused; one with no stop goes out, as in one currency.
    InAnotherCurrency { budget: Money, instrument: Currency },
}

impl RiskRefusal {
    /// The refusal as the trader reads it.
    #[must_use]
    pub fn sentence(&self) -> String {
        match self {
            Self::OverBudget { risk, budget } => format!(
                "this order risks {} {} - over your {} {} risk per trade. Raise the risk, or turn the lock off.",
                crate::format::fmt_decimal(risk.amount),
                risk.currency.code(),
                crate::format::fmt_decimal(budget.amount),
                budget.currency.code(),
            ),
            Self::InAnotherCurrency { budget, instrument } => format!(
                "{} - nothing here converts between currencies. Set a risk in {}, or turn the lock off.",
                risk_sizing::currency_mismatch(budget, instrument),
                instrument.code()
            ),
        }
    }
}

/// The risk surface's three editable halves and the symbol they are read
/// for, borrowed together: three `&mut self` accessors could never be held at once.
pub struct RiskEditor<'a> {
    /// The instrument the book entry being edited belongs to.
    pub symbol: &'a str,
    /// What one trade may lose, and whether the lock stands.
    pub settings: &'a mut RiskSettings,
    /// The declared practice capital, one amount per currency.
    pub capital: &'a mut Capital,
    /// What one point of each instrument is worth, by bare symbol.
    pub book: &'a mut InstrumentBook,
    /// The catalog's money for the symbol, shown until the trader declares their own.
    pub seeded: Option<InstrumentMoney>,
}

impl PaperAccount {
    /// The bracket an entry would carry at this size: the ruler first (the most
    /// recent gesture), then the armed strategy, then the ticket's own offsets.
    pub fn aim_bracket(
        &self,
        side: Side,
        price: Decimal,
        quantity: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> Bracket {
        if let Some((stop, target)) = env.ruler_levels {
            return Bracket::whole(Some(stop), Some(target));
        }
        if let Some(strategy) = self.selected_order_strategy() {
            // An invalid strategy falls through rather than blocking the trade;
            // the ticket names the reason beside the selector.
            if let Ok(bracket) = strategy.resolve(side, price, quantity, self.tick()) {
                return bracket;
            }
        }
        ticket
    }

    /// What the risk per trade makes of an entry, and the bracket it would rest with.
    pub fn risk_sized(
        &self,
        side: Side,
        reference: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> (risk_sizing::RiskState, Bracket) {
        risk_sizing::sized_for_aim(
            &risk_sizing::RiskContext {
                settings: &self.risk,
                capital: &self.capital,
                book: self.pnl_book(),
                symbol: &self.symbol,
            },
            side,
            reference,
            &|quantity| self.aim_bracket(side, reference, quantity, ticket, env),
        )
    }

    /// What the risk per trade says about the entry the aim is holding.
    pub fn risk_state(
        &self,
        side: Side,
        reference: Decimal,
        env: &AccountEnv,
    ) -> risk_sizing::RiskState {
        let ticket = env.form.bracket(side, reference);
        self.risk_sized(side, reference, ticket, env).0
    }

    /// The risk read, and whether it blocks an entry.
    pub fn risk_report(&self, env: &AccountEnv) -> (risk_sizing::RiskState, bool) {
        let reference = self.mark_price().unwrap_or_default();
        let state = self.risk_state(Side::Buy, reference, env);
        let blocks = state.blocks_entry(self.risk.lock);
        (state, blocks)
    }

    /// The bracket an armed entry would carry, at this size.
    pub fn armed_bracket(
        &self,
        side: Side,
        reference: Decimal,
        quantity: Decimal,
        env: &AccountEnv,
    ) -> Bracket {
        let ticket = env.form.bracket(side, reference);
        self.aim_bracket(side, reference, quantity, ticket, env)
    }

    /// The size and bracket an entry takes, or nothing with the reason posted.
    pub fn entry_size(
        &mut self,
        side: Side,
        reference: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> Option<(Decimal, Bracket)> {
        let (state, resting) = self.risk_sized(side, reference, ticket, env);
        if state.blocks_entry(self.risk.lock) {
            let word = self.route_kind().word();
            self.set_toast(format!("{word}: {}", state.sentence()));
            return None;
        }
        if let Some(quantity) = state.derived_quantity() {
            return Some((quantity, resting));
        }
        // Off, or nothing to size against: the typed quantity rules, and an
        // unparsable one complains in the ticket's own words, after the route's.
        match env.form.quantity.clone() {
            Ok(quantity) => Some((
                quantity,
                self.aim_bracket(side, reference, quantity, ticket, env),
            )),
            Err(complaint) => {
                let word = self.route_kind().word();
                self.set_toast(format!("{word}: {complaint}"));
                None
            }
        }
    }

    /// Why the lock refuses this intent, when it does. Measures the intent's
    /// *own* protection and quantity, not the ticket's; an intent with a
    /// stop it can measure is refused against a budget in another currency.
    pub fn risk_refusal(&self, intent: &OrderIntent) -> Option<RiskRefusal> {
        if !self.risk.lock || self.risk.basis == risk_sizing::RiskBasis::Off {
            return None;
        }
        let reference = intent
            .price
            .or_else(|| self.venue.mark_price())
            .unwrap_or_default();
        let money = self.symbol_money()?;
        let risk = quantick_trading::risk_at(
            intent.side,
            reference,
            &intent.bracket,
            intent.quantity,
            money,
        )
        .ok()?;
        let budget = match risk_sizing::budget_for(&self.risk, &self.capital, &money.currency) {
            Ok(budget) => budget,
            Err(risk_sizing::BudgetRefusal::AmountInAnotherCurrency { budget, instrument }) => {
                return Some(RiskRefusal::InAnotherCurrency { budget, instrument });
            }
            Err(_) => return None,
        };
        (risk.amount > budget.amount).then_some(RiskRefusal::OverBudget { risk, budget })
    }

    /// The refusal as the sentence the trader reads, for a refused `trade.order.place`.
    #[must_use]
    pub fn risk_refusal_for(&self, intent: &OrderIntent) -> Option<String> {
        self.risk_refusal(intent).map(|refusal| refusal.sentence())
    }

    /// Whether a launch hook owns the risk per trade for this run, in which
    /// case the stored settings must not be fanned back over it.
    #[must_use]
    pub fn risk_from_hook(&self) -> bool {
        self.risk_from_hook
    }

    pub fn risk_settings(&self) -> &RiskSettings {
        &self.risk
    }

    /// Replace the risk per trade. App-wide: a ceiling set in one tab holds in all.
    pub fn set_risk_settings(&mut self, risk: RiskSettings) {
        self.risk = risk;
    }

    pub fn capital(&self) -> &Capital {
        &self.capital
    }

    pub fn set_capital(&mut self, capital: Capital) {
        self.capital = capital;
    }

    /// What one point of each instrument is worth, by bare symbol.
    pub fn instrument_money(&self) -> &InstrumentBook {
        &self.instrument_money
    }

    pub fn set_instrument_money(&mut self, book: InstrumentBook) {
        self.instrument_money = book;
    }

    /// Follow the tab's feed. Only a trader's catalog entry that names
    /// its `feeds` asks it; every shipped entry prices any tab alike.
    pub fn set_feed(&mut self, feed: &str) {
        if self.feed != feed {
            feed.clone_into(&mut self.feed);
        }
    }

    /// The money this account's symbol is sized and read in: the trader's
    /// declared record, else the instrument catalog's, else none.
    #[must_use]
    pub fn symbol_money(&self) -> Option<&InstrumentMoney> {
        self.pnl_book().money(&self.symbol)
    }

    /// The instrument catalog and the trader's P&L display choice.
    #[must_use]
    pub fn pnl_settings(&self) -> &PnlSettings {
        &self.pnl
    }

    /// Replace them. App-wide, like the risk settings beside them.
    pub fn set_pnl_settings(&mut self, pnl: PnlSettings) {
        self.pnl = pnl;
    }

    /// Where any symbol's P&L units are looked up from this account.
    #[must_use]
    pub fn pnl_book(&self) -> PnlBook<'_> {
        PnlBook {
            declared: &self.instrument_money,
            catalog: &self.pnl.catalog,
            feed: &self.feed,
        }
    }

    /// The risk settings, capital and instrument book, borrowed together; see [`RiskEditor`].
    pub fn risk_editor(&mut self) -> RiskEditor<'_> {
        RiskEditor {
            symbol: &self.symbol,
            settings: &mut self.risk,
            capital: &mut self.capital,
            book: &mut self.instrument_money,
            seeded: self
                .pnl
                .catalog
                .lookup(&self.feed, &self.symbol)
                .map(|spec| spec.money.clone()),
        }
    }

    /// What actually guards the open position, whatever shape it is in: under a
    /// ladder its own `stop_loss`/`take_profit` are `None`, so the working legs are
    /// folded back into a bracket, grouped by OCO id (a rung) in placement order.
    pub fn position_bracket(&self, position: &Position) -> Bracket {
        let mut parts: Vec<(OcoId, quantick_trading::ExitPart)> = Vec::new();
        for leg in self
            .venue
            .working_orders()
            .iter()
            .filter(|order| order.is_protective())
        {
            let (Some(level), Some(oco)) = (leg.price, leg.oco) else {
                continue;
            };
            let at = match parts.iter().position(|(id, _)| *id == oco) {
                Some(at) => at,
                None => {
                    parts.push((
                        oco,
                        quantick_trading::ExitPart {
                            quantity: Some(leg.quantity),
                            stop_loss: None,
                            take_profit: None,
                        },
                    ));
                    parts.len() - 1
                }
            };
            let part = &mut parts[at].1;
            match leg.role {
                OrderRole::StopLoss => part.stop_loss = Some(level),
                OrderRole::TakeProfit => part.take_profit = Some(level),
                OrderRole::Entry => {}
            }
        }
        if parts.is_empty() {
            return Bracket::whole(position.stop_loss, position.take_profit);
        }
        let rungs: Vec<quantick_trading::ExitPart> =
            parts.into_iter().map(|(_, part)| part).collect();
        Bracket::ladder(&rungs)
            .unwrap_or_else(|_| Bracket::whole(position.stop_loss, position.take_profit))
    }

    /// The step an instrument gets before anyone names one: half a basis point
    /// of the mark, rounded *up* the 1-2-5 ladder to whole ticks, never below one.
    #[must_use]
    pub fn derived_ruler_step(&self) -> Decimal {
        let tick = self.tick();
        let Some(mark) = self.venue.mark_price() else {
            return tick;
        };
        let wanted = mark.saturating_mul(RULER_DEFAULT_STEP_FRACTION);
        if wanted <= tick {
            return tick;
        }
        // Climb the 1-2-5 ladder in units of a tick until it covers `wanted`.
        let mut multiple = Decimal::ONE;
        loop {
            for rung in [Decimal::ONE, Decimal::TWO, Decimal::from(5)] {
                let step = tick.saturating_mul(multiple).saturating_mul(rung);
                if step >= wanted {
                    return step;
                }
            }
            multiple = multiple.saturating_mul(Decimal::TEN);
            if multiple > Decimal::from(1_000_000) {
                return wanted.round_dp(tick.scale());
            }
        }
    }

    /// Round a pointer price to the mark's precision, so a dragged line lands on
    /// a price the instrument can print. A broker route with a known tick snaps to
    /// that grid instead: B3 refuses an off-grid stop or target (10016).
    pub fn snap(&self, price: f64) -> Decimal {
        if let Some(tick) = self.price_tick
            && self.route_kind() != Route::Sim
            && let Some(steps) =
                Decimal::from_f64_retain(price).and_then(|price| price.checked_div(tick))
        {
            return steps
                .round()
                .saturating_mul(tick)
                .round_dp(tick.scale())
                .normalize();
        }
        // The instrument's own precision learned from the tape, not the raw
        // scale of the last print (`79172.37000000` would put eight decimals
        // on every level). The ruler and ladders step in the same tick.
        let places = if self.venue.mark_price().is_some() {
            self.tick_scale
        } else {
            SNAP_FALLBACK_DECIMALS
        };
        Decimal::from_f64_retain(price)
            .unwrap_or_default()
            .round_dp(places)
            .normalize()
    }

    /// One tick of the instrument, read from the mark as [`Self::snap`] reads it,
    /// so the ruler steps in the units a drag lands on.
    #[must_use]
    pub fn tick_size(&self) -> Decimal {
        self.tick()
    }

    pub fn tick(&self) -> Decimal {
        let places = if self.venue.mark_price().is_some() {
            self.tick_scale
        } else {
            SNAP_FALLBACK_DECIMALS
        };
        Decimal::new(1, places)
    }

    /// Tell the account its instrument's price tick (`None` when the host
    /// knows none); a tick that is not positive is no tick.
    pub fn set_price_tick(&mut self, tick: Option<Decimal>) {
        self.price_tick = tick.filter(|tick| *tick > Decimal::ZERO);
    }

    /// The size one stepper press moves, for the hover that promises it.
    pub fn quantity_step_hint(&self, notches: Decimal) -> String {
        let unit = self
            .symbol_money()
            .map_or(Decimal::ONE, |money| money.size_step);
        fmt_decimal(notches.saturating_mul(unit))
    }
}
/// The step a notch walks when the trader has named none, as a fraction of
/// the mark: half a basis point, since volatility scales with price.
const RULER_DEFAULT_STEP_FRACTION: Decimal = Decimal::from_parts(5, 0, 0, false, 5);

/// Price precision for snapped drags before any print reveals the
/// instrument's own (two decimals, the crypto-major default).
const SNAP_FALLBACK_DECIMALS: u32 = 2;
