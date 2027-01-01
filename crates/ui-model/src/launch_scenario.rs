//! Applies one launch's captured scenario in phases around native initialization.
//! Commands are transient. In particular, scripted indicators are excluded from
//! the persisted layout and layer changes precede the saved-layer snapshot.
use crate::remove_chart::Intent as ChartMenu;
use quantick_control_wire::{
    command::Invoke, launch_calls, launch_values as values, layers, orderflow_settings, workspace,
};
use quantick_layers::ChartLayer;
use quantick_orderflow::LaneWindow;
use quantick_paper::report::{
    calendar::{self, DaySet},
    ledger_rows::LedgerScope,
};
use quantick_sources::history_reach;
use quantick_stores::footprint_config::FootprintStyle;
use quantick_workspace::{
    canvas_layout::{self, CanvasLayout},
    dock::DockTab,
    dock::TicketSection,
    orderflow_panel::PanelSection,
    workspace_recipe::DeclaredLayout,
};

/// A lookup over the immutable values captured by the launch root.
pub struct Scenario<'a>(pub &'a dyn Fn(&str) -> Option<String>);

/// Operations on native owners that a scenario can stage for this run.
pub enum Op {
    Bubbles,
    Invert,
    Window(LaneWindow),
    Style(FootprintStyle),
    CandleWidth(f32),
    Budget(usize),
    Starve(i64),
    Native(&'static str),
    Call(Invoke),
    PaneLayouts(String),
    RenameLayout,
    DeleteLayout,
    Script(String),
    Dock(DockTab),
    Report,
    ReportScroll(String),
    Calendar(DaySet),
    LedgerScope(LedgerScope),
    LedgerPages(usize),
    FoldLedger,
    ReportList(bool),
    Layout(CanvasLayout),
    FoldContext(bool),
    PaneMenu(ChartMenu),
    Export(String),
    Import(String),
    Toast(&'static str),
}

/// Facts are read when the hook runs: earlier calls may have changed the workspace.
pub trait Desk {
    fn apply(&mut self, op: Op);
    fn flow_address(&mut self) -> (u64, u64);
    fn has_layout(&mut self, name: &str) -> bool;
    fn has_script(&mut self, name: &str) -> bool;
    fn workspace_menu(&mut self, value: &str) -> bool;
    fn canvas_layout(&mut self) -> CanvasLayout;
}

pub trait Replay {
    fn state(&self) -> &crate::replay_browser::State;
    fn dispatch(&mut self, intent: crate::replay_browser::Intent)
    -> crate::replay_browser::Effects;

    fn autostart(&mut self, speed: f32, day: Option<&str>, play: bool) -> bool {
        use crate::replay_browser::Intent;
        self.dispatch(Intent::Rescan);
        self.dispatch(Intent::AutostartSelection {
            speed,
            day: day.map(str::to_owned),
            play,
        })
        .load_started
    }
    fn open_get_data(&mut self, symbol: &str) {
        use crate::replay_browser::Intent;
        self.dispatch(Intent::OpenBrowser);
        self.dispatch(Intent::LookUp(symbol.to_owned()));
    }
}
impl Scenario<'_> {
    fn var(&self, name: &str) -> Option<String> {
        (self.0)(name)
    }
    fn one(&self, name: &str) -> bool {
        values::one(self.var(name).as_deref())
    }

    /// Set the legacy span before resolving a reach token that refers to it.
    pub fn history(&self, history: &mut quantick_session::HistorySettings) {
        if let Some(raw) = self.var("QUANTICK_HISTORY_REACH_SPAN_MINUTES") {
            match raw.trim().parse::<u32>() {
                Ok(minutes) => history.set_span_minutes(minutes),
                Err(_) => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HISTORY_REACH_SPAN_HOOK_UNREADABLE",
                    value = %raw,
                    action = "keep_current_span",
                    "QUANTICK_HISTORY_REACH_SPAN_MINUTES is not a whole number of minutes"
                ),
            }
        }
        if let Some(token) = self.var("QUANTICK_HISTORY_REACH") {
            let span = history.history_reach_span_minutes;
            match history_reach::HistoryReach::from_legacy_span(&token, span) {
                Some(reach) => history.history_reach = reach,
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "HISTORY_REACH_HOOK_UNKNOWN",
                    token = %token,
                    error = %history_reach::HistoryReach::parse(&token).err().map_or_else(String::new, |error| error.to_string()),
                    action = "keep_current_reach",
                    "QUANTICK_HISTORY_REACH names no reach this build has"
                ),
            }
        }
        if let Some(value) = self.var("QUANTICK_VENUE_LEAD_IN") {
            match values::binary(&value) {
                Some(on) => history.venue_lead_in = on,
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "VENUE_LEAD_IN_HOOK_UNKNOWN",
                    value = %value.trim(),
                    action = "keep_current_setting",
                    "QUANTICK_VENUE_LEAD_IN takes 1 or 0"
                ),
            }
        }
        if let Some(on) = self
            .var("QUANTICK_PROGRESSIVE_HISTORY")
            .and_then(|v| values::binary(&v))
        {
            history.progressive_history = on;
        }
    }
    fn pane_call(&self, desk: &mut impl Desk, hook: &str, read: launch_calls::PaneCall) {
        let (tab, pane) = desk.flow_address();
        if let Some(call) = self.var(hook).and_then(|v| read(&v, tab, pane)) {
            desk.apply(Op::Call(call));
        }
    }
    pub fn before_seed(&self, desk: &mut impl Desk, footprint: bool, candle_width: Option<f32>) {
        if self.one("QUANTICK_BOOK_AUTOSTART") {
            flow_layer(desk, ChartLayer::Heatmap, true);
        }
        if self.one("QUANTICK_LIVE_STRIP_AUTOSTART") {
            flow_layer(desk, ChartLayer::LiveStrip, true);
        }
        if self.one("QUANTICK_BUBBLES_AUTOSTART") {
            desk.apply(Op::Bubbles);
        }
        if values::one(self.var("QUANTICK_INVERTED").as_deref().map(str::trim)) {
            desk.apply(Op::Invert);
        }
        self.pane_call(desk, "QUANTICK_TAPE", launch_calls::tape);
        if let Some(value) = self.var("QUANTICK_TAPE_LAYERS") {
            let layers = values::lane_layers(&value);
            if let Some(on) = layers.depth {
                flow_layer(desk, ChartLayer::TapeHeatmap, on);
            }
            if let Some(on) = layers.bubbles {
                flow_layer(desk, ChartLayer::TapeBubbles, on);
            }
        }
        if let Some(window) = self
            .var("QUANTICK_TAPE_WINDOW")
            .and_then(|v| LaneWindow::parse(&v))
        {
            desk.apply(Op::Window(window));
        }
        if footprint {
            flow_layer(desk, ChartLayer::Footprint, true);
        }
        if let Some(value) = self.var("QUANTICK_FOOTPRINT_STYLE") {
            match FootprintStyle::from_id(value.trim()) {
                Some(style) => desk.apply(Op::Style(style)),
                None => {
                    tracing::warn!(
                        target: "quantick_app::app::launch_hooks",
                        requested = %value,
                        known = ?FootprintStyle::ALL.map(FootprintStyle::id),
                        "QUANTICK_FOOTPRINT_STYLE names no known style; keeping the current one"
                    )
                }
            }
        }
        if let Some(px) = candle_width {
            desk.apply(Op::CandleWidth(px));
        }
        if let Some(n) = self
            .var("QUANTICK_BUBBLE_BUDGET")
            .and_then(|v| values::positive(&v))
        {
            desk.apply(Op::Budget(n));
        }
        if let Some(ms) = self
            .var("QUANTICK_TAPE_STARVE_AFTER_MS")
            .and_then(|v| values::non_negative_ms(&v))
        {
            desk.apply(Op::Starve(ms));
        }
        if self.one("QUANTICK_INDICATORS_AUTOSTART") {
            // A new registered native must not change existing captures.
            for id in ["native.ema", "native.cvd"] {
                desk.apply(Op::Native(id));
            }
        }
    }
    pub fn layout(&self, desk: &mut impl Desk) {
        if let Some(name) = self
            .var("QUANTICK_LAYOUT_TAB")
            .and_then(|v| quantick_workspace::layout_document::clean_name(&v))
        {
            let known = desk.has_layout(&name);
            desk.apply(Op::Call(launch_calls::layout_tab(&name, known)));
        }
        if let Some(names) = self.var("QUANTICK_PANE_LAYOUTS") {
            desk.apply(Op::PaneLayouts(names));
        }
        if self.one("QUANTICK_LAYOUT_RENAME") {
            desk.apply(Op::RenameLayout);
        }
        if self.one("QUANTICK_LAYOUT_DELETE") {
            desk.apply(Op::DeleteLayout);
        }
        if let Some(names) = self.var("QUANTICK_INDICATOR_SCRIPTS_AUTOSTART") {
            for name in values::names(&names) {
                if desk.has_script(name) {
                    desk.apply(Op::Script(name.to_owned()));
                } else {
                    tracing::warn!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "INDICATOR_SCRIPT_UNKNOWN",
                        script = %name,
                        action = "autostart_entry_skipped",
                        "autostart names a script the library does not have"
                    );
                }
            }
        }
    }
    /// Stage the day-before preference before loading the selected recording.
    pub fn replay(&self, browser: &mut impl Replay, chart_symbol: &str) {
        if let Some(value) = self.var("QUANTICK_REPLAY_DAY_BEFORE") {
            match values::flag(&value) {
                Some(enabled) => {
                    browser.dispatch(crate::replay_browser::Intent::StageDayBefore(enabled));
                    tracing::info!(
                        target: "quantick::app",
                        schema_version = 1_u8,
                        event_code = "REPLAY_DAY_BEFORE_STAGED",
                        enabled,
                        requested = value.trim(),
                        "the day before was staged for this run"
                    );
                }
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "REPLAY_DAY_BEFORE_UNREADABLE",
                    requested = value.trim(),
                    action = "left_as_the_workspace_has_it",
                    "the day-before hook takes 0 or 1; this run keeps the trader's own setting"
                ),
            }
        }
        if let Some(play) =
            values::replay_autostart(self.var("QUANTICK_REPLAY_AUTOSTART").as_deref())
        {
            let speed = values::replay_speed(self.var("QUANTICK_REPLAY_SPEED").as_deref());
            let day = values::non_blank(self.var("QUANTICK_REPLAY_SESSION").as_deref());
            let started = browser.autostart(speed, day.as_deref(), play);
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_AUTOSTART",
                folder = browser.state().folder.as_str(),
                speed,
                day = day.as_deref().unwrap_or("(first)"),
                day_before = browser.state().day_before,
                play,
                started,
                action = if started { "load_first_session" } else { "open_browser" },
                "market replay autostart"
            );
        }
        if let Some(value) = self.var("QUANTICK_REPLAY_GET_DATA") {
            let symbol = match value.trim() {
                "1" | "" => chart_symbol.to_owned(),
                symbol => symbol.to_string(),
            };
            browser.open_get_data(&symbol);
            tracing::info!(
                target: "quantick::app",
                schema_version = 1_u8,
                event_code = "REPLAY_GET_DATA_AUTOSTART",
                symbol = symbol.as_str(),
                "opened the replay download tab"
            );
        }
    }
    pub fn after_replay(&self, desk: &mut impl Desk) {
        if let Some(name) = self.var("QUANTICK_DOCK_TAB") {
            let id = name.trim();
            if id == "flow" {
                let (tab, _) = desk.flow_address();
                desk.apply(Op::Call(orderflow_settings::toggle_by_hand(tab, false)));
            } else if let Some(section) = PanelSection::ALL.into_iter().find(|at| at.id() == id) {
                let (tab, _) = desk.flow_address();
                desk.apply(Op::Call(orderflow_settings::open_section(tab, section)));
            } else if let Some(row) = TicketSection::ALL.into_iter().find(|at| at.id() == id) {
                let act = quantick_session::window_act::WindowAct::OpenTicket(Some(row));
                let call = quantick_control_handlers::window_surface::by_hand(act);
                desk.apply(Op::Call(call));
            } else if let Some(tab) = DockTab::ALL.into_iter().find(|at| at.id() == id) {
                desk.apply(Op::Dock(tab));
            } else {
                tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "DOCK_TAB_AUTOSTART_UNKNOWN",
                    tab = %name,
                    action = "dock_left_as_is",
                    "QUANTICK_DOCK_TAB names no dock tab"
                );
            }
        }
        self.paper_report(|op| desk.apply(op));
        self.pane_call(desk, "QUANTICK_PRICE_RANGE", launch_calls::price_range);
        // Workspace save and export capture the state staged by all preceding hooks.
        self.workspace(desk);
    }
    fn paper_report(&self, mut apply: impl FnMut(Op)) {
        if values::one(self.var("QUANTICK_PAPER_REPORT_AUTOSTART").as_deref()) {
            apply(Op::Report);
        } else if let Some(call) = self
            .var("QUANTICK_PAPER_REPORT_AUTOSTART")
            .as_deref()
            .and_then(launch_calls::session_report)
        {
            apply(Op::Call(call));
        }
        if let Some(value) = self.var("QUANTICK_PAPER_REPORT_SCROLL") {
            apply(Op::ReportScroll(value));
        }
        if let Some(spec) = self.var("QUANTICK_PAPER_CALENDAR") {
            match calendar::parse_days(&spec) {
                Some(days) => apply(Op::Calendar(days)),
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "PAPER_CALENDAR_AUTOSTART_UNKNOWN",
                    spec = %spec,
                    action = "calendar_left_closed",
                    "QUANTICK_PAPER_CALENDAR is not 1 or a comma list of YYYY-MM-DD days and YYYY-MM-DD..YYYY-MM-DD spans"
                ),
            }
        }
        if let Some(spec) = self.var("QUANTICK_LEDGER_SCOPE") {
            match LedgerScope::from_hook(&spec) {
                Some(scope) => apply(Op::LedgerScope(scope)),
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LEDGER_SCOPE_AUTOSTART_UNKNOWN",
                    scope = %spec,
                    action = "ledger_left_on_the_chart",
                    "QUANTICK_LEDGER_SCOPE wants `chart`, `all`, or a symbol folder name"
                ),
            }
        }
        if let Some(text) = self.var("QUANTICK_LEDGER_PAGES") {
            match values::positive(&text) {
                Some(pages) => apply(Op::LedgerPages(pages)),
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LEDGER_PAGES_AUTOSTART_UNKNOWN",
                    pages = %text,
                    action = "ledger_left_on_its_first_page",
                    "QUANTICK_LEDGER_PAGES wants a whole number of pages, one or more"
                ),
            }
        }
        if values::one(self.var("QUANTICK_LEDGER_FOLD").as_deref()) {
            apply(Op::FoldLedger);
        }
        if let Some(value) = self.var("QUANTICK_PAPER_REPORT_LIST") {
            apply(Op::ReportList(value.trim() != "0"));
        }
    }
    fn when_one(&self, desk: &mut impl Desk, hook: &str, id: &'static str) {
        if let Some(call) = launch_calls::when_one(self.var(hook).as_deref(), id) {
            desk.apply(Op::Call(call));
        }
    }
    fn workspace(&self, desk: &mut impl Desk) {
        if let Some(value) = self.var("QUANTICK_WORKSPACE_MENU")
            && !desk.workspace_menu(&value)
        {
            tracing::warn!(target: "quantick::app", value = %value, "QUANTICK_WORKSPACE_MENU names no workspace surface");
        }
        if let Some(name) = self.var("QUANTICK_LAYOUT") {
            let layout = DeclaredLayout::parse(&name)
                .map(CanvasLayout::from)
                .or_else(|| canvas_layout::preset(&name).map(CanvasLayout::from_preset));
            match layout {
                Some(layout) => desk.apply(Op::Layout(layout)),
                None => tracing::warn!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "LAYOUT_AUTOSTART_UNKNOWN",
                    layout = %name,
                    action = "layout_left_as_is",
                    accepted = %canvas_layout::LAYOUT_PRESETS
                        .iter()
                        .map(|preset| preset.id)
                        .collect::<Vec<_>>()
                        .join(", "),
                    "QUANTICK_LAYOUT names no canvas layout"
                ),
            }
        }
        self.when_one(
            desk,
            "QUANTICK_PANE_COLLAPSED",
            workspace::COLLAPSE_CAPABILITY_ID,
        );
        self.when_one(
            desk,
            "QUANTICK_FLOW_PANE_COLLAPSED",
            workspace::FLOW_COLLAPSE_CAPABILITY_ID,
        );
        let upper = self.var("QUANTICK_CONTEXT_UPPER_COLLAPSED");
        let lower = self.var("QUANTICK_CONTEXT_LOWER_COLLAPSED");
        if desk.canvas_layout() == CanvasLayout::TimeTimeAndFlow
            && let Some(upper) = values::context_fold(upper.as_deref(), lower.as_deref())
        {
            desk.apply(Op::FoldContext(upper));
        }
        self.when_one(
            desk,
            "QUANTICK_WORKSPACE_SAVE",
            workspace::DESK_SAVE_CAPABILITY_ID,
        );
        if let Some((slot, row)) = self
            .var("QUANTICK_PANE_MENU")
            .as_deref()
            .and_then(quantick_workspace::canvas::menu_hook)
        {
            desk.apply(Op::PaneMenu(
                row.map_or(ChartMenu::SetMenuOpen(Some(slot)), |row| {
                    ChartMenu::Pick(slot, row)
                }),
            ));
        }
        if let Some(path) = self.var("QUANTICK_WORKSPACE_EXPORT") {
            desk.apply(Op::Export(path));
        }
        if let Some(path) = self.var("QUANTICK_WORKSPACE_IMPORT") {
            desk.apply(Op::Import(path));
        }
    }
    pub fn toast(&self, desk: &mut impl Desk) {
        if self.var("QUANTICK_TOAST").as_deref() == Some("paper") {
            desk.apply(Op::Toast("SIM: stop filled at 169 790 — flat."));
        }
    }
}

/// One switch on the active tab's flow pane, through the layer call.
fn flow_layer(desk: &mut impl Desk, layer: ChartLayer, visible: bool) {
    let (tab, pane) = desk.flow_address();
    let call = layers::layer_call((tab, pane), layer, visible);
    desk.apply(Op::Call(call));
}

quantick_operability::declare_hooks![
    /// `=1`: scripted deterministic trade sequence — real journaled trades for every paper surface;
    /// pair with `QUANTICK_TRADES_DIR` at scratch
    "QUANTICK_PAPER_DEMO",
    /// `=<amount>[:<point value>:<size step>:<currency>]`: the **risk per trade** standing up on
    /// the first frame, so the derived `Qty`, the discreet line under it and the refusal the lock
    /// produces are all reachable without a hand. `100` alone photographs the *undeclared*
    /// instrument - the state a trader sees before filling the two fields in - while
    /// `100:0.20:1:BRL` declares WIN$N's money so a size is on screen. `2%@10000:0.20:1:BRL` takes
    /// the percentage path instead. "Over budget and still placeable" is the trading lock in warn
    /// mode: a scratch `trading-lock.toml` with `mode = "warn"`. Pair with
    /// `QUANTICK_PAPER_RULER_TICKS` (the stop the size is measured from) and `QUANTICK_CMD_PREVIEW`
    /// (the aim it measures from); the clamped state wants a coarse `Step` in the ticket, because
    /// the ruler itself stops at 200 notches. **`QUANTICK_PAPER_STATE` at a scratch path is
    /// mandatory**: the money and the risk are sidecar writes, and an unhooked run rewrites the
    /// trader's own. A spec that does not parse is logged `PAPER_RISK_HOOK_REJECTED` and ignored,
    /// never defaulted.
    "QUANTICK_PAPER_RISK",
    /// the browser open on its **Get data** tab. `1` takes the chart's own instrument — what
    /// clicking the tab does, look-up included — and any other value states the contract outright
    /// (`WINQ26`). Both reach the calendar with no clicks; both need a MetaTrader terminal to
    /// answer, so the frame is a spinner or a refusal without one
    "QUANTICK_REPLAY_GET_DATA",
    /// `=plain|undo`: the **acknowledgement toast** on screen: `plain` for an act with no way back
    /// (a workspace save), `undo` for one that has (a drawing delete), which is the state that
    /// paints the Undo button. Both are answers to something the trader just did, so a run that
    /// performs no delete photographs neither. Sends `Intent::Note` / `Intent::NoteWithUndo`,
    /// the lane's own two intents; an unrecognised value raises nothing rather than
    /// guessing, so a typo cannot photograph the wrong state and call it a pass.
    /// `=paper`: a **simulator acknowledgement** in that same lane, posted through
    /// `PaperTrading::show_toast` — the panel's own door. The `plain` and `undo` values raise a
    /// message *in* the lane; this one proves the route to it: the panel's outbox, the drain every
    /// tab goes through, and the eight-second clock the surface owns. It is the only way to
    /// photograph a paper acknowledgement at all — the paper demo trades inside the first second of
    /// a launch and the message is gone eight seconds later, so a run without this hook shows an
    /// empty lane and cannot tell that from a defect
    "QUANTICK_TOAST",
    /// `=1`: L2 heatmap layer. For a screen that represents the user's real setup, enable the trio:
    /// this, `QUANTICK_BUBBLES_AUTOSTART` and `QUANTICK_LIVE_STRIP_AUTOSTART`, with a preset from
    /// `config/bubbles.toml` (never bare defaults)
    "QUANTICK_BOOK_AUTOSTART",
    /// `=1`: aggression layer (bubbles + live-column footprint)
    "QUANTICK_BUBBLES_AUTOSTART",
    /// `=<n>`: how many bubble primitives the whole frame may draw, split between the candles and
    /// the tape by the tape's width share. The scripted way to photograph a **folded** mark — the
    /// fold is the one bubble state a capture cannot otherwise arrange, because it needs a tape
    /// dense enough to exhaust the real budget of 700, which is a market condition and not a
    /// setting. `8` folds almost everything; a folded bubble wears a ring and, above 7 px radius, a
    /// count under its centre. Calls the same setter the projection reads, so the picture is the
    /// picture a busy session gives
    "QUANTICK_BUBBLE_BUDGET",
    /// `=<flow|l2|bubbles|session|trading|risk|chart_clicks|display_files|trades|strategies>`: the dock open on that tab — `flow`
    /// is the order-flow panel on its simple page, `l2` and `bubbles` the same panel scrolled to
    /// that section, `trading` the ticket, `risk`, `chart_clicks` and `display_files` the ticket
    /// with that row open, `trades` the ledger
    "QUANTICK_DOCK_TAB",
    /// `=1`: opens `QUANTICK_LAYOUT=time+time+flow` with the **lower context chart collapsed to a
    /// flat handle**. Stages the height through the same restore operation used for saved divider
    /// state. The upper chart fills the remaining column and a click on the handle, or a drag up,
    /// reopens the lower chart. Do not combine with the upper hook
    "QUANTICK_CONTEXT_LOWER_COLLAPSED",
    /// `=1`: opens `QUANTICK_LAYOUT=time+time+flow` with the **upper context chart collapsed to a
    /// flat handle**. Stages the height through the same restore operation used for saved divider
    /// state. The lower chart fills the remaining column and a click on the handle, or a drag down,
    /// reopens the upper chart. Do not combine with the lower hook
    "QUANTICK_CONTEXT_UPPER_COLLAPSED",
    /// `=<id>`: which reading the ladder draws: `split` (default), `bidask`, `ladder`, `cluster`,
    /// or `auto` — the last picking the richest the zoom can pay for, which makes it the one hook
    /// that photographs the *whole* ladder by varying `QUANTICK_CANDLE_WIDTH` alone. Resolved
    /// through `FootprintStyle::ALL` — the same registry the panel selector and the TOML read — so
    /// a style that exists is reachable here by name; an unknown id is **logged and ignored**,
    /// never silently swapped for the default, because a typo in a validation script must not
    /// photograph the wrong style and call it a pass. **Mind the floors, which differ per style**:
    /// `cluster` writes three quantities a row and needs **≥145 px** of candle (≥104 with
    /// `cluster_show_total = false`), `ladder` ≥79, `split` and `bidask` draw from ~12. Below its
    /// floor a style hands over and the legend says so (`cluster > bidask`) — so pair `cluster`
    /// with `QUANTICK_CANDLE_WIDTH=150` or wider, and remember `detail_scale` multiplies every
    /// floor
    "QUANTICK_FOOTPRINT_STYLE",
    /// `=<token>`: pins what the History button's main click loads on a tab that has not pressed,
    /// overriding what the workspace saved: `hours:N` (N more hours of traded time before the
    /// oldest print, 1..=48) or `sessions:N` (back to the open of the Nth previous session, counted
    /// from the live edge, 1..=10; `sessions:1` is Yesterday). The old tokens still parse: `page`
    /// as `hours:2`, `previous-session` as `sessions:1`, `span` as
    /// `QUANTICK_HISTORY_REACH_SPAN_MINUTES` rounded up to hours. A token this build does not know
    /// is refused out loud (`HISTORY_REACH_HOOK_UNKNOWN`, with the grammar) and leaves the current
    /// target alone. Pair it with `QUANTICK_LOAD_OLDER=1` to photograph a run in flight: the button
    /// reads `Loading <target>… back to <ddd HH:MM> ✕` until the run ends
    "QUANTICK_HISTORY_REACH",
    /// `=<n>`: what a legacy `span` token means, in minutes of traded time, for workspaces and
    /// hooks written before the targets: read before `QUANTICK_HISTORY_REACH`, clamped to the hours
    /// ceiling and rounded up to whole hours. A value that is not a whole number of minutes is
    /// logged (`HISTORY_REACH_SPAN_HOOK_UNREADABLE`) and ignored. Read back over the control plane
    /// as `history_reach_span_minutes` in the workspace summary
    "QUANTICK_HISTORY_REACH_SPAN_MINUTES",
    /// indicator panes
    "QUANTICK_INDICATORS_AUTOSTART",
    /// indicator scripts
    "QUANTICK_INDICATOR_SCRIPTS_AUTOSTART",
    /// `=1`: the chart **upside down** — low prices at the top — through the very setter the axis
    /// menu's "Inverted chart" checkbox calls (`PriceView::set_inverted`), on **both panes** of a
    /// split layout so no surface is silently audited the right way up. The state is otherwise
    /// reached by a long price-gutter drag to the flip threshold (`FLIP_SPAN_FACTOR`, 40 auto-fit
    /// spans) plus a second pull, a gesture no scripted run can perform. Every price-mapped layer
    /// turns over together — candles, wicks, axis labels, drawings, footprint, heatmap, bubbles,
    /// live strip, paper lines, trade paint — so this is the frame that audits all of them at once.
    /// Anything but `1` leaves the chart the right way up
    "QUANTICK_INVERTED",
    /// `=<preset id>`: the canvas layout at launch: any id in `LAYOUT_PRESETS` (`flow`,
    /// `time+flow`, `time+time+flow`, `charts-4`, …) or a name a config file may use. An unknown
    /// name is logged as `LAYOUT_AUTOSTART_UNKNOWN`, with the accepted ids, and leaves the layout
    /// alone
    "QUANTICK_LAYOUT",
    /// `=<slot>[:<row>]`: a chart's **⋯ menu** open, or a row pressed (`minimize`, `maximize`,
    /// `restore`, `remove`); `remove` on a chart the save holds raises the dialog. After
    /// `QUANTICK_LAYOUT`; one-shot
    "QUANTICK_PANE_MENU",
    /// `=1`: the focused pane's **delete confirmation** for its active shared layout. It names the
    /// layout and drawing count; the file stays untouched unless Delete is pressed. Uses the same
    /// `apply_strip_action(Delete)` as the strip's menu
    "QUANTICK_LAYOUT_DELETE",
    /// `=1`: the focused pane's strip open with the **rename box** for its active layout on the
    /// first frame. Only that pane edits; the others keep their labels. Pair with
    /// `QUANTICK_LAYOUT_TAB` to choose the tab
    "QUANTICK_LAYOUT_RENAME",
    /// `=<name>`: the focused pane's **layout** by name — selected when it exists, created empty
    /// otherwise. Uses `switch_layout` / `create_layout`, like a tab of the strip and its `+`
    "QUANTICK_LAYOUT_TAB",
    /// `=1`: every civil day in the ledger **folded shut**, one line per day with its date, trade
    /// count and net (otherwise a click per day header). Pair with `QUANTICK_DOCK_TAB=trades`
    "QUANTICK_LEDGER_FOLD",
    /// `=<n>`: the Trades dock **past its first page** of saved history: `n` pages of 50 revealed,
    /// as "show older" clicks would. Pair with `QUANTICK_DOCK_TAB=trades` and a
    /// `QUANTICK_TRADES_DIR` holding more than 50 saved trades
    "QUANTICK_LEDGER_PAGES",
    /// `=<chart|all|SYMBOL>`: which instrument's saved history the Trades dock lists: `chart`
    /// follows the chart (the default), `all` mixes every folder into one timeline, and any other
    /// value is read as a symbol folder name — the way to photograph one market's history while the
    /// chart shows another. A folder that does not exist simply lists nothing rather than falling
    /// back to the chart, which is the honest answer to "show me WDOFUT" when no WDOFUT was ever
    /// traded
    "QUANTICK_LEDGER_SCOPE",
    /// `=1`: live strip
    "QUANTICK_LIVE_STRIP_AUTOSTART",
    /// `=<name,name,name>`: one **layout per pane** in address order — flow first, then context
    /// panes top to bottom (`Layout 1,levels`). Missing names create empty shared layouts; empty
    /// entries leave a pane alone. Captures every visible pane's label naming its own layout. Uses
    /// the same addressed `switch_pane_layout` as each strip's tab
    "QUANTICK_PANE_LAYOUTS",
    /// `=1`: the canvas open with its **context column collapsed to its handle** on the canvas
    /// edge, the state a trader reaches by dragging the divider past the pane's floor. A capture
    /// cannot perform that drag, and the handle is the only affordance that brings the charts back,
    /// so without this hook the whole collapsed state is invisible to anything but a hand. Pair
    /// with `QUANTICK_LAYOUT=time+flow` or `time+time+flow` — a layout with no context column has
    /// nothing to collapse. **Runs `layout.pane.collapse`, the state the drag reaches**, so the
    /// picture is the picture the gesture gives; it does not prove the gesture is reachable, which
    /// is what `a_divider_drag_holds_folds_or_opens_by_where_the_pointer_is` is for
    "QUANTICK_PANE_COLLAPSED",
    /// `=1`: opens with the **right flow pane collapsed to its handle**. Pair with
    /// `QUANTICK_LAYOUT=time+flow` or `time+time+flow`. Applies after the layout choice through
    /// `set_flow_collapsed`, the same state transition as a rightward divider drag; a click or a
    /// drag on the handle reopens it
    "QUANTICK_FLOW_PANE_COLLAPSED",
    /// `=1`: opens the report's Dates popover without picking days; the month grid shows each day's
    /// net, tinted by its sign. Uses the report open path and composes with report autostart.
    /// `=<YYYY-MM-DD>`: the same, with that day picked, the report cut to it and the grid paged to
    /// its month. A date that is not a real calendar day (`2026-02-30`, `2026-13-01`) is refused
    /// and no calendar opens, instead of silently landing on a normalised neighbour.
    /// `=<days>`: a comma list of `YYYY-MM-DD` days and `YYYY-MM-DD..YYYY-MM-DD` spans (either way
    /// round), e.g. `2026-11-12,2026-11-24..2026-11-25` — the sparse and Shift+click range states a
    /// scripted run cannot otherwise reach. The selection chip and the support line read the days
    /// back
    "QUANTICK_PAPER_CALENDAR",
    /// `=1`: Trading performance; also `session:<key>` or `day:<YYYY-MM-DD>:<key>` via
    /// `session.report.open`.
    "QUANTICK_PAPER_REPORT_AUTOSTART",
    /// `=0`: collapses the report trade list for capture; any other value preserves its default
    /// open state.
    "QUANTICK_PAPER_REPORT_LIST",
    /// `=report:-20`: ordinary report/list wheel stages; grammar, limits, timing, logs and proven
    /// enlarged fixture: `docs/ui-harness/report-scroll.md`.
    "QUANTICK_PAPER_REPORT_SCROLL",
    /// `=low:high`: Hold the active tab's flow pane at finite ordered price bounds, through the
    /// same `PriceView` setter as `chart.price_axis.set`. For example, `187400:187600` gives the
    /// tape a manual Y range without changing the left pane or time window. Missing or invalid
    /// values leave the existing framing unchanged. A price-axis double-click or
    /// `chart.price_axis.set` with `mode.kind=auto` resumes automatic fitting.
    "QUANTICK_PRICE_RANGE",
    /// `=1|0`: pins `window menu > Settings > Progressive venue history` for the run,
    /// overriding what the workspace saved. Anything else is refused rather than guessed, so a typo
    /// leaves the trader's own setting alone
    "QUANTICK_PROGRESSIVE_HISTORY",
    /// `=1|paused`: recorded session playback from `QUANTICK_REPLAY_DIR`. `1` loads **and plays**;
    /// `paused` loads and waits on the first print, which is what a person meets when they open a
    /// recording and a state no other hook reaches
    "QUANTICK_REPLAY_AUTOSTART",
    /// `=0|1`: whether opening a recording joins the **session day before it** (the tape sitting
    /// beside it in the same folder) in front of its prints, already played, with the playhead
    /// parked on the chosen day's first print. On by default, so a scratch folder holding two
    /// consecutive days now opens with both on the chart — pin `0` for a capture that must show one
    /// day only. Staged for the run, never written to the workspace, like `QUANTICK_REPLAY_DIR`.
    /// Read back through the control plane's workspace summary (`replay_day_before`)
    "QUANTICK_REPLAY_DAY_BEFORE",
    /// `=<YYYY-MM-DD>`: **which** recording `QUANTICK_REPLAY_AUTOSTART` opens, by day (or by file
    /// stem). The scan lists sessions oldest first and a bare autostart takes the first, which is
    /// the one day in a folder that can have nothing joined in front of it — so without this the
    /// day-before join is a state no capture reaches. A day the folder does not hold opens the
    /// browser on its list rather than photographing a different session. Goes through the list's
    /// own selection, the same one a click sets
    "QUANTICK_REPLAY_SESSION",
    /// `=<speed>`: the playback speed of the recording `QUANTICK_REPLAY_AUTOSTART` opens
    "QUANTICK_REPLAY_SPEED",
    /// `=<on|off>`: whether the tape is on the canvas at all — the chip in the canvas's top-right
    /// corner. `off` reserves no band, so the candles take the whole canvas and there is nothing to
    /// right-click for `QUANTICK_CONTEXT_MENU=tape`; the tape's two layer switches are untouched,
    /// so `on` returns the tape that was switched off. Calls the setter the chip calls; anything
    /// but `on`/`off` leaves the tape alone rather than guessing
    "QUANTICK_TAPE",
    /// `=<list>`: what the **tape** draws, now that it is switched apart from the candles:
    /// comma-separated `heatmap`, `bubbles`, `no-heatmap`, `no-bubbles`, or `none` for a bare tape.
    /// Each entry calls the setter the tape menu's checkbox calls, and an unlisted layer is left as
    /// it was. The state the split exists for — `QUANTICK_BUBBLES_AUTOSTART=1` with
    /// `QUANTICK_TAPE_LAYERS=no-bubbles`, or the reverse — is set here directly; use
    /// `QUANTICK_CONTEXT_MENU=tape` when the menu itself is what needs photographing
    "QUANTICK_TAPE_LAYERS",
    /// `=<n>`: a **starved tape**: `n` ms after the first print the tape stops being fed while the
    /// book keeps arriving, so the aggression bubbles drift left of the lane's right edge and past
    /// its window leave it empty. The state the axis caption under the tape exists for (`last print
    /// 6 s back`, then `no print for 41 s`), and one no setting reaches — it is a market condition,
    /// a book that keeps changing while nothing prints. Prints are withheld through the feed's own
    /// `record_trade`, never forged into the caption, and only from the tape: the candles, the
    /// indicators and the simulator keep every print, which is the contrast the capture is of. Pair
    /// with `QUANTICK_BOOK_AUTOSTART=1` — with no book there is no second clock and nothing drifts
    "QUANTICK_TAPE_STARVE_AFTER_MS",
    /// `=<auto|90s|2min|120000ms>`: how much market time the tape shows: `auto` follows the bars
    /// (the default), a duration pins it. Accepts `s`, `m`/`min`, `ms` or bare milliseconds;
    /// anything else is refused rather than guessed, so a typo photographs the default instead of
    /// an invented window. This is what makes the "bubbles stay visible longer" state capturable at
    /// all — otherwise it depends on how fast the bars happen to be closing
    "QUANTICK_TAPE_WINDOW",
    /// `=1`: pins `window menu > Settings > Venue candles on charts cut by trades` on. Off by
    /// default; `0` pins it off and anything else is logged and ignored: a tick, volume, dollar or
    /// imbalance chart has always opened holding only the prints this session saw, and nothing goes
    /// in front of them unasked. On, the venue's own 1-minute candles are installed unfolded in front of a
    /// chart cut by trades — the only state in which a tick chart shows yesterday, and one no
    /// capture reaches without a hand in Settings. Sets the history setting the checkbox sets,
    /// before the first tab opens
    "QUANTICK_VENUE_LEAD_IN",
    /// `=<path>`: takes `window menu > Desk > Export desk to file…` at startup, writing the whole
    /// cockpit — tabs, chrome, indicators, layers, drawing colours, footprint, added symbols — to
    /// `<path>` as one bundle. The path is *given* rather than picked because the OS file dialog is
    /// the one thing a scripted run cannot drive; everything past it is the menu entry's own code,
    /// so the status-line confirmation is on screen to capture. Point it at a scratchpad path.
    "QUANTICK_WORKSPACE_EXPORT",
    /// `=<path>`: the same for `window menu > Desk > Import desk from file…`: really replaces the
    /// cockpit from `<path>`, so **point every store env var at scratchpad files first** or the run
    /// rewrites the trader's real setup. A bundle that fails its check changes nothing and puts the reason on
    /// the status line — which is how the refusal path is captured.
    "QUANTICK_WORKSPACE_IMPORT",
    /// `=<surface>`: opens a workspace surface on the active tab: `cell`, `cell:colour`,
    /// `cell:colour:ask=<word>`, `cell:colour:custom=<hex>`; `manage`, `manage:<face>=<name>` for
    /// `delete`, `rename`, `colour` (`:ask=<word>`), `undo` (deletes it: scratch stores),
    /// `focus=<row>`; `save_as`, `new`, `save_as:custom=<hex>`.
    "QUANTICK_WORKSPACE_MENU",
    /// `=1`: takes `window menu > Save desk` at startup, through the menu entry's own path — the
    /// save really happens, so the status-line confirmation is on screen to capture. Pair with
    /// `QUANTICK_UI_STATE` pointed at a scratchpad.
    "QUANTICK_WORKSPACE_SAVE"
];

#[cfg(test)]
mod tests;
