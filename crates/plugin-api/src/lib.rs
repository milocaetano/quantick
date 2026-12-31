//! What a plugin and quantick say to each other: plain data and the doors a
//! plugin answers at: [`OrderGate`], every order's, [`top_bar`], a lamp's,
//! [`settings`], a form's, and [`storage`], a file's. [`plugin`] is one plugin with its doors, and
//! [`notices`] holds what a plugin says to the trader.
//!
//! Contract:
//! - Facts go in with the question, an answer comes out. No clock, file, thread
//!   or interface is in reach here, and nothing calls back into quantick.
//! - Quantick asks on the thread that sends the order and cannot interrupt an
//!   answer, so a gate never waits: one that depends on something slower gives up
//!   in time and answers [`Failure::Late`].
//! - Only an order that opens or grows a position, and a stop moved away or taken
//!   off, is asked about; what stands is asked at any time, to be shown. Closing, reducing, cancelling, tightening a stop,
//!   flattening and the kill switch are quantick's own and never are.
//! - A failure is never a yes. What becomes of the order is quantick's to say.
//!
//! A plugin links this crate and no other of quantick's, so it names the decimal
//! type and nothing else.

use rust_decimal::Decimal;

pub mod notices;
pub mod plugin;
pub mod settings;
pub mod storage;
pub mod top_bar;

/// The version of this contract. A gate states the one it was written for.
pub const CONTRACT: u32 = 1;

/// Where orders go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Route {
    /// The deterministic paper simulator, filling from the tape.
    #[default]
    Sim,
    /// The broker account the terminal reports as demo.
    Demo,
    /// The broker account the terminal reports as real money.
    Real,
}

impl Route {
    /// The word every label leads with: `SIM`, `DEMO`, `REAL`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Sim => "SIM",
            Self::Demo => "DEMO",
            Self::Real => "REAL",
        }
    }

    /// Whether orders on this route reach a broker.
    #[must_use]
    pub const fn is_broker(self) -> bool {
        !matches!(self, Self::Sim)
    }

    /// The stable wire name (`sim`, `demo`, `real`).
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Sim => "sim",
            Self::Demo => "demo",
            Self::Real => "real",
        }
    }
}

/// What an entry would do, as quantick measures it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The order's own quantity.
    pub quantity: Decimal,
    /// The part of it that only reduces the open position; never trimmed.
    pub reducing: Decimal,
    /// The open position already on the order's side.
    pub held: Decimal,
    /// The most the order leaves on its side once it fills. A position on the
    /// other side takes nothing off it, as its stop may fill first.
    pub exposure: Decimal,
    /// Price points from the entry to its stop; `None` without a stop.
    pub stop_points: Option<Decimal>,
}

/// What is asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// No order yet: what stands against any entry. Asked at every frame.
    Standing,
    /// This entry is about to go.
    Entry(Entry),
    /// The stop of a working entry or of the open position is about to be moved
    /// away, or an entry goes with a part that has none; `farthest` is the farthest
    /// one left, or what the contracts of a ladder risk shared out where that is
    /// less, `None` when one is taken off.
    /// `own` is the open result of that position, in points times contracts: it
    /// goes with the position when the stop fills. Zero for an entry.
    LooserStop {
        entry: Entry,
        farthest: Option<Decimal>,
        own: Decimal,
    },
}

/// One question to an [`OrderGate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Question<'a> {
    pub route: Route,
    /// The market traded, the same for each of its contracts; empty while the
    /// chart named none.
    pub asset: &'a str,
    pub ask: Ask,
}

/// A rule of the gate's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// The stable name a program reads.
    pub id: &'static str,
    /// The name the trader reads.
    pub name: &'static str,
}

/// Which rule an answer stands on, in the trader's words with the number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub rule: Rule,
    pub sentence: String,
    /// Asked beside a warning or a refusal; nothing about this order waits for it.
    pub question: Option<Box<notices::YesNo>>,
}

/// The gate's word on one question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Pass,
    /// The entry goes at `to`, less than asked and never less than its reducing
    /// part, and `note` is said.
    Trim {
        to: Decimal,
        note: Reason,
    },
    /// The order goes and this is said.
    Warn(Reason),
    Refuse(Reason),
}

/// Why there is no answer to go by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// This build has no such gate.
    Missing,
    Crashed,
    /// The gate gave up in time on something it waits for.
    Late,
    /// The gate was written for another [`CONTRACT`].
    WrongVersion,
    /// An answer that does not fit the question.
    Nonsense,
}

/// The door every order that may open a position passes.
pub trait OrderGate: std::fmt::Debug {
    /// The [`CONTRACT`] this gate was written for, as a number of its own.
    fn contract(&self) -> u32;

    /// The word on `question`: the same one for the same facts.
    ///
    /// # Errors
    ///
    /// [`Failure::Late`]. The others are what quantick finds by itself.
    fn judge(&self, question: &Question<'_>) -> Result<Answer, Failure>;
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
