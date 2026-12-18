//! Chrome-and-layout read view: painted geometry and window-chrome state.

use eframe::egui;
use quantick_engine::civil::TzOffset;
use quantick_ui_model::cell_menu::CellRow;
use quantick_ui_model::dock::State as Dock;

use crate::app::arrangement_host::ArrangementHost;
use crate::style::ChartStyle;
use crate::surfaces::drawing_chrome::DrawingChromeExt as _;
use crate::toolrail::ToolRail;

/// The chrome-and-layout read view: what the window drew around the tab on
/// screen, read as values where the frame published them.
#[derive(Clone, Copy)]
pub(crate) struct ChromeReads<'a> {
    pub(crate) alerts_open: bool,
    tabs: &'a ArrangementHost,
    style: &'a ChartStyle,
    tool_rail: &'a ToolRail,
    dock: &'a Dock,
    tz: TzOffset,
    drawing_chrome: &'a crate::surfaces::drawing_chrome::DrawingChromeSurface,
    drawn: ChromeDrawn,
    pub(super) title_bar: Option<&'a crate::app::title_bar::TitleBarState>,
    pub(super) window_menu: Option<&'a crate::app::menu_bar::WindowMenuState>,
    pub(super) settings: Option<quantick_control_wire::settings_sections::SettingsSection>,
    /// The toolbar's list door, capsule and layout popover, as drawn.
    pub(crate) toolbar: &'a [crate::toolbar::DrawnControl],
    /// The Trading panel's route block, while broker routes are offered.
    pub(crate) route: Option<&'a quantick_paper::route::Sheet>,
}

/// What the last frame published about the window chrome.
#[derive(Clone, Copy, Default)]
pub(crate) struct ChromeDrawn {
    /// Where the feed's offline chip and the tape cell's Reconnect were painted.
    pub(crate) feed_drawn: quantick_ui_model::feed_notice::Drawn<egui::Rect>,
    /// The tab whose chip opened the feed's recovery popup, if any.
    pub(crate) feed_popup_tab: Option<u64>,
    /// Whether a recording opens with the session day before it joined.
    pub(crate) replay_day_before: bool,
}

impl<'a> ChromeReads<'a> {
    pub(crate) fn title_bar(self) -> Option<&'a crate::app::title_bar::TitleBarState> {
        self.title_bar
    }

    /// The section Settings is showing, while it is up.
    pub(crate) fn settings_section(
        self,
    ) -> Option<quantick_control_wire::settings_sections::SettingsSection> {
        self.settings
    }

    /// The workspace cell menu's rows in view, as last drawn.
    pub(crate) fn cell_menu(self) -> impl Iterator<Item = &'a (CellRow, egui::Rect)> {
        (self.window_menu.into_iter())
            .flat_map(|menu| menu.cell_rows.iter().chain(&menu.dialog_rows))
    }

    /// The view over the window's own roots.
    pub(crate) fn new(
        tabs: &'a ArrangementHost,
        style: &'a ChartStyle,
        tool_rail: &'a ToolRail,
        dock: &'a Dock,
        tz: TzOffset,
        drawing_chrome: &'a crate::surfaces::drawing_chrome::DrawingChromeSurface,
        drawn: ChromeDrawn,
    ) -> Self {
        Self {
            tabs,
            style,
            tool_rail,
            dock,
            tz,
            drawing_chrome,
            drawn,
            alerts_open: false,
            title_bar: None,
            window_menu: None,
            settings: None,
            toolbar: &[],
            route: None,
        }
    }

    /// The window's shared chart style, which owns the layers no pane does.
    pub(crate) fn style(self) -> &'a ChartStyle {
        self.style
    }

    /// The drawing tool rail: which tool is armed, and whether it is shown.
    pub(crate) fn tool_rail(self) -> &'a ToolRail {
        self.tool_rail
    }

    /// Where the feed's offline chip and the tape cell's Reconnect were painted.
    pub(crate) fn feed_drawn(self) -> quantick_ui_model::feed_notice::Drawn<egui::Rect> {
        self.drawn.feed_drawn
    }

    /// The word the status bar is painting about the active tab's feed.
    pub(crate) fn feed_word(self) -> Option<&'static str> {
        let tab = &self.tabs[self.tabs.active_index()];
        tab.core
            .connection
            .status_word(quantick_shell_runtime::metrics::wall_clock_ms())
            .map(|word| word.word)
    }

    /// Whether a one-click Reconnect stands outside the popup.
    pub(crate) fn feed_reconnect_offered(self) -> bool {
        let tab = &self.tabs[self.tabs.active_index()];
        let link = tab.core.connection.state().link;
        quantick_control_handlers::connection::reconnect_offered(link, tab.paper.trade_gate())
    }

    /// Whether the recovery popup that chip opens is showing, on the chart
    /// the trader is looking at.
    pub(crate) fn feed_popup_open(self) -> bool {
        self.drawn.feed_popup_tab == Some(self.tabs.active_id())
    }

    /// The right-hand dock: whether it is shown, and which tab is open.
    pub(crate) fn dock(self) -> &'a Dock {
        self.dock
    }

    pub(crate) fn timezone(self) -> TzOffset {
        self.tz
    }

    /// Whether a recording opens with the session day before it joined.
    pub(crate) fn replay_day_before(self) -> bool {
        self.drawn.replay_day_before
    }

    /// All drawing actions in the temporary range's visible action bar.
    pub(crate) fn quick_range_actions(
        self,
    ) -> Option<
        [crate::surfaces::drawing_chrome::QuickRangeControl;
            crate::surfaces::drawing_chrome::QUICK_RANGE_ACTION_COUNT],
    > {
        self.drawing_chrome
            .quick_range_read()
            .controls(self.tabs.id_at(self.tabs.active_index()))
    }
}
