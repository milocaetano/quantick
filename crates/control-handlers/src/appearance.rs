//! Appearance decisions and errors over a headless store port.
use crate::call::{answer, parse};
use crate::lend::lent_host;
use crate::tabs::OpenTabs;
use quantick_control::{
    envelope::ActorContext,
    error::ControlError,
    id::{ModuleId, SnapshotScopeId},
    registry::{ModuleDescriptor, RegistryError},
    wire::WireU64,
};
use quantick_control_host::authority::spec_descriptor;
use quantick_control_host::projection::{CaptureContext, ProjectionRegistryError};
use quantick_control_host::{actions::ActionRegistry, projection::ProjectionRegistry};
use quantick_control_wire::appearance::{
    APPEARANCE, AppearanceSnapshot, ApplyInput, ApplyResult, MODULE_ID, SCOPE_ID,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_stores::appearance::{AppearanceError, AppearanceStore};
use serde_json::{Value, json};

/// The appearance owner, lent for one call.
pub trait AppearancePort {
    fn appearance_store(&self) -> &AppearanceStore;
    fn appearance_store_mut(&mut self) -> &mut AppearanceStore;
    /// Synchronize all rendering/default owners before another command can observe them.
    fn publish_appearance(&mut self);
}

/// What the appearance projection reads of the workspace.
pub trait AppearanceRead {
    fn appearance_store(&self) -> &AppearanceStore;
}

lent_host! {
    /// The door to the window's [`AppearancePort`].
    pub trait AppearanceHost {
        fn appearance(&mut self) -> Box<dyn AppearancePort + '_>;
    }
    impl From;
}

pub fn register_actions<H: AppearanceHost + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<ApplyInput, ApplyResult>(&APPEARANCE),
        apply,
    )
}
pub fn register<H: OpenTabs<Workspace: AppearanceRead> + ?Sized + 'static>(
    registry: &mut ProjectionRegistry<H>,
) -> Result<(), ProjectionRegistryError> {
    let module = crate::ids::registry_id(ModuleId::new(MODULE_ID))?;
    registry.register_module(
        ModuleDescriptor {
            id: module.clone(),
            title: "Appearance".into(),
            description: "Active configuration and persistence status.".into(),
        },
        revision::<H>,
    )?;
    registry.register_scope(crate::ids::registry_id(SnapshotScopeId::new(SCOPE_ID))?, module, 1,
        "Appearance state", "Bounded active TOML, paint revision, source and last-known persistence status; no filesystem paths.",
        &["observe", "observe.workspace"], project::<H>)
}
fn revision<H: OpenTabs<Workspace: AppearanceRead> + ?Sized>(host: &H) -> (u64, bool) {
    let store = host.workspace_reads().appearance_store();
    (store.inspection_revision(), store.writes_enabled())
}
fn project<H: OpenTabs<Workspace: AppearanceRead> + ?Sized>(
    host: &H,
    _: CaptureContext,
) -> AppearanceSnapshot {
    snapshot(host)
}
pub fn snapshot<H: OpenTabs<Workspace: AppearanceRead> + ?Sized>(host: &H) -> AppearanceSnapshot {
    state(host.workspace_reads().appearance_store())
}
fn state(store: &AppearanceStore) -> AppearanceSnapshot {
    AppearanceSnapshot {
        choice: store.builtin().map_or("custom", |value| value.key()).into(),
        revision: WireU64::new(store.revision()),
        origin: store.origin().into(),
        source: store
            .source()
            .unwrap_or(quantick_stores::appearance::DEFAULT_SOURCE)
            .into(),
        durable: store.durable(),
        writes_enabled: store.writes_enabled(),
        load_failed: store.load_failed(),
    }
}
fn apply<H: AppearanceHost + ?Sized, A>(
    host: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let input: ApplyInput = parse(value)?;
    let mut owner = host.appearance();
    let before = owner.appearance_store().revision();
    apply_input(&mut *owner, input)?;
    owner.publish_appearance();
    answer(&ApplyResult {
        changed: owner.appearance_store().revision() != before,
        state: state(owner.appearance_store()),
    })
}
pub fn apply_input<P: AppearancePort + ?Sized>(
    host: &mut P,
    input: ApplyInput,
) -> Result<(), ControlError> {
    match (input.source, input.builtin) {
        (Some(source), None) => host
            .appearance_store_mut()
            .apply_candidate(&source, input.persist),
        (None, Some(key)) => {
            let builtin = quantick_stores::appearance::Builtin::parse(&key)
                .ok_or_else(|| ControlError::invalid_request("builtin must be dark or light"))?;
            host.appearance_store_mut()
                .apply_builtin(builtin, input.persist)
        }
        _ => {
            return Err(ControlError::invalid_request(
                "exactly one of source or builtin is required",
            ));
        }
    }
    .map_err(refusal)?;
    Ok(())
}
fn refusal(error: AppearanceError) -> ControlError {
    let (code, field, message) = match error {
        AppearanceError::Invalid(error) => ("invalid_theme", error.field, error.message),
        AppearanceError::Io(error) => (
            "persistence_failed",
            "persist".into(),
            format!(
                "selected appearance store write failed ({:?})",
                error.kind()
            ),
        ),
    };
    let mut error = ControlError::invalid_request(message);
    error.context.details = Some(json!({"code": code, "field": field}));
    error
}

pub const BEHAVIOURS: &[UiBehaviour] = &[UiBehaviour {
    id: "appearance.configuration",
    title: "Apply a complete appearance configuration",
    reach: "⋮ › Settings › Display › Theme › Dark/Light; versioned TOML or builtin choice through the local control plane",
    keys: &[(Source::MenuEntry, "Theme")],
    mapping: Mapping::Capabilities(&["appearance.apply"]),
}];
