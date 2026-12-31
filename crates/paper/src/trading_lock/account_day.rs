//! The day's closed money over every asset of one route kind, in one currency.
//!
//! Contract: a number only while every close is known and priced, else the
//! sentence that says why; nothing converts, so money in another currency is
//! named and left out.

use std::collections::{BTreeMap, BTreeSet};

use quantick_trading::Currency;
use rust_decimal::Decimal;

use super::{DayUnknown, LockHandle, RouteAsset};
use crate::kept_day::CloseMoney;
use crate::rates::CurrencyRules;
use crate::route::Route;

/// What [`LockHandle::account_day`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDay {
    pub currency: String,
    pub closed: Result<Decimal, SumUnknown>,
    /// The other currencies with a close today.
    pub others: Vec<String>,
}

/// Why the sum is not known.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SumUnknown {
    #[error("{0}")]
    Day(DayUnknown),
    #[error("{}: {}", .0, DayUnknown::ClosesMissing)]
    Partial(String),
    #[error("{0}: a close does not name its symbol - known again on the next date")]
    Unnamed(String),
    #[error("{0} has no point value: set it in the ticket's risk settings")]
    NoPointValue(String),
}

/// One asset's share of the sum.
#[derive(Default)]
struct Share {
    currencies: BTreeSet<String>,
    closed: Decimal,
    unknown: Option<SumUnknown>,
}

impl LockHandle {
    /// Say whose the close just counted on `at` was.
    pub(crate) fn close_was(&self, at: RouteAsset<'_>, symbol: &str, money: Option<CloseMoney>) {
        if let Some(day) = &mut self.0.borrow_mut().day {
            day.kept.name_close(&at.key(), symbol, money);
        }
    }

    /// The day on every asset of `route`, in `own` currency. `book` prices a
    /// close whose account had no point value.
    pub(crate) fn account_day(
        &self,
        route: Route,
        own: &Currency,
        book: impl Fn(&str) -> Option<CloseMoney>,
        rules: &CurrencyRules,
    ) -> Result<AccountDay, DayUnknown> {
        let lock = self.0.borrow();
        if let Some(why) = lock.day_unread() {
            return Err(DayUnknown::Unread(why));
        }
        let day = (lock.day.as_ref()).filter(|_| lock.dated);
        let day = day.ok_or(DayUnknown::NotTold)?;
        let own = rules.canonical(own).code().to_owned();
        let code = |money: &CloseMoney| {
            let currency = Currency::new(&money.currency)?;
            Some(rules.canonical(&currency).code().to_owned())
        };
        let mut shares: BTreeMap<String, Share> = BTreeMap::new();
        for (key, partial, closes) in day.kept.counted() {
            let Some(asset) = (key.strip_prefix(route.id()))
                .filter(|rest| rest.is_empty() || rest.starts_with(':'))
                .map(|rest| rest.trim_start_matches(':'))
            else {
                continue;
            };
            let share = shares.entry(asset.to_owned()).or_default();
            if partial {
                share.unknown = Some(SumUnknown::Partial(asset.to_owned()));
            }
            for close in closes {
                let Some(symbol) = &close.symbol else {
                    let why = || SumUnknown::Unnamed(asset.to_owned());
                    share.unknown.get_or_insert_with(why);
                    continue;
                };
                let money = close.money.clone().or_else(|| book(symbol));
                match money
                    .as_ref()
                    .and_then(|money| Some((code(money)?, money.point_value)))
                {
                    Some((currency, value)) => {
                        if currency == own {
                            share.closed += close.points * value;
                        }
                        share.currencies.insert(currency);
                    }
                    None => {
                        let why = || SumUnknown::NoPointValue(symbol.clone());
                        share.unknown.get_or_insert_with(why);
                    }
                }
            }
        }
        let lost = lock.files.may_miss_closes() || day.kept.may_miss_closes();
        let mut closed = match lost {
            true => Err(SumUnknown::Day(DayUnknown::ClosesMissing)),
            false => Ok(Decimal::ZERO),
        };
        let mut others = BTreeSet::new();
        for share in shares.into_values() {
            let foreign = !share.currencies.is_empty() && !share.currencies.contains(&own);
            others.extend(share.currencies.into_iter().filter(|code| *code != own));
            if foreign {
                continue;
            }
            match (closed.as_mut(), share.unknown) {
                (Ok(_), Some(why)) => closed = Err(why),
                (Ok(sum), None) => *sum += share.closed,
                (Err(_), _) => {}
            }
        }
        Ok(AccountDay {
            currency: own,
            closed,
            others: others.into_iter().collect(),
        })
    }
}

#[cfg(test)]
#[path = "account_day_tests.rs"]
mod account_day_tests;
