//! The window's side of the layout adapter
//! ([`quantick_shell_runtime::layout_adapter`]): the surfaces it lends as the
//! adapter's [`LayoutChrome`], the store it opens with, and the strip and
//! delete confirmation it paints ([`strip`]).

use crate::pane::PaneSide;
use crate::shell::EguiShell;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use quantick_shell_runtime::layout_adapter::LayoutChrome;
use quantick_stores::market_settings;
use quantick_ui_model::layout_dialogs::{Effects, Intent, Model};
use quantick_workspace::layout_store::LayoutStore;
use std::time::Instant;

use super::workspace_calls::WorkspaceCalls;
use crate::app::arrangement_host::ArrangementHost;
use quantick_control_handlers::layout::LayoutOwner;

mod bar_progress;
mod strip;
pub(super) use strip::{draw_layout_delete_confirm, draw_layout_strips};

/// The layout adapter over the window's tabs, lending its surfaces.
pub(crate) type LayoutAdapter<'a> =
    quantick_shell_runtime::layout_adapter::LayoutAdapter<'a, EguiShell, LayoutLender<'a>>;

/// The painted surfaces a layout gesture reaches, borrowed for one adapter.
pub(crate) struct LayoutLender<'a> {
    pub(super) drawing_chrome: &'a mut crate::surfaces::DrawingChromeSurface,
    pub(super) toast: &'a mut crate::surfaces::ToastSurface,
    pub(super) indicator_settings:
        &'a mut crate::surfaces::indicator_settings::IndicatorSettingsSurface,
    pub(super) dialogs: &'a mut crate::surfaces::layout_dialogs::LayoutDialogsSurface,
}

impl LayoutChrome<EguiShell> for LayoutLender<'_> {
    fn note(&mut self, message: String, now: Instant) {
        crate::surfaces::toast::note(self.toast, message, now);
    }
    fn context_pane_moved(&mut self, tab: u64, from: usize, to: usize) {
        use quantick_ui_model::indicator_settings::Intent::ContextPaneMoved;
        self.indicator_settings
            .update(ContextPaneMoved { tab, from, to });
    }
    fn leave_inline_edit(&mut self, tabs: &mut ArrangementHost, tab: u64, side: PaneSide) {
        if self.drawing_chrome.inline_edit_is_on(tab, side) {
            self.drawing_chrome.commit_inline_text(tabs);
        }
        self.drawing_chrome.drop_edit_baseline_on(tab, side);
    }
    fn layout_dialog(&mut self, intent: Intent) -> Effects {
        <Model as quantick_ui_model::Model>::update(&mut self.dialogs.model_state, intent)
    }
}

/// The layouts and the market store this cockpit opens with, the drawings an
/// older file left in its layouts already moved to their markets.
pub(super) fn open_layout_store(config: &quantick_stores::config::AppConfig) -> LayoutStore {
    market_settings::open_cockpit(
        config.clone(),
        crate::store_home::path(quantick_stores::layouts::LAYOUTS_FILE),
        legacy_indicator_state(),
        crate::store_home::path(quantick_stores::market_settings::MARKET_SETTINGS_FILE),
    )
}

/// Where this run keeps the indicator state a pre-layouts bundle restores:
/// what `LayoutAdapter::reload_layouts` migrates from.
pub(super) fn legacy_indicator_state() -> std::path::PathBuf {
    crate::store_home::path(quantick_stores::indicator_state::STATE_FILE)
}

impl<'a> From<WorkspaceCalls<'a>> for Box<dyn LayoutOwner + 'a> {
    fn from(calls: WorkspaceCalls<'a>) -> Self {
        let runtime = calls.runtime.bound_mut(&calls.presentation.binding);
        Box::new(super::layout_adapter(runtime, calls.surfaces))
    }
}
