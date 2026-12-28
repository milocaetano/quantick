//! The window chrome's own state, declared and built here.
//!
//! Not a surface and not a host: no one of the modules that read and write
//! these fields owns enough of the group to be its home. So the group lives
//! where nothing else does, and every module reaches it by the same path.

use eframe::egui;

/// The window chrome's transient state: where a control was last drawn,
/// which picker is open, and what the frame has not told the workspace yet.
///
/// The rectangles are published by the draw that paints them and read by the
/// hook that clicks them, the pickers live exactly as long as they are open,
/// and the window's own size and surface probe are read once each. What they
/// share is that none of it is chart state and none of it outlives the frame
/// that is drawing, except to reach the workspace on the frame after.
pub(super) struct ChromeState {
    pub(super) title_bar: super::title_bar::TitleBarState,
    /// Every scenario hook an agent drives this window by, captured once at
    /// launch and named. See [`crate::harness`] for what belongs here and why
    /// the trunk asks it rather than holding its flags. Exists only with the
    /// scenario harness (or under test).
    #[cfg(any(feature = "harness", test))]
    pub(super) harness: crate::harness::Harness,
    /// Ordinary startup window command, consumed on the first frame.
    #[cfg(any(feature = "harness", test))]
    pub(super) window_startup: crate::launch::window::WindowStartupState,
    /// Saved override for recording deal counters; `None` follows feed config.
    pub(super) record_deals: Option<bool>,
    /// Where the status word, the popup's door, and the tape cell's Reconnect
    /// were drawn: written as part of drawing them, so the scene says what is
    /// *painted*. The word has no capability behind it, so its rectangle is the
    /// only way an operator reaches it.
    pub(super) feed_drawn: quantick_ui_model::feed_notice::Drawn<egui::Rect>,
    /// The toolbar's + and its ADD TO CANVAS menu.
    pub(super) add_menu: crate::add_widget::AddMenu,
    /// Where the capsule's parts were drawn last frame.
    pub(super) capsule: crate::toolbar::capsule::CapsuleRects,
    /// The toolbar's controls as last drawn, for the observer scene.
    pub(crate) toolbar_controls: Vec<crate::toolbar::DrawnControl>,
    /// The `⋮` window menu and the windows it opens.
    pub(super) window_menu: super::menu_bar::WindowMenuState,
    /// Where the toolbar's history caret is, published by the draw. `None`
    /// while the menu is unreachable — a feed that pages nothing has no menu
    /// to open, and a hook must photograph that rather than force it.
    pub(super) history_menu_rect: Option<egui::Rect>,
    /// The Discipline window's draft, while the window is up.
    pub(super) discipline: Option<quantick_ui_model::discipline::RulesForm>,
    /// Why the last Restore of the lock's rules was refused.
    pub(super) restore_refused: Option<String>,
    /// The windows asked open, until each one's painter takes its ask.
    pub(super) windows: std::collections::BTreeSet<&'static str>,
    /// The window this app is drawing into, kept so the health summary can
    /// report the client area the platform believes it has — see
    /// [`quantick_platform::ClientProbe`] for why that number is worth logging, and for
    /// the defect it was measured chasing.
    pub(super) surface: Option<quantick_platform::ClientProbe>,
}

impl ChromeState {
    /// The chrome a window opens with. The scenario hooks are captured here,
    /// at the point of construction they always were.
    #[cfg_attr(not(any(feature = "harness", test)), allow(unused_variables))]
    pub(super) fn new(launch: &mut super::AppLaunch) -> Self {
        Self {
            title_bar: Default::default(),
            #[cfg(any(feature = "harness", test))]
            harness: crate::harness::Harness::capture(&launch.scenario),
            #[cfg(any(feature = "harness", test))]
            window_startup: std::mem::take(&mut launch.window),
            record_deals: None,
            feed_drawn: Default::default(),
            add_menu: Default::default(),
            capsule: Default::default(),
            toolbar_controls: Vec::new(),
            window_menu: Default::default(),
            history_menu_rect: None,
            discipline: None,
            restore_refused: None,
            windows: Default::default(),
            surface: None,
        }
    }
}

pub(in crate::app) mod capsule;
pub(in crate::app) mod discipline_window;
pub(in crate::app) mod toolbar;

pub(in crate::app) mod menu_bar;
pub(in crate::app) mod settings;
