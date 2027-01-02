//! Pane settings: the registry of per-pane settings a workspace keeps.
//!
//! Contract: each setting is one static [`PaneSetting`] row of
//! [`PANE_SETTINGS`]: its stable id (the recipe key, and for an on/off
//! setting the wire's `set_pane_switch` id), its price-axis menu row if it
//! has one (a check for an on/off setting, a radio submenu for a choice), its default by pane place, and its read and write on the owners
//! the pane lends ([`PaneRead`], [`PaneWrite`]); a row whose owner the caller
//! does not lend reads nothing and refuses writes. Values are recipe values:
//! a boolean for an on/off setting, a word for a choice. The recipe's capture
//! and apply, the recipe signal, the close-prompt diff, the tab sync and the
//! `settings` map `chart.summary` reports are generic over the registry, so a
//! setting on a lent owner is a new row plus the behaviour it sets. Only on/off settings get a wire choice; a setting on an owner not lent here adds that owner to both lent
//! views. Owner: this crate, beside the price view and footprint it writes.
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use quantick_chart::price_view::PriceView;
use quantick_chart_interaction::trade_display::{
    TRADES_BROKER, TRADES_JOURNALED, TRADES_LIVE, TRADES_REPLAY, TRADES_SHOWN, TradeDisplay,
};
use quantick_orderflow::{ConfigDoor, LiveLaneStyle};
use quantick_workspace::workspace_recipe::{FLOW_PANE, WorkspaceRecipe};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use toml::Value;

use crate::chart_footprint::ChartFootprint;
use crate::footprint_config::{FootprintConfig, FootprintStyle};

/// The pane's owners a setting reads.
#[derive(Clone, Copy)]
pub struct PaneRead<'a> {
    pub view: &'a PriceView,
    /// The footprint setup the pane draws with; `None` where the caller
    /// holds no window setup to resolve it over.
    pub footprint: Option<&'a FootprintConfig>,
    /// The flow pane's tape lane; `None` where the pane has no order flow.
    pub lane: Option<&'a LiveLaneStyle>,
}

/// The pane's owners a setting writes.
pub struct PaneWrite<'a> {
    pub view: &'a mut PriceView,
    /// The pane's footprint and the window's setup it pins against; `None`
    /// where the caller holds no window setup.
    pub footprint: Option<(&'a mut ChartFootprint, &'a FootprintConfig)>,
    /// The order-flow config's door; `None` where the caller does not lend it.
    pub lane: Option<&'a mut dyn ConfigDoor>,
}

/// A setting's row on the price-axis menu.
#[derive(Debug)]
pub struct MenuRow {
    pub label: &'static str,
    pub hint: &'static str,
    /// A choice setting's values in menu order; empty for an on/off setting.
    pub choices: &'static [MenuChoice],
}

/// One value a choice setting's menu row offers.
#[derive(Debug)]
pub struct MenuChoice {
    /// The recipe word the setting's write takes.
    pub value: &'static str,
    pub label: &'static str,
}

/// The value a pane setting is on: `true` or `false` for an on/off setting, the
/// word in force for a choice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PaneSettingValue {
    On(bool),
    Picked(String),
}

impl PaneSettingValue {
    /// `None` for a recipe value of neither kind.
    fn of(value: Value) -> Option<Self> {
        match value {
            Value::Boolean(on) => Some(Self::On(on)),
            Value::String(word) => Some(Self::Picked(word)),
            _ => None,
        }
    }
}

/// A pane's settings by id. The table lends the ids, so a read copies none.
pub type PaneSettingValues = BTreeMap<Cow<'static, str>, PaneSettingValue>;

/// One per-pane setting.
#[derive(Debug)]
pub struct PaneSetting {
    /// Stable id: the recipe key and the menu choice's id.
    pub id: &'static str,
    pub menu: Option<MenuRow>,
    /// The value a pane at this place opens with and a recipe leaves out;
    /// `None` keeps what the pane holds, and a recipe always keeps it.
    pub default: fn(usize) -> Option<Value>,
    /// `None` where the caller did not lend the owner it reads.
    pub read: fn(PaneRead<'_>) -> Option<Value>,
    /// Answers whether the value moved; `None`, and nothing changed, for a
    /// value this setting does not take or an owner the pane did not lend.
    pub write: fn(&mut PaneWrite<'_>, &Value) -> Option<bool>,
}

/// Whether an expanding price-gutter drag flips the chart: off on the flow
/// pane, so it zooms far out to read resting liquidity; on on every context
/// pane.
pub const FLIP_ON_DRAG: PaneSetting = PaneSetting {
    id: "flip_on_drag",
    menu: Some(MenuRow {
        label: "Flip on drag",
        hint: "Dragging this axis until the bars flatten turns the chart upside down. Off: the drag only squeezes the scale, so you can zoom far out (e.g. to see resting liquidity) without flipping.",
        choices: &[],
    }),
    default: |index| {
        Some(
            PriceView::for_pane(index == FLOW_PANE)
                .flips_on_drag()
                .into(),
        )
    },
    read: |pane| Some(pane.view.flips_on_drag().into()),
    write: |pane, value| Some(pane.view.set_flip_on_drag(value.as_bool()?)),
};

/// Whether the pane's price axis is open, or closed to a ruler strip whose tags
/// stand inside the plot. The id names the pane's one axis; a second axis takes
/// a row and an id of its own.
pub const PRICE_AXIS: PaneSetting = PaneSetting {
    id: "price_axis",
    menu: Some(MenuRow {
        label: "Price axis",
        hint: "Off: the axis closes to a thin ruler strip, the chart takes its width and the price tags move inside the chart. Drag the chart's right edge up or down to scale it; pull it left or double-click it to open the axis again. Dragging the axis's divider to the wall closes it too.",
        choices: &[],
    }),
    default: |_| Some(true.into()),
    read: |pane| Some(pane.view.is_axis_open().into()),
    write: |pane, value| Some(pane.view.set_axis_open(value.as_bool()?)),
};

/// The footprint style the pane draws, by [`FootprintStyle::id`]. A workspace
/// pins only the style: every other knob keeps following the window.
pub const FOOTPRINT_STYLE: PaneSetting = PaneSetting {
    id: "footprint_style",
    menu: None,
    default: |_| None,
    read: |pane| Some(pane.footprint?.style.id().into()),
    write: |pane, value| {
        let style = FootprintStyle::from_id(value.as_str()?)?;
        let (chart, window) = pane.footprint.as_mut()?;
        let moved = chart.resolve(window).style != style;
        chart.pin_style(style, window);
        Some(moved)
    },
};

/// Why the Tape is off: dragged shut, which keeps a handle, or switched off.
/// The recipe's layer switches keep whether it is on.
pub const TAPE_DRAGGED_SHUT: PaneSetting = PaneSetting {
    id: "tape_dragged_shut",
    menu: None,
    default: |_| Some(false.into()),
    // A pane without a tape has none dragged shut, so every pane reads it.
    read: |pane| {
        let dragged = pane.lane.and_then(LiveLaneStyle::tape_dragged_shut);
        Some(dragged.unwrap_or(false).into())
    },
    write: |pane, value| {
        let on = value.as_bool()?;
        let door = pane.lane.as_mut()?;
        let mut moved = false;
        door.edit_config(&mut |config| moved = config.live_lane.restore_tape_dragged_shut(on));
        Some(moved)
    },
};

/// Why the Trail is off, as [`TAPE_DRAGGED_SHUT`] says it of the Tape.
pub const TRAIL_DRAGGED_SHUT: PaneSetting = PaneSetting {
    id: "trail_dragged_shut",
    menu: None,
    default: |_| Some(false.into()),
    // Every pane reads it, as with the Tape's.
    read: |pane| {
        let dragged = pane.lane.is_some_and(LiveLaneStyle::trail_dragged_shut);
        Some(dragged.into())
    },
    write: |pane, value| {
        let on = value.as_bool()?;
        let door = pane.lane.as_mut()?;
        let mut moved = false;
        door.edit_config(&mut |config| moved = config.live_lane.restore_trail_dragged_shut(on));
        Some(moved)
    },
};

/// A "Show trades" value as an on/off setting: same default on every pane;
/// the canvas menu's own row (`quantick_chart_interaction::pane_menu`) offers it.
macro_rules! trade_setting {
    ($id:expr, $field:ident) => {
        PaneSetting {
            id: $id,
            menu: None,
            default: |_| Some(TradeDisplay::default().$field.into()),
            read: |pane| Some(pane.view.trades().$field.into()),
            write: |pane, value| {
                let on = value.as_bool()?;
                Some(std::mem::replace(&mut pane.view.trades_mut().$field, on) != on)
            },
        }
    };
}

const TRADES_SHOWN_SETTING: PaneSetting = trade_setting!(TRADES_SHOWN, shown);
const TRADES_JOURNALED_SETTING: PaneSetting = trade_setting!(TRADES_JOURNALED, journaled);
const TRADES_LIVE_SETTING: PaneSetting = trade_setting!(TRADES_LIVE, live);
const TRADES_REPLAY_SETTING: PaneSetting = trade_setting!(TRADES_REPLAY, replay);
const TRADES_BROKER_SETTING: PaneSetting = trade_setting!(TRADES_BROKER, broker);

/// Every pane setting, in menu order: the axis menu's, then the "Show
/// trades" values.
pub static PANE_SETTINGS: &[PaneSetting] = &[
    PRICE_AXIS,
    FLIP_ON_DRAG,
    FOOTPRINT_STYLE,
    TAPE_DRAGGED_SHUT,
    TRAIL_DRAGGED_SHUT,
    TRADES_SHOWN_SETTING,
    TRADES_JOURNALED_SETTING,
    TRADES_LIVE_SETTING,
    TRADES_REPLAY_SETTING,
    TRADES_BROKER_SETTING,
];

/// The settings `set_pane_switch` sets: the trade scope's two moves go
/// together, so only `SetTradeScope` writes `trades_shown` and
/// `trades_journaled`.
pub static SETTABLE_SETTINGS: &[PaneSetting] = &[
    PRICE_AXIS,
    FLIP_ON_DRAG,
    FOOTPRINT_STYLE,
    TRADES_LIVE_SETTING,
    TRADES_REPLAY_SETTING,
    TRADES_BROKER_SETTING,
];

/// Keep `pane`'s settings on the recipe's pane at `index`.
pub fn capture(
    recipe: &mut WorkspaceRecipe,
    index: usize,
    pane: PaneRead<'_>,
    settings: &[PaneSetting],
) {
    for setting in settings {
        if let Some(value) = (setting.read)(pane) {
            let default = (setting.default)(index);
            recipe.set_setting(index, setting.id, default.as_ref(), value);
        }
    }
}

/// Whether `value` is setting `id`'s default for the pane at `index`; a
/// recipe read drops those entries so its sparse map holds non-defaults only.
#[must_use]
pub fn holds_default(id: &str, index: usize, value: &Value, settings: &[PaneSetting]) -> bool {
    settings
        .iter()
        .any(|setting| setting.id == id && (setting.default)(index).as_ref() == Some(value))
}

/// Put the recipe's settings for the pane at `index` on `pane`; a setting
/// the recipe leaves out goes to its default, or stays where it has none.
pub fn apply(
    recipe: &WorkspaceRecipe,
    index: usize,
    pane: &mut PaneWrite<'_>,
    settings: &[PaneSetting],
) {
    for setting in settings {
        let kept = recipe.setting(index, setting.id).cloned();
        if let Some(value) = kept.or_else(|| (setting.default)(index)) {
            (setting.write)(pane, &value);
        }
    }
}

/// Feed `pane`'s settings, in registry order, to a cheap signal.
pub fn hash_into(pane: PaneRead<'_>, settings: &[PaneSetting], state: &mut impl Hasher) {
    for setting in settings {
        match (setting.read)(pane) {
            Some(Value::Boolean(on)) => on.hash(state),
            Some(Value::String(word)) => word.hash(state),
            other => other.map(|value| value.to_string()).hash(state),
        }
    }
}

/// What `pane` has each setting on, by id: every setting whose owner the caller
/// lent, so a new row is readable with no further edit.
#[must_use]
pub fn values(pane: PaneRead<'_>, settings: &[PaneSetting]) -> PaneSettingValues {
    let value = |setting: &PaneSetting| PaneSettingValue::of((setting.read)(pane)?);
    settings
        .iter()
        .filter_map(|setting| Some((setting.id.into(), value(setting)?)))
        .collect()
}

/// The price-axis menu's rows: each setting with a row whose owner the
/// caller lent, as `(id, row, state)`, in registry order. A row whose value
/// is not of its kind (a word on a check, a boolean on a choice) is left out.
pub fn menu_rows<'a>(
    pane: PaneRead<'a>,
    settings: &'a [PaneSetting],
) -> impl Iterator<Item = (&'static str, &'a MenuRow, PaneSettingValue)> + 'a {
    settings.iter().filter_map(move |setting| {
        let row = setting.menu.as_ref()?;
        let state = PaneSettingValue::of((setting.read)(pane)?)?;
        let is_check = matches!(state, PaneSettingValue::On(_));
        (is_check == row.choices.is_empty()).then_some((setting.id, row, state))
    })
}

/// Set setting `id` on `pane`: whether it moved, or `None` when no setting
/// registers `id` or it refuses `value`, and nothing changed.
pub fn set(
    pane: &mut PaneWrite<'_>,
    id: &str,
    value: &Value,
    settings: &[PaneSetting],
) -> Option<bool> {
    let setting = settings.iter().find(|setting| setting.id == id)?;
    (setting.write)(pane, value)
}

#[cfg(test)]
#[path = "pane_setting_tests.rs"]
mod tests;
