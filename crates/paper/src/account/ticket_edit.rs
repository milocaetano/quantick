//! The ticket's money settings as a named call edits them.
//!
//! `trade.set_risk` and `trade.set_instrument_money` change what the ticket's
//! fields do. Validation lives here so a host only hands input over: the
//! refusals are the account's sentences, and a refused edit changes nothing.
//! An agent may tighten the risk per trade but never loosen it
//! ([`RiskEdit::loosening`]), nor shrink the risk an entry measures
//! ([`MoneyEdit::loosening`]); the trader's own edit is never judged.

use crate::error::PaperError;
use quantick_trading::{Currency, InstrumentMoney};
use rust_decimal::Decimal;

use super::PaperAccount;
use crate::pnl::PnlBook;
use crate::risk_sizing::{Capital, RiskBasis, RiskDraft, RiskSettings};
use crate::route::Actor;

/// A risk-per-trade change, validated before any account is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiskEdit {
    pub basis: RiskBasis,
    /// The fixed amount one trade may lose; `None` keeps the current one.
    pub amount: Option<Decimal>,
    /// The share of capital one trade may lose; `None` keeps the current one.
    pub percent: Option<Decimal>,
    /// The lock; `None` keeps the current one.
    pub lock: Option<bool>,
    /// The capital to declare and its currency. A zero or negative amount
    /// clears that currency's declaration.
    pub capital: Option<(Decimal, Currency)>,
    /// The currency the call named, which stamps a new amount.
    pub currency: Option<Currency>,
}

/// The fields of a risk-per-trade change as typed text; numbers are decimal strings.
#[derive(Debug, Clone, Copy, Default)]
pub struct RiskEditText<'a> {
    /// `off`, `amount` or `percent`.
    pub basis: &'a str,
    pub amount: Option<&'a str>,
    pub percent: Option<&'a str>,
    pub capital: Option<&'a str>,
    /// The capital's currency code.
    pub currency: Option<&'a str>,
    pub lock: Option<bool>,
}

fn decimal(field: &str, text: Option<&str>) -> Result<Option<Decimal>, PaperError> {
    text.map(|text| {
        Decimal::from_str_exact(text.trim())
            .map_err(|_| PaperError::invalid(format!("{field} must be a decimal")))
    })
    .transpose()
}

fn currency(code: &str) -> Result<Currency, PaperError> {
    Currency::new(code).ok_or_else(|| PaperError::invalid("currency must not be blank"))
}

impl RiskEdit {
    /// Read a change from text, refusing what the ticket's fields refuse.
    ///
    /// # Errors
    ///
    /// The sentence a caller reads: an unknown basis, a field that is not a
    /// decimal, a risk at or below zero, or a capital without its currency
    /// (or a currency without its capital).
    pub fn parse(text: RiskEditText<'_>) -> Result<Self, PaperError> {
        let basis = RiskBasis::from_token(text.basis)
            .ok_or_else(|| PaperError::invalid("basis must be `off`, `amount` or `percent`"))?;
        let amount = decimal("amount", text.amount)?;
        let percent = decimal("percent", text.percent)?;
        let capital = decimal("capital", text.capital)?;
        // Refused like the UI and the launch hook do: a non-positive risk would
        // persist, fan to every tab and survive a restart.
        for (field, value) in [("amount", amount), ("percent", percent)] {
            if value.is_some_and(|value| value <= Decimal::ZERO) {
                return Err(PaperError::invalid(format!("{field} must be above zero")));
            }
        }
        // A capital with no currency has nothing to be keyed by, and a
        // currency with no capital declares nothing. Both or neither.
        let (capital, currency) = match (capital, text.currency) {
            (Some(amount), Some(code)) => {
                let currency = currency(code)?;
                (Some((amount, currency.clone())), Some(currency))
            }
            (None, None) => (None, None),
            _ => {
                return Err(PaperError::invalid(
                    "capital and currency go together - nothing here converts \
                            between currencies",
                )
                .to_owned());
            }
        };
        Ok(Self {
            basis,
            amount,
            percent,
            lock: text.lock,
            capital,
            currency,
        })
    }
}

impl RiskEdit {
    /// Why an agent may not make this edit over `risk` and `capital` on an
    /// instrument priced in `instrument`: it takes the lock down, moves the
    /// basis off the one in force, raises the amount or percent in force,
    /// stamps the amount in force with another currency, or with one where
    /// none was (it moves which instruments the amount sizes, and with the
    /// lock off an amount in another currency sizes nothing), or raises or
    /// clears a capital a percent risk is sized on. `None` while it only
    /// tightens or leaves things be.
    #[must_use]
    pub fn loosening(
        &self,
        risk: &RiskSettings,
        capital: &Capital,
        instrument: Option<&Currency>,
    ) -> Option<String> {
        if risk.lock && self.lock == Some(false) {
            return Some(
                "an agent may not take the risk lock down - only the trader can".to_owned(),
            );
        }
        if risk.basis != RiskBasis::Off && self.basis != risk.basis {
            return Some(format!(
                "an agent may not change the risk per trade from {} - only the trader can",
                risk.basis.token()
            ));
        }
        let raised = |asked: Option<Decimal>, was: Decimal| asked.is_some_and(|asked| asked > was);
        let stamped = (self.currency.as_ref()).or(instrument);
        match risk.basis {
            // An amount saved with no currency sizes every instrument, so
            // stamping one is a move too.
            RiskBasis::Amount
                if self.amount.is_some() && stamped != risk.amount_currency.as_ref() =>
            {
                return Some(
                    "an agent may not move the risk per trade to another currency - only the trader can"
                        .to_owned(),
                );
            }
            RiskBasis::Amount if raised(self.amount, risk.amount) => {
                return Some(format!(
                    "an agent may not raise the risk per trade above {}",
                    crate::format::fmt_decimal(risk.amount)
                ));
            }
            RiskBasis::PercentOfCapital if raised(self.percent, risk.percent) => {
                return Some(format!(
                    "an agent may not raise the risk per trade above {}%",
                    crate::format::fmt_decimal(risk.percent)
                ));
            }
            _ => {}
        }
        let (amount, currency) = self.capital.as_ref()?;
        let was = capital.get(currency.code())?;
        let loosens = *amount <= Decimal::ZERO || amount > was;
        (risk.basis == RiskBasis::PercentOfCapital && loosens).then(|| {
            format!(
                "an agent may not raise or clear the {} capital a percent risk is sized on",
                currency.code()
            )
        })
    }
}

impl PaperAccount {
    /// Apply a validated risk-per-trade change by `actor`.
    ///
    /// # Errors
    ///
    /// An agent's edit that loosens the risk ([`RiskEdit::loosening`]);
    /// nothing changed.
    pub fn apply_risk_edit(&mut self, edit: RiskEdit, actor: Actor) -> Result<(), PaperError> {
        // Read before the mutation so it describes the instrument the caller
        // was looking at.
        let instrument_currency = self.symbol_money().map(|money| money.currency.clone());
        if actor == Actor::Agent
            && let Some(refusal) = edit.loosening(
                self.risk_settings(),
                self.capital(),
                instrument_currency.as_ref(),
            )
        {
            return Err(PaperError::refused(refusal));
        }
        let mut risk = self.risk_settings().clone();
        risk.basis = edit.basis;
        if let Some(amount) = edit.amount {
            risk.amount = amount;
            // Stamped with the currency it was entered in, never left to
            // adopt whichever instrument a tab happens to be on later.
            risk.amount_currency = edit.currency.or(instrument_currency);
        }
        if let Some(percent) = edit.percent {
            risk.percent = percent;
        }
        if let Some(lock) = edit.lock {
            risk.lock = lock;
        }
        self.set_risk_settings(risk);
        if let Some((amount, currency)) = edit.capital {
            let mut declared = self.capital().clone();
            if amount > Decimal::ZERO {
                declared.insert(currency.code().to_owned(), amount);
            } else {
                declared.remove(currency.code());
            }
            self.set_capital(declared);
        }
        Ok(())
    }

    /// Read a declaration of what a point of `symbol` (the chart's own
    /// when `None` or blank) is worth; any of the three facts missing
    /// clears it: half a declaration is no declaration.
    ///
    /// # Errors
    ///
    /// No symbol to declare for, a fact that is not a positive decimal, or a
    /// blank currency.
    pub fn money_edit(
        &self,
        symbol: Option<&str>,
        point_value: Option<&str>,
        size_step: Option<&str>,
        currency_code: Option<&str>,
    ) -> Result<MoneyEdit, PaperError> {
        let symbol = match symbol.map(str::trim) {
            Some(symbol) if !symbol.is_empty() => symbol.to_owned(),
            _ => self.symbol().to_owned(),
        };
        if symbol.is_empty() {
            return Err(PaperError::invalid(
                "no chart symbol to declare money for - name one",
            ));
        }
        let (Some(point_value), Some(size_step), Some(code)) =
            (point_value, size_step, currency_code)
        else {
            return Ok(MoneyEdit {
                symbol,
                money: None,
            });
        };
        let parse = |field: &str, text: &str| {
            Decimal::from_str_exact(text.trim())
                .map_err(|_| PaperError::invalid(format!("{field} must be a decimal")))
        };
        let point_value = parse("point_value", point_value)?;
        let size_step = parse("size_step", size_step)?;
        if point_value <= Decimal::ZERO || size_step <= Decimal::ZERO {
            return Err(PaperError::invalid(
                "point_value and size_step must both be above zero",
            ));
        }
        let currency = currency(code)?;
        // A declaration reaches every feed's tab, so it keeps the strictest
        // limits any of them reads the symbol with now: declared, else that
        // feed's catalog entry.
        let mut strictest: Option<InstrumentMoney> = None;
        for money in every_feed(&self.pnl_book()).filter_map(|book| book.money(&symbol)) {
            let limits = strictest.get_or_insert_with(|| money.clone());
            limits.min_size = limits.min_size.max(money.min_size);
            limits.max_size = match (limits.max_size, money.max_size) {
                (Some(kept), Some(other)) => Some(kept.min(other)),
                (kept, other) => kept.or(other),
            };
        }
        let money = InstrumentMoney::declared(
            (currency.code(), point_value, size_step),
            strictest.as_ref(),
        )
        .ok_or_else(|| PaperError::invalid("currency must not be blank"))?;
        Ok(MoneyEdit {
            symbol,
            money: Some(money),
        })
    }

    /// Apply a validated declaration by `actor`.
    ///
    /// # Errors
    ///
    /// An agent's declaration that shrinks the risk an entry measures or
    /// relaxes its size limits on any feed ([`MoneyEdit::loosening`]);
    /// nothing changed.
    pub fn apply_money_edit(&mut self, edit: MoneyEdit, actor: Actor) -> Result<(), PaperError> {
        if actor == Actor::Agent
            && let Some(refusal) = edit.loosening(&self.pnl_book())
        {
            return Err(PaperError::refused(refusal));
        }
        let mut book = self.instrument_money().clone();
        match edit.money {
            Some(money) => book.insert(edit.symbol, money),
            None => book.remove(&edit.symbol),
        };
        self.set_instrument_money(book);
        Ok(())
    }
}

impl PaperAccount {
    /// The risk surface for the ticket to draw on; see [`RiskDraft`].
    #[must_use]
    pub fn risk_draft(&self) -> RiskDraft {
        RiskDraft {
            symbol: self.symbol().to_owned(),
            settings: self.risk_settings().clone(),
            capital: self.capital().clone(),
            book: self.instrument_money().clone(),
            seeded: self.seeded_money(),
        }
    }

    /// Hand what the trader changed on `draft` to the trader's own edits,
    /// the path `trade.set_risk` and `trade.set_instrument_money` take: a new
    /// amount is stamped with the instrument's currency, and a declaration
    /// keeps the strictest size limits any feed reads. Never judged.
    pub fn apply_risk_draft(&mut self, draft: RiskDraft) {
        let (was, risk) = (self.risk_settings(), &draft.settings);
        let changed = |now: Decimal, was: Decimal| (now != was).then_some(now);
        let mut codes = draft.capital.keys().chain(self.capital().keys());
        let capital = codes
            .find(|code| draft.capital.get(*code) != self.capital().get(*code))
            .and_then(|code| Currency::new(code))
            .map(|currency| {
                let amount = draft.capital.get(currency.code()).copied();
                (amount.unwrap_or_default(), currency)
            });
        let edit = RiskEdit {
            basis: risk.basis,
            amount: changed(risk.amount, was.amount),
            percent: changed(risk.percent, was.percent),
            lock: (risk.lock != was.lock).then_some(risk.lock),
            capital,
            currency: None,
        };
        if *risk != *was || edit.capital.is_some() {
            let _ = self.apply_risk_edit(edit, Actor::Trader);
        }
        let money = draft.book.get(&draft.symbol);
        if money == self.instrument_money().get(&draft.symbol) {
            return;
        }
        let fact = |value: fn(&InstrumentMoney) -> Decimal| money.map(|m| value(m).to_string());
        let (point_value, size_step) = (fact(|m| m.point_value), fact(|m| m.size_step));
        let currency = money.map(|money| money.currency.code());
        let (point_value, size_step) = (point_value.as_deref(), size_step.as_deref());
        if let Ok(edit) = self.money_edit(Some(&draft.symbol), point_value, size_step, currency) {
            let _ = self.apply_money_edit(edit, Actor::Trader);
        }
    }
}

/// A declaration of what a point of one instrument is worth, validated
/// before any account is touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyEdit {
    /// The bare symbol declared for.
    pub symbol: String,
    /// What a point is worth; `None` clears the declaration.
    pub money: Option<InstrumentMoney>,
}

impl MoneyEdit {
    /// Why an agent may not make this declaration over `book`: on some
    /// feed the money the symbol is then read in (the declared, else that
    /// feed's catalog entry) sizes an entry's risk smaller than today's -
    /// none at all, another currency (a percent budget finds no capital
    /// there, and with the lock off no budget in another currency sizes
    /// anything), or a lower point value - or
    /// relaxes its size limits: a lower minimum, a higher or no maximum.
    /// A refusal earned on another feed than `book`'s names it. `None`
    /// while it raises or keeps what an entry measures on every feed; a
    /// feed where the symbol had no money takes any as a first.
    #[must_use]
    pub fn loosening(&self, book: &PnlBook<'_>) -> Option<String> {
        // The declared book reaches every tab, open now or later, so the
        // edit is judged on each feed the catalog prices apart; the
        // caller's own feed first, so its refusal is the one read.
        every_feed(book).find_map(|on| {
            let refusal = self.loosening_on(&on)?;
            Some(match on.feed {
                feed if feed == book.feed => refusal,
                "" => format!("on a feed no catalog entry names: {refusal}"),
                feed => format!("on feed {feed}: {refusal}"),
            })
        })
    }

    /// [`Self::loosening`] on the one feed `book` reads.
    fn loosening_on(&self, book: &PnlBook<'_>) -> Option<String> {
        let symbol = &self.symbol;
        let was = book.money(symbol)?;
        let catalog = || book.spec(symbol).map(|spec| &spec.money);
        let Some(now) = self.money.as_ref().or_else(catalog) else {
            return Some(format!(
                "an agent may not clear what a point of {symbol} is worth - only the trader can"
            ));
        };
        if now.currency != was.currency {
            return Some(format!(
                "an agent may not move {symbol}'s point value to another currency - only the trader can"
            ));
        }
        if now.point_value < was.point_value {
            return Some(format!(
                "an agent may not lower what a point of {symbol} is worth below {} {}",
                crate::format::fmt_decimal(was.point_value),
                was.currency.code()
            ));
        }
        let max_relaxed = was
            .max_size
            .is_some_and(|was| now.max_size.is_none_or(|now| now > was));
        (now.min_size < was.min_size || max_relaxed)
            .then(|| format!("an agent may not relax {symbol}'s size limits - only the trader can"))
    }
}

/// `book` read on its own feed first, then on each other feed its catalog
/// prices apart (`""` stands for any feed no entry names).
fn every_feed<'a>(book: &PnlBook<'a>) -> impl Iterator<Item = PnlBook<'a>> {
    let others = book
        .catalog
        .feeds()
        .into_iter()
        .filter(|feed| *feed != book.feed);
    std::iter::once(*book).chain(others.map(|feed| PnlBook { feed, ..*book }))
}

#[cfg(test)]
#[path = "ticket_edit_tests.rs"]
mod ticket_edit_tests;
