//! The broker positions the trading lock lost sight of, for one popup. Where
//! the lock closes nothing by itself, a toast says it without naming the lock.
//!
//! There is one broker venue and it reads one symbol: after a move to another
//! asset, a logout or a closed chart the position is still open while no lock
//! sees it. This keeps what was last read of each. It is shown what the venue
//! reads, and sends nothing.

use quantick_engine::Side;
use rust_decimal::Decimal;

use super::{AccountKey, Route};
use crate::account::PaperAccount;
use crate::format::{fmt_decimal, position_word};

/// The popup's whole content, handed over whenever it changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnwatchedNotice {
    pub title: String,
    pub message: String,
    /// One key per position in it, so a dismissed one stays dismissed. Empty
    /// once every position is watched again or known to be closed.
    pub positions: Vec<String>,
}

/// Why a position is out of sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    OtherAsset,
    OtherAccount,
    LoggedOut,
    LoggedOutToSimulated,
    NoChart,
    ChartClosed,
}

impl Why {
    const fn sentence(self) -> &'static str {
        match self {
            Self::OtherAsset => "the broker connection moved to another asset",
            Self::OtherAccount => "the terminal changed account",
            Self::LoggedOut => "the terminal is logged out",
            Self::LoggedOutToSimulated => "the terminal logged out and orders now go to Simulated",
            Self::NoChart => "the broker connection is on no chart",
            Self::ChartClosed => "its chart was closed",
        }
    }
}

/// A position as last read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    account: AccountKey,
    route: Route,
    symbol: String,
    ticket: Option<u64>,
    side: Side,
    quantity: Decimal,
    /// The lock closed it by itself while it was in sight.
    locked: bool,
}

impl Held {
    fn key(&self) -> String {
        let ticket = self.ticket.unwrap_or_default();
        format!("{}:{}:{ticket}", self.account.login, self.symbol)
    }
}

#[derive(Debug, Default)]
pub(super) struct Unwatched {
    /// The position in sight.
    watched: Option<Held>,
    lost: Vec<(Held, Why)>,
    /// The account and symbol read now, and the state count up to which "no
    /// position" may only mean that nothing was read yet.
    reading: Option<(AccountKey, String, u64)>,
    told: Vec<(String, Why)>,
    toast: Option<String>,
}

impl Unwatched {
    /// What the venue reads in `home`, the account it sits in. With no home it
    /// is `loose`, or it went with its closed chart; `on_sim` is where orders
    /// go then.
    pub(super) fn observe(&mut self, home: Option<&PaperAccount>, loose: bool, on_sim: bool) {
        let Some((home, broker)) = home.and_then(|home| home.broker().map(|broker| (home, broker)))
        else {
            self.reading = None;
            if !loose {
                self.lose(Why::ChartClosed);
                return;
            }
            self.lose(Why::NoChart);
            for (_, why) in &mut self.lost {
                if on_sim && *why == Why::LoggedOut {
                    *why = Why::LoggedOutToSimulated;
                }
            }
            return;
        };
        let symbol = home.symbol();
        if (self.watched.as_ref()).is_some_and(|held| held.symbol != symbol) {
            self.lose(Why::OtherAsset);
        }
        let Some(facts) = broker.account() else {
            self.reading = None;
            self.lose(Why::LoggedOut);
            return;
        };
        let account = AccountKey::of(facts);
        if (self.watched.as_ref()).is_some_and(|held| held.account != account) {
            self.lose(Why::OtherAccount);
        }
        // Logged in again: what keeps the others out of sight is another thing.
        for (held, why) in &mut self.lost {
            if !matches!(why, Why::LoggedOut | Why::LoggedOutToSimulated) {
                continue;
            }
            if held.account != account {
                *why = Why::OtherAccount;
            } else if held.symbol != symbol {
                *why = Why::OtherAsset;
            }
        }
        let reads = broker.state_reads();
        let open = broker.position().map(|open| Held {
            account,
            route: Route::of_mode(facts.trade_mode),
            symbol: symbol.to_owned(),
            ticket: broker.position_ref(),
            side: open.side,
            quantity: open.quantity,
            locked: home.lock_closes(),
        });
        let since = (self.reading.as_ref())
            .filter(|(of, on, _)| open.is_none() && *of == account && on == symbol)
            .map_or(reads, |(_, _, since)| *since);
        if open.is_some() || since != reads {
            let here = |held: &Held| held.account == account && held.symbol == symbol;
            if open.is_none()
                && let Some((held, _)) = self.lost.iter().find(|(held, _)| here(held))
            {
                let route = held.route.word();
                self.toast = Some(format!(
                    "{route}: the broker reports no open position in {symbol}"
                ));
            }
            self.lost.retain(|(held, _)| !here(held));
            self.watched = open;
        }
        self.reading = Some((account, symbol.to_owned(), since));
    }

    fn lose(&mut self, why: Why) {
        let Some(held) = self.watched.take() else {
            return;
        };
        if held.locked {
            self.lost.push((held, why));
        } else {
            self.toast = Some(format!(
                "{}: Quantick no longer reads {} (last known {} {})",
                held.route.word(),
                held.symbol,
                position_word(held.side),
                fmt_decimal(held.quantity)
            ));
        }
    }

    /// A position out of sight that the lock would not have closed, or one
    /// read as closed: once.
    pub(super) fn take_toast(&mut self) -> Option<String> {
        self.toast.take()
    }

    /// The popup's content, if it is not what was told last.
    pub(super) fn news(&mut self) -> Option<UnwatchedNotice> {
        let now: Vec<_> = (self.lost.iter())
            .map(|(held, why)| (held.key(), *why))
            .collect();
        if now == self.told {
            return None;
        }
        self.told = now;
        let title = match self.lost.as_slice() {
            [] => return Some(UnwatchedNotice::default()),
            [(held, _)] => format!(
                "{}: the lock no longer watches {}",
                held.route.word(),
                held.symbol
            ),
            lost => format!("The lock no longer watches {} positions", lost.len()),
        };
        let lines: Vec<_> = (self.lost.iter())
            .map(|(held, why)| {
                format!(
                    "{} {}, last known {} {}: {}.",
                    held.route.word(),
                    held.symbol,
                    position_word(held.side),
                    fmt_decimal(held.quantity),
                    why.sentence()
                )
            })
            .collect();
        Some(UnwatchedNotice {
            title,
            message: format!(
                "{}\nThis may still be open, and the trading lock sends no close for it while it is out of sight. Stops already at the broker stay there. To have it watched again, put that asset on screen with its broker account selected.",
                lines.join("\n")
            ),
            positions: self.lost.iter().map(|(held, _)| held.key()).collect(),
        })
    }
}
