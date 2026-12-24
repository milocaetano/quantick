//! A book a test holds, lent to a call as the window lends its own.

use quantick_engine::bar_registry::BarConfiguration;
use quantick_session::workspace_menu::WorkspaceMenuState;
use quantick_stores::workspaces::{WorkspaceBook, WorkspaceBookStore, WorkspaceRecipe};

use super::super::{PersistError, WorkspaceOwner, Workspaces};
use crate::lend::Lend;
use crate::owner_fault::OwnerFault;
use crate::tabs::TabDirectory;

/// The test's owner, borrowed for the calls it runs.
pub(in crate::workspace_book) struct Held<'o, O: ?Sized>(pub &'o mut O);

impl<O: WorkspaceOwner + ?Sized> Lend<Workspaces> for Held<'_, O> {
    fn lend(&mut self) -> Option<Box<dyn WorkspaceOwner + '_>> {
        Some(Box::new(Held(&mut *self.0)))
    }
}

impl<O: TabDirectory + ?Sized> TabDirectory for Held<'_, O> {
    fn active_tab_index(&self) -> usize {
        self.0.active_tab_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.0.tab_position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.0.tab_id_at(index)
    }
}

impl<O: WorkspaceOwner + ?Sized> WorkspaceOwner for Held<'_, O> {
    fn workspace_store(&mut self) -> Option<&mut WorkspaceBookStore> {
        self.0.workspace_store()
    }
    fn workspace_store_ref(&self) -> Option<&WorkspaceBookStore> {
        self.0.workspace_store_ref()
    }
    fn workspace_book(&mut self) -> Option<&mut WorkspaceBook> {
        self.0.workspace_book()
    }
    fn persist_workspace_book(&mut self) -> Result<(), PersistError> {
        self.0.persist_workspace_book()
    }
    fn show_tab_recipe(&mut self, tab: u64, recipe: &WorkspaceRecipe, told: bool) {
        self.0.show_tab_recipe(tab, recipe, told);
    }
    fn follow_workspace_owner(&mut self, tab: u64) {
        self.0.follow_workspace_owner(tab);
    }
    fn creation_layout(&mut self, tab: u64, apply: bool) -> Result<(), OwnerFault> {
        self.0.creation_layout(tab, apply)
    }
    fn focused_bar_spec(&self, tab: u64) -> Option<BarConfiguration> {
        self.0.focused_bar_spec(tab)
    }
    fn workspace_book_ref(&self) -> Option<&WorkspaceBook> {
        self.0.workspace_book_ref()
    }
    fn persist_workspace_layouts(&mut self) -> Result<bool, PersistError> {
        self.0.persist_workspace_layouts()
    }
    fn tab_symbols(&self, tabs: &[u64]) -> Vec<String> {
        self.0.tab_symbols(tabs)
    }
    fn persist_workspace_autosave(&mut self, on: bool) -> Result<(), PersistError> {
        self.0.persist_workspace_autosave(on)
    }
    fn workspace_menu(&mut self) -> Option<(&mut WorkspaceMenuState, bool)> {
        self.0.workspace_menu()
    }
    fn tab_leave_block(&self, tab: u64) -> Option<String> {
        self.0.tab_leave_block(tab)
    }
    fn close_market_tab(&mut self, tab: u64, close: bool) -> bool {
        self.0.close_market_tab(tab, close)
    }
}
