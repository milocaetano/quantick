//! What a plugin says to the trader, as plain data: quantick decides where it
//! stands, how long, and draws it.

/// The most characters of a plugin's text quantick shows.
pub const TEXT_CHARS: usize = 200;

/// How much a message matters: a weaker one never replaces a stronger one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// The order went, changed.
    Info,
    /// The order went as asked, and something speaks against it.
    Warn,
    /// The order did not go.
    Block,
}

/// One sentence about an order that is already decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Who says it, as the trader reads it.
    pub from: &'static str,
    pub text: String,
    pub level: Level,
}
