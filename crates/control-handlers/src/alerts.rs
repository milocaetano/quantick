//! Admitted alert operations over one persistent owner; no delivery on mutation.
//!
//! Every alert call is a [`Call`] over a host that lends the [`Alerts`]
//! family, so the trader's hand, invoked from the window, and an agent reach
//! the same handler and journal the same `alerts.changed` row.
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call, parse};
use crate::lend::{Family, Lend};
use quantick_alerts::sound::{DEFAULT_ALARM_PLAY_SECS, DEFAULT_ALARM_SOUND};
use quantick_alerts::{AlertCommand, AlertError, AlertId, AlertSpec, AlertView, CommandResult};
use quantick_control::registry::CapabilityDescriptor;
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::EmptyInput;
use quantick_control_wire::alerts::{self as schema, wire_price, wire_spec};
use quantick_control_wire::command::Invoke;
use quantick_operability::{Mapping, Source, UiBehaviour};
use serde_json::{Value, json};

/// The alert book's owner, lent for one call: opening the manager, resolving
/// a drawing target and the runtime every read and command goes through.
pub trait AlertDefinitionsPort {
    fn alert_open(&mut self) -> Result<(), AlertError> {
        Err(AlertError::Unavailable)
    }
    fn alert_resolve_target(
        &mut self,
        _selector: schema::DrawingSelector,
    ) -> Result<quantick_alerts::DurableDrawingRef, schema::TargetResolveError> {
        Err(schema::TargetResolveError::Unavailable)
    }
    /// The owner of the alert book and its store: every read and command
    /// goes through it, so a mutation persists before it answers success.
    fn alert_runtime(&mut self) -> &mut quantick_stores::alerts::AlertRuntime;
}

/// The alerts family: every call borrows the window's [`AlertDefinitionsPort`].
pub struct Alerts;

impl Family for Alerts {
    type Lent<'a> = Box<dyn AlertDefinitionsPort + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: AlertDefinitionsPort + 'a> From<T> for Box<dyn AlertDefinitionsPort + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// # Errors
/// A capability is already docked.
pub fn register<H: Lend<Alerts> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<Open, H, A>(registry)?;
    dock_call::<List, H, A>(registry)?;
    dock_call::<Read, H, A>(registry)?;
    dock_call::<Validate, H, A>(registry)?;
    dock_call::<Create, H, A>(registry)?;
    dock_call::<Edit, H, A>(registry)?;
    dock_call::<Pause, H, A>(registry)?;
    dock_call::<Resume, H, A>(registry)?;
    dock_call::<Rearm, H, A>(registry)?;
    dock_call::<Delete, H, A>(registry)?;
    dock_call::<DeleteMany, H, A>(registry)?;
    dock_call::<History, H, A>(registry)?;
    dock_call::<ClearHistory, H, A>(registry)?;
    dock_call::<ResolveTarget, H, A>(registry)
}

/// The call one alert definition change runs as, its spec in wire prices.
pub fn invoke(command: AlertCommand) -> Invoke {
    use schema::{EditInput, RevisionInput, SpecInput};
    let revised = |command, id: AlertId, expected_revision| {
        let input = RevisionInput {
            id: id.0,
            expected_revision,
        };
        Invoke::new(command, &input)
    };
    match command {
        AlertCommand::Create(spec) => {
            let spec = wire_spec(&spec, spec.fixed_prices());
            Invoke::new(schema::CREATE_COMMAND, &SpecInput { spec })
        }
        AlertCommand::Edit {
            spec,
            expected_revision,
        } => {
            let spec = wire_spec(&spec, spec.fixed_prices());
            let input = EditInput {
                spec,
                expected_revision,
            };
            Invoke::new(schema::EDIT_COMMAND, &input)
        }
        AlertCommand::Pause {
            id,
            expected_revision,
        } => revised(schema::PAUSE_COMMAND, id, expected_revision),
        AlertCommand::Resume {
            id,
            expected_revision,
        } => revised(schema::RESUME_COMMAND, id, expected_revision),
        AlertCommand::Rearm {
            id,
            expected_revision,
        } => revised(schema::REARM_COMMAND, id, expected_revision),
        AlertCommand::Delete {
            id,
            expected_revision,
        } => revised(schema::DELETE_COMMAND, id, expected_revision),
        AlertCommand::DeleteMany(named) => {
            let alerts = (named.into_iter())
                .map(|(id, expected_revision)| schema::RevisionInput {
                    id: id.0,
                    expected_revision,
                })
                .collect();
            let input = schema::RemoveManyInput { alerts };
            Invoke::new(schema::DELETE_MANY_COMMAND, &input)
        }
        AlertCommand::ClearHistory => schema::clear_history(),
    }
}

/// `alerts.open`: bring the manager up beside the chart.
pub struct Open;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Open {
    type Input = EmptyInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::OPEN_SPEC);
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        _: EmptyInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        host.lend().alert_open().map_err(domain)?;
        Ok(json!({"open":true}))
    }
}

fn domain(error: AlertError) -> ControlError {
    use quantick_control::error::codes;
    let code = match error {
        AlertError::UnknownId => codes::RESOURCE_GONE,
        AlertError::StaleRevision { .. } => codes::REVISION_CONFLICT,
        AlertError::Unavailable => codes::CAPABILITY_UNAVAILABLE,
        AlertError::UnsupportedVersion(_) => codes::VERSION_UNSUPPORTED,
        _ => codes::INVALID_REQUEST,
    };
    let mut result = ControlError::known(code, format!("{error:?}"), false);
    result.context.details = Some(match error {
        AlertError::Invalid { field, reason } => json!({"field":field,"reason":reason}),
        AlertError::StaleRevision { actual } => json!({"actual_revision":actual}),
        AlertError::Limit { resource, maximum } => json!({"resource":resource,"maximum":maximum}),
        _ => json!({"reason":format!("{error:?}")}),
    });
    result
}

/// One alert command through the runtime's flush path, stamped by the
/// access's clock and journaled as `alerts.changed` under the caller's actor
/// with the operation `operation` names. The trader's hand reaches it through
/// the same call an agent does, so each leaves the same record.
fn change<H: Lend<Alerts> + ?Sized, A: JournalAccess>(
    host: &mut H,
    cx: &mut CallCx<'_, A>,
    operation: &str,
    command: AlertCommand,
) -> Result<Value, ControlError> {
    let now_ms = cx.access.now_unix_ms();
    let mut owner = host.lend();
    let value = result(
        owner
            .alert_runtime()
            .command(command, now_ms)
            .map_err(domain)?,
    );
    Ok(record(cx.access, cx.actor, operation, value))
}

pub struct Create;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Create {
    type Input = schema::SpecInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::CREATE_COMMAND.id));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::SpecInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let command = AlertCommand::Create(read_spec(with_default_sound(input.spec))?);
        change(host, cx, schema::CREATE, command)
    }
}

pub struct Edit;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Edit {
    type Input = schema::EditInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::EDIT_COMMAND.id));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::EditInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let command = AlertCommand::Edit {
            expected_revision: input.expected_revision,
            spec: read_spec(input.spec)?,
        };
        change(host, cx, schema::EDIT, command)
    }
}

pub struct Pause;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Pause {
    type Input = schema::RevisionInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::PAUSE_COMMAND.id));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::RevisionInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let (id, expected_revision) = (AlertId(input.id), input.expected_revision);
        let command = AlertCommand::Pause {
            id,
            expected_revision,
        };
        change(host, cx, schema::PAUSE, command)
    }
}

pub struct Resume;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Resume {
    type Input = schema::RevisionInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::RESUME_COMMAND.id));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::RevisionInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let (id, expected_revision) = (AlertId(input.id), input.expected_revision);
        let command = AlertCommand::Resume {
            id,
            expected_revision,
        };
        change(host, cx, schema::RESUME, command)
    }
}

pub struct Rearm;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Rearm {
    type Input = schema::RevisionInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::REARM_COMMAND.id));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::RevisionInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let (id, expected_revision) = (AlertId(input.id), input.expected_revision);
        let command = AlertCommand::Rearm {
            id,
            expected_revision,
        };
        change(host, cx, schema::REARM, command)
    }
}

pub struct Delete;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Delete {
    type Input = schema::RevisionInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::removal_spec(
        schema::DELETE_COMMAND.id,
        schema::DELETE_DESCRIPTION,
    ));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::RevisionInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let (id, expected_revision) = (AlertId(input.id), input.expected_revision);
        let command = AlertCommand::Delete {
            id,
            expected_revision,
        };
        change(host, cx, schema::DELETE, command)
    }
}

pub struct DeleteMany;
impl<H: Lend<Alerts> + ?Sized> Call<H> for DeleteMany {
    type Input = schema::RemoveManyInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::removal_spec(
        schema::DELETE_MANY_COMMAND.id,
        schema::DELETE_MANY_DESCRIPTION,
    ));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::RemoveManyInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let named = (input.alerts.iter())
            .map(|alert| (AlertId(alert.id), alert.expected_revision))
            .collect();
        change(
            host,
            cx,
            schema::DELETE_MANY,
            AlertCommand::DeleteMany(named),
        )
    }
}

pub struct ClearHistory;
impl<H: Lend<Alerts> + ?Sized> Call<H> for ClearHistory {
    type Input = EmptyInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::removal_spec(
        schema::CLEAR_HISTORY_COMMAND.id,
        schema::CLEAR_HISTORY_DESCRIPTION,
    ));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        _: EmptyInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        change(host, cx, schema::CLEAR_HISTORY, AlertCommand::ClearHistory)
    }
}

fn result(value: CommandResult) -> Value {
    json!({"id":value.id.map(|id|id.0),"revision":value.revision})
}
fn view(value: AlertView) -> Value {
    let (status, reason) = match value.status {
        quantick_alerts::AlertStatus::Monitoring => ("monitoring", None),
        quantick_alerts::AlertStatus::Paused => ("paused", None),
        quantick_alerts::AlertStatus::Completed => ("completed", None),
        quantick_alerts::AlertStatus::Expired => ("expired", None),
        // The published reason list is closed: an ended drawing keeps its old one.
        quantick_alerts::AlertStatus::Suspended(quantick_alerts::Unavailable::DrawingEnded) => {
            ("suspended", Some("OutsideTimeDomain".to_owned()))
        }
        quantick_alerts::AlertStatus::Suspended(reason) => {
            ("suspended", Some(format!("{reason:?}")))
        }
    };
    json!({"spec":wire_spec(&value.spec, value.spec.fixed_prices()),"revision":value.revision,"status":status,"reason":reason,"summary":value.summary})
}
fn page(page: schema::PageInput) -> Result<schema::PageInput, ControlError> {
    if page.limit == 0 || page.limit > 32 {
        return Err(ControlError::invalid_request(
            "limit must be between 1 and 32",
        ));
    }
    Ok(page)
}

/// `alerts.list`: one page of definitions after a cursor.
pub struct List;
impl<H: Lend<Alerts> + ?Sized> Call<H> for List {
    type Input = schema::PageInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::read_spec(schema::LIST));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::PageInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let page = page(input)?;
        let views = bounded_page(
            host.lend()
                .alert_runtime()
                .views()
                .map_err(domain)?
                .into_iter()
                .filter(|view| view.spec.id.0 > page.after)
                .take(page.limit)
                .map(view),
        )?;
        let next_after = views.last().and_then(|view| view["spec"]["id"].as_u64());
        Ok(json!({"alerts":views,"next_after":next_after}))
    }
}

/// `alerts.read`: one definition.
pub struct Read;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Read {
    type Input = schema::ReadInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::read_spec(schema::READ));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::ReadInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        host.lend()
            .alert_runtime()
            .views()
            .map_err(domain)?
            .into_iter()
            .find(|view| view.spec.id.0 == input.id)
            .map(view)
            .ok_or_else(|| domain(AlertError::UnknownId))
    }
}

/// `alerts.validate`: whether a spec would be accepted, changing nothing.
pub struct Validate;
impl<H: Lend<Alerts> + ?Sized> Call<H> for Validate {
    type Input = schema::SpecInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::read_spec(schema::VALIDATE));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::SpecInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let spec = read_spec(input.spec)?;
        host.lend()
            .alert_runtime()
            .validate(&spec)
            .map_err(domain)?;
        Ok(json!({"valid":true}))
    }
}

/// `alerts.history`: one page of recorded events after a cursor.
pub struct History;
impl<H: Lend<Alerts> + ?Sized> Call<H> for History {
    type Input = schema::PageInput;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::read_spec(schema::HISTORY));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        input: schema::PageInput,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let page = page(input)?;
        let events = bounded_page(
            host.lend()
                .alert_runtime()
                .history(page.after, page.limit)
                .map_err(domain)?
                .into_iter()
                .map(|event| {
                    let mut value = json!(event);
                    value["spec"] = wire_spec(&event.spec, event.spec.fixed_prices());
                    value["price"] = json!(wire_price(event.price));
                    value
                }),
        )?;
        let next_after = events.last().and_then(|event| event["sequence"].as_u64());
        Ok(json!({"events":events,"next_after":next_after}))
    }
}

/// `alerts.target.resolve`: persist a drawing's durable identity and journal it.
pub struct ResolveTarget;
impl<H: Lend<Alerts> + ?Sized> Call<H> for ResolveTarget {
    type Input = schema::DrawingSelector;
    type Answer = Value;
    const SPEC: CallSpec = CallSpec::untraced(schema::change_spec(schema::TARGET_RESOLVE));
    const PUBLISH: fn(&mut CapabilityDescriptor) = schema::publish;
    fn run<A: JournalAccess>(
        selector: schema::DrawingSelector,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<Value, ControlError> {
        let target = host
            .lend()
            .alert_resolve_target(selector)
            .map_err(|error| {
                let mut result =
                    ControlError::invalid_request("drawing target could not be committed");
                result.context.details = Some(json!({"reason":error}));
                result
            })?;
        Ok(record(
            cx.access,
            cx.actor,
            schema::TARGET_RESOLVE,
            json!({"target":target}),
        ))
    }
}

/// `alerts.create` only: a notification naming no `sound` gets the default
/// alarm, cut; an explicit `null` stays silent. An edit keeps what it sends.
fn with_default_sound(mut spec: Value) -> Value {
    if let Some(notification) = spec.get_mut("notification").and_then(Value::as_object_mut)
        && !notification.contains_key("sound")
    {
        notification.insert("sound".to_owned(), json!(DEFAULT_ALARM_SOUND));
        notification
            .entry("sound_seconds")
            .or_insert_with(|| json!(DEFAULT_ALARM_PLAY_SECS));
    }
    spec
}

/// Decimal strings are the control wire contract; only the domain sees f64.
fn read_spec(mut value: Value) -> Result<AlertSpec, ControlError> {
    if let Some(conditions) = value["conditions"].as_array_mut() {
        for condition in conditions {
            if let Some(price) = condition["target"].get_mut("Value") {
                let decimal: quantick_control::wire::CanonicalDecimal = parse(price)?;
                let number: f64 = decimal.as_str().parse().map_err(|_| {
                    ControlError::invalid_request(
                        "target price is outside the supported finite range",
                    )
                })?;
                if !number.is_finite() {
                    return Err(ControlError::invalid_request("target price must be finite"));
                }
                if wire_price(number) != decimal.as_str() {
                    return Err(ControlError::invalid_request(
                        "target price must round-trip exactly through the supported price precision",
                    ));
                }
                *price = json!(number);
            }
        }
    }
    parse(&value)
}
#[cfg(test)]
#[path = "alerts_tests.rs"]
mod tests;

/// Reserve envelope space and stop before the next item exceeds the wire cap.
/// The last returned identity is the continuation cursor, so no item is lost.
fn bounded_page(values: impl IntoIterator<Item = Value>) -> Result<Vec<Value>, ControlError> {
    const BUDGET: usize = quantick_control::limits::CONTROL_MAX_RESPONSE_BYTES - 1024;
    let mut bytes = 0;
    let mut page = Vec::new();
    for value in values {
        let size = serde_json::to_vec(&value)
            .map_err(|error| ControlError::invalid_request(error.to_string()))?
            .len()
            + 1;
        if bytes + size > BUDGET {
            if page.is_empty() {
                return Err(ControlError::known(
                    quantick_control::error::codes::PAYLOAD_TOO_LARGE,
                    "one alert exceeds the response byte limit",
                    false,
                ));
            }
            break;
        }
        bytes += size;
        page.push(value);
    }
    Ok(page)
}

fn record(
    access: &mut impl JournalAccess,
    actor: &ActorContext,
    operation: &str,
    receipt: Value,
) -> Value {
    access.record_event(quantick_control_host::journal::NewEvent::by(
        schema::MODULE_ID,
        schema::CHANGED_EVENT,
        actor,
        json!({"operation":operation,"request_id":actor.request_id,"receipt":receipt}),
    ));
    receipt
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "alerts.list",
    title: "List local alerts and manage their definitions, monitoring and history",
    keys: &[(Source::MenuEntry, "Alerts\u{2026}")],
    mapping: Mapping::Capabilities(&[
        "alerts.open",
        "alerts.list",
        "alerts.read",
        "alerts.create",
        "alerts.edit",
        "alerts.delete",
        "alerts.delete_many",
        "alerts.pause",
        "alerts.resume",
        "alerts.rearm",
        "alerts.history",
    ]),
}];
