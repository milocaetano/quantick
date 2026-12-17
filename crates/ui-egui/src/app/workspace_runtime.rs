//! The workspace on the window's shell, opened at this run's homes, and the
//! native presentation adapter beside it.
//!
//! The process keeps the workspace while a view changes presentation.
use eframe::egui;
use quantick_workspace::lifetime::{LifetimeError, PresentationId, ViewId, WorkspaceView};

/// The workspace on the window's shell; its owner is `shell-runtime`.
pub(crate) type WorkspaceRuntime =
    quantick_shell_runtime::workspace_runtime::WorkspaceRuntime<crate::shell::EguiShell>;

/// Open the workspace on `tab`, its stores at this run's homes.
pub(super) fn open(
    tab: crate::shell::Tab,
    trades_dir: std::path::PathBuf,
    reach_span_minutes: u32,
    config: &quantick_stores::config::AppConfig,
) -> WorkspaceRuntime {
    use crate::store_home::path;
    let homes = quantick_shell_runtime::workspace_runtime::RuntimeHomes {
        stores: quantick_stores::paths::ResolvedStorePaths {
            symbols: path(quantick_stores::symbols_file::SYMBOLS_FILE),
            chart_layers: path(quantick_layers::LAYERS_FILE),
            footprint_settings: path(quantick_stores::footprint_config::SETTINGS_FILE),
            indicator_presets: path(quantick_stores::indicator_presets::PRESETS_FILE),
            ui_state: path(quantick_stores::ui_state::UI_STATE_FILE),
            bubble_assets: path(quantick_stores::bubble_assets::ASSETS_FILE),
        },
        alerts: path(quantick_stores::alerts::ALERTS_FILE),
        theme: path(quantick_stores::appearance::THEME_FILE),
        footprint_preset: crate::store_home::footprint_preset(),
        paper_state: path(quantick_paper::state::STATE_FILE),
        open_book: crate::store_home::open_book,
    };
    let layouts = super::layout_wiring::open_layout_store(config);
    let lock = crate::paper_state::open_trading_lock();
    let opening = (trades_dir, reach_span_minutes);
    let runtime = WorkspaceRuntime::new(tab, homes, layouts, opening, lock, config);
    // Only a capture build stages the account route.
    #[cfg(any(feature = "scenario-harness", test))]
    let runtime = WorkspaceRuntime {
        stage: crate::paper_trading::account_route::staged,
        ..runtime
    };
    runtime
}

/// The widget owner over the window's widget surfaces and this workspace's tabs.
pub(super) fn widget_desk<'a>(
    runtime: &'a mut WorkspaceRuntime,
    surfaces: &'a mut crate::widget_surfaces::WidgetSurfaces,
    config: &'a quantick_stores::config::AppConfig,
) -> crate::widget_surfaces::WidgetDesk<'a> {
    crate::widget_surfaces::WidgetDesk {
        surfaces,
        tabs: &mut runtime.tabs,
        reads: (config, runtime.tz),
    }
}

/// Native rendering identity stays outside the process-owned workspace payload.
pub(super) struct WindowPresentation {
    pub(super) context: Option<egui::Context>,
    pub(super) binding: WorkspaceView,
    pub(super) native: super::native_windows::NativeWindows,
}
impl WindowPresentation {
    /// The presentation of a fresh workspace's first view.
    #[allow(
        clippy::expect_used,
        reason = "a fresh workspace always binds its first view; there is no window to refuse at startup"
    )]
    pub(super) fn first(owner: &mut WorkspaceRuntime) -> Self {
        Self::new(owner).expect("a fresh workspace binds its first view")
    }
    pub(super) fn new(owner: &mut WorkspaceRuntime) -> Result<Self, LifetimeError> {
        let binding = owner.lifetime.bind_view(ViewId(0))?;
        let mut presentation = Self {
            binding,
            native: Default::default(),
            context: None,
        };
        presentation.rebind(owner, egui::ViewportId::ROOT)?;
        Ok(presentation)
    }
    /// Change native placement and the headless binding together, before paint.
    pub(super) fn rebind(
        &mut self,
        owner: &WorkspaceRuntime,
        destination: egui::ViewportId,
    ) -> Result<(), LifetimeError> {
        let source = self.binding.presentation();
        let destination_id = PresentationId(destination.0.value());
        let plan = owner
            .lifetime
            .plan_rebind(&self.binding, source, destination_id)?;
        owner.lifetime.rebind(&mut self.binding, plan)
    }
    pub(super) fn resolve<'a>(
        &self,
        owner: &'a WorkspaceRuntime,
        ctx: &egui::Context,
    ) -> Result<&'a WorkspaceRuntime, LifetimeError> {
        if self.binding.presentation() != Some(PresentationId(ctx.viewport_id().0.value())) {
            return Err(LifetimeError::ForeignView);
        }
        owner.resolve(&self.binding)
    }
}
