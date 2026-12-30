//! The drawing tools an operator can place, one row each.
//!
//! A new callable tool is its own file in `crates/drawings/src/tools/`, its
//! name in `register_drawing_tools!` there, and one row in the table below.
//! A row gives the tool its call and its line in the UI behaviour matrix.
//!
//! A tool one row cannot describe writes what it has of those after the table,
//! and `separate` keeps its place in the matrix.

use quantick_control::annotation::{
    CAPABILITY_VERSION, HORIZONTAL_LEVELS_CAPABILITY_ID, PROFILE_CAPABILITY_ID,
    PROFILE_CAPABILITY_VERSION, RECTANGLE_CAPABILITY_ID, ZONE_CAPABILITY_ID, ZONE_TOOL_ID,
};
use quantick_control::registry::RegistryError;
use quantick_control_host::actions::ActionRegistry;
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

/// Turns the table into the ids, the matrix rows and the docking.
macro_rules! drawing_tools {
    ($(
        $tool:literal: $anchors:ident {
            arm: $arm:literal,
            pub const $call:ident: &str = $id:literal;
            title: $title:literal,
            description: $description:literal,
        }
        $(separate $behaviour:ident;)*
    )+) => {
        $(pub const $call: &str = $id;)+

        /// Every drawing tool's row in the UI behaviour matrix, by tool id.
        pub(super) const TOOL_BEHAVIOURS: &[UiBehaviour] = &[$(
            UiBehaviour {
                id: concat!("tool.", $tool),
                title: $arm,
                keys: &[(Source::DrawingTool, $tool)],
                mapping: Mapping::Capabilities(&[$call]),
            },
            $($behaviour,)*
        )+];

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
    }
    "arrow": Place {
        arm: "Arm the arrow",
        pub const ARROW_CAPABILITY_ID: &str = "annotate.arrow.create";
        title: "Place an arrow",
        description: "Draws an arrow between two chart coordinates, attributed to its author and removable in one action.",
    }
    "arrow-mark-down": Place {
        arm: "Arm the down arrow mark",
        pub const ARROW_MARK_DOWN_CAPABILITY_ID: &str = "annotate.arrow_mark_down.create";
        title: "Place a down arrow mark",
        description: "Places a down arrow mark at one chart coordinate.",
    }
    "arrow-mark-up": Place {
        arm: "Arm the up arrow mark",
        pub const ARROW_MARK_UP_CAPABILITY_ID: &str = "annotate.arrow_mark_up.create";
        title: "Place an up arrow mark",
        description: "Places an up arrow mark at one chart coordinate.",
    }
    separate BRUSH;
    "date-range": Chart {
        arm: "Arm the date range",
        pub const DATE_RANGE_CAPABILITY_ID: &str = "annotate.date_range.create";
        title: "Place a date range",
        description: "Marks the bars and time between two chart coordinates, across every band.",
    }
    "ellipse": Chart {
        arm: "Arm the ellipse",
        pub const ELLIPSE_CAPABILITY_ID: &str = "annotate.ellipse.create";
        title: "Place an ellipse",
        description: "Draws an ellipse inside the box two chart coordinates span.",
    }
    "extended-line": Chart {
        arm: "Arm the extended line",
        pub const EXTENDED_LINE_CAPABILITY_ID: &str = "annotate.extended_line.create";
        title: "Place an extended line",
        description: "Draws a line through two chart coordinates, extended both ways.",
    }
    "fib-extension": Chart {
        arm: "Arm the Fibonacci extension",
        pub const FIB_PROJECTION_CAPABILITY_ID: &str = "annotate.fib_projection.create";
        title: "Place a Fibonacci projection",
        description: "Projects one measured move forward from its second chart coordinate; a legacy third coordinate is the projection origin.",
    }
    "fib-retracement": Chart {
        arm: "Arm the Fibonacci retracement",
        pub const FIB_RETRACEMENT_CAPABILITY_ID: &str = "annotate.fib_retracement.create";
        title: "Place a Fibonacci retracement",
        description: "Draws retracement levels over one move between two chart coordinates.",
    }
    separate FIXED_RANGE_PROFILE;
    separate HORIZONTAL_LINE;
    "horizontal-ray": Place {
        arm: "Arm the horizontal ray",
        pub const HORIZONTAL_RAY_CAPABILITY_ID: &str = "annotate.horizontal_ray.create";
        title: "Place a horizontal ray",
        description: "Draws a horizontal ray from one chart coordinate to the right edge.",
    }
    "long-position": Chart {
        arm: "Arm the long position",
        pub const LONG_POSITION_CAPABILITY_ID: &str = "annotate.long_position.create";
        title: "Place a long position plan",
        description: "Draws a long plan: the first chart coordinate is the entry, the second the stop below it or the target above it; the other leg is projected by the default risk/reward (risk 1 : reward N, 1:1 out of the box). A drawing, never an order.",
    }
    "measure": Chart {
        arm: "Arm the measure",
        pub const MEASURE_CAPABILITY_ID: &str = "annotate.measure.create";
        title: "Place a ruler",
        description: "Measures the leg between two chart coordinates in points, percent, bars and time.",
    }
    "parallel-channel": Chart {
        arm: "Arm the parallel channel",
        pub const PARALLEL_CHANNEL_CAPABILITY_ID: &str = "annotate.parallel_channel.create";
        title: "Place a parallel channel",
        description: "Draws a channel whose base joins the first two chart coordinates and whose width reaches the third.",
    }
    "price-range": Chart {
        arm: "Arm the price range",
        pub const PRICE_RANGE_CAPABILITY_ID: &str = "annotate.price_range.create";
        title: "Place a price range",
        description: "Marks the price distance between two chart coordinates.",
    }
    "ray": Chart {
        arm: "Arm the ray",
        pub const RAY_CAPABILITY_ID: &str = "annotate.ray.create";
        title: "Place a ray",
        description: "Draws a ray from the first chart coordinate through the second, extended past it.",
    }
    separate RECTANGLE;
    "short-position": Chart {
        arm: "Arm the short position",
        pub const SHORT_POSITION_CAPABILITY_ID: &str = "annotate.short_position.create";
        title: "Place a short position plan",
        description: "Draws a short plan: the first chart coordinate is the entry, the second the stop above it or the target below it; the other leg is projected by the default risk/reward (risk 1 : reward N, 1:1 out of the box). A drawing, never an order.",
    }
    "text": Place {
        arm: "Arm the text label",
        pub const LABEL_CAPABILITY_ID: &str = "annotate.label.create";
        title: "Place a label",
        description: "Places an anchored note at one chart coordinate, attributed to its author and removable in one action.",
    }
    "trend-line": Chart {
        arm: "Arm the trend line",
        pub const TREND_LINE_CAPABILITY_ID: &str = "annotate.trend_line.create";
        title: "Place a trend line",
        description: "Draws a trend line between two chart coordinates.",
    }
    "triangle": Chart {
        arm: "Arm the triangle",
        pub const TRIANGLE_CAPABILITY_ID: &str = "annotate.triangle.create";
        title: "Place a triangle",
        description: "Draws a triangle on three chart coordinates.",
    }
    "vertical-line": Place {
        arm: "Arm the vertical line",
        pub const VERTICAL_LINE_CAPABILITY_ID: &str = "annotate.vertical_line.create";
        title: "Place a vertical line",
        description: "Draws a vertical line at one chart coordinate's bar, across every band.",
    }
}

/// The brush, which no call places.
const BRUSH: UiBehaviour = UiBehaviour {
    id: "tool.brush",
    title: "Arm the freehand brush",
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
    keys: &[(Source::DrawingTool, "horizontal-line")],
    mapping: Mapping::Capabilities(&[HORIZONTAL_LEVELS_CAPABILITY_ID]),
};

/// The rectangle, one tool under two capabilities: the zone on market-time
/// anchors, the rectangle on chart anchors.
const RECTANGLE: UiBehaviour = UiBehaviour {
    id: "tool.rectangle",
    title: "Arm the rectangle",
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
