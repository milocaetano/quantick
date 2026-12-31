//! Which exits the ticket's next entry rests with, and why it may not go.
//!
//! Contract: one resolution, [`PaperAccount::exits_for`], answers the order,
//! the chart's projection and the ticket's card. A selected plan that is
//! invalid or cannot resolve refuses whatever would open or add to a
//! position, and any resting order; it never falls through to the typed
//! offsets. The ruler's levels and a market order that only reduces do not use
//! the plan.

use quantick_engine::Side;
use quantick_trading::Bracket;
use rust_decimal::Decimal;

use super::{AccountEnv, PaperAccount};
use crate::order_strategies::{ExitLeg, OrderStrategy, StrategyError, exit_legs};
use crate::route::Route;

/// The ticket's "Exit plan" selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExitChoice {
    /// The typed stop and target.
    #[default]
    Manual,
    /// Neither stop nor target.
    None,
    /// One kept plan, by index.
    Plan(usize),
}

/// A price to resolve distances around before the first print.
const NO_MARK_REFERENCE: Decimal = Decimal::from_parts(1_000_000, 0, 0, false, 0);

impl PaperAccount {
    #[must_use]
    pub fn exit_choice(&self) -> ExitChoice {
        self.exit
    }

    /// The selector's own words, saying so when the saved plans were not read.
    #[must_use]
    pub fn exit_name(&self) -> String {
        let name = self.choice_name();
        if self.plans_unread {
            format!("{name} - saved plans not read")
        } else {
            name
        }
    }

    /// Whether the saved plans' own file could not be read.
    #[must_use]
    pub fn plans_unread(&self) -> bool {
        self.plans_unread
    }

    pub fn set_plans_unread(&mut self, unread: bool) {
        self.plans_unread = unread;
    }

    /// The selector's word for the choice.
    fn choice_name(&self) -> String {
        match self.exit {
            ExitChoice::Manual => "Manual".to_owned(),
            ExitChoice::None => "None".to_owned(),
            ExitChoice::Plan(index) => {
                (self.strategies.get(index)).map_or_else(String::new, |plan| plan.name.clone())
            }
        }
    }

    pub fn choose_exit(&mut self, exit: ExitChoice) {
        self.exit = exit;
    }

    /// Every entry of the "Exit plan" list: what it chooses, its name, its hint.
    #[must_use]
    pub fn exit_choices(&self) -> Vec<(ExitChoice, String, String)> {
        let tick = self.points_tick();
        let fixed = [
            (ExitChoice::None, "None", ""),
            (ExitChoice::Manual, "Manual", "type stop and target"),
        ];
        let plans = self.order_strategies().iter().enumerate();
        (fixed.into_iter())
            .map(|(exit, name, hint)| (exit, name.to_owned(), hint.to_owned()))
            .chain(plans.map(|(i, plan)| (ExitChoice::Plan(i), plan.name.clone(), plan.hint(tick))))
            .collect()
    }

    /// The selected plan's index, if a plan is selected.
    #[must_use]
    pub fn selected_strategy(&self) -> Option<usize> {
        match self.exit {
            ExitChoice::Plan(index) => Some(index),
            ExitChoice::Manual | ExitChoice::None => None,
        }
    }

    /// The selected plan, if any.
    #[must_use]
    pub fn selected_order_strategy(&self) -> Option<&OrderStrategy> {
        self.strategies.get(self.selected_strategy()?)
    }

    /// The bracket an entry of `quantity` at `price` rests with: the ruler
    /// first (the most recent gesture), then what the selector says. `ticket`
    /// is the typed offsets, read only in [`ExitChoice::Manual`].
    ///
    /// # Errors
    ///
    /// Why the selected plan cannot be used.
    pub fn exits_for(
        &self,
        side: Side,
        price: Decimal,
        quantity: Decimal,
        ticket: Bracket,
        env: &AccountEnv,
    ) -> Result<Bracket, StrategyError> {
        if let Some((stop, target)) = env.ruler_levels {
            return Ok(Bracket::whole(Some(stop), Some(target)));
        }
        match self.exit {
            ExitChoice::Manual => Ok(ticket),
            ExitChoice::None => Ok(Bracket::none()),
            ExitChoice::Plan(_) => match self.selected_order_strategy() {
                Some(plan) => plan.resolve(side, price, quantity, self.tick()),
                None => Ok(ticket),
            },
        }
    }

    /// Why the selected plan cannot resolve for this order, whatever the
    /// order does to the position.
    #[must_use]
    pub fn plan_error(
        &self,
        side: Side,
        price: Decimal,
        quantity: Decimal,
    ) -> Option<StrategyError> {
        let plan = self.selected_order_strategy()?;
        if price <= Decimal::ZERO {
            return plan.validate().err();
        }
        plan.resolve(side, price, quantity, self.tick()).err()
    }

    /// The sentence refusing a plan that cannot be used.
    #[must_use]
    pub fn plan_sentence(&self, error: StrategyError) -> String {
        let name = self.selected_order_strategy().map_or("", |plan| &plan.name);
        format!("exit plan {name} - {}", error.advice())
    }

    /// Why an entry is refused for the selected plan: it cannot be used, and
    /// the order opens, adds or stays behind. `must_stand` is an order that
    /// rests or may only open, so reducing does not excuse it; an unknown
    /// `quantity` is taken as opening.
    #[must_use]
    pub fn exit_refusal(
        &self,
        side: Side,
        price: Decimal,
        quantity: Option<Decimal>,
        must_stand: bool,
        env: &AccountEnv,
    ) -> Option<String> {
        if env.ruler_levels.is_some() {
            return None;
        }
        let error = self.plan_error(side, price, quantity.unwrap_or(Decimal::ONE))?;
        let reduces = !must_stand && quantity.is_some_and(|q| self.only_reduces(side, q));
        (!reduces).then(|| self.plan_sentence(error))
    }

    /// What one tick is worth in points, `None` while nothing has said what
    /// the instrument's tick is.
    #[must_use]
    pub fn points_tick(&self) -> Option<Decimal> {
        let broker = self.price_tick.filter(|_| self.route_kind() != Route::Sim);
        broker.or_else(|| self.venue.mark_price().map(|_| self.tick()))
    }

    /// The exits `plan` would rest for `quantity` at the market, by the same
    /// resolution an order takes.
    ///
    /// # Errors
    ///
    /// Why the plan cannot be used.
    pub fn plan_preview(
        &self,
        plan: &OrderStrategy,
        quantity: Decimal,
    ) -> Result<Vec<ExitLeg>, StrategyError> {
        let mark = self.venue.mark_price().unwrap_or(NO_MARK_REFERENCE);
        let bracket = plan.resolve(Side::Buy, mark, quantity, self.tick())?;
        Ok(exit_legs(&bracket, mark, quantity))
    }
}

#[cfg(test)]
#[path = "exit_plan_tests.rs"]
mod tests;
