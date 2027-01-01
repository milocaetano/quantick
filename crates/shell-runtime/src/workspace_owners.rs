//! The owners over the workspace runtime that paint nothing: the tab
//! directory, the workspace book's calls, the annotate tier's tabs and panes,
//! the order-flow panel's seat, and the book's upkeep reading a tab into a
//! recipe and putting one back, the paper desk and replay transport
//! (`trading`), the appearance and chart style (`style`), the desk, its
//! Settings rows and deal recorders (`desk`), and the window's surface acts,
//! the market palette and the active tab's canvas (`window`), and the
//! indicators, scripts and source editor (`indicators`). They reach the
//! window only through its chrome ports ([`LayoutChrome`],
//! [`ArrangementChrome`], [`TradingChrome`], [`ThemeChrome`],
//! [`WindowChrome`], [`HandChrome`]); the window lends them, with the few
//! fields of its own a desk write records, and converts its calls into these owners.

use std::borrow::Borrow as _;
use std::sync::mpsc::Receiver;

use quantick_chart::state::BarConfiguration;
use quantick_chart_interaction::pane::PaneSide;
use quantick_control::error::ControlError;
use quantick_control::wire::WireU64;
use quantick_control_handlers::annotate::{AnnotateOwner, AnnotatedPane};
use quantick_control_handlers::home_tab::HomeTab;
use quantick_control_handlers::layout::LayoutOwner;
use quantick_control_handlers::market_tab::{LentTab, MarketTabOwner};
use quantick_control_handlers::orderflow_settings::{OrderflowSettingsOwner, PanelSeat};
use quantick_control_handlers::owner_fault::OwnerFault;
use quantick_control_handlers::tab_doors::TabHooks;
use quantick_control_handlers::tab_views::TabsMut;
use quantick_control_handlers::workspace_book::{self as ops, PersistError, WorkspaceOwner};
use quantick_control_handlers::{TabDirectory, tab_index};
use quantick_control_wire::command::Invoke;
use quantick_drawings::presets::PresetStore;
use quantick_drawings::{DrawingTool, NewDrawing, PresetHost};
use quantick_engine::bar_registry::definitions::TIME;
use quantick_layers::LayerRegistry;
use quantick_orderflow::{ConfigDoor, LaneSide};
use quantick_session::close_queue::ScriptQuestion;
use quantick_session::tab::{CanvasCollapseRestore, LegendFold};
use quantick_session::tab_shell::TabShell;
use quantick_session::workspace_menu::{WorkspaceCommand, WorkspaceMenuState};
use quantick_stores::config::AppConfig;
use quantick_stores::symbols_file::AddedSymbols;
use quantick_stores::workspaces::{
    TabRecipeSync, WorkspaceBook, WorkspaceBookStore, WorkspaceRecipe,
};
use quantick_ui_model::canvas_popovers::State as PopoversState;
use quantick_ui_model::chart_settings::State as ChartSettingsState;
use quantick_ui_model::chrome_tab_strip::Action;
use quantick_ui_model::error::ModelError;
use quantick_ui_model::indicator_picker::State as PickerState;
use quantick_ui_model::layout_ops::LayoutPanes as _;
use quantick_ui_model::pane_menu_apply::PaneMenuWrite;
use quantick_ui_model::replay_browser::State as ReplayState;
use quantick_ui_model::script_editor::State as EditorState;
use quantick_ui_model::script_editor_host::CompileResult;
use quantick_ui_model::tab_record::{self, saved_tab_of, shown_recipe};
use quantick_workspace::arrangement::{strip::StripSurface, windows::WindowId};
use quantick_workspace::book_upkeep::{self, TabRecipeHost};
use quantick_workspace::canvas_layout::PaneIdAllocator;
use quantick_workspace::canvas_layout::{CanvasLayout, lay_recipe_canvas};
use quantick_workspace::workspace_commit::DeskWrite;

use crate::arrangement_adapter::{ArrangementAdapter, ArrangementChrome};
use crate::control_hosting::gateway::{ControlAccess, GatewayWindow};
use crate::layout_adapter::{LayoutAdapter, LayoutChrome};
use crate::metrics::instant_now;
use crate::workspace_bundle::{SpawnFeed, WorkspaceBundleAdapter};
use crate::workspace_runtime::WorkspaceRuntime;

mod desk;
mod indicators;
mod style;
pub(crate) mod trading;
mod window;
pub use indicators::{ScriptEditorHost, apply_indicator_edit, apply_settings_change};
pub use style::{ThemeChrome, sync_appearance};
pub use trading::TradingChrome;
pub use window::WindowChrome;

/// The workspace's surface-free owners for one call: the runtime, the
/// config and the symbols the trader added, the preset bank new objects open
/// with, the chart layers this build registers, the feed a new tab spawns,
/// the window's own fields a desk write records, the chart settings window's
/// state the chart style's edits refresh, the canvas popovers' state the
/// layout picker reads, the indicator picker's and the source editor's state
/// with its validation, and the window's chrome.
pub struct WorkspaceOwners<'a, S: TabShell + 'static, C> {
    pub runtime: &'a mut WorkspaceRuntime<S>,
    pub config: &'a mut AppConfig,
    pub added_symbols: &'a mut AddedSymbols,
    pub presets: &'a mut PresetStore,
    pub layers: fn() -> LayerRegistry,
    pub spawn: SpawnFeed<S>,
    pub pane_ids: &'a mut PaneIdAllocator,
    pub record_deals: &'a mut Option<bool>,
    pub strip: &'a mut StripSurface,
    pub replay: &'a mut ReplayState,
    /// The replay page's downloads and loader, which the day calls drive.
    pub replay_io: &'a mut crate::replay_desk::ReplayIo,
    pub chart_settings: &'a mut ChartSettingsState,
    pub popovers: &'a PopoversState,
    pub indicator_picker: &'a mut PickerState,
    pub script_editor: &'a mut EditorState,
    pub compilation: &'a mut Option<(u64, Receiver<CompileResult>)>,
    pub chrome: C,
}

impl<S: TabShell + 'static, C: ArrangementChrome<S>> WorkspaceOwners<'_, S, C> {
    /// The arrangement adapter over the same workspace, lending the chrome.
    pub fn arrangement(&mut self) -> ArrangementAdapter<'_, S, &mut C> {
        let runtime = &mut *self.runtime;
        ArrangementAdapter {
            tabs: &mut runtime.tabs,
            config: &*self.config,
            style: &mut runtime.style,
            pane_ids: &mut *self.pane_ids,
            workspace: &mut runtime.workspace,
            indicators: &mut runtime.indicators,
            tz: &mut runtime.tz,
            switches: &mut runtime.switches,
            record_deals: &mut *self.record_deals,
            history: &mut runtime.history,
            surface: &mut *self.strip,
            chrome: &mut self.chrome,
        }
    }

    /// Run one desk write; `true` once it reached the disk.
    pub fn commit_desk(&mut self, write: DeskWrite) -> bool
    where
        S::Flow: ConfigDoor,
    {
        // Set aside while the adapter borrows every owner, and put back.
        let replay = std::mem::take(self.replay);
        let written = self.arrangement().commit_desk(&replay, write);
        *self.replay = replay;
        written
    }
}

/// The window's gateway seat, which the trader's hand journals through.
pub trait HandChrome {
    type Window: GatewayWindow + ?Sized;
    fn hand_seat(&mut self) -> &mut Option<ControlAccess<Self::Window>>;
}

impl<S: TabShell + 'static, C: ArrangementChrome<S> + HandChrome> WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    /// A workspace row, carried out by the trader's hand on what the active
    /// tab shows now. Answers the calls an exit waits for, for
    /// [`crate::hand_calls::workspace_row`] to make: `None` when it waits for no
    /// save, no call when what it asked to save is on file by now.
    pub fn workspace_row(&mut self, command: WorkspaceCommand) -> Option<Vec<Invoke>> {
        let tab = self.runtime.tabs.active_id();
        book_upkeep::watch_tab(self, tab, instant_now());
        let symbol = self.runtime.active_tab().core.symbol.clone();
        let mut menu = std::mem::take(self.chrome.workspace_menu());
        self.as_hand(|owners, to| {
            ops::apply_row_command(owners, to, &mut menu, tab, &symbol, command)
        });
        let owed = menu.close.owes_script_save();
        *self.chrome.workspace_menu() = menu;
        owed.then(|| self.script_editor.save_to_quit())
    }

    /// What the frame owes the book; autosave writes quiet edits as the hand.
    pub fn maintain(&mut self) {
        self.layout().ops().own_copies();
        let upkeep = book_upkeep::maintain(self, instant_now());
        self.runtime.workspace.files.book().save_upkeep(upkeep.save);
        if !upkeep.write_through.is_empty() {
            self.as_hand(|owners, to| ops::write_through(owners, to, &upkeep.write_through));
        }
    }

    /// Run `act` journaled as the trader's hand, toasting each note it answers.
    pub fn as_hand<I: IntoIterator<Item = String>>(
        &mut self,
        act: impl FnOnce(&mut Self, ops::Journal<'_, ControlAccess<C::Window>>) -> I,
    ) {
        let mut seat = self.chrome.hand_seat().take();
        let hand = seat.as_mut().and_then(ControlAccess::hand_actor);
        let notes = act(self, seat.as_mut().zip(hand.as_ref()));
        *self.chrome.hand_seat() = seat;
        notes
            .into_iter()
            .for_each(|note| self.chrome.note(note, instant_now()));
    }
}

impl<'a, S: TabShell + 'static, C> WorkspaceOwners<'a, S, C> {
    /// The workspace file owner over the whole of these owners' borrow.
    pub fn into_bundle(self) -> WorkspaceBundleAdapter<'a, S, C>
    where
        C: ArrangementChrome<S>,
    {
        let runtime = self.runtime;
        WorkspaceBundleAdapter {
            arrangement: ArrangementAdapter {
                tabs: &mut runtime.tabs,
                config: self.config,
                style: &mut runtime.style,
                pane_ids: self.pane_ids,
                workspace: &mut runtime.workspace,
                indicators: &mut runtime.indicators,
                tz: &mut runtime.tz,
                switches: &mut runtime.switches,
                record_deals: self.record_deals,
                history: &mut runtime.history,
                surface: self.strip,
                chrome: self.chrome,
            },
            alerts: &mut runtime.alerts.core,
            replay: self.replay,
            added_symbols: self.added_symbols,
            drawing_presets: self.presets,
            footprint_config: &mut runtime.footprint_config,
            chart_settings: self.chart_settings,
            home: runtime.home,
            spawn: self.spawn,
            layers: self.layers,
        }
    }
}

impl<S: TabShell + 'static, C: LayoutChrome<S>> WorkspaceOwners<'_, S, C> {
    /// The layout adapter over the same workspace, lending the chrome.
    pub fn layout(&mut self) -> LayoutAdapter<'_, S, &mut C> {
        layout_adapter(self.runtime, &mut self.chrome)
    }
}

/// The layout adapter over `runtime`'s tabs and layouts, lending `chrome`.
pub fn layout_adapter<S: TabShell + 'static, C: LayoutChrome<S>>(
    runtime: &mut WorkspaceRuntime<S>,
    chrome: C,
) -> LayoutAdapter<'_, S, C> {
    let (store, book) = runtime.workspace.files.layouts_with_book();
    LayoutAdapter {
        active: runtime.tabs.active_index(),
        tabs: &mut runtime.tabs,
        indicators: &mut runtime.indicators,
        store,
        book,
        chrome,
    }
}

/// Home over the strip, holding the market on screen.
impl<'a, S: TabShell + 'static, C> From<WorkspaceOwners<'a, S, C>> for HomeTab<'a> {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        let shown = crate::arrangement_adapter::market_shown(&owners.runtime.tabs);
        HomeTab::new(owners.strip, shown)
    }
}

/// The bank of saved drawing defaults and named presets.
impl<'a, S: TabShell + 'static, C> From<WorkspaceOwners<'a, S, C>> for &'a mut dyn PresetHost {
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        owners.presets
    }
}

/// The layout calls land on the layout adapter, lending the chrome.
impl<'a, S: TabShell + 'static, C: LayoutChrome<S> + 'a> From<WorkspaceOwners<'a, S, C>>
    for Box<dyn LayoutOwner + 'a>
{
    fn from(owners: WorkspaceOwners<'a, S, C>) -> Self {
        Box::new(layout_adapter(owners.runtime, owners.chrome))
    }
}

/// A market change: one tab lent with the config and History default, and
/// the layout's drawings carried between two markets.
impl<'a, S: TabHooks + 'static, C: LayoutChrome<S>> MarketTabOwner<'a>
    for WorkspaceOwners<'a, S, C>
{
    fn lend_tab(self, index: usize) -> Option<LentTab<'a>> {
        let runtime = self.runtime;
        let reach = &mut runtime.history.history_reach;
        TabsMut::new(&mut runtime.tabs, self.config, reach).lend_tab(index)
    }
    fn carry_market_drawings(&mut self, feed_id: &str, from: &str, to: &str) -> usize {
        self.layout().carry_market_drawings(feed_id, from, to)
    }
}

impl<S: TabShell + 'static, C> TabDirectory for WorkspaceOwners<'_, S, C> {
    fn active_tab_index(&self) -> usize {
        self.runtime.tabs.active_index()
    }
    fn tab_position(&self, tab_id: u64) -> Option<usize> {
        self.runtime.tabs.position(tab_id)
    }
    fn tab_id_at(&self, index: usize) -> u64 {
        self.runtime.tabs.id_at(index)
    }
}

/// The workspace book's calls: the book and its file, the recipes the tabs
/// show, and the desk's autosave, tab close and workspace menu.
impl<S: TabShell + 'static, C: ArrangementChrome<S>> WorkspaceOwner for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn persist_workspace_layouts(&mut self) -> Result<bool, PersistError> {
        let layouts = self.runtime.workspace.files.layouts_mut();
        quantick_stores::market_settings::commit_layouts(layouts)
            .map_err(|error| PersistError::failed(error.to_string()))
    }
    fn unsaved_script(&self) -> Option<ScriptQuestion> {
        let script = self.script_editor.editor().unsaved()?;
        let charts = crate::indicator_ops::focused_editor_pane(self.runtime).charts(&script.id);
        Some(ScriptQuestion {
            name: self.script_editor.name().to_owned(),
            at_stake: self.script_editor.at_stake(charts),
            refusal: None,
        })
    }
    fn focused_bar_spec(&self, tab: u64) -> Option<BarConfiguration> {
        let pane = self.runtime.tabs.by_id(tab)?.focused_pane();
        Some(pane.chosen_spec())
    }
    fn creation_layout(&mut self, tab: u64, apply: bool) -> Result<(), OwnerFault> {
        self.layout()
            .workspace_starter(tab, apply)
            .map_err(|error| OwnerFault::new(error.to_string()))?;
        if !apply {
            book_upkeep::observe_tab(self, tab);
        }
        Ok(())
    }
    fn workspace_store(&mut self) -> Option<&mut WorkspaceBookStore> {
        Some(self.runtime.workspace.files.book_mut())
    }
    fn workspace_store_ref(&self) -> Option<&WorkspaceBookStore> {
        Some(self.runtime.book())
    }
    fn show_tab_recipe(&mut self, tab: u64, recipe: &WorkspaceRecipe, told: bool) {
        book_upkeep::show_recipe_as(self, tab, recipe, told);
        self.layout().follow_market_changes(instant_now());
    }
    fn follow_workspace_owner(&mut self, _tab: u64) {
        self.layout().follow_market_changes(instant_now());
    }
    fn persist_workspace_autosave(&mut self, on: bool) -> Result<(), PersistError> {
        (self.commit_desk(DeskWrite::AutoSave(on)))
            .then_some(())
            .ok_or_else(|| PersistError::failed("the desk file was not written"))
    }
    fn close_market_tab(&mut self, tab: u64, close: bool) -> bool {
        // Without asking; with `close` false it only answers whether it would.
        let Some(index) = self.runtime.tabs.position(tab) else {
            return false;
        };
        if !close {
            return self.runtime.tabs.plan_close(index).is_ok();
        }
        let (_, closed) = self.arrangement().apply_tab_action(Action::Close(index));
        let any = closed.is_some();
        self.chrome.settle_strip(closed, self.runtime.tz);
        any
    }
    fn other_windows(&self) -> Vec<String> {
        let windows = self.runtime.tabs.windows();
        // With the main window already gone, the one closing is the last.
        if windows.window(WindowId::ROOT).is_none() {
            return Vec::new();
        }
        let others = (windows.windows().iter()).filter(|window| window.id != WindowId::ROOT);
        others
            .map(|window| {
                let held: Vec<u64> = window.tabs().iter().map(|tab| tab.0).collect();
                let symbols = self.tab_symbols(&held).join(", ");
                let title = quantick_platform::window_title(window.id.0);
                format!("{title} ({symbols})")
            })
            .collect()
    }
    fn tab_leave_block(&self, tab: u64) -> Option<String> {
        let tab = self.runtime.tabs.by_id(tab)?;
        tab.paper.account().borrow().leave_block()
    }
    fn workspace_menu(&mut self) -> Option<(&mut WorkspaceMenuState, bool)> {
        let dark = self.runtime.theme().dark;
        Some((self.chrome.workspace_menu(), dark))
    }
    fn tab_symbols(&self, tabs: &[u64]) -> Vec<String> {
        tab_record::symbols_of(&self.runtime.tabs, tabs)
    }
}

/// The annotate tier's tabs and panes, and the preset bank new objects open with.
impl<S: TabShell + 'static, C> AnnotateOwner for WorkspaceOwners<'_, S, C>
where
    S::Pane: AnnotatedPane,
{
    fn tab_count(&self) -> usize {
        self.runtime.tabs.len()
    }
    fn drawing_side(&self, index: usize) -> PaneSide {
        self.runtime.tabs[index].drawing_side()
    }
    fn time_pane_count(&self, index: usize) -> usize {
        self.runtime.tabs[index].time_panes.len()
    }
    fn sides(&self, index: usize) -> Vec<PaneSide> {
        self.runtime.tabs[index].sides().collect()
    }
    fn new_drawing(&self, index: usize, side: PaneSide, tool: DrawingTool) -> NewDrawing {
        let pane = &self.runtime.tabs[index].pane(side).drawings;
        pane.preset_context(&*self.presets).new_drawing(tool)
    }
    fn pane_mut(&mut self, index: usize, side: PaneSide) -> &mut dyn AnnotatedPane {
        let tab = self.runtime.tabs.runtime_mut(index);
        tab.pane_mut(side)
    }
}

/// The order-flow panel's calls resolve the tab among the workspace's own,
/// read the lights from its theme and ask the chrome whether the flow pane
/// was on screen, or the canvas whether it stands in its own OS window.
impl<S: TabShell + 'static, C: ArrangementChrome<S>> OrderflowSettingsOwner
    for WorkspaceOwners<'_, S, C>
{
    fn panel_seat(&mut self, tab: u64) -> Result<PanelSeat<'_>, ControlError> {
        let index = tab_index(&self.runtime.tabs, Some(WireU64::new(tab)))?;
        let lights_offered = self.runtime.theme().has_lit_flow();
        let (tab, folds) = (self.runtime.tabs.with_panel_folds(index))
            .ok_or_else(|| ControlError::invalid_request("the tab closed while the call ran"))?;
        let flow_shown = self.chrome.flow_band_drawn(tab) || tab.canvas.flow_in_own_window();
        let view = (tab.flow_pane.orderflow.as_mut())
            .ok_or_else(|| ControlError::invalid_request("the flow pane has no tape"))?;
        Ok(PanelSeat {
            panel: &mut view.settings_panel,
            folds,
            asset: &tab.core.symbol,
            flow_shown,
            lights_offered,
        })
    }
}

/// What the tab shows now, as a recipe.
#[must_use]
pub fn live_recipe<S: TabShell + 'static>(
    runtime: &WorkspaceRuntime<S>,
    id: u64,
) -> Option<WorkspaceRecipe>
where
    S::Flow: ConfigDoor,
{
    let tab = runtime.tabs.by_id(id)?;
    let (style, window) = (&runtime.style, &runtime.footprint_config);
    let layouts = runtime.workspace.files.layouts().book();
    let recipe = tab
        .canvas
        .with_canvas(shown_recipe(tab, style, window, layouts));
    Some(recipe.cut_to_canvas(&tab.canvas.state, &tab.canvas.seats))
}

/// Reading a tab into a recipe and putting a recipe on a tab, for the book's
/// upkeep (`quantick_workspace::book_upkeep`).
impl<S: TabShell + 'static, C: LayoutChrome<S>> TabRecipeHost for WorkspaceOwners<'_, S, C>
where
    S::Flow: ConfigDoor,
{
    fn recipe_book(&self) -> (&WorkspaceBook, &TabRecipeSync) {
        self.runtime.workspace.files.book().parts()
    }
    fn recipe_book_mut(&mut self) -> (&mut WorkspaceBook, &mut TabRecipeSync) {
        self.runtime.workspace.files.book_mut().parts_mut()
    }
    fn recipe_tabs(&self) -> Vec<u64> {
        let tabs = self.runtime.tabs.iter_with_ids();
        tabs.map(|(id, _)| id).collect()
    }
    fn active_recipe_tab(&self) -> u64 {
        self.runtime.tabs.active_id()
    }
    fn tab_settled(&self, id: u64) -> bool {
        self.runtime.tabs.by_id(id).is_some_and(|tab| {
            tab.panes().all(|(pane, _)| pane.layout_seeded())
                && tab.time_panes.len() >= tab.canvas.layout.preset().time_panes()
        })
    }
    fn live_recipe(&self, id: u64) -> Option<WorkspaceRecipe> {
        live_recipe(self.runtime, id)
    }
    fn recipe_tab_symbol(&self, id: u64) -> Option<String> {
        let tab = self.runtime.tabs.by_id(id);
        tab.map(|tab| tab.core.symbol.clone())
    }
    fn recipe_tab_layout(&self, id: u64) -> Option<String> {
        let layouts = self.runtime.layout_state();
        let shown = layouts.pane_layout(id, PaneSide::Flow);
        Some(layouts.layouts().get(shown)?.name.clone())
    }
    fn new_tab_recipe(&self, id: u64) -> WorkspaceRecipe {
        let indicators = &self.runtime.layout_state().layouts().active().indicators;
        tab_record::new_tab_recipe(self.runtime.tabs.by_id(id), self.config, indicators)
    }
    fn recipe_signal(&self, id: u64) -> u64 {
        let (runtime, tab) = (&*self.runtime, self.runtime.tabs.by_id(id));
        let revision = runtime.workspace.files.layouts().revision();
        tab_record::recipe_signal(tab, revision, &runtime.style, &runtime.footprint_config)
    }
    fn pin_tab_footprint(&mut self, id: u64) {
        let runtime = &mut *self.runtime;
        let (window, tabs) = (&runtime.footprint_config, &mut runtime.tabs);
        let panes = tabs
            .by_id_mut(id)
            .into_iter()
            .flat_map(|tab| tab.panes_mut());
        for pane in panes {
            pane.presentation.footprint.config.pin_current_style(window);
        }
    }
    fn apply_recipe_canvas(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_canvas(self.runtime, id, recipe);
        self.apply_recipe_switches(id, recipe);
    }
    fn apply_recipe_switches(&mut self, id: u64, recipe: &WorkspaceRecipe) {
        apply_recipe_switches(self.runtime, id, recipe, &(self.layers)());
    }
    fn apply_recipe_indicators(&mut self, id: u64, recipe: &WorkspaceRecipe, told: bool) {
        self.layout().ops().show_recipe(id, recipe, told);
    }
}

fn apply_recipe_canvas<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    id: u64,
    recipe: &WorkspaceRecipe,
) where
    S::Flow: ConfigDoor,
{
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    // The recipe's bar rules win where it names one; elsewhere a pane keeps its own.
    let saved = saved_tab_of(tab);
    let bars = recipe.context_bars_over(&saved.context_bars);
    let mut opening = quantick_stores::ui_state::saved_context_bars(&bars, None);
    // The feed may refuse a rule that is no interval, so `apply_recipe_switches`
    // puts those once the chart stands; until then it opens on the default.
    for rule in &mut opening {
        if rule.time_interval_ms().is_none() {
            *rule = TIME.of(quantick_engine::DEFAULT_TIME_INTERVAL_MS);
        }
    }
    let legends = LegendFold {
        flow: tab.flow_pane.legend_collapsed,
        time: tab.time_pane().is_some_and(|pane| pane.legend_collapsed),
    };
    tab.restore_canvas(
        CanvasLayout::of_recipe(recipe),
        recipe.split_fraction,
        CanvasCollapseRestore {
            context: recipe.context_collapsed,
            flow: recipe.flow_collapsed,
            heights: &recipe.context_heights,
            collapsed_slots: &recipe.context_panes_collapsed,
        },
        None,
        &opening,
        legends,
    );
    let model = &mut tab.canvas.model;
    lay_recipe_canvas(&mut model.state, &mut model.seats, recipe);
    let mut monitors = quantick_platform::monitors();
    monitors.push(quantick_workspace::canvas::PRIMARY_MONITOR.to_owned());
    let area = tab.canvas.area();
    tab.canvas.state.settle_monitors(&monitors, area);
}

fn apply_recipe_switches<S: TabShell + 'static>(
    runtime: &mut WorkspaceRuntime<S>,
    id: u64,
    recipe: &WorkspaceRecipe,
    registered: &LayerRegistry,
) where
    S::Flow: ConfigDoor,
{
    let window = &runtime.footprint_config;
    let Some(tab) = runtime.tabs.by_id_mut(id) else {
        return;
    };
    let before = tab.flow_pane.layer_read().mask(&runtime.style);
    let saved = saved_tab_of(tab);
    if let Some(styles) = &recipe.candle_styles {
        tab.restore_candle_styles(styles);
    }
    tab_record::put_bar_rules(&saved, recipe, |address, spec| {
        let set = tab.set_pane_bar_spec(address, spec);
        set.map(drop)
            .map_err(|error| ModelError::host(error.to_string()))
    });
    for (pane, side) in tab.panes_with_sides_mut() {
        // The record reads the trail's view.
        let write = PaneMenuWrite::of(&mut **pane, LaneSide::Trail);
        let (pane, index) = (write, side.index());
        tab_record::put_pane_recipe(pane, recipe, index, registered.layers(), window);
    }
    // The workspace moved these switches, not the trader: no chart default.
    let after = tab.flow_pane.layer_read().mask(&runtime.style);
    let filed = runtime.workspace.files.layers_mut();
    filed.settle(id, before, after);
}
