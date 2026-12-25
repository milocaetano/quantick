//! The drawing tool rail and objects on the chart, as UI rows.
use quantick_operability::registry::{flatten, total};
use quantick_operability::{ExclusionClass, Mapping, Source, UiBehaviour};

use super::tools::TOOL_BEHAVIOURS;

const ARM_TOOL: Mapping = Mapping::Excluded {
    class: ExclusionClass::PendingCapability,
    reason: "arming a tool changes what the next click does, and no capability arms one. \
             Tracked in issue 401",
};

/// The doors into this family's calls, joined into the UI behaviour matrix by
/// its manifest row.
pub const BEHAVIOURS: &[UiBehaviour] = &flatten::<{ total(PARTS) }>(PARTS);
const PARTS: &[&[UiBehaviour]] = &[RAIL, TOOL_BEHAVIOURS, OBJECTS];

/// The rail's doors that arm no one drawing tool.
const RAIL: &[UiBehaviour] = &[
    UiBehaviour {
        id: "toolrail.favorites.popup",
        title: "Pick a starred drawing tool from the popup Ctrl opens beside the pointer",
        keys: &[],
        mapping: ARM_TOOL,
    },
    UiBehaviour {
        id: "tool.crosshair",
        title: "Arm the crosshair",
        keys: &[(Source::RailTool, "Crosshair")],
        mapping: ARM_TOOL,
    },
    UiBehaviour {
        id: "tool.pointer",
        title: "Arm the pointer — pan, zoom, select and move",
        keys: &[(Source::RailTool, "Pointer")],
        mapping: ARM_TOOL,
    },
];

/// What the trader does with the objects on the chart.
const OBJECTS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "drawing.duplicate",
        title: "Copy a drawing: duplicate it in place, or copy it and paste it on any chart",
        keys: &[],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "no capability copies an object; `annotate.*` places four shapes afresh, so an \
             operator re-creates a copy rather than duplicating one. Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "drawing.select_and_move",
        title: "Select a drawing and drag it, or one of its handles",
        keys: &[],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "an object can be placed and removed by capability and not moved, so an operator \
             corrects a level by deleting and replacing it. Tracked in issue 401",
        },
    },
    UiBehaviour {
        id: "drawing.clear_all",
        title: "Delete every drawing on a chart, behind a count-bearing confirmation",
        keys: &[],
        mapping: Mapping::Excluded {
            class: ExclusionClass::PendingCapability,
            reason: "the annotate tier never discards work done by hand: `annotate.remove` refuses an \
             object the trader drew, so an operator removes its own marks one by one. Tracked \
             in issue 401",
        },
    },
];
