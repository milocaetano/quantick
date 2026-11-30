//! `strategy.describe.*`: the chart-aware strategy conversation as named calls,
//! docked available or not as the host says. Provider credentials are never part of this contract.
use quantick_control::{
    error::{ControlError, codes},
    id::{AvailabilityReasonId, EffectId, ErrorCode, RiskFlagId},
    registry::{
        AvailabilityStatus, CapabilityDescriptor, EffectPersistence, IdempotencyPolicy,
        RegistryError,
    },
    schema::schema_document,
    wire::WireU64,
};
use quantick_control_host::{actions::ReplayTrace, authority as auth};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::marker::PhantomData;

use crate::call::{Call, CallCx, CallSpec, dock_call, read_posture};
use crate::wire::readback::{Readback, journal};
use crate::wire::script::{STRATEGY_NAME_MAX_BYTES, script_descriptor};
use crate::{JournalAccess, dock::ActionDock};

pub const OPEN_CAPABILITY_ID: &str = "strategy.describe.open";
pub const READ_CAPABILITY_ID: &str = "strategy.describe.read";
pub const SUBMIT_CAPABILITY_ID: &str = "strategy.describe.submit";
pub const CANCEL_CAPABILITY_ID: &str = "strategy.describe.cancel";
pub const SAVE_CAPABILITY_ID: &str = "strategy.describe.save";
pub const EVENT: &str = "strategy.describe.changed";
const UNAVAILABLE_REASON: &str = "strategy.describe_unavailable";
const UNAVAILABLE_NEXT_STEP: &str = "Read strategy.describe.read for conversation status.";
pub const MAX_TEXT_BYTES: usize = 4096;

pub fn unavailable_error() -> ControlError {
    let code = ErrorCode::new(codes::CAPABILITY_UNAVAILABLE).expect("static error code");
    let mut error = ControlError::new(code, "Strategy description is unavailable", false);
    error.context.details = Some(json!({"reason_code": UNAVAILABLE_REASON}));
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

/// The window's conversation, lent for one call; a refusal is its own.
pub trait StrategyDescribeHost {
    fn describe(&mut self, command: Command) -> Result<Status, ControlError>;
}

/// Dock every call; the mutations publish whether a provider is `available`.
pub fn register<D, H, A>(registry: &mut D, available: bool) -> Result<(), RegistryError>
where
    D: ActionDock<H, A>,
    H: StrategyDescribeHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Describe<Read, true>, _, _, _>(registry)?;
    if available {
        dock_mutations::<true, D, H, A>(registry)
    } else {
        dock_mutations::<false, D, H, A>(registry)
    }
}

fn dock_mutations<const AVAILABLE: bool, D, H, A>(registry: &mut D) -> Result<(), RegistryError>
where
    D: ActionDock<H, A>,
    H: StrategyDescribeHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Describe<Open, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Describe<Submit, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Describe<Revision, AVAILABLE>, _, _, _>(registry)?;
    dock_call::<Describe<Save, AVAILABLE>, _, _, _>(registry)
}

/// One call: its spec and the command its input sends.
trait DescribeCommand {
    type Input: DeserializeOwned + JsonSchema;
    const SPEC: CallSpec;
    fn command(input: Self::Input) -> Command;
}

/// The call a command docks as; an unavailable one publishes why.
struct Describe<C, const AVAILABLE: bool>(PhantomData<C>);

impl<H: StrategyDescribeHost + ?Sized, C: DescribeCommand, const AVAILABLE: bool> Call<H>
    for Describe<C, AVAILABLE>
{
    type Input = C::Input;
    type Answer = Status;
    const SPEC: CallSpec = CallSpec {
        posture: if AVAILABLE {
            C::SPEC.posture
        } else {
            unavailable
        },
        ..C::SPEC
    };
    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        host.describe(checked(C::command(input))?)
    }
    fn entry(_asked: Value, answer: &Value) -> Value {
        json!({"operation": C::SPEC.id, "revision": answer["revision"]})
    }
}

/// The size refusals the schemas state but decoding does not enforce.
fn checked(command: Command) -> Result<Command, ControlError> {
    let refused = |text: &str, max| text.trim().is_empty() || text.len() > max;
    match &command {
        Command::Submit { text, .. } if refused(text, MAX_TEXT_BYTES) => Err(
            ControlError::invalid_request("Message exceeds the size limit or is blank"),
        ),
        Command::Save { id, .. } if refused(id, STRATEGY_NAME_MAX_BYTES) => {
            Err(ControlError::invalid_request("Invalid strategy file name"))
        }
        _ => Ok(command),
    }
}

/// A mutation's spec: the script tier, the trader's words and the describe
/// grant, journaled as [`EVENT`]; no call replays, since each reaches the provider.
const fn spec(id: &'static str, title: &'static str, description: &'static str) -> CallSpec {
    CallSpec {
        id,
        module: auth::STRATEGY_MODULE_ID,
        title,
        description,
        permissions: &[
            auth::ANNOTATE_PERMISSION_ID,
            auth::SCRIPT_PERMISSION_ID,
            "observe.user_text",
            auth::STRATEGY_DESCRIBE_PERMISSION_ID,
        ],
        event: Some(EVENT),
        replay: ReplayTrace::Excluded,
        posture,
    }
}

fn posture(spec: &CallSpec) -> CapabilityDescriptor {
    let (id, title, about) = (spec.id, spec.title, spec.description);
    let mut desc = script_descriptor(id, title, about, Value::Null, Value::Null);
    if id != SAVE_CAPABILITY_ID {
        desc.persistence = EffectPersistence::Transient;
    }
    if id == SUBMIT_CAPABILITY_ID {
        desc.effect = EffectId::new(auth::STRATEGY_PROVIDER_EFFECT_ID).expect("static effect id");
        desc.risk_flags
            .insert(RiskFlagId::new(auth::STRATEGY_PROVIDER_RISK).expect("static risk flag"));
        desc.reversible = false;
    }
    desc.idempotency = IdempotencyPolicy::Required;
    desc.expected_cost.max_response_bytes =
        Some(quantick_control::limits::CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES);
    desc.stale_input_safety = Some("A request key prevents duplicate work. Submit, cancel and save also name the pinned revision.".into());
    desc
}

fn unavailable(spec: &CallSpec) -> CapabilityDescriptor {
    let mut desc = posture(spec);
    desc.availability.status = AvailabilityStatus::Unavailable;
    desc.availability.reason_code =
        Some(AvailabilityReasonId::new(UNAVAILABLE_REASON).expect("static"));
    desc.availability.next_step = Some(UNAVAILABLE_NEXT_STEP.into());
    desc
}

struct Read;

impl DescribeCommand for Read {
    type Input = Empty;
    const SPEC: CallSpec = CallSpec {
        permissions: &["observe", "observe.user_text"],
        event: None,
        posture: read_posture,
        ..spec(
            READ_CAPABILITY_ID,
            "Read strategy description",
            "Read conversation progress, preview markers and saved identity.",
        )
    };
    fn command(_: Empty) -> Command {
        Command::Read
    }
}

struct Open;

impl DescribeCommand for Open {
    type Input = Empty;
    const SPEC: CallSpec = spec(
        OPEN_CAPABILITY_ID,
        "Open strategy description",
        "Start a conversation pinned to the focused chart.",
    );
    fn command(_: Empty) -> Command {
        Command::Open
    }
}

impl DescribeCommand for Submit {
    type Input = Self;
    const SPEC: CallSpec = spec(
        SUBMIT_CAPABILITY_ID,
        "Submit a strategy description",
        "Send a sentence or clarification and pinned chart context to the configured provider.",
    );
    fn command(Self { revision, text }: Self) -> Command {
        let revision = revision.get();
        Command::Submit { revision, text }
    }
}

impl DescribeCommand for Revision {
    type Input = Self;
    const SPEC: CallSpec = spec(
        CANCEL_CAPABILITY_ID,
        "Cancel strategy description",
        "Invalidate pending work for the named conversation revision.",
    );
    fn command(Self { revision }: Self) -> Command {
        let revision = revision.get();
        Command::Cancel { revision }
    }
}

impl DescribeCommand for Save {
    type Input = Self;
    const SPEC: CallSpec = spec(
        SAVE_CAPABILITY_ID,
        "Save described strategy",
        "Create a new strategy source and publish its prepared alarm-only instances.",
    );
    fn command(Self { revision, id }: Self) -> Command {
        let revision = revision.get();
        Command::Save { revision, id }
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
        schema_document::<Submit>("strategy-describe-submit-input-v1.schema.json"),
        schema_document::<Revision>("strategy-describe-cancel-input-v1.schema.json"),
        schema_document::<Save>("strategy-describe-save-input-v1.schema.json"),
        schema_document::<Status>("strategy-describe-result-v1.schema.json"),
    ]
}
