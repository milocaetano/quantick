//! The tool rail, and the objects a trader has already put on the chart.
//!
//! Read [`super`] first: it says why the rows are written, how they are
//! joined, and what the drift guard does with them.

use super::{ExclusionClass, Mapping, Source, UiBehaviour};

/// A drawing tool the rail arms, for which no capability places the object.
///
/// Every other registered tool has an `annotate.*.create` capability; the
/// freehand brush has none.
const PENDING_DRAWING_TOOL: Mapping = Mapping::Excluded {
    class: ExclusionClass::PendingCapability,
    reason: "no `annotate.*` capability places a freehand stroke: the brush completes on \
             release, not on a count of anchors. Tracked in issue 401",
};

/// The tool rail.
pub const TOOL_RAIL: &[UiBehaviour] = &[
    UiBehaviour {
        id: "toolrail.dock.set",
        title: "Park the drawing rail on the left, top or bottom edge",
        reach: "window menu, Panels, and dragging the rail grip",
        keys: &[
            (Source::ToolboxDock, "Left"),
            (Source::ToolboxDock, "Top"),
            (Source::ToolboxDock, "Bottom"),
            (Source::MenuEntry, "Left"),
            (Source::MenuEntry, "Top"),
            (Source::MenuEntry, "Bottom"),
        ],
        mapping: capability!("toolrail.dock.set"),
    },
    UiBehaviour {
        id: "toolrail.visible.toggle",
        title: "Show or hide the drawing rail",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Hidden")],
        mapping: capability!("toolrail.visible.toggle"),
    },
    UiBehaviour {
        id: "toolrail.magnet.toggle",
        title: "Snap drawing anchors to the candle's open, high, low or close",
        reach: "tool rail magnet button; the rail's More menu on its narrowest stage",
        keys: &[(
            Source::Authored,
            "the rail's magnet button and its More menu entry are widgets, not registry entries",
        )],
        mapping: capability!("annotate.magnet.set"),
    },
    UiBehaviour {
        id: "toolrail.favorites.popup",
        title: "Pick a starred drawing tool from the popup Ctrl opens beside the pointer",
        reach: "hold Ctrl alone over the chart",
        keys: &[(
            Source::Authored,
            "the Ctrl popup is a widget over the rail's favorites, not a registry entry",
        )],
        mapping: excluded!(
            PendingCapability,
            "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "tool.crosshair",
        title: "Arm the crosshair",
        reach: "tool rail",
        keys: &[(Source::RailTool, "Crosshair")],
        mapping: excluded!(
            PendingCapability,
            "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "tool.pointer",
        title: "Arm the pointer — pan, zoom, select and move",
        reach: "tool rail, Escape",
        keys: &[(Source::RailTool, "Pointer")],
        mapping: excluded!(
            PendingCapability,
            "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "tool.anchored-vwap",
        title: "Arm the anchored VWAP",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "anchored-vwap")],
        mapping: capability!("annotate.anchored_vwap.create"),
    },
    UiBehaviour {
        id: "tool.arrow",
        title: "Arm the arrow",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow")],
        mapping: capability!("annotate.arrow.create"),
    },
    UiBehaviour {
        id: "tool.arrow-mark-down",
        title: "Arm the down arrow mark",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow-mark-down")],
        mapping: capability!("annotate.arrow_mark_down.create"),
    },
    UiBehaviour {
        id: "tool.arrow-mark-up",
        title: "Arm the up arrow mark",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "arrow-mark-up")],
        mapping: capability!("annotate.arrow_mark_up.create"),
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
        mapping: capability!("annotate.date_range.create"),
    },
    UiBehaviour {
        id: "tool.ellipse",
        title: "Arm the ellipse",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "ellipse")],
        mapping: capability!("annotate.ellipse.create"),
    },
    UiBehaviour {
        id: "tool.extended-line",
        title: "Arm the extended line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "extended-line")],
        mapping: capability!("annotate.extended_line.create"),
    },
    UiBehaviour {
        id: "tool.fib-extension",
        title: "Arm the Fibonacci extension",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fib-extension")],
        mapping: capability!("annotate.fib_projection.create"),
    },
    UiBehaviour {
        id: "tool.fib-retracement",
        title: "Arm the Fibonacci retracement",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fib-retracement")],
        mapping: capability!("annotate.fib_retracement.create"),
    },
    UiBehaviour {
        id: "tool.fixed-range-profile",
        title: "Arm the fixed-range volume profile",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "fixed-range-profile")],
        mapping: capability!("annotate.fixed_range_profile.create"),
    },
    UiBehaviour {
        id: "tool.horizontal-line",
        title: "Arm the horizontal line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "horizontal-line")],
        mapping: capability!("annotate.horizontal_levels.create"),
    },
    UiBehaviour {
        id: "tool.horizontal-ray",
        title: "Arm the horizontal ray",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "horizontal-ray")],
        mapping: capability!("annotate.horizontal_ray.create"),
    },
    UiBehaviour {
        id: "tool.long-position",
        title: "Arm the long position",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "long-position")],
        mapping: capability!("annotate.long_position.create"),
    },
    UiBehaviour {
        id: "tool.measure",
        title: "Arm the measure",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "measure")],
        mapping: capability!("annotate.measure.create"),
    },
    UiBehaviour {
        id: "tool.parallel-channel",
        title: "Arm the parallel channel",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "parallel-channel")],
        mapping: capability!("annotate.parallel_channel.create"),
    },
    UiBehaviour {
        id: "tool.price-range",
        title: "Arm the price range",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "price-range")],
        mapping: capability!("annotate.price_range.create"),
    },
    UiBehaviour {
        id: "tool.ray",
        title: "Arm the ray",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "ray")],
        mapping: capability!("annotate.ray.create"),
    },
    UiBehaviour {
        id: "tool.rectangle",
        title: "Arm the rectangle",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "rectangle")],
        mapping: capability!("annotate.zone.create", "annotate.rectangle.create"),
    },
    UiBehaviour {
        id: "tool.short-position",
        title: "Arm the short position",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "short-position")],
        mapping: capability!("annotate.short_position.create"),
    },
    UiBehaviour {
        id: "tool.text",
        title: "Arm the text label",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "text")],
        mapping: capability!("annotate.label.create"),
    },
    UiBehaviour {
        id: "tool.trend-line",
        title: "Arm the trend line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "trend-line")],
        mapping: capability!("annotate.trend_line.create"),
    },
    UiBehaviour {
        id: "tool.triangle",
        title: "Arm the triangle",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "triangle")],
        mapping: capability!("annotate.triangle.create"),
    },
    UiBehaviour {
        id: "tool.vertical-line",
        title: "Arm the vertical line",
        reach: "tool rail, family flyout, canvas right-click",
        keys: &[(Source::DrawingTool, "vertical-line")],
        mapping: capability!("annotate.vertical_line.create"),
    },
];

/// Objects already on the chart.
pub const OBJECTS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "drawing.text.properties",
        title: "Edit a note's words, font, size, color, background, border and wrapping",
        reach: "inline editor, text properties tab and size slider",
        keys: &[(Source::Authored, "the text properties widgets")],
        mapping: capability!("annotate.text.set"),
    },
    UiBehaviour {
        id: "drawing.text.repeat",
        title: "Place another independent note in the selected style",
        reach: "the text properties bar T button",
        keys: &[(Source::Authored, "the text properties bar repeat button")],
        mapping: capability!("annotate.text.repeat"),
    },
    UiBehaviour {
        id: "attention.mark.create",
        title: "Take a mark of what is under the pointer",
        reach: "Ctrl+M",
        keys: &[(Source::Hotkey, "MARK_SHORTCUT")],
        mapping: capability!("attention.mark.create"),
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
        mapping: capability!("annotate.remove"),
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
        mapping: excluded!(
            PendingCapability,
            "no capability copies an object; `annotate.*` places four shapes afresh, so an \
             operator re-creates a copy rather than duplicating one. Tracked in issue 401"
        ),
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
        mapping: capability!("annotate.fixed_range_profile.create"),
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
        mapping: capability!("annotate.fib_retracement.create"),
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
        mapping: capability!("annotate.fib_projection.create"),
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
        mapping: capability!("annotate.rectangle.create"),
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
        mapping: capability!("annotate.trend_line.create"),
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
        mapping: capability!("annotate.horizontal_levels.create"),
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
        mapping: capability!("annotate.parallel_channel.create"),
    },
    UiBehaviour {
        id: "drawing.quick_range_long_position",
        title: "Measure a range with a right-drag and turn it into a long position plan",
        reach: "a secondary-button drag on the price band with the Pointer tool, then the range's Long position action; the drag's start is the entry and its end the stop (below) or the target (above)",
        keys: &[(
            Source::Authored,
            "the quick-range action bar places the registered long position tool on the leg's two anchors; the other leg follows the default risk/reward (risk 1 : reward N, 1:1 out of the box)",
        )],
        mapping: capability!("annotate.long_position.create"),
    },
    UiBehaviour {
        id: "drawing.quick_range_short_position",
        title: "Measure a range with a right-drag and turn it into a short position plan",
        reach: "a secondary-button drag on the price band with the Pointer tool, then the range's Short position action; the drag's start is the entry and its end the stop (above) or the target (below)",
        keys: &[(
            Source::Authored,
            "the quick-range action bar places the registered short position tool on the leg's two anchors; the other leg follows the default risk/reward (risk 1 : reward N, 1:1 out of the box)",
        )],
        mapping: capability!("annotate.short_position.create"),
    },
    UiBehaviour {
        id: "drawing.rename",
        title: "Rename a drawing",
        reach: "the canvas right-click menu, drawing section",
        keys: &[(
            Source::Authored,
            "the rename box inside the canvas right-click menu",
        )],
        mapping: capability!("annotate.drawing.set"),
    },
    UiBehaviour {
        id: "drawing.select_and_move",
        title: "Select a drawing and drag it, or one of its handles",
        reach: "primary click and drag on the canvas",
        keys: &[(Source::Authored, "a primary click and drag on the canvas")],
        mapping: excluded!(
            PendingCapability,
            "an object can be placed and removed by capability and not moved, so an operator \
             corrects a level by deleting and replacing it. Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "drawing.magnet.toggle",
        title: "Snap one drawing to the candle's open, high, low or close, whatever the rail says",
        reach: "the object context bar's magnet button, beside Lock",
        keys: &[(
            Source::Authored,
            "the context bar's magnet button is a widget, not a registry entry",
        )],
        mapping: capability!("annotate.drawing_magnet.set"),
    },
    UiBehaviour {
        id: "drawing.scope.toggle",
        title: "Show one drawing on every timeframe of its layout, or keep it to its chart; \
                and on every layout of its market",
        reach: "the object context bar's sharing button, beside Hide, and the inspector's \
                Show on all timeframes and All windows checkboxes",
        keys: &[(
            Source::Authored,
            "the context bar's sharing button and the inspector checkboxes are widgets, not \
             registry entries",
        )],
        mapping: capability!("annotate.drawing_scope.set"),
    },
    UiBehaviour {
        id: "drawing.hide",
        title: "Hide or show one drawing without deleting it",
        reach: "the object context bar, Alt+H, the canvas right-click menu (drawing section and \
                objects submenu), the object manager",
        keys: &[(
            Source::Authored,
            "Alt+H is read per frame by `app/drawing_controller/input.rs`; the Hide and Show \
             buttons on the menu and manager rows are widgets, not hotkey registry entries",
        )],
        mapping: capability!("annotate.drawing.set"),
    },
    UiBehaviour {
        id: "drawing.lock",
        title: "Lock or unlock one drawing so a drag cannot move it",
        reach: "the object context bar's Lock button, Alt+L, the canvas right-click menu \
                (drawing section and objects submenu), the object manager",
        keys: &[(
            Source::Authored,
            "Alt+L (`KeyAct::ToggleLock`) is read per frame by `app/drawing_controller/input.rs`; \
             the Lock buttons on the bar, menu and manager rows are widgets, not hotkey registry \
             entries",
        )],
        mapping: capability!("annotate.drawing.set"),
    },
    UiBehaviour {
        id: "drawing.bring_to_front",
        title: "Bring one drawing in front of the others",
        reach: "the canvas right-click menu's Front entry, the object manager",
        keys: &[(
            Source::Authored,
            "the Front entry and the manager's row button are widgets, not registry entries",
        )],
        mapping: capability!("annotate.drawing.set"),
    },
    UiBehaviour {
        id: "drawing.show_all",
        title: "Show every drawing on a chart again after hiding them all",
        reach: "the object manager's Show all; the tool rail's Show all drawings",
        keys: &[(
            Source::Authored,
            "a manager button and a rail button that lift the same hide-all",
        )],
        mapping: capability!("annotate.drawings.set_all"),
    },
    UiBehaviour {
        id: "drawing.unlock_all",
        title: "Unlock every drawing a chart owns",
        reach: "the object manager's Unlock all; the tool rail's Unlock all drawings",
        keys: &[(
            Source::Authored,
            "a manager button and a rail button that clear the same locks",
        )],
        mapping: capability!("annotate.drawings.set_all"),
    },
    UiBehaviour {
        id: "drawing.clear_all",
        title: "Delete every drawing on a chart, behind a count-bearing confirmation",
        reach: "the canvas right-click menu's clear objects entry; the object manager's Delete all",
        keys: &[(
            Source::Authored,
            "a menu entry and a manager button that ask the same question",
        )],
        mapping: excluded!(
            PendingCapability,
            "the annotate tier never discards work done by hand: `annotate.remove` refuses an \
             object the trader drew, so an operator removes its own marks one by one. Tracked \
             in issue 401"
        ),
    },
];
