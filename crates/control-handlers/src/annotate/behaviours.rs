//! The UI rows of the drawing tool rail and of the objects already on the
//! chart, joined into the matrix by `annotate`'s manifest row.

use quantick_operability::{ExclusionClass, Mapping, Source, UiBehaviour};

/// A drawing tool the rail arms, for which no capability places the object.
///
/// Every other registered tool has an `annotate.*.create` capability; the
/// freehand brush has none.
const PENDING_DRAWING_TOOL: Mapping = Mapping::Excluded {
    class: ExclusionClass::PendingCapability,
    reason: "no `annotate.*` capability places a freehand stroke: the brush completes on \
             release, not on a count of anchors. Tracked in issue 401",
};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "toolrail.favorites.popup",
        title: "Pick a starred drawing tool from the popup Ctrl opens beside the pointer",
        reach: "hold Ctrl alone over the chart",
        keys: &[(
            Source::Authored,
            "the Ctrl popup is a widget over the rail's favorites, not a registry entry",
        )],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "tool.crosshair",
        title: "Arm the crosshair",
        reach: "tool rail",
        keys: &[(Source::RailTool, "Crosshair")],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "tool.pointer",
        title: "Arm the pointer — pan, zoom, select and move",
        reach: "tool rail, Escape",
        keys: &[(Source::RailTool, "Pointer")],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "tool.anchored-vwap",
        title: "Arm the anchored VWAP",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "anchored-vwap")],
        mapping: Mapping::Capabilities(&["annotate.anchored_vwap.create"]),
    },
    UiBehaviour {
        id: "tool.arrow",
        title: "Arm the arrow",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow")],
        mapping: Mapping::Capabilities(&["annotate.arrow.create"]),
    },
    UiBehaviour {
        id: "tool.arrow-mark-down",
        title: "Arm the down arrow mark",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow-mark-down")],
        mapping: Mapping::Capabilities(&["annotate.arrow_mark_down.create"]),
    },
    UiBehaviour {
        id: "tool.arrow-mark-up",
        title: "Arm the up arrow mark",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow-mark-up")],
        mapping: Mapping::Capabilities(&["annotate.arrow_mark_up.create"]),
    },
    UiBehaviour {
        id: "tool.brush",
        title: "Arm the freehand brush",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "brush")],
        mapping: PENDING_DRAWING_TOOL,
    },
    UiBehaviour {
        id: "tool.date-range",
        title: "Arm the date range",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "date-range")],
        mapping: Mapping::Capabilities(&["annotate.date_range.create"]),
    },
    UiBehaviour {
        id: "tool.ellipse",
        title: "Arm the ellipse",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "ellipse")],
        mapping: Mapping::Capabilities(&["annotate.ellipse.create"]),
    },
    UiBehaviour {
        id: "tool.extended-line",
        title: "Arm the extended line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "extended-line")],
        mapping: Mapping::Capabilities(&["annotate.extended_line.create"]),
    },
    UiBehaviour {
        id: "tool.fib-extension",
        title: "Arm the Fibonacci extension",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fib-extension")],
        mapping: Mapping::Capabilities(&["annotate.fib_projection.create"]),
    },
    UiBehaviour {
        id: "tool.fib-retracement",
        title: "Arm the Fibonacci retracement",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fib-retracement")],
        mapping: Mapping::Capabilities(&["annotate.fib_retracement.create"]),
    },
    UiBehaviour {
        id: "tool.fixed-range-profile",
        title: "Arm the fixed-range volume profile",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fixed-range-profile")],
        mapping: Mapping::Capabilities(&["annotate.fixed_range_profile.create"]),
    },
    UiBehaviour {
        id: "tool.horizontal-line",
        title: "Arm the horizontal line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "horizontal-line")],
        mapping: Mapping::Capabilities(&["annotate.horizontal_levels.create"]),
    },
    UiBehaviour {
        id: "tool.horizontal-ray",
        title: "Arm the horizontal ray",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "horizontal-ray")],
        mapping: Mapping::Capabilities(&["annotate.horizontal_ray.create"]),
    },
    UiBehaviour {
        id: "tool.long-position",
        title: "Arm the long position",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "long-position")],
        mapping: Mapping::Capabilities(&["annotate.long_position.create"]),
    },
    UiBehaviour {
        id: "tool.measure",
        title: "Arm the measure",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "measure")],
        mapping: Mapping::Capabilities(&["annotate.measure.create"]),
    },
    UiBehaviour {
        id: "tool.parallel-channel",
        title: "Arm the parallel channel",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "parallel-channel")],
        mapping: Mapping::Capabilities(&["annotate.parallel_channel.create"]),
    },
    UiBehaviour {
        id: "tool.price-range",
        title: "Arm the price range",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "price-range")],
        mapping: Mapping::Capabilities(&["annotate.price_range.create"]),
    },
    UiBehaviour {
        id: "tool.ray",
        title: "Arm the ray",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "ray")],
        mapping: Mapping::Capabilities(&["annotate.ray.create"]),
    },
    UiBehaviour {
        id: "tool.rectangle",
        title: "Arm the rectangle",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "rectangle")],
        mapping: Mapping::Capabilities(&["annotate.zone.create", "annotate.rectangle.create"]),
    },
    UiBehaviour {
        id: "tool.short-position",
        title: "Arm the short position",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "short-position")],
        mapping: Mapping::Capabilities(&["annotate.short_position.create"]),
    },
    UiBehaviour {
        id: "tool.text",
        title: "Arm the text label",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "text")],
        mapping: Mapping::Capabilities(&["annotate.label.create"]),
    },
    UiBehaviour {
        id: "tool.trend-line",
        title: "Arm the trend line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "trend-line")],
        mapping: Mapping::Capabilities(&["annotate.trend_line.create"]),
    },
    UiBehaviour {
        id: "tool.triangle",
        title: "Arm the triangle",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "triangle")],
        mapping: Mapping::Capabilities(&["annotate.triangle.create"]),
    },
    UiBehaviour {
        id: "tool.vertical-line",
        title: "Arm the vertical line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "vertical-line")],
        mapping: Mapping::Capabilities(&["annotate.vertical_line.create"]),
    },
    UiBehaviour {
        id: "drawing.remove",
        title: "Delete a drawing",
        reach: "the object context bar, the canvas right-click menu (drawing section and objects \
                submenu), the object manager, Delete",
        keys: &[(
            Source::Authored,
            "the object context bar, the canvas right-click menu and the object manager rows, \
             resolved per click",
        )],
        mapping: Mapping::Capabilities(&["annotate.remove"]),
    },
    UiBehaviour {
        id: "drawing.duplicate",
        title: "Copy a drawing: duplicate it in place, or copy it and paste it on any chart",
        reach: "the object context bar's Duplicate button, Ctrl+D; on the focused pane, Ctrl+C \
                then Ctrl+V or any native copy and paste (Windows: Ctrl+Insert, Shift+Insert)",
        keys: &[(
            Source::Authored,
            "the Duplicate button, Ctrl+D and the native copy and paste events are read per frame \
             by `app/drawing_input.rs` and the context bar, not entries in a hotkey registry",
        )],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "no capability copies an object; `annotate.*` places four shapes afresh, so an \
             operator re-creates a copy rather than duplicating one. Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "drawing.quick_range_profile",
        title: "Measure a range with a right-drag and turn it into a volume profile",
        reach: "a secondary-button drag on the price band with the Pointer tool, then the \
                range's action bar; a chart click or Escape dismisses the temporary range",
        keys: &[(
            Source::Authored,
            "a secondary-button drag read per frame by `pane/quick_range.rs`, and the action \
             bar `surfaces/drawing_chrome/quick_range.rs` lays out over it; neither is an \
             entry in a registry the drift guard walks",
        )],
        mapping: Mapping::Capabilities(&["annotate.fixed_range_profile.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_fib_retracement",
        title: "Measure a range with a right-drag and turn it into a Fibonacci retracement",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Fib Retracement action",
        keys: &[(
            Source::Authored,
            "the quick-range action bar delegates to the registered Fibonacci retracement tool",
        )],
        mapping: Mapping::Capabilities(&["annotate.fib_retracement.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_fib_projection",
        title: "Measure a range with a right-drag and project it from the final point",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Fib Projection action",
        keys: &[(
            Source::Authored,
            "the quick-range action bar delegates to the registered Fibonacci projection tool",
        )],
        mapping: Mapping::Capabilities(&["annotate.fib_projection.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_rectangle",
        title: "Measure a range with a right-drag and turn its box into a rectangle",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Rectangle action",
        keys: &[(
            Source::Authored,
            "the quick-range action bar delegates to the registered rectangle tool",
        )],
        mapping: Mapping::Capabilities(&["annotate.rectangle.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_trend_line",
        title: "Measure a range with a right-drag and turn its leg into a trend line",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Trend line action",
        keys: &[(
            Source::Authored,
            "the quick-range action bar delegates to the registered trend line tool",
        )],
        mapping: Mapping::Capabilities(&["annotate.trend_line.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_horizontal_levels",
        title: "Measure a range with a right-drag and mark its high and low with horizontal lines",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Horizontal lines action; one line when the range has no height",
        keys: &[(
            Source::Authored,
            "the quick-range action bar places one registered horizontal line per distinct price",
        )],
        mapping: Mapping::Capabilities(&["annotate.horizontal_levels.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_parallel_channel",
        title: "Measure a range with a right-drag and turn its leg into a parallel channel's base",
        reach: "a secondary-button drag on the price band or an indicator pane with the \
                Pointer tool, then the range's Parallel channel action, then a click above or below the leg that sets \
                the channel's width",
        keys: &[(
            Source::Authored,
            "the quick-range action bar arms the registered parallel channel tool with the leg \
             as its first two anchors; the third is the trader's click",
        )],
        mapping: Mapping::Capabilities(&["annotate.parallel_channel.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_long_position",
        title: "Measure a range with a right-drag and turn it into a long position plan",
        reach: "a secondary-button drag on the price band with the Pointer tool, then the range's Long position action; the drag's start is the entry and its end the stop (below) or the target (above)",
        keys: &[(
            Source::Authored,
            "the quick-range action bar places the registered long position tool on the leg's two anchors; the other leg follows the default risk/reward (risk 1 : reward N, 1:1 out of the box)",
        )],
        mapping: Mapping::Capabilities(&["annotate.long_position.create"]),
    },
    UiBehaviour {
        id: "drawing.quick_range_short_position",
        title: "Measure a range with a right-drag and turn it into a short position plan",
        reach: "a secondary-button drag on the price band with the Pointer tool, then the range's Short position action; the drag's start is the entry and its end the stop (above) or the target (below)",
        keys: &[(
            Source::Authored,
            "the quick-range action bar places the registered short position tool on the leg's two anchors; the other leg follows the default risk/reward (risk 1 : reward N, 1:1 out of the box)",
        )],
        mapping: Mapping::Capabilities(&["annotate.short_position.create"]),
    },
    UiBehaviour {
        id: "drawing.select_and_move",
        title: "Select a drawing and drag it, or one of its handles",
        reach: "primary click and drag on the canvas",
        keys: &[(Source::Authored, "a primary click and drag on the canvas")],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "an object can be placed and removed by capability and not moved, so an operator \
             corrects a level by deleting and replacing it. Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "drawing.clear_all",
        title: "Delete every drawing on a chart, behind a count-bearing confirmation",
        reach: "the canvas right-click menu's clear objects entry; the object manager's Delete all",
        keys: &[(
            Source::Authored,
            "a menu entry and a manager button that ask the same question",
        )],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "the annotate tier never discards work done by hand: `annotate.remove` refuses an \
             object the trader drew, so an operator removes its own marks one by one. Tracked \
             in issue 401",
        },
    },
];
