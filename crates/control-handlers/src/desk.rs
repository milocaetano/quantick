//! `settings.*` and the `desk.*` calls, through a headless host port.
//!
//! Every act is the one the window's own menu or Settings row makes. A call
//! that wrote nothing says so and journals nothing: a caller reading
//! `written: false` must not find an event claiming otherwise.
//!
//! A desk is the open market tabs in order, plus panels, rail, timezone and
//! window (`docs/ux/window-menu-and-workspace-tabs.md`). Export and import take
//! no path: the trader's own file dialog is what names it, so the observer
//! threat model's refusal of an arbitrary path still holds.
//!
//! Rate class: a human or an agent acting on the window. Never per trade.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::deal_recorder::DealRecordingPort;
use crate::settings::{
    SETTINGS_OPEN_CAPABILITY_ID, SETTINGS_SET_CAPABILITY_ID, SettingsAct, SettingsOpenInput,
    SettingsOpenResult, SettingsOwner, SettingsResult, SettingsSetInput, offered_zone,
};
use crate::wire::readback::{EVERY_OPTIONAL_TEST, Readback, journal, snapshot};
use crate::wire::settings_sections::SettingsSection;
use quantick_control::{
    error::{ControlError, codes},
    id::ErrorCode,
    registry::{EffectPersistence, IdempotencyPolicy, RegistryError},
    wire::ActorContext,
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    DESK_MODULE_ID, DESK_PERMISSIONS, LAYOUT_PERMISSIONS, Posture, SETTINGS_MODULE_ID, Spec,
    TRANSIENT,
};
use quantick_control_host::journal::NewEvent;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};


/// The refusal of a host without a desk.
pub fn unavailable() -> ControlError {
    ControlError::invalid_request("the desk is unavailable")
}

/// One thing a call asks of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskAct {
    /// Bring Settings up on this section.
    OpenSettings(SettingsSection),
    /// Write the desk as what the app opens on; the reason is what the save
    /// event records.
    Save(&'static str),
    /// Forget the saved desk.
    Forget,
    /// Raise the export dialog.
    PickExport,
    /// Raise the import dialog.
    PickImport,
    /// Read whether the next launch reopens the last tabs.
    ReadReopen,
    /// Change that choice.
    SetReopen(bool),
}

/// The window's Settings rows, its tabs' deal recorders and its desk acts.
pub trait DeskOwner: SettingsOwner + DealRecordingPort {
    /// Carry out one desk act. The answer is the act's one fact: a write
    /// reached the disk, a dialog came up (not one already up), or the choice
    /// read.
    fn act(&mut self, act: DeskAct) -> bool;
}

/// The door to the window's [`DeskOwner`].
pub trait DeskHost {
    /// The owner, borrowed for one call; `None` for a host without a desk.
    fn desk(&mut self) -> Option<Box<dyn DeskOwner + '_>> {
        None
    }
}

fn desk_act<H: DeskHost + ?Sized>(app: &mut H, act: DeskAct) -> Result<bool, ControlError> {
    Ok(app.desk().ok_or_else(unavailable)?.act(act))
}

pub const DESK_SAVE_CAPABILITY_ID: &str = "desk.save";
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
    H: DeskHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<SettingsOpenInput, _, _>(registry)?;
    dock_call::<SettingsSetInput, _, _>(registry)?;
    dock_call::<Wrote<false>, _, _>(registry)?;
    dock_call::<Picked<false>, _, _>(registry)?;
    dock_call::<Picked<true>, _, _>(registry)?;
    dock_call::<Wrote<true>, _, _>(registry)?;
    dock_call::<DeskReopenInput, _, _>(registry)
}

fn event(kind: &'static str, actor: &ActorContext, payload: Value) -> NewEvent {
    NewEvent::by(DESK_MODULE_ID, kind, actor, payload)
}

/// The refusal a caller branches on: this section holds the switch that widens
/// a connection's own authority, which `control.access.open` is excluded for.
fn agent_access_refused() -> ControlError {
    let mut refusal = ControlError::new(
        ErrorCode::new(codes::PERMISSION_DENIED).expect("static error code is valid"),
        "the Agent access section is the trader's: a connection cannot open it",
        false,
    );
    refusal.context.details = Some(json!({ "code": AGENT_ACCESS_REFUSED_CODE }));
    refusal
}

impl<H: DeskHost + ?Sized> Call<H> for SettingsOpenInput {
    type Input = Self;
    type Answer = SettingsOpenResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: SETTINGS_OPEN_CAPABILITY_ID,
        module: SETTINGS_MODULE_ID,
        title: "Open the Settings window",
        description: "Opens Settings on a section, as Ctrl+Comma and the status-bar clock do. Changes no setting. The Agent access section is refused: a connection cannot bring up the switch that widens its own authority.",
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
        _: &mut CallCx<'_, A>,
    ) -> Result<SettingsOpenResult, ControlError> {
        let section = input.section.unwrap_or_default();
        if section == SettingsSection::AgentAccess {
            return Err(agent_access_refused());
        }
        desk_act(app, DeskAct::OpenSettings(section))?;
        Ok(SettingsOpenResult { section })
    }
}

/// Each named row settles as its click does; the timezone is checked first,
/// so a refused call changes nothing.
impl<H: DeskHost + ?Sized> Call<H> for SettingsSetInput {
    type Input = Self;
    type Answer = SettingsResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: SETTINGS_SET_CAPABILITY_ID,
        module: SETTINGS_MODULE_ID,
        title: "Change Settings rows",
        description: "Sets the timezone, perf readings, progressive venue history and venue candles on charts cut by trades, as their Settings rows do, and answers what every row shows. An offset the Timezone row does not list is refused before anything changes.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the values it wants, so a repeat leaves the same settings.",
        ),
        posture: BOUNDED,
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
        ];
        let mut desk = app.desk().ok_or_else(unavailable)?;
        for act in acts.into_iter().flatten() {
            desk.settle(act)?;
        }
        Ok(SettingsResult::from(desk.readings()))
    }
}

/// The two writes on [`DeskInput`]: save, or (`FORGET`) forget the save.
pub struct Wrote<const FORGET: bool>;

impl<H: DeskHost + ?Sized, const FORGET: bool> Call<H> for Wrote<FORGET> {
    type Input = DeskInput;
    type Answer = DeskWriteResult;
    const SPEC: CallSpec = CallSpec::untraced(if FORGET {
        Spec {
            id: DESK_FORGET_CAPABILITY_ID,
            module: DESK_MODULE_ID,
            title: "Forget the saved desk",
            description: "Forgets the saved startup desk; it does not come back. The charts on screen are left alone. The next launch opens on the configured default only while reopen on launch is off: with it on, closing the window saves the screen again.",
            permissions: DESK_PERMISSIONS,
            stale_input_safety: Some(
                "Forgetting twice leaves nothing saved either way, and the second answers written false.",
            ),
            posture: DURABLE_BOUNDED,
            pagination: None,
        }
    } else {
        Spec {
            id: DESK_SAVE_CAPABILITY_ID,
            module: DESK_MODULE_ID,
            title: "Save the desk",
            description: "Remembers the tabs, the charts on each, the panels, the timezone and the window as what quantick opens on, as Ctrl+Shift+S does.",
            permissions: DESK_PERMISSIONS,
            stale_input_safety: Some(
                "A repeat writes what is on screen then, which is what the caller asked to keep.",
            ),
            posture: DURABLE_BOUNDED,
            pagination: None,
        }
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

impl<H: DeskHost + ?Sized, const IMPORT: bool> Call<H> for Picked<IMPORT> {
    type Input = DeskInput;
    type Answer = DeskPickResult;
    const SPEC: CallSpec = CallSpec::untraced(if IMPORT {
        Spec {
            id: DESK_IMPORT_CAPABILITY_ID,
            module: DESK_MODULE_ID,
            title: "Import a desk from a file",
            description: "Brings up the trader's open dialog. It takes no path: the cockpit on screen stays until the trader picks a file there.",
            permissions: DESK_PERMISSIONS,
            stale_input_safety: Some(
                "While one dialog is up a repeat raises no second one and answers opened false.",
            ),
            posture: BOUNDED,
            pagination: None,
        }
    } else {
        Spec {
            id: DESK_EXPORT_CAPABILITY_ID,
            module: DESK_MODULE_ID,
            title: "Export the desk to a file",
            description: "Brings up the trader's save dialog. It takes no path: nothing is written until the trader picks one there.",
            permissions: DESK_PERMISSIONS,
            stale_input_safety: Some(
                "While one dialog is up a repeat raises no second one and answers opened false.",
            ),
            posture: BOUNDED,
            pagination: None,
        }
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

impl<H: DeskHost + ?Sized> Call<H> for DeskReopenInput {
    type Input = Self;
    type Answer = DeskReopenResult;
    const SPEC: CallSpec = CallSpec::untraced(Spec {
        id: DESK_REOPEN_CAPABILITY_ID,
        module: DESK_MODULE_ID,
        title: "Reopen the last tabs on launch",
        description: "Says whether the arrangement is kept automatically when the window closes. Off, only desk.save changes what quantick opens on.",
        permissions: LAYOUT_PERMISSIONS,
        stale_input_safety: Some(
            "The call names the choice it wants, so a repeat leaves the same choice and writes nothing.",
        ),
        posture: DURABLE_BOUNDED,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<DeskReopenResult, ControlError> {
        let DeskReopenInput { reopen } = input;
        if desk_act(app, DeskAct::ReadReopen)? == reopen {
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
        crate::wire::scene::CONTROLS_SCOPE_ID,
        "controls[].selected",
        "the asked section's settings.section control is listed and selected",
        &[EVERY_OPTIONAL_TEST],
    ),
    snapshot(
        SETTINGS_SET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        crate::wire::workspace::SCOPE_ID,
        "timezone_offset_minutes, performance_readings_visible, progressive_venue_history, venue_lead_in",
        "each asked value is the one read",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        DESK_SAVE_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_SAVED_EVENT_KIND,
        "payload.written",
        "an event after the pre-call cursor says written",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        DESK_EXPORT_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_PICKER_EVENT_KIND,
        "payload.capability",
        "an event after the pre-call cursor names desk.export",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        DESK_IMPORT_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_PICKER_EVENT_KIND,
        "payload.capability",
        "an event after the pre-call cursor names desk.import",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        DESK_FORGET_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_FORGOTTEN_EVENT_KIND,
        "payload.written",
        "an event after the pre-call cursor says written",
        &[EVERY_OPTIONAL_TEST],
    ),
    journal(
        DESK_REOPEN_CAPABILITY_ID,
        IdempotencyPolicy::Optional,
        DESK_REOPEN_EVENT_KIND,
        "payload.reopen",
        "an event after the pre-call cursor carries the requested choice",
        &[EVERY_OPTIONAL_TEST],
    ),
];

/// Published schemas of the desk and the settings opener.
pub fn documents() -> Vec<(&'static str, serde_json::Value)> {
    use quantick_control::schema::generated_schema as schema;
    vec![
        (
            "settings-open-input-v1.schema.json",
            schema::<SettingsOpenInput>(),
        ),
        (
            "settings-open-result-v1.schema.json",
            schema::<SettingsOpenResult>(),
        ),
        (
            "settings-set-input-v1.schema.json",
            schema::<SettingsSetInput>(),
        ),
        (
            "settings-set-result-v1.schema.json",
            schema::<SettingsResult>(),
        ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn export_and_import_take_no_path() {
        let path = json!({"path": "C:/elsewhere.toml"});
        assert!(serde_json::from_value::<DeskInput>(path).is_err());
        assert!(serde_json::from_value::<DeskInput>(json!({})).is_ok());
    }

    #[test]
    fn a_section_is_optional_and_a_stranger_is_refused() {
        let input: SettingsOpenInput = serde_json::from_value(json!({})).unwrap();
        assert_eq!(input.section, None);
        let input: SettingsOpenInput = serde_json::from_value(json!({"section": "data"})).unwrap();
        assert_eq!(input.section, Some(SettingsSection::Data));
        assert!(serde_json::from_value::<SettingsOpenInput>(json!({"section": "x"})).is_err());
    }
}

#[cfg(test)]
#[path = "desk_tests.rs"]
mod desk_tests;
