//! What the trader does to the chart itself: the canvas under the
//! cursor, and reading further back than the window holds.
//!
//! Read [`super`] first: it says why the rows are written, how they are
//! joined, and what the drift guard does with them.

use super::{ExclusionClass, Mapping, Source, UiBehaviour};

/// The venue-candle reach, with no capability yet. Trade history loads
/// through `feed.history.load` and `feed.history.cancel`.
const PENDING_HISTORY: Mapping = Mapping::Excluded {
    class: ExclusionClass::PendingCapability,
    reason: "no capability fetches older venue candles; trade history loads through \
             feed.history.load. Tracked in issue 401",
};

/// The canvas.
pub const CANVAS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "chart.drawings.autosave.set",
        title: "Save drawing changes independently of workspace configuration",
        reach: "Save drawing checkbox in the chart context menu",
        keys: &[(
            Source::Authored,
            "the chart menu's SetDrawingAutosave intent",
        )],
        mapping: capability!("chart.drawings.autosave.set"),
    },
    UiBehaviour {
        id: "chart.bars.set_spec",
        title: "Change what one bar is — kind and size",
        reach: "each pane header's bars control, typing a number over the chart",
        keys: &[(
            Source::Authored,
            "the bar-kind and size controls are pane header widgets, not entries in an action enum",
        )],
        mapping: capability!("layout.pane.set_bar_spec", "layout.pane.set_interval"),
    },
    UiBehaviour {
        id: "chart.pan",
        title: "Drag the chart horizontally through history",
        reach: "horizontal primary drag on the canvas",
        keys: &[(
            Source::Authored,
            "a pointer drag the canvas handles directly; no registry names it",
        )],
        mapping: excluded!(
            PendingCapability,
            "`chart.window.read` reports the visible time window; no capability pans that \
             window. Price framing has its own capability below. Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "chart.price_axis.set",
        title: "Set a pane's price range or resume automatic fitting",
        reach: "drag or wheel on the price axis; double-click it to reset",
        keys: &[(
            Source::Authored,
            "price-axis gestures update the pane's PriceView directly",
        )],
        mapping: capability!("chart.price_axis.set"),
    },
    UiBehaviour {
        id: "chart.price_tag.progress.set",
        title: "Show or hide the forming bar's progress on the last-price tag",
        reach: "the price axis menu's first row, per market",
        keys: &[(
            Source::Authored,
            "a checkbox in the price axis context menu, not an entry in an action enum",
        )],
        mapping: capability!("chart.price_tag.progress.set"),
    },
    UiBehaviour {
        id: "chart.price_axis.flip_on_drag.set",
        title: "Let a pane's price-axis drag flip the chart, or only zoom",
        reach: "the price axis menu's Flip on drag row, per pane",
        keys: &[(
            Source::Authored,
            "a checkbox in the price axis context menu, not an entry in an action enum",
        )],
        mapping: capability!("chart.price_axis.flip_on_drag.set"),
    },
    UiBehaviour {
        id: "chart.lock_mark.set",
        title: "Draw the trading lock's price-axis marks as ticks or dashed lines, with or without break-even",
        reach: "the price axis menu's day-lock section, while a mark stands",
        keys: &[(
            Source::Authored,
            "rows in the price axis context menu, not an entry in an action enum",
        )],
        mapping: capability!("session.lock_mark.set"),
    },
    UiBehaviour {
        id: "chart.time_axis.reset",
        title: "Reset a time axis to where it opened, or the candles to live with the last price centred",
        reach: "double-click the candles' time strip, or the tape's; double-click open canvas to centre the live price, triple-click it to zoom in too",
        keys: &[(
            Source::Authored,
            "a time-strip or canvas double- or triple-click the canvas handles directly",
        )],
        mapping: capability!("chart.time_axis.reset"),
    },
    UiBehaviour {
        id: "chart.tape.pan",
        title: "Drag the tape beside the candles through time and price",
        reach: "primary or middle drag over the native tape; double-click it to return to live",
        keys: &[(
            Source::Authored,
            "a pointer drag over the tape the canvas handles directly; no registry names it",
        )],
        mapping: capability!("chart.tape_view.set", "chart.price_axis.set"),
    },
    UiBehaviour {
        id: "chart.tape.zoom",
        title: "Zoom the tape's time window in or out",
        reach: "wheel over the native tape; drag or wheel on its time strip; its window menu",
        keys: &[(
            Source::Authored,
            "a wheel over the tape and its time strip the canvas handles directly",
        )],
        mapping: capability!("chart.tape_view.set"),
    },
    UiBehaviour {
        id: "chart.tape.window",
        title: "Choose how much market time the tape shows",
        reach: "the window selector in the tape's header and its window menu, both the call with `file` set",
        keys: &[(
            Source::Authored,
            "a selector in the tape's header the canvas handles directly; no key names it. A pick files the window as the asset's, which is `chart.tape_view.set` with `file`; without `file` the call navigates as the wheel does",
        )],
        mapping: capability!("chart.tape_view.set"),
    },
    UiBehaviour {
        id: "chart.zoom",
        title: "Zoom the chart's time window in or out",
        reach: "wheel on the canvas; drag on the time axis",
        keys: &[(
            Source::Authored,
            "a wheel and an axis drag the canvas handles directly; no registry names it",
        )],
        mapping: excluded!(
            PendingCapability,
            "`chart.window.read` reports the time window; no capability changes its zoom. \
             Price-axis zoom has its own capability above. Tracked in issue 401"
        ),
    },
    UiBehaviour {
        id: "layout.context.collapse",
        title: "Put the context charts away, or bring them back",
        reach: "window menu, Ctrl+0",
        keys: &[(Source::Hotkey, "COLLAPSE_CONTEXT_SHORTCUT")],
        mapping: capability!("layout.pane.collapse", "layout.pane.expand"),
    },
    UiBehaviour {
        id: "layout.flow.collapse",
        title: "Put the flow chart away, or bring it back",
        reach: "drag the vertical canvas divider toward the right edge or drag its rail left",
        keys: &[(Source::Authored, "the right-side canvas rail and divider")],
        mapping: capability!("layout.flow.collapse", "layout.flow.expand"),
    },
    UiBehaviour {
        id: "layout.pane.focus",
        title: "Make another chart the focused one",
        reach: "click anywhere on a chart",
        keys: &[(
            Source::Authored,
            "a click anywhere on a pane; the focus follows it without a named control",
        )],
        mapping: capability!("layout.focus.set"),
    },
    UiBehaviour {
        id: "layout.pane.move",
        title: "Move a context chart up or down the column",
        reach: "window menu, Workspace, Move chart, and the drag the menu entry exists to replace",
        keys: &[(Source::MenuEntry, "Move chart")],
        mapping: capability!("layout.pane.move"),
    },
    UiBehaviour {
        id: "layout.pane.resize",
        title: "Resize columns or adjacent context charts",
        reach: "drag the horizontal or vertical divider between two charts",
        keys: &[(Source::Authored, "a drag on the divider between two panes")],
        mapping: capability!("layout.pane.resize", "layout.pane.resize_pair"),
    },
    UiBehaviour {
        id: "layout.preset.apply",
        title: "Switch the canvas to another arrangement",
        reach: "the capsule's layout popover (arrows, Enter, Ctrl+Z back), window menu, Workspace, Layout, Ctrl+Shift+1 … Ctrl+Shift+9",
        keys: &[
            (Source::ToolbarAction, "SetLayout"),
            (Source::ToolbarAction, "ToggleLayoutPopover"),
            (Source::LayoutPreset, "flow"),
            (Source::LayoutPreset, "time+flow"),
            (Source::LayoutPreset, "time+time+flow"),
            (Source::LayoutPreset, "stack2+flow"),
            (Source::LayoutPreset, "stack3+flow"),
            (Source::LayoutPreset, "grid4+flow"),
            (Source::LayoutPreset, "flow-over-time"),
            (Source::LayoutPreset, "flow-over-2time"),
            (Source::LayoutPreset, "time"),
            (Source::LayoutPreset, "charts-2"),
            (Source::LayoutPreset, "charts-3"),
            (Source::LayoutPreset, "charts-4"),
            (Source::LayoutPreset, "charts-5"),
            (Source::LayoutPreset, "charts-6"),
            (Source::LayoutPreset, "charts-7"),
            (Source::LayoutPreset, "charts-8"),
            (Source::Hotkey, "LAYOUT_PRESET_KEYS"),
            (Source::MenuEntry, "Layout"),
        ],
        mapping: capability!(
            "layout.preset.apply",
            "canvas.layout.pick",
            "canvas.layout.picker"
        ),
    },
    UiBehaviour {
        id: "canvas.window_menu.open",
        title: "Open the window menu from the toolbar's list door",
        reach: "the toolbar's list door at its left end",
        keys: &[(Source::ToolbarAction, "ToggleWindowMenu")],
        mapping: capability!("canvas.window_menu.open"),
    },
    UiBehaviour {
        id: "canvas.pane.minimize",
        title: "Fold a chart to a strip at its edge",
        reach: "a chart header's ⋯ menu, Minimize; the remove dialog's Minimize instead",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.minimize"),
    },
    UiBehaviour {
        id: "canvas.pane.maximize",
        title: "Fill the canvas with one chart",
        reach: "a chart header's ⋯ menu, Maximize",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.maximize"),
    },
    UiBehaviour {
        id: "canvas.pane.restore",
        title: "Bring a folded or maximized chart back to its place",
        reach: "a folded chart's » restore, the ⋯ menu's Restore size, Esc while a chart fills the canvas",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.restore"),
    },
    UiBehaviour {
        id: "canvas.pane.remove",
        title: "Remove a chart from the canvas, asking first when the save holds it",
        reach: "a chart header's ⋯ menu, Remove chart, then the dialog's Remove",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.remove"),
    },
    UiBehaviour {
        id: "canvas.widget.add",
        title: "Add a chart or a widget to the canvas",
        reach: "the toolbar's + left of the capsule, then a row of ADD TO CANVAS",
        keys: &[(Source::ToolbarAction, "ToggleAddMenu")],
        mapping: capability!("canvas.widget.add"),
    },
    UiBehaviour {
        id: "canvas.pane.float",
        title: "Float a docked chart, or move or resize a floating one over the canvas",
        reach: "a chart's non-control title bar or ⋯ dragged; its ⋯ → Float; a floating chart's edge dragged to resize",
        keys: &[(Source::Authored, GRIP)],
        mapping: capability!("canvas.pane.float"),
    },
    UiBehaviour {
        id: "canvas.pane.dock",
        title: "Dock a floating chart into the layout at a canvas edge, beside a docked chart, or in a docked chart's place",
        reach: "drag a chart's title bar onto a canvas edge or a hovered pane's directional guide; Swap exchanges positions; the highlighted preview shows the result; also ⋯ → Dock left/right/top/bottom",
        keys: &[(Source::Authored, GRIP)],
        mapping: capability!("canvas.pane.dock"),
    },
    UiBehaviour {
        id: "canvas.pane.park",
        title: "Park a floating chart in a canvas corner",
        reach: "a chart's title bar dragged onto a canvas corner marked Park",
        keys: &[(Source::Authored, GRIP)],
        mapping: capability!("canvas.pane.park"),
    },
    UiBehaviour {
        id: "canvas.pane.pop_out",
        title: "Open a chart in its own OS window",
        reach: "a chart's ⋯ → Open in new window; a title-bar drag past the window edge; drag a pop-out title bar to reposition it",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.pop_out"),
    },
    UiBehaviour {
        id: "canvas.pane.return",
        title: "Bring a chart from its own window back over the canvas",
        reach: "the chart window's ⋯ menu, Return to canvas; closing that window",
        keys: &[(
            Source::Authored,
            "a row of the chart's ⋯ menu, whose rows are `PaneMenuItem`, not an action enum",
        )],
        mapping: capability!("canvas.pane.return"),
    },
    UiBehaviour {
        id: "canvas.pane.resize",
        title: "Resize docked charts of a canvas layout",
        reach: "drag the divider between two docked charts of a layout the canvas tree lays out",
        keys: &[(
            Source::Authored,
            "a drag on a seam the canvas model's `tree_seams` lists",
        )],
        mapping: capability!("canvas.pane.resize"),
    },
    UiBehaviour {
        id: "canvas.seam.drag",
        title: "Fold a docked chart to its rail, or reopen it, by its seam",
        reach: "drag a seam of a layout the canvas tree lays out to the canvas edge, or a rail back",
        keys: &[(
            Source::Authored,
            "a drag on a seam or rail, as workspace.summary lists each tab's canvas.seams",
        )],
        mapping: capability!("canvas.seam.drag"),
    },
];

/// What a drag on a floating chart's grip is keyed by.
const GRIP: &str = "the grip of a floating chart or the ⋯ of a docked one, a drag whose drop the canvas model's `drop_target` decides";

/// History.
pub const HISTORY: &[UiBehaviour] = &[
    UiBehaviour {
        id: "history.candles.load_older",
        title: "Fetch another span of older venue candles",
        reach: "toolbar history caret",
        keys: &[(Source::ToolbarAction, "LoadOlderCandles")],
        mapping: PENDING_HISTORY,
    },
    UiBehaviour {
        id: "history.progressive.toggle",
        title: "Build venue history backwards a week at a time, or in one request",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Progressive venue history")],
        mapping: capability!("settings.set"),
    },
    UiBehaviour {
        id: "history.trades.cancel",
        title: "Stop loading history and keep what arrived",
        reach: "the loading History button, its menu's Cancel loading, or an Esc no draft, selection or armed tool wants",
        keys: &[(Source::ToolbarAction, "CancelHistory")],
        mapping: capability!("feed.history.cancel"),
    },
    UiBehaviour {
        id: "history.trades.load",
        title: "Load the chart back by hours of trading or to a previous session's open",
        reach: "toolbar History button (repeats the last target) and its menu's targets",
        keys: &[(Source::ToolbarAction, "LoadHistory")],
        mapping: capability!("feed.history.load"),
    },
    UiBehaviour {
        id: "history.venue_lead_in.toggle",
        title: "Put venue minute candles in front of bars cut by trades",
        reach: "window menu",
        keys: &[(Source::MenuEntry, "Venue candles on charts cut by trades")],
        mapping: capability!("settings.set"),
    },
];
