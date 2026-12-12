//! Native window menu geometry and settings/dialog host state.
use eframe::egui;
use quantick_control_handlers::workspace_book::cell_menu::{CellMenuCache, CellRow};

/// The button the menu hangs from. Both open the same menu; the door only
/// decides where it drops and which way its submenus open.
pub(in crate::app) use quantick_ui_model::chrome_menu_bar::Door as MenuDoor;

/// Whether the menu is up, and which submenus are open along the way.
#[derive(Default)]
pub(in crate::app) struct WindowMenuState {
    pub(in crate::app) open: bool,
    pub(in crate::app) viewport: Option<egui::ViewportId>,
    /// The button the open menu hangs from.
    door: MenuDoor,
    /// Where the toolbar's `≡` was drawn last frame, on the window it is on.
    pub(in crate::app) toolbar_door: Option<egui::Rect>,
    /// The window Settings and Help opened on, apart from the menu's own.
    pub(in crate::app) windows_viewport: Option<egui::ViewportId>,
    /// The help page on screen, a window of the table.
    pub(in crate::app) help: Option<&'static quantick_control_handlers::wire::windows::Window>,
    /// The chip's menu, the armed delete and the name dialog.
    pub(in crate::app) tab_workspace: quantick_session::workspace_menu::WorkspaceMenuState,
    pub(in crate::app) cell_rows: Vec<(CellRow, egui::Rect)>,
    pub(in crate::app) dialog_rows: Vec<(CellRow, egui::Rect)>,
    pub(in crate::app) cell_cache: CellMenuCache,
    pub(in crate::app) keyboard: bool,
}

impl WindowMenuState {
    pub(in crate::app) fn open_from_toolbar(&mut self) -> bool {
        let viewport = egui::ViewportId::ROOT;
        if !self.opened_from(viewport, MenuDoor::Toolbar) {
            if self.is_open_on(viewport) {
                self.toggle(viewport, false);
            }
            self.toggle_from(viewport, MenuDoor::Toolbar, true);
        }
        self.opened_from(viewport, MenuDoor::Toolbar)
    }

    /// Open or close the menu on this window. Opened from the keyboard, its first
    /// row is ready for the keys; opened by the mouse, no row wears a focus ring.
    pub(in crate::app) fn toggle(&mut self, viewport: egui::ViewportId, by_keyboard: bool) {
        self.toggle_from(viewport, MenuDoor::Kebab, by_keyboard);
    }

    /// [`Self::toggle`], hanging the menu from `door`.
    pub(in crate::app) fn toggle_from(
        &mut self,
        viewport: egui::ViewportId,
        door: MenuDoor,
        by_keyboard: bool,
    ) {
        // Open on another window, this press still opens it here.
        let open = !self.is_open_on(viewport);
        self.close();
        self.open = open;
        self.viewport = Some(viewport);
        self.door = door;
        self.keyboard = open && by_keyboard;
    }

    /// Whether the menu is up on this window and hangs from `door`.
    pub(in crate::app) fn opened_from(&self, viewport: egui::ViewportId, door: MenuDoor) -> bool {
        self.is_open_on(viewport) && self.door == door
    }

    /// The button the menu hangs from.
    pub(in crate::app) const fn door(&self) -> MenuDoor {
        self.door
    }

    pub(in crate::app) fn is_open_on(&self, viewport: egui::ViewportId) -> bool {
        self.open && self.viewport == Some(viewport)
    }

    pub(in crate::app) fn close(&mut self) {
        self.open = false;
        self.keyboard = false;
    }
}
