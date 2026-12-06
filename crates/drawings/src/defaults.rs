//! What a new object opens with, and the store that remembers it.

use std::ops::{Deref, DerefMut};

use quantick_appearance::{Ground, Inheritance, PaneCanvas, ResolvedTheme};

use crate::{Drawing, DrawingStyle, NewDrawing, ToolCatalog};

/// Where a new object opens ([`ResolvedTheme::drawing_palette`]): its ink and
/// saved-defaults ground; without a theme, the canvas's ground, else light.
fn opening_on<P: PresetHost + ?Sized>(
    host: &P,
    canvas: PaneCanvas,
) -> (Option<&ResolvedTheme>, Ground) {
    palette_on(host.theme(), canvas)
}

/// [`opening_on`] for a theme already in hand.
pub(crate) fn palette_on(
    theme: Option<&ResolvedTheme>,
    canvas: PaneCanvas,
) -> (Option<&ResolvedTheme>, Ground) {
    match theme {
        Some(theme) => {
            let (palette, ground) = theme.drawing_palette(canvas);
            (Some(palette), ground)
        }
        None => (
            None,
            canvas.background.map_or(Ground::Light, Ground::of_canvas),
        ),
    }
}

/// The factory look of `tool` in `palette`, nothing the trader saved: what a
/// [`Inheritance::Theme`] mark wears, a pure function of tool and palette.
pub(crate) fn factory_opening<T: ToolCatalog>(
    palette: Option<&ResolvedTheme>,
    tool: T,
) -> NewDrawing {
    let mut payload = tool.default_payload();
    if let Some(palette) = palette {
        payload.apply_theme_defaults(palette);
    }
    NewDrawing {
        style: tool.themed_style(palette),
        payload,
        look: Inheritance::Theme,
    }
}

/// Named-preset storage, opaque payload exports per tool id, versioned and
/// persistent, so an inspector never knows where presets live.
pub trait PresetHost {
    /// The root theme new objects take their built-in look from; saved
    /// defaults still win.
    fn theme(&self) -> Option<&ResolvedTheme> {
        None
    }
    /// Moves whenever [`Self::theme`] does ([`crate::Drawings::follow_ground`]);
    /// a saved default does not move it. 0 without a theme.
    fn theme_revision(&self) -> u64 {
        0
    }
    fn custom_preset_names(&self, tool_id: &str) -> Vec<String>;
    fn load_custom_preset(&self, tool_id: &str, name: &str) -> Option<toml::Value>;
    /// `false` means the name exists and `overwrite` was not set.
    fn save_custom_preset(
        &mut self,
        tool_id: &str,
        name: &str,
        value: toml::Value,
        overwrite: bool,
    ) -> bool;
    fn delete_custom_preset(&mut self, tool_id: &str, name: &str);
    fn default_preset(&self, tool_id: &str) -> Option<String>;
    fn set_default_preset(&mut self, tool_id: &str, name: Option<String>);
    /// The colour / width / fill new objects of this tool open with, if saved.
    /// Per [`Ground`]: a colour picked on light can vanish on dark.
    fn default_style(&self, tool_id: &str, ground: Ground) -> Option<DrawingStyle>;
    fn set_default_style(&mut self, tool_id: &str, ground: Ground, style: Option<DrawingStyle>);
    /// Everything else a new object of this tool opens with: its payload's
    /// export (a Fib's levels and colours). Per [`Ground`], like the style.
    fn default_config(&self, tool_id: &str, ground: Ground) -> Option<toml::Value>;
    fn set_default_config(&mut self, tool_id: &str, ground: Ground, value: Option<toml::Value>);
    /// Whether one is stored, without building it: asked every frame, where
    /// [`Self::default_config`] would deep-clone a level list.
    fn has_default_config(&self, tool_id: &str, ground: Ground) -> bool;
}

/// Everything a pane's saved defaults are read and written through: the
/// preset bank and the canvas whose ground picks the bank's side. `H` is how
/// the bank is held: shared for reads, mutable for writes as well.
#[derive(Debug, Clone, Copy)]
pub struct PresetContext<H> {
    host: H,
    canvas: PaneCanvas,
}

impl<H> PresetContext<H> {
    /// The context of a pane on `canvas`, for a caller with no pane at hand;
    /// panes use [`crate::Drawings::preset_context`].
    #[must_use]
    pub fn new(host: H, canvas: PaneCanvas) -> Self {
        Self { host, canvas }
    }

    /// `marks`' saved-defaults context over `host`; `None`, a pane that is
    /// gone, answers the default canvas's.
    #[must_use]
    pub fn of_pane<T: ToolCatalog>(marks: Option<&crate::Drawings<T>>, host: H) -> Self {
        Self::new(
            host,
            marks.map_or_else(PaneCanvas::default, crate::Drawings::canvas),
        )
    }

    /// The same pane's context over another hold on the bank, such as a
    /// recorder that defers this frame's writes.
    #[must_use]
    pub fn on<G>(&self, host: G) -> PresetContext<G> {
        PresetContext {
            host,
            canvas: self.canvas,
        }
    }
}

impl<H> PresetContext<H>
where
    H: Deref,
    H::Target: PresetHost,
{
    /// The bank itself, for the named-preset calls no ground decides.
    #[must_use]
    pub fn host(&self) -> &H::Target {
        &self.host
    }

    /// What a new object of `tool` placed on this pane opens with. Precedence,
    /// weakest first: the built-in look, the saved default style and
    /// configuration, then the *named* default preset. Anything saved makes it
    /// `Explicit`; otherwise it keeps [`Inheritance::Theme`].
    #[must_use]
    pub fn new_drawing<T: ToolCatalog>(&self, tool: T) -> NewDrawing {
        let host = self.host();
        let (theme, ground) = opening_on(host, self.canvas);
        let mut opening = factory_opening(theme, tool);
        if let Some(style) = host.default_style(tool.id(), ground) {
            opening.style = style;
            opening.look = Inheritance::Explicit;
        }
        if let Some(value) = host.default_config(tool.id(), ground) {
            opening.payload.import_preset(&value);
            opening.look = Inheritance::Explicit;
        }
        if let Some(name) = host.default_preset(tool.id())
            && let Some(value) = host.load_custom_preset(tool.id(), &name)
        {
            opening.payload.import_preset(&value);
            opening.look = Inheritance::Explicit;
        }
        opening
    }

    /// The ground whose saved defaults this pane reads and writes.
    #[must_use]
    pub fn ground(&self) -> Ground {
        opening_on(self.host(), self.canvas).1
    }

    /// Whether this tool has anything saved to forget on this pane's ground.
    #[must_use]
    pub fn has_saved_default<T: ToolCatalog>(&self, tool: T) -> bool {
        let (host, ground) = (self.host(), self.ground());
        let tool_id = tool.id();
        host.default_style(tool_id, ground).is_some() || host.has_default_config(tool_id, ground)
    }
}

impl<H> PresetContext<H>
where
    H: DerefMut,
    H::Target: PresetHost,
{
    /// The bank itself, for the named-preset writes no ground decides.
    pub fn host_mut(&mut self) -> &mut H::Target {
        &mut self.host
    }

    /// Remember this object's whole configuration as its tool's default on
    /// this pane's ground. Placed objects are never touched; a `Theme` mark
    /// never takes a saved default ([`crate::Drawings::follow_ground`]).
    pub fn save_tool_default<T: ToolCatalog>(&mut self, drawing: &Drawing<T>) {
        let ground = self.ground();
        let tool_id = drawing.tool.id();
        self.host
            .set_default_style(tool_id, ground, Some(drawing.style));
        self.host
            .set_default_config(tool_id, ground, drawing.payload.export_preset());
    }

    /// Remember only the colour, width and fill, for every tool, on this
    /// pane's ground.
    pub fn save_style_on_every_tool(&mut self, style: DrawingStyle) {
        let ground = self.ground();
        for tool in crate::DRAWING_TOOLS {
            self.host.set_default_style(tool.id(), ground, Some(style));
        }
    }

    /// Forget this tool's saved style and configuration on this pane's ground;
    /// the other ground's and the shared named presets stay.
    pub fn reset_tool_default<T: ToolCatalog>(&mut self, tool: T) {
        let ground = self.ground();
        let tool_id = tool.id();
        self.host.set_default_style(tool_id, ground, None);
        self.host.set_default_config(tool_id, ground, None);
    }

    /// Carry a finished edit's look forward as the default of a tool that
    /// remembers it (the pencil). Call once per gesture, at its end, never per
    /// frame: each default write persists the bank. Answers whether it wrote.
    pub fn remember_last_style<T: ToolCatalog>(
        &mut self,
        before: &Drawing<T>,
        after: &Drawing<T>,
    ) -> bool {
        // Only the same object, and only one the trader placed.
        before.id == after.id
            && before.author.is_none()
            && self.remember_style(after.tool, before.style, after.style)
    }

    /// Carry `after` forward as the default of `tool` when it remembers its
    /// last look (the pencil) and the look moved from `before`: the armed
    /// pencil's own bar edits its next stroke this way. Same once-per-gesture
    /// rule as [`Self::remember_last_style`]. Answers whether it wrote.
    pub fn remember_style<T: ToolCatalog>(
        &mut self,
        tool: T,
        before: DrawingStyle,
        after: DrawingStyle,
    ) -> bool {
        // An edit that left the look alone must not move the pencil's default.
        if !tool.remembers_last_style() || before == after {
            return false;
        }
        // The built-in look is stored as nothing, so it keeps following the theme.
        let (theme, ground) = opening_on(self.host(), self.canvas);
        let wanted = (after != tool.themed_style(theme)).then_some(after);
        if self.host.default_style(tool.id(), ground) == wanted {
            return false;
        }
        self.host.set_default_style(tool.id(), ground, wanted);
        true
    }

    /// Explicit repeat keeps the selected note's look but no words; the named
    /// default is cleared so it cannot override that look.
    pub fn prepare_repeat(&mut self, drawing: &Drawing<crate::DrawingTool>) {
        if drawing.tool.holds_text() {
            self.host.set_default_preset(drawing.tool.id(), None);
            self.save_tool_default(drawing);
        }
    }
}

#[cfg(test)]
#[path = "defaults_tests.rs"]
mod defaults_tests;

/// A host with no storage: custom presets are absent, saving reports success
/// and drops the value. For contexts without a store (tests, previews).
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Default)]
pub struct NullPresetHost;

#[cfg(any(test, feature = "test-support"))]
impl PresetHost for NullPresetHost {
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
    fn default_style(&self, _tool_id: &str, _ground: Ground) -> Option<DrawingStyle> {
        None
    }
    fn set_default_style(&mut self, _tool_id: &str, _ground: Ground, _style: Option<DrawingStyle>) {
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

/// A repeated object carries the source's preset appearance, never its content.
pub fn repeat_opening<T: ToolCatalog>(drawing: &Drawing<T>) -> NewDrawing {
    let mut payload = drawing.tool.default_payload();
    if let Some(value) = drawing.payload.export_preset() {
        payload.import_preset(&value);
    }
    NewDrawing {
        style: drawing.style,
        payload,
        look: drawing.look,
    }
}
