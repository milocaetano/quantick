//! Admitted alert operations over one persistent owner; no delivery on mutation.
use crate::call::parse;
use crate::ids::Invariant as _;
use crate::lend::lent_host;
use quantick_alerts::{AlertCommand, AlertError, AlertSpec, AlertView, CommandResult};
use quantick_control::{envelope::ActorContext, error::ControlError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::alerts as schema;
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

lent_host! {
    /// The door to the window's [`AlertDefinitionsPort`].
    pub trait AlertsHost {
        fn alerts(&mut self) -> Box<dyn AlertDefinitionsPort + '_>;
    }
    impl From;
}

/// A test window lends itself by reference.
impl<T: AlertDefinitionsPort + ?Sized> AlertDefinitionsPort for &mut T {
    fn alert_open(&mut self) -> Result<(), AlertError> {
        (**self).alert_open()
    }
    fn alert_resolve_target(
        &mut self,
        selector: schema::DrawingSelector,
    ) -> Result<quantick_alerts::DurableDrawingRef, schema::TargetResolveError> {
        (**self).alert_resolve_target(selector)
    }
    fn alert_runtime(&mut self) -> &mut quantick_stores::alerts::AlertRuntime {
        (**self).alert_runtime()
    }
}

pub fn register<H: AlertsHost + ?Sized, A: crate::JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), quantick_control::registry::RegistryError> {
    macro_rules! action {
        ($id:ident, $handler:ident) => {
            registry.register_outside_replay(schema::descriptor(schema::$id), $handler::<H, A>)?;
        };
    }
    action!(OPEN, open);
    action!(LIST, list);
    action!(READ, read);
    action!(VALIDATE, validate);
    action!(CREATE, create);
    action!(EDIT, edit);
    action!(PAUSE, pause);
    action!(RESUME, resume);
    action!(REARM, rearm);
    action!(DELETE, delete);
    action!(HISTORY, history);
    action!(CLEAR_HISTORY, clear_history);
    action!(TARGET_RESOLVE, resolve);
    Ok(())
}
fn open<H: AlertsHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    if input != &json!({}) {
        return Err(ControlError::invalid_request("expected an empty object"));
    }
    host.alerts().alert_open().map_err(domain)?;
    Ok(json!({"open":true}))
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
    let mut result = ControlError::new(
        quantick_control::id::ErrorCode::new(code).invariant("static code"),
        format!("{error:?}"),
        false,
    );
    result.context.details = Some(match error {
        AlertError::Invalid { field, reason } => json!({"field":field,"reason":reason}),
        AlertError::StaleRevision { actual } => json!({"actual_revision":actual}),
        AlertError::Limit { resource, maximum } => json!({"resource":resource,"maximum":maximum}),
        _ => json!({"reason":format!("{error:?}")}),
    });
    result
}
/// One alert call through the runtime's flush path, journaled as
/// `alerts.changed` under the actor `journal` names, with the operation its
/// capability names; with no journal it runs and records nothing. Every
/// admitted mutation, the trader's hand included, goes through here, so each
/// leaves the same record.
pub fn hand_call<A: crate::JournalAccess>(
    runtime: &mut quantick_stores::alerts::AlertRuntime,
    journal: crate::workspace_book::Journal<'_, A>,
    now_ms: i64,
    capability: &str,
    input: &Value,
) -> Result<Value, ControlError> {
    let command = command_of(capability, input)?;
    let value = result(runtime.command(command, now_ms).map_err(domain)?);
    if let Some((access, actor)) = journal {
        record(access, actor, capability, value.clone());
    }
    Ok(value)
}
/// The capability and wire input that give `command`: what the editor's
/// hand sends, so it takes the door an agent's call takes.
pub fn call(command: &AlertCommand) -> (&'static str, Value) {
    let revision = |id: &quantick_alerts::AlertId, expected_revision| json!({"id":id.0,"expected_revision":expected_revision});
    match command {
        AlertCommand::Create(spec) => (schema::CREATE, json!({"spec":wire_spec(spec)})),
        AlertCommand::Edit {
            spec,
            expected_revision,
        } => (
            schema::EDIT,
            json!({"spec":wire_spec(spec),"expected_revision":expected_revision}),
        ),
        AlertCommand::Pause {
            id,
            expected_revision,
        } => (schema::PAUSE, revision(id, expected_revision)),
        AlertCommand::Resume {
            id,
            expected_revision,
        } => (schema::RESUME, revision(id, expected_revision)),
        AlertCommand::Rearm {
            id,
            expected_revision,
        } => (schema::REARM, revision(id, expected_revision)),
        AlertCommand::Delete {
            id,
            expected_revision,
        } => (schema::DELETE, revision(id, expected_revision)),
        AlertCommand::ClearHistory => (schema::CLEAR_HISTORY, json!({})),
    }
}
/// The command a mutating alert call's input names; any other capability is refused.
fn command_of(capability: &str, input: &Value) -> Result<AlertCommand, ControlError> {
    let revision = || -> Result<_, ControlError> {
        let input: schema::RevisionInput = parse(input)?;
        Ok((quantick_alerts::AlertId(input.id), input.expected_revision))
    };
    Ok(match capability {
        schema::CREATE => AlertCommand::Create(read_spec(parse::<schema::SpecInput>(input)?.spec)?),
        schema::EDIT => {
            let input: schema::EditInput = parse(input)?;
            let expected_revision = input.expected_revision;
            let spec = read_spec(input.spec)?;
            AlertCommand::Edit {
                spec,
                expected_revision,
            }
        }
        schema::PAUSE => {
            let (id, expected_revision) = revision()?;
            AlertCommand::Pause {
                id,
                expected_revision,
            }
        }
        schema::RESUME => {
            let (id, expected_revision) = revision()?;
            AlertCommand::Resume {
                id,
                expected_revision,
            }
        }
        schema::REARM => {
            let (id, expected_revision) = revision()?;
            AlertCommand::Rearm {
                id,
                expected_revision,
            }
        }
        schema::DELETE => {
            let (id, expected_revision) = revision()?;
            AlertCommand::Delete {
                id,
                expected_revision,
            }
        }
        schema::CLEAR_HISTORY => {
            let _: quantick_control_host::authority::EmptyInput = parse(input)?;
            AlertCommand::ClearHistory
        }
        _ => return Err(ControlError::invalid_request("not an alert command")),
    })
}
/// An admitted mutation, stamped by the access's clock and journaled under its actor.
macro_rules! mutation {
    ($function:ident, $id:ident) => {
        fn $function<H: AlertsHost + ?Sized, A: crate::JournalAccess>(
            host: &mut H,
            access: &mut A,
            actor: &ActorContext,
            input: &Value,
        ) -> Result<Value, ControlError> {
            let now_ms = access.now_unix_ms();
            let mut owner = host.alerts();
            let journal = Some((access, actor));
            hand_call(owner.alert_runtime(), journal, now_ms, schema::$id, input)
        }
    };
}
mutation!(create, CREATE);
mutation!(edit, EDIT);
mutation!(pause, PAUSE);
mutation!(resume, RESUME);
mutation!(rearm, REARM);
mutation!(delete, DELETE);
mutation!(clear_history, CLEAR_HISTORY);
fn result(value: CommandResult) -> Value {
    json!({"id":value.id.map(|id|id.0),"revision":value.revision})
}
fn view(value: AlertView) -> Value {
    let (status, reason) = match value.status {
        quantick_alerts::AlertStatus::Monitoring => ("monitoring", None),
        quantick_alerts::AlertStatus::Paused => ("paused", None),
        quantick_alerts::AlertStatus::Completed => ("completed", None),
        quantick_alerts::AlertStatus::Expired => ("expired", None),
        quantick_alerts::AlertStatus::Suspended(reason) => {
            ("suspended", Some(format!("{reason:?}")))
        }
    };
    json!({"spec":wire_spec(&value.spec),"revision":value.revision,"status":status,"reason":reason,"summary":value.summary})
}
fn page(input: &Value) -> Result<schema::PageInput, ControlError> {
    let page: schema::PageInput = parse(input)?;
    if page.limit == 0 || page.limit > 32 {
        return Err(ControlError::invalid_request(
            "limit must be between 1 and 32",
        ));
    }
    Ok(page)
}
fn list<H: AlertsHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let page = page(input)?;
    let views = bounded_page(
        host.alerts()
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
fn read<H: AlertsHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: schema::ReadInput = parse(input)?;
    host.alerts()
        .alert_runtime()
        .views()
        .map_err(domain)?
        .into_iter()
        .find(|view| view.spec.id.0 == input.id)
        .map(view)
        .ok_or_else(|| domain(AlertError::UnknownId))
}
fn validate<H: AlertsHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: schema::SpecInput = parse(input)?;
    host.alerts()
        .alert_runtime()
        .validate(&read_spec(input.spec)?)
        .map_err(domain)?;
    Ok(json!({"valid":true}))
}
fn history<H: AlertsHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let page = page(input)?;
    let events = bounded_page(
        host.alerts()
            .alert_runtime()
            .history(page.after, page.limit)
            .map_err(domain)?
            .into_iter()
            .map(|event| {
                let mut value = json!(event);
                value["spec"] = wire_spec(&event.spec);
                value["price"] = json!(wire_price(event.price));
                value
            }),
    )?;
    let next_after = events.last().and_then(|event| event["sequence"].as_u64());
    Ok(json!({"events":events,"next_after":next_after}))
}
fn resolve<H: AlertsHost + ?Sized, A: crate::JournalAccess>(
    host: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let target = host
        .alerts()
        .alert_resolve_target(parse(input)?)
        .map_err(|error| {
            let mut result = ControlError::invalid_request("drawing target could not be committed");
            result.context.details = Some(json!({"reason":error}));
            result
        })?;
    Ok(record(
        access,
        actor,
        schema::TARGET_RESOLVE,
        json!({"target":target}),
    ))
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
fn wire_spec(spec: &AlertSpec) -> Value {
    let mut value = json!(spec);
    let wires = value["conditions"]
        .as_array_mut()
        .invariant("alert conditions serialize as an array");
    for (condition, wire) in spec.conditions.iter().zip(wires) {
        if let quantick_alerts::TargetRef::Value(price) = condition.target {
            wire["target"]["Value"] = json!(wire_price(price));
        }
    }
    value
}

#[cfg(test)]
#[path = "alerts_tests.rs"]
mod tests;

fn wire_price(price: f64) -> String {
    if price == 0.0 {
        "0".to_owned()
    } else {
        price.to_string()
    }
}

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
                return Err(quantick_control_host::admission::known_error(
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
    access: &mut impl crate::JournalAccess,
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
    reach: "window menu, Alerts\u{2026}",
    keys: &[(Source::MenuEntry, "Alerts\u{2026}")],
    mapping: Mapping::Capabilities(&[
        "alerts.open",
        "alerts.list",
        "alerts.read",
        "alerts.create",
        "alerts.edit",
        "alerts.delete",
        "alerts.pause",
        "alerts.resume",
        "alerts.rearm",
        "alerts.history",
    ]),
}];
