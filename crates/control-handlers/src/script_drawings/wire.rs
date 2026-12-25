//! The wire shapes of [`super`]'s read: each script on the pane, its counts,
//! and the drawings the chart paints for it. Prices are canonical decimals,
//! colours `#rrggbbaa`, sizes points.
use quantick_control::annotation::ANNOTATION_PRICE_DECIMALS;
use quantick_control::error::ControlError;
use quantick_control::wire::{CanonicalDecimal, WireU64, canonical_f32, canonical_f64, wire_usize};
use quantick_control_host::authority::{READ, SCRIPT_MODULE_ID, Spec};
use quantick_control_wire::analysis::colour;
use quantick_indicators::{self as indicators, DrawStatus, TextAnchor, TextSize};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const DRAWINGS_CAPABILITY_ID: &str = "indicator.script.drawings.read";
/// The most drawings one answer lists, shared across its scripts in order.
pub const MAX_DRAWINGS: usize = 512;
/// The most scripts one answer lists.
pub const MAX_SCRIPTS: usize = 64;
/// Sizes in points keep this many decimals.
const SIZE_DECIMALS: u32 = 2;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Input {
    /// The tab, as `analysis.indicators` lists it.
    pub tab_id: WireU64,
    /// The pane on that tab, as `analysis.indicators` lists it.
    pub pane_id: WireU64,
    /// Only this script slot; absent, every script on the pane.
    #[serde(default)]
    pub slot_id: Option<WireU64>,
    /// Skip this many of each listed script's drawings, oldest first, to page
    /// past [`MAX_DRAWINGS`].
    #[serde(default)]
    pub offset: Option<WireU64>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Document {
    pub tab_id: WireU64,
    pub pane_id: WireU64,
    /// The first [`MAX_SCRIPTS`], in the pane's order.
    pub scripts: Vec<Script>,
    pub scripts_total: WireU64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Script {
    pub slot_id: WireU64,
    /// `script.<name>`.
    pub kind: String,
    pub title: String,
    /// Whether the chart paints this script now: shown, running and given a
    /// place. A hidden or failed script still lists what it holds.
    pub painted: bool,
    /// Whether the list is the forming bar's transient set, which the chart
    /// paints in place of the committed one until the bar closes.
    pub preview: bool,
    /// Drawings kept, of every kind.
    pub kept: WireU64,
    /// The most drawings of one kind a script keeps.
    pub limit: WireU64,
    /// `draw.*` calls refused since the first bar.
    pub refused: WireU64,
    /// Drawings removed to make room, since the first bar.
    pub replaced: WireU64,
    /// Oldest key first, after `offset`, within the answer's shared cap.
    pub drawings: Vec<Drawing>,
    pub drawings_total: WireU64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Drawing {
    /// The script's own name for it.
    pub key: String,
    /// `trail` (the candle side), `tape` (the right-hand lane) or `both`.
    pub area: String,
    /// Whether the chart paints it now: its script is painted and its area
    /// includes the candle side. A `tape` drawing is kept but not painted
    /// until the lane draws script marks.
    pub painted: bool,
    pub shape: Shape,
}

/// One point: a price at a bar, fixed when the script drew it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct Anchor {
    /// The bar's index, as the chart's slots count them.
    pub bar: i64,
    /// The instant the script named, or the bar's open, in Unix milliseconds.
    pub time_unix_ms: i64,
    /// Null when not finite.
    pub price: Option<CanonicalDecimal>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Line {
        from: Anchor,
        to: Anchor,
        color: String,
        width: Option<CanonicalDecimal>,
        dashed: bool,
    },
    Box {
        from: Anchor,
        to: Anchor,
        border: String,
        fill: String,
    },
    Text {
        at: Anchor,
        text: String,
        color: String,
        /// `small`, `normal` or `large`.
        size: String,
        /// `above`, `below` or `center`.
        anchor: String,
    },
    Circle {
        at: Anchor,
        radius: Option<CanonicalDecimal>,
        color: String,
        filled: bool,
    },
}

pub const DRAWINGS: Spec = Spec {
    id: DRAWINGS_CAPABILITY_ID,
    module: SCRIPT_MODULE_ID,
    title: "Read one pane's script drawings",
    description: "Reads the drawings each script on one exact pane keeps (draw.line, draw.box, draw.text, draw.circle), as the chart paints them: the forming bar's transient set while one is live (`preview`), else the committed set. Each script reports slot, kind, title, whether the chart paints it now, and its counts: kept, the per-kind limit, calls refused and drawings replaced to make room, the same counts the chart's badge shows. Drawings list oldest key first with key, area (trail, tape or both), whether the chart paints it now (a tape-only drawing is kept but not painted yet) and shape: anchors as bar, Unix-millisecond time and price, colours as #rrggbbaa, sizes in points. At most 512 drawings per answer, shared across scripts in pane order; each script reports its total, and `slot_id` with `offset` pages one script. A pane holding no script, or a `slot_id` that is not a script on it, is refused with control.invalid_request and `details.reason` no_script; an unknown tab or pane is refused too. Changes nothing.",
    permissions: &["observe", "observe.indicators", "observe.user_text"],
    stale_input_safety: None,
    posture: READ,
    pagination: None,
};

/// The refusal for a pane, or a named slot, that holds no script.
pub fn no_script(input: &Input) -> ControlError {
    let target = match input.slot_id {
        Some(slot) => format!("slot {} on pane {}", slot.get(), input.pane_id.get()),
        None => format!("pane {}", input.pane_id.get()),
    };
    let mut error = ControlError::invalid_request(format!("{target} holds no script"));
    error.context.details = Some(json!({ "reason": "no_script" }));
    error
}

/// The refusal for a pane the named tab does not hold.
pub fn unknown_pane(input: &Input) -> ControlError {
    let mut error = ControlError::invalid_request(format!(
        "tab {} holds no pane with id {}",
        input.tab_id.get(),
        input.pane_id.get()
    ));
    error.context.details = Some(json!({ "reason": "unknown_pane" }));
    error
}

/// The counts, as one script reports them.
pub fn counts(status: &DrawStatus) -> [WireU64; 4] {
    [
        wire_usize(status.kept),
        wire_usize(status.limit),
        WireU64::new(status.refused),
        WireU64::new(status.replaced),
    ]
}

/// One kept drawing on the wire, of a script the chart paints when
/// `script_painted`.
pub fn drawing(drawing: &indicators::Drawing, script_painted: bool) -> Drawing {
    Drawing {
        key: drawing.key.clone(),
        area: area(drawing.area).to_owned(),
        painted: script_painted && drawing.area.on_trail(),
        shape: shape(&drawing.shape),
    }
}

fn area(area: indicators::Area) -> &'static str {
    match area {
        indicators::Area::Trail => "trail",
        indicators::Area::Tape => "tape",
        indicators::Area::Both => "both",
    }
}

fn anchor(at: &indicators::Anchor) -> Anchor {
    Anchor {
        bar: at.bar,
        time_unix_ms: at.time,
        price: canonical_f64(at.price, ANNOTATION_PRICE_DECIMALS),
    }
}

fn size(points: f32) -> Option<CanonicalDecimal> {
    canonical_f32(points, SIZE_DECIMALS)
}

fn shape(shape: &indicators::Shape) -> Shape {
    match shape {
        indicators::Shape::Line {
            from,
            to,
            color,
            width,
            dashed,
        } => Shape::Line {
            from: anchor(from),
            to: anchor(to),
            color: colour(*color),
            width: size(*width),
            dashed: *dashed,
        },
        indicators::Shape::Box {
            from,
            to,
            border,
            fill,
        } => Shape::Box {
            from: anchor(from),
            to: anchor(to),
            border: colour(*border),
            fill: colour(*fill),
        },
        indicators::Shape::Text {
            at,
            text,
            color,
            size,
            anchor: placed,
        } => Shape::Text {
            at: anchor(at),
            text: text.clone(),
            color: colour(*color),
            size: match size {
                TextSize::Small => "small",
                TextSize::Normal => "normal",
                TextSize::Large => "large",
            }
            .to_owned(),
            anchor: match placed {
                TextAnchor::Above => "above",
                TextAnchor::Below => "below",
                TextAnchor::Center => "center",
            }
            .to_owned(),
        },
        indicators::Shape::Circle {
            at,
            radius,
            color,
            filled,
        } => Shape::Circle {
            at: anchor(at),
            radius: size(*radius),
            color: colour(*color),
            filled: *filled,
        },
    }
}
