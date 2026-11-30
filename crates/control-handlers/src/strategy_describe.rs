//! `strategy.describe.*`: the chart-aware strategy conversation, opened,
//! read, sent a sentence, cancelled and saved as named calls. Provider
//! credentials are never part of this contract.
//!
//! The conversation decides (`quantick_ui_model::strategy_describe`); the
//! window lends it as [`StrategyDescribeHost`]. What is here is the wire,
//! parsing, the size refusals and the journal. Availability is a host
//! argument, so every mutation docks for the value the host was started with.

use quantick_control::{
    error::ControlError,
    id::{AvailabilityReasonId, EffectId, RiskFlagId},
    registry::{
        Availability, AvailabilityStatus, CapabilityDescriptor, EffectPersistence,
        IdempotencyPolicy, RegistryError,
    },
    schema::schema_document,
    wire::WireU64,
};
use quantick_control_host::actions::ReplayTrace;
use quantick_control_host::authority::{
    ANNOTATE_PERMISSION_ID, SCRIPT_PERMISSION_ID, STRATEGY_DESCRIBE_PERMISSION_ID,
    STRATEGY_MODULE_ID, STRATEGY_PROVIDER_EFFECT_ID, STRATEGY_PROVIDER_RISK,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::marker::PhantomData;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, read_posture};
use crate::dock::ActionDock;
use crate::wire::readback::{Readback, journal};
use crate::wire::script::{STRATEGY_NAME_MAX_BYTES, script_descriptor};

pub const OPEN_CAPABILITY_ID: &str = "strategy.describe.open";
pub const READ_CAPABILITY_ID: &str = "strategy.describe.read";
pub const SUBMIT_CAPABILITY_ID: &str = "strategy.describe.submit";
pub const CANCEL_CAPABILITY_ID: &str = "strategy.describe.cancel";
pub const SAVE_CAPABILITY_ID: &str = "strategy.describe.save";
pub const EVENT: &str = "strategy.describe.changed";
const UNAVAILABLE_REASON: &str = "strategy.describe_unavailable";
const UNAVAILABLE_NEXT_STEP: &str = "Read strategy.describe.read for conversation status.";
pub const MAX_TEXT_BYTES: usize = 4096;

/// The read tier, plus the trader's own words.
const READ_PERMISSIONS: &[&str] = &["observe", "observe.user_text"];
/// The indicator-script tier, the trader's words and the describe grant.
const MUTATION_PERMISSIONS: &[&str] = &[
    ANNOTATE_PERMISSION_ID,
    SCRIPT_PERMISSION_ID,
    "observe.user_text",
    STRATEGY_DESCRIBE_PERMISSION_ID,
];

pub fn unavailable_error() -> ControlError {
    let mut error = ControlError::new(
        quantick_control::id::ErrorCode::new(
            quantick_control::error::codes::CAPABILITY_UNAVAILABLE,
        )
        .expect("static error code"),
        "Strategy description is unavailable",
        false,
    );
    error.context.details = Some(serde_json::json!({"reason_code": UNAVAILABLE_REASON}));
    error.context.next_steps.push(UNAVAILABLE_NEXT_STEP.into());
    error
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revision {
    pub revision: WireU64,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Submit {
    pub revision: WireU64,
    #[schemars(length(min = 1, max = 4096))]
    pub text: String,
}
#[derive(Deserialize, JsonSchema)]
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

/// The window's conversation, lent for one call.
pub trait StrategyDescribeHost {
    /// Run `command` on the conversation and answer its status.
    ///
    /// # Errors
    ///
    /// The conversation's refusal, such as [`unavailable_error`].
    fn describe(&mut self, command: Command) -> Result<Status, ControlError>;
}

/// Dock every `strategy.describe.*` call; `available` says whether a
/// provider is configured, and the mutations publish it as their
/// availability.
///
/// # Errors
///
/// A capability is already docked.
pub fn register<D, H, A>(registry: &mut D, available: bool) -> Result<(), RegistryError>
where
    D: ActionDock<H, A>,
    H: StrategyDescribeHost + ?Sized,
    A: JournalAccess,
{
    if available {
        dock_every::<true, D, H, A>(registry)
    } else {
        dock_every::<false, D, H, A>(registry)
    }
}

fn dock_every<const AVAILABLE: bool, D, H, A>(registry: &mut D) -> Result<(), RegistryError>
where
    D: ActionDock<H, A>,
    H: StrategyDescribeHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Describe<Open, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Empty, _, _, _>(registry)?;
    dock_call::<Describe<Submit, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Describe<Cancel, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Describe<Save, AVAILABLE>, _, _, _>(registry)
}

impl<H: StrategyDescribeHost + ?Sized> Call<H> for Empty {
    type Input = Self;
    type Answer = Status;

    const SPEC: CallSpec = CallSpec {
        id: READ_CAPABILITY_ID,
        module: STRATEGY_MODULE_ID,
        title: "Read strategy description",
        description: "Read conversation progress, preview markers and saved identity.",
        permissions: READ_PERMISSIONS,
        event: None,
        replay: ReplayTrace::Excluded,
        posture: read_posture,
    };

    fn run<A: JournalAccess>(
        Empty {}: Empty,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        host.describe(Command::Read)
    }
}

/// One conversation mutation: its spec and the command its input sends.
trait DescribeCommand {
    type Input: DeserializeOwned + JsonSchema;
    const SPEC: CallSpec;
    /// The command, or the size refusal the schema states but serde cannot.
    const SEND: fn(Self::Input) -> Result<Command, ControlError>;
}

/// The call a mutation docks as, published available or not.
struct Describe<C, const AVAILABLE: bool>(PhantomData<C>);

impl<H, C, const AVAILABLE: bool> Call<H> for Describe<C, AVAILABLE>
where
    H: StrategyDescribeHost + ?Sized,
    C: DescribeCommand,
{
    type Input = C::Input;
    type Answer = Status;

    const SPEC: CallSpec = CallSpec {
        posture: if AVAILABLE {
            mutation_posture
        } else {
            unavailable_posture
        },
        ..C::SPEC
    };

    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        host.describe((C::SEND)(input)?)
    }

    fn entry(_asked: Value, answer: &Value) -> Value {
        json!({"operation": C::SPEC.id, "revision": answer["revision"]})
    }
}

/// A mutation's spec: owned by the `strategy` module, journaled as
/// [`EVENT`] and kept out of replay, since it reaches the provider.
const fn command(id: &'static str, title: &'static str, description: &'static str) -> CallSpec {
    CallSpec {
        id,
        module: STRATEGY_MODULE_ID,
        title,
        description,
        permissions: MUTATION_PERMISSIONS,
        event: Some(EVENT),
        replay: ReplayTrace::Excluded,
        posture: mutation_posture,
    }
}

/// The script tier's posture with the conversation's: a request key on
/// every call, a durable save and a submit that reaches the provider.
fn mutation_posture(spec: &CallSpec) -> CapabilityDescriptor {
    let mut desc = script_descriptor(spec.id, spec.title, spec.description, Value::Null, Value::Null);
    desc.persistence = if spec.id == SAVE_CAPABILITY_ID {
        EffectPersistence::Durable
    } else {
        EffectPersistence::Transient
    };
    if spec.id == SUBMIT_CAPABILITY_ID {
        desc.effect = EffectId::new(STRATEGY_PROVIDER_EFFECT_ID).expect("static effect id");
        desc.risk_flags
            .insert(RiskFlagId::new(STRATEGY_PROVIDER_RISK).expect("static risk flag"));
        desc.reversible = false;
    }
    desc.idempotency = IdempotencyPolicy::Required;
    desc.expected_cost.max_response_bytes =
        Some(quantick_control::limits::CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES);
    desc.stale_input_safety = Some("A request key prevents duplicate work. Submit, cancel and save also name the pinned revision.".into());
    desc
}

fn unavailable_posture(spec: &CallSpec) -> CapabilityDescriptor {
    CapabilityDescriptor {
        availability: Availability {
            status: AvailabilityStatus::Unavailable,
            reason_code: Some(AvailabilityReasonId::new(UNAVAILABLE_REASON).expect("static reason")),
            next_step: Some(UNAVAILABLE_NEXT_STEP.into()),
        },
        ..mutation_posture(spec)
    }
}

struct Open;

impl DescribeCommand for Open {
    type Input = Empty;
    const SPEC: CallSpec = command(
        OPEN_CAPABILITY_ID,
        "Open strategy description",
        "Start a conversation pinned to the focused chart.",
    );
    const SEND: fn(Empty) -> Result<Command, ControlError> = |Empty {}| Ok(Command::Open);
}

impl DescribeCommand for Submit {
    type Input = Self;
    const SPEC: CallSpec = command(
        SUBMIT_CAPABILITY_ID,
        "Submit a strategy description",
        "Send a sentence or clarification and pinned chart context to the configured provider.",
    );
    const SEND: fn(Self) -> Result<Command, ControlError> = |Submit { revision, text }| {
        if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
            return Err(ControlError::invalid_request(
                "Message exceeds the size limit or is blank",
            ));
        }
        Ok(Command::Submit {
            revision: revision.get(),
            text,
        })
    };
}

struct Cancel;

impl DescribeCommand for Cancel {
    type Input = Revision;
    const SPEC: CallSpec = command(
        CANCEL_CAPABILITY_ID,
        "Cancel strategy description",
        "Invalidate pending work for the named conversation revision.",
    );
    const SEND: fn(Revision) -> Result<Command, ControlError> = |Revision { revision }| {
        Ok(Command::Cancel {
            revision: revision.get(),
        })
    };
}

impl DescribeCommand for Save {
    type Input = Self;
    const SPEC: CallSpec = command(
        SAVE_CAPABILITY_ID,
        "Save described strategy",
        "Create a new strategy source and publish its prepared alarm-only instances.",
    );
    const SEND: fn(Self) -> Result<Command, ControlError> = |Save { revision, id }| {
        if id.trim().is_empty() || id.len() > STRATEGY_NAME_MAX_BYTES {
            return Err(ControlError::invalid_request("Invalid strategy file name"));
        }
        Ok(Command::Save {
            revision: revision.get(),
            id,
        })
    };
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
        schema_document::<Submit>("strategy-describe-submit-input-v1.schema.json"),
        schema_document::<Revision>("strategy-describe-cancel-input-v1.schema.json"),
        schema_document::<Save>("strategy-describe-save-input-v1.schema.json"),
        schema_document::<Status>("strategy-describe-result-v1.schema.json"),
    ]
}
