//! The window's harness hook values — parsed once, named, and spent headlessly.
//!
//! A *harness hook* is an environment variable read once at launch that puts
//! the window into a state a hand would otherwise have to click it into: a
//! menu open, a pointer parked over the candles, a drawing half-placed
//! between two clicks, a page of older history asked for. It is how
//! `ui-harness` — and through it its QA pass and `trader-ux-review` — sees the
//! application at all. None of it is state the chart trades on, so the module
//! compiles only with `harness` (or under test).
//!
//! # Contract
//!
//! [`HookValues`] is the owner: [`HookValues::capture`] parses every hook it
//! names from the composition root's [`CapturedInputs`], once, and the host
//! *asks* it through named accessors and one-shot `take_*` / `*_staged` /
//! `spend_*` calls rather than reading fields. Everything here parses strings
//! and counts frames; positions are `[x, y]` arrays. `quantick-ui-egui`'s
//! `harness` module wraps it with the egui input injection alone — the
//! scripted presses and releases that need a `RawInput`.
//!
//! # Why the registry is a typed struct, not a map of strings
//!
//! A `HashMap<String, String>` of raw values would let a hook be added
//! without being named here, which sounds stronger until the host needs the
//! *parsed* thing — a pointer fraction, a settings tab, a campaign ending —
//! and every reader has to re-parse it, differently, at the moment it is
//! needed. That is precisely what this module replaced.
//!
//! # Adding a hook
//!
//! One field on [`HookValues`], one line in [`HookValues::capture`], one
//! accessor and a described row in this file's `declare_hooks!`.
//! A hook that belongs to a surface rather than to the window parses itself
//! beside that surface instead. A window needs no hook of its own:
//! `QUANTICK_WINDOW` opens any row of the windows table.

use quantick_chart::geometry::PixelRect;
use quantick_chart_interaction::scripted_menu::ScriptedMenu;
use quantick_control_wire::windows::{self, WINDOWS, Window};
use quantick_operability::hooks::{Budgeted, CapturedInputs, HookFrame, flag, spend};
use quantick_replay::recorder::RecordingHook;
use quantick_session::window_act::WindowAct;
use quantick_sources::history_reach::CampaignEnd;

use crate::indicator_settings::SettingsTab;

pub mod demo;
pub mod strategy_demo;

/// Horizontal point inside the candle canvas that leaves room for a submenu.
const CONTEXT_MENU_CHART_X_FRACTION: f32 = 1.0 / 6.0;
/// Vertical point that leaves room below for the complete layer inventory.
const CONTEXT_MENU_CHART_Y_FRACTION: f32 = 1.0 / 5.0;

/// Frames the `QUANTICK_LOAD_OLDER` hook waits for a chart worth paging from.
///
/// It cannot fire at startup: paging asks for trades older than the ones on
/// screen, and at launch there are none — the feed would refuse the request as
/// `nothing_charted_yet`. So the hook waits for the first block to land, and
/// gives up rather than hanging a capture run on a bridge that never connects.
/// About ten seconds at 60 fps, which is longer than any bridge takes to say
/// hello and shorter than a person's patience with a frozen window.
pub const LOAD_OLDER_HOOK_FRAMES: u32 = 600;

/// Frames the `QUANTICK_HISTORY_NOTE` hook holds its sentence on screen for.
///
/// A *hold*, not a wait — which is why it is not
/// [`LOAD_OLDER_HOOK_FRAMES`]: that one is sized against how long a bridge
/// takes to say hello, and retuning it for bridge latency must not silently
/// retune how long a capture has to photograph a note.
///
/// Comfortably past `tab::HISTORY_NOTE_LINGER`, so a run that waits out a
/// slow source still finds the sentence up; the note keeps its ordinary
/// linger from the last raise once the hold ends, so even a hooked run
/// photographs a note that expires.
pub const HISTORY_NOTE_HOOK_FRAMES: u32 = 900;

/// Frames the `QUANTICK_LOAD_OLDER_CANDLES` hook has for the *whole* run.
///
/// Much larger than the trade twin's, and for a reason the trade twin does
/// not have: a page of prints is one venue round trip, while a span of
/// candles is several slices of several pages each, and the hook is
/// documented as reaching the old ninety-day default in thirteen of them.
/// Every frame spent waiting for a span costs one tick here, so the budget
/// has to cover the legitimate fetching as well as the hang it exists to
/// bound. About a minute at 60 fps: longer than thirteen spans take against
/// a venue that is answering, and far shorter than a capture run's patience
/// with one that is not.
pub const LOAD_OLDER_CANDLES_HOOK_FRAMES: u32 = 3_600;

/// What `QUANTICK_STRATEGY_DEMO` stages: the armed instance itself, or the
/// arming dialog a screenshot of the form needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrategyDemoMode {
    Armed,
    Popup,
    /// The arming dialog with the **alarm switched on** and its share gate
    /// picked, so every alarm control is on screen at once. The section
    /// folds itself away while the checkbox is clear — which is right for a
    /// trader and useless for a capture — so `popup` alone can never
    /// photograph it.
    AlarmPopup,
    /// The same dialog with the **sound picker dropped open** — the three
    /// headings and the thirty-two names under them. A combo box's list
    /// exists only while it is open, and opening it is a click no scripted
    /// run has a hand for, so the scene asks egui to open it on the frame
    /// the dialog appears.
    AlarmSounds,
    /// An armed instance whose region's drawn span no longer reaches the
    /// next bar — the badge clause telling the trader to stretch it right.
    /// A live tape reaches it only by walking past a hand-drawn right edge,
    /// which is minutes of market no capture can wait for. The instance
    /// stays armed and its alarm stays live: the region holds, it is not
    /// disarmed, so dragging the band forward resumes it with no button.
    EndedBadge,
    /// An instance whose region lost its footing on the series — the badge
    /// clause that says the bot is paused and why. Reached on a real chart
    /// only by a re-cut that strands an anchor, which a scripted run has no
    /// way to provoke on demand.
    PausedBadge,
    /// An **alarm-only** instance armed on the region, carrying a standing
    /// preview mark: the badge that says "this places nothing" and the
    /// provisional label, in one frame. Both are states a real tape reaches
    /// only when a force bar happens to be half-formed, which no capture
    /// can wait for.
    AlarmBadge,
}

impl StrategyDemoMode {
    /// Read one off `QUANTICK_STRATEGY_DEMO`; `None` for anything else, so a
    /// typo stages nothing rather than the wrong scene.
    fn from_token(token: &str) -> Option<Self> {
        match token.trim() {
            "1" | "armed" => Some(Self::Armed),
            "popup" => Some(Self::Popup),
            "alarm" => Some(Self::AlarmPopup),
            "alarm-sounds" => Some(Self::AlarmSounds),
            "alarm-badge" => Some(Self::AlarmBadge),
            "ended-badge" => Some(Self::EndedBadge),
            "paused-badge" => Some(Self::PausedBadge),
            _ => None,
        }
    }
}

/// Which pane a scripted right-click should land on.
///
/// The two panes open different menus, so "open the context menu" is not
/// one instruction — a capture has to say which canvas it is asking about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuPane {
    /// The candles, left of the divider.
    Chart,
    /// The rolling tape, right of it.
    Tape,
    /// The price gutter — the axis's own menu (Inverted chart, and the
    /// compass's price half).
    Axis,
    /// The bottom time strip — the time axis's own menu (the compass's time
    /// half). The candles' segment of it: past the lane divider the strip is
    /// the tape's window and carries no menu.
    Time,
    /// The first expanded non-price indicator band.
    Indicator,
    /// "+ columns" in the time row: the side columns' own list.
    Columns,
}

impl ContextMenuPane {
    /// Read one off `QUANTICK_CONTEXT_MENU`; `None` for anything else, so a
    /// typo opens no menu rather than the wrong one.
    #[must_use]
    pub fn from_env_value(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "chart" | "candles" | "chart-layers" => Some(Self::Chart),
            "tape" | "lane" => Some(Self::Tape),
            "axis" | "scale" => Some(Self::Axis),
            "time" | "clock" => Some(Self::Time),
            "indicator" | "study" => Some(Self::Indicator),
            "columns" => Some(Self::Columns),
            _ => None,
        }
    }
}

/// Which venue-history frame `QUANTICK_VENUE_HISTORY_DEMO` opens on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VenueHistoryDemo {
    /// The finished prefix: the seam divider with no wait behind it.
    Complete,
    /// A run still arriving: prefix installed, loading indicator still up.
    Partial,
}

impl VenueHistoryDemo {
    fn from_token(token: &str) -> Option<Self> {
        match token.trim() {
            "1" => Some(Self::Complete),
            "partial" => Some(Self::Partial),
            _ => None,
        }
    }
}

/// Every window hook value, read once and named.
///
/// [`Default`] — every hook unset, a harness that read no environment — is
/// **gated to test builds**: in production it is indistinguishable at the
/// call site from [`Self::capture`], so a future edit reaching for the
/// shorter name would disarm every hook with no compile error.
#[derive(Debug)]
#[cfg_attr(any(test, feature = "test-support"), derive(Default))]
pub struct HookValues {
    /// `QUANTICK_LAYOUT_PICKER`: a pending request to open the toolbar's
    /// layout popover, held open: `1` as it opens, `pick=<id>` after a pick of
    /// that layout, `focus=<id>` with the keyboard on that cell. Drained by
    /// the frame that honours it, through the picker's own model.
    layout_picker: Option<String>,
    /// `QUANTICK_WINDOW_MENU=toolbar`: hang the window menu from `≡` once.
    window_menu_toolbar: bool,
    /// `QUANTICK_DEAL_RECORDING`: `on`/`off` override the default a tab's
    /// deal recorder opens on; `menu` opens the REC popover once.
    deal_recording: Option<RecordingHook>,
    /// `QUANTICK_BARS_MENU`: open the focused pane's bars menu on the first frame,
    /// once, for a capture of the entries a source cannot offer.
    bars_menu: bool,
    /// `QUANTICK_DISCIPLINE=card`: open the day card, once.
    discipline_card: bool,
    /// `QUANTICK_WINDOW=<id>[,<id>]`: open these windows of the table, once.
    /// `QUANTICK_DISCIPLINE=window` is kept as its alias.
    windows: Vec<WindowAct>,
    /// `QUANTICK_FOOTPRINT_AUTOSTART`, kept rather than applied and forgotten,
    /// so tabs opened later (a replay autostart) get it too.
    footprint: bool,
    /// `QUANTICK_CANDLE_WIDTH`, in pixels per bar, re-applied every frame —
    /// see the app's `apply_scripted_view` for why once at boot is not enough.
    candle_width: Option<f32>,
    /// `QUANTICK_PAN_PX`: a drag on the candles, in pixels, applied every
    /// frame until it lands. Negative pushes the chart left into the
    /// projection margin; positive walks back into history.
    pan_px: Option<f32>,
    /// `QUANTICK_INDICATOR_SETTINGS=1`: open the settings dialog for the first
    /// indicator once its inputs have arrived from the worker. Armed at boot,
    /// fired (and disarmed) by the first frame that can honour it.
    ///
    /// **This and [`Self::settings_autostart`] read the same variable and do
    /// not agree about `=1`**: this one means "the first indicator", while the
    /// index parser below reads `1` as an index and means the *second*. Both
    /// then arm, and the later of the two writes wins, so a run that sets `=1`
    /// with two indicators loaded photographs the second one's dialog while
    /// this line promises the first. That is how the hook behaved before the
    /// hooks were collected and it is left alone here, because collecting the
    /// hooks was not licensed to change what any of them does; the move is
    /// what makes the disagreement visible on two adjacent lines. Reconciling
    /// it is a change to what the hook accepts, and belongs to a change that
    /// says so.
    indicator_settings_dialog: bool,
    /// `QUANTICK_INDICATOR_SETTINGS=<index>[:<tab>]`: which indicator to open
    /// the dialog on, and on which tab, once its view exists. Cleared by the
    /// first open, so a dialog the run then closes stays closed.
    settings_autostart: Option<(usize, SettingsTab)>,
    /// `QUANTICK_INDICATOR_MOUSE_LINE=<index>`: enable the guide once the
    /// named worker-created view exists.
    indicator_mouse_line: Option<usize>,
    /// `QUANTICK_POINTER`: where to park the mouse, as a fraction of the flow
    /// pane's candle area. Re-delivered every frame, because a pointer is a
    /// position the app is *told* about continuously.
    pointer: Option<[f32; 2]>,
    /// `QUANTICK_CONTEXT_MENU`: which pane a scripted run asked to
    /// right-click, until the click lands.
    context_menu: Option<ContextMenuPane>,
    /// Whether `QUANTICK_CONTEXT_MENU=chart-layers` still owes the primary
    /// click that expands the chart-layer submenu after the right-click lands.
    context_menu_layers: bool,
    /// `QUANTICK_MENU`: which menu bar button to press open.
    menu: Option<ScriptedMenu>,
    /// `QUANTICK_VENUE_HISTORY_DEMO`: a venue candle prefix delivered to the
    /// focused tab through the feed's own path, so the seam divider — and,
    /// with `=partial`, a run still arriving — can be photographed from a
    /// fresh launch.
    ///
    /// The seam only exists where venue candles meet bars cut from prints,
    /// which on a live feed means waiting on a real venue for a real quarter
    /// of history. That is not a state a scripted capture can reach, and
    /// "arrived halfway" is not a state it can reach *at all*: it lasts a few
    /// seconds, once, at a moment nothing controls. Consumed once.
    venue_history_demo: Option<VenueHistoryDemo>,
    /// `QUANTICK_STRATEGY_DEMO`: rectangle + armed instance (`1`) or the
    /// arming dialog over it (`popup`), for validation runs. Consumed once
    /// the chart has bars enough, like the drawings demo.
    strategy_demo: Option<StrategyDemoMode>,
    /// `QUANTICK_REPLAY_RESTART_AFTER=<n>`: take the replay transport's own
    /// Restart once the session has closed `n` round trips.
    ///
    /// The one state where a closed-trade mark is asked to paint against a
    /// tape that has not reached its fill: the seek keeps the trades (they
    /// happened) and rebuilds the bars under them. It is reached in the app
    /// by pressing Restart mid-session, which a scripted capture cannot do,
    /// and it is the state the marks used to pile up in. Consumed once.
    replay_restart: Option<usize>,
    /// `QUANTICK_LOAD_OLDER`: pages of older *trades* still owed, and the
    /// frame budget left to wait for a chart to ask from.
    load_older: Option<Budgeted<usize>>,
    /// `QUANTICK_LOAD_OLDER_CANDLES`: spans of older *candles* still owed, and
    /// the frame budget left to wait for a first reply to reach back from. The
    /// trade twin of this is [`Self::load_older`]; they are two records with
    /// two capabilities, so they are two hooks.
    load_older_candles: Option<Budgeted<usize>>,
    /// `QUANTICK_HISTORY_NOTE`: the ending whose sentence the loading lane is
    /// asked to carry, and the frame budget left to hold it up.
    ///
    /// A settled reach speaks only when a real venue really refuses, which is
    /// a market condition and not a setting: on the feeds a validation run can
    /// arrange, the reach either lands its session or the source declares it
    /// cannot page at all and the button never takes a press. Without this the
    /// whole surface is invisible to anything but a bad afternoon.
    history_note: Option<Budgeted<CampaignEnd>>,
}

impl HookValues {
    /// Parse every hook this module owns, once, from the inputs the
    /// composition root captured at launch.
    ///
    /// One read at one moment, rather than a `std::env::var` wherever a value
    /// happens to be wanted: a hook re-read halfway through a frame is a hook
    /// whose meaning depends on when it is asked, which is not something a
    /// capture run can reason about.
    ///
    /// Everything here fails soft. A value that does not parse leaves its hook
    /// unset rather than panicking or guessing, because a validation run that
    /// photographed an invented state and called it a pass is worse than one
    /// that photographed nothing. The two hooks that name something from a
    /// registry — `QUANTICK_HISTORY_NOTE` here, `QUANTICK_HISTORY_REACH` in
    /// the launch scenario — say so out loud in the log instead of failing
    /// silently.
    #[must_use]
    pub fn capture(env: &CapturedInputs) -> Self {
        let read = |name: &str| env.var(name);
        let flag = |name: &str| flag(env, name);
        Self {
            layout_picker: read("QUANTICK_LAYOUT_PICKER")
                .filter(|hook| !["", "0"].contains(&hook.as_str())),
            window_menu_toolbar: read("QUANTICK_WINDOW_MENU").as_deref() == Some("toolbar"),
            deal_recording: RecordingHook::parse(read("QUANTICK_DEAL_RECORDING").as_deref()),
            bars_menu: flag("QUANTICK_BARS_MENU"),
            discipline_card: read("QUANTICK_DISCIPLINE").as_deref() == Some("card"),
            windows: window_hook(
                read("QUANTICK_WINDOW"),
                read("QUANTICK_DISCIPLINE").as_deref(),
                WINDOWS,
            ),
            footprint: flag("QUANTICK_FOOTPRINT_AUTOSTART"),
            candle_width: read("QUANTICK_CANDLE_WIDTH")
                .and_then(|value| value.trim().parse::<f32>().ok()),
            pan_px: read("QUANTICK_PAN_PX")
                .and_then(|value| value.trim().parse::<f32>().ok())
                .filter(|px| px.is_finite()),
            indicator_settings_dialog: read("QUANTICK_INDICATOR_SETTINGS")
                .is_some_and(|value| value == "1"),
            settings_autostart: read("QUANTICK_INDICATOR_SETTINGS")
                .and_then(|value| SettingsTab::hook(&value)),
            indicator_mouse_line: read("QUANTICK_INDICATOR_MOUSE_LINE")
                .and_then(|value| value.trim().parse().ok()),
            pointer: read("QUANTICK_POINTER").and_then(|value| {
                let parsed = parse_pointer_fraction(&value);
                if parsed.is_none() {
                    tracing::warn!(
                        target: "quantick",
                        value = %value,
                        "POINTER_HOOK_REJECTED: expected <fx>,<fy> with both in 0..=1"
                    );
                }
                parsed
            }),
            context_menu: read("QUANTICK_CONTEXT_MENU")
                .and_then(|value| ContextMenuPane::from_env_value(&value)),
            context_menu_layers: read("QUANTICK_CONTEXT_MENU")
                .is_some_and(|value| context_menu_expands_chart_layers(&value)),
            menu: read("QUANTICK_MENU").and_then(|value| ScriptedMenu::from_token(value.trim())),
            venue_history_demo: read("QUANTICK_VENUE_HISTORY_DEMO")
                .and_then(|value| VenueHistoryDemo::from_token(&value)),
            strategy_demo: read("QUANTICK_STRATEGY_DEMO")
                .and_then(|value| StrategyDemoMode::from_token(&value)),
            // The replay seek, scripted: restart the recording once the
            // session has closed this many round trips. Zero is refused with
            // everything else that does not parse — a restart before any trade
            // closed photographs nothing this hook exists to show.
            replay_restart: positive(read("QUANTICK_REPLAY_RESTART_AFTER")),
            // Pages of older trades fetched at launch — the "+ older" button
            // pressed, without a hand. The button's whole point is what it
            // does *after* the click, and the bars it prepends are the
            // surface: a capture that can only photograph the enabled button
            // proves the affordance exists and nothing about whether it works.
            load_older: positive(read("QUANTICK_LOAD_OLDER")).map(|owed| Budgeted {
                owed,
                frames: LOAD_OLDER_HOOK_FRAMES,
            }),
            // The same door onto the candle reach. A chart opens on one week
            // and the quarter is asked for a week at a time, so "what does a
            // deep chart look like" is a state no capture could otherwise
            // reach without a hand on the menu.
            load_older_candles: positive(read("QUANTICK_LOAD_OLDER_CANDLES")).map(|owed| {
                Budgeted {
                    owed,
                    frames: LOAD_OLDER_CANDLES_HOOK_FRAMES,
                }
            }),
            history_note: read("QUANTICK_HISTORY_NOTE").and_then(parse_history_note),
        }
    }

    /// The layout popover's staging this frame, and never again: one shot,
    /// so a trader's click can close it.
    pub fn take_layout_picker(&mut self) -> Option<String> {
        self.layout_picker.take()
    }

    /// Whether the window menu should hang from `≡` this frame, once.
    pub fn take_window_menu_toolbar(&mut self) -> bool {
        std::mem::take(&mut self.window_menu_toolbar)
    }

    /// The recording default the launch imposed, if it imposed one.
    #[must_use]
    pub fn deal_recording_default(&self) -> Option<bool> {
        self.deal_recording
            .and_then(RecordingHook::default_override)
    }

    /// The launch's one-shot request for the focused pane's bars menu.
    pub fn take_bars_menu(&mut self) -> bool {
        std::mem::take(&mut self.bars_menu)
    }

    /// Whether the launch asked for the day card, once.
    pub fn take_discipline_card(&mut self) -> bool {
        std::mem::take(&mut self.discipline_card)
    }

    /// The windows the launch asked open, once.
    pub fn take_windows(&mut self) -> Vec<WindowAct> {
        std::mem::take(&mut self.windows)
    }

    /// Whether the launch asked for the REC popover, once.
    pub fn take_deal_recording_menu(&mut self) -> bool {
        if self.deal_recording == Some(RecordingHook::Menu) {
            self.deal_recording = None;
            true
        } else {
            false
        }
    }

    /// Whether every tab — including one opened later by a replay autostart —
    /// should open with the candle footprint on.
    #[must_use]
    pub fn footprint(&self) -> bool {
        self.footprint
    }

    /// The scripted zoom and pan, re-applied every frame.
    #[must_use]
    pub fn scripted_view(&self) -> (Option<f32>, Option<f32>) {
        (self.candle_width, self.pan_px)
    }

    /// The scripted zoom alone, for the tab-opening path that has no pan to
    /// apply.
    #[must_use]
    pub fn candle_width(&self) -> Option<f32> {
        self.candle_width
    }

    /// Whether the boot hook's deferred half is still waiting for a slot that
    /// can show a dialog.
    #[must_use]
    pub fn wants_indicator_settings_dialog(&self) -> bool {
        self.indicator_settings_dialog
    }

    /// The dialog opened: disarm, so a dialog the run then closes stays
    /// closed.
    pub fn indicator_settings_dialog_opened(&mut self) {
        self.indicator_settings_dialog = false;
    }

    /// Which indicator the settings dialog should open on, and on which tab.
    #[must_use]
    pub fn settings_autostart(&self) -> Option<(usize, SettingsTab)> {
        self.settings_autostart
    }

    /// That dialog opened: disarm, for the same reason.
    pub fn settings_autostart_opened(&mut self) {
        self.settings_autostart = None;
    }

    #[must_use]
    pub fn indicator_mouse_line(&self) -> Option<usize> {
        self.indicator_mouse_line
    }

    pub fn indicator_mouse_line_opened(&mut self) {
        self.indicator_mouse_line = None;
    }

    /// Where the pointer is parked, as a fraction of the flow pane's candle
    /// area. Resolving that into window points needs the pane, so the host
    /// does it.
    #[must_use]
    pub fn pointer(&self) -> Option<[f32; 2]> {
        self.pointer
    }

    /// Which pane still owes a scripted right-click.
    ///
    /// Peeked rather than taken: the divider the click aims at is published by
    /// the draw, so the first frames have no position to click at and the hook
    /// has to stay armed until one appears.
    #[must_use]
    pub fn context_menu(&self) -> Option<ContextMenuPane> {
        self.context_menu
    }

    /// The right-click went out: disarm the pane.
    pub fn context_menu_pressed(&mut self) {
        self.context_menu = None;
    }

    /// Whether the chart-layer submenu still owes its expanding click.
    #[must_use]
    pub fn context_menu_layers_owed(&self) -> bool {
        self.context_menu_layers
    }

    /// The submenu's expanding press went out: disarm.
    pub fn context_menu_layers_pressed(&mut self) {
        self.context_menu_layers = false;
    }

    /// The scripted menu path's next target, once egui has finished placing
    /// the popup it sits in; `None` while waiting or when no path is armed.
    pub fn scripted_menu_ready(&mut self) -> Option<ScriptedMenu> {
        self.menu.as_mut().and_then(ScriptedMenu::ready)
    }

    /// `step`'s press went out: advance the path to its next target.
    pub fn scripted_menu_pressed(&mut self, step: ScriptedMenu) {
        self.menu = step.next();
    }

    /// Which venue-history frame to stage, if one was asked for.
    #[must_use]
    pub fn venue_history_demo(&self) -> Option<VenueHistoryDemo> {
        self.venue_history_demo
    }

    /// The prefix was delivered: consumed.
    pub fn venue_history_demo_staged(&mut self) {
        self.venue_history_demo = None;
    }

    /// Which strategy scene to stage, if one was asked for.
    #[must_use]
    pub fn strategy_demo(&self) -> Option<StrategyDemoMode> {
        self.strategy_demo
    }

    /// The rectangle exists: consumed.
    pub fn strategy_demo_staged(&mut self) {
        self.strategy_demo = None;
    }

    /// How many closed round trips the replay restart waits for.
    #[must_use]
    pub fn replay_restart_after(&self) -> Option<usize> {
        self.replay_restart
    }

    /// The transport took the Restart: consumed. Spent only once it did — a
    /// hook that cleared itself on a dropped command would leave the capture
    /// photographing an un-seeked timeline while the harness believed
    /// otherwise.
    pub fn replay_restart_taken(&mut self) {
        self.replay_restart = None;
    }

    /// Pages of older trades still owed.
    #[must_use]
    pub fn load_older_pages(&self) -> Option<usize> {
        self.load_older.map(|hook| hook.owed)
    }

    /// Wait one frame for a chart worth paging from.
    pub fn spend_load_older_frame(&mut self) -> HookFrame {
        spend(&mut self.load_older)
    }

    /// A page actually went out: one fewer owed, and the budget is untouched —
    /// a page delivered is the feature working, not time spent waiting.
    pub fn load_older_page_sent(&mut self) {
        sent_one(&mut self.load_older);
    }

    /// Spans of older candles still owed.
    #[must_use]
    pub fn load_older_candle_spans(&self) -> Option<usize> {
        self.load_older_candles.map(|hook| hook.owed)
    }

    /// Wait one frame — for a first reply to reach back from, for a span still
    /// arriving, or for a command channel with room in it.
    pub fn spend_load_older_candles_frame(&mut self) -> HookFrame {
        spend(&mut self.load_older_candles)
    }

    /// A span's request actually went out: one fewer owed.
    pub fn load_older_candles_span_sent(&mut self) {
        sent_one(&mut self.load_older_candles);
    }

    /// The ending whose sentence is being held up, if one is.
    #[must_use]
    pub fn history_note_ending(&self) -> Option<CampaignEnd> {
        self.history_note.map(|hook| hook.owed)
    }

    /// Hold the sentence for one more frame. When the budget runs out the note
    /// keeps its ordinary linger from the last raise and leaves on its own, so
    /// even a hooked run photographs a note that expires.
    pub fn spend_history_note_frame(&mut self) -> HookFrame {
        spend(&mut self.history_note)
    }
}

/// Arming, for tests: the hooks a test drives directly rather than through the
/// environment, because `set_var` is process-wide and the suite is threaded.
#[cfg(any(test, feature = "test-support"))]
impl HookValues {
    pub fn arm_context_menu(&mut self, pane: ContextMenuPane, layers: bool) {
        self.context_menu = Some(pane);
        self.context_menu_layers = layers;
    }

    pub fn arm_pointer(&mut self, fraction: [f32; 2]) {
        self.pointer = Some(fraction);
    }

    pub fn arm_candle_width(&mut self, px: f32) {
        self.candle_width = Some(px);
    }

    pub fn arm_pan_px(&mut self, px: f32) {
        self.pan_px = Some(px);
    }

    pub fn arm_replay_restart(&mut self, after: usize) {
        self.replay_restart = Some(after);
    }

    pub fn arm_load_older(&mut self, pages: usize, frames: u32) {
        self.load_older = Some(Budgeted {
            owed: pages,
            frames,
        });
    }

    /// Pages still owed and frames still left, so a test can assert on the
    /// budget.
    #[must_use]
    pub fn load_older_remaining(&self) -> Option<(usize, u32)> {
        self.load_older.map(|hook| (hook.owed, hook.frames))
    }

    pub fn arm_settings_autostart(&mut self, index: usize, tab: SettingsTab) {
        self.settings_autostart = Some((index, tab));
    }

    pub fn arm_history_note(&mut self, owed: CampaignEnd, frames: u32) {
        self.history_note = Some(Budgeted { owed, frames });
    }
}

/// A count hook's value: a whole number above zero. Zero is refused with
/// everything else that does not parse — it would ask for nothing.
fn positive(value: Option<String>) -> Option<usize> {
    value
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|count| *count > 0)
}

/// One owed thing went out: one fewer owed on the same budget, or disarmed
/// when it was the last.
fn sent_one(hook: &mut Option<Budgeted<usize>>) {
    *hook = hook.filter(|armed| armed.owed > 1).map(|armed| Budgeted {
        owed: armed.owed - 1,
        ..armed
    });
}

fn context_menu_expands_chart_layers(value: &str) -> bool {
    value.trim().eq_ignore_ascii_case("chart-layers")
}

/// A safe scripted click inside the named canvas segment, the canvas given as
/// its `min` corner and `size`. Chart popups start high and left so their
/// long, right-opening layer submenu fits the window. The tape has no segment
/// without a lane `divider`.
#[must_use]
pub fn context_menu_canvas_position(
    pane: ContextMenuPane,
    min: [f32; 2],
    size: [f32; 2],
    divider: Option<f32>,
) -> Option<[f32; 2]> {
    let [left, top] = min;
    let [width, height] = size;
    let x = match (pane, divider) {
        (ContextMenuPane::Tape, Some(divider)) => (divider + left + width) / 2.0,
        (ContextMenuPane::Tape, None) => return None,
        (_, Some(divider)) => left + (divider - left) * CONTEXT_MENU_CHART_X_FRACTION,
        (_, None) => left + width * CONTEXT_MENU_CHART_X_FRACTION,
    };
    let y = if pane == ContextMenuPane::Chart {
        top + height * CONTEXT_MENU_CHART_Y_FRACTION
    } else {
        top + height / 2.0
    };
    Some([x, y])
}

/// The flow pane's rects as its last draw published them, for the scripted
/// menu hooks: each `None` until that draw.
#[derive(Debug, Clone, Copy, Default)]
pub struct MenuTargets {
    pub price_gutter: Option<PixelRect>,
    pub time_strip: Option<PixelRect>,
    pub indicator_center: Option<[f32; 2]>,
    /// "+ columns" as the draw wrote it.
    pub columns_door: Option<PixelRect>,
    pub chart: Option<PixelRect>,
    pub lane_divider_x: Option<f32>,
}

/// Where a scripted right-click lands to reach `pane`'s menu: on the strip
/// the draw published, never a guess, and `None` before it published one.
#[must_use]
pub fn context_menu_point(pane: ContextMenuPane, at: MenuTargets) -> Option<[f32; 2]> {
    let center = |rect: PixelRect| {
        let (x, y) = (rect.left + rect.right, rect.top + rect.bottom);
        [x / 2.0, y / 2.0]
    };
    match pane {
        ContextMenuPane::Axis => at.price_gutter.map(center),
        ContextMenuPane::Time => at.time_strip.map(center),
        ContextMenuPane::Indicator => at.indicator_center,
        ContextMenuPane::Columns => at.columns_door.map(center),
        ContextMenuPane::Chart | ContextMenuPane::Tape => {
            let chart = at.chart?;
            let (min, size) = ([chart.left, chart.top], [chart.width(), chart.height()]);
            context_menu_canvas_position(pane, min, size, at.lane_divider_x)
        }
    }
}

/// Read a scripted pointer position off `QUANTICK_POINTER`.
///
/// `<fx>,<fy>`, both fractions of the flow pane's *candle* area — `0,0` its
/// top-left corner, `1,1` its bottom-right, `0.99,0.5` out in the projection
/// margin past the newest bar. The flow pane and not the focused one, so this
/// hook and `QUANTICK_CONTEXT_MENU` aim at the same canvas: a capture that
/// opened an axis menu on one pane and parked the mouse on another would be
/// photographing two different charts at once. Fractions rather than pixels
/// because the thing a capture wants to point at is a candle, and the candles'
/// pane moves with the window size, the lane divider and the indicator band: an
/// absolute pair that framed the right bar at one window size frames a
/// different one at the next.
///
/// `None` for anything else — a typo must not silently place the pointer
/// somewhere the author did not ask for.
fn parse_pointer_fraction(value: &str) -> Option<[f32; 2]> {
    let (x, y) = value.trim().split_once(',')?;
    let x: f32 = x.trim().parse().ok()?;
    let y: f32 = y.trim().parse().ok()?;
    ((0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)).then_some([x, y])
}

/// Read the ending `QUANTICK_HISTORY_NOTE` names, and arm the hold.
///
/// Named by the ending's own log token (`nothing_coming_back`,
/// `venue_exhausted`, `page_budget_spent`, …) and resolved through
/// `CampaignEnd::from_action`, so an ending that exists is photographable by
/// name and one that does not yields no note rather than the wrong one.
///
/// Refused out loud, exactly as `QUANTICK_HISTORY_REACH` refuses an unknown
/// reach: a capture run that silently got no note reads the surface as broken,
/// which is the conclusion this branch exists to make impossible.
fn parse_history_note(token: String) -> Option<Budgeted<CampaignEnd>> {
    match CampaignEnd::from_action(&token) {
        Some(end) => Some(Budgeted {
            owed: end,
            frames: HISTORY_NOTE_HOOK_FRAMES,
        }),
        None => {
            tracing::warn!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "HISTORY_NOTE_HOOK_UNKNOWN",
                token = %token,
                accepted = %CampaignEnd::ALL.map(CampaignEnd::action).join(", "),
                action = "no_note_raised",
                "QUANTICK_HISTORY_NOTE names no ending this build has"
            );
            None
        }
    }
}

/// The acts `QUANTICK_WINDOW`'s ids name among `windows`, with
/// `QUANTICK_DISCIPLINE=window` as the Discipline window's alias. An id the
/// table does not hold is refused out loud and opens nothing.
pub fn window_hook(
    window: Option<String>,
    discipline: Option<&str>,
    windows: &[Window],
) -> Vec<WindowAct> {
    let alias = (discipline == Some("window")).then_some(windows::DISCIPLINE);
    let ids = window.unwrap_or_default();
    let named = ids.split(',').map(str::trim).filter(|id| !id.is_empty());
    let open = |id: &str| {
        let act = windows::find(id, windows).map(|window| WindowAct::Open(window.id));
        if act.is_none() {
            tracing::warn!(
                target: "quantick",
                id,
                accepted = %windows::known_ids(windows),
                "QUANTICK_WINDOW names no window this build has"
            );
        }
        act
    };
    named.chain(alias).filter_map(open).collect()
}

quantick_operability::declare_hooks![
    /// `=1`: opens the focused pane's bars menu, including disabled entries
    "QUANTICK_BARS_MENU",
    /// `=<px>`: Scripted **pixels per bar** on the first visible context candle pane beside a
    /// tape-only flow pane; otherwise on flow. Clamped to gesture bounds 1–256. One bar stays one
    /// candle: `1` fits 1600 bars in 1600 px. Default **ladder** LOD, whole px: ≥79 Detailed
    /// (78.3), 39–78 Compact (38.3), 12–38 Profile, 6–11 Marks, <6 Off; `cluster` ≥145 (144.5),
    /// ≥104 sans total (103.8); `*_from_px` move, `detail_scale` multiplies. The 256 px ceiling
    /// reaches the widest style even at maximum `detail_scale`.
    "QUANTICK_CANDLE_WIDTH",
    /// `=axis`: the **price axis's own context menu** (the Inverted chart toggle, and the pointer
    /// compass's price half), via the same scripted right-click path as `chart`/`tape` — the click
    /// lands on the gutter rect the draw published (`price_gutter`), never on a guessed pixel.
    /// `scale` is an alias.
    /// `=time`: the **time axis's own context menu** (the pointer compass's time half), the gutter
    /// menu's twin. Lands on the *candles'* segment of the bottom strip, published as `time_strip`
    /// — past the lane divider the strip is the tape's rolling window and carries no menu. `clock`
    /// is an alias.
    /// `=<chart|chart-layers|tape|indicator>`: opens the named pane's right-click menu through
    /// `raw_input_hook`; `indicator` targets the first non-price pane, and unavailable or unknown
    /// targets open nothing.
    /// `=columns`: the side columns' list, on "+ columns" in the time row.
    "QUANTICK_CONTEXT_MENU",
    /// `=on|off|menu`: a default build takes REC from the feed config. drives the REC control; pair
    /// with `QUANTICK_DEALS_DIR`
    "QUANTICK_DEAL_RECORDING",
    /// `=card|window`: the day card or the Discipline window, once; needs a rule on
    /// (`QUANTICK_TRADING_LOCK`)
    "QUANTICK_DISCIPLINE",
    /// `=1`: candle footprint layer (per-price sell×buy ladder in the candles; detail follows zoom
    /// — pair with `QUANTICK_CANDLE_WIDTH` to reach each level)
    "QUANTICK_FOOTPRINT_AUTOSTART",
    /// `=<ending>`: the **outcome** note of a History run, in the loading lane where the spinner
    /// was. Named by the ending's log token and resolved through `CampaignEnd::from_action`:
    /// `reach_met`, `already_loaded`, `venue_exhausted`, `page_budget_spent`, `print_budget_spent`,
    /// `memory_ceiling`, `nothing_coming_back`, `nothing_charted`, `cancelled`, `request_refused`.
    /// Raised through `Tab::raise_history_note` with the ending's real sentence
    /// (`ReachOutcome::sentence`) from the chart's oldest print, so the picture is the one a real
    /// run gives. Every ending has words: a run never ends silent. An unknown token raises no note
    /// rather than the wrong one
    "QUANTICK_HISTORY_NOTE",
    /// `=<index>[:<tab>]`: the indicator settings dialog open at launch, on the indicator at
    /// `index` among the focused pane's views in add order, and on `inputs` (default) or `style`.
    /// Pair with `QUANTICK_INDICATORS_AUTOSTART=1` — `0:inputs` reaches the EMA's parameters,
    /// `1:style` the CVD pane's per-plot colour and width. Nonsense is refused rather than guessed,
    /// so a typo yields no dialog instead of a capture of the wrong tab. In the app this dialog is
    /// opened by double-clicking the indicator — the legend row, the pane header, a collapsed
    /// pane's strip, or the plotted line itself — none of which a scripted run can perform.
    "QUANTICK_INDICATOR_SETTINGS",
    /// `=<index>`: enables the guide for non-price indicator `index`.
    "QUANTICK_INDICATOR_MOUSE_LINE",
    /// `=1`: **layout picker** held open under the capsule's miniature on the first drawn frame;
    /// `pick=<preset id>` shows it after that pick; `focus=`, `hover=` or `press=<preset id>` puts
    /// that state on that cell. One-shot
    "QUANTICK_LAYOUT_PICKER",
    /// `=<pages>`: the toolbar's History button **pressed** (its main click: the tab's last target,
    /// Yesterday until set — see `QUANTICK_HISTORY_REACH`), that many times, once the chart has
    /// bars to page back from. Goes through `Tab::request_older_history`, the main click's own
    /// path, so a hooked run drives the queue, the run, the loading button and the note. **One
    /// hooked press is one run**, not one page: it waits until the run and its rebuild end before
    /// pressing again. Waits up to `LOAD_OLDER_HOOK_FRAMES` (~10 s) for a first block, then gives
    /// up and logs `LOAD_OLDER_AUTOSTART_GAVE_UP`. On MetaTrader it needs a bridge that declares
    /// `history_paging`; on a feed that cannot page the button never takes a press.
    /// While a run pages the chart holds still and the button is the cancel (a click or Esc stops
    /// the run and keeps what arrived), so a capture mid-run photographs the loading label and the
    /// unchanged bars; the rebuild lands once, when the run ends. A press during the opening fill
    /// reads `Queued <target>… ✕` until the fill ends
    "QUANTICK_LOAD_OLDER",
    /// `=<spans>`: the history menu's `+ older candles` entry **pressed**, that many times, once
    /// the opening span has landed. A chart now opens on one week of venue candles
    /// (`TIME_HISTORY_SPAN_MS`) and reaches the quarter a week at a time, so "what does a deep
    /// chart look like" is a state no capture reaches without a hand on the menu. Sends
    /// `Act::LoadOlderCandles`, the act the menu entry's `feed.candles.load_older` runs, so a
    /// hooked run drives the loading indicator and the prepend too. One span per frame, and it
    /// waits: the tab serves one candle request at a time. Spends `LOAD_OLDER_CANDLES_HOOK_FRAMES`
    /// (~60 s at 60 fps) across the whole run — much larger than the trade twin's, because a span
    /// is several slices of several pages and the reach is documented in thirteen of them — and
    /// every waiting frame costs a tick, so a venue that never answers gives up and logs
    /// `LOAD_OLDER_CANDLES_AUTOSTART_GAVE_UP` with the reason rather than hanging the run. The
    /// trade twin is `QUANTICK_LOAD_OLDER` — two records, two capabilities, two hooks: a feed can
    /// serve candle history without paging its tape
    "QUANTICK_LOAD_OLDER_CANDLES",
    /// `=theme`: Opens `⋮` → Settings, then the Display section's Theme choice, through real button
    /// press/release events. `theme-dark` and `theme-light` continue by clicking the actual choice
    /// and saving it. `SCRIPTED_MENU_PRESS` records each named target and its painted hit position.
    /// Use an isolated `QUANTICK_THEME` file and sibling `.choice.toml`; `theme` leaves the chooser
    /// visible for custom-label and selection inspection.
    /// `=window`: the `⋮` window menu open on the first drawn frame (Save desk, Export, Import,
    /// Open recent, Show where it's saved). The hook clicks the button's own rect through the app's
    /// input path (`raw_input_hook`), as `QUANTICK_CONTEXT_MENU` does. See `QUANTICK_MENU=history`
    /// below for the history group; an unknown token opens nothing.
    /// `=history`: Opens the toolbar's history caret via real press/release on its painted
    /// rectangle, exposing reach chips, time span, page size and backfill counts. A feed without
    /// paging has no caret; unknown tokens open nothing.
    "QUANTICK_MENU",
    /// `=<px>`: Scripted candle drag on the same pane as `QUANTICK_CANDLE_WIDTH`, reapplied every
    /// frame. Negative moves candles left; `-9000` reaches the forward projection margin, a window
    /// of empty canvas for channels/Fibonacci extensions. Positive walks back through history.
    /// These hooks expose both states for screenshots.
    "QUANTICK_PAN_PX",
    /// `=<fx>,<fy>`: the **mouse parked over the candles**, both values fractions of the **flow**
    /// pane's candle area (the pane `QUANTICK_CONTEXT_MENU` also aims at, so the two hooks agree
    /// about which canvas they mean) (`0.5,0.5` its middle, `0.99,0.5` out in the projection margin
    /// past the newest bar). Everything that exists only while a pointer is over the chart — the
    /// pointer compass's two axis tags, the crosshair, every hover readout — is otherwise invisible
    /// to anything but a hand on the mouse. Fractions, not pixels, so the aim survives a new window
    /// size, lane divider or indicator band. Delivered as a real `PointerMoved` through
    /// `raw_input_hook`, re-issued every frame, so the chart does with it what it does with a
    /// trader's own mouse. A malformed value is logged (`POINTER_HOOK_REJECTED`) and ignored, never
    /// silently defaulted
    "QUANTICK_POINTER",
    /// `=<n>`: the replay seek, scripted: once the session has closed `n` round trips, the
    /// transport's own **Restart** is pressed. The recording starts over, the trades stay in the
    /// ledger (they happened) and their fills are now at instants no bar on screen covers — the one
    /// state where a closed-trade mark can be asked to paint against a tape that has not reached
    /// it, and the state the marks used to stack up in. Needs a recording playing
    /// (`QUANTICK_REPLAY_DIR` + `QUANTICK_REPLAY_AUTOSTART=1`) and trades to close
    /// (`QUANTICK_PAPER_DEMO=1` + `QUANTICK_TRADES_DIR` at scratch); on a live feed there is no
    /// timeline to seek and the hook simply waits. Consumed once
    "QUANTICK_REPLAY_RESTART_AFTER",
    /// `=1`: a named rectangle over the recent tape (spanning past the newest bar) with a force-bar
    /// strategy armed on it — the on-chart state badge, in `armed`. The rectangle covers the
    /// chart's middle on purpose: pair with `QUANTICK_CONTEXT_MENU=chart` and the scripted
    /// right-click lands *on* it, opening the per-drawing menu (name, rename, the strategy seat,
    /// lock/hide/delete) instead of the bare layer menu.
    /// `=popup`: the same rectangle with the **arming dialog** open over it — preset picker, side,
    /// quantity, the force band, the projection multipliers, re-arm, save-preset. The form is the
    /// surface a screenshot of "how do I configure the bot" needs.
    /// `=alarm`: the arming dialog with its **alarm section unfolded** — the checkbox, the
    /// on-close/share choice and its share spinner, the once-per-bar/cooldown choice and its
    /// seconds, the sound picker — grouped *system* / *standard alarms* / *nature alarms*, with its
    /// Test button — the **stop after N s** cut under it, and alarm-only. The scene picks a library
    /// clip (`cuckoo`) with the cut ticked, so the row that exists only for a clip is on screen.
    /// The section folds itself away while the checkbox is clear (right for a trader, useless for a
    /// capture), so `popup` alone can never photograph it; the scene also picks the share gate
    /// *and* the cooldown, so the controls that exist only under a choice are all on screen
    /// at once.
    /// `=alarm-sounds`: the same dialog with the **sound picker dropped open** — the three headings
    /// (*system*, *standard alarms*, *nature alarms*) and every sound under them, the current one
    /// lit. A combo's list exists only while it is open and opening it is a click, so this is the
    /// only way a capture sees the grouping at all; the scene opens the popup through egui's own
    /// `Popup::open_id` on the frame the dialog appears, on the id `ComboBox` derives for it
    /// (`surfaces/strategy_popup.rs`, `alarm_controls`) — if a capture shows the picker closed,
    /// that derivation is the first suspect, and the first click elsewhere closes it as it would
    /// for a trader.
    /// `=alarm-badge`: an **alarm-only** instance armed on the region wearing a standing `signal
    /// (preview)` mark — the badge that says "this places nothing" and the provisional label
    /// together. Both are states a real tape reaches only when a force bar happens to be
    /// half-formed, which no capture can wait for, so the scene stages the mark rather than hoping
    /// for one. The drawing is left **unselected** on purpose: placing one selects it, and a
    /// selection raises the context bar across the region's top edge, which is exactly where the
    /// badge paints. **Caveat for photography**: the badge paints at the region's top-left corner
    /// and is not clamped into view, while the shared demo region is ±3 % of price — far wider than
    /// the few hundred points a tick chart shows — so at the default zoom that corner, and with it
    /// the badge, sits off the top of the canvas. The hook reaches the *state* (assert it through
    /// the instance, or pan to the corner); it does not frame the badge on its own.
    /// `=ended-badge`: an armed instance whose region's drawn span no longer reaches the next bar —
    /// the badge clause `region ended — stretch it right`. A live tape reaches it only by walking
    /// past a hand-drawn right edge, which is minutes of market a capture cannot wait out, so the
    /// scene performs the drag: it pulls the demo band's anchors behind the tape and lets the badge
    /// answer. Deliberately **not** a staged state — the instance stays armed and its alarm stays
    /// live, so the menu's Re-arm reads exactly as it does on a real chart. Same framing caveat as
    /// `alarm-badge`: the badge paints at the region's top-left corner, off-canvas at the default
    /// zoom.
    /// `=paused-badge`: an armed instance whose region lost its footing on the series
    /// (`off_series`) — the badge clause saying the bot is paused and why. A real chart reaches it
    /// only through a re-cut that strands an anchor, which nothing scripted can provoke on cue.
    /// Same framing caveat as `alarm-badge`
    "QUANTICK_STRATEGY_DEMO",
    /// `=1`: a venue candle prefix in front of the bars cut from prints, delivered through the
    /// feed's own reply path — the finished seam divider, deterministic and with no venue involved.
    /// The seam otherwise needs a real venue to serve a real quarter of history, which no scripted
    /// capture can wait on.
    /// `=partial`: the same prefix with the run left open: the mid-load frame progressive delivery
    /// exists to produce — part of the history drawn, the "loading venue history" indicator still
    /// up. It lasts a few seconds once, at a moment nothing controls, so this hook is the only way
    /// to photograph it
    "QUANTICK_VENUE_HISTORY_DEMO",
    /// `=<id>[,<id>]`: `window.open`'s ids, once
    "QUANTICK_WINDOW",
    /// `=toolbar`: the window menu hung from the toolbar's `≡`, its submenus opening rightwards and
    /// `≡` pressed
    "QUANTICK_WINDOW_MENU",
];

#[cfg(test)]
mod tests;
