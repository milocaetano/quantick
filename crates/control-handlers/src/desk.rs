//! `settings.*` and the `desk.*` calls, through a headless host port.
//!
//! Every act is the one the window's own menu or Settings row makes. A call
//! that wrote nothing says so and journals nothing: a caller reading
//! `written: false` must not find an event claiming otherwise.
//!
//! A desk is the open market tabs in order, plus panels, rail, timezone and
//! window. Export and import take
//! no path: the trader's own file dialog is what names it, so the observer
//! threat model's refusal of an arbitrary path still holds.
//!
//! Rate class: a human or an agent acting on the window. Never per trade.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::deal_recorder::DealRecordingPort;
use crate::lend::{Family, Lend};
use crate::settings::{
    APPEARANCE_OPEN_CAPABILITY_ID, SETTINGS_OPEN_CAPABILITY_ID, SETTINGS_SET_CAPABILITY_ID,
    SettingsOpenInput, SettingsOpenResult, SettingsOwner, SettingsResult, SettingsSetInput,
    offered_zone,
};
use quantick_control::{
    envelope::{ActorContext, ActorKind},
    error::{ControlError, codes},
    registry::{EffectPersistence, IdempotencyPolicy, RegistryError},
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    DESK_MODULE_ID, DESK_PERMISSIONS, LAYOUT_PERMISSIONS, Posture, SETTINGS_MODULE_ID, Spec,
    TRANSIENT,
};
use quantick_control_host::journal::NewEvent;
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::readback::{EVERY_OPTIONAL_TEST, Expect, Readback, journal, snapshot};
use quantick_control_wire::settings_sections::{DeskAct, SettingsAct, SettingsSection};
use quantick_control_wire::workspace::DESK_SAVE_CAPABILITY_ID;
use quantick_operability::{ExclusionClass, Mapping, Source, UiBehaviour};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The refusal of a host without a desk.
pub fn unavailable() -> ControlError {
    ControlError::invalid_request("the desk is unavailable")
}

/// The window's Settings rows, its tabs' deal recorders and its desk acts.
pub trait DeskOwner: SettingsOwner + DealRecordingPort {
    /// Carry out one desk act. The answer is the act's one fact: a write
    /// reached the disk, or a dialog came up (not one already up).
    fn act(&mut self, act: DeskAct) -> bool;
    /// Whether the next launch reopens the last tabs.
    fn reopens_on_launch(&self) -> bool;
}

/// The desk family: every call borrows the window's [`DeskOwner`], when it
/// has a desk.
pub struct Desk;

impl Family for Desk {
    type Lent<'a> = Option<Box<dyn DeskOwner + 'a>>;
}

/// The window's desk, lent for one call; `None` when it has none.
pub fn desk_of<H: Lend<Desk> + ?Sized>(host: &mut H) -> Option<Box<dyn DeskOwner + '_>> {
    host.lend()
}

/// A call that takes nothing.
fn plain(id: &'static str) -> Invoke {
    Invoke::new(CommandId::<DeskInput>::new(id), &DeskInput {})
}

/// The call that runs `act` as the trader's hand.
#[must_use]
pub fn by_hand(act: DeskAct) -> Invoke {
    match act {
        DeskAct::Save(_) => plain(DESK_SAVE_CAPABILITY_ID),
        DeskAct::Forget => plain(DESK_FORGET_CAPABILITY_ID),
        DeskAct::PickExport => plain(DESK_EXPORT_CAPABILITY_ID),
        DeskAct::PickImport => plain(DESK_IMPORT_CAPABILITY_ID),
        DeskAct::SetReopen(reopen) => {
            let input = DeskReopenInput { reopen };
            Invoke::new(CommandId::new(DESK_REOPEN_CAPABILITY_ID), &input)
        }
        DeskAct::OpenSettings(section) => {
            let input = SettingsOpenInput {
                section: Some(section),
            };
            Invoke::new(CommandId::new(SETTINGS_OPEN_CAPABILITY_ID), &input)
        }
    }
}

/// The call that runs one Settings row as the trader's hand.
#[must_use]
pub fn row_by_hand(act: SettingsAct) -> Invoke {
    let mut input = SettingsSetInput::default();
    match act {
        SettingsAct::OpenAppearance => return plain(APPEARANCE_OPEN_CAPABILITY_ID),
        SettingsAct::Timezone(zone) => input.timezone_offset_minutes = Some(zone.minutes()),
        SettingsAct::PerfReadings(on) => input.perf_readings = Some(on),
        SettingsAct::ProgressiveHistory(on) => input.progressive_history = Some(on),
        SettingsAct::VenueLeadIn(on) => input.venue_lead_in = Some(on),
        SettingsAct::RecordDeals(on) => input.record_deals = Some(on),
    }
    Invoke::new(CommandId::new(SETTINGS_SET_CAPABILITY_ID), &input)
}

fn desk_act<H: Lend<Desk> + ?Sized>(app: &mut H, act: DeskAct) -> Result<bool, ControlError> {
    Ok(app.lend().ok_or_else(unavailable)?.act(act))
}

pub const DESK_EXPORT_CAPABILITY_ID: &str = "desk.export";
pub const DESK_IMPORT_CAPABILITY_ID: &str = "desk.import";
pub const DESK_FORGET_CAPABILITY_ID: &str = "desk.forget";
pub const DESK_REOPEN_CAPABILITY_ID: &str = "desk.reopen_on_launch.set";

/// A save that reached the disk.
pub const DESK_SAVED_EVENT_KIND: &str = "desk.saved";
/// A forget that reached the disk.
pub const DESK_FORGOTTEN_EVENT_KIND: &str = "desk.forgotten";
/// The trader's file dialog came up.
pub const DESK_PICKER_EVENT_KIND: &str = "desk.picker_opened";
/// A set that moved the choice.
pub const DESK_REOPEN_EVENT_KIND: &str = "desk.reopen_on_launch.changed";

/// The `details.code` of a refused `settings.open` on Agent access.
pub const AGENT_ACCESS_REFUSED_CODE: &str = "settings.agent_access_refused";

const RESULT_MAX_BYTES: usize = 512;

/// Takes nothing: the desk is what is on screen.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeskInput {}

/// The chart settings window came up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct AppearanceOpenResult {
    pub opened: bool,
}

/// Whether the file changed on disk; `false` says the log has the reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct DeskWriteResult {
    pub written: bool,
}

/// Whether the trader's file dialog came up; `false` means one already is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct DeskPickResult {
    pub opened: bool,
}

/// Whether the next launch reopens the tabs open when the window closed.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeskReopenInput {
    pub reopen: bool,
}

/// The choice in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct DeskReopenResult {
    pub reopen: bool,
    /// Whether this call moved it; `false` for a repeat.
    pub changed: bool,
    /// Whether the file changed on disk.
    pub written: bool,
}

/// A transient call whose answer is capped at [`RESULT_MAX_BYTES`].
const BOUNDED: Posture = Posture {
    cost: RESULT_MAX_BYTES,
    ..TRANSIENT
};

/// [`BOUNDED`], with what it changes kept on disk.
const DURABLE_BOUNDED: Posture = Posture {
    persistence: EffectPersistence::Durable,
    ..BOUNDED
};

/// Outside the replay trace. The desk acts change no market, and the Settings
/// rows are the trader's view choices, which a row click also changes outside
/// the trace: a re-run session keeps the trader's current desk and view rather
/// than the recorded ones.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Desk> + ?Sized,
    A: JournalAccess,
{
    dock_call::<SettingsOpenInput, _, _>(registry)?;
    dock_call::<SettingsSetInput, _, _>(registry)?;
    dock_call::<AppearanceOpen, _, _>(registry)?;
    dock_call::<Wrote<false>, _, _>(registry)?;
    dock_call::<Picked<false>, _, _>(registry)?;
    dock_call::<Picked<true>, _, _>(registry)?;
    dock_call::<Wrote<true>, _, _>(registry)?;
    dock_call::<DeskReopenInput, _, _>(registry)
}

/// A desk call: its grant and posture, and what a stale caller can do.
const fn desk(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    (permissions, posture): (&'static [&'static str], Posture),
    stale: &'static str,
) -> Spec {
    Spec {
        id,
        module: DESK_MODULE_ID,
        title,
        description,
        permissions,
        stale_input_safety: Some(stale),
        posture,
        pagination: None,
    }
}

fn event(kind: &'static str, actor: &ActorContext, payload: Value) -> NewEvent {
    NewEvent::by(DESK_MODULE_ID, kind, actor, payload)
}

/// The refusal a caller branches on: this section holds the switch that widens
/// a connection's own authority, which `control.access.open` is excluded for.
fn agent_access_refused() -> ControlError {
    let mut refusal = ControlError::known(
        codes::PERMISSION_DENIED,
        "the Agent access section is the trader's: a connection cannot open it",
        false,
    );
    refusal.context.details = Some(json!({ "code": AGENT_ACCESS_REFUSED_CODE }));
    refusal
}

impl<H: Lend<Desk> + ?Sized> Call<H> for SettingsOpenInput {
    type Input = Self;
    type Answer = SettingsOpenResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: SETTINGS_OPEN_CAPABILITY_ID,
        module: SETTINGS_MODULE_ID,
        title: "Open the Settings window",
        description: "Opens Settings on a section, as Ctrl+Comma and the status-bar clock do. Changes no setting. The Agent access section is refused to a connection, which cannot bring up the switch that widens its own authority; only the trader's own click opens it.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "Opening a section twice is the same state, so a stale or repeated call can only show that section.",
        ),
        posture: BOUNDED,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<SettingsOpenResult, ControlError> {
        let section = input.section.unwrap_or_default();
        // Who makes this call now, never whose hand a rerun replays.
        let trader = cx.actor.actor_kind == ActorKind::HumanUi;
        if section == SettingsSection::AgentAccess && !trader {
            return Err(agent_access_refused());
        }
        desk_act(app, DeskAct::OpenSettings(section))?;
        Ok(SettingsOpenResult { section })
    }
}

/// Each named row settles as its click does; the timezone is checked first,
/// so a refused call changes nothing.
impl<H: Lend<Desk> + ?Sized> Call<H> for SettingsSetInput {
    type Input = Self;
    type Answer = SettingsResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: SETTINGS_SET_CAPABILITY_ID,
        module: SETTINGS_MODULE_ID,
        title: "Change Settings rows",
        description: "Sets the timezone, perf readings, progressive venue history, venue candles on charts cut by trades and record deals by default, as their Settings rows do, and answers what every row shows. The record deals choice is kept on disk, and turning it on can start recordings on open tabs. An offset the Timezone row does not list is refused before anything changes.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the values it wants, so a repeat leaves the same settings.",
        ),
        posture: DURABLE_BOUNDED,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        asked: Self,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<SettingsResult, ControlError> {
        let zone = asked
            .timezone_offset_minutes
            .map(offered_zone)
            .transpose()?;
        let acts = [
            zone.map(SettingsAct::Timezone),
            asked.perf_readings.map(SettingsAct::PerfReadings),
            asked
                .progressive_history
                .map(SettingsAct::ProgressiveHistory),
            asked.venue_lead_in.map(SettingsAct::VenueLeadIn),
            asked.record_deals.map(SettingsAct::RecordDeals),
        ];
        let mut desk = app.lend().ok_or_else(unavailable)?;
        for act in acts.into_iter().flatten() {
            desk.settle(act);
        }
        Ok(SettingsResult::from(desk.readings()))
    }
}

/// The Appearance row on [`DeskInput`].
pub struct AppearanceOpen;

impl<H: Lend<Desk> + ?Sized> Call<H> for AppearanceOpen {
    type Input = DeskInput;
    type Answer = AppearanceOpenResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: APPEARANCE_OPEN_CAPABILITY_ID,
        module: SETTINGS_MODULE_ID,
        title: "Open the chart settings on Candles",
        description: "Opens the chart settings window on Candles for the focused chart, as the Appearance row in Settings does. Changes no setting. Read scene.controls: chart_settings.tab.candles is listed and selected. chart.settings.set opens another tab or another chart.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "A repeat shows the same window, on the chart focused then; it changes no setting.",
        ),
        posture: BOUNDED,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        _: DeskInput,
        app: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<AppearanceOpenResult, ControlError> {
        (app.lend().ok_or_else(unavailable)?).settle(SettingsAct::OpenAppearance);
        Ok(AppearanceOpenResult { opened: true })
    }
}

/// The two writes on [`DeskInput`]: save, or (`FORGET`) forget the save.
pub struct Wrote<const FORGET: bool>;

impl<H: Lend<Desk> + ?Sized, const FORGET: bool> Call<H> for Wrote<FORGET> {
    type Input = DeskInput;
    type Answer = DeskWriteResult;
    const SPEC: CallSpec = CallSpec::untraced(if FORGET {
        desk(
            DESK_FORGET_CAPABILITY_ID,
            "Forget the saved desk",
            "Forgets the saved startup desk; it does not come back. The charts on screen are left alone. The next launch opens on the configured default only while reopen on launch is off: with it on, closing the window saves the screen again.",
            (DESK_PERMISSIONS, DURABLE_BOUNDED),
            "Forgetting twice leaves nothing saved either way, and the second answers written false.",
        )
    } else {
        desk(
            DESK_SAVE_CAPABILITY_ID,
            "Save the desk",
            "Remembers the tabs, the charts on each, the panels, the timezone and the window as what quantick opens on, as Ctrl+Shift+S does.",
            (DESK_PERMISSIONS, DURABLE_BOUNDED),
            "A repeat writes what is on screen then, which is what the caller asked to keep.",
        )
    });

    fn run<A: JournalAccess>(
        _: DeskInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DeskWriteResult, ControlError> {
        let (act, kind) = if FORGET {
            (DeskAct::Forget, DESK_FORGOTTEN_EVENT_KIND)
        } else {
            (DeskAct::Save("control"), DESK_SAVED_EVENT_KIND)
        };
        let written = desk_act(app, act)?;
        if written {
            let payload = json!({ "written": true });
            cx.access.record_event(event(kind, cx.actor, payload));
        }
        Ok(DeskWriteResult { written })
    }
}

/// The two dialogs on [`DeskInput`]: export, or (`IMPORT`) import.
pub struct Picked<const IMPORT: bool>;

impl<H: Lend<Desk> + ?Sized, const IMPORT: bool> Call<H> for Picked<IMPORT> {
    type Input = DeskInput;
    type Answer = DeskPickResult;
    const SPEC: CallSpec = CallSpec::untraced(if IMPORT {
        desk(
            DESK_IMPORT_CAPABILITY_ID,
            "Import a desk from a file",
            "Brings up the trader's open dialog. It takes no path: the cockpit on screen stays until the trader picks a file there.",
            (DESK_PERMISSIONS, BOUNDED),
            "While one dialog is up a repeat raises no second one and answers opened false.",
        )
    } else {
        desk(
            DESK_EXPORT_CAPABILITY_ID,
            "Export the desk to a file",
            "Brings up the trader's save dialog. It takes no path: nothing is written until the trader picks one there.",
            (DESK_PERMISSIONS, BOUNDED),
            "While one dialog is up a repeat raises no second one and answers opened false.",
        )
    });

    fn run<A: JournalAccess>(
        _: DeskInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DeskPickResult, ControlError> {
        let act = if IMPORT {
            DeskAct::PickImport
        } else {
            DeskAct::PickExport
        };
        let opened = desk_act(app, act)?;
        if opened {
            let payload = json!({ "capability": <Self as Call<H>>::SPEC.spec.id });
            cx.access
                .record_event(event(DESK_PICKER_EVENT_KIND, cx.actor, payload));
        }
        Ok(DeskPickResult { opened })
    }
}

impl<H: Lend<Desk> + ?Sized> Call<H> for DeskReopenInput {
    type Input = Self;
    type Answer = DeskReopenResult;
    const SPEC: CallSpec = CallSpec::untraced(desk(
        DESK_REOPEN_CAPABILITY_ID,
        "Reopen the last tabs on launch",
        "Says whether the arrangement is kept automatically when the window closes. Off, only desk.save changes what quantick opens on.",
        (LAYOUT_PERMISSIONS, DURABLE_BOUNDED),
        "The call names the choice it wants, so a repeat leaves the same choice and writes nothing.",
    ));

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DeskReopenResult, ControlError> {
        let DeskReopenInput { reopen } = input;
        if app.lend().ok_or_else(unavailable)?.reopens_on_launch() == reopen {
            return Ok(DeskReopenResult {
                reopen,
                changed: false,
                written: false,
            });
        }
        let written = desk_act(app, DeskAct::SetReopen(reopen))?;
        if written {
            let payload = json!({ "reopen": reopen, "written": true });
            cx.access
                .record_event(event(DESK_REOPEN_EVENT_KIND, cx.actor, payload));
        }
        // A failed write leaves the old choice in force, so a retry writes again.
        Ok(DeskReopenResult {
            reopen: if written { reopen } else { !reopen },
            changed: written,
            written,
        })
    }
}

/// How a client reconciles an interrupted call.
pub const READBACKS: &[Readback] = &[
    snapshot(
        SETTINGS_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        quantick_control_wire::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "the asked section's settings.section control is listed and selected",
        &[EVERY_OPTIONAL_TEST],
    ).replays(1, Expect::Moves, r#"{"section": "data"}"#),
    snapshot(
        SETTINGS_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        quantick_control_wire::workspace::SCOPE_ID,
        "timezone_offset_minutes, performance_readings_visible, progressive_venue_history, venue_lead_in",
        "each asked value is the one read; record_deals is read from the answer of a settings.set that names nothing",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    snapshot(
        APPEARANCE_OPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        quantick_control_wire::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "chart_settings.tab.candles is listed and selected; chart.settings.set with inspect names the chart it shows",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    journal(
        DESK_SAVE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_SAVED_EVENT_KIND,
        "payload.written",
        "an event after the pre-call cursor says written",
        &[EVERY_OPTIONAL_TEST],
    ).replays(1, Expect::Moves, "{}"),
    journal(
        DESK_EXPORT_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_PICKER_EVENT_KIND,
        "payload.capability",
        "an event after the pre-call cursor names desk.export",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    journal(
        DESK_IMPORT_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_PICKER_EVENT_KIND,
        "payload.capability",
        "an event after the pre-call cursor names desk.import",
        &[EVERY_OPTIONAL_TEST],
    ).replays_stateful(),
    journal(
        DESK_FORGET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_FORGOTTEN_EVENT_KIND,
        "payload.written",
        "an event after the pre-call cursor says written",
        &[EVERY_OPTIONAL_TEST],
    ).replays(1, Expect::Moves, "{}"),
    journal(
        DESK_REOPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_REOPEN_EVENT_KIND,
        "payload.reopen",
        "an event after the pre-call cursor carries the requested choice",
        &[EVERY_OPTIONAL_TEST],
    ).replays(1, Expect::Moves, r#"{"reopen": true}"#),
];

/// Published schemas of the desk and the settings opener.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        ("desk-input-v1.schema.json", schema::<DeskInput>()),
        (
            "desk-write-result-v1.schema.json",
            schema::<DeskWriteResult>(),
        ),
        (
            "desk-pick-result-v1.schema.json",
            schema::<DeskPickResult>(),
        ),
        (
            "desk-reopen-input-v1.schema.json",
            schema::<DeskReopenInput>(),
        ),
        (
            "desk-reopen-result-v1.schema.json",
            schema::<DeskReopenResult>(),
        ),
    ]
}

/// The UI behaviours these calls perform, joined into the matrix by the manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "desk.export",
        title: "Write the whole cockpit to a file",
        keys: &[(Source::MenuEntry, "Export desk to file…")],
        mapping: Mapping::Capabilities(&["desk.export"]),
    },
    UiBehaviour {
        id: "desk.import",
        title: "Open a cockpit from a file",
        keys: &[(Source::MenuEntry, "Import desk from file…")],
        mapping: Mapping::Capabilities(&["desk.import"]),
    },
    UiBehaviour {
        id: "workspace.recent.open",
        title: "Reopen a cockpit file opened before",
        keys: &[(Source::MenuEntry, "Open recent")],
        mapping: Mapping::Excluded {
            class: ExclusionClass::Authority,
            reason: "`docs/control-plane/observer-threat-model.md` section 6 refuses reading an \
                     arbitrary file and exporting data to an arbitrary path. The trader's own file \
                     dialog is the ceiling's other side, not a gap in it",
        },
    },
    UiBehaviour {
        id: "workspace.reveal",
        title: "Open the folder the cockpit is kept in",
        keys: &[(Source::MenuEntry, "Show where it's saved")],
        mapping: Mapping::Excluded {
            class: ExclusionClass::Authority,
            reason: "`docs/control-plane/observer-threat-model.md` section 6 refuses starting a \
             terminal or any other process, and this entry hands the path to the system file \
             manager",
        },
    },
    UiBehaviour {
        id: "desk.save",
        title: "Remember this arrangement as what quantick opens on",
        keys: &[
            (Source::Hotkey, "SAVE_WORKSPACE_SHORTCUT"),
            (Source::MenuEntry, "Save desk"),
        ],
        mapping: Mapping::Capabilities(&["desk.save"]),
    },
    UiBehaviour {
        id: "desk.reopen_on_launch.set",
        title: "Keep the arrangement automatically when the window closes",
        keys: &[(Source::MenuEntry, "Reopen last tabs on launch")],
        mapping: Mapping::Capabilities(&["desk.reopen_on_launch.set"]),
    },
    UiBehaviour {
        id: "desk.forget",
        title: "Forget the saved workspace and open on the configured default",
        keys: &[(Source::MenuEntry, "Reset startup desk")],
        mapping: Mapping::Capabilities(&["desk.forget"]),
    },
];

#[cfg(test)]
#[path = "desk_tests.rs"]
mod desk_tests;
