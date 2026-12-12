//! The standard control contract: every snapshot scope and action an instance
//! docks, in one place, over any host that implements the families' ports.
//!
//! Contract: the window instantiates these at its own port and lens; a test
//! instantiates them at a host no code ever reaches, because the contract's
//! descriptors and schemas do not depend on the host. So the committed
//! catalog, schemas, inventory and retry matrix are checked here, headless,
//! against the same registration the running application serves.

use std::fmt;
use std::sync::Arc;

use quantick_control::registry::{CapabilityDescriptor, RegistryError};
use quantick_control_host::{
    actions::ActionRegistry,
    clock::HostClock,
    evidence::EvidenceStore,
    projection::{ProjectionRegistry, ProjectionRegistryError},
    system::BuiltBy,
};

use crate::{
    JournalAccess, OpenTabs, TabDirectory,
    addressed_pane::AddressedPanePort,
    alerts::AlertsHost,
    analysis::AnalysisTab,
    annotate::AnnotateHost,
    appearance::{AppearanceHost, AppearanceRead},
    attention::MarkTab,
    axis_pane::AxisPane,
    bubble_pane::{BubblePane, BubbleTheme},
    bubble_preset::PaneTheme,
    bubble_scale::BubbleScalePort,
    canvas::CanvasHost,
    chart::{ChartPort, ChartTab},
    chart_context::{ArmedTab, ChartContextHost},
    chart_settings::ChartStyleHost,
    desk::DeskHost,
    drawing_magnet::RailMagnetHost,
    drawing_position::DrawingDefaultsHost,
    feed_source::FeedLens,
    flow_door::FlowConfigPane,
    health::{HealthScopePort, HealthTab},
    home_tab::HomeTabHost,
    indicator_host::IndicatorControlHost,
    interaction::InteractionLens,
    layout::LayoutHost,
    market_switch::SwitchHost,
    market_tab::MarketTabHost,
    market_windows::NativeWindowHost,
    notify::{AttentionHost, NotifyAccess},
    observer::ObserverContract,
    opening_scale::OpeningScalePort,
    orderflow::OrderflowPort,
    orderflow_settings::OrderflowSettingsHost,
    pane_marks::PaneMarks,
    replay::ReplayHost,
    scene::SceneLens,
    script_strategy::ScriptStrategyHost,
    session::SessionTab,
    strategy_describe::StrategyDescribeHost,
    strategy_desk::StrategyDeskHost,
    trade::PaperHost,
    widgets::WidgetHost,
    window_act::WindowHost,
    workspace::{WorkspaceScopePort, WorkspaceScopeTab},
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
                  + BubbleScalePort
                  + FlowConfigPane
                  + OpeningScalePort
                  + PaneMarks,
    > + AlertsHost
    + AnnotateHost
    + AppearanceHost
    + AttentionHost
    + CanvasHost
    + ChartContextHost
    + ChartStyleHost
    + DeskHost
    + DrawingDefaultsHost
    + HealthScopePort
    + HomeTabHost
    + IndicatorControlHost
    + LayoutHost
    + MarketTabHost
    + NativeWindowHost
    + OrderflowSettingsHost
    + PaperHost
    + RailMagnetHost
    + ReplayHost
    + ScriptStrategyHost
    + StrategyDescribeHost
    + StrategyDeskHost
    + SwitchHost
    + TabDirectory
    + WidgetHost
    + WindowHost
    + WorkspaceScopePort
    + 'static
}

/// Everything a standard action asks of the gateway's access between calls.
pub trait StandardAccess: JournalAccess + NotifyAccess {}

impl<T: JournalAccess + NotifyAccess + ?Sized> StandardAccess for T {}

/// What only the window can read for the scopes it paints: the scene, the
/// feed tabs and the pointer, and the build it was compiled as.
pub trait WindowLens<H: ?Sized>: SceneLens<H> + FeedLens<H> + InteractionLens<H> + BuiltBy {}

impl<H: ?Sized, L> WindowLens<H> for L where
    L: SceneLens<H> + FeedLens<H> + InteractionLens<H> + BuiltBy
{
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
    crate::feed_source::register_scope::<_, L>(&mut registry)?;
    crate::chart::register(&mut registry)?;
    crate::health::register(&mut registry)?;
    crate::analysis::register(&mut registry)?;
    crate::interaction::register::<_, L>(&mut registry)?;
    crate::orderflow::register(&mut registry)?;
    crate::session::register(&mut registry)?;
    crate::scene::register::<_, L>(&mut registry)?;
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
    A: StandardAccess,
{
    let mut registry = ActionRegistry::new();
    crate::control_families!(crate::register_family_actions, &mut registry);
    crate::strategy_describe::register(&mut registry, strategy_describe)?;
    Ok(registry)
}

/// Render `docs/control-plane/capability-inventory.md` from `contract`.
///
/// Deterministic by construction: the registry stores capabilities in a
/// `BTreeMap` keyed by `(id, version)`, so the row order is the identifier
/// order and the committed copy can be compared byte for byte.
pub fn capability_inventory_markdown<H: ?Sized + 'static, A>(
    contract: &ObserverContract<H, A>,
) -> String {
    let capabilities: Vec<&CapabilityDescriptor> = contract.registry().capabilities().collect();
    quantick_control_host::inventory::render(&capabilities)
}

/// Render `docs/control-plane/retry-matrix.md` from `contract`, or say why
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContractError {
    /// The retry matrix's rows and the registry disagree, one line each.
    RetryMatrixDrift(Vec<String>),
    /// The projection registry refused a scope.
    Projections(String),
    /// The action registry refused a capability.
    Actions(String),
    /// The observer contract refused the registries.
    Observer(String),
}

impl fmt::Display for ContractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RetryMatrixDrift(lines) => write!(
                f,
                "the retry matrix disagrees with the registry:\n  {}",
                lines.join("\n  ")
            ),
            Self::Projections(error) => write!(f, "projection registry: {error}"),
            Self::Actions(error) => write!(f, "action registry: {error}"),
            Self::Observer(error) => write!(f, "observer contract: {error}"),
        }
    }
}

impl std::error::Error for ContractError {}

/// The contract an instance serves, built offline for a generator or a check.
pub fn standard_contract<H, A, L>(
    clock: Arc<dyn HostClock>,
) -> Result<ObserverContract<H, A>, ContractError>
where
    H: StandardHost + ?Sized,
    A: StandardAccess,
    L: WindowLens<H>,
{
    let projections = standard_projections::<H, L>(clock)
        .map_err(|error| ContractError::Projections(error.to_string()))?;
    let actions = standard_actions::<H, A>(false)
        .map_err(|error| ContractError::Actions(error.to_string()))?;
    ObserverContract::new(
        &projections,
        Arc::new(actions),
        EvidenceStore::new(),
        L::BUILD,
    )
    .map_err(|error| ContractError::Observer(error.to_string()))
}

#[cfg(test)]
#[path = "standard_tests.rs"]
mod tests;
