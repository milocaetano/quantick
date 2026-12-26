//! What the chart pane's menus show, read once from the owners the pane lends.
//!
//! The read side of the pane menus. [`facts`] answers the canvas menu from a
//! [`PaneMenuRead`]; [`price_axis_entries`] and [`time_axis_entries`] list the
//! two axis menus in their painted order. `quantick_chart_interaction::pane_menu`
//! turns the facts into entries, and the app renders them and executes what
//! they answer. [`object_facts`] is the one projection of the drawn objects
//! both the objects submenu and the manager window read; the flow and tape
//! facts arrive ready-made.

use quantick_chart::indicator_views::IndicatorViews;
use quantick_chart::pane_series::PaneSeriesRead;
use quantick_chart::price_view::PriceView;
use quantick_chart::side_columns::{self, COLUMNS, ColumnPlace, SideColumn};
use quantick_chart::style::ChartStyle;
use quantick_chart_interaction::pane::{DrawingFact, Model};
use quantick_chart_interaction::pane_menu::{
    ChipFact, DrawingMenuFact, Entry, Facts, IndicatorFact, Kind, LayerFact, ObjectFact, PlaceFact,
    StrategyFact, TapeFact, Trace, bar_progress_entry, inverted_entry, layer_entry,
    pane_choice_entry, pane_switch_entry,
};
use quantick_chart_interaction::trade_display::TradeDisplay;
use quantick_drawings::alert_geometry::{region_can_fire, region_pause};
use quantick_drawings::gesture::{BandLabel, label_for};
use quantick_drawings::{
    DRAWING_TOOLS, Drawing, DrawingBand, DrawingId, DrawingTool, Drawings, RECTANGLE_TOOL_ID,
};
use quantick_layers::ChartLayer;
use quantick_session::strategies::PaneStrategies;
use quantick_sources::config::FeedCapabilities;
use quantick_stores::pane_setting::{
    PANE_SETTINGS, PaneRead, PaneSetting, PaneSettingValue, menu_rows,
};

use quantick_session::pane_layers::{FlowLayers, PaneLayerRead};

/// The pane, read-only, as its canvas menu sees it.
pub struct PaneMenuRead<'a, F> {
    pub drawing_autosave: bool,
    pub drawings: &'a Drawings<DrawingTool>,
    pub indicators: &'a IndicatorViews,
    pub strategies: Option<&'a PaneStrategies<DrawingId>>,
    pub series: PaneSeriesRead<'a>,
    /// The pane layer policy the layer rows are projected from.
    pub layers: PaneLayerRead<'a, F>,
    pub capabilities: FeedCapabilities,
    pub style: &'a ChartStyle,
    /// FLOW's opening-scale preference, `Some` where the entry applies.
    pub flow_opening: Option<bool>,
    /// The pane carries the order-flow settings panel.
    pub flow_settings: bool,
    /// The tape's section, `Some` when the menu was opened on a tape.
    pub tape: Option<TapeFact>,
    /// The pane's "Show trades" choice.
    pub trades: TradeDisplay,
}

/// The canvas menu's facts for the press `model` holds.
pub fn facts<F: FlowLayers>(read: &PaneMenuRead<'_, F>, model: &Model) -> Facts {
    let drawing = model
        .menu
        .drawing
        .and_then(|id| read.drawings.index_of(id))
        .map(|index| drawing_menu_fact(read, index));
    Facts {
        drawing_autosave: read.drawing_autosave,
        layers: read
            .layers
            .rows(false, read.capabilities, read.style)
            .into_iter()
            .chain(read.layers.rows(true, read.capabilities, read.style))
            .filter(|row| !side_columns::listed_alone(row.layer))
            .collect(),
        flow_opening: read.flow_opening,
        flow_settings: read.flow_settings,
        tape: read.tape.as_ref().map(|tape| TapeFact {
            window: tape.window,
            reference_ms: tape.reference_ms,
            window_setting: tape.window_setting,
        }),
        drawing,
        places: model
            .menu
            .places
            .iter()
            .filter_map(|&(tool_id, point)| {
                let tool = DRAWING_TOOLS
                    .into_iter()
                    .find(|tool| tool.id() == tool_id)?;
                Some(PlaceFact {
                    tool: tool_id,
                    point,
                    label: tool.context_menu_label()?,
                    hint: tool.hover_text(),
                })
            })
            .collect(),
        indicators: read
            .indicators
            .all()
            .iter()
            .map(|indicator| IndicatorFact {
                slot: indicator.slot.0,
                label: indicator.label().into(),
                hidden: indicator.hidden,
            })
            .collect(),
        objects: object_facts(read.drawings, |drawing| label_for(read.indicators, drawing)),
        trades: read.trades,
    }
}

/// Every object this chart shows, bottom to top, as the one row both object
/// lists paint; `band` names the band each lives on.
pub fn object_facts(
    drawings: &Drawings<DrawingTool>,
    band: impl Fn(&Drawing<DrawingTool>) -> BandLabel,
) -> Vec<ObjectFact> {
    drawings
        .shown()
        .map(|(index, drawing)| {
            let band = band(drawing);
            let hint = band.hint();
            ObjectFact {
                id: drawing.id,
                index,
                name: drawing.display_label(index),
                selected: drawings.selected_id() == Some(drawing.id),
                hidden: drawing.hidden,
                locked: drawing.locked,
                author: drawing.author.as_ref().map(|author| author.label()),
                band: band.chip().map(|label| ChipFact {
                    label,
                    hint: hint.map(Into::into),
                    amber: hint.is_some(),
                    support: false,
                }),
                foreign_market: drawing.foreign_market,
                off_series: drawing.off_series,
                shared: drawing.all_timeframes(),
                origin: drawing.origin.as_ref().map(|origin| origin.label()),
            }
        })
        .collect()
}

/// The drawing at `index`, with the strategies riding it.
fn drawing_menu_fact<F>(read: &PaneMenuRead<'_, F>, index: usize) -> DrawingMenuFact {
    let drawing = &read.drawings.items()[index];
    let strategy = read
        .strategies
        .and_then(|strategies| strategies.anchors.stack(drawing.id))
        .map(|stack| StrategyFact {
            status: stack.speaker.armed.status_line(),
            disarmable: stack.disarmable,
            rearmable: stack.rearmable,
            retest_resting: stack.retest_resting,
            footed: region_pause(drawing, read.drawings.all_hidden()).is_none(),
            span_alive: region_can_fire(drawing, read.series.closed_slots()),
        });
    DrawingMenuFact {
        drawing: drawing_fact(drawing),
        label: drawing.display_label(index),
        hidden: drawing.hidden,
        strategy_region: drawing.tool.id() == RECTANGLE_TOOL_ID
            && drawing.band == DrawingBand::Price,
        strategy,
    }
}

/// A drawing's current identity, name and lock, as the menu model holds it.
/// It reports facts only; it owns no admission policy.
pub fn drawing_fact(drawing: &Drawing<DrawingTool>) -> DrawingFact {
    DrawingFact {
        id: drawing.id,
        name: drawing.name.clone().unwrap_or_default(),
        locked: drawing.locked,
    }
}

/// The price axis menu, top to bottom: the forming bar's progress on the
/// price tag, the flip, the pane settings' rows (whether the drag may flip), the
/// day lock's section while one stands, then the switch of the pointer's
/// price mark below a rule.
pub fn price_axis_entries<F: FlowLayers>(
    layers: &PaneLayerRead<'_, F>,
    capabilities: FeedCapabilities,
    style: &ChartStyle,
    bar_progress: bool,
    price_view: &PriceView,
    lock_mark: Vec<Entry>,
) -> Vec<Entry> {
    let mut entries = vec![
        bar_progress_entry(bar_progress),
        inverted_entry(price_view.is_inverted()),
    ];
    let pane = PaneRead {
        view: price_view,
        footprint: None,
    };
    entries.extend(pane_setting_entries(pane, PANE_SETTINGS));
    entries.extend(lock_mark);
    entries.push(Entry {
        label: String::new(),
        hint: None,
        disabled: None,
        trace: Trace::None,
        kind: Kind::Separator,
    });
    entries.push(layer_entry(layers.row(
        ChartLayer::PointerPrice,
        capabilities,
        style,
    )));
    entries
}

/// Each pane setting's menu row: a check for an on/off setting, a radio
/// submenu for a choice.
pub fn pane_setting_entries<'a>(
    pane: PaneRead<'a>,
    settings: &'a [PaneSetting],
) -> impl Iterator<Item = Entry> + 'a {
    menu_rows(pane, settings).map(|(id, row, state)| match state {
        PaneSettingValue::On(on) => pane_switch_entry(id, row.label, row.hint, on),
        PaneSettingValue::Picked(word) => {
            let choices = row
                .choices
                .iter()
                .map(|choice| (choice.value, choice.label));
            pane_choice_entry(id, row.label, row.hint, choices, &word)
        }
    })
}

/// The time axis menu: the switch of the pointer's time mark, the one thing
/// written on that axis a trader turns on and off.
pub fn time_axis_entries<F: FlowLayers>(
    layers: &PaneLayerRead<'_, F>,
    capabilities: FeedCapabilities,
    style: &ChartStyle,
) -> Vec<Entry> {
    vec![layer_entry(layers.row(
        ChartLayer::PointerTime,
        capabilities,
        style,
    ))]
}

/// The column list's rows, each switching its column's layer as the layer
/// menu does; a ticked column the pane had no room for says so. `None` while
/// this source fills no column.
pub fn column_entries<F: FlowLayers>(
    layers: &PaneLayerRead<'_, F>,
    capabilities: FeedCapabilities,
    style: &ChartStyle,
    places: &[ColumnPlace],
) -> Option<Vec<Entry>> {
    let rows =
        (COLUMNS.iter()).map(|column| (column, layers.row(column.layer, capabilities, style)));
    let rows: Vec<_> = rows.collect();
    let any = rows.iter().any(|(_, row)| row.blocked.is_none());
    any.then(|| {
        let entry = |(column, row): (&SideColumn, LayerFact)| {
            let placed = places.iter().any(|place| place.column.layer == row.layer);
            let cramped = row.visible && row.blocked.is_none() && !placed;
            let mut entry = layer_entry(row);
            entry.label = if cramped {
                format!("{} (no room)", column.name)
            } else {
                column.name.to_owned()
            };
            entry
        };
        rows.into_iter().map(entry).collect()
    })
}

#[cfg(test)]
#[path = "pane_menu_tests.rs"]
mod tests;
