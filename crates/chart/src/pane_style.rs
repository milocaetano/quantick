//! Per-pane appearance and stable editor addressing, independent of focus.
use crate::style::ChartStyle;
pub use quantick_appearance::ChartSurface;
use quantick_appearance::{Inheritance, PaneCanvas, PremultipliedRgba, ResolvedTheme};

/// Runtime identity, never a mutable pane position or the active tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleTarget {
    pub tab_id: u64,
    pub pane_id: u64,
}

/// The inherited palette of the addressed chart, on the surface it paints:
/// paper, the flow pane's island, or the flow pane lit.
#[derive(Clone, Copy)]
pub struct StyleSurface<'a> {
    theme: &'a ResolvedTheme,
}
impl<'a> StyleSurface<'a> {
    pub fn new(theme: &'a ResolvedTheme, surface: ChartSurface) -> Self {
        Self {
            theme: theme.surface(surface),
        }
    }
    pub fn resolve(self, mut style: ChartStyle) -> ChartStyle {
        style.apply_theme(self.theme);
        style
    }
}

/// An untouched pane follows the legacy seed; its first edit becomes local.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PaneStyle {
    authored: Option<ChartStyle>,
    revision: u64,
    context: u64,
    /// The time grid the theme this pane paints with asks for
    /// (`chart_time_grid`), kept by [`Self::follow_theme`].
    theme_time_grid: bool,
}
impl PaneStyle {
    pub fn new(style: Option<ChartStyle>) -> Self {
        Self {
            authored: style,
            revision: 0,
            context: 0,
            theme_time_grid: false,
        }
    }
    pub fn authored(&self) -> Option<ChartStyle> {
        self.authored
    }
    pub fn context(&self) -> u64 {
        self.context
    }
    /// Appearance stays pane-owned, but an editor sitting cannot cross sources.
    pub fn market_changed(&mut self) {
        self.context = self.context.saturating_add(1);
    }
    pub fn resolve(&self, legacy: &ChartStyle, theme: &ResolvedTheme) -> ChartStyle {
        let mut style = self.authored.unwrap_or(*legacy);
        style.apply_theme(theme);
        style
    }
    pub fn resolve_surface(
        &self,
        legacy: &ChartStyle,
        theme: &ResolvedTheme,
        surface: ChartSurface,
    ) -> ChartStyle {
        self.resolve(legacy, theme.surface(surface))
    }
    /// The canvas this pane's drawings sit on: the plot background it paints,
    /// the trader's own or its theme's, on `surface`.
    pub fn canvas(
        &self,
        legacy: &ChartStyle,
        theme: &ResolvedTheme,
        surface: ChartSurface,
    ) -> PaneCanvas {
        let canvas = self.resolve_surface(legacy, theme, surface).canvas;
        let [r, g, b] = canvas.background;
        PaneCanvas {
            surface,
            background: canvas
                .background_enabled
                .then_some(PremultipliedRgba::from_rgb(r, g, b)),
        }
    }
    pub fn grid(&self, legacy: &ChartStyle) -> bool {
        self.authored.unwrap_or(*legacy).canvas.grid_enabled
    }
    pub fn set_grid(&mut self, legacy: &ChartStyle, visible: bool) {
        let mut style = self.authored.unwrap_or(*legacy);
        style.canvas.grid_enabled = visible;
        self.set(style);
    }
    /// Take the theme this pane paints with, so the switches that read the
    /// pane answer what its paint shows. The window calls it for every pane
    /// at the start of each frame, beside the egui palette.
    pub fn follow_theme(&mut self, theme: &ResolvedTheme, surface: ChartSurface) {
        let theme = theme.surface(surface);
        self.theme_time_grid = theme.chart_time_grid;
    }
    /// The vertical grid this pane shows: the trader's answer where the pane,
    /// or the window seed it still follows, owns it, otherwise the theme's. The
    /// same rule as [`Self::resolve`], so every reader agrees whether or not
    /// `legacy` was ever resolved.
    pub fn time_grid(&self, legacy: &ChartStyle) -> bool {
        let style = self.authored.unwrap_or(*legacy);
        style
            .ownership
            .time_grid
            .resolve(style.canvas.time_grid_enabled, || self.theme_time_grid)
    }
    /// Switch the vertical grid; from then on it is the trader's, not the theme's.
    pub fn set_time_grid(&mut self, legacy: &ChartStyle, visible: bool) {
        let mut style = self.authored.unwrap_or(*legacy);
        style.canvas.time_grid_enabled = visible;
        style.ownership.time_grid = Inheritance::Explicit;
        self.set(style);
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn set(&mut self, style: ChartStyle) {
        if self.authored != Some(style) {
            self.authored = Some(style);
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

/// The window keeps its target until another explicit open or close.
#[derive(Debug, Default)]
pub struct StyleEditor {
    pub target: Option<StyleTarget>,
    pub stale: bool,
    pub last_target: Option<StyleTarget>,
    context: Option<u64>,
}
impl StyleEditor {
    pub fn resolve(&self, requested: Option<StyleTarget>, focused: StyleTarget) -> StyleTarget {
        requested.or(self.target).unwrap_or(focused)
    }
    pub fn pin(&mut self, target: StyleTarget) -> bool {
        let changed = self.target != Some(target) || self.stale;
        self.target = Some(target);
        self.last_target = Some(target);
        self.stale = false;
        if changed {
            self.context = None;
        }
        changed
    }
    /// Once stale, only an explicit open can start a new sitting.
    pub fn observe(&mut self, target: StyleTarget, context: Option<u64>) -> bool {
        if self.target == Some(target) {
            self.stale |= context.is_none() || self.context.is_some_and(|old| Some(old) != context);
            self.context = self.context.or(context);
            !self.stale
        } else {
            context.is_some()
        }
    }
}

#[cfg(test)]
#[path = "pane_style_tests.rs"]
mod pane_style_tests;
