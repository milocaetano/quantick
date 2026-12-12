//! Where a chart pane's menu and header choices land: the write twin of
//! [`crate::pane_menu`].
//!
//! Contract: the pane lends [`PaneMenuWrite`], its writable fields borrowed one
//! by one, and the window lends [`MenuWindow`], its hosts. [`apply_menu`] runs
//! a canvas or axis menu choice through the pane model's admission
//! (`quantick_chart_interaction::pane::update`) and executes what it admits;
//! [`apply_header`] carries out a press on the pane's header. What only the app
//! can carry out (the tool rail, the caret, the objects manager) comes back in
//! [`MenuOutcome`]. The order-flow owner is reached through [`PaneMenuFlow`],
//! so a new choice lands here and adds at most one door method in the app.
//! [`menu_read`] derives the facts the canvas menu reads from the same fields.

use std::borrow::BorrowMut;
use std::time::Instant;

use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::pane_header::HeaderIntent;
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::pane_switch::{self, FLIP_ON_DRAG, PANE_SWITCHES};
use quantick_chart::price_view::PriceView;
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::{Effect, Intent, MenuIntent, Model, ObjectAction, update};
use quantick_chart_interaction::pane_menu::TapeFact;
use quantick_control_handlers::bubble_scale::sample_target;
use quantick_drawings::gesture::{PaneGestures, PlacementDefaults};
use quantick_drawings::{
    DRAWING_TOOLS, DeleteOutcome, Drawing, DrawingBand, DrawingId, DrawingTool, Drawings,
    ObjectEdit, PresetHost,
};
use quantick_layers::{LayerActions, set_visible};
use quantick_orderflow::{BubbleScaleTarget, LaneView, LaneWindow};
use quantick_paper::PaperAccount;
use quantick_session::paper::TabPaper;
use quantick_session::strategies::{PaneStrategies, TabStrategies};
use quantick_sources::config::FeedCapabilities;
use quantick_stores::market_settings::{DrawingKey, MarketSettingsStore};
use quantick_workspace::orderflow_panel::OrderFlowPanel;

use crate::drawing_chrome::DrawingChromeAsk;
use crate::pane_layers::{FlowLayers, PaneLayerRead, PaneLayerWrite};
use crate::pane_menu::{PaneMenuRead, drawing_fact};

/// The order-flow owner as the pane's menus and header reach it, beyond the
/// layer policy's config door. The panel is lent whole, so a new panel switch
/// needs no new method.
pub trait PaneMenuFlow: FlowLayers {
    /// FLOW's execution is running, so its opening-scale preference applies.
    fn flow_execution_active(&self) -> bool;
    fn ignore_flow_opening(&self) -> bool;
    fn set_ignore_flow_opening(&mut self, ignore: bool) -> bool;
    /// How much market time the tape shows, and in which language it was
    /// asked for.
    fn live_lane_window(&self) -> LaneWindow;
    /// The tape's window as the asset files it.
    fn lane_window_setting(&self) -> LaneWindow;
    /// Choose how the tape's window is decided: a preset, a custom duration,
    /// or back to following the bars. A setting of the asset on screen, even
    /// when the wheel already shows that window.
    fn set_live_lane_window(&mut self, window: LaneWindow);
    /// Show `view`, from any view, through the one write the header's
    /// switches and their keys share. Answers whether it changed.
    fn set_lane_view(&mut self, view: LaneView) -> bool;
    /// Answers whether the gain changed; a refused gain changes nothing, so
    /// it never marks the asset dirty.
    fn set_bubble_display_scale(&mut self, target: BubbleScaleTarget, value: f32) -> bool;
    fn settings_panel_mut(&mut self) -> &mut OrderFlowPanel;
}

/// The pane's fields a choice writes, borrowed one by one.
pub struct PaneMenuWrite<'a, F> {
    /// The layer switches, the drawings and the order-flow owner, with the pane's id.
    pub layer: PaneLayerWrite<'a, F>,
    pub model: &'a mut Model,
    pub gestures: &'a mut PaneGestures,
    pub price_view: &'a mut PriceView,
    /// The bars a re-armed strategy warms up on.
    pub series: PaneSeriesRead<'a>,
    /// Where the pane's drawings are filed; `None` before the pane has a market.
    pub drawings_key: Option<&'a DrawingKey>,
}

/// The window's hosts a choice writes. `now` is passed in so this crate reads
/// no clock.
pub struct MenuWindow<'a, A> {
    pub layer_actions: &'a mut LayerActions,
    pub market: &'a mut MarketSettingsStore,
    pub strategies: &'a mut TabStrategies<DrawingId>,
    pub paper: &'a mut TabPaper<A>,
    pub presets: &'a dyn PresetHost,
    /// The tool rail keeps a placing tool armed after it places.
    pub repeat: bool,
    pub now: Instant,
}

impl<'a, A> MenuWindow<'a, A> {
    /// The window as a named call lends it, its hosts in one call.
    pub fn new(
        (market, layer_actions): (&'a mut MarketSettingsStore, &'a mut LayerActions),
        (strategies, paper): (&'a mut TabStrategies<DrawingId>, &'a mut TabPaper<A>),
        presets: &'a dyn PresetHost,
        repeat: bool,
        now: Instant,
    ) -> Self {
        Self {
            layer_actions,
            market,
            strategies,
            paper,
            presets,
            repeat,
            now,
        }
    }
}

/// What a choice asks of hosts only the app holds.
#[derive(Debug, Default)]
pub struct MenuOutcome {
    /// Placing finished: the tool rail goes back to the pointer.
    pub arm_pointer: bool,
    /// A words object was placed: put the caret in it.
    pub begin_text_edit: bool,
    /// The objects list's ask, for the drawing chrome of this pane.
    pub objects: Option<DrawingChromeAsk>,
    /// The pane has no owner for the choice (a tape row on a pane without
    /// one), so nothing changed: a named call refuses it.
    pub missed: bool,
}

/// Apply one menu choice: the model admits it, then each admitted effect
/// writes the pane or the window.
pub fn apply_menu<F: PaneMenuFlow, A: BorrowMut<PaperAccount>>(
    mut pane: PaneMenuWrite<'_, F>,
    mut window: MenuWindow<'_, A>,
    choice: MenuIntent,
) -> MenuOutcome {
    let drawings = &*pane.layer.drawings;
    let drawing = (choice.drawing_id())
        .and_then(|id| drawings.index_of(id))
        .map(|index| drawing_fact(&drawings.items()[index]));
    let mut outcome = MenuOutcome::default();
    for effect in update(pane.model, Intent::Menu { choice, drawing }) {
        if let Effect::Menu(intent) = effect {
            execute(&mut pane, &mut window, intent, &mut outcome);
        }
    }
    outcome
}

/// The one place a menu's choice writes. Each arm calls the same pane
/// operation the click called before menus answered with intents. That is not
/// a claim that each is a control-plane capability: several (the anchored
/// VWAP's place; select and delete of a drawing; the strategy seat's add,
/// disarm, re-arm and remove, where control has only
/// `trade.strategy.select`; clear objects) have no control capability today,
/// a gap that predates this apply site. Drawing and strategy choices name the
/// drawing by id and do nothing if it is gone.
fn execute<F: PaneMenuFlow, A: BorrowMut<PaperAccount>>(
    pane: &mut PaneMenuWrite<'_, F>,
    window: &mut MenuWindow<'_, A>,
    intent: MenuIntent,
    outcome: &mut MenuOutcome,
) {
    let (id_of_pane, flow) = (pane.layer.pane, pane.layer.orderflow.as_deref_mut());
    match intent {
        MenuIntent::SetLayerVisible { layer, visible } => {
            set_visible(&mut pane.layer, layer, visible, window.layer_actions);
        }
        MenuIntent::SetPriceInverted(inverted) => pane.price_view.set_inverted(inverted),
        MenuIntent::SetPaneSwitch { id, on } => {
            outcome.missed = pane_switch::set(pane.price_view, &id, on, PANE_SWITCHES).is_none();
        }
        MenuIntent::SetFlipOnDrag(on) => drop((FLIP_ON_DRAG.write)(pane.price_view, on)),
        MenuIntent::SetBarProgress(on) => window.layer_actions.bar_progress = Some(on),
        MenuIntent::LockMark(pick) => window.paper.pick_lock_mark(pick),
        MenuIntent::SetDrawingAutosave(on) => {
            if let Some(key) = pane.drawings_key {
                window.market.set_drawing_autosave(key, on, window.now);
            }
        }
        MenuIntent::SetIgnoreFlowOpening(ignore) => match flow {
            Some(flow) => _ = flow.set_ignore_flow_opening(ignore),
            None => outcome.missed = true,
        },
        // The pane model recorded these as asks of the window.
        MenuIntent::OpenFootprintSettings
        | MenuIntent::OpenDiscipline
        | MenuIntent::OpenLayerSettings(_)
        | MenuIntent::ToggleIndicatorHidden(_) => {}
        MenuIntent::SetLaneWindow(lane) => match flow {
            Some(flow) => flow.set_live_lane_window(lane),
            None => outcome.missed = true,
        },
        MenuIntent::Place { tool, point } => {
            let Some(tool) = DRAWING_TOOLS.into_iter().find(|entry| entry.id() == tool) else {
                return;
            };
            let defaults = PlacementDefaults {
                presets: window.presets,
                repeat: window.repeat,
            };
            let drawings = &mut *pane.layer.drawings;
            let completion =
                (pane.gestures).place_point(drawings, tool, &DrawingBand::Price, point, defaults);
            outcome.arm_pointer |= completion.arm_pointer;
            outcome.begin_text_edit |= completion.begin_text_edit;
        }
        MenuIntent::SelectDrawing(id) => {
            if let Some(index) = pane.layer.drawings.index_of(id) {
                pane.layer.drawings.select(Some(index));
            }
        }
        // The edit `annotate.drawing.set` applies, refusals included.
        MenuIntent::RenameDrawing { id, name } => {
            let _ = ObjectEdit::Rename(name).apply(pane.layer.drawings, id);
        }
        MenuIntent::SetDrawingLocked { id, locked } => {
            let _ = ObjectEdit::SetLocked(locked).apply(pane.layer.drawings, id);
        }
        MenuIntent::SetDrawingHidden { id, hidden } => {
            let _ = ObjectEdit::SetHidden(hidden).apply(pane.layer.drawings, id);
        }
        MenuIntent::DeleteDrawing(id) => {
            let Some(index) = pane.layer.drawings.index_of(id) else {
                return;
            };
            pane.layer.drawings.select(Some(index));
            if pane.layer.drawings.delete_selected(false) == DeleteOutcome::Deleted {
                // The instance dies with its drawing, immediately — not on the
                // next closed bar, which a quiet tape may never bring.
                window
                    .strategies
                    .pane_mut(id_of_pane)
                    .remove_for_drawing(id);
            }
        }
        MenuIntent::StrategyAdd(id) => {
            if pane.layer.drawings.index_of(id).is_some() {
                window.strategies.pane_mut(id_of_pane).request_popup(id);
            }
        }
        // The drawing went without its strategy being swept yet: the seat
        // that asked is gone, so nothing is done in its name.
        MenuIntent::StrategyDisarm(id)
        | MenuIntent::StrategyRearm(id)
        | MenuIntent::StrategyRemove(id)
            if pane.layer.drawings.index_of(id).is_none() => {}
        MenuIntent::StrategyDisarm(id) => window.strategies.pane_mut(id_of_pane).disarm(id),
        MenuIntent::StrategyRearm(id) => {
            let series = pane.series;
            (window.strategies.pane_mut(id_of_pane)).rearm(id, |depth| series.warmup_bars(depth));
        }
        MenuIntent::StrategyRemove(id) => {
            window
                .strategies
                .pane_mut(id_of_pane)
                .remove_for_drawing(id);
        }
        MenuIntent::ObjectsAsk(action) => {
            outcome.objects = Some(objects_ask(pane.layer.drawings, action));
        }
    }
}

/// An objects-list choice, from the submenu or the manager window, as the
/// drawing chrome takes it: select and delete by the row it resolves now, and
/// eye, lock and front as the by-id [`ObjectEdit`] MCP sends.
pub fn objects_ask(drawings: &Drawings<DrawingTool>, action: ObjectAction) -> DrawingChromeAsk {
    let mut ask = DrawingChromeAsk::default();
    let edit = |id, edit: fn(&Drawing<DrawingTool>) -> ObjectEdit| {
        drawings.shown_by_id(id).map(|drawing| (id, edit(drawing)))
    };
    match action {
        ObjectAction::Select(id) => ask.manager_select = drawings.index_of(id),
        ObjectAction::ToggleHidden(id) => {
            ask.object_edit = edit(id, |drawing| ObjectEdit::SetHidden(!drawing.hidden));
        }
        ObjectAction::ToggleLocked(id) => {
            ask.object_edit = edit(id, |drawing| ObjectEdit::SetLocked(!drawing.locked));
        }
        ObjectAction::BringToFront(id) => ask.object_edit = edit(id, |_| ObjectEdit::BringToFront),
        ObjectAction::Delete(id) => ask.manager_delete = drawings.index_of(id),
        ObjectAction::DeleteAll => ask.delete_all = true,
    }
    ask
}

/// Carry out a press on the pane's header, through the door each control
/// shares with its key, its menu and its named call.
pub fn apply_header<F: PaneMenuFlow>(
    pane: PaneMenuWrite<'_, F>,
    actions: &mut LayerActions,
    intent: HeaderIntent,
) {
    if let Some(ask) = intent.ask() {
        pane.model.ask(ask);
        return;
    }
    let mut layer = pane.layer;
    if let HeaderIntent::SetLayer(toggle, on) = intent {
        set_visible(&mut layer, toggle.layer(), on, actions);
        return;
    }
    let Some(flow) = layer.orderflow else {
        return;
    };
    match intent {
        HeaderIntent::SetLights(on) => {
            flow.settings_panel_mut().set_lights(on);
        }
        HeaderIntent::SetLaneWindow(window) => flow.set_live_lane_window(window),
        HeaderIntent::SetView(view) => {
            flow.set_lane_view(view);
        }
        HeaderIntent::SetSample(sample, scale) => {
            flow.set_bubble_display_scale(sample_target(sample).into(), scale);
        }
        // Answered above.
        HeaderIntent::SetLayer(..)
        | HeaderIntent::OpenLayerSettings(_)
        | HeaderIntent::ToggleSettings => {}
    }
}

/// The pane's fields the canvas menu reads, lent beside its menu state.
pub struct MenuPane<'a, F> {
    pub layers: PaneLayerRead<'a, F>,
    pub indicators: &'a IndicatorViews,
    pub series: PaneSeriesRead<'a>,
    /// The press that opened the menu landed on the tape.
    pub on_tape: bool,
    /// The tape's reference time the last frame drew at.
    pub lane_reference_ms: Option<i64>,
    pub drawings_key: Option<&'a DrawingKey>,
}

/// The canvas menu's read: the tape's section only when it opened on the
/// tape, FLOW's opening preference only on a tick chart whose flow execution
/// runs, and drawing autosave on for a pane with no key to file under.
pub fn menu_read<'a, F: PaneMenuFlow>(
    pane: MenuPane<'a, F>,
    market: &MarketSettingsStore,
    strategies: Option<&'a PaneStrategies<DrawingId>>,
    capabilities: FeedCapabilities,
    style: &'a ChartStyle,
) -> PaneMenuRead<'a, F> {
    let flow = pane.layers.orderflow;
    let tape = flow.filter(|_| pane.on_tape).map(|flow| TapeFact {
        window: flow.live_lane_window(),
        reference_ms: pane.lane_reference_ms,
        window_setting: flow.lane_window_setting(),
    });
    let tick_chart = pane.layers.state.tick_membership().is_some();
    let flow_opening = flow
        .filter(|flow| tick_chart && flow.flow_execution_active())
        .map(|flow| flow.ignore_flow_opening());
    PaneMenuRead {
        drawing_autosave: (pane.drawings_key).is_none_or(|key| market.drawing_autosave(key)),
        drawings: pane.layers.drawings,
        indicators: pane.indicators,
        strategies,
        series: pane.series,
        layers: pane.layers,
        capabilities,
        style,
        flow_opening,
        flow_settings: flow.is_some(),
        tape,
    }
}

#[cfg(test)]
#[path = "pane_menu_apply_tests.rs"]
mod tests;
