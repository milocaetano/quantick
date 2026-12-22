//! `strategy.describe.*`: the chart-aware strategy conversation as named calls,
//! docked available or not as the host says. Provider credentials are never part of this contract.
use quantick_control::{
    error::ControlError,
    id::AvailabilityReasonId,
    registry::{
        AvailabilityStatus, CapabilityDescriptor, EffectPersistence, IdempotencyPolicy,
        RegistryError,
    },
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::{actions::ReplayTrace, authority as auth};
use quantick_operability::{Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::marker::PhantomData;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control_wire::script::{SCRIPT, STRATEGY_NAME_MAX_BYTES};
use quantick_control_wire::strategy_describe::{
    CANCEL_CAPABILITY_ID, Command, EVENT, Empty, MAX_TEXT_BYTES, OPEN_CAPABILITY_ID,
    READ_CAPABILITY_ID, Revision, SAVE_CAPABILITY_ID, SUBMIT_CAPABILITY_ID, Save, Status, Submit,
    UNAVAILABLE_NEXT_STEP, UNAVAILABLE_REASON,
};

/// The owner of the strategy conversation, built from the window's lent calls.
pub trait DescribeOwner {
    fn describe(&mut self, command: Command) -> Result<Status, ControlError>;
}

/// The conversation's family: every call borrows the window's [`DescribeOwner`].
pub struct StrategyDescribe;

impl Family for StrategyDescribe {
    type Lent<'a> = Box<dyn DescribeOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: DescribeOwner + 'a> From<T> for Box<dyn DescribeOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// Dock every call; the mutations publish whether a provider is `available`.
pub fn register<H, A>(
    registry: &mut ActionRegistry<H, A>,
    available: bool,
) -> Result<(), RegistryError>
where
    H: Lend<StrategyDescribe> + ?Sized,
    A: JournalAccess,
{
    dock_call::<Describe<Read>, _, _>(registry)?;
    mutation::<Empty, H, A>(registry, available)?;
    mutation::<Submit, H, A>(registry, available)?;
    mutation::<Revision, H, A>(registry, available)?;
    mutation::<Save, H, A>(registry, available)
}

/// Dock one mutation, published as unavailable without a provider.
fn mutation<C, H, A>(
    registry: &mut ActionRegistry<H, A>,
    available: bool,
) -> Result<(), RegistryError>
where
    C: DescribeCommand,
    H: Lend<StrategyDescribe> + ?Sized,
    A: JournalAccess,
{
    if available {
        dock_call::<Describe<C>, _, _>(registry)
    } else {
        dock_call::<Unprovided<C>, _, _>(registry)
    }
}

/// [`Describe<C>`] as a window without a provider publishes it.
struct Unprovided<C>(PhantomData<C>);

impl<H: Lend<StrategyDescribe> + ?Sized, C: DescribeCommand> Call<H> for Unprovided<C> {
    type Input = C::Input;
    type Answer = Status;
    const SPEC: CallSpec = C::SPEC;
    const PUBLISH: fn(&mut CapabilityDescriptor) = unavailable;
    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        <Describe<C> as Call<H>>::run(input, host, cx)
    }
}

trait DescribeCommand {
    type Input: DeserializeOwned + JsonSchema;
    const SPEC: CallSpec;
    fn command(input: Self::Input) -> Command;
}

struct Describe<C>(PhantomData<C>);

impl<H: Lend<StrategyDescribe> + ?Sized, C: DescribeCommand> Call<H> for Describe<C> {
    type Input = C::Input;
    type Answer = Status;
    const SPEC: CallSpec = C::SPEC;
    fn run<A: JournalAccess>(
        input: C::Input,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Status, ControlError> {
        host.lend().describe(checked(C::command(input))?)
    }
    fn entry(_asked: Value, answer: &Value) -> Value {
        json!({"operation": C::SPEC.spec.id, "revision": answer["revision"]})
    }
}

/// The size refusals the schemas state but decoding does not enforce.
pub fn checked(command: Command) -> Result<Command, ControlError> {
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
    desc.availability.reason_code = Some(quantick_control_wire::held::static_id(
        AvailabilityReasonId::new(UNAVAILABLE_REASON),
    ));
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

#[cfg(test)]
#[path = "strategy_describe_tests.rs"]
mod tests;
