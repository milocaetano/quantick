//! The errors a trade-history row or tag line fails with, by cause.
//!
//! Display reproduces the sentence a [`HistoryProblem`](crate::history::HistoryProblem)
//! carries to the trader, the log and the control plane.

use std::fmt;

use rust_decimal::Decimal;

/// Longest tag, in characters, without its `#`.
pub const MAX_TAG_CHARS: usize = 32;
/// Most tags one trade carries.
pub const MAX_TAGS_PER_TRADE: usize = 16;

/// Why a trade's tags are refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagError {
    /// A token that cannot be one tag.
    NotATag { token: String },
    /// More tags than a trade carries.
    TooMany { count: usize },
}

impl fmt::Display for TagError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotATag { token } => write!(
                f,
                "`{token}` is not a tag - one word of at most {MAX_TAG_CHARS} characters, no spaces, `#` or commas"
            ),
            Self::TooMany { count } => {
                write!(
                    f,
                    "{count} tags - a trade carries at most {MAX_TAGS_PER_TRADE}"
                )
            }
        }
    }
}

impl std::error::Error for TagError {}

/// How a field of a history row is meant to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// An integer millisecond timestamp.
    Timestamp,
    /// A decimal number.
    Decimal,
    /// An integer id, or empty for "not recorded".
    OptionalId,
    /// A decimal number, or empty for "not recorded".
    OptionalDecimal,
}

impl FieldKind {
    fn expectation(self) -> &'static str {
        match self {
            Self::Timestamp => "an integer millisecond timestamp",
            Self::Decimal => "a decimal number",
            Self::OptionalId => "an integer id or empty",
            Self::OptionalDecimal => "a decimal number or empty",
        }
    }
}

/// Why a history row or tags line does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowError {
    /// The row has a width its version never wrote; `expected` is the
    /// accepted widths already joined with "or".
    FieldCount { expected: String, found: usize },
    /// A field that does not read as its column's kind.
    Field {
        name: &'static str,
        kind: FieldKind,
        found: String,
    },
    /// The side is neither `long` nor `short`.
    Side { found: String },
    /// An exit reason this build does not know.
    ExitReason { found: String },
    /// Fees below zero.
    NegativeFees { found: Decimal },
    /// An origin cell that is neither `trader`, `agent:<client>` nor empty.
    Origin { found: String },
    /// A tags line whose leading reference does not read.
    TagsLine { found: String },
    /// A tags line carrying a refused tag.
    Tags(TagError),
}

impl fmt::Display for RowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FieldCount { expected, found } => {
                write!(f, "expected {expected} fields, found {found}")
            }
            Self::Field { name, kind, found } => {
                write!(f, "{name} must be {}, found `{found}`", kind.expectation())
            }
            Self::Side { found } => {
                write!(f, "side must be `long` or `short`, found `{found}`")
            }
            Self::ExitReason { found } => write!(f, "unknown exit_reason `{found}`"),
            Self::NegativeFees { found } => {
                write!(f, "fees_points must not be negative, found `{found}`")
            }
            Self::Origin { found } => write!(
                f,
                "origin must be `trader`, `agent:<client>` or empty, found `{found}`"
            ),
            Self::TagsLine { found } => write!(
                f,
                "tags line must start `<opened_ms>:<closed_ms>[:<nth>]`, found `{found}`"
            ),
            Self::Tags(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RowError {}

impl From<TagError> for RowError {
    fn from(error: TagError) -> Self {
        Self::Tags(error)
    }
}
