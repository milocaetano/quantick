//! The drawing chrome's opt-in launch hooks, read once at startup into a
//! [`Launch`] the host queues on the owner.
//!
//! Only `drawing-harness` builds (and tests) compile it, so a default build
//! reads none of these names. An unknown inspector tab is kept raw for the
//! host to report once the subscriber exists; every other malformed value
//! reads as unset.
use std::ffi::OsString;

use super::{DrawingDemoLaunch, DrawingDraft, DrawingsDemo, FrvpDemo, Launch};
use crate::drawing_chrome::InspectorTab;

/// What the drawing chrome's launch hooks asked for, as read.
#[derive(Debug, Default, PartialEq)]
pub struct DrawingChromeLaunch {
    pub launch: Launch,
    /// `QUANTICK_DRAWING_INSPECTOR_TAB` naming no tab, trimmed.
    pub rejected_tab: Option<String>,
}

impl DrawingChromeLaunch {
    /// Read every drawing-chrome hook through `lookup`: the process
    /// environment, or a test's. A value that is not Unicode is absent.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut read = |name| lookup(name).and_then(|value| value.into_string().ok());
        let manager = read("QUANTICK_DRAWINGS_MANAGER").is_some_and(|value| value == "1");
        let inspector = read("QUANTICK_DRAWING_INSPECTOR").is_some_and(|value| value == "1");
        let note = read("QUANTICK_TEXT_NOTE").is_some_and(|value| value == "1");
        let (tab, rejected_tab) = match read("QUANTICK_DRAWING_INSPECTOR_TAB") {
            None => (None, None),
            Some(value) => match value.trim() {
                "style" => (Some(InspectorTab::Style), None),
                "extra" => (Some(InspectorTab::Extra), None),
                "coordinates" => (Some(InspectorTab::Coordinates), None),
                other => (None, Some(other.to_owned())),
            },
        };
        let inspector_position =
            read("QUANTICK_DRAWING_INSPECTOR_POS").and_then(|value| parse_point(&value));
        let bar_position = read("QUANTICK_CONTEXT_BAR_POS").and_then(|value| parse_point(&value));
        Self {
            launch: Launch {
                demos: DrawingDemoLaunch::capture(lookup),
                manager,
                inspector,
                note,
                tab,
                inspector_position,
                bar_position,
            },
            rejected_tab,
        }
    }
}

impl DrawingDemoLaunch {
    /// Read the demo hooks; a scene's subordinate hooks are read only when
    /// the scene itself is asked for.
    pub fn capture(mut lookup: impl FnMut(&str) -> Option<OsString>) -> Self {
        let mut read = |name| lookup(name).and_then(|value| value.into_string().ok());
        let gallery = read("QUANTICK_DRAWINGS_DEMO")
            .filter(|value| matches!(value.as_str(), "1" | "bands"))
            .map(|value| DrawingsDemo {
                bands: value == "bands",
                shared: read("QUANTICK_DRAWINGS_DEMO_SHARED")
                    .filter(|value| value == "0" || value == "1")
                    .map(|value| value == "1"),
                select_tool: read("QUANTICK_DRAWINGS_DEMO_SELECT"),
                only: read("QUANTICK_DRAWINGS_DEMO_ONLY")
                    .map(|ids| ids.split(',').map(|id| id.trim().to_owned()).collect()),
            });
        let recut = read("QUANTICK_DRAWINGS_DEMO_RECUT").is_some_and(|value| value == "1");
        let profile = read("QUANTICK_FRVP_DEMO")
            .filter(|value| matches!(value.trim(), "1" | "compare" | "stress"))
            .map(|value| FrvpDemo {
                compare: value.trim() == "compare",
                stress: value.trim() == "stress",
                select: read("QUANTICK_FRVP_DEMO_SELECT").is_some_and(|value| value.trim() == "1"),
            });
        let avwap = read("QUANTICK_AVWAP_DEMO").is_some_and(|value| value.trim() == "1");
        let draft = read("QUANTICK_DRAWING_DRAFT")
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|anchors| *anchors > 0)
            .map(|anchors| DrawingDraft {
                anchors,
                constrain: read("QUANTICK_DRAWING_CONSTRAIN").is_some_and(|value| value == "1"),
            });
        Self {
            gallery,
            recut,
            profile,
            avwap,
            draft,
        }
    }
}

/// Screen points: malformed or nonfinite input leaves automatic placement.
fn parse_point(raw: &str) -> Option<[f32; 2]> {
    let (x, y) = raw.split_once(',')?;
    let x: f32 = x.trim().parse().ok()?;
    let y: f32 = y.trim().parse().ok()?;
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

quantick_operability::declare_hooks![
    "QUANTICK_AVWAP_DEMO",
    "QUANTICK_DRAWINGS_DEMO",
    "QUANTICK_DRAWINGS_DEMO_RECUT",
    "QUANTICK_DRAWINGS_DEMO_SELECT",
    "QUANTICK_DRAWINGS_DEMO_ONLY",
    "QUANTICK_DRAWINGS_DEMO_SHARED",
    "QUANTICK_DRAWING_CONSTRAIN",
    "QUANTICK_DRAWING_DRAFT",
    "QUANTICK_FRVP_DEMO",
    "QUANTICK_FRVP_DEMO_SELECT",
    "QUANTICK_CONTEXT_BAR_POS",
    "QUANTICK_DRAWINGS_MANAGER",
    "QUANTICK_DRAWING_INSPECTOR",
    "QUANTICK_DRAWING_INSPECTOR_POS",
    "QUANTICK_DRAWING_INSPECTOR_TAB",
    "QUANTICK_TEXT_NOTE"
];

#[cfg(test)]
#[path = "launch_env_tests.rs"]
mod tests;
