//! The standard control contract: every snapshot scope and action an instance
//! docks, in one place, over any host that implements the families' ports.
//!
//! Contract: the window instantiates these at its own port and lens; a test
//! instantiates them at a host no code ever reaches, because the contract's
//! descriptors and schemas do not depend on the host. So the committed
//! catalog, schemas, inventory and retry matrix are checked here, headless,
//! against the same registration the running application serves.
//!
//! Calls come from the rows in `control-wire/src/manifest.rs`, through `register_family_actions!`;
//! only `strategy_describe` is added by hand. The list in [`standard_projections`] holds the read
//! scopes alone, so a family with a read and a call is in both and neither repeats the other.

use std::sync::Arc;

use quantick_control::{
    registry::{CapabilityDescriptor, RegistryError},
    system::BuiltBy,
};
use quantick_control_host::{
    actions::ActionRegistry,
    clock::HostClock,
    evidence::EvidenceStore,
    projection::{ProjectionRegistry, ProjectionRegistryError},
};
use quantick_control_wire::{
    interaction::{CursorSnapshot, SelectionSnapshot},
    scene::SceneSnapshot,
};
use quantick_orderflow::ConfigDoor;
use quantick_session::pane_stack::StackPane;

use crate::{
    JournalAccess, OpenTabs, TabDirectory,
    addressed_pane::AddressedPanePort,
    alerts::Alerts,
    analysis::AnalysisTab,
    annotate::Annotate,
    appearance::{Appearance, AppearanceRead},
    attention::MarkTab,
    axis_pane::AxisPane,
    bubble_pane::{BubblePane, BubbleTheme},
    bubble_preset::PaneTheme,
    canvas::Canvas,
    chart::{ChartPort, ChartTab},
    chart_context::ArmedTab,
    chart_settings::ChartLook,
    desk::Desk,
    drawing_magnet::RailMagnet,
    drawing_position::DrawingDefaults,
    feed_source::FeedSnapshot,
    health::{HealthScopePort, HealthTab},
    home_tab::Home,
    indicator_host::Indicators,
    layout::Layouts,
    lend::Lend,
    lock_list::LockLists,
    lock_script::LockScripts,
    market_palette::MarketPalette,
    market_tab::MarketTabHost,
    market_windows::NativeWindowHost,
    notify::Notify,
    observer::ObserverContract,
    opening_scale::OpeningScalePort,
    orderflow::OrderflowPort,
    orderflow_settings::OrderflowSettings,
    pane_marks::PaneMarks,
    plugin_list::{PluginFolders, settings::PluginProcesses},
    plugin_storage::PluginStorage,
    replay::Replay,
    script_strategy::{ScriptListing, ScriptStrategyHost},
    session::SessionTab,
    strategy_describe::StrategyDescribe,
    strategy_desk::StrategyDeskHost,
    trade::Paper,
    widgets::Widgets,
    window_act::Surfaces,
    workspace::{WorkspaceScopePort, WorkspaceScopeTab},
    workspace_book::Workspaces,
};

/// The trait and its blanket from one bound list, so the two cannot drift.
macro_rules! standard_host {
    ($(#[$meta:meta])* trait $($bounds:tt)+) => {
        $(#[$meta])*
        pub trait StandardHost: $($bounds)+ {}

        impl<T: ?Sized> StandardHost for T where Self: $($bounds)+ {}
    };
}

standard_host! {
    /// Every port the standard families read and act through, as one host.
    /// Any host with them all is one, so a family that adds a port adds it
    /// here and the compiler points at the window's missing adapter.
    trait OpenTabs<
        Tab: AnalysisTab
                 + ArmedTab
                 + ChartTab
                 + HealthTab
                 + MarkTab
                 + SessionTab
                 + WorkspaceScopeTab,
        Workspace: AppearanceRead + BubbleTheme<PaneTheme<Self>> + ChartPort + OrderflowPort,
    > + AddressedPanePort<
        Pane: AxisPane
                  + BubblePane
                  + OpeningScalePort
                  + PaneMarks
                  + StackPane<Flow: ConfigDoor>,
    > + Lend<Alerts>
    + Lend<Annotate>
    + Lend<Appearance>
    + Lend<Notify>
    + Lend<Canvas>
    + Lend<ChartLook>
    + Lend<Desk>
    + Lend<DrawingDefaults>
    + HealthScopePort
    + Lend<Home>
    + Lend<Indicators>
    + Lend<Layouts>
    + Lend<LockLists>
    + Lend<LockScripts>
    + Lend<Paper>
    + Lend<MarketPalette>
    + MarketTabHost
    + NativeWindowHost
    + Lend<OrderflowSettings>
    + Lend<PluginFolders>
    + Lend<PluginProcesses>
    + Lend<ScriptListing>
    + Lend<PluginStorage>
    + Lend<RailMagnet>
    + Lend<Replay>
    + ScriptStrategyHost
    + Lend<StrategyDescribe>
    + StrategyDeskHost
    + Lend<Workspaces>
    + TabDirectory
    + Lend<Widgets>
    + Lend<Surfaces>
    + WorkspaceScopePort
    + 'static
}

/// What only the window can read for the scopes it paints: the scene, the
/// feed tabs and the pointer, and the build it was compiled as.
///
/// A type rather than methods on the host, so the window docks the scopes
/// without growing an impl of its own.
pub trait WindowLens<H: ?Sized>: BuiltBy + 'static {
    /// What is on screen.
    fn scene(host: &H) -> SceneSnapshot;
    /// The tabs' feeds, stalls stated only when `now_ms` says when the
    /// capture is.
    fn feed(host: &H, now_ms: Option<i64>) -> FeedSnapshot;
    /// What is under the pointer on the active tab.
    fn cursor(host: &H) -> CursorSnapshot;
    /// The selected drawing and paper-trade row.
    fn selection(host: &H) -> SelectionSnapshot;
}

/// Every snapshot module an instance docks. Adding one is one line here.
pub fn standard_projections<H, L>(
    clock: Arc<dyn HostClock>,
) -> Result<ProjectionRegistry<H>, ProjectionRegistryError>
where
    H: StandardHost + ?Sized,
    L: WindowLens<H>,
{
    let mut registry = ProjectionRegistry::new(clock);
    quantick_control_host::system::register::<_, L>(&mut registry)?;
    crate::appearance::register(&mut registry)?;
    crate::workspace::register(&mut registry)?;
    crate::market_windows::register_scope(&mut registry)?;
    crate::feed_source::register_scope(&mut registry, L::feed)?;
    crate::chart::register(&mut registry)?;
    crate::health::register(&mut registry)?;
    crate::analysis::register(&mut registry)?;
    crate::interaction::register(&mut registry, L::cursor, L::selection)?;
    crate::orderflow::register(&mut registry)?;
    crate::session::register(&mut registry)?;
    crate::scene::register(&mut registry, L::scene)?;
    crate::layers::register_scope(&mut registry)?;
    Ok(registry)
}

/// Every action an instance docks: the family manifest's, then
/// `strategy.describe.*`, available only when the host says so.
pub fn standard_actions<H, A>(
    strategy_describe: bool,
) -> Result<ActionRegistry<H, A>, RegistryError>
where
    H: StandardHost + ?Sized,
    A: JournalAccess,
{
    let mut registry = ActionRegistry::new();
    quantick_control_wire::control_families!(crate::register_family_actions, &mut registry);
    crate::strategy_describe::register(&mut registry, strategy_describe)?;
    Ok(registry)
}

/// Render the capability inventory document from `contract`.
///
/// Deterministic by construction: the registry stores capabilities in a
/// `BTreeMap` keyed by `(id, version)`, so the row order is the identifier
/// order and two runs cannot disagree.
pub fn capability_inventory_markdown<H: ?Sized + 'static, A>(
    contract: &ObserverContract<H, A>,
) -> String {
    let capabilities: Vec<&CapabilityDescriptor> = contract.registry().capabilities().collect();
    quantick_control_host::inventory::render(&capabilities)
}

/// Render the retry matrix document from `contract`, or say why
/// the rows and the registry disagree.
pub fn retry_matrix_markdown<H: ?Sized + 'static, A>(
    contract: &ObserverContract<H, A>,
) -> Result<String, ContractError> {
    let findings =
        crate::retry_matrix::drift(crate::retry_matrix::READBACKS, contract.capabilities());
    if !findings.is_empty() {
        return Err(ContractError::RetryMatrixDrift(
            findings.iter().map(ToString::to_string).collect(),
        ));
    }
    Ok(crate::retry_matrix::render(contract.capabilities()))
}

/// Why the standard contract could not be built or rendered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContractError {
    /// The retry matrix's rows and the registry disagree, one line each.
    #[error("the retry matrix disagrees with the registry:\n  {}", .0.join("\n  "))]
    RetryMatrixDrift(Vec<String>),
    /// A registry or the observer contract refused: its name, then its reason.
    #[error("{0}: {1}")]
    Registry(&'static str, String),
}

/// The contract an instance serves, built offline for a generator or a check.
pub fn standard_contract<H, A, L>(
    clock: Arc<dyn HostClock>,
) -> Result<ObserverContract<H, A>, ContractError>
where
    H: StandardHost + ?Sized,
    A: JournalAccess,
    L: WindowLens<H>,
{
    let projections = standard_projections::<H, L>(clock)
        .map_err(|error| ContractError::Registry("projection registry", error.to_string()))?;
    let actions = standard_actions::<H, A>(false)
        .map_err(|error| ContractError::Registry("action registry", error.to_string()))?;
    ObserverContract::new(
        &projections,
        Arc::new(actions),
        EvidenceStore::new(),
        L::BUILD,
    )
    .map_err(|error| ContractError::Registry("observer contract", error.to_string()))
}

#[cfg(test)]
#[path = "standard_tests.rs"]
mod tests;
