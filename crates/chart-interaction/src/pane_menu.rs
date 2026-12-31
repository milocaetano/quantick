//! Read-only, concrete menu descriptions. Renderers carry domain commands unchanged.
use crate::drawing_model::{ChartPoint, DrawingId};
use crate::pane::{DrawingFact, MenuIntent, Model, ObjectAction};
use crate::trade_display::{TRADES_BROKER, TRADES_LIVE, TRADES_REPLAY, TradeDisplay, TradeScope};
use quantick_layers::{ChartLayer, LayerBlock};
use quantick_orderflow_core::lane_window::{
    LaneWindow, MAX_LIVE_LANE_WINDOW_MS, MIN_LIVE_LANE_WINDOW_MS, lane_window_label,
    lane_window_options, lane_window_pick, same_lane_window,
};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Choice(MenuIntent),
    AskClear { count: usize },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trace {
    None,
    Button(&'static str),
    Layer(ChartLayer),
    ChartLayers,
    Clear,
    Object { index: usize, label: &'static str },
}
#[derive(Debug, Clone)]
pub struct Entry {
    pub label: String,
    pub hint: Option<String>,
    pub disabled: Option<String>,
    pub trace: Trace,
    pub kind: Kind,
}
#[derive(Debug, Clone)]
pub enum Kind {
    Button {
        event: Event,
        close: bool,
        small: bool,
    },
    Check {
        checked: bool,
        choice: MenuIntent,
        shortcut: Option<&'static str>,
    },
    Select {
        selected: bool,
        /// What a click asks for; `None` when the line already names what is in
        /// force and a click must change nothing.
        choice: Option<MenuIntent>,
        weak: bool,
    },
    Label {
        small: bool,
        muted: bool,
        amber: bool,
        support: bool,
    },
    Separator,
    Submenu(Vec<Entry>),
    Indent {
        id: &'static str,
        children: Vec<Entry>,
    },
    Scroll {
        maximum_height: f32,
        children: Vec<Entry>,
    },
    Row {
        children: Vec<Entry>,
        reverse: bool,
    },
    Rename(DrawingFact),
    Seconds {
        value: f64,
        minimum: f64,
        maximum: f64,
    },
    Trade(f64),
}
impl Entry {
    fn new(label: impl Into<String>, kind: Kind) -> Self {
        Self {
            label: label.into(),
            kind,
            hint: None,
            disabled: None,
            trace: Trace::None,
        }
    }
    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    fn disabled(mut self, reason: Option<String>) -> Self {
        self.disabled = reason;
        self
    }
    fn trace(mut self, trace: Trace) -> Self {
        self.trace = trace;
        self
    }
}
fn button(
    label: &'static str,
    choice: MenuIntent,
    hint: &'static str,
    trace: &'static str,
) -> Entry {
    Entry::new(
        label,
        Kind::Button {
            event: Event::Choice(choice),
            close: true,
            small: false,
        },
    )
    .hint(hint)
    .trace(Trace::Button(trace))
}
fn heading(label: impl Into<String>) -> Entry {
    Entry::new(
        label,
        Kind::Label {
            small: true,
            muted: true,
            amber: false,
            support: false,
        },
    )
}
/// The way to the trading lock's rules under a rule of its own, on the price
/// axis menu while the lock has marks or the day is locked.
#[must_use]
pub fn discipline_entries() -> [Entry; 2] {
    [
        separator(),
        button(
            "Discipline rules\u{2026}",
            MenuIntent::OpenDiscipline,
            "the trading lock's rules",
            "discipline rules",
        ),
    ]
}

fn separator() -> Entry {
    Entry::new("", Kind::Separator)
}
#[derive(Clone, Copy)]
pub struct LayerFact {
    pub layer: ChartLayer,
    pub blocked: Option<LayerBlock>,
    pub visible: bool,
}
pub fn layer_entry(row: LayerFact) -> Entry {
    let shortcut = match row.layer {
        ChartLayer::Bubbles => Some("Ctrl+B"),
        ChartLayer::Footprint => Some("Ctrl+F"),
        _ => None,
    };
    Entry::new(
        row.layer.label(),
        Kind::Check {
            checked: row.visible,
            choice: MenuIntent::SetLayerVisible {
                layer: row.layer,
                visible: !row.visible,
            },
            shortcut,
        },
    )
    .hint(row.layer.hint())
    .disabled(row.blocked.map(|block| block.explanation.into()))
    .trace(Trace::Layer(row.layer))
}
/// The price gutter's scale choice uses the same grammar as canvas menus.
pub fn inverted_entry(inverted: bool) -> Entry {
    Entry::new("Inverted chart", Kind::Check {
        checked: inverted, choice: MenuIntent::SetPriceInverted(!inverted), shortcut: None,
    }).hint("flip the chart upside down \u{2014} low prices at the top. Also reached by dragging the axis down until the bars flatten and turn over")
}
/// A pane switch's row: checked while `on`; a click sets the other value.
pub fn pane_switch_entry(id: &str, label: &str, hint: &str, on: bool) -> Entry {
    let choice = MenuIntent::SetPaneSwitch {
        id: id.to_owned(),
        on: !on,
    };
    Entry::new(
        label,
        Kind::Check {
            checked: on,
            choice,
            shortcut: None,
        },
    )
    .hint(hint)
}
/// A pane choice's radio submenu over `choices`, `(value, label)` in menu
/// order: the value `picked` is in force, and a click on it changes nothing.
pub fn pane_choice_entry<'a>(
    id: &str,
    label: &str,
    hint: &str,
    choices: impl IntoIterator<Item = (&'a str, &'a str)>,
    picked: &str,
) -> Entry {
    let rows = choices.into_iter().map(|(value, label)| {
        let selected = value == picked;
        let choice = MenuIntent::SetPaneChoice {
            id: id.to_owned(),
            value: value.to_owned(),
        };
        let weak = false;
        Entry::new(
            label,
            Kind::Select {
                selected,
                choice: (!selected).then_some(choice),
                weak,
            },
        )
    });
    Entry::new(label, Kind::Submenu(rows.collect())).hint(hint)
}
/// The axis menu's first row: the forming bar's progress on the last-price
/// tag, a setting of the market the pane shows.
pub fn bar_progress_entry(on: bool) -> Entry {
    Entry::new(BAR_PROGRESS_LABEL, Kind::Check {
        checked: on, choice: MenuIntent::SetBarProgress(!on), shortcut: None,
    }).hint("a second line under the last price: how far the forming bar is from closing \u{2014} the count toward its target, the time left, or the running imbalance. Kept for this market")
    .trace(Trace::Button(BAR_PROGRESS_LABEL))
}
/// The row's label.
pub const BAR_PROGRESS_LABEL: &str = "Bar progress on the price tag";
pub struct TapeFact {
    pub window: LaneWindow,
    pub reference_ms: Option<i64>,
    /// The asset's filed window, which a pick is judged against.
    pub window_setting: LaneWindow,
}
pub struct PlaceFact {
    pub tool: &'static str,
    pub point: ChartPoint,
    pub label: &'static str,
    pub hint: &'static str,
}
pub struct IndicatorFact {
    pub slot: u64,
    pub label: String,
    pub hidden: bool,
}
/// The strategies riding one drawing, as its menu reads them.
pub struct StrategyFact {
    pub status: String,
    /// Some bot here is watching and Disarm would reach it.
    pub disarmable: bool,
    /// Some bot here has ended and Re-arm would reach it.
    pub rearmable: bool,
    /// Some bot here has a retest limit resting.
    pub retest_resting: bool,
    pub footed: bool,
    pub span_alive: bool,
}
pub struct DrawingMenuFact {
    pub drawing: DrawingFact,
    pub label: String,
    pub hidden: bool,
    pub strategy_region: bool,
    pub strategy: Option<StrategyFact>,
}
pub struct ChipFact {
    pub label: String,
    pub hint: Option<String>,
    pub amber: bool,
    pub support: bool,
}
pub struct ObjectFact {
    pub id: DrawingId,
    pub index: usize,
    pub name: String,
    pub selected: bool,
    pub hidden: bool,
    pub locked: bool,
    pub author: Option<String>,
    pub band: Option<ChipFact>,
    pub foreign_market: bool,
    pub off_series: bool,
    pub shared: bool,
    /// Where a migration merged this object from, in the list's words.
    pub origin: Option<String>,
}
pub struct Facts {
    pub drawing_autosave: bool,
    pub layers: Vec<LayerFact>,
    pub flow_opening: Option<bool>,
    /// The pane carries the order-flow settings panel its header's gear opens.
    pub flow_settings: bool,
    pub tape: Option<TapeFact>,
    pub drawing: Option<DrawingMenuFact>,
    pub places: Vec<PlaceFact>,
    pub indicators: Vec<IndicatorFact>,
    pub objects: Vec<ObjectFact>,
    /// The pane's "Show trades" choice.
    pub trades: TradeDisplay,
}

/// The "Show trades" submenu: the scope as three picks, then each source as
/// a check that only filters while some trades are shown.
fn trade_entries(display: TradeDisplay) -> Entry {
    let scope = |label: &'static str, pick: TradeScope, hint: &'static str| {
        Entry::new(
            label,
            Kind::Select {
                selected: display.scope() == pick,
                choice: (display.scope() != pick).then_some(MenuIntent::SetTradeScope(pick)),
                weak: false,
            },
        )
        .hint(hint)
        .trace(Trace::Button(label))
    };
    let off = (!display.shown).then(|| "no trades are shown on this chart".to_owned());
    let source = |label: &'static str, id: &str, on: bool, hint: &str| {
        pane_switch_entry(id, label, hint, on)
            .disabled(off.clone())
            .trace(Trace::Button(label))
    };
    let rows = vec![
        scope(
            "All",
            TradeScope::All,
            "this session's trades and the journaled ones of this market, wherever these bars reach their fills",
        ),
        scope(
            "This session",
            TradeScope::Session,
            "only the trades closed since the app opened",
        ),
        scope(
            "None",
            TradeScope::None,
            "no trade marks; a trade picked in the trades list still shows",
        ),
        separator(),
        heading("sources"),
        source(
            "Live",
            TRADES_LIVE,
            display.live,
            "trades the simulator closed on a live feed",
        ),
        source(
            "Replay",
            TRADES_REPLAY,
            display.replay,
            "trades the simulator closed over a recording",
        ),
        source(
            "Broker",
            TRADES_BROKER,
            display.broker,
            "trades a broker executed",
        ),
    ];
    Entry::new("Show trades", Kind::Submenu(rows))
        .hint("which closed trades this chart marks; journaled ones are hollow, this session's filled")
        .trace(Trace::Button("Show trades"))
}

fn chart_layers(facts: &Facts) -> Vec<Entry> {
    let mut out = Vec::new();
    for row in facts
        .layers
        .iter()
        .copied()
        .filter(|row| !row.layer.on_tape())
    {
        out.push(layer_entry(row));
        if row.blocked.is_none()
            && row.layer == ChartLayer::Bubbles
            && let Some(ignore) = facts.flow_opening
        {
            out.push(Entry::new("", Kind::Indent { id: "candle_opening_scale", children: vec![Entry::new("Exclude first daily region from scale", Kind::Check {
                checked: ignore, choice: MenuIntent::SetIgnoreFlowOpening(!ignore), shortcut: None,
            }).hint("Exclude the opening quantity in the region containing each UTC date's first recorded trade from FLOW sizing. Only that region may exceed the ordinary maximum, with proportional area and its full volume shown. Other regions share the visible full-volume reference. The first recorded trade is not a proven auction. If no other volume is visible, use the full scale. This preference lasts for this pane and does not change Tape.")] }));
        }
    }
    out
}
/// The settings doors, kept together in the main menu right under "chart
/// layers": the footprint's window on every chart, and on the flow pane the
/// gear's panel opened on its L2 or bubbles section.
fn settings_entries(facts: &Facts) -> Vec<Entry> {
    let blocked = |layer: ChartLayer| {
        facts
            .layers
            .iter()
            .find(|row| row.layer == layer)
            .and_then(|row| row.blocked)
            .map(|block| block.explanation.into())
    };
    let mut out = Vec::new();
    if let Some(row) = facts
        .layers
        .iter()
        .find(|row| row.layer == ChartLayer::Footprint)
    {
        out.push(
            button("configure footprint\u{2026}", MenuIntent::OpenFootprintSettings,
                "style, band fineness, imbalance thresholds, POC and badges \u{2014} in their own window", "configure footprint")
            .disabled(row.blocked.map(|block| block.explanation.into())),
        );
    }
    if facts.flow_settings {
        out.push(
            button(
                "configure L2\u{2026}",
                MenuIntent::OpenLayerSettings(ChartLayer::Heatmap),
                "the book's depth map and strip \u{2014} in the gear's panel beside this chart",
                "configure L2",
            )
            .disabled(blocked(ChartLayer::Heatmap)),
        );
        out.push(
            button(
                "configure bubbles\u{2026}",
                MenuIntent::OpenLayerSettings(ChartLayer::Bubbles),
                "the bubbles' size, filter and look \u{2014} in the gear's panel beside this chart",
                "configure bubbles",
            )
            .disabled(blocked(ChartLayer::Bubbles)),
        );
    }
    out
}
fn drawing_entries(fact: &DrawingMenuFact) -> Vec<Entry> {
    let id = fact.drawing.id;
    let mut out = vec![
        heading(&fact.label),
        Entry::new("name this object", Kind::Rename(fact.drawing.clone()))
            .trace(Trace::Button("Rename")),
    ];
    if fact.strategy_region {
        if let Some(strategy) = &fact.strategy {
            out.push(heading(&strategy.status));
            if strategy.disarmable {
                out.push(button("Disarm", MenuIntent::StrategyDisarm(id),
                    if strategy.retest_resting { "stop every bot watching here and cancel any unfilled entry or resting retest limit" } else {
                        "stop every bot watching here and cancel any unfilled entry; an open operation keeps its position and bracket \u{2014} yours to manage" }, "Disarm"));
            }
            if strategy.rearmable {
                out.push(button("Re-arm", MenuIntent::StrategyRearm(id), "watch this region again with every ended bot here, same parameters", "Re-arm")
                    .disabled((!strategy.footed || !strategy.span_alive).then(|| if strategy.footed {
                        "the region ends before the next bar \u{2014} stretch it right, or turn on \"extend right\" in its Region settings".into()
                    } else { "this drawing belongs to another market or lost its series \u{2014} redraw the region here first".into() })));
            }
            out.push(button("Remove strategy", MenuIntent::StrategyRemove(id), "detach every bot from this drawing; an open operation keeps its position and bracket", "Remove strategy"));
        }
        out.push(button(
            "Add strategy\u{2026}",
            MenuIntent::StrategyAdd(id),
            "arm a strategy on this region: it fires on the trigger bar, in paper trading, beside any already armed here",
            "Add strategy",
        ));
    }
    let lock = if fact.drawing.locked {
        "Unlock"
    } else {
        "Lock"
    };
    let eye = if fact.hidden { "Show" } else { "Hide" };
    out.push(button(
        lock,
        MenuIntent::SetDrawingLocked {
            id,
            locked: !fact.drawing.locked,
        },
        "a locked object rejects geometry edits and plain deletes",
        lock,
    ));
    out.push(button(
        eye,
        MenuIntent::SetDrawingHidden {
            id,
            hidden: !fact.hidden,
        },
        "",
        eye,
    ));
    out.push(
        button("Delete", MenuIntent::DeleteDrawing(id), "", "Delete").disabled(
            fact.drawing
                .locked
                .then(|| "unlock first \u{2014} a locked object never deletes by accident".into()),
        ),
    );
    out
}
fn tape_entries(facts: &Facts, tape: &TapeFact) -> Vec<Entry> {
    let mut out = vec![heading("tape")];
    out.extend(
        facts
            .layers
            .iter()
            .copied()
            .filter(|row| row.layer.on_tape())
            .map(layer_entry),
    );
    let option = |window| {
        Entry::new(
            lane_window_label(window, tape.reference_ms),
            Kind::Select {
                selected: same_lane_window(tape.window, window),
                choice: lane_window_pick(tape.window, tape.window_setting, window)
                    .map(MenuIntent::SetLaneWindow),
                weak: false,
            },
        )
        .trace(Trace::Button("Tape window"))
    };
    let [auto, presets @ ..] = lane_window_options();
    let mut windows = vec![option(auto), separator()];
    windows.extend(presets.map(option));
    windows.push(separator());
    let ms = match tape.window {
        LaneWindow::Fixed { ms } => ms,
        LaneWindow::Auto { .. } => tape
            .reference_ms
            .map_or(MIN_LIVE_LANE_WINDOW_MS, |reference| {
                tape.window.resolve_ms(reference)
            }),
    };
    windows.push(
        Entry::new(
            "custom",
            Kind::Seconds {
                value: ms as f64 / 1000.0,
                minimum: MIN_LIVE_LANE_WINDOW_MS as f64 / 1000.0,
                maximum: MAX_LIVE_LANE_WINDOW_MS as f64 / 1000.0,
            },
        )
        .trace(Trace::Button("Custom duration")),
    );
    out.push(Entry::new(format!("tape window: {}", lane_window_label(tape.window, tape.reference_ms)), Kind::Submenu(windows)).trace(Trace::Button("Tape window menu"))
        .hint("how much market time the tape shows. Following the bars keeps roughly one bar's worth of flow in the band whatever the instrument; a fixed window shows that much time however fast the bars are closing, so prints stay readable through a burst"));
    out
}
/// An object row's chips, in the one order the objects submenu and the
/// manager window both paint.
pub fn object_chips(object: &ObjectFact) -> Vec<ChipFact> {
    let mut chips = Vec::new();
    let mut chip = |label: &str, hint: Option<String>, amber, support| {
        chips.push(ChipFact {
            label: label.into(),
            hint,
            amber,
            support,
        })
    };
    if let Some(author) = &object.author {
        chip(
            "assistant",
            Some(format!("Placed by {author}, not by you")),
            false,
            true,
        );
    }
    if object.locked {
        chip("locked", None, false, false);
    }
    if object.hidden {
        chip("hidden", None, false, false);
    }
    if object.foreign_market {
        chip("other market", Some("Drawn while this tab showed a different instrument. The moment still exists here; the price does not mean the same thing".into()), false, false);
    }
    if let Some(origin) = &object.origin {
        chip(
            origin,
            Some(format!(
                "Merged into this market: {origin}, where it used to be kept"
            )),
            false,
            false,
        );
    }
    if object.off_series {
        chip("off series", Some("Drawn at a moment this chart's bars do not cover. It is shown at the nearest edge, faded, until you move or delete it".into()), false, false);
    }
    if object.shared {
        chip(
            "all timeframes",
            Some(
                "Drawn on every chart of this market, workspace and layout, at any timeframe, at the same moment in \
                 market time"
                    .into(),
            ),
            false,
            false,
        );
    }
    // The band chip follows visibility and precedes market and series reach.
    if let Some(band) = &object.band {
        chips.insert(
            usize::from(object.author.is_some())
                + usize::from(object.locked)
                + usize::from(object.hidden),
            ChipFact {
                label: band.label.clone(),
                hint: band.hint.clone(),
                amber: band.amber,
                support: band.support,
            },
        );
    }
    chips
}
pub fn object_entries(objects: &[ObjectFact]) -> Vec<Entry> {
    objects
        .iter()
        .rev()
        .map(|object| {
            let id = object.id;
            let mut children = vec![Entry::new(
                &object.name,
                Kind::Select {
                    selected: object.selected,
                    choice: Some(MenuIntent::ObjectsAsk(ObjectAction::Select(id))),
                    weak: object.hidden,
                },
            )];
            children.extend(object_chips(object).iter().map(|chip| Entry {
                label: chip.label.clone(),
                hint: chip.hint.clone(),
                disabled: None,
                trace: Trace::None,
                kind: Kind::Label {
                    small: true,
                    muted: false,
                    amber: chip.amber,
                    support: chip.support,
                },
            }));
            let actions = [
                ("Delete", "Delete", ObjectAction::Delete(id)),
                ("Front", "Front", ObjectAction::BringToFront(id)),
                (
                    "Lock",
                    if object.locked { "Unlock" } else { "Lock" },
                    ObjectAction::ToggleLocked(id),
                ),
                (
                    "Eye",
                    if object.hidden { "Show" } else { "Hide" },
                    ObjectAction::ToggleHidden(id),
                ),
            ]
            .into_iter()
            .map(|(trace, label, action)| {
                Entry::new(
                    label,
                    Kind::Button {
                        event: Event::Choice(MenuIntent::ObjectsAsk(action)),
                        close: false,
                        small: true,
                    },
                )
                .trace(Trace::Object {
                    index: object.index,
                    label: trace,
                })
            })
            .collect();
            children.push(Entry::new(
                "",
                Kind::Row {
                    children: actions,
                    reverse: true,
                },
            ));
            Entry::new(
                "",
                Kind::Row {
                    children,
                    reverse: false,
                },
            )
        })
        .collect()
}
pub fn describe(model: &Model, facts: &Facts) -> Vec<Entry> {
    let mut out = Vec::new();
    if let Some(drawing) = &facts.drawing {
        out.extend(drawing_entries(drawing));
        out.push(separator());
    }
    out.extend(facts.places.iter().map(|place| {
        Entry::new(
            place.label,
            Kind::Button {
                event: Event::Choice(MenuIntent::Place {
                    tool: place.tool,
                    point: place.point,
                }),
                close: true,
                small: false,
            },
        )
        .hint(place.hint)
    }));
    if !facts.places.is_empty() {
        out.push(separator());
    }
    out.push(
        Entry::new("chart layers", Kind::Submenu(chart_layers(facts)))
            .trace(Trace::ChartLayers)
            .hint(if model.menu.on_tape {
                "what the candles beside the tape draw"
            } else {
                "what this chart draws"
            }),
    );
    out.push(trade_entries(facts.trades));
    let settings = settings_entries(facts);
    if !settings.is_empty() {
        out.extend(settings);
        out.push(separator());
    }
    let count = facts.objects.len();
    let empty = (count == 0).then(|| "nothing is drawn on this chart".into());
    out.push(Entry::new(format!("objects ({count})"), Kind::Submenu(vec![Entry::new("", Kind::Scroll { maximum_height: 320.0, children: object_entries(&facts.objects) })]))
        .hint("objects drawn on this chart, its all-timeframes marks included (they leave every chart in this workspace and layout)").disabled(empty.clone()));
    out.push(Entry::new("clear objects\u{2026}", Kind::Button { event: Event::AskClear { count }, close: true, small: false }).trace(Trace::Clear)
        .hint("delete every object drawn on this chart, its all-timeframes marks from every chart in this workspace and layout too, after a confirmation; Ctrl+Z brings them back").disabled(empty));
    out.push(Entry::new("Save drawing", Kind::Check {
        checked: facts.drawing_autosave,
        choice: MenuIntent::SetDrawingAutosave(!facts.drawing_autosave),
        shortcut: None,
    }).hint("Save drawing changes for this market, workspace and layout across timeframes. Turning this off keeps the saved drawings; turning it on saves the drawings shown now.")
        .trace(Trace::Button("Save drawing")));
    out.push(separator());
    if let Some(price) = model.menu.price {
        out.push(Entry::new("", Kind::Trade(price)));
        out.push(separator());
    }
    if model.menu.on_tape {
        if let Some(tape) = &facts.tape {
            out.extend(tape_entries(facts, tape));
        }
        out.push(separator());
    }
    if !facts.indicators.is_empty() {
        out.push(separator());
        out.push(heading("indicators"));
        out.extend(facts.indicators.iter().map(|indicator| {
            Entry::new(
                &indicator.label,
                Kind::Check {
                    checked: !indicator.hidden,
                    choice: MenuIntent::ToggleIndicatorHidden(indicator.slot),
                    shortcut: None,
                },
            )
            .hint("hide/show without removing (no recompute)")
        }));
    }
    out
}

#[cfg(test)]
#[path = "pane_menu_tests.rs"]
mod tests;
