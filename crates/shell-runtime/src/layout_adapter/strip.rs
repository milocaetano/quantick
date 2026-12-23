//! What the layout strip and the delete confirmation it opens ask for:
//! reloading the book after an import, renaming from the strip and applying
//! what a click on it asked for. Painting them is the shell's.

use std::path::Path;

use quantick_chart_interaction::pane::PaneSide;
use quantick_control::wire::WireU64;
use quantick_control_handlers::layout::{
    CreateLayoutTabInput, LayoutOwner as _, RenameLayoutTabInput, TAB_RENAME_CAPABILITY_ID,
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::workspace::{LayoutTabTarget, TAB_CREATE_CAPABILITY_ID, switch_layout};
use quantick_session::tab_shell::TabShell;
use quantick_stores::market_settings;
use quantick_ui_model::layout_dialogs::{Effects, Intent, StripAction};
use quantick_ui_model::layout_ops::LayoutPanes as _;
use quantick_workspace::layout_document::{self, LayoutBook, LayoutError, LayoutId};

use super::{LayoutAdapter, LayoutChrome};
use crate::metrics::instant_now;

/// `layout.tab.create` by name, with the input it decodes.
const CREATE_COMMAND: CommandId<CreateLayoutTabInput> = CommandId::new(TAB_CREATE_CAPABILITY_ID);
/// `layout.tab.rename` by name, with the input it decodes.
const RENAME_COMMAND: CommandId<RenameLayoutTabInput> = CommandId::new(TAB_RENAME_CAPABILITY_ID);

impl<S: TabShell + 'static, C: LayoutChrome<S>> LayoutAdapter<'_, S, C> {
    /// See [`quantick_ui_model::layout_ops::LayoutOps::workspace_starter`].
    pub fn workspace_starter(&mut self, tab: u64, apply: bool) -> Result<(), LayoutError> {
        self.ops().workspace_starter(tab, apply)
    }

    /// Read the layouts file again and put it on every pane — after a
    /// workspace import replaced the file under the running app. Every pane
    /// reopens on the layout the imported workspace named for it, else the
    /// book's default.
    ///
    /// `imported` names the stores the import wrote. A bundle from before
    /// layouts existed carries an `indicators` section and no `layouts`
    /// section; reading the cockpit's own layouts file back would show the
    /// cockpit's indicators under a toast saying the bundle's were restored,
    /// so that case migrates the imported set into "Layout 1" instead —
    /// the same migration a launch performs. `legacy` is where this run keeps
    /// the indicator state file such a bundle restored.
    pub fn reload_layouts(&mut self, imported: &[&str], legacy: &Path) {
        // An import that brings no market store lands on this one, edits included.
        self.persist_changed_drawings(instant_now());
        self.indicator_layout().clear_all();
        for tab in self.tabs.iter_mut() {
            for pane in tab.panes_mut() {
                pane.drawings.take_all();
                pane.layout.drawings_key = None;
                pane.layout.drawings_source = None;
                let opening = pane.layout_id();
                pane.request_opening_layout(opening);
                pane.layout.view = quantick_workspace::session::LayoutView::default();
            }
        }
        // The files are read again: nothing may still be on its way to them.
        self.store.finish_writes();
        let migrate_imported_indicators =
            imported.contains(&"indicators") && !imported.contains(&"layouts");
        let (mut book, blocked) = if migrate_imported_indicators {
            let set = quantick_stores::indicator_state::load(legacy);
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "LAYOUTS_MIGRATED",
                indicators = set.len(),
                action = "imported_indicator_state_moved_into_layout_1",
                "the imported bundle predates layouts; its indicator set became Layout 1"
            );
            (LayoutBook::starter(set), false)
        } else {
            quantick_stores::layouts::load_or_starter(self.store.path(), legacy)
        };
        let layouts_path = self.store.path().to_owned();
        let market_kept_back = market_settings::reload(
            self.store.market_mut(),
            imported.contains(&"market_settings"),
            &layouts_path,
            &mut book,
        );
        self.store.set_book(book);
        self.store.set_blocked(blocked || market_kept_back);
        self.chrome.layout_dialog(Intent::Reload);
        self.ops().seed_new();
        // Last, after the seeding, and `LayoutStore::settle` says why.
        self.store
            .settle(migrate_imported_indicators, instant_now());
    }

    /// Open the rename box on `id`, seeded with its current name.
    pub fn begin_layout_rename(&mut self, id: LayoutId) {
        let (tab, pane) = self.focused_at();
        self.begin_layout_rename_at(tab, pane, id);
    }

    /// Open one pane footer's rename box on `id`.
    fn begin_layout_rename_at(&mut self, tab: u64, pane: PaneSide, id: LayoutId) {
        if self.pane_is_real(tab, pane)
            && let Some(layout) = self.layout_book().get(id)
        {
            let name = layout.name.clone();
            let intent = Intent::BeginRename {
                tab,
                pane,
                layout: id,
                name,
            };
            self.chrome.layout_dialog(intent);
        }
    }

    /// One door for the strip, the menu and the keyboard's rename box.
    /// Answers the call the caller runs as the trader's hand, if any.
    #[must_use = "a switch and a create are calls the caller runs"]
    pub fn apply_strip_action(&mut self, action: StripAction) -> Option<Invoke> {
        let (tab, pane) = self.focused_at();
        self.apply_strip_action_at(tab, pane, action)
    }

    /// Apply what one frame's strips asked, dialogs first: the calls the
    /// caller runs as the trader's hand, in that order.
    #[must_use = "these are calls the caller runs"]
    pub fn settle_strips(
        &mut self,
        effects: Vec<Effects>,
        actions: Vec<(u64, PaneSide, StripAction)>,
    ) -> Vec<Invoke> {
        let mut calls = Vec::new();
        for effect in effects {
            calls.extend(self.apply_dialog_effect(effect));
        }
        for (tab, pane, action) in actions {
            calls.extend(self.apply_strip_action_at(tab, pane, action));
        }
        calls
    }

    /// Apply an action from the pane-local strip that produced it. A switch
    /// and a create focus that pane and are answered as the call that lands
    /// on it, and a committed name as the rename; opening the rename box and
    /// the delete prompt are the dialogs' own.
    #[must_use = "a switch and a create are calls the caller runs"]
    pub fn apply_strip_action_at(
        &mut self,
        tab: u64,
        pane: PaneSide,
        action: StripAction,
    ) -> Option<Invoke> {
        if !self.pane_is_real(tab, pane) {
            self.note_workspace(LayoutError::Unknown.to_string());
            return None;
        }
        if let Some(tab) = self.tabs.by_id_mut(tab) {
            tab.focus = pane;
        }
        match action {
            StripAction::Switch(id) if self.layout_book().on_strip(id).is_none() => {
                self.note_workspace(LayoutError::Unknown.to_string());
            }
            StripAction::Switch(id) => return Some(switch_layout(id.0)),
            StripAction::Create => {
                return Some(Invoke::new(
                    CREATE_COMMAND,
                    &CreateLayoutTabInput::default(),
                ));
            }
            StripAction::BeginRename(id) => self.begin_layout_rename_at(tab, pane, id),
            StripAction::CommitRename(id, name) => {
                let effect = (self.chrome).layout_dialog(Intent::Commit { layout: id, name });
                return self.apply_dialog_effect(effect);
            }
            StripAction::CancelRename => {
                self.chrome.layout_dialog(Intent::CancelRename);
            }
            StripAction::Delete(id) => {
                let exists = self.layout_book().get(id).is_some();
                let intent = Intent::RequestDelete { layout: id, exists };
                self.chrome.layout_dialog(intent);
            }
        }
        None
    }

    /// The confirmed half of a delete: what the dialog's Delete button does.
    pub fn confirm_layout_delete(&mut self) {
        let effect = self.chrome.layout_dialog(Intent::AnswerDelete(true));
        // A delete has no call.
        _ = self.apply_dialog_effect(effect);
    }

    /// Carry out what the layout dialogs asked; a refusal is told to the
    /// trader. A name is answered as the call the caller runs as the trader's
    /// hand, a blank one as none.
    #[must_use = "a rename is a call the caller runs"]
    pub fn apply_dialog_effect(&mut self, effect: Effects) -> Option<Invoke> {
        match effect {
            Effects::None => {}
            Effects::Focus { tab, pane } => {
                if let Some(tab) = self.tabs.by_id_mut(tab) {
                    tab.focus = pane;
                }
            }
            Effects::Rename {
                layout,
                name,
                target,
            } => {
                if let Some((tab, pane)) = target {
                    _ = self.apply_dialog_effect(Effects::Focus { tab, pane });
                }
                layout_document::clean_name(&name)?;
                if self.layout_book().on_strip(layout).is_none() {
                    self.note_workspace(LayoutError::Unknown.to_string());
                    return None;
                }
                let input = RenameLayoutTabInput {
                    target: LayoutTabTarget {
                        layout_id: Some(WireU64::new(layout.0)),
                        name: None,
                    },
                    new_name: name,
                };
                return Some(Invoke::new(RENAME_COMMAND, &input));
            }
            Effects::Delete(id) => {
                if let Err(error) = self.delete_layout(id) {
                    self.note_workspace(error.to_string());
                }
            }
        }
        None
    }
}
