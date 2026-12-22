//! One typed adapter for every call whose input and answer are owner types.
//!
//! A call is an owner type — the input its owner already decodes — plus one
//! `impl Call` here: what the call publishes ([`CallSpec`]) and what it runs.
//! Calls that share one input are zero-sized markers naming it as
//! [`Call::Input`], so the shared input publishes one schema.
//! [`dock_call`] builds the descriptor from the spec and the two types' own
//! schemas, so the published contract cannot drift from what is decoded, and
//! docks one erasure that parses, runs, journals and encodes. [`parse`] and
//! [`answer`] are that erasure's two ends, for a hand-written handler too.
//! The impls live in this crate, beside the family's other handlers, so an
//! owner gains no dependency on the control plane.

use quantick_control::{
    envelope::ActorContext,
    error::{ControlError, codes},
    id::ErrorCode,
    registry::{CapabilityDescriptor, RegistryError},
};
use quantick_control_host::actions::{ActionRegistry, ActionResolver, ReplayTrace};
use quantick_control_host::authority::{Spec, spec_descriptor};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::command::CommandId;
use quantick_control_wire::held::Invariant as _;
use schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::JournalAccess;
use crate::invalid;

/// What a call publishes besides its two schemas, and how it journals.
#[derive(Clone, Copy, Debug)]
pub struct CallSpec {
    pub spec: Spec,
    /// The journal kind a successful call appends under; `None` journals
    /// nothing.
    pub event: Option<&'static str>,
    pub replay: ReplayTrace,
}

impl CallSpec {
    /// A call a replay's trace records, journaling nothing of its own.
    #[must_use]
    pub const fn traced(spec: Spec) -> Self {
        Self {
            spec,
            event: None,
            replay: ReplayTrace::Recorded,
        }
    }

    /// A call a replay's trace records that journals its answer under `kind`.
    #[must_use]
    pub const fn journaled(spec: Spec, kind: &'static str) -> Self {
        Self {
            spec,
            event: Some(kind),
            replay: ReplayTrace::Recorded,
        }
    }

    /// A call outside every replay, journaling nothing of its own.
    #[must_use]
    pub const fn untraced(spec: Spec) -> Self {
        Self {
            spec,
            event: None,
            replay: ReplayTrace::Excluded,
        }
    }
}

/// What a running call may reach besides its host: who asked and the
/// journal.
pub struct CallCx<'a, A> {
    pub actor: &'a ActorContext,
    pub access: &'a mut A,
}

impl<A: JournalAccess> CallCx<'_, A> {
    /// Whether the trader's own hand runs the call: a rerun asks the recorded
    /// run whose hand it was, so a replayed hand act stays the trader's and is
    /// not automation's.
    #[must_use]
    pub fn by_hand(&self) -> bool {
        let kind = (self.access.recorded_actor()).map_or(self.actor.actor_kind, |(kind, _)| kind);
        kind == quantick_control::envelope::ActorKind::HumanUi
    }
}

/// One call over host `H`.
pub trait Call<H: ?Sized> {
    /// The owner type the call decodes: `Self`, or the input a marker shares.
    type Input: DeserializeOwned + JsonSchema;
    type Answer: Serialize + JsonSchema;

    const SPEC: CallSpec;

    /// Run the call on `host`.
    ///
    /// # Errors
    ///
    /// The refusal, in words a caller can correct.
    fn run<A: JournalAccess>(
        input: Self::Input,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Self::Answer, ControlError>;

    /// The journal payload for a successful call: the encoded answer, unless
    /// the family records more.
    fn entry(_asked: Value, answer: &Value) -> Value {
        answer.clone()
    }
}

/// Decode a caller's input as `T`; a value that does not fit is refused in
/// the decoder's words.
///
/// # Errors
///
/// The input is not a `T`.
pub fn parse<T: DeserializeOwned>(input: &Value) -> Result<T, ControlError> {
    serde_json::from_value(input.clone()).map_err(invalid)
}

/// Encode an answer for the wire.
///
/// # Errors
///
/// The answer does not encode.
pub fn answer<T: Serialize>(answer: &T) -> Result<Value, ControlError> {
    serde_json::to_value(answer).map_err(invalid)
}

/// Encode `result`, journal it under `module` and `kind` — wrapped as
/// `{ key: answer }` when `key` is given, else as the answer itself — and
/// answer it: one row per hand-written call that succeeded.
///
/// # Errors
///
/// The answer does not encode; nothing is journaled then.
pub fn journal_answer<A: JournalAccess, R: Serialize>(
    access: &mut A,
    actor: &ActorContext,
    module: &str,
    kind: &str,
    key: Option<&str>,
    result: &R,
) -> Result<Value, ControlError> {
    let value = answer(result)?;
    let payload = match key {
        Some(key) => serde_json::json!({ key: value.clone() }),
        None => value.clone(),
    };
    access.record_event(NewEvent::by(module, kind, actor, payload));
    Ok(value)
}

/// A Durable write that did not land: retryable
/// `control.capability_unavailable` carrying `code` as `details.code`.
pub(crate) fn write_failed(code: &str, message: String) -> ControlError {
    let unavailable = ErrorCode::new(codes::CAPABILITY_UNAVAILABLE);
    let mut error = ControlError::new(
        unavailable.invariant("static error code is valid"),
        message,
        true,
    );
    error.context.details = Some(serde_json::json!({ "code": code }));
    error
}

/// Dock `C` into `registry`.
///
/// # Errors
///
/// The capability is already docked.
pub fn dock_call<C, H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    C: Call<H>,
    H: ?Sized,
    A: JournalAccess,
{
    dock_call_with::<C, H, A>(registry, |_| {})
}

/// [`dock_call`], with `edit` applied to the descriptor first: the posture
/// only the host knows when it docks, such as whether a provider is set up.
///
/// # Errors
///
/// The capability is already docked.
pub fn dock_call_with<C, H, A>(
    registry: &mut ActionRegistry<H, A>,
    edit: fn(&mut CapabilityDescriptor),
) -> Result<(), RegistryError>
where
    C: Call<H>,
    H: ?Sized,
    A: JournalAccess,
{
    let mut descriptor = spec_descriptor::<C::Input, C::Answer>(&C::SPEC.spec);
    edit(&mut descriptor);
    match C::SPEC.replay {
        ReplayTrace::Recorded => registry.register(descriptor, erased::<C, H, A>),
        ReplayTrace::Excluded => registry.register_outside_replay(descriptor, erased::<C, H, A>),
    }
}

/// [`dock_call_with`], for the call a surface invokes by `command`: the id's
/// input type is the call's own, and an id naming another call docks nothing.
///
/// # Errors
///
/// The capability is already docked, or `command` names another call.
pub fn dock_command<C, H, A>(
    registry: &mut ActionRegistry<H, A>,
    command: CommandId<C::Input>,
    edit: fn(&mut CapabilityDescriptor),
) -> Result<(), RegistryError>
where
    C: Call<H>,
    H: ?Sized,
    A: JournalAccess,
{
    if command.id != C::SPEC.spec.id {
        let id = command.id.to_owned();
        return Err(RegistryError::Unknown {
            kind: "command",
            id,
        });
    }
    dock_call_with::<C, H, A>(registry, edit)
}

/// A call whose input is settled against the window before it runs: the
/// caller writes [`Resolved::Asked`], and what [`Resolved::resolve`] makes of
/// it is the call's own input, which the control trace records and a replay
/// hands back as it was.
pub trait Resolved<H: ?Sized>: Call<H> {
    type Asked: DeserializeOwned + JsonSchema;

    /// Settle `asked` against `host` as it is now.
    ///
    /// # Errors
    ///
    /// The refusal, in words a caller can correct.
    fn resolve(asked: Self::Asked, host: &H) -> Result<Self::Input, ControlError>;
}

/// Dock `C`, publishing [`Resolved::Asked`] as its input and, when the spec
/// records in a replay's trace, recording the settled input there.
///
/// # Errors
///
/// The capability is already docked.
pub fn dock_resolved<C, H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    C: Resolved<H, Input: Serialize>,
    H: ?Sized,
    A: JournalAccess,
{
    let descriptor = spec_descriptor::<C::Asked, C::Answer>(&C::SPEC.spec);
    let resolve: ActionResolver<H> =
        |host, _actor, input| answer(&C::resolve(parse(&input)?, host)?);
    let schema = quantick_control::schema::generated_schema::<C::Input>();
    match C::SPEC.replay {
        ReplayTrace::Recorded => {
            registry.register_resolved(descriptor, erased::<C, H, A>, resolve, schema)
        }
        ReplayTrace::Excluded => registry.register_resolved_outside_replay(
            descriptor,
            erased::<C, H, A>,
            resolve,
            schema,
        ),
    }
}

/// The handler [`dock_call`] docks for `C`, for a test that drives one call.
#[cfg(test)]
pub(crate) fn handler<C: Call<H>, H: ?Sized, A: JournalAccess>()
-> quantick_control_host::actions::ActionHandler<H, A> {
    erased::<C, H, A>
}

fn erased<C: Call<H>, H: ?Sized, A: JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let asked: C::Input = parse(input)?;
    let mut cx = CallCx { actor, access };
    let answer = answer(&C::run(asked, host, &mut cx)?)?;
    if let Some(kind) = C::SPEC.event {
        let entry = C::entry(input.clone(), &answer);
        access.record_event(NewEvent::by(C::SPEC.spec.module, kind, actor, entry));
    }
    Ok(answer)
}

/// Register a typed action handler under `spec`, deriving its input and output
/// schemas from `I` and `O`.
///
/// # Errors
///
/// The capability is already registered.
pub fn register_typed<I, O, H, A>(
    registry: &mut ActionRegistry<H, A>,
    spec: &Spec,
    handler: quantick_control_host::actions::ActionHandler<H, A>,
) -> Result<(), RegistryError>
where
    I: DeserializeOwned + JsonSchema,
    O: Serialize + JsonSchema,
    H: ?Sized,
{
    registry.register(spec_descriptor::<I, O>(spec), handler)
}

/// [`register_typed`], excluded from replay traces.
///
/// # Errors
///
/// The capability is already registered.
pub fn register_typed_outside_replay<I, O, H, A>(
    registry: &mut ActionRegistry<H, A>,
    spec: &Spec,
    handler: quantick_control_host::actions::ActionHandler<H, A>,
) -> Result<(), RegistryError>
where
    I: DeserializeOwned + JsonSchema,
    O: Serialize + JsonSchema,
    H: ?Sized,
{
    registry.register_outside_replay(spec_descriptor::<I, O>(spec), handler)
}

/// Parse `input` as `I`, run `run(host, parsed)`, and encode `O` as JSON.
///
/// # Errors
///
/// Input parsing fails, `run` refuses, or output serialization fails.
pub fn run_typed<I, O, H: ?Sized>(
    host: &mut H,
    input: &Value,
    run: impl FnOnce(&mut H, I) -> Result<O, ControlError>,
) -> Result<Value, ControlError>
where
    I: DeserializeOwned,
    O: Serialize,
{
    answer(&run(host, parse(input)?)?)
}

/// Parse `input` as `I`, validate and extract the pane address via `prepare`
/// before resolving the pane, run `run(pane, parsed, prepared)`, and encode
/// `O` as JSON.
///
/// # Errors
///
/// Input parsing fails, `prepare` refuses, the pane cannot be resolved, `run`
/// refuses, or output serialization fails.
pub fn run_addressed_pane<I, V, O, H>(
    host: &mut H,
    input: &Value,
    prepare: impl FnOnce(
        &I,
    ) -> Result<
        (
            quantick_control::wire::WireU64,
            quantick_control::wire::WireU64,
            V,
        ),
        ControlError,
    >,
    run: impl FnOnce(&mut H::Pane, I, V) -> Result<O, ControlError>,
) -> Result<Value, ControlError>
where
    I: DeserializeOwned,
    O: Serialize,
    H: crate::addressed_pane::AddressedPanePort + ?Sized,
{
    let parsed: I = parse(input)?;
    let (tab_id, pane_id, prepared) = prepare(&parsed)?;
    answer(&run(
        host.addressed_pane(tab_id, pane_id)?,
        parsed,
        prepared,
    )?)
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod call_tests;
