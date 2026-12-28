//! Alert control contracts. Definitions use the domain's serialized vocabulary.
use crate::command::{CommandId, Invoke};
use quantick_control::registry::{CapabilityDescriptor, IdempotencyPolicy};
use quantick_control_host::authority::{self, DURABLE, EmptyInput, Posture, Spec};
use quantick_engine::invariant::Invariant as _;
use serde_json::{Value, json};
pub const OPEN_CAPABILITY_ID: &str = "alerts.open";
pub const OPEN: &str = OPEN_CAPABILITY_ID;
pub const RAIL_CONTROL: &str = "dock.alerts";
pub const MODULE_ID: &str = "alerts";
pub const CHANGED_EVENT: &str = "alerts.changed";
pub const LIST_CAPABILITY_ID: &str = "alerts.list";
pub const LIST: &str = LIST_CAPABILITY_ID;
pub const READ_CAPABILITY_ID: &str = "alerts.read";
pub const READ: &str = READ_CAPABILITY_ID;
pub const VALIDATE_CAPABILITY_ID: &str = "alerts.validate";
pub const VALIDATE: &str = VALIDATE_CAPABILITY_ID;
pub const CREATE_CAPABILITY_ID: &str = "alerts.create";
pub const CREATE: &str = CREATE_CAPABILITY_ID;
pub const EDIT_CAPABILITY_ID: &str = "alerts.edit";
pub const EDIT: &str = EDIT_CAPABILITY_ID;
pub const PAUSE_CAPABILITY_ID: &str = "alerts.pause";
pub const PAUSE: &str = PAUSE_CAPABILITY_ID;
pub const RESUME_CAPABILITY_ID: &str = "alerts.resume";
pub const RESUME: &str = RESUME_CAPABILITY_ID;
pub const REARM_CAPABILITY_ID: &str = "alerts.rearm";
pub const REARM: &str = REARM_CAPABILITY_ID;
pub const DELETE_CAPABILITY_ID: &str = "alerts.delete";
pub const DELETE: &str = DELETE_CAPABILITY_ID;
pub const DELETE_MANY_CAPABILITY_ID: &str = "alerts.delete_many";
pub const DELETE_MANY: &str = DELETE_MANY_CAPABILITY_ID;
pub const HISTORY_CAPABILITY_ID: &str = "alerts.history";
pub const HISTORY: &str = HISTORY_CAPABILITY_ID;
pub const CLEAR_HISTORY_CAPABILITY_ID: &str = "alerts.clear_history";
pub const CLEAR_HISTORY: &str = CLEAR_HISTORY_CAPABILITY_ID;
pub const TARGET_RESOLVE_CAPABILITY_ID: &str = "alerts.target.resolve";
pub const TARGET_RESOLVE: &str = TARGET_RESOLVE_CAPABILITY_ID;
pub const OPERATIONS: &[&str] = &[
    OPEN,
    LIST,
    READ,
    VALIDATE,
    CREATE,
    EDIT,
    PAUSE,
    RESUME,
    REARM,
    DELETE,
    DELETE_MANY,
    HISTORY,
    CLEAR_HISTORY,
    TARGET_RESOLVE,
];

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(deny_unknown_fields)]
pub struct DrawingSelector {
    pub tab_id: u64,
    pub pane_id: u64,
    pub drawing_id: u64,
}
pub use quantick_stores::market_settings::TargetResolveError;

#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpecInput {
    pub spec: Value,
}
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditInput {
    pub spec: Value,
    pub expected_revision: u64,
}
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RevisionInput {
    pub id: u64,
    pub expected_revision: u64,
}
#[derive(serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveManyInput {
    pub alerts: Vec<RevisionInput>,
}
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadInput {
    pub id: u64,
}
#[derive(serde::Deserialize, schemars::JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct PageInput {
    #[serde(default)]
    pub after: u64,
    #[serde(default = "page_limit")]
    pub limit: usize,
}
fn page_limit() -> usize {
    32
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object", "additionalProperties":false, "properties":properties, "required":required})
}
pub fn input_schema(id: &str) -> Value {
    let integer = json!({"type":"integer", "minimum":0});
    match id {
        CREATE | VALIDATE => object(json!({"spec":spec_schema()}), &["spec"]),
        EDIT => object(
            json!({"spec":spec_schema(),"expected_revision":integer}),
            &["spec", "expected_revision"],
        ),
        PAUSE | RESUME | REARM | DELETE => object(
            json!({"id":integer,"expected_revision":integer}),
            &["id", "expected_revision"],
        ),
        DELETE_MANY => object(
            json!({"alerts":{"type":"array","minItems":1,"maxItems":256,"items":object(
                json!({"id":integer,"expected_revision":integer}),
                &["id", "expected_revision"],
            )}}),
            &["alerts"],
        ),
        READ => object(json!({"id":integer}), &["id"]),
        LIST | HISTORY => object(
            json!({"after":integer,"limit":{"type":"integer","minimum":1,"maximum":32}}),
            &[],
        ),
        TARGET_RESOLVE => quantick_control::schema::generated_schema::<DrawingSelector>(),
        _ => object(json!({}), &[]),
    }
}
fn variant(name: &str, value: Value) -> Value {
    object(json!({name:value}), &[name])
}
pub fn spec_schema() -> Value {
    let text = json!({"type":"string","maxLength":2048});
    let positive = json!({"type":"integer","minimum":1});
    let target = json!({"oneOf":[variant("Value",decimal_schema()),variant("Drawing",object(json!({"workspace":text,"origin":text,"pane":text,"drawing":positive,"incarnation":text}), &["workspace","origin","pane","drawing","incarnation"]))]});
    let source = json!({"oneOf":[variant("Live",object(json!({"feed":text}), &["feed"])),variant("Replay",object(json!({"recording":text}), &["recording"]))]});
    let condition = object(
        json!({"operator":{"enum":["Crossing","CrossingUp","CrossingDown","GreaterThan","LessThan","Entering","Exiting","Inside","Outside"]},"target":target}),
        &["operator", "target"],
    );
    let mut schema = object(
        json!({"version":{"const":1},"id":{"type":"integer","minimum":0},"name":text,
            "market":object(json!({"source":source,"symbol":text,"aggregation":text}), &["source","symbol","aggregation"]),
            "conditions":{"type":"array","minItems":1,"maxItems":8,"items":condition},
            "frequency":{"enum":["Once","PerBar","PerBarClose","PerMinute"]},
            "expiration":{"oneOf":[{"const":"Never"},variant("At",object(json!({"utc_ms":{"type":"integer"},"display_offset_minutes":{"type":"integer","minimum":-720,"maximum":840}}), &["utc_ms","display_offset_minutes"]))]},
            "message":text,"notification":object(json!({"popup":{"type":"boolean"},"toast":{"type":"boolean"},"sound":sound_schema(),"sound_seconds":{"type":["integer","null"],"minimum":1}}), &["popup","toast"])
        }),
        &[
            "version",
            "id",
            "name",
            "market",
            "conditions",
            "frequency",
            "expiration",
            "message",
            "notification",
        ],
    );
    schema["description"] = json!(
        "Version 1. All conditions evaluate together against actual price; no OR, indicators or orders. Decimal prices are canonical strings that round-trip through finite f64 precision; values needing rounding are refused. Expiration is an absolute UTC millisecond cutoff and display offset, so reconnect never extends it. Bar aggregation is the canonical chart token, e.g. tick:50 or time:60000. On alerts.create, an omitted notification.sound plays short-beep cut at 2 seconds; null is silent."
    );
    schema["x-operator-targets"] = json!({"Crossing":["Value","Line"],"CrossingUp":["Value","Line"],"CrossingDown":["Value","Line"],"GreaterThan":["Value","Line","Rectangle"],"LessThan":["Value","Line","Rectangle"],"Entering":["Channel","Rectangle"],"Exiting":["Channel","Rectangle"],"Inside":["Channel","Rectangle"],"Outside":["Channel","Rectangle"]});
    schema["x-frequency-semantics"] = json!({"Once":"Complete after the first qualifying event; rearm explicitly.","PerBar":"At most once per actual bar identity.","PerBarClose":"Only each distinct committed close.","PerMinute":"At most once per monotonic session minute."});
    schema
}

/// A change to the alert book: keyed, since a repeated create makes two.
const MUTATION: Posture = Posture {
    idempotency: IdempotencyPolicy::Required,
    cost: quantick_control::limits::CONTROL_IDEMPOTENCY_RECORD_MAX_BYTES,
    ..DURABLE
};

/// A removal from the alert book, behind its own grant. Like journal
/// deletion, `destructive: false` avoids the unsupported envelope
/// expected-revisions policy. It does not imply that removal is reversible.
const REMOVAL: Posture = Posture {
    effect: authority::ALERT_DELETE_EFFECT_ID,
    risk_flags: &[authority::ALERT_REMOVED_RISK_FLAG],
    reversible: false,
    ..MUTATION
};

pub const OPEN_SPEC: Spec = Spec {
    id: OPEN_COMMAND.id,
    module: MODULE_ID,
    title: "Open Alerts",
    description: "Open the local Alerts manager beside the chart.",
    permissions: authority::LAYOUT_PERMISSIONS,
    stale_input_safety: Some(
        "Opening an open manager leaves it open; inspect dock.alerts selected state.",
    ),
    posture: authority::TRANSIENT,
    pagination: None,
};

/// A bounded read of alert state: `alerts.list`, `.read`, `.validate`, `.history`.
#[must_use]
pub const fn read_spec(id: &'static str) -> Spec {
    Spec {
        id,
        module: MODULE_ID,
        title: id,
        description: "Read or validate bounded local alert state. No notification or mutation.",
        permissions: &[authority::OBSERVE_PERMISSION_ID],
        stale_input_safety: None,
        posture: authority::READ,
        pagination: None,
    }
}

pub const DELETE_DESCRIPTION: &str = "Permanently remove one alert definition. Recorded history remains. Requires cockpit.alert.delete; no command restores the definition.";
pub const DELETE_MANY_DESCRIPTION: &str = "Permanently remove the named alert definitions, all or none: an unknown id or a stale revision removes nothing. Recorded history remains. Requires cockpit.alert.delete; no command restores the definitions.";
pub const CLEAR_HISTORY_DESCRIPTION: &str = "Permanently clear all recorded alert history at execution time. Definitions remain. Requires cockpit.alert.delete; no command restores events.";

/// A removal behind its own grant: `alerts.delete`, `.delete_many` and `.clear_history`.
#[must_use]
pub const fn removal_spec(id: &'static str, description: &'static str) -> Spec {
    Spec {
        id,
        module: MODULE_ID,
        title: id,
        description,
        permissions: &[
            authority::COCKPIT_PERMISSION_ID,
            authority::COCKPIT_ALERT_DELETE_PERMISSION_ID,
        ],
        stale_input_safety: Some(
            "Required idempotency keys deduplicate only within the same connection and bounded retention window. After reconnect or unknown outcome, reconcile alerts.list/read/history and alerts.changed before retrying. Delete requires payload.expected_revision for the selected definition; this is distinct from unsupported envelope.expected_revisions. Clear history has no revision guard and removes all events present at execution, including events recorded after the last read.",
        ),
        posture: REMOVAL,
        pagination: None,
    }
}

/// A definition change or durable binding: every other alert call.
#[must_use]
pub const fn change_spec(id: &'static str) -> Spec {
    Spec {
        id,
        module: MODULE_ID,
        title: id,
        description: "Persist local alert definitions or a durable drawing binding. Never places orders or sends a notification during this command.",
        permissions: authority::COCKPIT_PERMISSIONS,
        stale_input_safety: Some(
            "Idempotency keys deduplicate within the same connection and bounded retention window only. After reconnect or unknown outcome, read back before retrying. Mutations require idempotency keys. Edits, deletion and lifecycle changes require the definition revision; target resolution persists the same identity before returning it.",
        ),
        posture: MUTATION,
        pagination: None,
    }
}

pub fn descriptor(id: &'static str) -> CapabilityDescriptor {
    let spec = match id {
        OPEN => OPEN_SPEC,
        LIST | READ | VALIDATE | HISTORY => read_spec(id),
        DELETE => removal_spec(id, DELETE_DESCRIPTION),
        DELETE_MANY => removal_spec(id, DELETE_MANY_DESCRIPTION),
        CLEAR_HISTORY => removal_spec(id, CLEAR_HISTORY_DESCRIPTION),
        _ => change_spec(id),
    };
    let mut descriptor = authority::spec_descriptor::<Value, Value>(&spec);
    publish(&mut descriptor);
    descriptor
}

/// Replace a docked call's generated schemas with the published ones, which
/// say more than the input types do: decimal prices, bounds and the spec.
pub fn publish(descriptor: &mut CapabilityDescriptor) {
    descriptor.input_schema = input_schema(descriptor.id.as_str());
    descriptor.output_schema = output_schema(descriptor.id.as_str());
}

pub const OPEN_COMMAND: CommandId<EmptyInput> = CommandId::new(OPEN);
pub const CREATE_COMMAND: CommandId<SpecInput> = CommandId::new(CREATE);
pub const EDIT_COMMAND: CommandId<EditInput> = CommandId::new(EDIT);
pub const PAUSE_COMMAND: CommandId<RevisionInput> = CommandId::new(PAUSE);
pub const RESUME_COMMAND: CommandId<RevisionInput> = CommandId::new(RESUME);
pub const REARM_COMMAND: CommandId<RevisionInput> = CommandId::new(REARM);
pub const DELETE_COMMAND: CommandId<RevisionInput> = CommandId::new(DELETE);
pub const DELETE_MANY_COMMAND: CommandId<RemoveManyInput> = CommandId::new(DELETE_MANY);
pub const CLEAR_HISTORY_COMMAND: CommandId<EmptyInput> = CommandId::new(CLEAR_HISTORY);

/// Open the manager, as the menu row and the dock's bell ask.
#[must_use]
pub fn open() -> Invoke {
    Invoke::new(OPEN_COMMAND, &EmptyInput {})
}

/// Clear every recorded event.
#[must_use]
pub fn clear_history() -> Invoke {
    Invoke::new(CLEAR_HISTORY_COMMAND, &EmptyInput {})
}

/// A spec as the wire carries it: its serialized form with each condition's
/// fixed price, given in order by the spec's owner, as a decimal string.
#[must_use]
pub fn wire_spec(spec: &impl serde::Serialize, prices: impl Iterator<Item = Option<f64>>) -> Value {
    let mut value = json!(spec);
    let wires = value["conditions"]
        .as_array_mut()
        .invariant("alert conditions serialize as an array");
    for (wire, price) in wires.iter_mut().zip(prices) {
        if let Some(price) = price {
            let slot = wire["target"]
                .get_mut("Value")
                .invariant("a fixed-price target serializes under Value");
            *slot = json!(wire_price(price));
        }
    }
    value
}

/// A price as the decimal string the wire carries; negative zero is `0`.
#[must_use]
pub fn wire_price(price: f64) -> String {
    if price == 0.0 {
        "0".to_owned()
    } else {
        price.to_string()
    }
}

#[must_use]
pub fn documents() -> Vec<(&'static str, Value)> {
    vec![
        ("observer-alert-spec-v1.schema.json", spec_schema()),
        (
            "observer-alert-target-resolve-input-v1.schema.json",
            input_schema(TARGET_RESOLVE),
        ),
    ]
}

fn decimal_schema() -> Value {
    quantick_control::schema::generated_schema::<quantick_control::wire::CanonicalDecimal>()
}
fn target_schema() -> Value {
    let text = json!({"type":"string","minLength":1,"maxLength":2048});
    object(
        json!({"workspace":text,"origin":text,"pane":text,"drawing":{"type":"integer","minimum":1},"incarnation":text}),
        &["workspace", "origin", "pane", "drawing", "incarnation"],
    )
}
fn view_schema() -> Value {
    object(
        json!({"spec":spec_schema(),"revision":{"type":"integer","minimum":1},
        "status":{"enum":["monitoring","paused","completed","expired","suspended"]},
        "reason":{"enum":[null,"SourceInactive","MissingDrawing","AmbiguousDrawing","LegacyIdentity","UnsupportedDrawing","OutsideTimeDomain","InvalidGeometry","Hydrating","ReplayPaused","Scaffold"]},
        "summary":{"type":"string","maxLength":65536}}),
        &["spec", "revision", "status", "reason", "summary"],
    )
}
fn event_schema() -> Value {
    let integer = json!({"type":"integer","minimum":0});
    object(
        json!({"sequence":integer,"definition_revision":integer,"spec":spec_schema(),
        "utc_ms":{"type":"integer","description":"Desktop receipt/evaluation time in UTC milliseconds, not replay market time."},"session_ms":integer,"bar_epoch":integer,"bar_sequence":integer,
        "price":decimal_schema(),"delivery":{"enum":["Pending","Delivered","Suppressed","Failed"]}}),
        &[
            "sequence",
            "definition_revision",
            "spec",
            "utc_ms",
            "session_ms",
            "bar_epoch",
            "bar_sequence",
            "price",
            "delivery",
        ],
    )
}
/// Every admitted result is bounded and describes the same wire vocabulary.
pub fn output_schema(id: &str) -> Value {
    match id {
        OPEN => object(json!({"open":{"const":true}}), &["open"]),
        READ => view_schema(),
        LIST => object(
            json!({"alerts":{"type":"array","maxItems":32,"items":view_schema()},"next_after":{"type":["integer","null"],"minimum":0}}),
            &["alerts", "next_after"],
        ),
        HISTORY => object(
            json!({"events":{"type":"array","maxItems":32,"items":event_schema()},"next_after":{"type":["integer","null"],"minimum":0}}),
            &["events", "next_after"],
        ),
        VALIDATE => object(json!({"valid":{"const":true}}), &["valid"]),
        TARGET_RESOLVE => object(json!({"target":target_schema()}), &["target"]),
        _ => object(
            json!({"id":{"type":["integer","null"],"minimum":0},"revision":{"type":"integer","minimum":0}}),
            &["id", "revision"],
        ),
    }
}

fn sound_schema() -> Value {
    json!({"enum":[null,"information","question","exclamation","critical","beep","american-phone","business-phone","cuckoo","english-phone","high-pitched-beep","low-beep","short-beep","aviary","brook","city","dock","dockside","ebb-tide","everglades","foghorn","hail","northwoods","oceanside","rain","rainforest","steam-train","summer-night","surfs-up","thunderstorm","white-noise","wind-chimes","yosemite-falls"]})
}

const fn readback(capability: &'static str) -> crate::readback::Readback {
    crate::readback::journal(
        capability,
        IdempotencyPolicy::Required,
        CHANGED_EVENT,
        "payload.receipt",
        "an event after the pre-call cursor names the operation and original request_id; receipt reports the committed alert id/revision or exact durable target. Read alerts.list/read/history for current state. A dropped-before cursor requires reconciliation before a new command.",
        &[
            "alert_socket_crud_retry_and_readback",
            "alert_socket_target_binding_and_reopen",
        ],
    )
}
pub const READBACKS: &[crate::readback::Readback] = &[
    crate::readback::snapshot(
        OPEN,
        IdempotencyPolicy::Optional,
        crate::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "dock.alerts is selected",
        &["alerts_right_rail_entry"],
    )
    .replays(1, crate::readback::Expect::Moves, "{}"),
    readback(CREATE),
    readback(EDIT),
    readback(PAUSE),
    readback(RESUME),
    readback(REARM),
    readback(DELETE),
    readback(DELETE_MANY),
    readback(CLEAR_HISTORY),
    readback(TARGET_RESOLVE),
];
