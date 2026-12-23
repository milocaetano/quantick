//! The indicator manager: the window's indicator state and what it decides
//! about the slots on its panes.
//!
//! Contract: the manager owns the registry, the script library, the preset
//! store and the script poll clock. The host lends a pane for each attach,
//! tells the time, and carries out each answer: a legend action becomes a
//! settings intent or an indicator edit, a library pick becomes an attachment
//! plus the watch to register once the layout has mirrored it. The window
//! keeps the legend's painting and the worker sends.

use std::path::Path;
use std::time::Instant;

use quantick_chart::indicator_registry::{
    IndicatorAttachment, IndicatorHost, IndicatorRegistry, TabSlot,
};
use quantick_chart::indicator_session::SlotId;
#[cfg(any(feature = "scenario-harness", test))]
use quantick_chart::indicator_views::IndicatorView;
use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::indicator_views::legend::LegendAction;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control_wire::command::Invoke;
use quantick_indicators::script_runtime::is_javascript;
use quantick_stores::indicator_presets::PresetStore;
use quantick_stores::script_library::{LoadedScript, ScriptLibrary, script_title};
use quantick_workspace::indicator_document::SavedKind;
use quantick_workspace::lifetime::WorkspaceId;

use crate::indicator_layout::IndicatorEdit;
use crate::indicator_settings::Intent;
#[cfg(any(feature = "scenario-harness", test))]
use crate::indicator_settings::SettingsTab;
use crate::input_orders::InputOrders;

#[cfg(test)]
#[path = "indicator_manager_tests.rs"]
mod tests;

/// A pane a library script attaches to. Besides allocation and removal it can
/// show a script that could not be read as an error slot, so a pick always
/// takes a slot and the layout's entries stay aligned with the pane's slots.
pub trait ScriptLibraryHost: IndicatorHost {
    fn show_unloaded(&mut self, name: &str, title: String, message: String) -> SlotId;
}

/// The window's indicator state: identities, scripts, presets and the poll clock.
pub struct IndicatorManager {
    pub registry: IndicatorRegistry,
    /// Loadable `.pine` scripts (embedded + indicators dir), scanned at
    /// startup. A file-backed script then follows its file: `poll_script_files`
    /// checks mtimes on a debounce and reloads on a save.
    pub script_library: ScriptLibrary,
    /// Last hot-reload poll instant (the poll runs about once a second;
    /// file metadata every frame would be waste).
    pub last_script_poll: Instant,
    /// What order each script's saved input values are in.
    pub input_orders: InputOrders,
    /// Named input setups per indicator kind, offered by the settings
    /// dialog's preset picker.
    pub indicator_presets: PresetStore,
    /// The calls the legend's eye and close made, which the window runs as
    /// the trader's hand at its next indicator stage.
    pub hand_calls: Vec<Invoke>,
}

/// What a library pick attached, and the file watch the host registers once
/// the layout has mirrored the attachment.
pub struct LibraryAttachment {
    pub attachment: Option<IndicatorAttachment>,
    pub watch: Option<(TabSlot, usize)>,
}

/// What the host carries out for one legend action.
pub enum LegendOutcome {
    None,
    Settings(Intent),
    Edit(IndicatorEdit),
}

impl IndicatorManager {
    pub fn new(
        workspace: WorkspaceId,
        script_library: ScriptLibrary,
        presets_path: &Path,
        now: Instant,
    ) -> Self {
        Self {
            registry: IndicatorRegistry::new(workspace),
            script_library,
            last_script_poll: now,
            input_orders: Default::default(),
            indicator_presets: PresetStore::load(presets_path),
            hand_calls: Vec::new(),
        }
    }

    /// Register `watch` with the file's time as it is now: after layout
    /// mirroring, so peers register before their origin.
    pub fn watch_attachment(&mut self, watch: Option<(TabSlot, usize)>) {
        if let Some((owner, index)) = watch
            && let Some((_, mtime)) = self.script_library.file_info(index)
        {
            self.registry.watch_script(owner, index, mtime);
        }
    }

    /// Attach library script `index` to `pane`. An unreadable file still takes
    /// a slot, as an error slot with no watch; an unlisted index takes none.
    pub fn add_library(
        &mut self,
        pane: &mut impl ScriptLibraryHost,
        target: (u64, PaneSide),
        index: usize,
    ) -> Option<(SlotId, LibraryAttachment)> {
        let name = self.script_library.entries().get(index)?.name.clone();
        (self.input_orders).forget_unless_running(&self.registry, &name);
        match self.script_library.load_at(index)? {
            LoadedScript::Read { text, .. } => {
                let attached = self.registry.attach_script(pane, target, name, text, false);
                let slot = attached.target.slot;
                let watch = Some((attached.target, index));
                Some((
                    slot,
                    LibraryAttachment {
                        attachment: Some(attached),
                        watch,
                    },
                ))
            }
            LoadedScript::Unreadable { message, .. } => {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "INDICATOR_SCRIPT_UNREADABLE",
                    script = %name,
                    error = %message,
                    action = "error_slot_shown",
                    "cannot read an indicator script"
                );
                // A click never produces nothing: the read failed on the UI
                // thread, so the error slot is built here.
                let title = script_title(&name);
                let slot = pane.show_unloaded(&name, title, message);
                Some((
                    slot,
                    LibraryAttachment {
                        attachment: None,
                        watch: None,
                    },
                ))
            }
            LoadedScript::Missing { .. } => None,
        }
    }

    /// The watched scripts whose file changed since the last poll at `now`.
    pub fn poll_script_files(&mut self, now: Instant) -> Vec<(TabSlot, String, String)> {
        crate::script_reload::changed_scripts(
            &mut self.registry,
            &self.script_library,
            &mut self.last_script_poll,
            now,
        )
    }

    /// Decide one legend action against the pane that drew it, never a later
    /// focus lookup. Folding and the eye change the pane's own state here.
    pub fn legend(
        &self,
        action: LegendAction,
        views: &mut IndicatorViews,
        collapsed: &mut bool,
        (tab, side): (u64, PaneSide),
        pane: u64,
    ) -> LegendOutcome {
        let at = |slot| TabSlot {
            workspace: self.registry.workspace(),
            pane,
            tab,
            side,
            slot,
        };
        match action {
            LegendAction::OpenSettings(slot) => views
                .all()
                .iter()
                .find(|view| view.slot == slot)
                .map_or(LegendOutcome::None, |view| {
                    LegendOutcome::Settings(Intent::open_on(at(slot), view))
                }),
            LegendAction::SetCollapsed(fold) => {
                *collapsed = fold;
                LegendOutcome::None
            }
            LegendAction::ToggleHidden(slot) => {
                views.toggle_hidden(slot);
                LegendOutcome::Edit(IndicatorEdit::Hidden(at(slot)))
            }
            LegendAction::Remove(slot) => LegendOutcome::Edit(IndicatorEdit::Remove(at(slot))),
        }
    }

    /// The indexed launch request's settings: the focused pane's view at
    /// `index`, else the flow pane's, opened on `request`'s tab.
    #[cfg(any(feature = "scenario-harness", test))]
    pub fn autostart(
        &self,
        tab: u64,
        focused: (PaneSide, u64, &[IndicatorView]),
        flow: (u64, &[IndicatorView]),
        request: Option<(usize, SettingsTab)>,
    ) -> Option<[Intent; 2]> {
        let (index, settings_tab) = request?;
        [focused, (PaneSide::Flow, flow.0, flow.1)]
            .into_iter()
            .find_map(|(side, pane, views)| {
                let view = views.get(index)?;
                let target = self.slot_at(tab, side, pane, view);
                Some([
                    Intent::open_on(target, view),
                    Intent::SelectTab(settings_tab),
                ])
            })
    }

    /// Whether a reload binds `target`'s inputs by name: a JavaScript script the
    /// app saved. A file edited outside, like any other kind, binds by position.
    pub fn reloads_by_name(&self, target: TabSlot) -> bool {
        matches!(self.registry.kind(target), Some(SavedKind::Script { name })
            if is_javascript(name) && self.input_orders.get(name).is_some())
    }

    /// A deferred launch opens the flow pane's first view with editable
    /// inputs, once requested and while no dialog is open.
    #[cfg(any(feature = "scenario-harness", test))]
    pub fn first_editable(
        &self,
        tab: u64,
        flow: (u64, &[IndicatorView]),
        requested: bool,
        dialog_open: bool,
    ) -> Option<Intent> {
        if !requested || dialog_open {
            return None;
        }
        let view = flow.1.iter().find(|view| !view.input_values.is_empty())?;
        let target = self.slot_at(tab, PaneSide::Flow, flow.0, view);
        Some(Intent::open_on(target, view))
    }

    #[cfg(any(feature = "scenario-harness", test))]
    fn slot_at(&self, tab: u64, side: PaneSide, pane: u64, view: &IndicatorView) -> TabSlot {
        TabSlot {
            workspace: self.registry.workspace(),
            pane,
            tab,
            side,
            slot: view.slot,
        }
    }
}
