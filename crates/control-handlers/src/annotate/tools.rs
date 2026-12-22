//! The drawing tools an operator can place, one row each.
//!
//! A new callable tool is its own file in `crates/drawings/src/tools/`, its
//! name in `register_drawing_tools!` there, and one row in the table below.
//! A row gives the tool its call, its line in the UI behaviour matrix and the
//! readback that settles a lost answer. A row with `proof: LATER` also needs a
//! line in `LATER_SHAPES` (`annotate_tests.rs`), the test it cites; no check
//! notices when that line is missing.
//!
//! A tool one row cannot describe writes what it has of those three after the
//! table, and `separate` keeps its place in the matrix.

use quantick_control::annotation::{
    CAPABILITY_VERSION, HORIZONTAL_LEVELS_CAPABILITY_ID, PROFILE_CAPABILITY_ID,
    PROFILE_CAPABILITY_VERSION, RECTANGLE_CAPABILITY_ID, REMOVE_CAPABILITY_ID, ZONE_CAPABILITY_ID,
    ZONE_TOOL_ID,
};
use quantick_control::registry::{IdempotencyPolicy::Forbidden, RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::analysis::DRAWINGS_SCOPE_ID;
use quantick_control_wire::readback::{
    EVERY_FORBIDDEN_TEST, Expect, Readback, flatten, snapshot, total,
};
use quantick_operability::{ExclusionClass, Mapping, Source, UiBehaviour};

use super::{Annotate, Chart, Place, placing};
use crate::JournalAccess;
use crate::call::{CallSpec, dock_call};
use crate::lend::Lend;

/// One placement call: what it publishes, and the drawing tool it places.
pub trait ToolCall {
    const TOOL: &'static str;
    const SPEC: CallSpec;
    const VERSION: u32 = CAPABILITY_VERSION;
}

/// Turns the table into the ids, the matrix rows, the readbacks and the docking.
macro_rules! drawing_tools {
    ($(
        $tool:literal: $anchors:ident {
            arm: $arm:literal,
            pub const $call:ident: &str = $id:literal;
            title: $title:literal,
            description: $description:literal,
            sample: $sample:expr,
            proof: $proof:expr,
        }
        $(separate $behaviour:ident;)*
    )+) => {
        $(pub const $call: &str = $id;)+

        /// Every drawing tool's row in the UI behaviour matrix, by tool id.
        pub(super) const TOOL_BEHAVIOURS: &[UiBehaviour] = &[$(
            UiBehaviour {
                id: concat!("tool.", $tool),
                title: $arm,
                reach: TOOL_REACH,
                keys: &[(Source::DrawingTool, $tool)],
                mapping: Mapping::Capabilities(&[$call]),
            },
            $($behaviour,)*
        )+];

        const TOOL_READBACKS: &[Readback] = &[$(created($call, $sample, $proof)),+];

        /// Dock the call of every row.
        pub(super) fn dock_tools<H: Lend<Annotate> + ?Sized, A: JournalAccess>(
            registry: &mut ActionRegistry<H, A>,
        ) -> Result<(), RegistryError> {
            $({
                struct Row;
                impl ToolCall for Row {
                    const TOOL: &'static str = $tool;
                    const SPEC: CallSpec = placing($call, $title, $description);
                }
                dock_call::<$anchors<Row>, H, A>(registry)?;
            })+
            Ok(())
        }
    };
}

// `Place` takes v1 market-time anchors, `Chart` chart anchors with future
// space. Rows are in tool id order, the order the matrix renders.
drawing_tools! {
    "anchored-vwap": Place {
        arm: "Arm the anchored VWAP",
        pub const ANCHORED_VWAP_CAPABILITY_ID: &str = "annotate.anchored_vwap.create";
        title: "Place an anchored VWAP",
        description: "Anchors a volume-weighted average price at one chart coordinate's bar and draws it to the live edge.",
        sample: ONE,
        proof: LATER,
    }
    "arrow": Place {
        arm: "Arm the arrow",
        pub const ARROW_CAPABILITY_ID: &str = "annotate.arrow.create";
        title: "Place an arrow",
        description: "Draws an arrow between two chart coordinates, attributed to its author and removable in one action.",
        sample: TWO,
        proof: LATER,
    }
    "arrow-mark-down": Place {
        arm: "Arm the down arrow mark",
        pub const ARROW_MARK_DOWN_CAPABILITY_ID: &str = "annotate.arrow_mark_down.create";
        title: "Place a down arrow mark",
        description: "Places a down arrow mark at one chart coordinate.",
        sample: ONE,
        proof: LATER,
    }
    "arrow-mark-up": Place {
        arm: "Arm the up arrow mark",
        pub const ARROW_MARK_UP_CAPABILITY_ID: &str = "annotate.arrow_mark_up.create";
        title: "Place an up arrow mark",
        description: "Places an up arrow mark at one chart coordinate.",
        sample: ONE,
        proof: LATER,
    }
    separate BRUSH;
    "date-range": Chart {
        arm: "Arm the date range",
        pub const DATE_RANGE_CAPABILITY_ID: &str = "annotate.date_range.create";
        title: "Place a date range",
        description: "Marks the bars and time between two chart coordinates, across every band.",
        sample: CHART,
        proof: LATER,
    }
    "ellipse": Chart {
        arm: "Arm the ellipse",
        pub const ELLIPSE_CAPABILITY_ID: &str = "annotate.ellipse.create";
        title: "Place an ellipse",
        description: "Draws an ellipse inside the box two chart coordinates span.",
        sample: CHART,
        proof: LATER,
    }
    "extended-line": Chart {
        arm: "Arm the extended line",
        pub const EXTENDED_LINE_CAPABILITY_ID: &str = "annotate.extended_line.create";
        title: "Place an extended line",
        description: "Draws a line through two chart coordinates, extended both ways.",
        sample: CHART,
        proof: LATER,
    }
    "fib-extension": Chart {
        arm: "Arm the Fibonacci extension",
        pub const FIB_PROJECTION_CAPABILITY_ID: &str = "annotate.fib_projection.create";
        title: "Place a Fibonacci projection",
        description: "Projects one measured move forward from its second chart coordinate; a legacy third coordinate is the projection origin.",
        sample: CHART,
        proof: SHAPE,
    }
    "fib-retracement": Chart {
        arm: "Arm the Fibonacci retracement",
        pub const FIB_RETRACEMENT_CAPABILITY_ID: &str = "annotate.fib_retracement.create";
        title: "Place a Fibonacci retracement",
        description: "Draws retracement levels over one move between two chart coordinates.",
        sample: CHART,
        proof: SHAPE,
    }
    separate FIXED_RANGE_PROFILE;
    separate HORIZONTAL_LINE;
    "horizontal-ray": Place {
        arm: "Arm the horizontal ray",
        pub const HORIZONTAL_RAY_CAPABILITY_ID: &str = "annotate.horizontal_ray.create";
        title: "Place a horizontal ray",
        description: "Draws a horizontal ray from one chart coordinate to the right edge.",
        sample: ONE,
        proof: LATER,
    }
    "long-position": Chart {
        arm: "Arm the long position",
        pub const LONG_POSITION_CAPABILITY_ID: &str = "annotate.long_position.create";
        title: "Place a long position plan",
        description: "Draws a long plan: the first chart coordinate is the entry, the second the stop below it or the target above it; the other leg is projected by the default risk/reward (risk 1 : reward N, 1:1 out of the box). A drawing, never an order.",
        sample: CHART,
        proof: POSITION,
    }
    "measure": Chart {
        arm: "Arm the measure",
        pub const MEASURE_CAPABILITY_ID: &str = "annotate.measure.create";
        title: "Place a ruler",
        description: "Measures the leg between two chart coordinates in points, percent, bars and time.",
        sample: CHART,
        proof: LATER,
    }
    "parallel-channel": Chart {
        arm: "Arm the parallel channel",
        pub const PARALLEL_CHANNEL_CAPABILITY_ID: &str = "annotate.parallel_channel.create";
        title: "Place a parallel channel",
        description: "Draws a channel whose base joins the first two chart coordinates and whose width reaches the third.",
        sample: CORNERS,
        proof: SHAPE,
    }
    "price-range": Chart {
        arm: "Arm the price range",
        pub const PRICE_RANGE_CAPABILITY_ID: &str = "annotate.price_range.create";
        title: "Place a price range",
        description: "Marks the price distance between two chart coordinates.",
        sample: CHART,
        proof: LATER,
    }
    "ray": Chart {
        arm: "Arm the ray",
        pub const RAY_CAPABILITY_ID: &str = "annotate.ray.create";
        title: "Place a ray",
        description: "Draws a ray from the first chart coordinate through the second, extended past it.",
        sample: CHART,
        proof: LATER,
    }
    separate RECTANGLE;
    "short-position": Chart {
        arm: "Arm the short position",
        pub const SHORT_POSITION_CAPABILITY_ID: &str = "annotate.short_position.create";
        title: "Place a short position plan",
        description: "Draws a short plan: the first chart coordinate is the entry, the second the stop above it or the target below it; the other leg is projected by the default risk/reward (risk 1 : reward N, 1:1 out of the box). A drawing, never an order.",
        sample: CHART,
        proof: POSITION,
    }
    "text": Place {
        arm: "Arm the text label",
        pub const LABEL_CAPABILITY_ID: &str = "annotate.label.create";
        title: "Place a label",
        description: "Places an anchored note at one chart coordinate, attributed to its author and removable in one action.",
        sample: LABEL,
        proof: &[LABEL_TEST, EVERY_FORBIDDEN_TEST],
    }
    "trend-line": Chart {
        arm: "Arm the trend line",
        pub const TREND_LINE_CAPABILITY_ID: &str = "annotate.trend_line.create";
        title: "Place a trend line",
        description: "Draws a trend line between two chart coordinates.",
        sample: CHART,
        proof: SHAPE,
    }
    "triangle": Chart {
        arm: "Arm the triangle",
        pub const TRIANGLE_CAPABILITY_ID: &str = "annotate.triangle.create";
        title: "Place a triangle",
        description: "Draws a triangle on three chart coordinates.",
        sample: CORNERS,
        proof: LATER,
    }
    "vertical-line": Place {
        arm: "Arm the vertical line",
        pub const VERTICAL_LINE_CAPABILITY_ID: &str = "annotate.vertical_line.create";
        title: "Place a vertical line",
        description: "Draws a vertical line at one chart coordinate's bar, across every band.",
        sample: ONE,
        proof: LATER,
    }
}

/// Where the trader arms any drawing tool.
const TOOL_REACH: &str = "tool rail, family flyout, canvas right-click";

/// The brush, which no call places.
const BRUSH: UiBehaviour = UiBehaviour {
    id: "tool.brush",
    title: "Arm the freehand brush",
    reach: TOOL_REACH,
    keys: &[(Source::DrawingTool, "brush")],
    mapping: Mapping::Excluded {
        class: ExclusionClass::PendingCapability,
        reason: "no `annotate.*` capability places a freehand stroke: the brush completes on \
                 release, not on a count of anchors. Tracked in issue 401",
    },
};

/// The profile, one capability at two versions: v1 on market-time anchors, v2
/// on chart anchors.
const FIXED_RANGE_PROFILE: UiBehaviour = UiBehaviour {
    id: "tool.fixed-range-profile",
    title: "Arm the fixed-range volume profile",
    reach: TOOL_REACH,
    keys: &[(Source::DrawingTool, "fixed-range-profile")],
    mapping: Mapping::Capabilities(&[PROFILE_CAPABILITY_ID]),
};

pub(super) struct MarketProfile;
impl ToolCall for MarketProfile {
    const TOOL: &'static str = quantick_drawings::frvp::TOOL_ID;
    const SPEC: CallSpec = placing(
        PROFILE_CAPABILITY_ID,
        "Place a fixed-range volume profile",
        "Folds traded volume over the market-time range between two chart coordinates and places the result as an attributed drawing.",
    );
}

pub(super) struct ChartProfile;
impl ToolCall for ChartProfile {
    const TOOL: &'static str = quantick_drawings::frvp::TOOL_ID;
    const SPEC: CallSpec = placing(
        PROFILE_CAPABILITY_ID,
        "Place a fixed-range volume profile",
        "Folds traded volume over a chart range, including projected space beyond the latest bar.",
    );
    const VERSION: u32 = PROFILE_CAPABILITY_VERSION;
}

/// The horizontal line, placed one per price by [`super::HorizontalLevels`].
const HORIZONTAL_LINE: UiBehaviour = UiBehaviour {
    id: "tool.horizontal-line",
    title: "Arm the horizontal line",
    reach: TOOL_REACH,
    keys: &[(Source::DrawingTool, "horizontal-line")],
    mapping: Mapping::Capabilities(&[HORIZONTAL_LEVELS_CAPABILITY_ID]),
};

/// The rectangle, one tool under two capabilities: the zone on market-time
/// anchors, the rectangle on chart anchors.
const RECTANGLE: UiBehaviour = UiBehaviour {
    id: "tool.rectangle",
    title: "Arm the rectangle",
    reach: TOOL_REACH,
    keys: &[(Source::DrawingTool, "rectangle")],
    mapping: Mapping::Capabilities(&[ZONE_CAPABILITY_ID, RECTANGLE_CAPABILITY_ID]),
};

pub(super) struct Zone;
impl ToolCall for Zone {
    const TOOL: &'static str = ZONE_TOOL_ID;
    const SPEC: CallSpec = placing(
        ZONE_CAPABILITY_ID,
        "Place a zone",
        "Draws a rectangular region between two chart coordinates, attributed to its author and removable in one action.",
    );
}

pub(super) struct Rectangle;
impl ToolCall for Rectangle {
    const TOOL: &'static str = ZONE_TOOL_ID;
    const SPEC: CallSpec = placing(
        RECTANGLE_CAPABILITY_ID,
        "Place a rectangle",
        "Draws a rectangle on two chart coordinates, including projected space beyond the latest bar.",
    );
}

/// The readbacks of the calls the table does not hold.
const HAND_READBACKS: &[Readback] = &[
    created(PROFILE_CAPABILITY_ID, TWO, SHAPE),
    created(ZONE_CAPABILITY_ID, TWO, LATER),
    created(RECTANGLE_CAPABILITY_ID, CHART, SHAPE),
    // Two anchors at one price: one line, so one more authored drawing.
    Readback {
        applied_when: CREATED_LEVELS_BY_CALLER,
        ..created(
            HORIZONTAL_LEVELS_CAPABILITY_ID,
            r#"{"anchors": {level_anchors}}"#,
            &[LEVELS_TEST, EVERY_FORBIDDEN_TEST],
        )
    },
    snapshot(
        REMOVE_CAPABILITY_ID,
        Forbidden,
        DRAWINGS_SCOPE_ID,
        "tabs[].panes[].drawings[].drawing_id",
        "the named `annotation_id` is no longer listed; when the pane's `drawings_truncated` is set an unlisted id proves nothing, so read `events.read` `annotate.object.removed` from the pre-call cursor, which is journaled only for a removal that happened",
        LATER,
    )
    .replays(1, Expect::Stays, r#"{"annotation_id": "1"}"#),
];

/// How a client reconciles an interrupted call that puts a drawing on the
/// chart, or takes one off; `crate::retry_matrix` joins every family's rows.
pub const READBACKS: &[Readback] = &flatten::<{ total(READBACK_PARTS) }>(READBACK_PARTS);
const READBACK_PARTS: &[&[Readback]] = &[TOOL_READBACKS, HAND_READBACKS];

/// The owner tests that place a create row's drawing attributed to its
/// caller: the shape tables, and the label, levels and position tests. A new
/// tool joins `LATER_SHAPES` in `annotate_tests.rs`, so its proof is `LATER`.
const LATER_TEST: &str = "each_later_shape_places_attributed_refuses_and_removes";
const SHAPE_TEST: &str = "each_shape_capability_places_its_own_tool";
const LABEL_TEST: &str = "a_label_call_and_its_drawing_intent_give_the_same_mark_and_effect";
const LEVELS_TEST: &str = "horizontal_levels_and_their_intent_place_the_same_lines";
const POSITION_TEST: &str = "a_position_plan_answers_the_legs_it_placed";

const CREATED_BY_CALLER: &str = "a drawing authored by the caller, of the call's `tool_id`, that the pre-call reading lacked; the author name is not authenticated, so keep one create per tool in flight. A pane lists at most 512 drawings: when its `drawings_truncated` is set, read `events.read` `annotate.object.created` from the pre-call cursor instead";
const CREATED_LEVELS_BY_CALLER: &str = "one `horizontal-line` per distinct price of the two anchors, authored by the caller, that the pre-call reading lacked: two when the prices differ, one when they are equal. A pane lists at most 512 drawings: when its `drawings_truncated` is set, read `events.read` `annotate.object.created` from the pre-call cursor instead";
/// The field a create's readback counts the caller's drawings by.
const AUTHOR_PATH: &str = "tabs[].panes[].drawings[].author.client_name";

/// The samples a create is replayed with, by the anchors its tool takes.
const ONE: &str = r#"{"anchors": [{anchor}]}"#;
const TWO: &str = r#"{"anchors": {anchors}}"#;
const CHART: &str = r#"{"anchors": {chart_anchors}}"#;
const CORNERS: &str = r#"{"anchors": {chart_corners}}"#;
const LABEL: &str = r#"{"anchors": [{anchor}], "text": "lost label"}"#;

/// A create's row: the caller's new drawing, read back by its author, proven
/// by the owner test that places it, and the sample the drift guard checks
/// against its input schema.
const fn created(capability: &'static str, sample: &'static str, proof: Proof) -> Readback {
    snapshot(
        capability,
        Forbidden,
        DRAWINGS_SCOPE_ID,
        AUTHOR_PATH,
        CREATED_BY_CALLER,
        proof,
    )
    .replays(1, Expect::Stays, sample)
}

type Proof = &'static [&'static str];
const LATER: Proof = &[LATER_TEST, EVERY_FORBIDDEN_TEST];
const SHAPE: Proof = &[SHAPE_TEST, EVERY_FORBIDDEN_TEST];
const POSITION: Proof = &[POSITION_TEST, EVERY_FORBIDDEN_TEST];
