//! `strategy.describe.*`: the chart-aware strategy conversation as named calls,
//! docked available or not as the host says. Provider credentials are never part of this contract.
use quantick_control::{
    error::{ControlError, codes},
    id::{AvailabilityReasonId, ErrorCode},
    registry::{
        AvailabilityStatus, CapabilityDescriptor, EffectPersistence, IdempotencyPolicy,
        RegistryError,
    },
    schema::schema_document,
    wire::WireU64,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::{actions::ReplayTrace, authority as auth};
use quantick_operability::{Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::marker::PhantomData;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, dock_call_with};
use crate::lend::WorkspaceLender;
use quantick_control_wire::readback::{Readback, journal};
use quantick_control_wire::script::{SCRIPT, STRATEGY_NAME_MAX_BYTES};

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
    let code = crate::ids::static_id(ErrorCode::new(codes::CAPABILITY_UNAVAILABLE));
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

/// The owner of the strategy conversation, built from the window's lent calls.
pub trait DescribeOwner {
    fn describe(&mut self, command: Command) -> Result<Status, ControlError>;
}

/// The window's conversation, lent for one call; a refusal is its own.
pub trait StrategyDescribeHost {
    fn describe(&mut self, command: Command) -> Result<Status, ControlError>;
}

/// Every window that lends its calls lends the conversation: the lent calls
/// are the owner, so the window carries no impl of its own.
impl<H: WorkspaceLender + ?Sized> StrategyDescribeHost for H
where
    for<'a> H::Calls<'a>: DescribeOwner,
{
    fn describe(&mut self, command: Command) -> Result<Status, ControlError> {
        self.calls().describe(command)
    }
}

/// Dock every call; the mutations publish whether a provider is `available`.
pub fn register<H, A>(
    registry: &mut ActionRegistry<H, A>,
    available: bool,
) -> Result<(), RegistryError>
where
    H: StrategyDescribeHost + ?Sized,
    A: JournalAccess,
{
    let edit: fn(&mut CapabilityDescriptor) = if available { |_| {} } else { unavailable };
    dock_call::<Describe<Read>, _, _>(registry)?;
    dock_call_with::<Describe<Empty>, _, _>(registry, edit)?;
    dock_call_with::<Describe<Submit>, _, _>(registry, edit)?;
    dock_call_with::<Describe<Revision>, _, _>(registry, edit)?;
    dock_call_with::<Describe<Save>, _, _>(registry, edit)
}

trait DescribeCommand {
    type Input: DeserializeOwned + JsonSchema;
    const SPEC: CallSpec;
    fn command(input: Self::Input) -> Command;
}

struct Describe<C>(PhantomData<C>);

impl<H: StrategyDescribeHost + ?Sized, C: DescribeCommand> Call<H> for Describe<C> {
    type Input = C::Input;
    type Answer = Status;
    const SPEC: CallSpec = C::SPEC;
    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        host.describe(checked(C::command(input))?)
    }
    fn entry(_asked: Value, answer: &Value) -> Value {
        json!({"operation": C::SPEC.spec.id, "revision": answer["revision"]})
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

/// A mutation's spec, journaled as [`EVENT`] and never replayed: it acts on the live conversation.
const fn spec(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    posture: auth::Posture,
) -> CallSpec {
    CallSpec {
        spec: auth::Spec {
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
            stale_input_safety: Some(
                "A request key prevents duplicate work. Submit, cancel and save also name the pinned revision.",
            ),
            posture,
            pagination: None,
        },
        event: Some(EVENT),
        replay: ReplayTrace::Excluded,
    }
}

/// A conversation step: the script tier's, keyed so a retry does no
/// duplicate work, and gone with the session.
const STEP: auth::Posture = auth::Posture {
    persistence: EffectPersistence::Transient,
    idempotency: IdempotencyPolicy::Required,
    cost: quantick_control::limits::CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES,
    ..SCRIPT
};

fn unavailable(desc: &mut CapabilityDescriptor) {
    desc.availability.status = AvailabilityStatus::Unavailable;
    desc.availability.reason_code = Some(crate::ids::static_id(AvailabilityReasonId::new(
        UNAVAILABLE_REASON,
    )));
    desc.availability.next_step = Some(UNAVAILABLE_NEXT_STEP.into());
}

struct Read;

impl DescribeCommand for Read {
    type Input = Empty;
    const SPEC: CallSpec = CallSpec::untraced(auth::Spec {
        id: READ_CAPABILITY_ID,
        module: auth::STRATEGY_MODULE_ID,
        title: "Read strategy description",
        description: "Read conversation progress, preview markers and saved identity.",
        permissions: &["observe", "observe.user_text"],
        stale_input_safety: None,
        posture: auth::READ,
        pagination: None,
    });
    fn command(_: Empty) -> Command {
        Command::Read
    }
}

impl DescribeCommand for Empty {
    type Input = Empty;
    const SPEC: CallSpec = spec(
        OPEN_CAPABILITY_ID,
        "Open strategy description",
        "Start a conversation pinned to the focused chart.",
        STEP,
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
        // Sending the chart to the provider cannot be taken back.
        auth::Posture {
            effect: auth::STRATEGY_PROVIDER_EFFECT_ID,
            risk_flags: &[auth::STRATEGY_PROVIDER_RISK],
            reversible: false,
            ..STEP
        },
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
        STEP,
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
        auth::Posture {
            persistence: EffectPersistence::Durable,
            ..STEP
        },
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
        schema_document::<Status>("strategy-describe-result-v1.schema.json"),
    ]
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "strategy.describe",
    title: "Describe a strategy",
    reach: "Panels > Describe a strategy...",
    keys: &[(Source::MenuEntry, "Describe a strategy...")],
    mapping: Mapping::Capabilities(&[
        "strategy.describe.open",
        "strategy.describe.read",
        "strategy.describe.submit",
        "strategy.describe.cancel",
        "strategy.describe.save",
    ]),
}];
