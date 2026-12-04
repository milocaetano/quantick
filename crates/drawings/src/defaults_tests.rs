//! The pencil keeps the look it was last edited to; nothing else does.

use std::collections::BTreeMap;

use super::{PresetContext, PresetHost};
use crate::{DRAWING_TOOLS, DrawingStyle, DrawingTool, ToolCatalog};
use quantick_appearance::{ChartSurface, Ground};
use quantick_chart::style::PremultipliedRgba;

/// A bank that counts its style writes, so "did not rewrite" is checkable.
#[derive(Default)]
struct CountingHost {
    styles: BTreeMap<(String, Ground), DrawingStyle>,
    style_writes: usize,
}

impl PresetHost for CountingHost {
    fn custom_preset_names(&self, _tool_id: &str) -> Vec<String> {
        Vec::new()
    }
    fn load_custom_preset(&self, _tool_id: &str, _name: &str) -> Option<toml::Value> {
        None
    }
    fn save_custom_preset(
        &mut self,
        _tool_id: &str,
        _name: &str,
        _value: toml::Value,
        _overwrite: bool,
    ) -> bool {
        true
    }
    fn delete_custom_preset(&mut self, _tool_id: &str, _name: &str) {}
    fn default_preset(&self, _tool_id: &str) -> Option<String> {
        None
    }
    fn set_default_preset(&mut self, _tool_id: &str, _name: Option<String>) {}
    fn default_style(&self, tool_id: &str, ground: Ground) -> Option<DrawingStyle> {
        self.styles.get(&(tool_id.to_owned(), ground)).copied()
    }
    fn set_default_style(&mut self, tool_id: &str, ground: Ground, style: Option<DrawingStyle>) {
        self.style_writes += 1;
        let key = (tool_id.to_owned(), ground);
        match style {
            Some(style) => self.styles.insert(key, style),
            None => self.styles.remove(&key),
        };
    }
    fn default_config(&self, _tool_id: &str, _ground: Ground) -> Option<toml::Value> {
        None
    }
    fn set_default_config(&mut self, _tool_id: &str, _ground: Ground, _value: Option<toml::Value>) {
    }
    fn has_default_config(&self, _tool_id: &str, _ground: Ground) -> bool {
        false
    }
}

fn tool(id: &str) -> DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .unwrap_or_else(|| panic!("no tool {id}"))
}

fn restyled(tool: DrawingTool) -> DrawingStyle {
    DrawingStyle {
        color: PremultipliedRgba::from_rgb(0x30, 0x90, 0xE0),
        width_px: 4.0,
        ..tool.default_style()
    }
}

#[test]
fn only_the_pencil_remembers_its_last_look() {
    let remembering: Vec<&str> = DRAWING_TOOLS
        .into_iter()
        .filter(|tool| tool.remembers_last_style())
        .map(|tool| tool.id())
        .collect();
    assert_eq!(remembering, ["brush"]);
}

#[test]
fn a_pencil_restyle_reaches_the_next_stroke() {
    let brush = tool("brush");
    let mut host = CountingHost::default();
    let style = restyled(brush);
    assert!(
        PresetContext::new(&mut host, ChartSurface::Paper.into()).remember_style(
            brush,
            brush.default_style(),
            style
        )
    );
    assert_eq!(host.style_writes, 1);
    assert_eq!(
        PresetContext::new(&host, ChartSurface::Paper.into())
            .new_drawing(brush)
            .style,
        style
    );
}

#[test]
fn an_edit_that_leaves_the_style_alone_is_not_remembered() {
    // Toggling the magnet on an older stroke, or a picker drag that came
    // back to where it started, must not drag the pencil to that look.
    let brush = tool("brush");
    let mut host = CountingHost::default();
    let style = restyled(brush);
    assert!(
        !PresetContext::new(&mut host, ChartSurface::Paper.into())
            .remember_style(brush, style, style)
    );
    assert_eq!(host.style_writes, 0);
}

#[test]
fn other_tools_keep_their_explicit_save_as_default() {
    let line = tool("trend-line");
    let mut host = CountingHost::default();
    assert!(
        !PresetContext::new(&mut host, ChartSurface::Paper.into()).remember_style(
            line,
            line.default_style(),
            restyled(line)
        )
    );
    assert_eq!(host.default_style(line.id(), Ground::Light), None);
}

#[test]
fn a_look_already_stored_is_not_written_again() {
    let brush = tool("brush");
    let mut host = CountingHost::default();
    let style = restyled(brush);
    host.set_default_style(brush.id(), Ground::Light, Some(style));
    assert!(
        !PresetContext::new(&mut host, ChartSurface::Paper.into()).remember_style(
            brush,
            brush.default_style(),
            style
        )
    );
    assert_eq!(host.style_writes, 1, "only the setup write");
}

#[test]
fn going_back_to_the_built_in_look_forgets_the_default() {
    // Stored as nothing, the built-in look keeps following the theme.
    let brush = tool("brush");
    let mut host = CountingHost::default();
    let style = restyled(brush);
    host.set_default_style(brush.id(), Ground::Light, Some(style));
    assert!(
        PresetContext::new(&mut host, ChartSurface::Paper.into()).remember_style(
            brush,
            style,
            brush.default_style()
        )
    );
    assert_eq!(host.default_style(brush.id(), Ground::Light), None);
    assert!(
        !PresetContext::new(&mut host, ChartSurface::Paper.into()).remember_style(
            brush,
            style,
            brush.default_style()
        ),
        "nothing stored and nothing to store"
    );
}

/// "Colour on all tools" writes one look for every tool, on the saving
/// pane's ground alone.
#[test]
fn a_colour_for_every_tool_reaches_every_tool_on_one_ground() {
    let mut host = CountingHost::default();
    let style = restyled(tool("trend-line"));
    PresetContext::new(&mut host, ChartSurface::Paper.into()).save_style_on_every_tool(style);
    for each in DRAWING_TOOLS {
        assert_eq!(
            host.default_style(each.id(), Ground::Light),
            Some(style),
            "{}",
            each.id()
        );
        assert_eq!(host.default_style(each.id(), Ground::Dark), None);
    }
    assert_eq!(host.style_writes, DRAWING_TOOLS.len());
}

/// A pane's defaults follow the canvas its marks are on; a pane that is gone
/// reads the default canvas's.
#[test]
fn a_pane_context_reads_its_canvas_and_a_gone_pane_the_default() {
    let mut drawings = crate::Drawings::<DrawingTool>::default();
    let flow = ChartSurface::Flow.into();
    drawings.follow_ground(&crate::NullPresetHost, flow);
    assert_ne!(flow, quantick_appearance::PaneCanvas::default());
    assert_eq!(PresetContext::of_pane(Some(&drawings), ()).canvas, flow);
    assert_eq!(
        PresetContext::of_pane(None::<&crate::Drawings<DrawingTool>>, ()).canvas,
        quantick_appearance::PaneCanvas::default()
    );
}
