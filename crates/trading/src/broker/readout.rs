//! What a broker venue knows of one symbol, where not knowing is an answer
//! of its own: the caller picks the side an [`Fact::Unknown`] falls on.

/// One thing a venue is asked about a symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    Yes,
    No,
    /// The venue lacks the read that would tell.
    Unknown,
}

impl Fact {
    /// For a caller that must hold unless it is known not to be so.
    #[must_use]
    pub fn may_be(self) -> bool {
        self != Self::No
    }

    /// For a caller that acts only on what is known.
    #[must_use]
    pub fn surely(self) -> bool {
        self == Self::Yes
    }
}

/// What a venue knows of one symbol, watched or not.
///
/// There is no `Default`: an adapter answers each fact, and one added later
/// does not compile until every adapter does.
///
/// ```
/// use quantick_trading::broker::{Fact, SymbolReadout};
/// let _ = SymbolReadout {
///     own_open: Fact::No,
///     exit_unread: Fact::Unknown,
///     fill_to_fetch: Fact::No,
/// };
/// ```
///
/// ```compile_fail,E0277
/// use quantick_trading::broker::{Fact, SymbolReadout};
/// let _ = SymbolReadout {
///     own_open: Fact::No,
///     ..Default::default()
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SymbolReadout {
    /// The account has something of its own open here, as last known. Of the
    /// watched symbol the venue's position and orders tell instead.
    pub own_open: Fact,
    /// A close this venue sent here is on its way or has a result not read yet.
    pub exit_unread: Fact,
    /// Something filled here since the venue left, its deals wait to be read,
    /// and the venue is free to go there. `Yes` once per fill.
    pub fill_to_fetch: Fact,
}

#[cfg(test)]
#[path = "readout_tests.rs"]
mod tests;
