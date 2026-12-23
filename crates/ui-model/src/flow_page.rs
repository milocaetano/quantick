//! The order-flow panel's simple page: what the trader changes most, as
//! rows grouped by the side they act on.
//!
//! Contract: the page is a table. [`page`] turns what the pane shows into
//! blocks of rows; a press on a row is an [`Act`], and [`Act::call`] is the
//! one named call it sends. A row keeps no setting of its own, so adding,
//! moving or renaming one is an edit to [`page`] alone. No row, label or
//! rule here names a market or a venue: what an asset is offered comes from
//! what its feed and its looks declare.
//! Owner: `quantick-ui-model`.

use quantick_control::wire::{WireU64, canonical_f32};
use quantick_control_wire::bubble_preset::{ApplyInput, BUBBLE_PRESET_APPLY};
use quantick_control_wire::bubble_scale::{BUBBLE_SCALE, BubbleScaleInput, BubbleScaleTarget};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::layers::{SET_VISIBILITY, SetVisibilityInput};
use quantick_control_wire::tape_view_set::{TAPE_VIEW_SET, TapeViewSetInput};
use quantick_control_wire::tick_bubbles::{TICK_BUBBLES, TickBubblesInput};
use quantick_layers::ChartLayer;
use quantick_orderflow::{LaneSide, LaneView};

/// The step a size slider moves by, so a drag sends few calls.
pub const SIZE_STEP: f32 = 0.05;

const TICK_BARS_ONLY: &str = "tick bars only";
const NOT_ON_THIS_FEED: &str = "not on this feed";
const HIDDEN_SIDE: &str = "this side is hidden";
const LAST_SIDE: &str = "the only side shown";
const BUBBLES_OFF: &str = "bubbles are off";

/// One layer's switch as the pane reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    pub on: bool,
    /// The feed cannot produce it.
    pub blocked: bool,
}

/// One style a row offers. `name` is the stored look; `None` is the Trail
/// with no look of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub name: Option<String>,
    pub worn: bool,
}

/// What the page reads of one side of the flow pane this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct SideFacts {
    pub bubbles: Layer,
    pub l2: Layer,
    /// The bubble size, while the side's bubbles can be sized.
    pub size: Option<f32>,
    /// The styles offered, the asset's own first.
    pub looks: Vec<Look>,
    /// The name of the look worn, when it has one.
    pub look_worn: String,
}

/// What the page reads of the flow pane this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub tick_chart: bool,
    pub view: LaneView,
    pub tape: SideFacts,
    pub trail: SideFacts,
    /// The asset whose looks and sizes are saved, when saving is on.
    pub saved_for: Option<String>,
}

/// A press on a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Layer(ChartLayer, bool),
    Size(LaneSide, f32),
    ShowTrail(bool),
    /// The side wears the look named; `None` is the Trail's plain style.
    Look(LaneSide, Option<String>),
}

/// The layers and the size target one side's rows act on.
const fn side_parts(side: LaneSide) -> (ChartLayer, ChartLayer, BubbleScaleTarget) {
    match side {
        LaneSide::Tape => (
            ChartLayer::TapeBubbles,
            ChartLayer::TapeHeatmap,
            BubbleScaleTarget::Tape,
        ),
        LaneSide::Trail => (
            ChartLayer::Bubbles,
            ChartLayer::Heatmap,
            BubbleScaleTarget::Candle,
        ),
    }
}

impl Act {
    /// The named call this press sends to pane `pane_id` of tab `tab_id`
    /// showing `view`; `None` when the press would change nothing or leave
    /// nothing on screen.
    #[must_use]
    pub fn call(self, (tab_id, pane_id): (u64, u64), view: LaneView) -> Option<Invoke> {
        let (tab_id, pane_id) = (WireU64::new(tab_id), WireU64::new(pane_id));
        Some(match self {
            Self::Layer(layer, visible) => Invoke::new(
                CommandId::new(SET_VISIBILITY.id),
                &SetVisibilityInput {
                    tab_id,
                    pane_id,
                    layer_id: layer.id().to_owned(),
                    visible,
                },
            ),
            Self::Size(side, scale) => Invoke::new(
                CommandId::new(BUBBLE_SCALE.id),
                &BubbleScaleInput {
                    tab_id,
                    pane_id,
                    target: side_parts(side).2,
                    scale: canonical_f32(scale, 2)?,
                },
            ),
            Self::ShowTrail(show) => {
                if view.shows(LaneSide::Trail) == show {
                    return None;
                }
                let view = view.toggled(LaneSide::Trail)?.into();
                let input = TapeViewSetInput {
                    tab_id,
                    pane_id,
                    view,
                };
                Invoke::new(CommandId::new(TAPE_VIEW_SET.id), &input)
            }
            Self::Look(LaneSide::Tape, preset) => Invoke::new(
                CommandId::new(BUBBLE_PRESET_APPLY.id),
                &ApplyInput {
                    tab_id,
                    pane_id,
                    preset: preset?,
                },
            ),
            Self::Look(LaneSide::Trail, preset) => Invoke::new(
                CommandId::new(TICK_BUBBLES.id),
                &TickBubblesInput {
                    tab_id,
                    pane_id,
                    preset,
                    peak_spheres: None,
                    opacity: None,
                },
            ),
        })
    }
}

/// What a switch turns on and off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    Layer(ChartLayer),
    Trail,
}

impl Turn {
    #[must_use]
    pub const fn act(self, on: bool) -> Act {
        match self {
            Self::Layer(layer) => Act::Layer(layer, on),
            Self::Trail => Act::ShowTrail(on),
        }
    }
}

/// What a row is pressed with.
#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Switch {
        on: bool,
        turns: Turn,
    },
    Size {
        side: LaneSide,
        scale: f32,
    },
    /// Pictures to pick one of; `current` names the look worn when none of
    /// them is it.
    Looks {
        side: LaneSide,
        looks: Vec<Look>,
        current: Option<String>,
    },
}

/// One row: its label, its control, and why it cannot be pressed now.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub label: &'static str,
    pub control: Control,
    /// Why the row is greyed, written beside its label.
    pub off: Option<&'static str>,
    /// A line under the row, in the trader's words.
    pub note: Option<&'static str>,
}

/// The rows that act on one side.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// The whole page: its blocks, and the line saying where changes are kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub blocks: Vec<Block>,
    pub scope: String,
}

/// One side's rows: the same four on the Tape and on the Trail.
fn side_rows(side: LaneSide, facts: &Facts) -> Vec<Row> {
    let (own, hidden) = match side {
        LaneSide::Tape => (&facts.tape, !facts.view.shows(LaneSide::Tape)),
        LaneSide::Trail => (&facts.trail, !facts.view.shows(LaneSide::Trail)),
    };
    let (bubbles, l2, _) = side_parts(side);
    let row = |label, control, off| Row {
        label,
        control,
        off,
        note: None,
    };
    let switch = |label, layer: Layer, to| {
        let off = if layer.blocked {
            Some(NOT_ON_THIS_FEED)
        } else {
            hidden.then_some(HIDDEN_SIDE)
        };
        let (on, turns) = (layer.on, Turn::Layer(to));
        row(label, Control::Switch { on, turns }, off)
    };
    // The Trail has a size and a style of its own on tick bars only.
    let waits = (side == LaneSide::Trail && !facts.tick_chart).then_some(TICK_BARS_ONLY);
    let waits = waits.or(hidden.then_some(HIDDEN_SIDE));
    let scale = own.size.unwrap_or(1.0);
    let size_off = waits.or(own.size.is_none().then_some(BUBBLES_OFF));
    let current = (!own.looks.iter().any(|look| look.worn) && !own.look_worn.is_empty())
        .then(|| own.look_worn.clone());
    let looks = Control::Looks {
        side,
        looks: own.looks.clone(),
        current,
    };
    let mut style = row("Bubble style", looks, waits);
    // Off tick bars the Trail has no style of its own and follows the Tape's.
    style.note = (side == LaneSide::Tape && !facts.tick_chart && facts.view == LaneView::Beside)
        .then_some("On these bars the Trail's dots follow this style too.");
    vec![
        switch("Bubbles", own.bubbles, bubbles),
        row("Bubble size", Control::Size { side, scale }, size_off),
        style,
        switch("L2 (order book)", own.l2, l2),
    ]
}

/// The page for a pane showing `facts`.
#[must_use]
pub fn page(facts: &Facts) -> Page {
    let show_trail = Row {
        label: "Show Trail (candles)",
        control: Control::Switch {
            on: facts.view.shows(LaneSide::Trail),
            turns: Turn::Trail,
        },
        off: (facts.view == LaneView::CandlesOnly).then_some(LAST_SIDE),
        note: None,
    };
    let mut trail = vec![show_trail];
    trail.extend(side_rows(LaneSide::Trail, facts));
    let scope = match &facts.saved_for {
        Some(asset) => format!(
            "Styles and sizes are saved for {asset}, on every chart that shows it. \
             The Tape's Bubbles and L2 switches are the same on every market."
        ),
        None => {
            "Saving is off for this asset: styles and sizes last until the chart closes.".to_owned()
        }
    };
    let block = |title, rows| Block { title, rows };
    Page {
        blocks: vec![
            block("TAPE", side_rows(LaneSide::Tape, facts)),
            block("TRAIL", trail),
        ],
        scope,
    }
}

#[cfg(test)]
#[path = "flow_page_tests.rs"]
mod tests;
