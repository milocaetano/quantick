//! What a plugin says and asks the trader, as plain data: quantick decides where
//! it stands, how long, and draws it.
//!
//! Contract: the order is decided before any of it shows, and no answer sends one.
//! A yes only tightens ([`Tighten`]); no answer is a no.

use std::ops::RangeInclusive;

/// The most characters of a question's text.
pub const TEXT_CHARS: usize = 200;
/// The most characters of a question's `id`.
pub const ID_CHARS: usize = 40;
/// The most characters of a button.
pub const BUTTON_CHARS: usize = 24;
/// How long a question may stand.
pub const SECONDS: RangeInclusive<u8> = 3..=30;
/// How long a yes may pause entries.
pub const PAUSE_MINUTES: RangeInclusive<u16> = 1..=240;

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

/// One question with two buttons, beside the sentence of an order that is already
/// decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YesNo {
    /// Who asks, by the name quantick knows them under; quantick fills it in.
    pub by: String,
    /// The asker's own name for it, which its answer comes back under.
    pub id: String,
    pub text: String,
    /// How long it stands, by the machine's clock; then the answer is
    /// [`Reply::None`].
    pub seconds: u8,
    /// The button that does `on_yes`.
    pub yes: String,
    pub no: String,
    pub on_yes: Tighten,
}

/// What a yes does, on the account the chart trades: it takes something away from the trader until
/// it ends, and never gives anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tighten {
    /// No new entries for so many minutes.
    Pause { minutes: u16 },
    /// No new entries until the next session date.
    LockDay,
}

impl std::fmt::Display for Tighten {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pause { minutes } => write!(f, "no new entries for {minutes} min"),
            Self::LockDay => f.write_str("no new entries until tomorrow"),
        }
    }
}

/// The answer to a [`YesNo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Yes,
    No,
    /// Nobody answered in time.
    None,
}

impl Reply {
    /// The stable name a program reads.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::None => "none",
        }
    }
}

/// Why quantick cannot ask a [`YesNo`]; its words name the field as a script
/// writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WrongQuestion {
    NoWords(&'static str),
    TooLong {
        name: &'static str,
        long: usize,
        most: usize,
    },
    Seconds(u8),
    Pause(u16),
}

impl std::fmt::Display for WrongQuestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoWords(name) => write!(f, "`question.{name}` has no words"),
            Self::TooLong { name, long, most } => write!(
                f,
                "`question.{name}` has {long} characters, and at most {most} fit"
            ),
            Self::Seconds(seconds) => {
                let (least, most) = SECONDS.into_inner();
                write!(
                    f,
                    "`question.seconds` is {seconds}, and it takes {least} to {most}"
                )
            }
            Self::Pause(minutes) => {
                let (least, most) = PAUSE_MINUTES.into_inner();
                write!(
                    f,
                    "`question.onYes.pause` is {minutes} minutes, and it takes {least} to {most}"
                )
            }
        }
    }
}

impl std::error::Error for WrongQuestion {}

impl YesNo {
    /// Whether quantick can ask it.
    ///
    /// # Errors
    ///
    /// The first thing wrong with it, as its author reads it.
    pub fn check(&self) -> Result<(), WrongQuestion> {
        let texts = [
            ("id", &self.id, ID_CHARS),
            ("text", &self.text, TEXT_CHARS),
            ("yes", &self.yes, BUTTON_CHARS),
            ("no", &self.no, BUTTON_CHARS),
        ];
        for (name, text, most) in texts {
            if !text.chars().any(char::is_alphanumeric) {
                return Err(WrongQuestion::NoWords(name));
            }
            let long = text.chars().count();
            if long > most {
                return Err(WrongQuestion::TooLong { name, long, most });
            }
        }
        if !SECONDS.contains(&self.seconds) {
            return Err(WrongQuestion::Seconds(self.seconds));
        }
        match self.on_yes {
            Tighten::Pause { minutes } if !PAUSE_MINUTES.contains(&minutes) => {
                Err(WrongQuestion::Pause(minutes))
            }
            Tighten::Pause { .. } | Tighten::LockDay => Ok(()),
        }
    }
}
