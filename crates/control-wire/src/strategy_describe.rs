//! `strategy.describe.*` on the wire: the conversation's capability IDs, its
//! inputs and status, the commands the calls and the trader's window send, and
//! the refusal while no provider is available. Provider credentials are never
//! part of this contract.
use quantick_control::{
    error::{ControlError, codes},
    id::ErrorCode,
    registry::IdempotencyPolicy,
    schema::schema_document,
    wire::WireU64,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::command::{CommandId, Invoke};
use crate::held::static_id;
use crate::readback::{Readback, journal};

pub const OPEN_CAPABILITY_ID: &str = "strategy.describe.open";
pub const READ_CAPABILITY_ID: &str = "strategy.describe.read";
pub const SUBMIT_CAPABILITY_ID: &str = "strategy.describe.submit";
pub const CANCEL_CAPABILITY_ID: &str = "strategy.describe.cancel";
pub const SAVE_CAPABILITY_ID: &str = "strategy.describe.save";
pub const EVENT: &str = "strategy.describe.changed";
pub const UNAVAILABLE_REASON: &str = "strategy.describe_unavailable";
pub const UNAVAILABLE_NEXT_STEP: &str = "Read strategy.describe.read for conversation status.";
pub const MAX_TEXT_BYTES: usize = 4096;

pub fn unavailable_error() -> ControlError {
    let code = static_id(ErrorCode::new(codes::CAPABILITY_UNAVAILABLE));
    let mut error = ControlError::new(code, "Strategy description is unavailable", false);
    error.context.details = Some(json!({"reason_code": UNAVAILABLE_REASON}));
    error.context.next_steps.push(UNAVAILABLE_NEXT_STEP.into());
    error
}

#[derive(Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// Open the conversation, as the window menu's row does.
#[must_use]
pub fn open() -> Invoke {
    Invoke::new(CommandId::<Empty>::new(OPEN_CAPABILITY_ID), &Empty {})
}

#[derive(Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub revision: WireU64,
}
#[derive(Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub revision: WireU64,
    #[schemars(length(min = 1, max = 4096))]
    pub text: String,
}
#[derive(Deserialize, JsonSchema, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub revision: WireU64,
    #[schemars(length(min = 1, max = 128))]
    pub id: String,
}

#[derive(Serialize, JsonSchema)]
pub struct Marker {
    pub slot: usize,
    pub close_time: i64,
    pub side: quantick_trading::ActionSide,
}
#[derive(Serialize, JsonSchema)]
pub struct Turn {
    pub author: String,
    pub text: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Unavailable,
    Closed,
    Ready,
    Waiting,
    Question,
    Preview,
    Saved,
    Cancelled,
    Failed,
}

#[derive(Serialize, JsonSchema)]
pub struct Status {
    pub revision: WireU64,
    pub phase: Phase,
    pub message: String,
    #[schemars(length(max = 16))]
    pub transcript: Vec<Turn>,
    pub summary: Option<String>,
    pub source: Option<String>,
    #[schemars(length(max = 128))]
    pub markers: Vec<Marker>,
    pub saved_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Open,
    Read,
    Submit { revision: u64, text: String },
    Cancel { revision: u64 },
    Save { revision: u64, id: String },
}

impl Command {
    /// The `strategy.describe.*` call that sends this command, as the
    /// window's buttons send it.
    #[must_use]
    pub fn call(self) -> Invoke {
        let (empty, at) = (CommandId::<Empty>::new, WireU64::new);
        match self {
            Self::Open => open(),
            Self::Read => Invoke::new(empty(READ_CAPABILITY_ID), &Empty {}),
            Self::Submit { revision, text } => {
                let input = Submit {
                    revision: at(revision),
                    text,
                };
                Invoke::new(CommandId::new(SUBMIT_CAPABILITY_ID), &input)
            }
            Self::Cancel { revision } => {
                let input = Revision {
                    revision: at(revision),
                };
                Invoke::new(CommandId::new(CANCEL_CAPABILITY_ID), &input)
            }
            Self::Save { revision, id } => {
                let input = Save {
                    revision: at(revision),
                    id,
                };
                Invoke::new(CommandId::new(SAVE_CAPABILITY_ID), &input)
            }
        }
    }
}

const fn readback(capability: &'static str) -> Readback {
    journal(
        capability,
        IdempotencyPolicy::Required,
        EVENT,
        "payload.operation, payload.revision",
        "the event after the pre-call cursor names the operation and resulting revision",
        &["registered_contracts_are_inert"],
    )
}
pub const READBACKS: &[Readback] = &[
    readback(OPEN_CAPABILITY_ID),
    readback(SUBMIT_CAPABILITY_ID),
    readback(CANCEL_CAPABILITY_ID),
    readback(SAVE_CAPABILITY_ID),
];

pub fn documents() -> Vec<(&'static str, Value)> {
    vec![
        schema_document::<Empty>("strategy-describe-empty-input-v1.schema.json"),
        schema_document::<Status>("strategy-describe-result-v1.schema.json"),
    ]
}
