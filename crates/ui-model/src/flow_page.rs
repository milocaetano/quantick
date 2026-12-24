//! The order-flow panel's simple page: what the trader changes most, as
//! rows grouped by the side they act on.
//!
//! Contract: the page is a table. [`page`] turns what the pane shows into
//! blocks of rows; a press on a row is an [`Act`], and [`Act::calls`] the
//! named calls it sends. A row keeps no setting of its own, so adding,
//! moving or renaming one is an edit to [`page`] alone. No row, label or
//! rule here names a market or a venue: what an asset is offered comes from
//! what its feed and its looks declare.
//! Owner: `quantick-ui-model`.

use quantick_appearance::ResolvedTheme;
use quantick_appearance::scene::ScenePrim;
use quantick_chart::flow_geometry::FlowRect;
use quantick_chart::flow_scene::bubble::bubble_colors;
use quantick_chart::flow_scene::heatmap::palette_of;
use quantick_chart::flow_scene::style_sample::{
    colours_sample, lamp_sample, tape_sample, trail_sample,
};
use quantick_chart::pane_header::{FlowHeaderState, LayerGlyph, LayerToggle};
use quantick_control::wire::{WireU64, canonical_f32};
use quantick_control_wire::bubble_preset::{ApplyInput, BUBBLE_PRESET_APPLY};
use quantick_control_wire::bubble_scale::{BUBBLE_SCALE, BubbleScaleInput, BubbleScaleTarget};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::heatmap_look_set::{
    HEATMAP_LOOK_SET, HeatModelChoice, HeatmapLookSetInput,
};
use quantick_control_wire::layers::{SET_VISIBILITY, SetVisibilityInput};
use quantick_control_wire::orderflow_settings::{LIGHTS, SettingsLightsInput};
use quantick_control_wire::tape_view_set::{TAPE_VIEW_SET, TapeViewSetInput};
use quantick_control_wire::tick_bubbles::{TICK_BUBBLES, TickBubblesInput};
use quantick_layers::{ChartLayer, LayerBlock, blocks};
use quantick_orderflow::config::theme::OrderflowRenderStyle;
use quantick_orderflow::{HeatColours, HeatModel, HeatmapConfig, LaneSide, LaneView};
use quantick_stores::bubble_look::BubbleLook;

/// The grid a dragged size lands on, so a drag sends few calls.
pub const SIZE_STEP: f32 = 0.05;
/// The width in points of the frame round the picture worn, drawn outside it.
pub const CHOSEN_FRAME: f32 = 2.5;
/// The room in points under a picture for its name, which wraps onto two lines.
pub const NAME: f32 = 28.0;
/// A picture's width and height in points, over its name.
pub const PICTURE: [f32; 2] = [86.0, 44.0];
/// The same for a block's large picture, the ground's lamp.
pub const LAMP: [f32; 2] = [84.0, 112.0];
/// The sizes a side's bubbles may be scaled to.
pub const SIZES: std::ops::RangeInclusive<f32> =
    quantick_orderflow::MIN_BUBBLE_DISPLAY_SCALE..=quantick_orderflow::MAX_BUBBLE_DISPLAY_SCALE;
/// What a picture is drawn from: the looks, the settings worn and whether the
/// pane is on the white ground.
pub type Samples<'a> = (&'a BubbleLook, &'a HeatmapConfig, bool);

const TICK_BARS_ONLY: &str = "tick bars only";
const NOT_ON_THIS_FEED: &str = "not on this feed";
const WAITING_FOR_TRADES: &str = "waiting for trades";
const NOT_NOW: &str = "not available now";
const HIDDEN_SIDE: &str = "this side is hidden";
const LAST_SIDE: &str = "the only side shown";
const BUBBLES_OFF: &str = "bubbles are off";
const MARKET_HOLDS_TAPE: &str = "the market holds the Tape away";
const CUSTOM_SPHERES: &str = "Custom spheres";
const APP_CONFIG_COLOURS: &str = "From the app config";
const L2_OFF: &str = "L2 is off";
const NO_WHITE_GROUND: &str = "this theme has no white ground";

/// One layer's switch as the pane reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layer {
    pub on: bool,
    /// What keeps it off, whatever the switch says.
    pub blocked: Option<LayerBlock>,
}

/// One style a row offers. `name` is the stored look; `None` is the Trail
/// with no look of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Look {
    pub name: Option<String>,
    pub worn: bool,
}

impl Look {
    /// The name under the style's picture.
    #[must_use]
    pub fn label(&self) -> &str {
        self.name.as_deref().unwrap_or("Blue and amber")
    }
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

/// The L2's colours, which the Tape and the Trail share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heat {
    /// The built-in colours on screen; `None` for ones the app config defines.
    pub colours: Option<HeatColours>,
    /// The live Tape averages its levels over time.
    pub smooth: bool,
    /// Whether the pane is on the white ground; `None` while the theme has none.
    pub lights: Option<bool>,
}

/// What the page reads of the flow pane this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Facts {
    pub tick_chart: bool,
    /// The stored view, which Show Trail switches.
    pub view: LaneView,
    /// The sides on screen, the market's hold included.
    pub shown: LaneView,
    /// The market holds the Tape away: its rows and Show Trail wait.
    pub held: bool,
    pub tape: SideFacts,
    pub trail: SideFacts,
    pub heat: Heat,
    /// The asset whose looks and sizes are saved, when saving is on.
    pub saved_for: Option<String>,
}

/// What the pane hands [`Facts::read`]: its header's state, each side's
/// bubbles and L2 switches, and the looks its asset may wear.
pub struct Reading<'a> {
    pub tick_chart: bool,
    pub header: FlowHeaderState,
    /// A layer's glyph as the pane's header reads it.
    pub glyph: &'a dyn Fn(LayerToggle) -> LayerGlyph,
    pub look: &'a BubbleLook,
    /// The settings worn: the Trail's own style and the L2's colours are read off them.
    pub config: &'a HeatmapConfig,
    /// Whether the pane is on the white ground; `None` while the theme has none.
    pub lights: Option<bool>,
}

impl Facts {
    /// The page's facts from what the pane reads. A side is offered the
    /// looks its asset may wear and always the one it wears.
    #[must_use]
    pub fn read(reading: Reading<'_>) -> Self {
        let Reading {
            look,
            config,
            header,
            ..
        } = reading;
        let tick = config.volume_dots.tick_bubbles;
        let heat = Heat {
            colours: HeatColours::of(config.heat_profile),
            smooth: config.heat_model() == HeatModel::Smoothed,
            lights: reading.lights,
        };
        let asset = look.asset();
        let worn_tick = look.tick_preset_worn(tick);
        let plain = Look {
            name: None,
            worn: tick.is_none(),
        };
        let spheres = look.tick_presets().into_iter().filter_map(|name| {
            let worn = worn_tick.as_ref() == Some(&name);
            let offered = worn || asset.is_none_or(|asset| asset.offers(&name));
            let name = Some(name);
            offered.then_some(Look { name, worn })
        });
        let tape_looks = look.offered_looks().into_iter().map(|preset| Look {
            worn: preset.name == look.look_name(),
            name: Some(preset.name.clone()),
        });
        let layer = |toggle| {
            let glyph = (reading.glyph)(toggle);
            Layer {
                on: glyph.on,
                blocked: glyph.blocked,
            }
        };
        let tape = (
            layer(LayerToggle::TapeBubbles),
            layer(LayerToggle::TapeHeatmap),
        );
        let trail = (layer(LayerToggle::Bubbles), layer(LayerToggle::Heatmap));
        let (tape, trail) = ((tape, header.tape_sample), (trail, header.candle_sample));
        // Spheres no stored look carries still have a name to show.
        let trail_worn = worn_tick
            .clone()
            .or(tick.map(|_| CUSTOM_SPHERES.to_owned()));
        let side = |((bubbles, l2), size), looks, look_worn| SideFacts {
            bubbles,
            l2,
            size,
            looks,
            look_worn,
        };
        Self {
            tick_chart: reading.tick_chart,
            view: header.view,
            shown: header.shown_view,
            held: header.market_held,
            heat,
            tape: side(tape, tape_looks.collect(), look.look_name().to_owned()),
            trail: side(
                trail,
                std::iter::once(plain).chain(spheres).collect(),
                trail_worn.unwrap_or_default(),
            ),
            saved_for: asset
                .filter(|asset| asset.saves_changes())
                .map(|asset| asset.key().to_owned()),
        }
    }
}

/// What a picture shows: a side's style, named as the row offers it, the L2
/// in one of its colour looks on the dark ground or, `true`, the white, or
/// the ground's lamp, lit on the white.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pictured {
    Style(LaneSide, Option<String>),
    Colours(HeatColours, bool),
    Lamp(bool),
}

impl Pictured {
    /// Whether the picture is drawn on the white ground: colours and the
    /// lamp on their own, a style on the pane's (`lights`).
    #[must_use]
    pub const fn lit(&self, lights: bool) -> bool {
        match self {
            Self::Colours(_, white) | Self::Lamp(white) => *white,
            Self::Style(..) => lights,
        }
    }

    /// The picture inside `rect` by the chart's own painters, on the ground
    /// `canvas` and `theme` paint; `None` when the Tape has no such look.
    #[must_use]
    pub fn prims(
        &self,
        (look, config): (&BubbleLook, &HeatmapConfig),
        rect: FlowRect,
        canvas: [u8; 4],
        theme: &ResolvedTheme,
    ) -> Option<Vec<ScenePrim>> {
        let style_of = |config: &HeatmapConfig| {
            let mut style = OrderflowRenderStyle::from_config(config, canvas).sanitized();
            style.resolve_palette(config.palette, &theme.orderflow);
            style
        };
        let preset = |name: &Option<String>| look.presets().get(name.as_deref()?);
        Some(match self {
            Self::Style(LaneSide::Tape, name) => {
                let mut config = config.clone();
                preset(name)?.apply_to(&mut config);
                let style = style_of(&config);
                let colors = bubble_colors(&palette_of(&style), &style.bubbles);
                tape_sample(rect, &style.bubbles, &colors)
            }
            Self::Style(LaneSide::Trail, name) => {
                let tick = (name.as_deref()).and_then(|name| look.presets().tick_spheres(name));
                trail_sample(rect, tick.map(|tick| (tick, config.palette)), canvas, theme)
            }
            Self::Colours(colours, _) => {
                let mut config = config.clone();
                (config.heat_colours, config.heat_profile) = (Some(*colours), colours.profile());
                colours_sample(rect, &style_of(&config))
            }
            Self::Lamp(on) => lamp_sample(rect, *on),
        })
    }
}

/// One picture a row offers: what it shows, the name under it, whether it
/// is the one worn, and the press it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub what: Pictured,
    pub label: String,
    pub worn: bool,
    pub act: Act,
}

/// The press of a size slider dragged from `from` to `to`: the size on the
/// step grid, or none when that is the size the side already has.
#[must_use]
pub fn sized(side: LaneSide, from: f32, to: f32) -> Option<Act> {
    let step = (to / SIZE_STEP).round() * SIZE_STEP;
    let moved = |to: f32| canonical_f32(to, 2) != canonical_f32(from, 2);
    (moved(to) && moved(step)).then_some(Act::Size(side, step))
}

/// A press on a row.
#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Layer(ChartLayer, bool),
    Size(LaneSide, f32),
    ShowTrail(bool),
    /// The side wears the look named; `None` is the Trail's plain style.
    Look(LaneSide, Option<String>),
    /// The L2 wears these colours on this ground, white or dark; `None`
    /// where the theme has one ground only.
    Colours(HeatColours, Option<bool>),
    /// The ground alone, white or dark; the colours worn stay.
    Ground(bool),
    /// The live Tape averages its L2 over time, or shows every level.
    Smooth(bool),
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
    /// The named calls this press sends to pane `pane_id` of tab `tab_id`
    /// showing `view`, in order; none when the press would change nothing or
    /// leave nothing on screen.
    #[must_use]
    pub fn calls(self, at: (u64, u64), view: LaneView) -> Vec<Invoke> {
        let (tab_id, pane_id) = (WireU64::new(at.0), WireU64::new(at.1));
        let heat = |colours: Option<HeatColours>, model| {
            let input = HeatmapLookSetInput {
                tab_id,
                pane_id,
                opacity: None,
                gamma: None,
                colours: colours.map(|colours| colours.name().to_owned()),
                model,
            };
            Invoke::new(CommandId::new(HEATMAP_LOOK_SET.id), &input)
        };
        let lights = |on| {
            Invoke::new(
                CommandId::new(LIGHTS.id),
                &SettingsLightsInput { tab_id, on },
            )
        };
        match self {
            Self::Colours(colours, ground) => {
                let mut calls = vec![heat(Some(colours), None)];
                calls.extend(ground.map(lights));
                calls
            }
            Self::Ground(white) => vec![lights(white)],
            Self::Smooth(on) => {
                let model = if on {
                    HeatModelChoice::Smoothed
                } else {
                    HeatModelChoice::Detailed
                };
                vec![heat(None, Some(model))]
            }
            other => other.call(at, view).into_iter().collect(),
        }
    }

    /// The one call of a press that sends one.
    fn call(self, (tab_id, pane_id): (u64, u64), view: LaneView) -> Option<Invoke> {
        let (tab_id, pane_id) = (WireU64::new(tab_id), WireU64::new(pane_id));
        Some(match self {
            Self::Colours(..) | Self::Ground(_) | Self::Smooth(_) => return None,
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
    Smooth,
}

impl Turn {
    #[must_use]
    pub const fn act(self, on: bool) -> Act {
        match self {
            Self::Layer(layer) => Act::Layer(layer, on),
            Self::Trail => Act::ShowTrail(on),
            Self::Smooth => Act::Smooth(on),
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
    /// Pictures to pick one of; `current` names what is worn when none of
    /// them is it.
    Pictures {
        pictures: Vec<Picture>,
        /// How many share the row's width.
        per_row: u8,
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
    /// A large picture beside the rows, [`LAMP`] in size.
    pub aside: Option<Picture>,
}

/// The caption over the sections every other control stays in, folded until asked for.
pub const MORE: &str = "More settings";

/// The whole page: its blocks, and the line saying where changes are kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub blocks: Vec<Block>,
    pub scope: String,
}

/// The short words for what keeps a layer off.
fn why_blocked(block: LayerBlock) -> &'static str {
    match block {
        blocks::NO_BOOK | blocks::NO_TRADED_VOLUME | blocks::NO_BOOK_AND_NO_VOLUME => {
            NOT_ON_THIS_FEED
        }
        blocks::TAPE_OFF | blocks::TAPE_ONLY_CANDLES => HIDDEN_SIDE,
        _ if block.code == "candle_aggression_requires_tick_bars" => TICK_BARS_ONLY,
        _ if block.code == "candle_aggression_requires_native_prices" => WAITING_FOR_TRADES,
        _ => NOT_NOW,
    }
}

/// One side's rows: the same four on the Tape and on the Trail, then the
/// live Tape's smoothing.
fn side_rows(side: LaneSide, facts: &Facts) -> Vec<Row> {
    let own = match side {
        LaneSide::Tape => &facts.tape,
        LaneSide::Trail => &facts.trail,
    };
    let hidden = (!facts.shown.shows(side)).then(|| {
        if facts.held && side == LaneSide::Tape {
            MARKET_HOLDS_TAPE
        } else {
            HIDDEN_SIDE
        }
    });
    let (bubbles, l2, _) = side_parts(side);
    let row = |label, control, off| Row {
        label,
        control,
        off,
        note: None,
    };
    let switch = |label, layer: Layer, to| {
        // A hidden side blocks its own layers: that is the reason, not the feed.
        let off = hidden.or(layer.blocked.map(why_blocked));
        let (on, turns) = (layer.on, Turn::Layer(to));
        row(label, Control::Switch { on, turns }, off)
    };
    // The Trail has a size and a style of its own on tick bars only.
    let waits = (side == LaneSide::Trail && !facts.tick_chart).then_some(TICK_BARS_ONLY);
    let waits = waits.or(hidden);
    let scale = own.size.unwrap_or(1.0);
    let size_off = waits.or(own.size.is_none().then_some(BUBBLES_OFF));
    let current = (!own.looks.iter().any(|look| look.worn) && !own.look_worn.is_empty())
        .then(|| own.look_worn.clone());
    let pictures = own.looks.iter().map(|look| Picture {
        what: Pictured::Style(side, look.name.clone()),
        label: look.label().to_owned(),
        worn: look.worn,
        act: Act::Look(side, look.name.clone()),
    });
    let looks = Control::Pictures {
        pictures: pictures.collect(),
        per_row: 3,
        current,
    };
    let mut style = row("Bubble style", looks, waits);
    // Off tick bars the Trail has no style of its own and follows the Tape's.
    let follows = !facts.tick_chart && facts.trail.bubbles.blocked.is_none();
    style.note = (side == LaneSide::Tape && follows && facts.view == LaneView::Beside)
        .then_some("On these bars the Trail's dots follow this style too.");
    let mut rows = vec![
        switch("Bubbles", own.bubbles, bubbles),
        row("Bubble size", Control::Size { side, scale }, size_off),
        style,
        switch("L2 (order book)", own.l2, l2),
    ];
    // Only the live Tape averages; the Trail always shows every level.
    if side == LaneSide::Tape {
        let (on, turns) = (facts.heat.smooth, Turn::Smooth);
        let off = hidden.or(own.l2.blocked.map(why_blocked));
        let off = off.or((!own.l2.on).then_some(L2_OFF));
        let mut smooth = row("Smooth live L2", Control::Switch { on, turns }, off);
        smooth.note = Some("Averages each level over time. Off shows every level as it stood.");
        rows.push(smooth);
    }
    rows
}

/// The rows of the L2's colours, which both sides share: every look on the
/// dark ground and on the white, each picture on its own ground, so a press
/// is the colours and the ground at once and the pair worn is the one marked.
fn colour_rows(heat: Heat) -> Vec<Row> {
    let on_white = heat.lights.unwrap_or(false);
    let row = |label, white: bool| {
        let pictures = HeatColours::ALL.iter().map(|&colours| Picture {
            what: Pictured::Colours(colours, white),
            label: colours.label().to_owned(),
            worn: heat.colours == Some(colours) && on_white == white,
            act: Act::Colours(colours, heat.lights.map(|_| white)),
        });
        let config = heat.colours.is_none() && on_white == white;
        Row {
            label,
            control: Control::Pictures {
                pictures: pictures.collect(),
                per_row: 4,
                current: config.then(|| APP_CONFIG_COLOURS.to_owned()),
            },
            off: (white && heat.lights.is_none()).then_some(NO_WHITE_GROUND),
            note: None,
        }
    };
    vec![row("On dark", false), row("On white", true)]
}

/// The ground's lamp beside the colours, where the theme has two grounds:
/// a press flips the ground and keeps the colours, so the frame moves to the
/// same look in the other row.
fn lamp(heat: Heat) -> Option<Picture> {
    let on = heat.lights?;
    Some(Picture {
        what: Pictured::Lamp(on),
        label: if on { "Light on" } else { "Light off" }.to_owned(),
        worn: on,
        act: Act::Ground(!on),
    })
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
        off: if facts.held {
            Some(MARKET_HOLDS_TAPE)
        } else {
            (facts.view == LaneView::CandlesOnly).then_some(LAST_SIDE)
        },
        note: None,
    };
    let mut trail = vec![show_trail];
    trail.extend(side_rows(LaneSide::Trail, facts));
    let scope = match &facts.saved_for {
        Some(asset) => format!(
            "Styles and sizes are saved for {asset}, on every chart that shows it. \
             The Tape's Bubbles and L2 switches are kept with the workspace, not the asset."
        ),
        None => {
            "Saving is off for this asset: styles and sizes last until the chart closes.".to_owned()
        }
    };
    let block = |title, rows| Block {
        title,
        rows,
        aside: None,
    };
    let colours = "L2 COLOURS · Tape and Trail together";
    Page {
        blocks: vec![
            block("TAPE", side_rows(LaneSide::Tape, facts)),
            block("TRAIL", trail),
            Block {
                aside: lamp(facts.heat),
                ..block(colours, colour_rows(facts.heat))
            },
        ],
        scope,
    }
}

#[cfg(test)]
#[path = "flow_page_tests.rs"]
mod tests;
