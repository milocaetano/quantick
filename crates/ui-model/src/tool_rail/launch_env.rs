//! The drawing rail's opt-in launch hooks, read once at startup into a
//! [`RailLaunch`] the host applies to the rail's [`State`].
//!
//! Only `drawing-harness` builds (and tests) compile it, so a default build
//! reads none of these names. A value that is not Unicode reads as unset; so
//! does a tool, switch, dock or scroll that does not parse. Favorites and the
//! flyout take the value as given: a list naming nothing known still replaces
//! the stars.
use std::ffi::OsString;

use super::{Intent, Model, State, Tool, ToolboxDock};
use crate::Model as _;
use quantick_control_handlers::drawing_magnet::RailMagnetPort as _;
use quantick_drawings::DrawingTool;

/// What the drawing rail's launch hooks asked for, as read.
#[derive(Default)]
pub struct RailLaunch {
    tool: Option<DrawingTool>,
    magnet: bool,
    favorites: Option<Vec<String>>,
    dock: Option<ToolboxDock>,
    scroll: Option<f32>,
    flyout: Option<String>,
}

impl RailLaunch {
    /// Read every rail hook through `lookup`: the process environment, or a
    /// test's.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut read = |name| lookup(name).and_then(|value| value.into_string().ok());
        let tool = read("QUANTICK_DRAWING_TOOL").and_then(|id| DrawingTool::by_id(id.trim()));
        let magnet = read("QUANTICK_DRAWING_MAGNET").is_some_and(|value| value == "1");
        let favorites = read("QUANTICK_TOOL_FAVORITES").map(|ids| {
            ids.split(',')
                .map(|id| id.trim().to_owned())
                .filter(|id| !id.is_empty())
                .collect()
        });
        let dock = read("QUANTICK_TOOLBOX_DOCK").and_then(|edge| match edge.trim() {
            "left" => Some(ToolboxDock::Left),
            "top" => Some(ToolboxDock::Top),
            "bottom" => Some(ToolboxDock::Bottom),
            _ => None,
        });
        let scroll = read("QUANTICK_TOOLBAR_SCROLL").and_then(|offset| match offset.trim() {
            "end" => Some(f32::INFINITY),
            other => other.parse::<f32>().ok().filter(|at| at.is_finite()),
        });
        let flyout = read("QUANTICK_TOOLBOX_FLYOUT").map(|id| id.trim().to_owned());
        Self {
            tool,
            magnet,
            favorites,
            dock,
            scroll,
            flyout,
        }
    }
}

impl State {
    /// Apply what the hooks asked for, leaving everything they did not name.
    /// Answers whether the favorites were staged: persisting them is the
    /// host's policy, not the rail's.
    pub fn apply_launch(&mut self, launch: RailLaunch) -> bool {
        if let Some(tool) = launch.tool {
            Model::update(self, Intent::Arm(Tool::Drawing(tool)));
        }
        if launch.magnet {
            self.switch_rail_magnet(true);
        }
        let favorites_staged = launch.favorites.is_some();
        if let Some(ids) = launch.favorites {
            Model::update(self, Intent::RestoreFavorites(ids));
        }
        if let Some(dock) = launch.dock {
            Model::update(self, Intent::SetDock(dock));
        }
        if let Some(offset) = launch.scroll {
            Model::update(self, Intent::RequestScroll(offset));
        }
        if let Some(family) = launch.flyout {
            Model::update(self, Intent::RequestFlyout(family));
        }
        favorites_staged
    }
}

quantick_operability::declare_hooks![
    "QUANTICK_DRAWING_TOOL",
    "QUANTICK_DRAWING_MAGNET",
    "QUANTICK_TOOL_FAVORITES",
    "QUANTICK_TOOLBOX_DOCK",
    "QUANTICK_TOOLBAR_SCROLL",
    "QUANTICK_TOOLBOX_FLYOUT",
];

#[cfg(test)]
#[path = "launch_env_tests.rs"]
mod tests;
