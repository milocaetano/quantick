//! One deterministic chart-pane interaction owner. UI adapters supply hit-test facts;
//! the update owns navigation, selection, menu lifetime and confirmation decisions.
use crate::drawing_model::{ChartPoint, DrawingId};
use crate::pane_ask::PaneAsk;
use crate::viewport::Viewport;
use quantick_layers::ChartLayer;
use quantick_orderflow_core::lane_window::LaneWindow;
use std::cell::Cell;
use std::rc::Rc;

/// Shared by the pane and its drawing store. There is one authoritative stable identity,
/// even when a store reorders its objects or an agent selects through the store API.
#[derive(Debug, Clone, Default)]
pub struct Selection(Rc<Cell<Option<DrawingId>>>);
impl Selection {
    #[must_use]
    pub fn get(&self) -> Option<DrawingId> {
        self.0.get()
    }
    pub fn set(&self, id: Option<DrawingId>) {
        self.0.set(id);
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ObjectAction {
    Select(DrawingId),
    ToggleHidden(DrawingId),
    ToggleLocked(DrawingId),
    BringToFront(DrawingId),
    Delete(DrawingId),
    DeleteAll,
}

/// Menu commands name domain identities, never mutable collection positions.
///
/// Wire contract: the variants that are not `#[serde(skip)]` are the choices
/// `chart.pane_menu.invoke` takes, snake_case and externally tagged
/// (`{"set_price_inverted": true}`), so a new boolean or select row needs no
/// capability of its own: its variant joins the schema when it regenerates.
/// A choice that names a drawing, a placement or a window to open stays off
/// the wire.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MenuIntent {
    /// Has its own capability, `layers.visibility.set`, by registered layer id.
    #[serde(skip)]
    SetLayerVisible {
        layer: ChartLayer,
        visible: bool,
    },
    SetPriceInverted(bool),
    /// Set the pane switch `id` (a registered per-pane on/off setting, such
    /// as `flip_on_drag`); an id no switch registers changes nothing.
    SetPaneSwitch {
        id: String,
        on: bool,
    },
    /// Set the pane choice `id` (a registered per-pane setting of named
    /// values) to `value`; an id or value no choice takes changes nothing.
    /// Off the wire until a generic pane-setting call carries it.
    #[serde(skip)]
    SetPaneChoice {
        id: String,
        value: String,
    },
    /// The `flip_on_drag` switch under the choice it was published as; the
    /// wire keeps accepting it, the menu offers [`Self::SetPaneSwitch`].
    SetFlipOnDrag(bool),
    /// Switch the forming bar's progress on the market's last-price tag.
    SetBarProgress(bool),
    /// Persist drawings independently of workspace configuration. The window
    /// runs it as `chart.drawings.autosave.set`, which writes before it answers.
    #[serde(skip)]
    SetDrawingAutosave(bool),
    SetIgnoreFlowOpening(bool),
    #[serde(skip)]
    OpenFootprintSettings,
    /// The trading lock's Discipline window, from the price axis's day-lock
    /// section.
    #[serde(skip)]
    OpenDiscipline,
    /// Open the flow pane's settings panel on the section that configures
    /// `layer`, the door its header glyph uses.
    #[serde(skip)]
    OpenLayerSettings(ChartLayer),
    /// The tape's window as a human types it ([`LaneWindow::parse`]): `auto`
    /// or a duration such as `90s`; the setter clamps it.
    SetLaneWindow(
        #[serde(with = "lane_window_wire")]
        #[schemars(with = "String")]
        LaneWindow,
    ),
    #[serde(skip)]
    Place {
        // Skipped again so the derive borrows nothing for `'static`.
        #[serde(skip)]
        tool: &'static str,
        point: ChartPoint,
    },
    #[serde(skip)]
    ToggleIndicatorHidden(u64),
    #[serde(skip)]
    SelectDrawing(DrawingId),
    #[serde(skip)]
    RenameDrawing {
        id: DrawingId,
        name: String,
    },
    #[serde(skip)]
    SetDrawingLocked {
        id: DrawingId,
        locked: bool,
    },
    #[serde(skip)]
    SetDrawingHidden {
        id: DrawingId,
        hidden: bool,
    },
    #[serde(skip)]
    DeleteDrawing(DrawingId),
    #[serde(skip)]
    StrategyAdd(DrawingId),
    #[serde(skip)]
    StrategyDisarm(DrawingId),
    #[serde(skip)]
    StrategyRearm(DrawingId),
    #[serde(skip)]
    StrategyRemove(DrawingId),
    #[serde(skip)]
    ObjectsAsk(ObjectAction),
    /// The price axis's day-lock section: how the trading lock's marks draw.
    LockMark(LockMarkPick),
    /// How far back the pane paints closed trades; the sources are pane
    /// switches (`trades_live`, `trades_replay`, `trades_broker`).
    SetTradeScope(crate::trade_display::TradeScope),
}

/// [`MenuIntent::SetLaneWindow`] on the wire, through the parser the tape's
/// typed window uses, so a typo is refused rather than guessed.
mod lane_window_wire {
    use quantick_orderflow_core::lane_window::LaneWindow;
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(window: &LaneWindow, out: S) -> Result<S::Ok, S::Error> {
        match window {
            LaneWindow::Auto { .. } => out.serialize_str("auto"),
            LaneWindow::Fixed { ms } => out.collect_str(&format_args!("{ms}ms")),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<LaneWindow, D::Error> {
        let text = String::deserialize(input)?;
        LaneWindow::parse(&text).ok_or_else(|| D::Error::custom("expected `auto` or a duration"))
    }
}

/// One choice the price axis's day-lock section makes; the paper account
/// owns the display it changes.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LockMarkPick {
    /// The lock mark as a dashed line across the pane (`true`) or a tick.
    LockDashed(bool),
    /// Show the break-even mark.
    BreakEven(bool),
    /// The break-even mark as a dashed line across the pane (`true`) or a tick.
    BreakEvenDashed(bool),
}

#[derive(Debug, Clone, Default)]
pub struct MenuState {
    pub on_tape: bool,
    pub price: Option<f64>,
    pub places: Vec<(&'static str, ChartPoint)>,
    pub drawing: Option<DrawingId>,
    pub rename: String,
    pub confirm_clear: bool,
}

#[derive(Debug, Default)]
pub struct Model {
    pub price_axis_mode: (bool, bool),
    pub strip_expanded: Option<u64>,
    /// What this pane asked the window for since the window last took them.
    pub asks: Vec<PaneAsk>,
    pub history: super::pane_history::HistoryState,
    pub viewport: Viewport,
    pub selection: Selection,
    pub menu: MenuState,
    pub tape_drag: crate::tape_drag::TapeDrag,
    pub double_click: DoubleClickGate,
    /// The candles' width the last frame laid out, in pixels — the chart's
    /// left edge to the lane divider: what the live overview fits its bars
    /// across. Zero before the first frame.
    pub candles_px: f32,
    /// A return to live asked for the last price at mid-height. Only the
    /// frame knows the live view's auto-fit, so the frame takes it
    /// ([`Self::take_live_centre`]) and frames the price there.
    pub live_centre: bool,
}

impl Model {
    /// Whether a canvas drag's sideways part moves time. Over the `tape`, and
    /// on candles that follow live, only once the press set off sideways: the
    /// wobble of a price drag must not take either off live. Candles already
    /// off the live edge pan both ways at once.
    pub fn drag_moves_time(
        &mut self,
        pressed_at: Option<f64>,
        travel: [f32; 2],
        tape: bool,
    ) -> bool {
        self.tape_drag.moves_time(pressed_at, travel) || !(tape || self.viewport.follows_live())
    }

    /// Ask the window for `ask`. Asking again before the window takes them
    /// is the same ask: a toggle asked twice in a frame toggles once.
    pub fn ask(&mut self, ask: PaneAsk) {
        if !self.asks.contains(&ask) {
            self.asks.push(ask);
        }
    }

    /// The asks since the last take, in the order asked; each is taken once.
    pub fn take_asks(&mut self) -> Vec<PaneAsk> {
        std::mem::take(&mut self.asks)
    }

    /// Back to live at the spacing the candles have — twice it, up to
    /// [`crate::viewport::MAX_CANDLE_WIDTH`], when `zoom_in` — with the last
    /// price centred by the next frame: the canvas's double click (with
    /// `zoom_in` when the view already follows live), its triple click with
    /// `zoom_in`, and `chart.time_axis.reset`'s live centre.
    /// Always applies, laid out or not: `true`, as the named call reports it.
    pub fn live_centre(&mut self, zoom_in: bool) -> bool {
        self.viewport.snap_to_live();
        if zoom_in {
            self.viewport.zoom(crate::viewport::TRIPLE_CLICK_ZOOM);
        }
        self.live_centre = true;
        true
    }

    /// Whether a return to live is waiting for the frame to centre the last
    /// price; asking answers it once.
    pub fn take_live_centre(&mut self) -> bool {
        std::mem::take(&mut self.live_centre)
    }

    /// A new series: the time view from scratch, and no centring the old
    /// series asked for.
    pub fn reset_series_view(&mut self) {
        self.viewport.reopen();
        self.live_centre = false;
    }

    /// Back to live at the overview spacing across [`Self::candles_px`]:
    /// `chart.time_axis.reset`'s live overview. `false`, and nothing moves,
    /// before a frame laid the candles out.
    pub fn live_overview(&mut self) -> bool {
        let laid_out = self.candles_px > 0.0;
        if laid_out {
            self.viewport.snap_to_live_overview(self.candles_px);
        }
        laid_out
    }
}

/// Fresh facts are supplied at admission time, including when a command is replayed.
#[derive(Debug, Clone)]
pub struct DrawingFact {
    pub id: DrawingId,
    pub name: String,
    pub locked: bool,
}
#[derive(Debug, Clone)]
pub struct ContextPress {
    pub price: f64,
    pub on_tape: bool,
    pub drawing: Option<DrawingFact>,
    pub places: Vec<(&'static str, ChartPoint)>,
}

/// Where a double click in the candles' price band landed, clear of every
/// drawing and overlay line.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CanvasHit {
    /// On a candle's body or wick: the chart settings open, the view stays.
    Candle,
    /// Open canvas: nothing opens, and the view returns to live at the
    /// spacing it had, the last price centred ([`Model::live_centre`]);
    /// already live, it zooms in one notch as well.
    Empty,
}

impl CanvasHit {
    /// Whether this double click asks the window for the chart settings.
    #[must_use]
    pub fn opens_chart_settings(self) -> bool {
        matches!(self, Self::Candle)
    }
}

/// Which repeat of a click on the canvas a frame completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasRepeat {
    /// The second click: what each target's double click always did — on
    /// open canvas, a divider or a drawing a return to live, or, when the
    /// view already follows live, one [`crate::viewport::TRIPLE_CLICK_ZOOM`].
    Double,
    /// The third: after a double click that returned the candles (open
    /// canvas, a divider or a drawing) or the tape to live, that return plus
    /// [`crate::viewport::TRIPLE_CLICK_ZOOM`] on the same side; nothing
    /// anywhere else.
    Triple,
}

impl CanvasRepeat {
    /// From the toolkit's `double` and `triple` click flags; `None` for a
    /// single click.
    #[must_use]
    pub fn of(double: bool, triple: bool) -> Option<Self> {
        match (double, triple) {
            (_, true) => Some(Self::Triple),
            (true, false) => Some(Self::Double),
            (false, false) => None,
        }
    }

    /// Whether this repeat on `hit` asks the window for the chart settings:
    /// only the double click on a candle — the third click asks nothing more.
    #[must_use]
    pub fn opens_chart_settings(self, hit: Option<CanvasHit>) -> bool {
        self == Self::Double && hit.is_some_and(CanvasHit::opens_chart_settings)
    }
}

/// Whether a double or triple click is all clicks on the canvas itself.
///
/// The toolkit pairs any two clicks inside its delay, wherever they land: a
/// click on the drawing rail and the placement click that follows it, or the
/// two anchors of a quickly placed line, would otherwise read as a double
/// click on the chart once the tool disarms — and open the settings or move
/// the view the trader just drew on. A triple counts only after the canvas's
/// own double click returned the candles or the tape to live.
#[derive(Debug, Clone, Copy, Default)]
pub struct DoubleClickGate {
    previous_on_canvas: bool,
    /// What the canvas's previous click counted as.
    counted: Option<CanvasRepeat>,
    /// The counted double click returned the candles or the tape to live
    /// (the reducer sets it): only that double's third click zooms in.
    centred: bool,
    /// That centring double returned the tape, not the candles, to live:
    /// its third click zooms the tape.
    tape: bool,
    last_pass: Option<u64>,
}

/// The click a frame completed anywhere in the window, as the canvas's
/// double click reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowClick {
    /// No click completed this frame.
    None,
    /// A click landed anywhere but this canvas with the primary button free.
    Elsewhere,
    /// This canvas took the click with the primary button free; `repeat`
    /// when the toolkit counted it as the second or third of a run.
    Canvas { repeat: Option<CanvasRepeat> },
}

impl WindowClick {
    /// From the toolkit's frame: whether `any` click completed, whether this
    /// canvas took it `on_canvas` with the primary button free, and which
    /// `repeat` it was ([`CanvasRepeat::of`]).
    #[must_use]
    pub fn of(any: bool, on_canvas: bool, repeat: Option<CanvasRepeat>) -> Self {
        match (any, on_canvas) {
            (false, _) => Self::None,
            (true, false) => Self::Elsewhere,
            (true, true) => Self::Canvas { repeat },
        }
    }
}

impl DoubleClickGate {
    /// Feed every frame the canvas runs: `pass` is the toolkit's frame
    /// counter, `click` this frame's click. Answers the canvas's own repeat
    /// the frame holds: a double click whose two clicks were the canvas's, a
    /// triple whose double centred the price. The toolkit counts a pair that
    /// follows a recent single click as a triple: when that pair's first
    /// click counted nothing, it is the double. A frame the canvas missed
    /// (another tab, a hidden pane) forgets the earlier clicks: whatever the
    /// window was clicked on meanwhile went unseen.
    pub fn observe(&mut self, pass: u64, click: WindowClick) -> Option<CanvasRepeat> {
        let unbroken = self
            .last_pass
            .is_some_and(|last| pass == last || pass == last + 1);
        self.last_pass = Some(pass);
        let previous = self.previous_on_canvas && unbroken;
        let counted = self.counted.filter(|_| previous);
        let centred = self.centred && counted == Some(CanvasRepeat::Double);
        let repeat = match click {
            WindowClick::Canvas {
                repeat: Some(CanvasRepeat::Triple),
            } if centred => Some(CanvasRepeat::Triple),
            WindowClick::Canvas {
                repeat: Some(CanvasRepeat::Double),
            } if previous => Some(CanvasRepeat::Double),
            WindowClick::Canvas {
                repeat: Some(CanvasRepeat::Triple),
            } if previous && counted.is_none() => Some(CanvasRepeat::Double),
            _ => None,
        };
        (self.previous_on_canvas, self.counted, self.centred) = match click {
            WindowClick::None => (previous, counted, centred),
            WindowClick::Elsewhere => (false, None, false),
            WindowClick::Canvas { .. } => (true, repeat, false),
        };
        repeat
    }
}

#[derive(Debug, Clone)]
pub enum Intent {
    PriceAxisMode {
        tape_only: bool,
        native_tape: bool,
    },
    Axis(super::pane_axis::AxisGesture),
    Indicator(super::pane_axis::IndicatorGesture),
    Pan {
        delta: [f32; 2],
        total: usize,
        /// The sideways part moves the tape's own time.
        tape: bool,
        /// The up and down part moves the tape's price axis. Apart from
        /// `tape`: a lane with no time of its own still has its prices.
        tape_price: bool,
        span_px: Option<f32>,
        height: f32,
        auto: Option<(f64, f64)>,
    },
    Zoom {
        factor: f32,
        tape: bool,
    },
    ReturnToLive {
        tape: bool,
        /// The tape already shows live: its double click also zooms in.
        tape_live: bool,
        overlay: Option<u64>,
        /// What a double click in the candles' price band landed on; `None`
        /// for every other target and for the live chip.
        canvas: Option<CanvasHit>,
        /// The canvas's double or triple click; `None` for the live chip.
        repeat: Option<CanvasRepeat>,
    },
    OpenMenu(ContextPress),
    CloseMenu {
        drawing: Option<DrawingFact>,
    },
    RenameDraft {
        text: String,
        blur: bool,
        drawing: Option<DrawingFact>,
    },
    RefreshMenu {
        drawing: Option<DrawingFact>,
    },
    RenameBlur {
        drawing: Option<DrawingFact>,
    },
    AskClear {
        count: usize,
    },
    AnswerClear {
        count: usize,
        answer: bool,
    },
    Menu {
        choice: MenuIntent,
        drawing: Option<DrawingFact>,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    Scale {
        target: super::pane_axis::ScaleTarget,
        action: super::pane_axis::ScaleAction,
    },
    ResizeTape {
        delta: f32,
        width: f32,
    },
    IndicatorSizing {
        slot: u64,
        sizing: super::pane_axis::Sizing,
    },
    PanPrice {
        /// The tape's price axis, else the candles'.
        tape: bool,
        delta_px: f64,
        height: f64,
        auto: (f64, f64),
        /// The drag set off up or down ([`crate::tape_drag::TapeDrag::moves_price`]):
        /// a price framing, not a time pan's wobble.
        price: bool,
    },
    PanTape {
        delta_px: f32,
        span_px: f32,
    },
    ZoomTape(f32),
    TapeLive,
    Menu(MenuIntent),
}

impl MenuIntent {
    /// The ask a menu choice stands for when all it does is ask the window.
    #[must_use]
    pub const fn ask(&self) -> Option<PaneAsk> {
        Some(match self {
            Self::OpenFootprintSettings => PaneAsk::FootprintSettings,
            Self::OpenDiscipline => PaneAsk::Discipline,
            Self::OpenLayerSettings(layer) => PaneAsk::LayerTab(*layer),
            Self::ToggleIndicatorHidden(slot) => PaneAsk::HideIndicator(*slot),
            Self::SetDrawingAutosave(on) => PaneAsk::DrawingAutosave(*on),
            _ => return None,
        })
    }

    /// Stable object identity addressed by this command, when it addresses one.
    #[must_use]
    pub fn drawing_id(&self) -> Option<DrawingId> {
        match self {
            MenuIntent::SelectDrawing(id)
            | MenuIntent::DeleteDrawing(id)
            | MenuIntent::StrategyAdd(id)
            | MenuIntent::StrategyDisarm(id)
            | MenuIntent::StrategyRearm(id)
            | MenuIntent::StrategyRemove(id)
            | MenuIntent::RenameDrawing { id, .. }
            | MenuIntent::SetDrawingLocked { id, .. }
            | MenuIntent::SetDrawingHidden { id, .. }
            | MenuIntent::ObjectsAsk(
                ObjectAction::Select(id)
                | ObjectAction::ToggleHidden(id)
                | ObjectAction::ToggleLocked(id)
                | ObjectAction::BringToFront(id)
                | ObjectAction::Delete(id),
            ) => Some(*id),
            _ => None,
        }
    }
}

fn rename(state: &MenuState, drawing: Option<DrawingFact>) -> Option<Effect> {
    let drawing = drawing.filter(|fact| Some(fact.id) == state.drawing)?;
    (state.rename.trim() != drawing.name).then(|| {
        Effect::Menu(MenuIntent::RenameDrawing {
            id: drawing.id,
            name: state.rename.clone(),
        })
    })
}

/// The single admission/update path for resolved gestures and menu commands.
#[must_use]
pub fn update(model: &mut Model, intent: Intent) -> Vec<Effect> {
    let mut effects = Vec::new();
    match intent {
        Intent::PriceAxisMode {
            tape_only,
            native_tape,
        } => {
            let modes = (tape_only, native_tape);
            if model.price_axis_mode != modes {
                model.price_axis_mode = modes;
                effects.extend([false, true].map(|tape| Effect::Scale {
                    target: super::pane_axis::ScaleTarget::Price { tape },
                    action: super::pane_axis::ScaleAction::Reset,
                }));
            }
        }
        Intent::Axis(gesture) => effects.extend(super::pane_axis::axis(model, gesture)),
        Intent::Indicator(gesture) => effects.extend(super::pane_axis::indicator(model, gesture)),
        Intent::Pan {
            delta,
            total,
            tape,
            tape_price,
            span_px,
            height,
            auto,
        } => {
            if tape {
                if let Some(span_px) = span_px {
                    effects.push(Effect::PanTape {
                        delta_px: delta[0],
                        span_px,
                    });
                }
            } else {
                model.viewport.pan_pixels(delta[0], total);
            }
            if let Some(auto) = auto {
                effects.push(Effect::PanPrice {
                    tape: tape_price,
                    delta_px: f64::from(delta[1]),
                    height: f64::from(height),
                    auto,
                    price: model.tape_drag.moves_price(),
                });
            }
        }
        Intent::Zoom { factor, tape } => {
            if tape {
                effects.push(Effect::ZoomTape(factor));
            } else {
                model.viewport.zoom(factor);
            }
        }
        Intent::ReturnToLive {
            tape,
            tape_live,
            overlay,
            canvas,
            repeat,
        } => {
            // The gate counts a third click only after a double click that
            // returned to live (`DoubleClickGate`), so the triple has one
            // meaning whatever its pointer lands on in the view that double
            // moved: it zooms the side that double returned.
            let zoom = crate::viewport::TRIPLE_CLICK_ZOOM;
            if repeat == Some(CanvasRepeat::Triple) {
                if model.double_click.tape {
                    // Its double already returned the tape to live.
                    effects.push(Effect::ZoomTape(zoom));
                    model.live_centre = true;
                } else {
                    model.live_centre(true);
                }
            } else if tape {
                // Off live the tape's double click returns it and arms the
                // third click; already live, it is the zoom itself. Each
                // centres the last price, as the candles' do; the tape's
                // live chip only returns it, as theirs does.
                model.live_centre |= repeat.is_some();
                if tape_live {
                    effects.push(Effect::ZoomTape(zoom));
                } else {
                    effects.push(Effect::TapeLive);
                    model.double_click.centred = true;
                    model.double_click.tape = true;
                }
            } else if let Some(slot) = overlay {
                model.ask(PaneAsk::IndicatorSettings(slot));
            } else {
                match (canvas, repeat) {
                    // The candle is what the trader means to change: the
                    // settings open over a view left where it was put.
                    (Some(CanvasHit::Candle), _) => {
                        if repeat.is_some_and(|repeat| repeat.opens_chart_settings(canvas)) {
                            model.ask(PaneAsk::ChartSettings);
                        }
                    }
                    // Open canvas, a divider or a drawing: off live, back to
                    // live at the trader's own spacing, the price centred,
                    // and the third click may zoom in. Already live, the
                    // double click on open canvas is the zoom itself — each
                    // further pair zooms again — and arms no third click;
                    // a divider or a drawing only recentres.
                    (_, Some(_)) => {
                        let zoom_in =
                            model.viewport.follows_live() && canvas == Some(CanvasHit::Empty);
                        model.live_centre(zoom_in);
                        model.double_click.centred = !zoom_in;
                        model.double_click.tape = false;
                    }
                    // The live chip.
                    (_, None) => model.viewport.snap_to_live(),
                }
            }
        }
        Intent::OpenMenu(press) => {
            model.menu.price = Some(press.price);
            model.menu.on_tape = press.on_tape;
            model.menu.places = press.places;
            model.menu.rename = press
                .drawing
                .as_ref()
                .map_or_else(String::new, |drawing| drawing.name.clone());
            model.menu.drawing = press.drawing.map(|drawing| drawing.id);
            if let Some(id) = model.menu.drawing {
                model.selection.set(Some(id));
                effects.push(Effect::Menu(MenuIntent::SelectDrawing(id)));
            }
        }
        Intent::CloseMenu { drawing } => {
            effects.extend(rename(&model.menu, drawing));
            model.menu.drawing = None;
            model.menu.rename.clear();
        }
        Intent::RenameDraft {
            text,
            blur,
            drawing,
        } => {
            model.menu.rename = text;
            if blur {
                effects.extend(rename(&model.menu, drawing));
            }
        }
        Intent::RefreshMenu { drawing } => {
            if model.menu.drawing.is_some()
                && drawing.as_ref().map(|fact| fact.id) != model.menu.drawing
            {
                model.menu.drawing = None;
                model.menu.rename.clear();
            }
        }
        Intent::RenameBlur { drawing } => effects.extend(rename(&model.menu, drawing)),
        Intent::AskClear { count } => model.menu.confirm_clear = count > 0,
        Intent::AnswerClear { count, answer } => {
            if model.menu.confirm_clear && count > 0 && answer {
                effects.push(Effect::Menu(MenuIntent::ObjectsAsk(
                    ObjectAction::DeleteAll,
                )));
            }
            model.menu.confirm_clear = false;
        }
        Intent::Menu { choice, drawing } => {
            if let Some(id) = choice.drawing_id() {
                let Some(drawing) = drawing.filter(|drawing| drawing.id == id) else {
                    return effects;
                };
                if matches!(choice, MenuIntent::DeleteDrawing(_)) && drawing.locked {
                    return effects;
                }
                if matches!(
                    choice,
                    MenuIntent::SelectDrawing(_) | MenuIntent::ObjectsAsk(ObjectAction::Select(_))
                ) {
                    model.selection.set(Some(id));
                }
                if matches!(choice, MenuIntent::DeleteDrawing(_)) && model.menu.drawing == Some(id)
                {
                    model.menu.drawing = None;
                    model.menu.rename.clear();
                }
            }
            match choice.ask() {
                Some(ask) => model.ask(ask),
                None => effects.push(Effect::Menu(choice)),
            }
        }
    }
    effects
}

/// A positional address within the flow chart and context stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum PaneSide {
    #[default]
    Flow,
    Time(usize),
}

impl PaneSide {
    /// This side as a [`usize`] address: `0` is the flow pane, `1..` the
    /// context stack in display order.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Flow => 0,
            Self::Time(slot) => slot + 1,
        }
    }

    /// The side a [`usize`] address names. The inverse of [`Self::index`].
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Flow,
            slot => Self::Time(slot - 1),
        }
    }

    /// What the chrome calls this pane: "Flow", "Timeframe", "Timeframe 2".
    ///
    /// The top context chart keeps the bare name every menu and status line
    /// showed while it was the only one; the number appears only where there
    /// is a second chart to tell it from.
    #[must_use]
    pub fn title(self) -> String {
        match self {
            Self::Flow => "Flow".to_owned(),
            Self::Time(0) => "Timeframe".to_owned(),
            Self::Time(slot) => format!("Timeframe {}", slot + 1),
        }
    }
}

#[cfg(test)]
#[path = "pane_tests.rs"]
mod pane_tests;
