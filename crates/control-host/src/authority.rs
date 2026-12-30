//! The observer contract's authority, as data: the profiles, the
//! permissions and their ceilings, the modules, the effect policies and the
//! read capabilities every Quantick instance publishes.
//!
//! The application composes a contract from these tables and binds its own
//! handlers to the reads; nothing here knows what a handler does. Keeping the
//! authority as data is what lets a generator, a test or a second host build
//! the same contract the gateway serves without the window.

use quantick_control::id::static_id;
use std::collections::BTreeSet;

use quantick_control::{
    handshake::ProtocolLimits,
    id::{
        CapabilityId, ConfirmationClassId, CostClassId, EffectId, InstanceId, ModuleId,
        PermissionId, PreconditionId, ProfileId, RiskFlagId, SnapshotScopeId,
    },
    limits::{
        CONTROL_CHART_WINDOW_MAX_PAGE_ITEMS, CONTROL_EVIDENCE_MAX_CHUNKS_PER_PAGE,
        CONTROL_MAX_SNAPSHOT_SCOPES,
    },
    registry::{
        Availability, CapabilityDescriptor, DefaultGrant, EffectConstraints, EffectPersistence,
        EffectPolicy, ExpectedCost, IdempotencyPolicy, McpHintFloor, ModuleDescriptor,
        PermissionDescriptor, PreconditionDescriptor, ProfileDescriptor, RegistryError,
        RevisionPolicy,
    },
    schema::generated_schema,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::catalogue::SnapshotScopeDescriptor;
use crate::contract::ContractBuilder;

pub const OBSERVER_PROFILE_ID: &str = "observer";
/// The tier that reads what the observer may not.
///
/// The observer floor is the reading every assistant starts with: bars,
/// layout, health, the tape. The private reads — the paper account, the
/// trader's own words, redacted logs, an evidence bundle, a picture of the
/// window — are a different decision, and they used to be ticked at the same
/// ceiling as the framing of a chart. `analyst` is where they live now: still
/// read-only, still one tick each, but asked for by a client that says which
/// tier it wants, and named in the connected-clients panel as the authority
/// the connection actually holds.
///
/// It sits below every tier that writes, so an assistant that analyses deeply
/// is not thereby an assistant that can put something on the chart.
pub const ANALYST_PROFILE_ID: &str = "analyst";
/// The tier that may rearrange the trader's window.
///
/// Its own profile rather than a permission inside `annotator`, because the
/// annotate tier's consent text makes a promise it would otherwise break: it
/// tells the trader that nothing they grant there can change their layout.
/// A capability that arrives under a grant whose own words deny it is a trust
/// bug, and the trader has no way to find it.
pub const COCKPIT_PROFILE_ID: &str = "cockpit";
/// Rearranging the window: which charts are shown, where, and how wide.
pub const COCKPIT_PERMISSION_ID: &str = "cockpit";
/// The permission for the canvas layout specifically.
pub const COCKPIT_LAYOUT_PERMISSION_ID: &str = "cockpit.layout";
/// The effect every cockpit capability declares.
pub const COCKPIT_EFFECT_ID: &str = "cockpit";
/// Explicit consent to add, change or remove saved native indicators, and to
/// hide or remove script indicators.
pub const COCKPIT_INDICATORS_PERMISSION_ID: &str = "cockpit.indicators";
/// Native indicator changes and script hiding or removal, including layout
/// mirrors.
pub const INDICATORS_EFFECT_ID: &str = "cockpit.indicators";
/// Saved indicator settings may be overwritten or removed without undo.
pub const INDICATORS_CHANGED_RISK_FLAG: &str = "saved_indicators_changed";
/// Permission for the one cockpit act that can remove the trader's work.
///
/// Separate from `cockpit.layout` on purpose, and marked sensitive: a grant
/// that lets an assistant rearrange panes must not silently also let it close
/// an open position. The layout tier's own doc comment names that class of
/// trust bug; this is the same rule applied to the tier that destroys.
pub const COCKPIT_RECOVER_PERMISSION_ID: &str = "cockpit.recover";
/// The effect for recovering a feed by rebuilding what it fed.
pub const RECOVER_EFFECT_ID: &str = "cockpit.recover";
/// What a capability under [`RECOVER_EFFECT_ID`] declares it may cost: the
/// chart's timeline, and with it the paper position and every armed strategy.
pub const TIMELINE_REBUILT_RISK_FLAG: &str = "timeline_rebuilt";
/// Permission to move a saved trading session out of the trades journal.
///
/// The second cockpit act that removes the trader's work, so it gets what
/// [`COCKPIT_RECOVER_PERMISSION_ID`] got and for the same reason: its own
/// scope, marked sensitive and off until ticked, under an effect of its own.
/// Neither `cockpit` — "never removes" — nor `cockpit.recover` — whose words
/// are a rebuilt chart — is consent the trader gave to losing a session.
pub const COCKPIT_JOURNAL_DELETE_PERMISSION_ID: &str = "cockpit.journal.delete";
/// Permission for the calls that replace or remove the saved desk. Separate from
/// `cockpit.layout` and sensitive: rearranging charts on screen must not silently
/// also let a connection overwrite what the trader comes back to.
pub const COCKPIT_DESK_PERMISSION_ID: &str = "cockpit.desk";
/// Permission for the calls that write, change or delete the words the trader
/// keeps through a built-in plugin: neither `cockpit` nor `cockpit.desk` says so.
pub const COCKPIT_PLUGIN_TEXTS_PERMISSION_ID: &str = "cockpit.plugin_texts";
/// The effect for deleting a journal session.
pub const JOURNAL_DELETE_EFFECT_ID: &str = "cockpit.journal.delete";
/// What a capability under [`JOURNAL_DELETE_EFFECT_ID`] declares it may
/// cost: a session the ledger, the report and every listing stop reading.
pub const SESSION_REMOVED_RISK_FLAG: &str = "journal_session_removed";
/// Separate consent to permanently remove alert definitions or alert history.
pub const COCKPIT_ALERT_DELETE_PERMISSION_ID: &str = "cockpit.alert.delete";
/// Irreversible alert removal, distinct from reversible cockpit changes.
pub const ALERT_DELETE_EFFECT_ID: &str = "cockpit.alert.delete";
/// Alert definitions or recorded alert events are permanently removed.
pub const ALERT_REMOVED_RISK_FLAG: &str = "alert_removed";
/// The ceiling the `trade.*` family sits under.
///
/// It exists because the registry requires every permission to name one, and
/// because naming it is better than the alternatives: a trade cannot borrow
/// the annotate tier (whose own description promises it never affects a
/// position), and a permission with no ceiling at all is not representable.
///
/// **Nothing hands this profile out.** The access panel does not offer it,
/// `default_grant` is `Denied`, and the handshake can only reach a profile
/// the trader has granted — so today the only caller that gets past the
/// gateway to a `trade.*` capability is the in-process operator: a hotkey,
/// a harness hook, a deterministic test. Deciding that some connection may
/// trade is a decision about a real account, and it is not this change's to
/// make. The carve-out is here so that decision has somewhere to land.
pub const TRADER_PROFILE_ID: &str = "trader";
pub const DESCRIBE_CAPABILITY_ID: &str = "control.describe";
pub const SNAPSHOT_CAPABILITY_ID: &str = "snapshot.read";
pub const CHART_WINDOW_CAPABILITY_ID: &str = "chart.window.read";
pub const DIAGNOSTICS_CAPABILITY_ID: &str = "health.diagnostics.read";
pub const SCENE_CAPABILITY_ID: &str = "scene.read";

pub const OBSERVE_PERMISSION_ID: &str = "observe";
pub const OBSERVE_EFFECT_ID: &str = "observe";
pub const NO_CONFIRMATION_ID: &str = "none";
/// The cost class every bounded application-thread capability declares.
pub const UI_BOUNDED_COST_ID: &str = "ui_bounded";
/// The version every capability this contract publishes today carries.
pub const CAPABILITY_VERSION: u32 = 1;

/// The annotate tier: reversible objects and bounded interruptions.
pub const ANNOTATOR_PROFILE_ID: &str = "annotator";
pub const ANNOTATE_PERMISSION_ID: &str = "annotate";
pub const ANNOTATE_ATTENTION_PERMISSION_ID: &str = "annotate.attention";
pub const ANNOTATE_EFFECT_ID: &str = "annotate";
pub const ATTENTION_MODULE_ID: &str = "attention";
pub use quantick_control::annotation::{ANNOTATE_CHART_PERMISSION_ID, ANNOTATE_MODULE_ID};

/// The trade tier: a real account one day, simulated fills today.
pub const TRADE_MODULE_ID: &str = "trade";
pub const TRADE_EFFECT_ID: &str = "trade";
pub const TRADE_PERMISSION_ID: &str = "trade";

pub const STRATEGY_PROVIDER_EFFECT_ID: &str = "strategy.provider";
pub const STRATEGY_PROVIDER_RISK: &str = "external_chart_context";
pub const STRATEGY_DESCRIBE_PERMISSION_ID: &str = "annotate.strategy_describe";
/// Strategies armed on a chart: JavaScript scripts that ring alarm-only.
pub const STRATEGY_MODULE_ID: &str = "strategy";

/// Notifications: a popup, a toast, a sound.
pub const NOTIFY_MODULE_ID: &str = "notify";
/// Permission to raise a popup or a toast the trader has to read.
pub const NOTIFY_PERMISSION_ID: &str = "annotate.notification";
/// Permission to make a sound, which reaches the trader anywhere.
pub const NOTIFY_SOUND_PERMISSION_ID: &str = "annotate.sound";
pub const NOTIFY_EFFECT_ID: &str = "notify";
/// Every notification declares that it interrupts.
pub const USER_INTERRUPT_RISK_FLAG: &str = "user_interrupt";

/// Indicator scripts: code an operator puts on the chart.
pub const SCRIPT_MODULE_ID: &str = "indicator";
/// JavaScript authoring: the contract, a check, a save and an arm.
pub const SCRIPT_TOOLS_MODULE_ID: &str = "script";
pub const SCRIPT_PERMISSION_ID: &str = "annotate.script";

/// The canvas: which charts are on screen, where and how wide.
pub const LAYOUT_MODULE_ID: &str = "layout";
/// The workspace canvas: its layout catalogue, per-chart menu, add button and
/// floating charts.
pub const CANVAS_MODULE_ID: &str = "canvas";
/// Order flow: the book, the tape and the layers drawn over them. Every
/// bubble and tape call docks here and reads back on the bubbles scope.
pub const ORDERFLOW_MODULE_ID: &str = "orderflow";
pub const ORDERFLOW_BUBBLES_SCOPE_ID: &str = "orderflow.bubbles";

/// The Home tab: what the central canvas shows instead of a market.
pub const HOME_MODULE_ID: &str = "home";
pub const SETTINGS_MODULE_ID: &str = "settings";
pub const DESK_MODULE_ID: &str = "desk";
/// The windows a menu row opens, by the id of the windows table.
pub const WINDOW_MODULE_ID: &str = "window";
/// The panels dock.
pub const DOCK_MODULE_ID: &str = "dock";
/// The drawing toolbox.
pub const TOOLRAIL_MODULE_ID: &str = "toolrail";
/// The replay browser and leaving a replay.
pub const REPLAY_MODULE_ID: &str = "replay";
/// Calls on one open tab.
pub const TAB_MODULE_ID: &str = "tab";
/// Opening a market, and the palette that finds one.
pub const MARKET_MODULE_ID: &str = "market";
/// The venues' lists of markets.
pub const CATALOG_MODULE_ID: &str = "catalog";
/// The built-in plugins, and what a lock says and asks on a chart.
pub const PLUGIN_MODULE_ID: &str = "plugin";
/// The widget panes' floating windows: Depth, Big Trades and the rest.
pub const WIDGET_MODULE_ID: &str = "widget";

/// Evidence bundles: one hashed, redacted capture of a running session.
pub const EVIDENCE_MODULE_ID: &str = "evidence";
pub const EVIDENCE_PERMISSION_ID: &str = "observe.evidence";
pub const EVIDENCE_CAPTURE_CAPABILITY_ID: &str = "evidence.capture";
pub const EVIDENCE_READ_CAPABILITY_ID: &str = "evidence.read";

pub use crate::events::{EVENTS_MODULE_ID, EVENTS_PERMISSION_ID};

/// The profiles a grant can hand out, lowest ceiling first. `trader` is
/// registered and never handed out: nothing constructs it as a ceiling.
pub const GRANTABLE_PROFILE_IDS: [&str; 4] = [
    OBSERVER_PROFILE_ID,
    ANALYST_PROFILE_ID,
    ANNOTATOR_PROFILE_ID,
    COCKPIT_PROFILE_ID,
];

pub const SAFE_DEFAULT_SCOPE_IDS: &[&str] = &[
    "observe.system",
    "observe.workspace",
    "observe.market",
    "observe.chart",
    "observe.indicators",
    "observe.drawings",
    "observe.orderflow",
    "observe.replay",
    "observe.health",
    "observe.attention",
    "observe.events",
];

pub const OBSERVER_SCOPE_IDS: &[(&str, &str, bool)] = &[
    (
        "observe.system",
        "Application build and runtime identity",
        false,
    ),
    (
        "observe.workspace",
        "Open tabs, layout, focus, and appearance configuration",
        false,
    ),
    (
        "observe.market",
        "Feed, symbol, and visible market data",
        false,
    ),
    ("observe.chart", "Chart framing, viewport, and bars", false),
    (
        "observe.indicators",
        "Indicator state and diagnostics",
        false,
    ),
    ("observe.drawings", "Drawing state and references", false),
    (
        "observe.orderflow",
        "Order-flow and local depth state",
        false,
    ),
    ("observe.replay", "Replay state", false),
    (
        "observe.paper",
        "Paper positions, orders, and performance",
        true,
    ),
    (
        "observe.health",
        "Bounded structured health diagnostics",
        false,
    ),
    (
        "observe.attention",
        "Semantic cursor and current selection",
        false,
    ),
    ("observe.events", "Bounded semantic event stream", false),
    (
        "observe.evidence",
        "Correlated in-memory evidence bundles",
        true,
    ),
    (
        "observe.user_text",
        "User-authored labels, notes, and scripts",
        true,
    ),
    (
        "observe.diagnostic_logs",
        "Redacted diagnostic log records",
        true,
    ),
    (
        "observe.screenshot",
        "Explicit raster evidence capture",
        true,
    ),
];

/// Whether a permission is one of the private reads — the analyst tier.
///
/// Answered from the published scope table rather than from a prefix, because
/// the tier *is* "the reads marked sensitive": every one of them starts with
/// `observe.` exactly like the ordinary reads do, and a scope added tomorrow
/// joins the tier the moment the table marks it, with no second list to
/// remember. It lives here, beside the table, so the window and a headless
/// host answer the question the same way.
#[must_use]
pub fn is_private_read(permission: &PermissionId) -> bool {
    OBSERVER_SCOPE_IDS
        .iter()
        .any(|(id, _, sensitive)| *sensitive && *id == permission.as_str())
}

/// Whether a permission belongs to the trade tier — see the access
/// panel's read-scope filter for why it is excluded from every section.
#[must_use]
pub fn is_trade_permission(permission: &PermissionId) -> bool {
    permission.as_str() == TRADE_PERMISSION_ID || permission.as_str().starts_with("trade.")
}

/// Whether a permission belongs to the annotate tier — the `annotate` floor
/// itself or one of its scopes.
#[must_use]
pub fn is_annotate_permission(permission: &PermissionId) -> bool {
    permission.as_str() == ANNOTATE_PERMISSION_ID || is_annotate_scope(permission)
}

/// Any permission of the cockpit tier — the floor or one of its scopes.
#[must_use]
pub fn is_cockpit_permission(permission: &PermissionId) -> bool {
    permission.as_str() == COCKPIT_PERMISSION_ID || is_cockpit_scope(permission)
}

/// A scope *of* the cockpit tier, as opposed to the floor they stand on.
#[must_use]
pub fn is_cockpit_scope(permission: &PermissionId) -> bool {
    permission.as_str().starts_with(concat!("cockpit", "."))
}

/// A scope *of* the annotate tier — the ones that actually open a capability,
/// as opposed to the `annotate` floor they all stand on.
#[must_use]
pub fn is_annotate_scope(permission: &PermissionId) -> bool {
    permission.as_str().starts_with(concat!("annotate", "."))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyInput {}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SnapshotReadInput {
    /// Live native market window, pinned once when this read reaches the UI thread.
    /// Omission selects the focused live window at that admission point.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_id: Option<quantick_control::wire::WireU64>,

    #[schemars(length(min = 1, max = CONTROL_MAX_SNAPSHOT_SCOPES))]
    pub scopes: Vec<SnapshotScopeId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DescribeResult {
    pub instance_id: InstanceId,
    pub application_version: String,
    pub application_commit: String,
    pub protocol_version: u32,
    pub effective_profile: ProfileId,
    pub effective_scopes: BTreeSet<PermissionId>,
    pub effective_limits: ProtocolLimits,
    pub modules: Vec<ModuleDescriptor>,
    pub profiles: Vec<ProfileDescriptor>,
    pub permissions: Vec<PermissionDescriptor>,
    pub capabilities: Vec<CapabilityDescriptor>,
    pub snapshot_scopes: Vec<SnapshotScopeDescriptor>,
}

/// The permissions, sorted by identifier, each with the profile that ceilings it.
#[must_use]
pub fn permissions() -> Vec<PermissionDescriptor> {
    let observer = profile(OBSERVER_PROFILE_ID);
    let analyst = profile(ANALYST_PROFILE_ID);
    let annotator = profile(ANNOTATOR_PROFILE_ID);
    let cockpit = profile(COCKPIT_PROFILE_ID);
    let trader = profile(TRADER_PROFILE_ID);
    let mut permissions = vec![
        PermissionDescriptor {
            id: permission(OBSERVE_PERMISSION_ID),
            label: "Observe".to_owned(),
            description: "Invoke read-only observer capabilities.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Granted,
            profile_ceilings: BTreeSet::from([observer.clone()]),
        },
        // The annotate tier's floor. Every scope below it is off by
        // default and reaches a client only when the trader ticks it in
        // the access panel, which is also what raises the connection's
        // ceiling to the `annotator` profile (contract §7.1).
        PermissionDescriptor {
            id: permission(ANNOTATE_PERMISSION_ID),
            label: "Annotate".to_owned(),
            description: "Add reversible state or bounded notifications; never remove existing work or affect a position.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        // The trade tier, ceilinged at the `trader` profile — which
        // nothing hands out. A permission with no ceiling at all is not
        // representable (`register_permission` refuses it), so the gate
        // is not the ceiling: it is that `configured_profile` never
        // returns `trader` and the access panel never offers the scope.
        // Say that here rather than something tidier, because the next
        // person hardening this tier will read this comment and go
        // looking for the gate it names. `annotate` promises it never
        // affects a position, so a trade cannot borrow it, and deciding
        // which profile *may* trade is a decision about a real account
        // rather than a detail of the change that carved this out.
        PermissionDescriptor {
            id: permission(TRADE_PERMISSION_ID),
            label: "Trade".to_owned(),
            description: "Place, bracket and cancel orders on the charted symbol. Fills are simulated today; the permission exists so that the day they are not, nothing has to be re-decided in a hurry.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Denied,
            profile_ceilings: BTreeSet::from([trader.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_PERMISSION_ID),
            label: "Rearrange the window".to_owned(),
            description: "Change which charts are on screen, where they sit, how wide they are, and their appearance configuration. Never places or removes an object, and never touches a position.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_LAYOUT_PERMISSION_ID),
            label: "Change the chart layout".to_owned(),
            description: "Apply a layout preset, move a chart within the stack, resize a column, collapse it to its rail or expand it again, move focus between charts, and apply appearance configuration.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_INDICATORS_PERMISSION_ID),
            label: "Change saved indicators".to_owned(),
            description: "Add, configure, hide or remove native indicators, and hide or remove script indicators, including indicators you created and their saved settings. Changes also affect panes that mirror this layout. Removed indicators and overwritten settings have no undo through this interface. Does not place orders or change positions.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_RECOVER_PERMISSION_ID),
            label: "Rebuild a stalled chart".to_owned(),
            description: "Throw a stalled feed's timeline away and rebuild it, which erases the recorded L2, closes any open paper position (journaled, with its reason) and disarms every strategy.".to_owned(),
            // Marked, and off until ticked: this is the one cockpit act
            // that ends something the trader started. Reconnecting — which
            // keeps the timeline, the position and the strategies — needs
            // none of this and stays under plain `cockpit`.
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_JOURNAL_DELETE_PERMISSION_ID),
            label: "Delete trading sessions".to_owned(),
            description: "Move a saved trading session out of the trades journal into `.deleted` under the trades folder: the ledger, the report and every listing stop reading it, and only moving the file back by hand restores it. The session being traded is always refused.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_ALERT_DELETE_PERMISSION_ID),
            label: "Delete alerts and alert history".to_owned(),
            description: "Permanently delete local alert definitions or clear recorded alert history. No command restores removed definitions or events. Deleting a definition preserves its recorded history; clearing history preserves definitions.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_DESK_PERMISSION_ID),
            label: "Change your saved desk".to_owned(),
            description: "Overwrite or forget the desk quantick opens on, bring up the file \
                          dialogs that export or replace it, and overwrite, rename or delete a \
                          saved workspace. What is overwritten or forgotten this way does not \
                          come back."
                .to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(COCKPIT_PLUGIN_TEXTS_PERMISSION_ID),
            label: "Change a plugin's texts".to_owned(),
            description: "Write, change or delete the texts a built-in plugin keeps for you. A text changed or deleted is only in the answer of the call that did it.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
        },
        PermissionDescriptor {
            id: permission(ANNOTATE_ATTENTION_PERMISSION_ID),
            label: "Create marks".to_owned(),
            description: "Append marks carrying the resolved cursor target to the event journal.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        PermissionDescriptor {
            id: permission(ANNOTATE_CHART_PERMISSION_ID),
            label: "Answer on the chart".to_owned(),
            description: "Place labels, arrows and zones, attributed and removable in one action.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        PermissionDescriptor {
            id: permission(NOTIFY_PERMISSION_ID),
            label: "Interrupt with a message".to_owned(),
            description: "Raise a popup or a toast the trader has to read and dismiss.".to_owned(),
            sensitive: false,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        PermissionDescriptor {
            id: permission(NOTIFY_SOUND_PERMISSION_ID),
            label: "Make a sound".to_owned(),
            description: "Play the platform's alert sound, which reaches the trader even when they are not looking at the window.".to_owned(),
            // Off by default and marked: a sound cannot be taken back and
            // arrives whether or not anyone is at the screen.
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        PermissionDescriptor {
            id: permission(STRATEGY_DESCRIBE_PERMISSION_ID),
            label: "Describe a strategy".into(),
            description: "Read a strategy conversation, send its chart context to the configured provider, and save an alarm-only strategy.".into(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
        PermissionDescriptor {
            id: permission(SCRIPT_PERMISSION_ID),
            label: "Attach an indicator script".to_owned(),
            description: "Load a JavaScript indicator and attach it to a pane, with a detach that restores the pane exactly. A lock script it has count holds back new orders on the simulator and on demo and real accounts.".to_owned(),
            sensitive: true,
            default_grant: DefaultGrant::Prompt,
            profile_ceilings: BTreeSet::from([annotator.clone()]),
        },
    ];
    permissions.extend(
        OBSERVER_SCOPE_IDS
            .iter()
            .map(|(id, description, sensitive)| PermissionDescriptor {
                id: permission(id),
                label: id.replace('.', " "),
                description: (*description).to_owned(),
                sensitive: *sensitive,
                default_grant: if *sensitive {
                    DefaultGrant::Prompt
                } else {
                    DefaultGrant::Granted
                },
                // The sensitive reads are the analyst tier: the paper
                // account, the trader's own words, redacted logs, evidence
                // bundles and screenshots. Ceilinged there rather than at
                // the floor, so "let this tool read my charts" and "let this
                // tool read my account" are two different grants, asked for
                // by two different profiles. The ordinary reads stay at the
                // floor; the analyst inherits them.
                profile_ceilings: BTreeSet::from([if *sensitive {
                    analyst.clone()
                } else {
                    observer.clone()
                }]),
            }),
    );
    permissions.sort_by(|left, right| left.id.cmp(&right.id));
    permissions
}

/// The profile chain, in registration order.
#[must_use]
pub fn profiles() -> Vec<ProfileDescriptor> {
    let observer = profile(OBSERVER_PROFILE_ID);
    let analyst = profile(ANALYST_PROFILE_ID);
    let annotator = profile(ANNOTATOR_PROFILE_ID);
    let cockpit = profile(COCKPIT_PROFILE_ID);
    let trader = profile(TRADER_PROFILE_ID);
    let profiles = vec![
        ProfileDescriptor {
            id: observer.clone(),
            label: "Observer".to_owned(),
            inherits: BTreeSet::new(),
            permissions: BTreeSet::new(),
        },
        ProfileDescriptor {
            id: analyst.clone(),
            label: "Analyst".to_owned(),
            // Directly above the floor: everything an observer reads, plus
            // the private reads ceilinged here. Nothing it holds writes.
            inherits: BTreeSet::from([observer.clone()]),
            permissions: BTreeSet::new(),
        },
        ProfileDescriptor {
            id: annotator.clone(),
            label: "Annotator".to_owned(),
            // Above the analyst rather than beside it, for the reason the
            // cockpit sits above the annotator: the handshake names a
            // connection's authority by comparing two ceilings, and two
            // tiers that merely overlap are refused outright. A trader who
            // ticks a private read and an annotate scope gets the annotator
            // ceiling, which contains both — inheriting is not granting, so
            // this hands nobody a scope they did not tick.
            inherits: BTreeSet::from([analyst.clone()]),
            permissions: BTreeSet::new(),
        },
        ProfileDescriptor {
            id: trader.clone(),
            label: "Trader".to_owned(),
            // Above the cockpit, so the chain stays a chain and any two
            // profiles remain comparable — the property the handshake
            // depends on. Inheriting is not granting: what a connection
            // may call is its ceiling intersected with what the trader
            // ticked, and nothing ticks this one.
            inherits: BTreeSet::from([cockpit.clone()]),
            permissions: BTreeSet::new(),
        },
        ProfileDescriptor {
            id: cockpit.clone(),
            label: "Cockpit".to_owned(),
            // Inherits the annotator, and through it the observer's reads
            // — rearranging a window you cannot see is not a coherent
            // grant. A *ceiling* is not a grant: what a connection may
            // actually call is the ceiling intersected with the scopes the
            // trader ticked, so nesting cockpit above annotator hands
            // nobody a capability they did not tick. What it does buy is
            // the property the handshake depends on: the profiles are a
            // chain, so any two of them are comparable.
            //
            // Left as a sibling of the annotator, the two ceilings
            // overlapped without nesting, and `handshake::authorize`
            // refuses an incomparable pair outright. A trader who ticked
            // both tiers got the cockpit ceiling on the panel, which drops
            // every `annotate.*` scope on the way out — and a client asking
            // for `--profile annotator` against that grant could not
            // connect at all.
            inherits: BTreeSet::from([annotator.clone()]),
            permissions: BTreeSet::new(),
        },
    ];
    profiles
}

/// The modules every instance publishes; the snapshot modules a projection
/// registry adds are the host's to register beside these.
#[must_use]
pub fn modules() -> Vec<ModuleDescriptor> {
    vec![
        ModuleDescriptor {
            id: module("alerts"),
            title: "Alerts".to_owned(),
            description: "Persistent local price alerts and immutable firing history.".to_owned(),
        },
        ModuleDescriptor {
            id: module("control"),
            title: "Control".to_owned(),
            description: "Running-instance contract and authority metadata.".to_owned(),
        },
        ModuleDescriptor {
            id: module("snapshot"),
            title: "Snapshot".to_owned(),
            description: "Coherent multi-module semantic captures.".to_owned(),
        },
        ModuleDescriptor {
            id: module(TRADE_MODULE_ID),
            title: "Trade".to_owned(),
            description:
                "Placing, bracketing and cancelling orders on the charted symbol. Fills are simulated."
                    .to_owned(),
        },
        ModuleDescriptor {
            id: module(STRATEGY_MODULE_ID),
            title: "Strategy".to_owned(),
            description: "Strategies armed on charts: JavaScript scripts that ring an alarm or, once the trade tier sets it, place paper orders, and the strategy desk that lists, pauses and resumes them beside the drawn ones."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(EVENTS_MODULE_ID),
            title: "Events".to_owned(),
            description: "The bounded semantic event journal and its cursor.".to_owned(),
        },
        ModuleDescriptor {
            id: module(EVIDENCE_MODULE_ID),
            title: "Evidence".to_owned(),
            description:
                "Coherent in-memory investigation bundles, read back as a paginated resource."
                    .to_owned(),
        },
        ModuleDescriptor {
            id: module(ANNOTATE_MODULE_ID),
            title: "Annotate".to_owned(),
            description: "Objects an operator places on the chart, attributed and removable."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(LAYOUT_MODULE_ID),
            title: "Layout".to_owned(),
            description: "The canvas: which charts are on screen, where they sit, and how wide."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(CANVAS_MODULE_ID),
            title: "Canvas".to_owned(),
            description: "The workspace canvas: layouts, minimized, maximized, floating and popped-out charts."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(PLUGIN_MODULE_ID),
            title: "Plugin".to_owned(),
            description: "The plugins built into this build, and what a lock script says and \
                          asks on the strip at the top of a chart."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(WIDGET_MODULE_ID),
            title: "Widget".to_owned(),
            description: "The widget panes, each in its floating window over the chart.".to_owned(),
        },
        ModuleDescriptor {
            id: module(HOME_MODULE_ID),
            title: "Home".to_owned(),
            description: "The Home tab, shown over the canvas while every market keeps running."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(SETTINGS_MODULE_ID),
            title: "Settings".to_owned(),
            description: "The Settings window and which section it shows.".to_owned(),
        },
        ModuleDescriptor {
            id: module(DESK_MODULE_ID),
            title: "Desk".to_owned(),
            description: "The open tabs, panels and window kept as what quantick opens on."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(WINDOW_MODULE_ID),
            title: "Window".to_owned(),
            description: "The windows a menu row opens, each by its id.".to_owned(),
        },
        ModuleDescriptor {
            id: module(DOCK_MODULE_ID),
            title: "Dock".to_owned(),
            description: "The panels dock: shown or hidden, and which panel is open.".to_owned(),
        },
        ModuleDescriptor {
            id: module(TOOLRAIL_MODULE_ID),
            title: "Toolbox".to_owned(),
            description: "The drawing toolbox: shown or hidden, and the edge it sits on."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(REPLAY_MODULE_ID),
            title: "Replay".to_owned(),
            description: "The replay browser, its format help, and leaving a replay.".to_owned(),
        },
        ModuleDescriptor {
            id: module(TAB_MODULE_ID),
            title: "Tab".to_owned(),
            description: "What one open tab uses: the workspace it reads its market with."
                .to_owned(),
        },
        ModuleDescriptor {
            id: module(MARKET_MODULE_ID),
            title: "Market".to_owned(),
            description: "Opening a market in a tab, and the palette that finds one.".to_owned(),
        },
        ModuleDescriptor {
            id: module(CATALOG_MODULE_ID),
            title: "Catalog".to_owned(),
            description: "The markets each venue lists, and the ones the trader added.".to_owned(),
        },
        ModuleDescriptor {
            id: module(NOTIFY_MODULE_ID),
            title: "Notify".to_owned(),
            description: "Interruptions: a popup, a toast, a sound.".to_owned(),
        },
        ModuleDescriptor {
            id: module(SCRIPT_MODULE_ID),
            title: "Indicators".to_owned(),
            description: "Indicator slots, and the scripts attached to them.".to_owned(),
        },
        ModuleDescriptor {
            id: module(SCRIPT_TOOLS_MODULE_ID),
            title: "Scripts".to_owned(),
            description: "Writing JavaScript indicators, alarms and strategies: the contract and templates, a check over the chart's bars, a save to the library, and arming.".to_owned(),
        },
        ModuleDescriptor {
            id: module(ATTENTION_MODULE_ID),
            title: "Attention".to_owned(),
            description: "Human marks: what the user pointed at, as a durable referent.".to_owned(),
        },
    ]
}

/// The effect policies, in registration order.
#[must_use]
pub fn effects() -> Vec<EffectPolicy> {
    let observer = profile(OBSERVER_PROFILE_ID);
    let analyst = profile(ANALYST_PROFILE_ID);
    let annotator = profile(ANNOTATOR_PROFILE_ID);
    let cockpit = profile(COCKPIT_PROFILE_ID);
    let trader = profile(TRADER_PROFILE_ID);
    vec![
        EffectPolicy {
            id: effect(ANNOTATE_EFFECT_ID),
            permission_floor: permission(ANNOTATE_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([annotator.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                destructive: false,
                idempotent: false,
                open_world: false,
            },
            required_risk_flags: BTreeSet::new(),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: false,
                durable_requires_reversible: true,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(STRATEGY_PROVIDER_EFFECT_ID),
            permission_floor: permission(STRATEGY_DESCRIBE_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([annotator.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                destructive: false,
                idempotent: false,
                open_world: true,
            },
            required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(
                STRATEGY_PROVIDER_RISK,
            ))]),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: false,
                durable_requires_reversible: true,
                irreversible_transient_risk: Some(static_id(RiskFlagId::new(
                    STRATEGY_PROVIDER_RISK,
                ))),
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(COCKPIT_EFFECT_ID),
            permission_floor: permission(COCKPIT_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                destructive: false,
                // Applying the same layout twice leaves the same layout, which
                // is what lets a client retry a dropped call without wondering
                // what it did the first time.
                idempotent: true,
                open_world: false,
            },
            required_risk_flags: BTreeSet::new(),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                // Nothing here removes the trader's work. A layout that hides
                // a pane keeps its drawings and its indicators, which is why
                // rearranging is not destructive even when it takes a chart
                // off the screen.
                allows_destructive: false,
                durable_requires_reversible: true,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(INDICATORS_EFFECT_ID),
            permission_floor: permission(COCKPIT_INDICATORS_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                // Like recovery, loss is declared through consent and risk:
                // destructive requires a revision guard this host cannot supply.
                destructive: false,
                idempotent: false,
                open_world: false,
            },
            required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(
                INDICATORS_CHANGED_RISK_FLAG,
            ))]),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: true,
                durable_requires_reversible: false,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(RECOVER_EFFECT_ID),
            permission_floor: permission(COCKPIT_RECOVER_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                // Follows the capabilities under it, which cannot claim
                // `destructive` while this host refuses the expected-revision
                // check the registry couples to it — see the note on the
                // descriptor in `super::recovery`. The irreversibility is
                // declared through the required risk flag below and through
                // each capability's `reversible: false`.
                destructive: false,
                // Rebuilding twice rebuilds twice. Each call really does throw
                // a timeline away, so a client must not be told a retry is
                // free.
                idempotent: false,
                open_world: false,
            },
            // Every capability here says, in its own descriptor, that it can
            // cost the trader their timeline.
            required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(
                TIMELINE_REBUILT_RISK_FLAG,
            ))]),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                // The one effect in this contract that may. It exists because
                // the honest alternative was worse: a capability that destroys
                // while declaring it does not, so that it could sit under the
                // `cockpit` effect whose own words are "nothing here removes
                // the trader's work".
                allows_destructive: true,
                // A rebuilt chart is durable and cannot be put back. Saying so
                // here is what lets the descriptor say `reversible: false`
                // instead of claiming a reversal it cannot perform.
                durable_requires_reversible: false,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        // Deleting a journal session: `cockpit.recover`'s shape, for the
        // same reasons, with its own consent text and risk flag.
        EffectPolicy {
            id: effect(JOURNAL_DELETE_EFFECT_ID),
            permission_floor: permission(COCKPIT_JOURNAL_DELETE_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                // As under `cockpit.recover`: the registry couples
                // `destructive` to an expected-revision check this host
                // refuses. The loss is declared by the required risk flag,
                // the sensitive permission and `reversible: false`.
                destructive: false,
                // A repeated delete finds the session gone and removes
                // nothing more, so a dropped call may be retried.
                idempotent: true,
                open_world: false,
            },
            required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(
                SESSION_REMOVED_RISK_FLAG,
            ))]),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: true,
                // The file moves aside rather than vanishing, but nothing in
                // the contract moves it back.
                durable_requires_reversible: false,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(ALERT_DELETE_EFFECT_ID),
            permission_floor: permission(COCKPIT_ALERT_DELETE_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([cockpit.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                // Journal-delete policy: destructive couples to envelope revisions
                // this host refuses. Loss is explicit in sensitive consent, risk,
                // and reversible:false. Alert payload revisions are separate.
                destructive: false,
                idempotent: true,
                open_world: false,
            },
            required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(
                ALERT_REMOVED_RISK_FLAG,
            ))]),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: true,
                durable_requires_reversible: false,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
        EffectPolicy {
            id: effect(TRADE_EFFECT_ID),
            permission_floor: permission(TRADE_PERMISSION_ID),
            profile_ceilings: BTreeSet::from([trader.clone()]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            // Cancelling is risk-reducing and crosses no extra gate: taking
            // an order off the book is the direction a trader must never be
            // slowed down in — the same reason flatten is instant.
            risk_reducing_confirmation_class: Some(confirmation(NO_CONFIRMATION_ID)),
            mcp_hint_floor: McpHintFloor {
                read_only: false,
                destructive: false,
                // Placing the same order twice places two orders; there is
                // no key that could make a retry safe.
                idempotent: false,
                open_world: false,
            },
            required_risk_flags: BTreeSet::new(),
            constraints: EffectConstraints {
                required_read_only: Some(false),
                allows_destructive: false,
                durable_requires_reversible: true,
                irreversible_transient_risk: None,
                allows_risk_reducing: true,
            },
        },
        notify_effect_policy(&annotator),
        EffectPolicy {
            id: effect(OBSERVE_EFFECT_ID),
            permission_floor: permission(OBSERVE_PERMISSION_ID),
            // Both read-only tiers: a read whose scopes are all ordinary is
            // reachable from the floor, and one that names a private scope
            // only from the analyst. The registry checks that *some* listed
            // ceiling grants every permission a capability declares, so
            // leaving the analyst out would fail `evidence.capture` at
            // startup rather than at the gate.
            profile_ceilings: BTreeSet::from([observer, analyst]),
            confirmation_class: confirmation(NO_CONFIRMATION_ID),
            risk_reducing_confirmation_class: None,
            mcp_hint_floor: McpHintFloor {
                read_only: true,
                destructive: false,
                idempotent: false,
                open_world: false,
            },
            required_risk_flags: BTreeSet::new(),
            constraints: EffectConstraints {
                required_read_only: Some(true),
                allows_destructive: false,
                durable_requires_reversible: false,
                irreversible_transient_risk: None,
                allows_risk_reducing: false,
            },
        },
    ]
}

/// The authority composed: profiles, permissions, the fixed modules and the
/// effects, ready for a host to add its snapshot modules and build.
///
/// # Errors
///
/// A table that contradicts itself — a permission with no ceiling, a
/// duplicate identifier — is refused by the registry, never published.
pub fn builder() -> Result<ContractBuilder, RegistryError> {
    let mut registry = ContractBuilder::new(profiles(), permissions())?;
    for descriptor in modules() {
        registry.register_module(descriptor)?;
    }
    for policy in effects() {
        registry.register_effect(policy)?;
    }
    Ok(registry)
}

/// What a fresh connection is granted before the trader ticks anything:
/// `observe` and the scopes that carry no user text.
#[must_use]
pub fn default_grant() -> BTreeSet<PermissionId> {
    std::iter::once(permission(OBSERVE_PERMISSION_ID))
        .chain(SAFE_DEFAULT_SCOPE_IDS.iter().map(|id| permission(id)))
        .collect()
}

/// What a capability does to the trader's world and what a retry may do:
/// every descriptor field its [`Spec`] does not name. The distinct
/// combinations are the named consts below and each family's own.
#[derive(Clone, Copy, Debug)]
pub struct Posture {
    pub effect: &'static str,
    pub risk_flags: &'static [&'static str],
    pub read_only: bool,
    pub idempotency: IdempotencyPolicy,
    pub revision: RevisionPolicy,
    pub dry_run: bool,
    pub persistence: EffectPersistence,
    pub reversible: bool,
    pub destructive: bool,
    pub risk_reducing: bool,
    pub confirmation: &'static str,
    /// Each precondition's ID and the words that state it.
    pub preconditions: &'static [(&'static str, &'static str)],
    /// The most bytes one answer carries; every capability here is
    /// UI-bounded.
    pub cost: usize,
}

/// A read that changes nothing.
pub const READ: Posture = Posture {
    effect: OBSERVE_EFFECT_ID,
    risk_flags: &[],
    read_only: true,
    idempotency: IdempotencyPolicy::Forbidden,
    revision: RevisionPolicy::Forbidden,
    dry_run: false,
    persistence: EffectPersistence::None,
    reversible: false,
    destructive: false,
    risk_reducing: false,
    confirmation: NO_CONFIRMATION_ID,
    preconditions: &[],
    cost: quantick_control::limits::CONTROL_MAX_RESPONSE_BYTES,
};

/// A cockpit change that is saved and can be put back.
///
/// Applying the same state twice leaves the same state, so a client may
/// retry a dropped call without wondering what the first one did. The
/// gateway makes that exact: a repeat under the same key replays the first
/// answer rather than acting again, for as long as the connection that made
/// it lasts. A client that reconnects arrives as a new principal and its keys
/// start over -- `gateway/idempotency.rs` says why.
pub const DURABLE: Posture = Posture {
    effect: COCKPIT_EFFECT_ID,
    risk_flags: &[],
    read_only: false,
    idempotency: IdempotencyPolicy::Optional,
    revision: RevisionPolicy::OptionalForAdditive,
    dry_run: false,
    persistence: EffectPersistence::Durable,
    reversible: true,
    destructive: false,
    risk_reducing: false,
    confirmation: NO_CONFIRMATION_ID,
    preconditions: &[],
    cost: quantick_control::limits::CONTROL_MAX_RESPONSE_BYTES,
};

/// [`DURABLE`], with nothing it changes saved.
pub const TRANSIENT: Posture = Posture {
    persistence: EffectPersistence::Transient,
    ..DURABLE
};

/// The cockpit grant alone.
pub const COCKPIT_PERMISSIONS: &[&str] = &[COCKPIT_PERMISSION_ID];

/// The cockpit and its layout grant: what rearranging the canvas asks.
pub const LAYOUT_PERMISSIONS: &[&str] = &[COCKPIT_PERMISSION_ID, COCKPIT_LAYOUT_PERMISSION_ID];

/// The cockpit and the desk's own consent: what changes what the trader
/// comes back to.
pub const DESK_PERMISSIONS: &[&str] = &[COCKPIT_PERMISSION_ID, COCKPIT_DESK_PERMISSION_ID];

/// One capability's identity, reach and posture: everything about it except
/// the input and output shapes, which [`spec_descriptor`] takes as types.
#[derive(Clone, Copy, Debug)]
pub struct Spec {
    pub id: &'static str,
    pub module: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub permissions: &'static [&'static str],
    pub stale_input_safety: Option<&'static str>,
    pub posture: Posture,
    /// The pagination mode and that mode's own page ceiling. The ceiling
    /// travels with the mode because it is per capability, not per protocol:
    /// a chart page is bounded by the bars an owned DTO may copy, an evidence
    /// page by the chunks that fit one response.
    pub pagination: Option<(quantick_control::cursor::PaginationConsistency, usize)>,
}

/// `describe`.
pub const DESCRIBE: Spec = Spec {
    id: DESCRIBE_CAPABILITY_ID,
    module: "control",
    title: "Describe observer access",
    description: "Reports this instance, protocol, modules, scopes, profiles, permissions, and registered read capabilities.",
    permissions: &[OBSERVE_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `snapshot`.
pub const SNAPSHOT: Spec = Spec {
    id: SNAPSHOT_CAPABILITY_ID,
    module: "snapshot",
    title: "Read semantic snapshot",
    description: "Captures the requested registered scopes coherently on the application thread. Optional window_id pins a live market window; omission pins the focused window at UI admission, before any frame wait.",
    permissions: &[OBSERVE_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `chart.window`.
pub const CHART_WINDOW: Spec = Spec {
    id: CHART_WINDOW_CAPABILITY_ID,
    module: "chart",
    title: "Read chart window",
    description: "Reads a bounded append-only page of chart bars with an optional continuation cursor.",
    permissions: &[OBSERVE_PERMISSION_ID, "observe.market", "observe.chart"],
    stale_input_safety: None,
    posture: READ,
    pagination: Some((
        quantick_control::cursor::PaginationConsistency::AppendOnly,
        CONTROL_CHART_WINDOW_MAX_PAGE_ITEMS,
    )),
};

/// `diagnostics`.
pub const DIAGNOSTICS: Spec = Spec {
    id: DIAGNOSTICS_CAPABILITY_ID,
    module: "health",
    title: "Read diagnostics",
    description: "Captures bounded structured application, indicator, and order-flow health.",
    permissions: &[
        OBSERVE_PERMISSION_ID,
        "observe.health",
        "observe.indicators",
        "observe.orderflow",
    ],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `scene`.
pub const SCENE: Spec = Spec {
    id: SCENE_CAPABILITY_ID,
    module: "scene",
    title: "Read semantic scene",
    description: "Names controls on the requested window_id with frame-stable IDs, selection, geometry and coded availability. Omission pins the focused live window at UI admission; a closed pinned target is refused.",
    permissions: &[
        OBSERVE_PERMISSION_ID,
        "observe.attention",
        "observe.workspace",
        "observe.market",
    ],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `events.read`.
pub const EVENTS_READ: Spec = Spec {
    id: crate::events::READ_CAPABILITY_ID,
    module: EVENTS_MODULE_ID,
    title: "Read events",
    description: "Reads a bounded page of the semantic event journal after a cursor or from an explicit start, and says when older events were dropped.",
    permissions: &[OBSERVE_PERMISSION_ID, EVENTS_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `events.wait`.
pub const EVENTS_WAIT: Spec = Spec {
    id: crate::events::WAIT_CAPABILITY_ID,
    module: EVENTS_MODULE_ID,
    title: "Wait for change",
    description: "Parks off the application thread until the journal moves past the cursor or the timeout elapses, then reads the bounded page that completes the call.",
    permissions: &[OBSERVE_PERMISSION_ID, EVENTS_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `evidence.capture`.
pub const EVIDENCE_CAPTURE: Spec = Spec {
    id: EVIDENCE_CAPTURE_CAPABILITY_ID,
    module: EVIDENCE_MODULE_ID,
    title: "Capture evidence",
    description: "Freezes named scopes, recent events and redacted configuration into one hashed in-memory bundle. Optional window_id pins a live target at UI admission; screenshot pixels and painted scene retain that target identity even if focus changes.",
    permissions: &[OBSERVE_PERMISSION_ID, EVIDENCE_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// `evidence.read`.
pub const EVIDENCE_READ: Spec = Spec {
    id: EVIDENCE_READ_CAPABILITY_ID,
    module: EVIDENCE_MODULE_ID,
    title: "Read evidence bundle",
    description: "Reads a retained bundle in chunks of its canonical text, rechecking the grant the bundle aggregated on every page.",
    permissions: &[OBSERVE_PERMISSION_ID, EVIDENCE_PERMISSION_ID],
    stale_input_safety: None,
    posture: READ,
    pagination: Some((
        quantick_control::cursor::PaginationConsistency::RetainedResource,
        CONTROL_EVIDENCE_MAX_CHUNKS_PER_PAGE,
    )),
};

/// The descriptor `spec` publishes, with `I` and `O` as its schemas.
#[must_use]
pub fn spec_descriptor<I, O>(spec: &Spec) -> CapabilityDescriptor
where
    I: JsonSchema,
    O: JsonSchema,
{
    let posture = &spec.posture;
    CapabilityDescriptor {
        id: static_id(CapabilityId::new(spec.id)),
        version: CAPABILITY_VERSION,
        title: spec.title.to_owned(),
        description: spec.description.to_owned(),
        module: module(spec.module),
        input_schema: generated_schema::<I>(),
        output_schema: generated_schema::<O>(),
        examples: Vec::new(),
        effect: effect(posture.effect),
        risk_flags: posture
            .risk_flags
            .iter()
            .map(|id| static_id(RiskFlagId::new(*id)))
            .collect(),
        read_only: posture.read_only,
        idempotency: posture.idempotency,
        revision_policy: posture.revision,
        stale_input_safety: spec.stale_input_safety.map(str::to_owned),
        dry_run_supported: posture.dry_run,
        persistence: posture.persistence,
        reversible: posture.reversible,
        destructive: posture.destructive,
        risk_reducing: posture.risk_reducing,
        required_permissions: spec.permissions.iter().map(|id| permission(id)).collect(),
        preconditions: posture
            .preconditions
            .iter()
            .map(|(id, description)| PreconditionDescriptor {
                id: static_id(PreconditionId::new(*id)),
                description: (*description).to_owned(),
            })
            .collect(),
        confirmation_class: confirmation(posture.confirmation),
        availability: Availability::available(),
        expected_cost: ExpectedCost {
            class: static_id(CostClassId::new(UI_BOUNDED_COST_ID)),
            max_items: spec.pagination.map(|(_, max_items)| max_items),
            max_response_bytes: Some(posture.cost),
        },
        pagination: spec.pagination.map(|(mode, _)| mode),
    }
}

/// The effect policy notifications answer to. Registered beside `annotate`
/// and `observe`; nothing else uses it.
#[must_use]
pub fn notify_effect_policy(annotator: &quantick_control::id::ProfileId) -> EffectPolicy {
    EffectPolicy {
        id: static_id(EffectId::new(NOTIFY_EFFECT_ID)),
        permission_floor: static_id(PermissionId::new(ANNOTATE_PERMISSION_ID)),
        profile_ceilings: BTreeSet::from([annotator.clone()]),
        confirmation_class: static_id(ConfirmationClassId::new(NO_CONFIRMATION_ID)),
        risk_reducing_confirmation_class: None,
        mcp_hint_floor: McpHintFloor {
            read_only: false,
            destructive: false,
            idempotent: false,
            open_world: false,
        },
        // Every capability under this policy must say that it interrupts.
        required_risk_flags: BTreeSet::from([static_id(RiskFlagId::new(USER_INTERRUPT_RISK_FLAG))]),
        constraints: EffectConstraints {
            required_read_only: Some(false),
            allows_destructive: false,
            durable_requires_reversible: true,
            // A notification is transient and cannot be taken back, so the
            // contract demands the flag that says so.
            irreversible_transient_risk: Some(static_id(RiskFlagId::new(USER_INTERRUPT_RISK_FLAG))),
            allows_risk_reducing: false,
        },
    }
}

/// Dock the notification actions.
#[must_use]
pub fn module(id: &str) -> ModuleId {
    static_id(ModuleId::new(id))
}

#[must_use]
pub fn permission(id: &str) -> PermissionId {
    static_id(PermissionId::new(id))
}

#[must_use]
pub fn profile(id: &str) -> ProfileId {
    static_id(ProfileId::new(id))
}

#[must_use]
pub fn effect(id: &str) -> EffectId {
    static_id(EffectId::new(id))
}

#[must_use]
pub fn confirmation(id: &str) -> ConfirmationClassId {
    static_id(ConfirmationClassId::new(id))
}
