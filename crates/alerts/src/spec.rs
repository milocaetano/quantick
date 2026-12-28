//! Versioned definitions. Mutation is rare; observations borrow these values.
pub use quantick_workspace::drawing_identity::DurableDrawingRef;
use serde::{Deserialize, Serialize};

pub const FORMAT_VERSION: u32 = 1;
pub const MAX_ALERTS: usize = 256;
pub const MAX_CONDITIONS: usize = 8;
pub const MAX_HISTORY: usize = 512;
pub const MAX_MESSAGE_BYTES: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct AlertId(pub u64);

/// Replay is a separate recording/session, never the live feed's symbol alias.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceContext {
    Live { feed: String },
    Replay { recording: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarketRef {
    pub source: SourceContext,
    pub symbol: String,
    /// Canonical aggregation token, including its parameters.
    pub aggregation: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TargetRef {
    Value(f64),
    Drawing(DurableDrawingRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Operator {
    Crossing,
    CrossingUp,
    CrossingDown,
    GreaterThan,
    LessThan,
    Entering,
    Exiting,
    Inside,
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetKind {
    Value,
    Line,
    Channel,
    Rectangle,
}

/// The editor consumes this catalog instead of implementing operator policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorDescriptor {
    pub operator: Operator,
    pub label: &'static str,
    pub targets: &'static [TargetKind],
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Predicate {
    pub operator: Operator,
    pub target: TargetRef,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Frequency {
    Once,
    PerBar,
    PerBarClose,
    PerMinute,
}

impl Frequency {
    pub const ALL: [Self; 4] = [Self::Once, Self::PerBar, Self::PerBarClose, Self::PerMinute];
    /// What the trigger does, one line under the editor's picker.
    pub fn help(self) -> &'static str {
        match self {
            Self::Once => "Completes after the first trigger.",
            Self::PerBar => "At most one trigger in each bar.",
            Self::PerBarClose => "Evaluates each committed bar close.",
            Self::PerMinute => "At least one minute between triggers.",
        }
    }
    /// The trader-facing name the editor and the summary both show.
    pub fn label(self) -> &'static str {
        match self {
            Self::Once => "Only once",
            Self::PerBar => "Once per bar",
            Self::PerBarClose => "Once per bar close",
            Self::PerMinute => "Once per minute",
        }
    }
}

/// Absolute cutoff resolved at definition time using the supplied display
/// offset. Persisting the cutoff prevents a restart from extending expiration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expiration {
    Never,
    At {
        utc_ms: i64,
        display_offset_minutes: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpirationChoice {
    Never,
    EndOfDay,
    Week,
    CalendarMonth,
    Custom { utc_ms: i64 },
}

/// Sound tokens name only the existing neutral catalog; validation rejects
/// unknown tokens. The persistence form does not serialize catalog indexes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notification {
    pub popup: bool,
    pub toast: bool,
    pub sound: Option<String>,
    pub sound_seconds: Option<u32>,
}

impl Notification {
    /// The sound this notification plays, if its token names one in the
    /// catalog; none for a silent alert or an unknown token.
    pub fn cue(&self) -> Option<crate::sound::Cue> {
        let sound = crate::sound::AlertSound::from_token(self.sound.as_deref()?)?;
        Some(crate::sound::Cue::new(sound, self.sound_seconds))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertSpec {
    pub version: u32,
    pub id: AlertId,
    pub name: String,
    pub market: MarketRef,
    /// Explicit ALL at one snapshot. No historical conjunct latch.
    pub conditions: Vec<Predicate>,
    pub frequency: Frequency,
    pub expiration: Expiration,
    pub message: String,
    pub notification: Notification,
}

impl AlertSpec {
    /// Whether any condition watches `target`.
    #[must_use]
    pub fn uses_drawing(&self, target: &DurableDrawingRef) -> bool {
        (self.conditions.iter()).any(
            |condition| matches!(&condition.target, TargetRef::Drawing(found) if found == target),
        )
    }
}

impl AlertSpec {
    /// What a toast says when this alert fires: always its name, then the
    /// trader's message when there is one.
    pub fn notice(&self) -> String {
        match self.message.trim() {
            "" => self.name.clone(),
            message => format!("{}: {message}", self.name),
        }
    }

    /// Each condition's fixed price, in order; `None` where it watches a drawing.
    pub fn fixed_prices(&self) -> impl Iterator<Item = Option<f64>> + '_ {
        self.conditions
            .iter()
            .map(|condition| match condition.target {
                TargetRef::Value(price) => Some(price),
                TargetRef::Drawing(_) => None,
            })
    }
}

#[cfg(test)]
#[path = "spec_tests.rs"]
mod spec_tests;
