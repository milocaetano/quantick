//! The broker positions the trading lock lost sight of, for one popup. Where
//! the lock closes nothing by itself, a toast says it without naming the lock.
//!
//! There is one broker venue and it reads one symbol: after a move to another
//! asset, a logout or a closed chart the position is still open while no lock
//! sees it. This keeps what was last read of each. It is shown what the venue
//! reads, and sends nothing.

use std::collections::BTreeSet;

use quantick_engine::Side;
use quantick_trading::{BrokerVenue, LinkState};
use rust_decimal::Decimal;

use super::{AccountKey, Route};
use crate::PaperAccount;
use crate::format::{fmt_decimal, position_word};

/// The popup's whole content, handed over whenever it changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UnwatchedNotice {
    pub title: String,
    pub message: String,
    /// The keys of the positions in it, so a dismissed one stays dismissed
    /// while it is the same size and no logout comes on top. Empty once every
    /// position is watched again or known to be closed.
    pub positions: Vec<String>,
}

/// Why a position is out of sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    OtherAsset,
    OtherAccount,
    LoggedOut,
    ChartClosed,
}

impl Why {
    const fn sentence(self) -> &'static str {
        match self {
            Self::OtherAsset => "the broker connection moved to another asset",
            Self::OtherAccount => "the terminal changed account",
            Self::LoggedOut => "the terminal is logged out",
            Self::ChartClosed => "its chart was closed",
        }
    }
}

/// Whether "no position" from `broker` can be taken as read.
fn says_flat(broker: &dyn BrokerVenue) -> bool {
    broker.link_state() == LinkState::Up
        && broker.is_read()
        && !broker.position_unknown()
        && broker.position_proven()
        && !broker.reconcile().account_unread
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
    /// The lock could close it by itself while it was in sight.
    locked: bool,
    /// One state came without it: closed, unless the account goes next. A
    /// terminal that is logging out can list nothing first.
    missing: bool,
    /// Which opening this is, so that a later one of the same size has other
    /// keys, with a ticket or without.
    opening: u64,
}

impl Held {
    /// A logout has a key of its own beside the position's.
    fn keys(&self, why: Why) -> impl Iterator<Item = String> {
        let (login, symbol) = (self.account.login, &self.symbol);
        let (ticket, opening) = (self.ticket.unwrap_or_default(), self.opening);
        let size = fmt_decimal(self.quantity);
        let key = format!(
            "{login}:{symbol}:{ticket}:{opening}:{}:{size}",
            position_word(self.side)
        );
        let out = (why == Why::LoggedOut).then(|| format!("{key}:logout"));
        std::iter::once(key).chain(out)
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
    told: Vec<(Held, Why)>,
    /// The openings seen so far, and those a state has been read without.
    openings: u64,
    closed: BTreeSet<u64>,
    toast: Option<String>,
}

impl Unwatched {
    /// What the venue reads in `home`, the account it sits in. With no home it
    /// is `loose`, let go flat, or it went with its closed chart.
    pub(super) fn observe(&mut self, home: Option<&PaperAccount>, loose: bool) {
        let Some((home, broker)) = home.and_then(|home| home.broker().map(|broker| (home, broker)))
        else {
            self.reading = None;
            if loose {
                self.watched = None;
            } else {
                self.lose(Why::ChartClosed);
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
        // Read again somewhere: what keeps the others out of sight is another thing.
        for (held, why) in &mut self.lost {
            if *why != Why::LoggedOut {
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
            route: crate::route::of_mode(facts.trade_mode),
            symbol: symbol.to_owned(),
            ticket: broker.position_ref(),
            side: open.side,
            quantity: open.quantity,
            locked: home.lock_closes(),
            missing: false,
            opening: 0,
        });
        // For the number alone one state is enough, proven or not: a popup
        // raised twice costs less than a position left out in silence.
        if open.is_none() && broker.is_read() && !broker.position_unknown() {
            let known = (self.watched.iter()).chain(self.lost.iter().map(|(lost, _)| lost));
            let flat = known.filter(|held| held.account == account && held.symbol == symbol);
            self.closed.extend(flat.map(|held| held.opening));
        }
        let open = open.map(|held| self.numbered(held));
        // No position in a state that cannot be trusted is not a closed one.
        let unread = open.is_none() && !says_flat(broker);
        let since = (self.reading.as_ref())
            .filter(|(of, on, _)| open.is_none() && !unread && *of == account && on == symbol)
            .map_or(reads, |(_, _, since)| *since);
        let missing = reads.saturating_sub(since);
        if missing == 1
            && let Some(held) = &mut self.watched
        {
            held.missing = true;
        }
        if open.is_some() || missing > 1 {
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

    /// `held` under the number of the record of its account and symbol,
    /// unless a state was read without that one since.
    fn numbered(&mut self, mut held: Held) -> Held {
        let known = (self.watched.iter())
            .chain(self.lost.iter().map(|(lost, _)| lost))
            .find(|known| {
                known.account == held.account
                    && known.symbol == held.symbol
                    && !self.closed.contains(&known.opening)
            });
        held.opening = known.map_or_else(
            || {
                self.openings += 1;
                self.openings
            },
            |known| known.opening,
        );
        held
    }

    fn lose(&mut self, why: Why) {
        let Some(held) = self.watched.take() else {
            return;
        };
        if held.missing && !matches!(why, Why::LoggedOut | Why::OtherAccount) {
            return;
        }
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
        if self.lost == self.told {
            return None;
        }
        self.told.clone_from(&self.lost);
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
            positions: (self.lost.iter())
                .flat_map(|(held, why)| held.keys(*why))
                .collect(),
        })
    }
}
