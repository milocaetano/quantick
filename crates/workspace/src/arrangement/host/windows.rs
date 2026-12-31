//! Bind presentation decisions to the arrangement's retained runtime store.
use super::{Arrangement, Command, Entries, TabRuntime};
use crate::arrangement::{
    TabId,
    windows::{TabDrag, TabWindows, TransferResult, TransferTarget, WindowError, WindowId},
};
use crate::invariant::Invariant;

impl<R> Arrangement<R> {
    /// The ids of every presented runtime, the strip's first.
    pub fn iter_presented_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.windows
            .windows()
            .iter()
            .flat_map(|window| self.window_indices(window.id))
            .map(|index| self.id_at(index))
    }

    pub fn captured_active_index(&self) -> usize {
        let selected = self
            .windows
            .window(self.windows.focused())
            .invariant("focused window")
            .selected();
        self.windows
            .windows()
            .iter()
            .flat_map(|window| window.tabs())
            .position(|id| *id == selected)
            .invariant("saved selected tab")
    }

    pub const fn windows(&self) -> &TabWindows {
        &self.windows
    }

    /// Physical runtime indices in the strip order of one native window.
    pub fn window_indices(&self, window: WindowId) -> impl Iterator<Item = usize> + '_ {
        self.windows
            .window(window)
            .into_iter()
            .flat_map(|window| window.tabs())
            .map(|tab| {
                self.position(tab.0)
                    .invariant("presentation references an owned runtime")
            })
    }

    /// The runtime of `id` while its own window has it in front, whichever
    /// window is being presented.
    pub fn shown(&self, id: u64) -> Option<&R> {
        (self.windows.windows().iter())
            .any(|window| window.selected() == TabId(id))
            .then(|| self.by_id(id))?
    }

    /// The tab ids of the presented window, in strip order.
    pub fn presented_window_ids(&self) -> Vec<u64> {
        self.windows
            .window(self.windows.presented())
            .into_iter()
            .flat_map(|window| window.tabs())
            .map(|tab| tab.0)
            .collect()
    }

    pub fn presented_index(&self) -> usize {
        let window = self
            .windows
            .window(self.windows.presented())
            .invariant("live presentation");
        window
            .tabs()
            .iter()
            .position(|tab| *tab == window.selected())
            .invariant("selected window tab")
    }

    pub fn focus_window(&mut self, window: WindowId) -> Result<(), WindowError> {
        self.windows.focus(window)
    }
}

impl<R: TabRuntime> Arrangement<R> {
    pub fn present_window(&mut self, window: WindowId) -> Result<(), WindowError> {
        self.windows.present(window)?;
        self.align_presented_selection()?;
        Ok(())
    }

    pub fn transfer_tab(
        &mut self,
        tab: TabId,
        target: TransferTarget,
        position: usize,
    ) -> Result<TransferResult, WindowError> {
        let result = self.windows.transfer(tab, target, position)?;
        self.align_presented_selection()?;
        Ok(result)
    }

    pub fn commit_tab_drag(
        &mut self,
        drag: TabDrag,
        target: TransferTarget,
        position: usize,
    ) -> Result<TransferResult, WindowError> {
        let result = self.windows.commit_drag(drag, target, position)?;
        self.align_presented_selection()?;
        Ok(result)
    }

    /// Put restored tabs back into their windows: `saved` numbers the window
    /// of each tab in order, and `active` is the tab to leave in front. The
    /// lowest number stays where the tabs are; numbers are not kept. A desk
    /// already split over windows keeps them.
    pub fn restore_windows(&mut self, saved: &[Option<u64>], active: usize) {
        if self.windows.windows().len() != 1 {
            return;
        }
        let tabs: Vec<TabId> = self.iter_presented_ids().map(TabId).collect();
        let main = saved.iter().min();
        let mut opened = std::collections::BTreeMap::new();
        for (tab, number) in tabs.iter().zip(saved) {
            if Some(number) == main {
                continue;
            }
            let (target, position) = match opened.get(number) {
                Some(&window) => {
                    let held = self.window_indices(window).count();
                    (TransferTarget::Window(window), held)
                }
                None => (TransferTarget::NewWindow, 0),
            };
            let moved = self.transfer_tab(*tab, target, position);
            opened.insert(number, moved.invariant("a restored tab moves").destination);
        }
        if let Some(&tab) = tabs.get(active)
            && let Some(window) = self.windows.owner(tab)
        {
            self.select(self.position(tab.0).invariant("restored tab"));
            self.focus_window(window).invariant("its own window");
        }
    }

    pub fn close_window(&mut self, window: WindowId) -> Result<Option<WindowId>, WindowError> {
        let destination = self.windows.close_window(window)?;
        self.align_presented_selection()?;
        Ok(destination)
    }

    pub(super) fn align_presented_selection(&mut self) -> Result<(), WindowError> {
        let tab = self.windows.present(self.windows.presented())?;
        let index = self.position(tab.0).ok_or(WindowError::MissingTab)?;
        if self.lifecycle.active_index() != index {
            let plan = self
                .lifecycle
                .plan(Command::Select(index), &Entries(&self.runtimes))
                .map_err(|_| WindowError::MissingTab)?;
            self.lifecycle
                .commit(plan, &Entries(&self.runtimes))
                .map_err(|_| WindowError::MissingTab)?;
        }
        Ok(())
    }
}
