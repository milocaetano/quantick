// The tool registry's unit tests, moved out of the file so a session
// opening a drawing tool no longer reads 2,134 lines of tests it did not
// ask for.
//
// They stay a child module of `crate::tools` rather than moving to an
// integration test: a child sees its ancestor's private items, so the move
// widens no visibility in production code.

use super::*;
use crate::*;

use crate::chart::PriceScale;
use quantick_appearance::{ChartSurface, Ground};
use quantick_chart::style::PremultipliedRgba;

type Drawings = crate::Drawings<DrawingTool>;

mod fib_reach;
mod handle_policy;

mod price_axis;
mod selection_and_undo;
mod shaping_and_placement;
mod sharing_and_reanchoring;
mod tool_registry;

fn tool(id: &str) -> DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .expect("registered test tool")
}

/// A second implementation of the preset port, remembering everything in
/// memory. The store on disk is the first; this one proves the port is a
/// port — nothing above it knows a file is involved — and lets the
/// defaults flow be tested without touching a real preset file.
#[derive(Debug, Default)]
struct MemoryPresetHost {
    presets: std::collections::BTreeMap<(String, String), toml::Value>,
    default_preset: std::collections::BTreeMap<String, String>,
    styles: std::collections::BTreeMap<(String, Ground), DrawingStyle>,
    configs: std::collections::BTreeMap<(String, Ground), toml::Value>,
}

impl PresetHost for MemoryPresetHost {
    fn custom_preset_names(&self, tool_id: &str) -> Vec<String> {
        self.presets
            .keys()
            .filter(|(id, _)| id == tool_id)
            .map(|(_, name)| name.clone())
            .collect()
    }
    fn load_custom_preset(&self, tool_id: &str, name: &str) -> Option<toml::Value> {
        self.presets
            .get(&(tool_id.to_owned(), name.to_owned()))
            .cloned()
    }
    fn save_custom_preset(
        &mut self,
        tool_id: &str,
        name: &str,
        value: toml::Value,
        overwrite: bool,
    ) -> bool {
        let key = (tool_id.to_owned(), name.to_owned());
        if self.presets.contains_key(&key) && !overwrite {
            return false;
        }
        self.presets.insert(key, value);
        true
    }
    fn delete_custom_preset(&mut self, tool_id: &str, name: &str) {
        self.presets.remove(&(tool_id.to_owned(), name.to_owned()));
    }
    fn default_preset(&self, tool_id: &str) -> Option<String> {
        self.default_preset.get(tool_id).cloned()
    }
    fn set_default_preset(&mut self, tool_id: &str, name: Option<String>) {
        match name {
            Some(name) => self.default_preset.insert(tool_id.to_owned(), name),
            None => self.default_preset.remove(tool_id),
        };
    }
    fn default_style(&self, tool_id: &str, ground: Ground) -> Option<DrawingStyle> {
        self.styles.get(&(tool_id.to_owned(), ground)).copied()
    }
    fn set_default_style(&mut self, tool_id: &str, ground: Ground, style: Option<DrawingStyle>) {
        let key = (tool_id.to_owned(), ground);
        match style {
            Some(style) => self.styles.insert(key, style),
            None => self.styles.remove(&key),
        };
    }
    fn default_config(&self, tool_id: &str, ground: Ground) -> Option<toml::Value> {
        self.configs.get(&(tool_id.to_owned(), ground)).cloned()
    }
    fn set_default_config(&mut self, tool_id: &str, ground: Ground, value: Option<toml::Value>) {
        let key = (tool_id.to_owned(), ground);
        match value {
            Some(value) => self.configs.insert(key, value),
            None => self.configs.remove(&key),
        };
    }
    fn has_default_config(&self, tool_id: &str, ground: Ground) -> bool {
        self.configs.contains_key(&(tool_id.to_owned(), ground))
    }
}

/// A series re-cut so that every instant lands on half its old slot —
/// what doubling a timeframe does to the bars under a drawing.
fn halved(time: i64) -> Option<f32> {
    Some((time - 1_700_000_000_000) as f32 / 2_000.0)
}

/// Chart anchors consistent with `points` under `scale` — the identity
/// projection the tool tests run with.
fn anchors_for(points: &[Px], scale: &PriceScale) -> Vec<ChartPoint> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| ChartPoint::at(index as f32, scale.price_at(point.y)))
        .collect()
}

/// The two tools that *are* a price say so, and nothing else does.
///
/// The registry is walked rather than the two named, so a tool added
/// later either declares a level deliberately or is caught here — the
/// gutter fills up one careless `axis_levels` at a time otherwise, and a
/// price axis tagged with every anchor on the chart is unreadable.
/// A canvas every tool's own `test_geometry` anchors fit inside, so a
/// tool answering "not on this chart" is answering about the rect and not
/// about a fixture that missed it.
const AXIS_TEST_RECT: PxRect = PxRect {
    min: pos2(0.0, 0.0),
    max: pos2(600.0, 400.0),
};

mod appearance;
