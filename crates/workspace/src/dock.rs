//! The right dock before anything draws it: which tab is open, how wide each is,
//! and the stable words each goes by.

use crate::arrangement_document::SavedDockTab;

/// Narrowest dock body the model allows.
pub const DOCK_MIN_WIDTH: f32 = 280.0;
/// Widest dock body the model allows.
pub const DOCK_MAX_WIDTH: f32 = 360.0;

/// One dock tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockTab {
    /// The replay session: what is playing, and the browser entry.
    Session,
    /// Paper trading: simulated position, order entry, pending orders.
    Trading,
    /// The trade ledger: closed broker and simulator trades.
    Trades,
    /// Every armed strategy instance, grouped by asset.
    Strategies,
    /// The panel a plugin draws; on the strip while one has a screen.
    Plugins,
}

impl DockTab {
    /// Every tab, in strip order.
    pub const ALL: [Self; 5] = [
        Self::Session,
        Self::Trading,
        Self::Trades,
        Self::Strategies,
        Self::Plugins,
    ];

    /// The tab a saved name opens: an old file's L2 or Bubbles is no tab any more.
    #[must_use]
    pub const fn from_saved(tab: SavedDockTab) -> Option<Self> {
        match tab {
            SavedDockTab::L2 | SavedDockTab::Bubbles => None,
            SavedDockTab::Session => Some(Self::Session),
            SavedDockTab::Trading => Some(Self::Trading),
            SavedDockTab::Trades => Some(Self::Trades),
            SavedDockTab::Strategies => Some(Self::Strategies),
        }
    }

    /// What a saved file calls this tab. The plugin panel is not saved, so an
    /// older quantick still reads the file.
    #[must_use]
    pub const fn saved(self) -> Option<SavedDockTab> {
        match self {
            Self::Session => Some(SavedDockTab::Session),
            Self::Trading => Some(SavedDockTab::Trading),
            Self::Trades => Some(SavedDockTab::Trades),
            Self::Strategies => Some(SavedDockTab::Strategies),
            Self::Plugins => None,
        }
    }

    /// The stable wire name, for the places that name a tab rather than draw
    /// it. Never the title: that is prose a reader sees, and rewording it must
    /// not move an operator's ground.
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Trading => "trading",
            Self::Trades => "trades",
            Self::Strategies => "strategies",
            Self::Plugins => "plugins",
        }
    }

    /// Header title inside the body.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Session => "SESSION",
            Self::Trading => "Paper trading · SIM",
            Self::Trades => "TRADES",
            Self::Strategies => "STRATEGIES",
            Self::Plugins => "PLUGINS",
        }
    }

    /// Strip tooltip.
    #[must_use]
    pub const fn hover_text(self) -> &'static str {
        match self {
            Self::Session => "Market replay session",
            Self::Trading => "Paper trading — simulated orders, position and history",
            Self::Trades => "Closed broker and simulator trades, current and saved",
            Self::Strategies => "Armed strategies by asset: pause, remove or open one",
            Self::Plugins => "Plugin panel",
        }
    }

    /// This tab's slot in the per-tab width memory.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// One of the Trading panel's rows that open on a press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketSection {
    /// Risk per trade and the instrument's money.
    Risk,
    /// Aiming and placing an order from the chart with a key held.
    ChartClicks,
    /// The figure the readouts lead with, and the trades folder.
    DisplayFiles,
}

impl TicketSection {
    /// Every section, in panel order.
    pub const ALL: [Self; 3] = [Self::Risk, Self::ChartClicks, Self::DisplayFiles];

    /// The words on the row.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Risk => "Risk per trade",
            Self::ChartClicks => "Chart click trading",
            Self::DisplayFiles => "Display and files",
        }
    }

    /// The stable wire name, as [`DockTab::id`].
    #[must_use]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Risk => "risk",
            Self::ChartClicks => "chart_clicks",
            Self::DisplayFiles => "display_files",
        }
    }
}

/// Which of the Trading panel's rows are open. Not saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TicketSections([bool; TicketSection::ALL.len()]);

impl TicketSections {
    #[must_use]
    pub const fn is_open(self, section: TicketSection) -> bool {
        self.0[section as usize]
    }

    /// A press on the row.
    pub const fn toggle(&mut self, section: TicketSection) {
        self.0[section as usize] = !self.0[section as usize];
    }

    /// Open `section`, or close every row when none is named.
    pub const fn show(&mut self, section: Option<TicketSection>) {
        match section {
            Some(section) => self.0[section as usize] = true,
            None => self.0 = [false; TicketSection::ALL.len()],
        }
    }
}

/// The dock's chrome state. Hidden, collapsed to the strip, or open on one
/// tab; body width is remembered per tab.
#[derive(Debug)]
pub struct Dock {
    visible: bool,
    active: Option<DockTab>,
    widths: [f32; DockTab::ALL.len()],
}

impl Default for Dock {
    fn default() -> Self {
        Self::new()
    }
}

impl Dock {
    /// A visible dock, collapsed to its tab strip.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            visible: true,
            active: None,
            // Opening widths per tab, ordered as [`DockTab::ALL`]: the Session
            // tab carries the fewest controls.
            widths: [300.0, 320.0, 320.0, 320.0, 320.0],
        }
    }

    /// Whether any part of the dock (strip included) is on screen.
    #[must_use]
    pub const fn visible(&self) -> bool {
        self.visible
    }

    /// Show/hide the whole dock — the toolbar PANELS button and `Ctrl+Shift+B`.
    pub const fn toggle_visible(&mut self) {
        self.visible = !self.visible;
    }

    /// The open tab, or `None` while the dock is collapsed to its strip.
    /// A collapsed dock is a state in its own right, not an absence.
    #[must_use]
    pub const fn tab(&self) -> Option<DockTab> {
        self.active
    }

    /// Restore the dock exactly as a workspace recorded it: shown or hidden,
    /// with `tab` open or collapsed to the strip.
    ///
    /// Deliberately not [`Self::open_tab`] — that one *reveals* the dock, so
    /// it could never restore "hidden, with Trading last open", which is a
    /// cockpit a trader can arrange and would expect back.
    pub const fn restore(&mut self, visible: bool, tab: Option<DockTab>) {
        self.visible = visible;
        self.active = tab;
    }

    /// Open `tab`, revealing the dock if it was hidden. Never touches the
    /// layer the tab configures.
    pub const fn open_tab(&mut self, tab: DockTab) {
        self.visible = true;
        self.active = Some(tab);
    }

    /// Collapse to the strip, keeping the dock on screen.
    pub const fn collapse(&mut self) {
        self.active = None;
    }

    /// A strip click: the active tab collapses the body, any other opens it.
    pub fn select(&mut self, tab: DockTab) {
        self.active = if self.active == Some(tab) {
            None
        } else {
            Some(tab)
        };
    }

    /// The body width remembered for `tab`.
    #[must_use]
    pub const fn width(&self, tab: DockTab) -> f32 {
        self.widths[tab.index()]
    }

    /// Remember `width` for `tab`, clamped to the model's range.
    pub fn remember_width(&mut self, tab: DockTab, width: f32) {
        self.widths[tab.index()] = width.clamp(DOCK_MIN_WIDTH, DOCK_MAX_WIDTH);
    }
}

#[cfg(test)]
#[path = "dock_tests.rs"]
mod dock_tests;
